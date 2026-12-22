// The plugin's logic over a scripted native library: what the app sees from the library's
// batches, errors and permission answers. The native side is in native/src (cargo test).
import { describe, expect, test } from "bun:test";
import { PluginFfiUnsupportedError, type AppLifecycleState, type PermissionState, type PluginContext, type TarvePlugin } from "@tarve/core";
import { SENSOR_KINDS, SENSORS_ABI_VERSION } from "./native";
import sensorsPlugin, { createSensorsPlugin } from "./plugin";
import { createSensors, SensorError, type SensorsHost, type SensorsNative, type SensorsOptions } from "./sensors";
import type { Sensors } from "./types";

/** A `sensors.readings` event as native/src/hub.rs encodes it. */
function batch(...subscriptions: [id: number, readings: [time: number, ...values: number[]][]][]): Uint8Array {
  const size = subscriptions.reduce((total, [, readings]) => total + 8 + readings.length * 40, 0);
  const view = new DataView(new ArrayBuffer(size));
  let at = 0;
  for (const [id, readings] of subscriptions) {
    view.setUint32(at, id, true);
    view.setUint32(at + 4, readings.length, true);
    at += 8;
    for (const [time, ...values] of readings) {
      view.setFloat64(at, time, true);
      for (let index = 0; index < 4; index++) view.setFloat64(at + 8 + index * 8, values[index] ?? 0, true);
      at += 40;
    }
  }
  return new Uint8Array(view.buffer);
}

function errorEvent(id: number, message: string): Uint8Array {
  const text = new TextEncoder().encode(message);
  const bytes = new Uint8Array(4 + text.length);
  new DataView(bytes.buffer).setUint32(0, id, true);
  bytes.set(text, 4);
  return bytes;
}

interface Script {
  /** What subscribe answers, call by call. */
  answers?: (number | string)[];
  permission?: PermissionState;
  availability?: string;
  openError?: Error;
  /** The app's lifecycle when the library opens. */
  lifecycle?: AppLifecycleState;
  /** Runs inside subscribe, before it answers. */
  beforeAnswer?: () => void;
  background?: SensorsOptions["background"];
}

function harness(script: Script = {}) {
  const listeners = new Map<string, (data: Uint8Array) => void>();
  const lifecycleListeners = new Set<(state: AppLifecycleState) => void>();
  let lifecycle = script.lifecycle ?? "active";
  const calls: string[] = [];
  const reports: unknown[] = [];
  const answers = [...script.answers ?? []];
  let opens = 0;
  const native: SensorsNative = {
    async availability() { calls.push("availability"); return script.availability ?? "{}"; },
    async subscribe(kind, intervalUs, batchMs, permitted) {
      calls.push(`subscribe ${SENSOR_KINDS[kind]} ${intervalUs}us ${batchMs}ms${permitted ? " permitted" : ""}`);
      script.beforeAnswer?.();
      return answers.shift() ?? 1;
    },
    async unsubscribe(id) { calls.push(`unsubscribe ${id}`); },
    async pause() { calls.push("pause"); },
    async resume() { calls.push("resume"); },
    shutdown() { calls.push("shutdown"); },
  };
  const host: SensorsHost = {
    open() {
      opens++;
      if (script.openError) throw script.openError;
      return native;
    },
    events(channel, listener) {
      listeners.set(channel, listener);
      return () => { listeners.delete(channel); };
    },
    async requestPermissions(names) {
      calls.push(`requestPermissions ${names.join(",")}`);
      return Object.fromEntries(names.map(name => [name, script.permission ?? "granted"]));
    },
    // As app.onLifecycleChange: the state in a microtask, then each change.
    onLifecycleChange(listener) {
      lifecycleListeners.add(listener);
      queueMicrotask(() => { if (lifecycleListeners.has(listener)) listener(lifecycle); });
      return () => { lifecycleListeners.delete(listener); };
    },
    report(error) { reports.push(error); },
  };
  const sensors = createSensors(host, script.background);
  return {
    sensors, calls, reports,
    opens: () => opens,
    emit: (channel: string, data: Uint8Array) => listeners.get(channel)!(data),
    listening: () => [...listeners.keys()],
    lifecycleListeners: () => lifecycleListeners.size,
    /** The app's lifecycle changes. */
    setLifecycle(state: AppLifecycleState) {
      lifecycle = state;
      for (const listener of [...lifecycleListeners]) listener(state);
    },
  };
}

