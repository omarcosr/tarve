// The C ABI of native/src/lib.rs and the events its hub sends (native/src/hub.rs).
import { quaternionToEuler } from "./orientation";
import type { ScreenOrientation, SensorKind, SensorReading, SensorReadings } from "./types";

/** In the order of native/src/kind.rs: a kind's index is its number in the C ABI. */
export const SENSOR_KINDS = [
  "accelerometer", "gyroscope", "magnetometer", "light", "orientation", "proximity", "stepCounter", "compass", "screenOrientation",
] as const satisfies readonly SensorKind[];

export const SENSORS_ABI_VERSION = 1;

export const SENSORS_SYMBOLS = {
  sensors_abi_version: { args: [], returns: "u32" },
  sensors_init: { args: ["ptr"], returns: "i32" },
  // Asking the platform (D-Bus, WinRT activation, a sensor thread) takes milliseconds: off the UI thread.
  sensors_availability: { args: ["buffer", "u32"], returns: "i32", async: true },
  sensors_subscribe: { args: ["u32", "u32", "u32", "u32", "buffer", "u32"], returns: "i32", async: true },
  sensors_unsubscribe: { args: ["u32"], returns: "i32", async: true },
  // Stopping and starting sensors joins and starts their threads.
  sensors_pause: { args: [], returns: "void", async: true },
  sensors_resume: { args: [], returns: "void", async: true },
  sensors_shutdown: { args: [], returns: "void" },
} as const;

export const READINGS_CHANNEL = "sensors.readings";
export const ERRORS_CHANNEL = "sensors.error";
/** What sensors_subscribe answers, then the permission's name, when a kind needs a permission first. */
export const PERMISSION_PREFIX = "permission:";

/** Bytes of one reading: its time and four values, f64 each. */
const READING_BYTES = 40;

/** `screenOrientation` codes (native/src/kind.rs `screen`). */
const SCREEN: readonly ScreenOrientation[] = ["unknown", "normal", "upside-down", "left-up", "right-up", "face-up", "face-down"];

/** One reading of `kind` from its time and four raw values. */
export function reading<K extends SensorKind>(kind: K, time: number, v: ArrayLike<number>): SensorReadings[K];
export function reading(kind: SensorKind, time: number, v: ArrayLike<number>): SensorReading {
  switch (kind) {
    case "accelerometer": case "gyroscope": case "magnetometer":
      return { time, x: v[0]!, y: v[1]!, z: v[2]! };
    case "light":
      return { time, illuminance: v[0]! };
    case "orientation": {
      const quaternion = [v[0]!, v[1]!, v[2]!, v[3]!] as const;
      return { time, quaternion, ...quaternionToEuler(quaternion) };
    }
    case "proximity":
      return { time, distance: Number.isNaN(v[0]) ? null : v[0]!, near: Number.isNaN(v[1]) ? null : v[1] === 1 };
    case "stepCounter":
      return { time, steps: v[0]! };
    case "compass":
      return { time, heading: v[0]! };
    case "screenOrientation":
      return { time, orientation: SCREEN[v[0]!] ?? "unknown" };
  }
}

/** A `sensors.readings` event: per subscription, `[id u32][count u32]` then `count` × `[time f64][4 × f64]`. */
export function decodeBatch(data: Uint8Array): { id: number; times: Float64Array; values: Float64Array }[] {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const batches: { id: number; times: Float64Array; values: Float64Array }[] = [];
  for (let at = 0; at + 8 <= data.byteLength;) {
    const id = view.getUint32(at, true);
    const count = view.getUint32(at + 4, true);
    at += 8;
    if (at + count * READING_BYTES > data.byteLength) throw new RangeError(`sensors.readings: subscription ${id} claims ${count} readings past the event's end`);
    const times = new Float64Array(count);
    const values = new Float64Array(count * 4);
    for (let index = 0; index < count; index++, at += READING_BYTES) {
      times[index] = view.getFloat64(at, true);
      for (let value = 0; value < 4; value++) values[index * 4 + value] = view.getFloat64(at + 8 + value * 8, true);
    }
    batches.push({ id, times, values });
  }
  return batches;
}

/** A `sensors.error` event: the subscription that ended and why. */
export function decodeError(data: Uint8Array): { id: number; message: string } {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  return { id: view.getUint32(0, true), message: new TextDecoder().decode(data.subarray(4)) };
}
