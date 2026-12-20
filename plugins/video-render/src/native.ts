// The C ABI of native/src/lib.rs: the OS encoders (Media Foundation, GStreamer) and decoders.
import type { PluginLibrary } from "@tarve/core";

export const NATIVE_ABI_VERSION = 1;

export const VIDEO_RENDER_SYMBOLS = {
  vr_abi_version: { args: [], returns: "u32" },
  vr_probe: { args: ["buffer", "u32"], returns: "i32" },
  vr_encoder_open: { args: ["buffer", "u32", "u32", "u32", "u32", "u32", "u32", "u32", "buffer", "u32"], returns: "ptr" },
  vr_encoder_element: { args: ["ptr", "buffer", "u32"], returns: "i32" },
  vr_encoder_write: { args: ["ptr", "buffer", "u32"], returns: "i32" },
  vr_encoder_error: { args: ["ptr", "buffer", "u32"], returns: "i32" },
  vr_encoder_finish: { args: ["ptr", "buffer", "u32"], returns: "i32" },
  vr_encoder_abort: { args: ["ptr"] },
  vr_decoder_open: { args: ["buffer", "buffer", "buffer", "u32"], returns: "ptr" },
  vr_decoder_read: { args: ["ptr", "buffer", "u32", "buffer"], returns: "i32" },
  vr_decoder_error: { args: ["ptr", "buffer", "u32"], returns: "i32" },
  vr_decoder_close: { args: ["ptr"] },
} as const;

export type VideoRenderLibrary = PluginLibrary<typeof VIDEO_RENDER_SYMBOLS>;

/** The codes vr_encoder_open takes. */
export const CONTAINER_CODES = { mp4: 0, webm: 1 } as const;
export const CODEC_CODES = { h264: 0, vp9: 1, vp8: 2 } as const;

const ERROR_BYTES = 2048;

/** NUL-terminated UTF-8 bytes of `text`, as a `buffer` argument. */
export function cString(text: string): Uint8Array {
  const bytes = new TextEncoder().encode(text);
  const out = new Uint8Array(bytes.length + 1);
  out.set(bytes);
  return out;
}

/** The text a call wrote into `buffer`, up to its NUL. */
export function readCString(buffer: Uint8Array): string {
  const end = buffer.indexOf(0);
  return new TextDecoder().decode(end < 0 ? buffer : buffer.subarray(0, end));
}

/** A buffer the library writes an error message into. */
export function errorBuffer(): Uint8Array {
  return new Uint8Array(ERROR_BYTES);
}

/** A text the library writes into a buffer it sizes by its return value: called again with room for it. */
export function readSized(call: (buffer: Uint8Array, capacity: number) => number): string {
  let buffer = new Uint8Array(1024);
  let length = call(buffer, buffer.length);
  if (length > buffer.length) {
    buffer = new Uint8Array(length);
    length = call(buffer, buffer.length);
  }
  if (length < 0) throw new Error("@tarve/plugin-video-render: the native library could not answer");
  return new TextDecoder().decode(buffer.subarray(0, length));
}