describe("@tarve/plugin-sensors over its native library", () => {
  test("nothing opens until the app asks for a sensor", async () => {
    const { sensors, opens, listening, lifecycleListeners } = harness({ availability: JSON.stringify({ light: { available: true, name: "ALS" } }) });
    expect(opens()).toBe(0);
    expect(lifecycleListeners()).toBe(0);
    const availability = await sensors.availability();
    expect(opens()).toBe(1);
    expect(listening()).toEqual(["sensors.readings", "sensors.error"]);
    expect(availability.light).toEqual({ available: true, name: "ALS" });
    // A kind this library does not report is unavailable, with why.
    expect(availability.compass).toEqual({ available: false, reason: "unknown to this native library" });
    expect(Object.keys(availability)).toEqual([...SENSOR_KINDS]);
  });

  test("readings arrive per subscription, typed per kind, oldest first", async () => {
    const { sensors, emit, calls } = harness({ answers: [7, 8, 9] });
    const accelerometer: unknown[][] = [];
    const orientation: unknown[][] = [];
    const proximity: unknown[][] = [];
    await sensors.subscribe("accelerometer", readings => { accelerometer.push([...readings]); }, { rateHz: 50, batchMs: 250 });
    await sensors.subscribe("orientation", readings => { orientation.push([...readings]); });
    await sensors.subscribe("proximity", readings => { proximity.push([...readings]); });
    expect(calls).toEqual([
      "subscribe accelerometer 20000us 250ms",
      // Defaults: 60 Hz, 100 ms batches.
      "subscribe orientation 16667us 100ms",
      "subscribe proximity 16667us 100ms",
    ]);
    const half = Math.SQRT1_2;
    emit("sensors.readings", batch(
      [7, [[1000, 0.5, 1, 9.75], [1020, 0.25, 2, 9.5]]],
      // A quarter turn about the vertical axis.
      [8, [[1001, 0, 0, half, half]]],
      [9, [[1002, Number.NaN, 1], [1003, 5, 0]]],
    ));
    expect(accelerometer).toEqual([[{ time: 1000, x: 0.5, y: 1, z: 9.75 }, { time: 1020, x: 0.25, y: 2, z: 9.5 }]]);
    expect(orientation).toHaveLength(1);
    const [turn] = orientation[0] as { quaternion: number[]; alpha: number; beta: number; gamma: number; time: number }[];
    expect(turn!.time).toBe(1001);
    expect(turn!.quaternion).toEqual([0, 0, half, half]);
    expect(turn!.alpha).toBeCloseTo(90, 9);
    expect(turn!.beta).toBeCloseTo(0, 9);
    expect(turn!.gamma).toBeCloseTo(0, 9);
    expect(proximity).toEqual([[{ time: 1002, distance: null, near: true }, { time: 1003, distance: 5, near: false }]]);
  });

  test("every kind's reading shape", async () => {
    const shapes: Record<string, unknown> = {};
    const { sensors, emit } = harness({ answers: [1, 2, 3, 4, 5] });
    await sensors.subscribe("light", readings => { shapes.light = readings[0]; });
    await sensors.subscribe("stepCounter", readings => { shapes.stepCounter = readings[0]; });
    await sensors.subscribe("compass", readings => { shapes.compass = readings[0]; });
    await sensors.subscribe("screenOrientation", readings => { shapes.screenOrientation = readings.map(reading => reading.orientation); });
    await sensors.subscribe("gyroscope", readings => { shapes.gyroscope = readings[0]; });
    emit("sensors.readings", batch(
      [1, [[1, 320.5]]],
      [2, [[2, 1234]]],
      [3, [[3, 271.25]]],
      [4, [[4, 0], [5, 1], [6, 2], [7, 3], [8, 4], [9, 5], [10, 6], [11, 9]]],
      [5, [[12, 0.1, 0.2, 0.3]]],
    ));
    expect(shapes).toEqual({
      light: { time: 1, illuminance: 320.5 },
      stepCounter: { time: 2, steps: 1234 },
      compass: { time: 3, heading: 271.25 },
      screenOrientation: ["unknown", "normal", "upside-down", "left-up", "right-up", "face-up", "face-down", "unknown"],
      gyroscope: { time: 12, x: 0.1, y: 0.2, z: 0.3 },
    });
  });

  test("readings sent before subscribe resolved reach the listener after it; ended subscriptions get none", async () => {
    const { sensors, emit } = harness({ answers: [3] });
    const seen: number[] = [];
    // The library's batch for id 3 overtakes subscribe's own answer.
    const pending = sensors.subscribe("light", readings => { seen.push(...readings.map(reading => reading.illuminance)); });
    emit("sensors.readings", batch([3, [[1, 10]]]));
    const subscription = await pending;
    expect(seen).toEqual([]);
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(seen).toEqual([10]);
    await subscription.unsubscribe();
    expect(subscription.active).toBe(false);
    emit("sensors.readings", batch([3, [[2, 20]]]));
    expect(seen).toEqual([10]);
  });

  test("a batch that comes after subscribe resolved waits for the ones that came before it", async () => {
    const { sensors, emit } = harness({ answers: [3] });
    const seen: number[] = [];
    const pending = sensors.subscribe("light", readings => { seen.push(...readings.map(reading => reading.illuminance)); });
    emit("sensors.readings", batch([3, [[1, 10]]]));
    await pending;
    emit("sensors.readings", batch([3, [[2, 20]]]));
    // Timers of one delay run in the order set: this one after the plugin's.
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(seen).toEqual([10, 20]);
    emit("sensors.readings", batch([3, [[3, 30]]]));
    expect(seen).toEqual([10, 20, 30]);
  });

  test("readings held for subscribe's answer still reach a listener unsubscribed before the next timer, if a batch came after them", async () => {
    const { sensors, emit } = harness({ answers: [3] });
    const seen: number[] = [];
    const pending = sensors.subscribe("light", readings => { seen.push(...readings.map(reading => reading.illuminance)); });
    emit("sensors.readings", batch([3, [[1, 10]]]));
    const subscription = await pending;
    emit("sensors.readings", batch([3, [[2, 20]]]));
    await subscription.unsubscribe();
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(seen).toEqual([10, 20]);
  });

  test("a listener throwing on a held batch is reported like any other, and the batches after it still arrive", async () => {
    const { sensors, emit } = harness({ answers: [3] });
    const seen: number[] = [];
    const pending = sensors.subscribe("light", readings => {
      const value = readings[0]!.illuminance;
      seen.push(value);
      if (value === 10) throw new Error("listener failed on 10");
    });
    emit("sensors.readings", batch([3, [[1, 10]]]));
    await pending;
    expect(() => emit("sensors.readings", batch([3, [[2, 20]]]))).toThrow("listener failed on 10");
    expect(seen).toEqual([10, 20]);
    await new Promise(resolve => setTimeout(resolve, 0));
    emit("sensors.readings", batch([3, [[3, 30]]]));
    expect(seen).toEqual([10, 20, 30]);
  });

  test("a listener throwing on a held batch handed over by itself is reported, and the held batches after it still arrive", async () => {
    const { sensors, emit, reports } = harness({ answers: [3] });
    const seen: number[] = [];
    const pending = sensors.subscribe("light", readings => {
      const value = readings[0]!.illuminance;
      seen.push(value);
      if (value === 10) throw new Error("listener failed on 10");
    });
    emit("sensors.readings", batch([3, [[1, 10]]]));
    emit("sensors.readings", batch([3, [[2, 20]]]));
    await pending;
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(seen).toEqual([10, 20]);
    expect(reports.map(error => (error as Error).message)).toEqual(["listener failed on 10"]);
  });

  test("a sensor that fails before subscribe answered rejects it with the reason", async () => {
    let emit!: (channel: string, data: Uint8Array) => void;
    const sensors = harness({ answers: [3, 4], beforeAnswer: () => emit("sensors.error", errorEvent(3, "unplugged")) });
    emit = sensors.emit;
    const error = await sensors.sensors.subscribe("proximity", () => {}).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(SensorError);
    expect((error as SensorError).message).toBe("unplugged");
    expect((error as SensorError).kind).toBe("proximity");
    // The error was for id 3 alone: the next subscription is unaffected.
    const next = await sensors.sensors.subscribe("light", () => {});
    expect(next.active).toBe(true);
  });

  test("the library's sensors pause once the app is not active and resume when it is; subscriptions stay", async () => {
    const { sensors, calls, setLifecycle, lifecycleListeners } = harness({ answers: [1] });
    const subscription = await sensors.subscribe("accelerometer", () => {});
    // A permission prompt in front, then Home: pause and stop; back: start, then resume.
    setLifecycle("inactive");
    expect(calls).toEqual(["subscribe accelerometer 16667us 100ms", "pause"]);
    setLifecycle("background");
    setLifecycle("inactive");
    setLifecycle("active");
    expect(calls).toEqual(["subscribe accelerometer 16667us 100ms", "pause", "resume"]);
    expect(subscription.active).toBe(true);
    sensors.close();
    expect(lifecycleListeners()).toBe(0);
    setLifecycle("background");
    expect(calls).toEqual(["subscribe accelerometer 16667us 100ms", "pause", "resume", "shutdown"]);
  });

  test("a library that opens while the app is not active pauses with its first call", async () => {
    const { sensors, calls } = harness({ lifecycle: "inactive", answers: [1] });
    await sensors.subscribe("light", () => {});
    expect(calls).toEqual(["subscribe light 16667us 100ms", "pause"]);
  });

  test("with background: \"run\" the sensors keep running whatever the app's lifecycle", async () => {
    const { sensors, calls, setLifecycle, lifecycleListeners } = harness({ background: "run", answers: [1] });
    await sensors.subscribe("stepCounter", () => {});
    setLifecycle("background");
    await Promise.resolve();
    expect(lifecycleListeners()).toBe(0);
    expect(calls).toEqual(["subscribe stepCounter 16667us 100ms"]);
    expect(() => createSensorsPlugin({ background: "stop" as "run" })).toThrow('background must be "pause" or "run" (got stop)');
  });

  test("the plugin pauses its library while the app is not active, unless created with background: \"run\"", async () => {
    /** The plugin's setup over a scripted library and app; what it asks of the library. */
    async function inBackground(plugin: TarvePlugin) {
      const calls: string[] = [];
      const lifecycleListeners = new Set<(state: AppLifecycleState) => void>();
      const symbols = {
        sensors_abi_version: () => SENSORS_ABI_VERSION,
        sensors_init: () => 0,
        sensors_subscribe: async (kind: number) => { calls.push(`subscribe ${SENSOR_KINDS[kind]}`); return 1; },
        sensors_pause: async () => { calls.push("pause"); },
        sensors_resume: async () => { calls.push("resume"); },
        sensors_shutdown: () => { calls.push("shutdown"); },
      };
      const ctx = {
        loadLibrary: () => ({ symbols }),
        emitAddress: () => 0n,
        events: () => ({ on: () => () => {} }),
        onClosed: () => () => {},
        app: {
          onLifecycleChange(listener: (state: AppLifecycleState) => void) {
            lifecycleListeners.add(listener);
            queueMicrotask(() => listener("active"));
            return () => { lifecycleListeners.delete(listener); };
          },
        },
      } as unknown as PluginContext;
      const sensors = await plugin.setup(ctx) as Pick<Sensors, "subscribe">;
      await sensors.subscribe("light", () => {});
      for (const listener of [...lifecycleListeners]) listener("background");
      await Promise.resolve();
      return calls;
    }
    expect(await inBackground(sensorsPlugin)).toEqual(["subscribe light", "pause"]);
    expect(await inBackground(createSensorsPlugin({ background: "run" }))).toEqual(["subscribe light"]);
  });

  test("a sensor that fails ends its subscription and reaches onError", async () => {
    const { sensors, emit } = harness({ answers: [4, 5] });
    const errors: Error[] = [];
    const withHandler = await sensors.subscribe("proximity", () => {}, { onError: error => { errors.push(error); } });
    const without = await sensors.subscribe("light", () => {});
    emit("sensors.error", errorEvent(4, "iio-sensor-proxy went away"));
    expect(withHandler.active).toBe(false);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(SensorError);
    expect(errors[0]!.message).toBe("iio-sensor-proxy went away");
    expect((errors[0] as SensorError).kind).toBe("proximity");
    // No onError: the plugin host reports it (onError of createApp, source "plugin").
    expect(() => emit("sensors.error", errorEvent(5, "gone"))).toThrow("gone");
    expect(without.active).toBe(false);
  });

  test("a missing sensor rejects with the platform's reason", async () => {
    const { sensors } = harness({ answers: ["this device has no gyroscope sensor"] });
    const error = await sensors.subscribe("gyroscope", () => {}).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(SensorError);
    expect((error as Error).message).toBe("this device has no gyroscope sensor");
  });

  test("a sensor behind a permission asks through the app, then subscribes", async () => {
    const granted = harness({ answers: ["permission:ACTIVITY_RECOGNITION", 6] });
    await granted.sensors.subscribe("stepCounter", () => {});
    expect(granted.calls).toEqual([
      "subscribe stepCounter 16667us 100ms",
      "requestPermissions ACTIVITY_RECOGNITION",
      "subscribe stepCounter 16667us 100ms permitted",
    ]);

    const denied = harness({ answers: ["permission:ACTIVITY_RECOGNITION"], permission: "denied" });
    const error = await denied.sensors.subscribe("stepCounter", () => {}).catch((caught: unknown) => caught) as SensorError;
    expect(error).toBeInstanceOf(SensorError);
    expect(error.permission).toBe("ACTIVITY_RECOGNITION");
    expect(error.message).toBe("stepCounter needs the ACTIVITY_RECOGNITION permission, which is denied (the app declares it in package.json tarve.android.permissions)");
    expect(denied.calls).toEqual(["subscribe stepCounter 16667us 100ms", "requestPermissions ACTIVITY_RECOGNITION"]);
  });

  test("a runtime or target without the library says so for every kind", async () => {
    const { sensors } = harness({ openError: new PluginFfiUnsupportedError("Plugin @tarve/plugin-sensors has no native library for darwin-arm64") });
    const availability = await sensors.availability();
    const reason = "@tarve/plugin-sensors is not available here: Plugin @tarve/plugin-sensors has no native library for darwin-arm64";
    for (const kind of SENSOR_KINDS) expect(availability[kind]).toEqual({ available: false, reason });
    const error = await sensors.subscribe("light", () => {}).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(SensorError);
    expect((error as Error).message).toBe(reason);
  });

  test("a library that fails to load is an error, not an unavailable sensor", async () => {
    const { sensors } = harness({ openError: new Error("native library not found: x.dll. Build it first") });
    await expect(sensors.availability()).rejects.toThrow("native library not found");
  });

  test("bad arguments throw before anything opens", async () => {
    const { sensors, opens } = harness();
    await expect(sensors.subscribe("barometer" as "light", () => {})).rejects.toThrow("unknown sensor kind barometer");
    await expect(sensors.subscribe("light", undefined as never)).rejects.toThrow("needs a listener function");
    await expect(sensors.subscribe("light", () => {}, { rateHz: 0 })).rejects.toThrow("rateHz must be a positive number");
    await expect(sensors.subscribe("light", () => {}, { batchMs: -1 })).rejects.toThrow("batchMs must be 0 or more");
    expect(opens()).toBe(0);
  });

  test("closing stops the library and ends every subscription; a subscribe that lands after it is undone", async () => {
    const { sensors, calls, listening } = harness({ answers: [1, 2] });
    const subscription = await sensors.subscribe("light", () => {});
    const late = sensors.subscribe("compass", () => {});
    sensors.close();
    expect(subscription.active).toBe(false);
    expect(listening()).toEqual([]);
    await expect(late).rejects.toThrow("the app has closed");
    expect(calls).toEqual(["subscribe light 16667us 100ms", "subscribe compass 16667us 100ms", "shutdown", "unsubscribe 2"]);
    await expect(sensors.availability()).rejects.toThrow("the app has closed");
  });
});
