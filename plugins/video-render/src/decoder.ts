// Reads a video file's frames back as RGBA with the OS decoders (Media Foundation's source reader,
// GStreamer's decodebin): thumbnails, and checking what an encoder wrote.
import { cString, errorBuffer, readCString, readSized, type VideoRenderLibrary } from "./native";

export interface DecodedFrame {
  /** Position in the stream, from 0. */
  index: number;
  /** Presentation time in seconds. */
  time: number;
  width: number;
  height: number;
  /** Top-down RGBA, alpha 255. */
  rgba: Uint8Array;
}

export interface ReadVideoFramesOptions {
  /** The frames to keep, by index; default every frame (each one is width × height × 4 bytes). */
  frames?: readonly number[];
}

export function readVideoFrames(library: VideoRenderLibrary, path: string, options: ReadVideoFramesOptions = {}): DecodedFrame[] {
  const { symbols } = library;
  const wanted = options.frames ? new Set(options.frames) : undefined;
  if (wanted) for (const index of wanted) if (!Number.isInteger(index) || index < 0) throw new RangeError(`Frame indexes are whole numbers from 0 (got ${index})`);
  // Byte buffers read through a DataView: tjs:ffi passes only Uint8Arrays (little-endian targets).
  const size = new Uint8Array(8);
  const error = errorBuffer();
  const handle = symbols.vr_decoder_open(cString(path), size, error, error.length);
  if (!handle) throw new Error(`Cannot read ${path}: ${readCString(error)}`);
  try {
    const sizes = new DataView(size.buffer);
    const width = sizes.getUint32(0, true), height = sizes.getUint32(4, true);
    const last = wanted ? Math.max(-1, ...wanted) : Infinity;
    const rgba = new Uint8Array(width * height * 4);
    const time = new Uint8Array(8);
    const seconds = new DataView(time.buffer);
    const frames: DecodedFrame[] = [];
    for (let index = 0; index <= last; index++) {
      const read = symbols.vr_decoder_read(handle, rgba, rgba.length, time);
      if (read === 0) break;
      if (read < 0) throw new Error(`Cannot read frame ${index} of ${path}: ${readSized((buffer, capacity) => symbols.vr_decoder_error(handle, buffer, capacity))}`);
      if (!wanted || wanted.has(index)) frames.push({ index, time: seconds.getFloat64(0, true), width, height, rgba: rgba.slice() });
    }
    return frames;
  } finally {
    symbols.vr_decoder_close(handle);
  }
}
