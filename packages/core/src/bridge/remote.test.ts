import { expect, spyOn, test } from "bun:test";
import { existsSync } from "node:fs";
import { canvasLibraryPath } from "./binding";
import { nativePath } from "./runtime";
import { remoteLibrary, type RemoteIo } from "./remote";
import { libraryCanvasEngine, type CanvasEngine } from "../canvas-engine";
import { OffscreenCanvas, createImageBitmap } from "../canvas";
import { runtimeHost } from "../host";
import { NATIVE_ABI_VERSION } from "../protocol";

test("remote calls frame requests and copy buffer results as the C ABI does", () => {
  const response = new Uint8Array(8 + 5);
  const view = new DataView(response.buffer);
  view.setInt32(0, 5, true);
  view.setUint32(4, 5, true);
  response.set(new TextEncoder().encode("hello"), 8);
  const written: number[] = [];
  let position = 0;
  const library = remoteLibrary(-1, {
    write(source, offset, length) { written.push(...source.subarray(offset, offset + length)); return length; },
    // One byte at a time: partial reads must be completed.
    read(target, offset) { target[offset] = response[position++]!; return 1; },
  });
  const buffer = new Uint8Array(16);
  expect(library.symbols.tarve_poll_events(buffer, buffer.length)).toBe(5);
  expect(new TextDecoder().decode(buffer.subarray(0, 5))).toBe("hello");
  // op 3 (poll), payload length 4, capacity 16.
  expect(written).toEqual([3, 4, 0, 0, 0, 16, 0, 0, 0]);
});

test("byte handles go over the socket as the host reads them (native/src/android/bun_host.rs)", () => {
  /** The host's answers, in order: a result and its bytes. */
  const answers = [[7, []], [3, [9, 8, 7]], [1, []]] as const;
  const response = answers.flatMap(([result, bytes]) => {
    const header = new Uint8Array(8);
    new DataView(header.buffer).setInt32(0, result, true);
    new DataView(header.buffer).setUint32(4, bytes.length, true);
    return [...header, ...bytes];
  });
  const written: number[] = [];
  let position = 0;
  const library = remoteLibrary(-1, {
    write(source, offset, length) { written.push(...source.subarray(offset, offset + length)); return length; },
    read(target, offset, length) {
      const chunk = response.slice(position, position + length);
      target.set(chunk, offset);
      position += chunk.length;
      return chunk.length;
    },
  });
  expect(library.symbols.tarve_bytes_put(new Uint8Array([1, 2, 3, 4]), 3)).toBe(7);
  const out = new Uint8Array(3);
  expect(library.symbols.tarve_bytes_take(7, out, 3)).toBe(3);
  expect(out).toEqual(new Uint8Array([9, 8, 7]));
  expect(library.symbols.tarve_bytes_release(7)).toBe(1);
  expect(written).toEqual([
    8, 3, 0, 0, 0, 1, 2, 3,
    9, 8, 0, 0, 0, 7, 0, 0, 0, 3, 0, 0, 0,
    10, 8, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0,
  ]);
});

/** A bridge whose host gives `answers` (a result and its bytes) in order. */
function answering(answers: [number, number[]][]) {
  const response = answers.flatMap(([result, bytes]) => {
    const header = new Uint8Array(8);
    new DataView(header.buffer).setInt32(0, result, true);
    new DataView(header.buffer).setUint32(4, bytes.length, true);
    return [...header, ...bytes];
  });
  let position = 0;
  return remoteLibrary(-1, {
    write: (_, __, length) => length,
    read(target, offset, length) {
      const chunk = response.slice(position, position + length);
      target.set(chunk, offset);
      position += chunk.length;
      return chunk.length;
    },
  });
}

test("a filling call keeps only the capacity of a longer answer and reads all of it", () => {
  // bun_host.rs answers one byte for a capacity of 0.
  const library = answering([[9, [1, 2, 3, 4, 5, 6]], [0, [7]], [5, []]]);
  const buffer = new Uint8Array(8).fill(0xaa);
  expect(library.symbols.tarve_poll_events(buffer, 4)).toBe(9);
  expect(buffer).toEqual(new Uint8Array([1, 2, 3, 4, 0xaa, 0xaa, 0xaa, 0xaa]));
  expect(library.symbols.tarve_last_error(buffer, 0)).toBe(0);
  expect(buffer).toEqual(new Uint8Array([1, 2, 3, 4, 0xaa, 0xaa, 0xaa, 0xaa]));
  expect(library.symbols.tarve_abi_version()).toBe(5);
});

