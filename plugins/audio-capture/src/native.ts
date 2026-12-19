// The C ABI of native/src/lib.rs and the helpers that read its answers.

/** native/src/lib.rs ABI_VERSION. */
export const NATIVE_ABI_VERSION = 1;

export const SYMBOLS = {
  ac_abi_version: { args: [], returns: "u32" },
  ac_init: { args: ["ptr"], returns: "i32" },
  ac_backend: { args: ["buffer", "u32"], returns: "i32" },
  ac_error: { args: ["buffer", "u32"], returns: "i32" },
  ac_permission: { args: [], returns: "i32" },
  ac_devices: { args: ["buffer", "u32"], returns: "i32" },
  ac_watch: { args: ["i32"], returns: "i32" },
  ac_open: { args: ["buffer", "buffer", "buffer", "u32"], returns: "i32" },
  ac_deliver: { args: ["u32", "i32", "i32"], returns: "i32" },
  ac_start: { args: ["u32"], returns: "i32" },
  ac_pause: { args: ["u32"], returns: "i32" },
  ac_stop: { args: ["u32"], returns: "i32" },
  ac_close: { args: ["u32"], returns: "i32" },
  ac_read: { args: ["u32", "buffer", "u32", "buffer"], returns: "i32" },
  ac_stats: { args: ["u32", "buffer"], returns: "i32" },
  ac_record: { args: ["u32", "buffer"], returns: "i32" },
  ac_record_stop: { args: ["u32", "buffer"], returns: "i32" },
  ac_fake: { args: ["i32"], returns: "i32" },
  ac_fake_push: { args: ["u32", "buffer", "u32"], returns: "i32" },
  ac_fake_fail: { args: ["u32"], returns: "i32" },
  ac_fake_plug: { args: ["i32"], returns: "i32" },
  ac_test_emit_address: { args: [], returns: "u64" },
  ac_test_open_streams: { args: [], returns: "i32" },
  ac_test_take: { args: ["buffer", "u32"], returns: "i32" },
} as const;

/** The plugin's event channel (`ctx.events`); payload: kind u8, stream id u32 LE, then kind data. */
export const CHANNEL = "audioCapture.event";
export const EVENT_READY = 1;
export const EVENT_DEVICES = 2;
export const EVENT_ERROR = 3;
export const EVENT_RECORD_ERROR = 4;

/** native/src/pipeline.rs `stat`. */
export const STAT = {
  state: 0,
  frames: 1,
  peak: 2,
  rms: 3,
  captured: 4,
  dropped: 5,
  queued: 6,
  glitches: 7,
  deviceLatencyMs: 8,
  deliveryLatencyMs: 9,
  recorded: 10,
  recordDropped: 11,
  levelFrames: 12,
  channels: 13,
  channelPeak: 14,
  channelRms: 22,
  length: 30,
} as const;

/** native/src/pipeline.rs `State`. */
export const STATES = ["opened", "running", "paused", "stopped", "failed"] as const;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export const cString = (value: string): Uint8Array => encoder.encode(`${value}\0`);

/** txiki.js's FFI takes a `buffer` argument only as a Uint8Array. */
export const bytesOf = (view: ArrayBufferView): Uint8Array => new Uint8Array(view.buffer, view.byteOffset, view.byteLength);

/** Text the library wrote with its "length back, retry when it does not fit" convention. */
export function readText(call: (buffer: Uint8Array, capacity: number) => number, initial = 1024): string {
  let buffer = new Uint8Array(initial);
  for (;;) {
    const length = call(buffer, buffer.length);
    if (length < 0) return "";
    if (length < buffer.length) return decoder.decode(buffer.subarray(0, length));
    buffer = new Uint8Array(length + 1);
  }
}
