import { runtimeHost } from "../host";
import type { CanvasBitmapSymbols } from "./binding";

/**
 * The C ABI over a socket: a Bun app on Android runs as a child of the activity, which keeps the
 * window and calls the native library for it (native/src/android/bun_host.rs). Each call is a
 * synchronous request on the inherited fd TARVE_ANDROID_BRIDGE_FD, with the same results as the
 * symbol it stands for, so BunFfiBridge and the OffscreenCanvas engine work unchanged: an
 * OffscreenCanvas's handles hold in the activity's process, whose trees read them.
 */

const OP = {
  abi: 0, start: 1, send: 2, poll: 3, pipeName: 4, lastError: 5, openExternal: 6, join: 7, bytesPut: 8, bytesTake: 9, bytesRelease: 10,
  // native/src/tree/offscreen.rs `remote`.
  canvasNew: 11, canvasDraw: 12, canvasRead: 13, canvasSnapshot: 14, canvasTransfer: 15, canvasPixels: 16, canvasRelease: 17, canvasStats: 18,
  canvasEncode: 19, canvasImageBitmap: 20,
  systemAppearance: 21, contrast: 22, lifecycle: 23,
} as const;

type Symbols = Record<"tarve_start" | "tarve_send" | "tarve_event_pipe_name" | "tarve_poll_events" | "tarve_open_external" | "tarve_last_error" | "tarve_system_appearance" | "tarve_contrast", (buffer: Uint8Array, length: number) => number> & {
  tarve_abi_version(): number; tarve_join(): number; tarve_lifecycle(): number; tarve_allow_foreground(pid: number): number;
  tarve_bytes_put(bytes: Uint8Array, length: number): number; tarve_bytes_take(handle: number, out: Uint8Array, capacity: number): number; tarve_bytes_release(handle: number): number;
} & CanvasBitmapSymbols;

