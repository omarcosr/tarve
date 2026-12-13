import type { NativeEvent } from "../protocol";
import { takeEventBytes, type ByteHandles } from "./bytes";

/** JSON's first byte; a record's is its type. */
const JSON_START = 0x7b;
/** String references (native/src/event.rs): no string, and a string the record defines. */
const NONE = 0x7fff;
const DEFINE = 0x8000;
/** Record flags: wheel deltas instead of a button, and a number JSON has as null. */
const WHEEL = 16;
const NOT_FINITE = 128;

type Phase = "down" | "up" | "wheel";

/** An event polled into a buffer, and that buffer (scripts/bench-seam-entry.ts' per-event path). */
export interface PolledNativeEvent {
  buffer: Uint8Array<ArrayBufferLike>;
  event?: NativeEvent;
}

/**
 * Reads what native queues for the app (native/src/event.rs): JSON, or a frequent event's binary
 * record, which the bridge asks for (`binaryEvents` in the start document). A record names its
 * strings by the slots of a table the records before it filled, so one reader reads every event
 * of an app, in order. Records are little-endian, as every host Tarve runs on.
 *
 * Events come in batches (tarve_poll_events, native/src/bridge.rs): each event after its length
 * (u32) and a u32 that is 1 on the last when the batch emptied native's queue, padded to 8 bytes.
 * A record's numbers are read through a Float64Array over its buffer, so a record starts a
 * multiple of 8 bytes from an 8-byte boundary: the bridge's buffer is one it allocated, which
 * every host fills in place.
 */
export class NativeEventReader {
  private readonly text = new TextDecoder();
  private readonly strings: string[] = new Array<string>(1024).fill("");
  private bytes?: Uint8Array<ArrayBufferLike>;
  private numbers: Float64Array<ArrayBufferLike> = new Float64Array(0);
  /** Where the next string a record defines starts. */
  private at = 0;
  /** The batch being read: where its next event's header starts and where it ends. */
  private batch?: Uint8Array<ArrayBufferLike>;
  private cursor = 0;
  private end = 0;
  /**
   * The last event read emptied native's queue when its batch was taken: a drain can stop
   * without another call, as native wakes the bridge for what it queues after.
   */
  drained = false;

  /** The batches `poll` took from native: whether `drained` speaks of one taken since a count. */
  batches = 0;

  /** The buffer the last `poll` was given, or the larger one it made: the one to poll into next. */
  buffer: Uint8Array<ArrayBufferLike> = new Uint8Array(0);

  /**
   * The next event: the rest of the batch this holds, else a batch `poll` (tarve_poll_events)
   * copies into `initialBuffer`, or into a larger one (`buffer`) when its first event does not fit.
   * `handles`: where the bytes a JSON event carries by handle are taken from (`takeEventBytes`).
   */
  poll(
    initialBuffer: Uint8Array<ArrayBufferLike>,
    poll: (buffer: Uint8Array<ArrayBufferLike>, capacity: number) => number,
    error: () => Error,
    handles?: ByteHandles,
  ): NativeEvent | undefined {
    let buffer = initialBuffer;
    this.buffer = buffer;
    let at = this.cursor;
    if (at >= this.end) {
      for (;;) {
        const length = poll(buffer, buffer.length);
        if (length < -1) {
          buffer = new Uint8Array(-length);
          this.buffer = buffer;
          continue;
        }
        if (length === 0) return undefined;
        if (length < 0) throw error();
        this.batches++;
        this.batch = buffer;
        this.end = length;
        at = 0;
        break;
      }
    }
    const bytes = this.batch!;
    const length = (bytes[at]! | bytes[at + 1]! << 8 | bytes[at + 2]! << 16 | bytes[at + 3]! << 24) >>> 0;
    this.drained = bytes[at + 4] === 1;
    this.cursor = at + 8 + ((length + 7) & ~7);
    const event = this.read(bytes, at + 8, length);
    // Only JSON events (a paste, secureStore data, canvas pixels) carry bytes.
    if (handles && bytes[at + 8] === JSON_START) takeEventBytes(event, handles);
    return event;
  }

