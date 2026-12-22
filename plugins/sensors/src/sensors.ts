// The plugin's logic over its native library: subscriptions, batches decoded into readings,
// permissions, errors, and the sensors paused while the app is not active. The library
// opens on first use, so an app that installs the plugin and never asks for a sensor loads
// nothing.
import { PluginFfiUnsupportedError, type AppLifecycleState, type PermissionState } from "@tarve/core";
import { decodeBatch, decodeError, PERMISSION_PREFIX, reading, SENSOR_KINDS } from "./native";
import type { SensorAvailability, SensorInfo, SensorKind, SensorReadings, Sensors, SensorSubscription, SubscribeOptions } from "./types";

/** The library's calls, as src/plugin.ts binds them. */
export interface SensorsNative {
  /** The JSON sensors_availability writes. */
  availability(): Promise<string>;
  /** A subscription id (≥ 1), or the reason it cannot (`permission:<NAME>` when it needs one first). */
  subscribe(kind: number, intervalUs: number, batchMs: number, permitted: boolean): Promise<number | string>;
  unsubscribe(id: number): Promise<void>;
  /** Stops every sensor and the batching thread; subscriptions stay. */
  pause(): Promise<void>;
  /** Starts the subscriptions' sensors again. */
  resume(): Promise<void>;
  /** Ends every subscription and stops every sensor and thread. */
  shutdown(): void;
}

export interface SensorsHost {
  /** Opens the library; called once, at the first availability or subscribe. */
  open(): SensorsNative;
  /** The library's events on `channel` (`ctx.events`). */
  events(channel: string, listener: (data: Uint8Array) => void): () => void;
  /** The app's runtime permission flow (`app.requestPermissions`). */
  requestPermissions(names: readonly string[]): Promise<Record<string, PermissionState>>;
  /** `app.onLifecycleChange`: the app's lifecycle right after the call, then each change. */
  onLifecycleChange(listener: (state: AppLifecycleState) => void): () => void;
  /** A listener threw outside a library event (`app.reportError`). */
  report(error: unknown): void;
}

/** The plugin's options (`createSensorsPlugin`). */
export interface SensorsOptions {
  /**
   * `"pause"` (default): every sensor stops while `app.lifecycle()` is not `"active"`, and starts
   * again when it is. `"run"`: sensors keep running, for an app that keeps working in the
   * background (`app.keepAlive`).
   */
  background?: "pause" | "run";
}

/** A sensor is missing, refused to start, or its permission was denied (`permission`). */
export class SensorError extends Error {
  override readonly name = "SensorError";
  constructor(readonly kind: SensorKind, message: string, readonly permission?: string) {
    super(message);
  }
}

const DEFAULT_RATE_HZ = 60;
const DEFAULT_BATCH_MS = 100;
const MAX_U32 = 0xffffffff;

interface Entry {
  readonly kind: SensorKind;
  readonly listener: (readings: readonly SensorReadings[SensorKind][]) => void;
  readonly onError: ((error: Error) => void) | undefined;
  active: boolean;
  /** Batches that came before subscribe answered, until handed over. */
  held: Batch[] | undefined;
}

type Batch = ReturnType<typeof decodeBatch>[number];

