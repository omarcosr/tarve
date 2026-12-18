/**
 * Byte payloads that cross to native as raw bytes (an image's pixels or file, an app font, the
 * window icon, secureStore data). A bridge with byte handles copies them into native once
 * (`tarve_bytes_put`) and frames name the handle native holds the copy under
 * (native/src/byte_handles.rs); JSON (`TARVE_WIRE=json`, the Go host, devtools) carries base64.
 * Native's own bytes come back as `{ handle, length }` in an event, which the bridge takes.
 */
export interface ByteHandles {
  /** Copies `bytes` into native: the handle it holds them under. */
  put(bytes: Uint8Array): number;
  /** The `length` bytes native left under `handle` for an event, copied out once; the handle goes. */
  take(handle: number, length: number): Uint8Array;
  /** Native may drop the bytes of `handle`. */
  release(handle: number): void;
}

/** Bytes native left for an event under a handle (`tarve_bytes_take` takes them). */
interface NativeBytesRef { handle: number; length: number }

/** A payload's handle goes once nothing holds the payload: no command can name it again. */
const collected = new FinalizationRegistry<{ store: ByteHandles; handle: number }>(({ store, handle }) => store.release(handle));

/** While a frame's JSON command is written: the handle a payload's JSON names instead of base64. */
let jsonHandle: ((bytes: NativeBytes) => number) | undefined;

/** `JSON.stringify(value)` with each payload in it named by its handle (`handle`). */
export function jsonNamingHandles(value: unknown, handle: (bytes: NativeBytes) => number): string {
  jsonHandle = handle;
  try {
    return JSON.stringify(value);
  } finally {
    jsonHandle = undefined;
  }
}

export function base64(bytes: Uint8Array): string {
  return Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength).toString("base64");
}

/**
 * Whether the app's bridge takes byte handles (BunFfiBridge without `TARVE_WIRE=json`): image
 * sources then keep a copy of their bytes as a `NativeBytes`, else their base64, as JSON and the
 * Go host carry them.
 */
let rawPayloads = false;

export function setRawBytePayloads(raw: boolean): void {
  rawPayloads = raw;
}

export function rawBytePayloads(): boolean {
  return rawPayloads;
}

/**
 * Bytes a command or document carries. One sent many times (an image source, kept per source
 * object) is put once per bridge and its handle named from then on; a `once` payload (a font, the
 * icon, secureStore data) is put for the frame that carries it and released once native read it.
 * `contentKey`, when given, is derived from the bytes: payloads with the same one hold the same.
 */
export class NativeBytes {
  private store: ByteHandles | undefined;
  private handle = 0;
  private text: string | undefined;

  constructor(readonly bytes: Uint8Array, readonly contentKey?: string, readonly once = false) {}

  /** Whether `other` holds the same bytes. */
  equals(other: NativeBytes): boolean {
    if (this === other || (this.contentKey !== undefined && this.contentKey === other.contentKey)) return true;
    const a = this.bytes, b = other.bytes;
    const length = a.byteLength;
    if (length !== b.byteLength) return false;
    let index = 0;
    // Four bytes a step where both are aligned for it.
    if (a.byteOffset % 4 === 0 && b.byteOffset % 4 === 0) {
      const words = length >>> 2;
      const left = new Int32Array(a.buffer, a.byteOffset, words), right = new Int32Array(b.buffer, b.byteOffset, words);
      for (let word = 0; word < words; word++) if (left[word] !== right[word]) return false;
      index = words << 2;
    }
    for (; index < length; index++) if (a[index] !== b[index]) return false;
    return true;
  }

  /** The handle `store` holds the bytes under, put there the first time. */
  handleIn(store: ByteHandles): number {
    if (this.store === store) return this.handle;
    const handle = store.put(this.bytes);
    if (this.store) {
      collected.unregister(this);
      this.store.release(this.handle);
    }
    this.store = store;
    this.handle = handle;
    collected.register(this, { store, handle }, this);
    return handle;
  }

  /** Base64, as JSON carries the bytes; their handle in a frame's JSON command (`jsonNamingHandles`). */
  toJSON(): string | number {
    if (jsonHandle && this.bytes.byteLength) return jsonHandle(this);
    return this.text ??= base64(this.bytes);
  }
}

/** Bytes an event carries: base64 from a host without byte handles, else the handle's bytes. */
export function eventBytes(value: string | Uint8Array): Uint8Array {
  if (typeof value !== "string") return value;
  const bytes = Buffer.from(value, "base64");
  return new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

/**
 * Takes the bytes native left under a handle for `event` (a pasted, dropped or clipboard image,
 * secureStore data, read content, a canvas's pixels, a file icon) into the field the handle stood
 * in, so no event leaves its handle behind.
 */
export function takeEventBytes(event: { type: string }, bytes: ByteHandles): void {
  if (event.type === "paste" || event.type === "dataDrop" || event.type === "clipboard") {
    const image = (event as { image?: { rgba: unknown } }).image;
    if (image && isRef(image.rgba)) image.rgba = bytes.take(image.rgba.handle, image.rgba.length);
  } else if (event.type === "secureStore" || event.type === "readContent") {
    const answer = event as { data?: unknown };
    if (isRef(answer.data)) answer.data = bytes.take(answer.data.handle, answer.data.length);
  } else if (event.type === "canvasPixels" || event.type === "fileIcon") {
    const answer = event as { rgba?: unknown };
    if (isRef(answer.rgba)) answer.rgba = bytes.take(answer.rgba.handle, answer.rgba.length);
  }
}

function isRef(value: unknown): value is NativeBytesRef {
  return typeof value === "object" && value !== null && typeof (value as NativeBytesRef).handle === "number";
}
