import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { serializeImageSource, type ImageSource } from "../components/image";
import { NativeBytes, rawBytePayloads, setRawBytePayloads, takeEventBytes, type ByteHandles } from "./bytes";

// Image sources serialized for a bridge with byte handles, as BunFfiBridge has the app do.
const previous = rawBytePayloads();
beforeAll(() => setRawBytePayloads(true));
afterAll(() => setRawBytePayloads(previous));
import { BunFfiBridge, drainNativeEvents } from "./index";
import { NativeEventReader } from "./events";
import { openLibrary } from "./binding";
import { nativePath } from "./runtime";
import { decodeWire, encodeCommand, encodeDocument, WireWriter } from "./wire";

/** Native's byte handles, recorded: what was put under each, and what was released. */
function recordingHandles() {
  const held = new Map<number, Uint8Array>();
  const puts: Uint8Array[] = [];
  const released: number[] = [];
  const handles: ByteHandles = {
    put(bytes) {
      puts.push(bytes.slice());
      held.set(puts.length, bytes.slice());
      return puts.length;
    },
    take(handle, length) {
      const bytes = held.get(handle);
      if (!bytes || bytes.length !== length) throw new Error(`no ${length} bytes under ${handle}`);
      held.delete(handle);
      return bytes;
    },
    release(handle) {
      released.push(handle);
      held.delete(handle);
    },
  };
  return { handles, held, puts, released };
}

function pattern(length: number): Uint8Array<ArrayBuffer> {
  return Uint8Array.from({ length }, (_, index) => (index * 31 + 7) & 255);
}

const imageCommand = (source: ImageSource): NativeCommand => {
  const serialized = serializeImageSource(source);
  if (!("image" in serialized)) throw new Error("not bytes");
  return { type: "mutate", mutations: [{ type: "create", node: { id: "photo", kind: "image", style: {}, children: [], image: serialized.image } }] };
};

const imageData = (frame: Uint8Array) =>
  ((decodeWire(frame) as Extract<NativeCommand, { type: "mutate" }>).mutations[0] as { node: { image: { data: unknown } } }).node.image.data;

describe("image bytes in a frame", () => {
  test("go into native once per source object, by handle, byte for byte", () => {
    const { handles, puts } = recordingHandles();
    const writer = new WireWriter();
    writer.byteHandles = handles;
    const rgba = pattern(64 * 64 * 4);
    const source = { rgba, width: 64, height: 64 };
    expect(imageData(encodeCommand(imageCommand(source), writer).frame().slice())).toBe(1);
    expect(puts).toEqual([rgba]);
    // Mounted again: the same source names the handle it already has.
    expect(imageData(encodeCommand(imageCommand(source), writer).frame().slice())).toBe(1);
    const encoded = { bytes: pattern(1000), mediaType: "image/png" };
    expect(imageData(encodeCommand(imageCommand(encoded), writer).frame().slice())).toBe(2);
    expect(puts).toEqual([rgba, encoded.bytes]);
  });

  test("are what the source held when it was rendered, not what its array holds later", () => {
    const { handles, puts } = recordingHandles();
    const writer = new WireWriter();
    writer.byteHandles = handles;
    const rgba = new Uint8Array([1, 2, 3, 4]);
    const command = imageCommand({ rgba, width: 1, height: 1, cacheKey: "live" });
    rgba[0] = 9;
    encodeCommand(command, writer);
    expect(puts).toEqual([new Uint8Array([1, 2, 3, 4])]);
  });

  test("are serialized as base64 for a bridge with TARVE_WIRE=json, as a payload for one with byte handles", () => {
    const saved = process.env.TARVE_WIRE;
    try {
      process.env.TARVE_WIRE = "json";
      new BunFfiBridge();
      expect(serializeImageSource(new Uint8Array([1, 2, 3]))).toMatchObject({ image: { data: "AQID" } });
      delete process.env.TARVE_WIRE;
      new BunFfiBridge();
      expect((serializeImageSource(new Uint8Array([1, 2, 3])) as { image: { data: unknown } }).image.data).toBeInstanceOf(NativeBytes);
    } finally {
      if (saved === undefined) delete process.env.TARVE_WIRE;
      else process.env.TARVE_WIRE = saved;
      setRawBytePayloads(true);
    }
  });

  test("go as base64 where nothing takes byte handles (TARVE_WIRE=json, a writer without a library)", () => {
    const command = imageCommand({ rgba: new Uint8Array([255, 0, 0, 255]), width: 1, height: 1 });
    expect(imageData(encodeCommand(command).frame().slice())).toBe("/wAA/w==");
    expect(JSON.parse(JSON.stringify(command)).mutations[0].node.image.data).toBe("/wAA/w==");
  });
});