test("taking more bytes of a handle than asked for fails", () => {
  const library = answering([[4, [1, 2, 3, 4]]]);
  expect(() => library.symbols.tarve_bytes_take(7, new Uint8Array(8), 3)).toThrow("The Tarve Android host answered more bytes than asked for");
});

test("a closed bridge fails instead of hanging", () => {
  const library = remoteLibrary(-1, { write: (_, __, length) => length, read: () => 0 });
  expect(() => library.symbols.tarve_abi_version()).toThrow("closed the bridge");
});

/**
 * The activity's end of the socket (native/src/android/bun_host.rs) serving OffscreenCanvas ops
 * as native/src/tree/offscreen.rs `remote` reads them, with `engine` (this process's library) in
 * its place: the ops it served, in order.
 */
function canvasHost(engine: CanvasEngine): { io: RemoteIo; served: number[] } {
  const served: number[] = [];
  /** The bytes of each bitmap's and image's pixels, which `pixels` answers whole. */
  const sizes = new Map<number, number>();
  const encoder = new TextEncoder(), decoder = new TextDecoder();
  let lastError = new Uint8Array(0);
  let request: number[] = [], answers: number[] = [];
  function serve(op: number, payload: Uint8Array): [number, Uint8Array] {
    const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength), word = (at: number) => view.getUint32(at, true);
    const sized = (handle: number, bytes: number): [number, Uint8Array] => (sizes.set(handle, bytes), [handle, new Uint8Array(0)]);
    switch (op) {
      case 0: return [NATIVE_ABI_VERSION, new Uint8Array(0)];
      case 5: return [lastError.length, lastError.subarray(0, word(0))];
      case 11: return sized(engine.create(word(0), word(4)), word(0) * word(4) * 4);
      case 12: {
        const length = word(8), warnings = encoder.encode(engine.draw(word(0), payload.subarray(12, 12 + length), decoder.decode(payload.subarray(12 + length)))).subarray(0, word(4));
        return [warnings.length, warnings];
      }
      case 13: return [0, engine.read(word(0), view.getInt32(4, true), view.getInt32(8, true), word(12), word(16))];
      case 14: return sized(engine.snapshot(word(0)), sizes.get(word(0))!);
      case 15: return sized(engine.transfer(word(0)), sizes.get(word(0))!);
      case 16: return [0, engine.pixels(word(0), sizes.get(word(0)) ?? 0)];
      case 17: engine.release(word(0)); return [Number(sizes.delete(word(0))), new Uint8Array(0)];
      case 18: {
        const { bitmaps, images, bytes } = engine.stats(), out = new Uint8Array(24), stats = new DataView(out.buffer);
        [bitmaps, images, bytes].forEach((value, index) => stats.setFloat64(index * 8, value, true));
        return [0, out];
      }
      case 19: {
        const type = decoder.decode(payload.subarray(20, 20 + word(8)));
        const file = engine.encode(payload.subarray(20 + word(8)), word(0), word(4), type, view.getFloat64(12, true));
        return [file.length, file];
      }
      case 20: {
        const { handle, width, height } = engine.imageBitmap(decoder.decode(payload.subarray(4, 4 + word(0))), payload.subarray(4 + word(0)));
        const size = new Uint8Array(8);
        new DataView(size.buffer).setUint32(0, width, true);
        new DataView(size.buffer).setUint32(4, height, true);
        sizes.set(handle, width * height * 4);
        return [handle, size];
      }
      default: throw new Error(`op ${op} is not the canvas's`);
    }
  }
  const io: RemoteIo = {
    write(source, offset, length) {
      request.push(...source.subarray(offset, offset + length));
      const frame = Uint8Array.from(request);
      const payloadLength = frame.length >= 5 ? new DataView(frame.buffer).getUint32(1, true) : Infinity;
      if (frame.length < 5 + payloadLength) return length;
      request = [];
      served.push(frame[0]!);
      let result: number, bytes: Uint8Array;
      try {
        [result, bytes] = serve(frame[0]!, frame.subarray(5, 5 + payloadLength));
      } catch (error) {
        lastError = encoder.encode(error instanceof Error ? error.message : String(error));
        [result, bytes] = [-1, new Uint8Array(0)];
      }
      const header = new DataView(new ArrayBuffer(8));
      header.setInt32(0, result, true);
      header.setUint32(4, bytes.length, true);
      answers.push(...new Uint8Array(header.buffer), ...bytes);
      return length;
    },
    read(target, offset, length) {
      const chunk = answers.slice(0, length);
      target.set(chunk, offset);
      answers = answers.slice(chunk.length);
      return chunk.length;
    },
  };
  return { io, served };
}