export function createSensors(host: SensorsHost, background: NonNullable<SensorsOptions["background"]> = "pause"): Sensors & { close(): void } {
  let opened: { native: SensorsNative } | { failure: unknown } | undefined;
  const offs: (() => void)[] = [];
  const entries = new Map<number, Entry>();
  // Ids come in increasing order: a batch for an id above the last one known belongs to a
  // subscription whose answer has not arrived yet, one at or below it to an ended one.
  let lastId = 0;
  const early = new Map<number, Batch[]>();
  /** Why a subscription whose answer has not arrived yet ended. */
  const failedEarly = new Map<number, string>();
  let closed = false;

  const deliver = (entry: Entry, batch: Batch) => {
    const readings = Array.from(batch.times, (time, index) => reading(entry.kind, time, batch.values.subarray(index * 4, index * 4 + 4)));
    entry.listener(readings);
  };

  /** Hands over `entry`'s held batches, each as `onReadings` does; the first error, after all. */
  const deliverHeld = (entry: Entry): unknown => {
    const held = entry.held!;
    entry.held = undefined;
    let failure: unknown;
    for (const batch of held) {
      if (!entry.active) break;
      try { deliver(entry, batch); } catch (error) { failure ??= error; }
    }
    return failure;
  };

  const onReadings = (data: Uint8Array) => {
    let failure: unknown;
    for (const batch of decodeBatch(data)) {
      const entry = entries.get(batch.id);
      if (!entry) {
        if (batch.id > lastId) early.set(batch.id, [...early.get(batch.id) ?? [], batch]);
        continue;
      }
      // Events come after the caller's code that awaited subscribe, as the timer does.
      if (entry.held) {
        const failed = deliverHeld(entry);
        failure ??= failed;
        if (!entry.active) continue;
      }
      // One listener's error does not cost the others their readings.
      try { deliver(entry, batch); } catch (error) { failure ??= error; }
    }
    if (failure !== undefined) throw failure;
  };

  const onError = (data: Uint8Array) => {
    const { id, message } = decodeError(data);
    const entry = entries.get(id);
    if (!entry) {
      if (id > lastId) failedEarly.set(id, message);
      return;
    }
    entry.active = false;
    entries.delete(id);
    const error = new SensorError(entry.kind, message);
    if (!entry.onError) throw error;
    entry.onError(error);
  };

  const native = (): SensorsNative => {
    if (closed) throw new Error("@tarve/plugin-sensors: the app has closed");
    if (!opened) {
      try {
        const lib = host.open();
        opened = { native: lib };
        offs.push(host.events("sensors.readings", onReadings), host.events("sensors.error", onError));
        if (background === "pause") {
          // No sensor runs while the app is not active; subscriptions wait for it.
          let running = true;
          offs.push(host.onLifecycleChange(state => {
            if ((state === "active") === running) return;
            running = !running;
            void (running ? lib.resume() : lib.pause());
          }));
        }
      } catch (failure) {
        opened = { failure };
      }
    }
    if ("failure" in opened) throw opened.failure;
    return opened.native;
  };

  /** Why this platform has no sensors for the plugin, when the runtime or target has no library. */
  const unsupported = (): string | undefined => {
    try {
      native();
      return undefined;
    } catch (error) {
      if (error instanceof PluginFfiUnsupportedError) return `@tarve/plugin-sensors is not available here: ${error.message}`;
      throw error;
    }
  };

  return {
    async availability() {
      const reason = unsupported();
      if (reason !== undefined) {
        return Object.fromEntries(SENSOR_KINDS.map(kind => [kind, { available: false, reason }])) as unknown as SensorAvailability;
      }
      const parsed = JSON.parse(await native().availability()) as Record<string, SensorInfo>;
      return Object.fromEntries(SENSOR_KINDS.map(kind => [kind, parsed[kind] ?? { available: false, reason: "unknown to this native library" }])) as unknown as SensorAvailability;
    },

    async subscribe<K extends SensorKind>(kind: K, listener: (readings: readonly SensorReadings[K][]) => void, options: SubscribeOptions = {}): Promise<SensorSubscription> {
      const index = SENSOR_KINDS.indexOf(kind as (typeof SENSOR_KINDS)[number]);
      if (index < 0) throw new TypeError(`@tarve/plugin-sensors: unknown sensor kind ${String(kind)} (one of ${SENSOR_KINDS.join(", ")})`);
      if (typeof listener !== "function") throw new TypeError("@tarve/plugin-sensors: subscribe needs a listener function");
      const { rateHz = DEFAULT_RATE_HZ, batchMs = DEFAULT_BATCH_MS, onError: errorListener } = options;
      if (!(rateHz > 0) || !Number.isFinite(rateHz)) throw new RangeError("@tarve/plugin-sensors: rateHz must be a positive number");
      if (!(batchMs >= 0) || !Number.isFinite(batchMs)) throw new RangeError("@tarve/plugin-sensors: batchMs must be 0 or more");
      if (errorListener !== undefined && typeof errorListener !== "function") throw new TypeError("@tarve/plugin-sensors: onError must be a function");
      const reason = unsupported();
      if (reason !== undefined) throw new SensorError(kind, reason);
      const lib = native();
      const intervalUs = Math.min(MAX_U32, Math.max(1, Math.round(1e6 / rateHz)));
      const batch = Math.min(MAX_U32, Math.round(batchMs));
      let answer = await lib.subscribe(index, intervalUs, batch, false);
      if (typeof answer === "string" && answer.startsWith(PERMISSION_PREFIX)) {
        const permission = answer.slice(PERMISSION_PREFIX.length);
        const state = (await host.requestPermissions([permission]))[permission];
        if (state !== "granted") {
          throw new SensorError(kind, `${kind} needs the ${permission} permission, which is ${state ?? "denied"} (the app declares it in package.json tarve.android.permissions)`, permission);
        }
        answer = await native().subscribe(index, intervalUs, batch, true);
      }
      if (typeof answer === "string") throw new SensorError(kind, answer);
      const id = answer;
      lastId = Math.max(lastId, id);
      const entry: Entry = { kind, listener: listener as Entry["listener"], onError: errorListener, active: true, held: undefined };
      if (closed) {
        void lib.unsubscribe(id).catch(() => undefined);
        throw new Error("@tarve/plugin-sensors: the app has closed");
      }
      // The sensor failed before this answer came: the subscription ended with it.
      const failure = failedEarly.get(id);
      if (failure !== undefined) {
        failedEarly.delete(id);
        early.delete(id);
        throw new SensorError(kind, failure);
      }
      entries.set(id, entry);
      const waiting = early.get(id);
      early.delete(id);
      // Readings that came before the id: once the caller has its subscription, or with the next batch.
      if (waiting) {
        entry.held = waiting;
        setTimeout(() => {
          if (!entry.held) return;
          const failure = deliverHeld(entry);
          if (failure !== undefined) host.report(failure);
        }, 0);
      }
      return {
        kind,
        get active() { return entry.active; },
        async unsubscribe() {
          if (!entry.active) return;
          entry.active = false;
          entries.delete(id);
          await lib.unsubscribe(id);
        },
      };
    },

    close() {
      if (closed) return;
      closed = true;
      for (const entry of entries.values()) entry.active = false;
      entries.clear();
      early.clear();
      failedEarly.clear();
      for (const off of offs.splice(0)) off();
      if (opened && "native" in opened) opened.native.shutdown();
    },
  };
}