describe("bytes sent once (fonts, the window icon, secureStore data)", () => {
  test("are put for the frame that carries them and released once native read it", () => {
    const { handles, held, puts, released } = recordingHandles();
    const writer = new WireWriter();
    writer.byteHandles = handles;
    const font = new NativeBytes(pattern(300), undefined, true);
    const icon = new NativeBytes(pattern(40), undefined, true);
    const document = {
      version: 1, renderer: "auto", window: { title: "w", width: 10, height: 10 },
      root: { id: "root", kind: "window", style: {}, children: [] }, fonts: [font], windowIcon: icon,
    } as unknown as SceneDocument;
    const read = decodeWire(encodeDocument(document, writer).frame().slice()) as SceneDocument;
    expect([read.fonts, read.windowIcon] as unknown[]).toEqual([[1], 2]);
    expect(puts).toEqual([font.bytes, icon.bytes]);
    writer.releaseSent();
    expect(released).toEqual([1, 2]);
    expect(held.size).toBe(0);

    const seal = { type: "secureStore", requestId: "r", action: "seal", alias: "a", data: new NativeBytes(pattern(5), undefined, true) } as NativeCommand;
    expect(decodeWire(encodeCommand(seal, writer).frame().slice())).toEqual({ type: "secureStore", requestId: "r", action: "seal", alias: "a", data: 3 } as never);
    // Sent again, they are put again: their handle went with the frame before.
    expect((decodeWire(encodeCommand(seal, writer).frame().slice()) as unknown as { data: number }).data).toBe(4);
    writer.releaseSent();
    expect(released).toEqual([1, 2, 3, 4]);
    expect(held.size).toBe(0);
    // JSON writes base64, and no bytes (an empty secret) stay "" in a frame too.
    expect(JSON.parse(JSON.stringify(seal)).data).toBe(Buffer.from(pattern(5)).toString("base64"));
    const empty = { ...seal, data: new NativeBytes(new Uint8Array(0), undefined, true) } as NativeCommand;
    expect((decodeWire(encodeCommand(empty, writer).frame().slice()) as { data: string }).data).toBe("");
  });
});