// Unit-test jobs run before `build:native`; the in-process side draws with the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

test.skipIf(!hasNative)("with Bun on Android an OffscreenCanvas draws over the bridge, its handles the activity's", async () => {
  const inProcess = libraryCanvasEngine(canvasLibraryPath());
  // Bound here, before the child's side plays Android.
  inProcess.stats();
  const host = canvasHost(inProcess);
  const platform = Object.getOwnPropertyDescriptor(process, "platform")!;
  const fd = process.env.TARVE_ANDROID_BRIDGE_FD;
  const blockingFd = spyOn(runtimeHost(), "blockingFd").mockReturnValue(host.io as ReturnType<ReturnType<typeof runtimeHost>["blockingFd"]>);
  const warn = spyOn(console, "warn").mockImplementation(() => {});
  // On Android `canvasEngine()` is the engine of the library android-build.ts's #tarve/runtime
  // names; this one has no Android target, so that engine goes where @tarve/headless puts its own.
  const slot = ((globalThis as Record<symbol, { engine?: CanvasEngine } | undefined>)[Symbol.for("tarve.canvasEngine")] ??= {});
  const previous = slot.engine;
  try {
    Object.defineProperty(process, "platform", { ...platform, value: "android" });
    process.env.TARVE_ANDROID_BRIDGE_FD = "3";
    const remote = slot.engine = libraryCanvasEngine("Bun on Android");
    const canvas = new OffscreenCanvas(4, 4), ctx = canvas.getContext("2d");
    ctx.fillStyle = "#0000ff";
    ctx.fillRect(0, 0, 4, 2);
    const frame = canvas.transferToImageBitmap();
    // The host's image, drawn on its bitmap by handle.
    ctx.drawImage(frame, 0, 2);
    ctx.drawImage("no such image.png", 0, 0);
    const column = ctx.getImageData(0, 0, 1, 4).data;
    expect([...column]).toEqual([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 255, 255]);
    expect(String(warn.mock.calls[0]?.[0])).toContain("no such image.png");
    const decoded = await createImageBitmap(await canvas.convertToBlob());
    expect([decoded.width, decoded.height]).toEqual([4, 4]);
    ctx.drawImage(decoded, 0, -2);
    expect([...ctx.getImageData(0, 0, 1, 1).data]).toEqual([0, 0, 255, 255]);
    expect(remote.stats()).toEqual(inProcess.stats());
    const bitmap = remote.create(1, 1), image = remote.snapshot(bitmap);
    expect([...remote.pixels(image, 4)]).toEqual([0, 0, 0, 0]);
    remote.release(image);
    remote.release(bitmap);
    // The host's error, as tarve_last_error answers it over the bridge.
    expect(() => remote.pixels(image, 4)).toThrow(`No canvas bitmap ${image}: never made, or released`);
    frame.close();
    decoded.close();
    expect(blockingFd).toHaveBeenCalledWith(3);
    expect(new Set(host.served)).toEqual(new Set([0, 5, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20]));
  } finally {
    Object.defineProperty(process, "platform", platform);
    if (fd === undefined) delete process.env.TARVE_ANDROID_BRIDGE_FD;
    else process.env.TARVE_ANDROID_BRIDGE_FD = fd;
    slot.engine = previous;
    blockingFd.mockRestore();
    warn.mockRestore();
  }
});