  /** The event in `length` bytes of `bytes` from `at`. */
  read(bytes: Uint8Array<ArrayBufferLike>, at: number, length: number): NativeEvent {
    const type = bytes[at];
    if (type === JSON_START) return JSON.parse(this.text.decode(bytes.subarray(at, at + length))) as NativeEvent;
    if (bytes !== this.bytes) {
      this.bytes = bytes;
      this.numbers = new Float64Array(bytes.buffer, bytes.byteOffset, bytes.byteLength >>> 3);
    }
    const n = this.numbers;
    const base = at >>> 3;
    const flags = bytes[at + 1]!;
    const first = bytes[at + 2]! | bytes[at + 3]! << 8;
    const second = bytes[at + 4]! | bytes[at + 5]! << 8;
    let event: NativeEvent;
    switch (type) {
      case 1: {
        this.at = at + 24;
        event = { id: this.string(first)!, type: "pointerMove", x: n[base + 1]!, y: n[base + 2]! };
        break;
      }
      case 2: {
        this.at = at + 24;
        const id = this.string(first)!;
        event = { id, over: this.string(second), type: "dragMove", x: n[base + 1]!, y: n[base + 2]! };
        break;
      }
      case 3: {
        const wheel = flags & WHEEL;
        this.at = at + (wheel ? 40 : 32);
        const id = this.string(first);
        const phase = this.string(second) as Phase;
        const ctrlKey = (flags & 1) !== 0, altKey = (flags & 2) !== 0, shiftKey = (flags & 4) !== 0, metaKey = (flags & 8) !== 0;
        const x = n[base + 1]!, y = n[base + 2]!;
        event = wheel
          ? { altKey, ctrlKey, deltaX: n[base + 3]!, deltaY: n[base + 4]!, id, metaKey, phase, shiftKey, type: "pointer", x, y }
          : { altKey, button: n[base + 3]!, ctrlKey, id, metaKey, phase, shiftKey, type: "pointer", x, y };
        break;
      }
      case 4: {
        this.at = at + 32;
        const id = this.string(first)!;
        const phase = this.string(second) as "start" | "move" | "end";
        event = { id, phase, scale: n[base + 1]!, type: "pinch", x: n[base + 2]!, y: n[base + 3]! };
        break;
      }
      case 5: {
        this.at = at + 56;
        const id = this.string(first)!;
        const source = this.string(second) as "user" | "program" | "layout";
        event = { id, max: n[base + 2]!, maxX: n[base + 5]!, maxY: n[base + 6]!, offset: n[base + 1]!, offsetX: n[base + 3]!, offsetY: n[base + 4]!, source, type: "scroll" };
        break;
      }
      case 6: {
        this.at = at + 56;
        const id = this.string(first)!;
        event = { borderHeight: n[base + 6]!, borderWidth: n[base + 5]!, height: n[base + 2]!, id, type: "size", width: n[base + 1]!, x: n[base + 3]!, y: n[base + 4]! };
        break;
      }
      default:
        throw new Error(`Unknown native event record ${type}`);
    }
    const window = bytes[at + 6]! | bytes[at + 7]! << 8;
    if (window !== NONE) (event as { window?: string }).window = this.string(window)!;
    if (flags & NOT_FINITE) {
      const fields = event as unknown as Record<string, unknown>;
      for (const key in fields) {
        const value = fields[key];
        if (typeof value === "number" && !Number.isFinite(value)) fields[key] = null;
      }
    }
    return event;
  }

  private string(reference: number): string | null {
    if (reference < DEFINE) return reference === NONE ? null : this.strings[reference]!;
    const bytes = this.bytes!;
    const at = this.at;
    const length = (bytes[at]! | bytes[at + 1]! << 8 | bytes[at + 2]! << 16 | bytes[at + 3]! << 24) >>> 0;
    const text = this.text.decode(bytes.subarray(at + 4, at + 4 + length));
    this.at = at + 4 + length;
    this.strings[reference - DEFINE] = text;
    return text;
  }
}