describe("bytes of events", () => {
  test("native left under a handle are taken into the event, once, and base64 stays for the app to read", () => {
    const { handles, held } = recordingHandles();
    const pixels = handles.put(pattern(16));
    const secret = handles.put(pattern(3));
    const copied = handles.put(pattern(4));
    const icon = handles.put(pattern(4));
    const content = handles.put(pattern(4));
    const events: unknown[] = [
      { type: "paste", id: "input", image: { width: 2, height: 2, rgba: { handle: pixels, length: 16 } } },
      { type: "secureStore", requestId: "r", supported: true, data: { handle: secret, length: 3 } },
      { type: "clipboard", requestId: "c", supported: true, image: { width: 1, height: 1, rgba: { handle: copied, length: 4 } } },
      { type: "fileIcon", requestId: "i", supported: true, width: 1, height: 1, rgba: { handle: icon, length: 4 } },
      { type: "readContent", requestId: "c", supported: true, data: { handle: content, length: 4 } },
      { type: "paste", id: "input", image: { width: 1, height: 1, rgba: "AQIDBA==" } },
      { type: "pointerMove", id: "x", x: 1, y: 2 },
    ];
    const records = events.map(event => new TextEncoder().encode(JSON.stringify(event)));
    const received: NativeEvent[] = [];
    // tarve_poll_events: all of them in one batch, each after its length and whether it emptied the queue, padded to 8.
    drainNativeEvents(new Uint8Array(4096), buffer => {
      const view = new DataView(buffer.buffer, buffer.byteOffset);
      let at = 0;
      records.forEach((record, index) => {
        view.setUint32(at, record.length, true);
        view.setUint32(at + 4, index === records.length - 1 ? 1 : 0, true);
        buffer.set(record, at + 8);
        at += 8 + ((record.length + 7) & ~7);
      });
      records.length = 0;
      return at;
    }, () => new Error("poll failed"), event => received.push(event), new NativeEventReader(), handles);
    expect(received).toEqual([
      { type: "paste", id: "input", image: { width: 2, height: 2, rgba: pattern(16) } },
      { type: "secureStore", requestId: "r", supported: true, data: pattern(3) },
      { type: "clipboard", requestId: "c", supported: true, image: { width: 1, height: 1, rgba: pattern(4) } },
      { type: "fileIcon", requestId: "i", supported: true, width: 1, height: 1, rgba: pattern(4) },
      { type: "readContent", requestId: "c", supported: true, data: pattern(4) },
      { type: "paste", id: "input", image: { width: 1, height: 1, rgba: "AQIDBA==" } },
      { type: "pointerMove", id: "x", x: 1, y: 2 },
    ] as never);
    expect(held.size).toBe(0);
    // A host without byte handles reads them as they came.
    const plain = { type: "secureStore", requestId: "r", supported: true, data: "AQID" };
    takeEventBytes(plain, handles);
    expect(plain.data).toBe("AQID");
  });
});

test("a payload's handle is released once nothing holds the payload (the source is gone, the node unmounted)", async () => {
  const { handles, released } = recordingHandles();
  (() => {
    const writer = new WireWriter();
    writer.byteHandles = handles;
    encodeCommand(imageCommand({ rgba: pattern(4), width: 1, height: 1 }), writer);
  })();
  for (let attempt = 0; attempt < 200 && !released.length; attempt++) {
    Bun.gc(true);
    await new Promise(resolve => setImmediate(resolve));
  }
  expect(released).toEqual([1]);
});

const hasNative = (() => { try { return !!nativePath(); } catch { return false; } })();

describe.skipIf(!hasNative)("byte handles of the native library", () => {
  const symbols = () => openLibrary(nativePath()).symbols;
  const lastError = (library: ReturnType<typeof symbols>) => {
    const buffer = new Uint8Array(512);
    return new TextDecoder().decode(buffer.subarray(0, library.tarve_last_error(buffer, buffer.length)));
  };

  test("carry bytes in and back out unchanged, and a taken handle is gone", () => {
    const library = symbols();
    for (const length of [1, 3, 4096, 3 * 1048576 + 5]) {
      const bytes = pattern(length);
      const handle = library.tarve_bytes_put(bytes, bytes.length) >>> 0;
      expect(handle).toBeGreaterThan(0);
      const small = new Uint8Array(1);
      if (length > 1) expect(library.tarve_bytes_take(handle, small, 1)).toBe(-Math.max(length, 2));
      const out = new Uint8Array(length);
      expect(library.tarve_bytes_take(handle, out, length)).toBe(length);
      expect(out).toEqual(bytes);
      expect(library.tarve_bytes_take(handle, out, length)).toBe(-1);
      expect(lastError(library)).toContain(`No byte handle ${handle}`);
      expect(library.tarve_bytes_release(handle)).toBe(0);
    }
  });

  test("are released once, and refuse what is over the 128 MiB frame limit", () => {
    const library = symbols();
    const handle = library.tarve_bytes_put(pattern(8), 8) >>> 0;
    expect(library.tarve_bytes_release(handle)).toBe(1);
    expect(library.tarve_bytes_release(handle)).toBe(0);
    const over = new Uint8Array(128 * 1048576 + 1);
    expect(library.tarve_bytes_put(over, over.length)).toBe(0);
    expect(lastError(library)).toContain("more than 134217728 bytes");
  });
});