/** A request payload of u32 LE words, then `bytes` in order. */
function payload(words: readonly number[], ...bytes: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(words.length * 4 + bytes.reduce((sum, part) => sum + part.length, 0));
  words.forEach((word, index) => setU32(out, index * 4, word));
  let at = words.length * 4;
  for (const part of bytes) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

/** Blocking reads and writes on the bridge fd; replaced in tests. */
export interface RemoteIo {
  read(target: Uint8Array, offset: number, length: number): number;
  write(source: Uint8Array, offset: number, length: number): number;
}

function setU32(target: Uint8Array, at: number, value: number): void {
  target[at] = value;
  target[at + 1] = value >>> 8;
  target[at + 2] = value >>> 16;
  target[at + 3] = value >>> 24;
}

export function remoteLibrary(fd: number, io: RemoteIo = runtimeHost().blockingFd(fd)): { symbols: Symbols; close(): void } {
  const header = new Uint8Array(8);
  const headerView = new DataView(header.buffer);
  function readExactly(target: Uint8Array): void {
    for (let offset = 0; offset < target.length;) {
      const read = io.read(target, offset, target.length - offset);
      if (read <= 0) throw new Error("The Tarve Android host closed the bridge");
      offset += read;
    }
  }
  /** Sends `op` and the bytes after the header in `out`; the answer's result. Its byte count (`answerLength`) is read next. */
  function exchange(out: Uint8Array, op: number): number {
    out[0] = op;
    setU32(out, 1, out.length - 5);
    for (let offset = 0; offset < out.length;) offset += io.write(out, offset, out.length - offset);
    readExactly(header);
    return headerView.getInt32(0, true);
  }
  const answerLength = (): number => headerView.getUint32(4, true);
  function call(op: number, payload?: Uint8Array): number {
    const out = new Uint8Array(5 + (payload ? payload.length : 0));
    if (payload) out.set(payload, 5);
    const result = exchange(out, op);
    readExactly(new Uint8Array(answerLength()));
    return result;
  }
  /** A call on two u32 arguments; `into`: where the answer's bytes are read, instead of a new array. */
  const words = (op: number, first: number, second: number, into?: Uint8Array): number => {
    const out = new Uint8Array(13);
    setU32(out, 5, first);
    setU32(out, 9, second);
    const result = exchange(out, op);
    const answer = answerLength();
    if (into && answer > into.length) throw new Error("The Tarve Android host answered more bytes than asked for");
    readExactly(into ? into.subarray(0, answer) : new Uint8Array(answer));
    return result;
  };
  // The host fills at most `capacity` bytes, but one when asked for none (bun_host.rs): only the
  // first `capacity` bytes of an answer reach `buffer`.
  const fill = (op: number) => (buffer: Uint8Array, capacity: number): number => {
    const out = new Uint8Array(9);
    setU32(out, 5, capacity);
    const result = exchange(out, op);
    const answer = answerLength();
    if (answer <= capacity && answer <= buffer.length) readExactly(buffer.subarray(0, answer));
    else {
      const bytes = new Uint8Array(answer);
      readExactly(bytes);
      buffer.set(bytes.subarray(0, Math.min(answer, capacity)));
    }
    return result;
  };
  /** A call whose answer goes to `into` (a longer one fails, once read), else comes back. */
  function ask(op: number, request: Uint8Array, into?: Uint8Array): { result: number; answer: Uint8Array } {
    const out = new Uint8Array(5 + request.length);
    out.set(request, 5);
    const result = exchange(out, op);
    const length = answerLength();
    const answer = into && length <= into.length ? into.subarray(0, length) : new Uint8Array(length);
    readExactly(answer);
    if (into && length > into.length) throw new Error("The Tarve Android host answered more bytes than asked for");
    return { result, answer };
  }
  /** The file the last `tarve_canvas_encode` answered, until `tarve_canvas_encoded` takes it. */
  let encoded: Uint8Array | undefined;
  const symbols: Symbols = {
    tarve_abi_version: () => call(OP.abi) >>> 0,
    tarve_start: (buffer, length) => call(OP.start, buffer.subarray(0, length)),
    tarve_send: (buffer, length) => call(OP.send, buffer.subarray(0, length)),
    tarve_poll_events: fill(OP.poll),
    tarve_event_pipe_name: fill(OP.pipeName),
    tarve_last_error: fill(OP.lastError),
    tarve_system_appearance: fill(OP.systemAppearance),
    tarve_contrast: fill(OP.contrast),
    tarve_lifecycle: () => call(OP.lifecycle),
    tarve_open_external: (buffer, length) => call(OP.openExternal, buffer.subarray(0, length)),
    tarve_join: () => call(OP.join),
    // Android has no foreground lock to hand over.
    tarve_allow_foreground: () => 0,
    tarve_bytes_put: (bytes, length) => call(OP.bytesPut, bytes.subarray(0, length)) >>> 0,
    tarve_bytes_take: (handle, out, capacity) => words(OP.bytesTake, handle, capacity, out.subarray(0, capacity)),
    tarve_bytes_release: handle => words(OP.bytesRelease, handle, 0),
    tarve_canvas_bitmap_new: (width, height) => ask(OP.canvasNew, payload([width, height])).result,
    tarve_canvas_bitmap_draw: (bitmap, list, listLength, images, imagesLength, warnings, capacity) =>
      ask(OP.canvasDraw, payload([bitmap, capacity, listLength], list.subarray(0, listLength), images.subarray(0, imagesLength)), warnings.subarray(0, capacity)).result,
    tarve_canvas_bitmap_read: (bitmap, x, y, width, height, out, capacity) => ask(OP.canvasRead, payload([bitmap, x, y, width, height]), out.subarray(0, capacity)).result,
    tarve_canvas_bitmap_snapshot: bitmap => ask(OP.canvasSnapshot, payload([bitmap])).result,
    tarve_canvas_bitmap_transfer: bitmap => ask(OP.canvasTransfer, payload([bitmap])).result,
    tarve_canvas_image_pixels: (image, out, capacity) => ask(OP.canvasPixels, payload([image]), out.subarray(0, capacity)).result,
    tarve_canvas_release: handle => ask(OP.canvasRelease, payload([handle])).result,
    tarve_canvas_stats: out => ask(OP.canvasStats, payload([]), out.subarray(0, 24)).result,
    tarve_canvas_encode: (rgba, length, width, height, type, typeLength, quality) => {
      const number = new Uint8Array(8);
      new DataView(number.buffer).setFloat64(0, quality, true);
      const { result, answer } = ask(OP.canvasEncode, payload([width, height, typeLength], number, type.subarray(0, typeLength), rgba.subarray(0, length)));
      encoded = result >= 0 ? answer : undefined;
      return result;
    },
    tarve_canvas_encoded: (out, capacity) => {
      const file = encoded;
      encoded = undefined;
      if (!file || file.length > capacity) return -1;
      out.set(file);
      return 0;
    },
    tarve_canvas_image_bitmap: (request, requestLength, bytes, bytesLength, size) => {
      const { result, answer } = ask(OP.canvasImageBitmap, payload([requestLength], request.subarray(0, requestLength), bytes.subarray(0, bytesLength)), new Uint8Array(8));
      if (result !== -1) {
        const view = new DataView(answer.buffer, answer.byteOffset, answer.byteLength);
        size[0] = view.getUint32(0, true);
        size[1] = view.getUint32(4, true);
      }
      return result;
    },
  };
  // One connection serves every openLibrary call; it closes when the app exits.
  return { symbols, close() {} };
}
