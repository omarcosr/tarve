/**
 * The binary wire format of commands to native: what the FFI bridge sends through `tarve_start`
 * and `tarve_send` instead of JSON. `native/src/protocol/wire.rs` reads it (and documents the
 * layout); a frame decodes to exactly the values the command's JSON would.
 *
 * A frame: a 16-byte header (magic `TVWB`, version, flags, body length, string count), one op
 * (code, payload length, payload) and the frame's string table. Strings are table indexes,
 * repeated ones (kinds, keys, style strings) written once; style keys are their schema id
 * (`wire-keys.ts`), enum values a byte, `#rrggbb` colours three bytes, numbers a varint, an f32
 * or an f64, and node styles a table per op that nodes name by index.
 */
import type { NativeCommand, NativeNode, SceneDocument, TreeMutation } from "../protocol";
import { NODE_PROPS, STYLE_KEYS } from "./wire-keys";
import { jsonNamingHandles, NativeBytes, type ByteHandles } from "./bytes";

export const WIRE_MAGIC = 0x42575654; // "TVWB" read little-endian
export const WIRE_VERSION = 2;
const HEADER = 16;

export const OP = { DOCUMENT: 1, UPDATE: 2, PATCH: 3, MUTATE: 4, SET_NODES: 5, TO_WINDOW: 6, OPEN_WINDOW: 7, JSON: 8 } as const;
const NULL = 0, FALSE = 1, TRUE = 2, INT = 3, F32 = 4, F64 = 5, STRING = 6, RGB = 7, RGBA = 8, ENUM = 9, ARRAY = 10, OBJECT = 11;
const CREATE = 1, PATCH = 2, CHILDREN = 3, REMOVE = 4;
const UNKNOWN_PROP = 255;
const SET_STYLE = 1, SET_TEXT = 2;
/** `setNodes` modes: records name nodes by handle; native forgets its handles first. */
const SETS_HANDLES = 1, SETS_RESET = 2;
/** Ids a writer keeps handles for before it starts over: native keeps as many. */
const MAX_HANDLES = 65536;
/** Keys of a `setNodes` shape at most. */
const MAX_SHAPE = 8;
/** Strings in a frame at most for it to count as small: its strings are cached and its table kept for reuse. */
const SMALL_FRAME = 1024;

/** Key name to wire id (schema index + 1). */
const KEY_ID = new Map<string, number>(STYLE_KEYS.map(([name], index) => [name, index + 1]));
/** Per wire id, an enum key's value to its index. */
const ENUM_INDEX: (Map<string, number> | undefined)[] = [undefined, ...STYLE_KEYS.map(([, values]) => values && new Map(values.map((value, index) => [value, index])))];
const PROP_ID = new Map<string, number>(NODE_PROPS.map((name, index) => [name, index]));
const TEXT_PROP = PROP_ID.get("text")!;

/** A `setNodes` set of a whole style and/or a text (`NodeSetsCommand.add`). */
export type NodeSetPart = { style: Record<string, unknown> | undefined; text: string | undefined };

/** A command that writes itself (`NodeSetsCommand`): no plain object is built for it. */
export const WIRE: unique symbol = Symbol.for("tarve.wire") as never;
export type WireSelfWriting = { [WIRE](out: WireWriter): void };

/**
 * Writes frames into one growable buffer, reused from send to send: `bytes.subarray(0, length)`
 * is the frame until the next one.
 */
export class WireWriter {
  bytes = new Uint8Array(65536);
  length = 0;
  private view = new DataView(this.bytes.buffer);
  private readonly encoder = new TextEncoder();
  private strings: string[] = [];
  private stringIndex = new Map<string, number>();
  private styles: unknown[] = [];
  private styleIndex = new Map<object, number>();
  /**
   * Table entries (length byte and UTF-8) of short strings written lately: an animation sends
   * the same node ids every frame, and copying their bytes beats encoding them again in JS.
   * `older` holds the generation before `recent`, so only strings still in use stay.
   */
  private recent = new Map<string, Uint8Array>();
  private older = new Map<string, Uint8Array>();
  /** The frame being finished is small enough for its strings to be cached (`end`). */
  private caching = true;
  /**
   * Node handles of `setNodes`: native learns an id once (in the frame that first sets it) and
   * reads a number for it from then on (`NodeHandles` in `native/src/protocol/wire.rs`).
   */
  private handles = new Map<string, number>();
  private resetHandles = true;
  /** A frame is being written: still true at the next `begin` when writing it threw. */
  private open = false;
  /** Depth inside `toWindow`: native reads those right away on the app's thread, not in order
   * with the window's `setNodes`, so they name nodes by id. */
  private nested = 0;
  private shapeKeys: string[] = [];
  private shapeIds: number[] = [];
  /**
   * Where `NativeBytes` go (the bridge's library): a frame names their handle. Without it a
   * frame carries them as base64, as JSON does.
   */
  byteHandles: ByteHandles | undefined;
  /** Handles of `once` payloads the frames since `releaseSent` carry. */
  private sentOnce: number[] = [];

  /** The frame's bytes (a view of the reused buffer). */
  frame(): Uint8Array {
    return this.bytes.subarray(0, this.length);
  }

  /** Drops a buffer grown for one large frame (a first render). */
  release(): void {
    if (this.bytes.length > 4 * 1048576) this.resize(65536);
  }

  /** Native read the frame (or will never): the handles of its `once` payloads go. */
  releaseSent(): void {
    const sent = this.sentOnce;
    if (!sent.length) return;
    this.sentOnce = [];
    for (const handle of sent) this.byteHandles!.release(handle);
  }

  /** A payload's handle, put into native first when it has none there. */
  private bytesHandle(bytes: NativeBytes, handles: ByteHandles): number {
    if (!bytes.once) return bytes.handleIn(handles);
    const handle = handles.put(bytes.bytes);
    this.sentOnce.push(handle);
    return handle;
  }

  begin(): void {
    // The last frame threw while being written and was never sent: the handles it gave out are
    // unknown to native.
    if (this.open) this.forgetHandles();
    this.open = true;
    this.nested = 0;
    this.length = HEADER;
    if (this.strings.length) this.strings.length = 0;
    if (this.stringIndex.size) this.stringIndex.clear();
  }

  /** Native did not take the last frame (or starts afresh): the next `setNodes` declares every id again. */
  forgetHandles(): void {
    this.handles.clear();
    this.resetHandles = true;
  }

  end(): void {
    this.open = false;
    const body = this.length - HEADER;
    const count = this.strings.length;
    // A large frame (a first document, a page of new rows) does not come again: its strings are
    // not cached, and the cache stays the small frames' that do (an animation's ids).
    this.caching = count <= SMALL_FRAME;
    for (const text of this.strings) this.text(text);
    if (this.recent.size > 2 * count + SMALL_FRAME) {
      this.older = this.recent;
      this.recent = new Map();
    }
    const view = this.view;
    view.setUint32(0, WIRE_MAGIC, true);
    view.setUint16(4, WIRE_VERSION, true);
    view.setUint16(6, 0, true);
    view.setUint32(8, body, true);
    view.setUint32(12, count, true);
    // The table is written: a large one is not kept until the next frame.
    if (count > SMALL_FRAME) {
      this.strings = [];
      this.stringIndex = new Map();
    }
  }

  private resize(size: number): void {
    const next = new Uint8Array(size);
    next.set(this.bytes.subarray(0, Math.min(this.length, size)));
    this.bytes = next;
    this.view = new DataView(next.buffer);
  }

  private ensure(extra: number): void {
    if (this.length + extra > this.bytes.length) this.resize(Math.max(this.length + extra, this.bytes.length * 2));
  }

  u8(value: number): void {
    if (this.length + 1 > this.bytes.length) this.ensure(1);
    this.bytes[this.length++] = value;
  }

  u32(value: number): void {
    this.ensure(4);
    this.view.setUint32(this.length, value, true);
    this.length += 4;
  }

  varint(value: number): void {
    this.ensure(5);
    const bytes = this.bytes;
    while (value >= 0x80) {
      bytes[this.length++] = (value & 0x7f) | 0x80;
      value >>>= 7;
    }
    bytes[this.length++] = value;
  }

  /** A string's index in the frame's table; a `shared` one is looked up so repeats share an entry. */
  str(text: string, shared = true): void {
    let index: number | undefined;
    if (shared) {
      index = this.stringIndex.get(text);
      if (index === undefined) {
        index = this.strings.push(text) - 1;
        this.stringIndex.set(text, index);
      }
    } else {
      index = this.strings.push(text) - 1;
    }
    this.varint(index);
  }

  /** A table string: its UTF-8 length (varint) and bytes, ASCII byte by byte. */
  private text(text: string): void {
    const count = text.length;
    if (count < 43) {
      let cached: Uint8Array | undefined;
      if (this.caching) {
        cached = this.recent.get(text);
        if (cached === undefined) {
          cached = this.older.get(text);
          if (cached !== undefined) this.recent.set(text, cached);
        }
      }
      if (cached !== undefined) {
        this.ensure(cached.length);
        this.bytes.set(cached, this.length);
        this.length += cached.length;
        return;
      }
      // At most 126 bytes: a one-byte length.
      this.ensure(1 + count * 3);
      const bytes = this.bytes;
      const lengthAt = this.length;
      let at = lengthAt + 1;
      let index = 0;
      for (; index < count; index++) {
        const code = text.charCodeAt(index);
        if (code >= 0x80) break;
        bytes[at++] = code;
      }
      if (index < count) at += this.encoder.encodeInto(text.slice(index), bytes.subarray(at)).written;
      bytes[lengthAt] = at - lengthAt - 1;
      this.length = at;
      if (this.caching) this.recent.set(text, bytes.slice(lengthAt, at));
      return;
    }
    // A five-byte length, padded (LEB128 reads it the same).
    this.ensure(5 + count * 3);
    const lengthAt = this.length;
    const written = this.encoder.encodeInto(text, this.bytes.subarray(lengthAt + 5)).written;
    const bytes = this.bytes;
    for (let shift = 0; shift < 28; shift += 7) bytes[lengthAt + shift / 7] = ((written >>> shift) & 0x7f) | 0x80;
    bytes[lengthAt + 4] = (written >>> 28) & 0x0f;
    this.length = lengthAt + 5 + written;
  }

  /** An object key: its schema id + 1, or 0 and its name; returns the id (0 outside the schema). */
  key(name: string): number {
    const id = KEY_ID.get(name);
    if (id !== undefined) {
      this.varint(id);
      return id;
    }
    this.u8(0);
    this.str(name);
    return 0;
  }

  /** A value as JSON would carry it, under the key `keyId` (enum values become a byte). */
  value(value: unknown, keyId: number, shared = true): void {
    switch (typeof value) {
      case "number":
        // `(value | 0) === value`: an integer in the i32 range; `value - value` is NaN for NaN and ±Infinity.
        if ((value | 0) === value) {
          this.u8(INT);
          this.varint(((value << 1) ^ (value >> 31)) >>> 0);
        } else if (value - value !== 0) {
          this.u8(NULL);
        } else if (Math.fround(value) === value) {
          this.ensure(5);
          this.bytes[this.length] = F32;
          this.view.setFloat32(this.length + 1, value, true);
          this.length += 5;
        } else {
          this.ensure(9);
          this.bytes[this.length] = F64;
          this.view.setFloat64(this.length + 1, value, true);
          this.length += 9;
        }
        return;
      case "string": {
        const count = value.length;
        if ((count === 7 || count === 9) && value.charCodeAt(0) === 35 && lowerHex(value)) {
          this.ensure(5);
          const bytes = this.bytes;
          bytes[this.length++] = count === 7 ? RGB : RGBA;
          for (let index = 1; index < count; index += 2) bytes[this.length++] = (hexDigit(value.charCodeAt(index)) << 4) | hexDigit(value.charCodeAt(index + 1));
          return;
        }
        if (keyId !== 0) {
          const index = ENUM_INDEX[keyId]?.get(value);
          if (index !== undefined) {
            this.ensure(2);
            this.bytes[this.length++] = ENUM;
            this.bytes[this.length++] = index;
            return;
          }
        }
        this.u8(STRING);
        this.str(value, shared);
        return;
      }
      case "boolean":
        this.u8(value ? TRUE : FALSE);
        return;
      case "object":
        if (value === null) {
          this.u8(NULL);
        } else if (Array.isArray(value)) {
          this.u8(ARRAY);
          this.varint(value.length);
          for (const item of value) {
            if (item === undefined || typeof item === "function" || typeof item === "symbol") this.u8(NULL);
            else this.value(item, keyId);
          }
        } else if (typeof (value as { toJSON?: unknown }).toJSON === "function") {
          // Bytes go into native beside the frame, which names their handle; no bytes stay "".
          if (value instanceof NativeBytes && this.byteHandles && value.bytes.byteLength) this.value(this.bytesHandle(value, this.byteHandles), 0);
          else this.value((value as { toJSON(): unknown }).toJSON(), keyId, shared);
        } else {
          this.object(value as Record<string, unknown>);
        }
        return;
      default:
        // undefined, a function or a symbol: what JSON.stringify writes for them in an array.
        this.u8(NULL);
    }
  }

  /** An object: its key count (two bytes, padded), then its keys and values; undefined ones skipped. */
  object(object: Record<string, unknown>): void {
    this.ensure(3);
    this.bytes[this.length++] = OBJECT;
    const countAt = this.length;
    this.length += 2;
    let count = 0;
    for (const name in object) {
      const item = object[name];
      if (item === undefined || typeof item === "function" || typeof item === "symbol") continue;
      this.value(item, this.key(name));
      count++;
    }
    if (count >= 0x4000) throw new RangeError("An object in a wire frame has more than 16383 keys");
    this.bytes[countAt] = (count & 0x7f) | 0x80;
    this.bytes[countAt + 1] = count >>> 7;
  }

  /** Starts an op: its code and a length patched by `endOp`. */
  beginOp(code: number): number {
    this.u8(code);
    this.u32(0);
    return this.length;
  }

  endOp(start: number): void {
    this.view.setUint32(start - 4, this.length - start, true);
  }

  /** A tree section: the style table's offset, what `write` writes, the style table. */
  tree(write: () => void): void {
    const start = this.length;
    this.u32(0);
    write();
    this.view.setUint32(start, this.length - start, true);
    const styles = this.styles;
    this.varint(styles.length);
    for (const style of styles) this.value(style, 0);
    styles.length = 0;
    if (this.styleIndex.size) this.styleIndex.clear();
  }

  node(node: NativeNode): void {
    this.str(node.id, false);
    this.str(node.kind);
    const style = node.style as unknown;
    if (style === undefined || style === null) {
      this.u8(0);
    } else if (typeof style === "object") {
      let index = this.styleIndex.get(style);
      if (index === undefined) {
        index = this.styles.push(style);
        this.styleIndex.set(style, index);
      }
      this.varint(index);
    } else {
      this.varint(this.styles.push(style));
    }
    this.ensure(1);
    const countAt = this.length++;
    let count = 0;
    for (const name in node) {
      if (name === "id" || name === "kind" || name === "style" || name === "children") continue;
      const value = (node as unknown as Record<string, unknown>)[name];
      if (value === undefined || typeof value === "function" || typeof value === "symbol") continue;
      const prop = PROP_ID.get(name);
      if (prop === undefined) {
        this.u8(UNKNOWN_PROP);
        this.str(name);
      } else {
        this.u8(prop);
      }
      // Texts are mostly unique: no lookup for them.
      this.value(value, 0, prop !== TEXT_PROP);
      count++;
    }
    this.bytes[countAt] = count;
    const children = node.children;
    if (!children) {
      this.u8(0);
      return;
    }
    this.varint(children.length);
    for (let index = 0; index < children.length; index++) this.node(children[index]!);
  }

  document(document: SceneDocument): void {
    const meta: Record<string, unknown> = {};
    for (const name in document) if (name !== "root") meta[name] = (document as unknown as Record<string, unknown>)[name];
    this.object(meta);
    this.tree(() => this.node(document.root));
  }

  /** A record of `setNodes`: a node's style values and text. */
  setRecord(id: string, style: Record<string, unknown> | undefined, text: string | undefined): void {
    this.str(id, false);
    this.u8((style ? SET_STYLE : 0) | (text !== undefined ? SET_TEXT : 0));
    if (style) {
      let count = 0;
      for (const _ in style) count++;
      this.varint(count);
      for (const name in style) this.styleEntry(name, style[name]);
    }
    if (text !== undefined) this.str(text, false);
  }

  /**
   * A `setNodes` op from a `NodeSetsCommand`'s parallel lists (a key and its value, or no key
   * and a `NodeSetPart`): one record per run of sets of one
   * node (a signal that moves several style keys of a node is one record), its keys in order (a
   * repeated key's later value wins) and its last text. A number under a schema key, the common
   * animated value, is written here without a call per byte.
   */
  setNodes(ids: string[], keys: (string | undefined)[], values: unknown[], records: number): void {
    const start = this.beginOp(OP.SET_NODES);
    const count = ids.length;
    this.varint(records);
    const handles = this.nested === 0 ? this.handles : undefined;
    const shapeKeys = this.shapeKeys, shapeIds = this.shapeIds;
    let shape = 0;
    if (handles) {
      if (handles.size > MAX_HANDLES) this.forgetHandles();
      this.u8(SETS_HANDLES | (this.resetHandles ? SETS_RESET : 0));
      this.resetHandles = false;
      // The shape: the first record's keys when its values are finite numbers. A record of the
      // same keys and such values is its handle and the values, as f64.
      const firstId = ids[0];
      for (; shape < count && ids[shape] === firstId; shape++) {
        const key = keys[shape], value = values[shape];
        const keyId = key === undefined ? undefined : KEY_ID.get(key);
        if (shape === MAX_SHAPE || keyId === undefined || keyId >= 0x80 || typeof value !== "number" || value - value !== 0) {
          shape = 0;
          break;
        }
        shapeKeys[shape] = key!;
        shapeIds[shape] = keyId;
      }
      this.u8(shape);
      for (let index = 0; index < shape; index++) this.u8(shapeIds[index]!);
    } else {
      this.u8(0);
    }
    // The last key's schema id: an animation alternates few keys, each looked up once a run.
    let lastKey: string | undefined, lastKeyId: number | undefined;
    let previousKey: string | undefined, previousKeyId: number | undefined;
    for (let first = 0; first < count;) {
      const id = ids[first]!;
      let end = first + 1;
      while (end < count && ids[end] === id) end++;
      if (handles) {
        let handle = handles.get(id);
        const fresh = handle === undefined;
        if (fresh) {
          handle = handles.size;
          handles.set(id, handle);
        }
        let shaped = shape !== 0 && end - first === shape;
        for (let index = 0; shaped && index < shape; index++) {
          const value = values[first + index];
          shaped = keys[first + index] === shapeKeys[index] && typeof value === "number" && value - value === 0;
        }
        // Handle, shaped and fresh bits: handles are forgotten past MAX_HANDLES between updates, so one update's nodes keep them in 32 bits.
        let header = (handle! << 2) | (shaped ? 2 : 0) | (fresh ? 1 : 0);
        if (this.length + 5 > this.bytes.length) this.ensure(5);
        const bytes = this.bytes;
        let at = this.length;
        for (; header >= 0x80; header >>>= 7) bytes[at++] = (header & 0x7f) | 0x80;
        bytes[at++] = header;
        this.length = at;
        // A new id: its text once, the handle from then on.
        if (fresh) this.str(id, false);
        if (shaped) {
          if (this.length + 8 * shape > this.bytes.length) this.ensure(8 * shape);
          const view = this.view;
          at = this.length;
          for (let index = first; index < end; index++, at += 8) view.setFloat64(at, values[index] as number, true);
          this.length = at;
          first = end;
          continue;
        }
      }
      let entries = 0;
      let styled = false;
      let text: string | undefined;
      for (let index = first; index < end; index++) {
        if (keys[index] !== undefined) {
          entries++;
          continue;
        }
        const part = values[index] as NodeSetPart;
        if (part.style) {
          styled = true;
          for (const _ in part.style) entries++;
        }
        if (part.text !== undefined) text = part.text;
      }
      if (entries > 0) styled = true;
      // The id (an unshared table string) unless a handle named it, the flags and the entry
      // count: at most 11 bytes.
      if (this.length + 11 > this.bytes.length) this.ensure(11);
      const bytes = this.bytes;
      let at = this.length;
      let varint: number;
      if (!handles) {
        varint = this.strings.push(id) - 1;
        for (; varint >= 0x80; varint >>>= 7) bytes[at++] = (varint & 0x7f) | 0x80;
        bytes[at++] = varint;
      }
      bytes[at++] = (styled ? SET_STYLE : 0) | (text !== undefined ? SET_TEXT : 0);
      if (styled) {
        for (varint = entries; varint >= 0x80; varint >>>= 7) bytes[at++] = (varint & 0x7f) | 0x80;
        bytes[at++] = varint;
      }
      this.length = at;
      if (styled) {
        for (let index = first; index < end; index++) {
          const key = keys[index];
          if (key === undefined) {
            const style = (values[index] as NodeSetPart).style;
            if (style) for (const name in style) this.styleEntry(name, style[name]);
            continue;
          }
          const value = values[index];
          let keyId: number | undefined;
          if (key === lastKey) keyId = lastKeyId;
          else if (key === previousKey) {
            keyId = previousKeyId;
            previousKey = lastKey;
            previousKeyId = lastKeyId;
            lastKey = key;
            lastKeyId = keyId;
          } else {
            keyId = KEY_ID.get(key);
            previousKey = lastKey;
            previousKeyId = lastKeyId;
            lastKey = key;
            lastKeyId = keyId;
          }
          // A finite fraction under a one-byte key id: key, F32 or F64 tag and the value.
          if (keyId !== undefined && keyId < 0x80 && typeof value === "number" && (value | 0) !== value && value - value === 0) {
            if (this.length + 10 > this.bytes.length) this.ensure(10);
            const at = this.length;
            this.bytes[at] = keyId;
            if (Math.fround(value) === value) {
              this.bytes[at + 1] = F32;
              this.view.setFloat32(at + 2, value, true);
              this.length = at + 6;
            } else {
              this.bytes[at + 1] = F64;
              this.view.setFloat64(at + 2, value, true);
              this.length = at + 10;
            }
            continue;
          }
          this.styleEntry(key, value);
        }
      }
      if (text !== undefined) this.str(text, false);
      first = end;
    }
    this.endOp(start);
  }

  /** One style key and value of a `setNodes` record. A value JSON would drop is null here, as
   * the packed format sent it: native clears the key. */
  styleEntry(name: string, value: unknown): void {
    this.value(value === undefined || typeof value === "function" || typeof value === "symbol" ? null : value, this.key(name));
  }

  command(command: NativeCommand): void {
    const self = (command as Partial<WireSelfWriting>)[WIRE];
    if (self) {
      self.call(command, this);
      return;
    }
    switch (command.type) {
      case "update": {
        const start = this.beginOp(OP.UPDATE);
        this.tree(() => this.node(command.root));
        if (command.seenEditsById) this.value(command.seenEditsById, 0);
        this.endOp(start);
        return;
      }
      case "patch": {
        const start = this.beginOp(OP.PATCH);
        this.tree(() => {
          this.varint(command.nodes.length);
          for (const node of command.nodes) this.node(node);
        });
        this.endOp(start);
        return;
      }
      case "mutate": {
        const start = this.beginOp(OP.MUTATE);
        this.tree(() => {
          this.varint(command.mutations.length);
          for (const mutation of command.mutations) this.mutation(mutation);
        });
        this.endOp(start);
        return;
      }
      case "setNodes": {
        const start = this.beginOp(OP.SET_NODES);
        this.varint(command.nodes.length);
        this.u8(0);
        for (const set of command.nodes) this.setRecord(set.id, set.style, set.text);
        this.endOp(start);
        return;
      }
      case "toWindow": {
        const start = this.beginOp(OP.TO_WINDOW);
        this.str(command.window);
        this.nested++;
        this.command(command.command);
        this.nested--;
        this.endOp(start);
        return;
      }
      case "openWindow": {
        const start = this.beginOp(OP.OPEN_WINDOW);
        this.str(command.window);
        this.document(command.document);
        this.endOp(start);
        return;
      }
      default: {
        const start = this.beginOp(OP.JSON);
        const handles = this.byteHandles;
        this.str(handles ? jsonNamingHandles(command, bytes => this.bytesHandle(bytes, handles)) : JSON.stringify(command), false);
        this.endOp(start);
      }
    }
  }

  private mutation(mutation: TreeMutation): void {
    switch (mutation.type) {
      case "create":
      case "patch":
        this.u8(mutation.type === "create" ? CREATE : PATCH);
        this.node(mutation.node);
        return;
      case "children":
        this.u8(CHILDREN);
        this.str(mutation.id, false);
        this.varint(mutation.children.length);
        for (const child of mutation.children) this.str(child, false);
        return;
      default:
        this.u8(REMOVE);
        this.str(mutation.id, false);
    }
  }
}

function lowerHex(text: string): boolean {
  for (let index = 1; index < text.length; index++) {
    const code = text.charCodeAt(index);
    if (!((code >= 48 && code <= 57) || (code >= 97 && code <= 102))) return false;
  }
  return true;
}

function hexDigit(code: number): number {
  return code <= 57 ? code - 48 : code - 87;
}

/** Writes a command's frame into `out` (reused) and returns it. */
export function encodeCommand(command: NativeCommand, out = new WireWriter()): WireWriter {
  out.begin();
  out.command(command);
  out.end();
  return out;
}

/** Writes a document's frame (`tarve_start`) into `out` and returns it. */
export function encodeDocument(document: SceneDocument, out = new WireWriter()): WireWriter {
  // A started native has no handles yet.
  out.forgetHandles();
  out.begin();
  const start = out.beginOp(OP.DOCUMENT);
  out.document(document);
  out.endOp(start);
  out.end();
  return out;
}

/**
 * Reads a frame back into the command (or document) whose JSON native would read the same:
 * devtools and tests look at frames with it. Not on the send path. `handles` are the node ids
 * earlier frames of the same writer declared, which a `setNodes` reads and adds to.
 */
export function decodeWire(frame: Uint8Array, handles: string[] = []): NativeCommand | SceneDocument {
  const view = new DataView(frame.buffer, frame.byteOffset, frame.byteLength);
  if (frame.length < HEADER || view.getUint32(0, true) !== WIRE_MAGIC) throw new Error("Not a Tarve wire frame");
  const version = view.getUint16(4, true);
  if (version !== WIRE_VERSION) throw new Error(`Wire version mismatch: expected ${WIRE_VERSION}, got ${version}`);
  const bodyEnd = HEADER + view.getUint32(8, true);
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let at = bodyEnd;
  const varint = () => {
    let value = 0;
    for (let shift = 0; shift < 35; shift += 7) {
      if (at >= frame.length) throw new Error("Wire frame is truncated");
      const byte = frame[at++]!;
      value += (byte & 0x7f) * 2 ** shift;
      if (!(byte & 0x80)) return value;
    }
    throw new Error("Wire varint overflows u32");
  };
  const strings: string[] = [];
  for (let count = view.getUint32(12, true); count > 0; count--) {
    const length = varint();
    if (at + length > frame.length) throw new Error("Wire frame is truncated");
    strings.push(decoder.decode(frame.subarray(at, at + length)));
    at += length;
  }
  at = HEADER;
  const u8 = () => {
    if (at >= bodyEnd) throw new Error("Wire frame is truncated");
    return frame[at++]!;
  };
  const u32 = () => {
    const value = view.getUint32(at, true);
    at += 4;
    return value;
  };
  const str = () => {
    const text = strings[varint()];
    if (text === undefined) throw new Error("Wire string is not in the string table");
    return text;
  };
  const key = (): [string, number] => {
    const id = varint();
    if (id === 0) return [str(), 0];
    const entry = STYLE_KEYS[id - 1];
    if (!entry) throw new Error(`Unknown style key id ${id}`);
    return [entry[0], id];
  };
  const hex = (count: number) => {
    let text = "#";
    for (let index = 0; index < count; index++) text += u8().toString(16).padStart(2, "0");
    return text;
  };
  const value = (keyId: number): unknown => {
    switch (u8()) {
      case NULL: return null;
      case FALSE: return false;
      case TRUE: return true;
      case INT: { const zigzag = varint(); return (zigzag >>> 1) ^ -(zigzag & 1); }
      case F32: { const number = view.getFloat32(at, true); at += 4; return number; }
      case F64: { const number = view.getFloat64(at, true); at += 8; return number; }
      case STRING: return str();
      case RGB: return hex(3);
      case RGBA: return hex(4);
      case ENUM: {
        const text = STYLE_KEYS[keyId - 1]?.[1]?.[u8()];
        if (text === undefined) throw new Error("Wire enum value is outside its key's values");
        return text;
      }
      case ARRAY: return Array.from({ length: varint() }, () => value(keyId));
      case OBJECT: return object();
      default: throw new Error("Unknown wire value tag");
    }
  };
  const object = () => {
    const result: Record<string, unknown> = {};
    for (let count = varint(); count > 0; count--) {
      const [name, id] = key();
      result[name] = value(id);
    }
    return result;
  };
  const tree = <T>(read: (styles: unknown[]) => T): T => {
    const start = at;
    const table = start + u32();
    const content = at;
    at = table;
    const styles = Array.from({ length: varint() }, () => value(0));
    const after = at;
    at = content;
    const result = read(styles);
    if (at !== table) throw new Error("Wire op length does not match its payload");
    at = after;
    return result;
  };
  const node = (styles: unknown[]): NativeNode => {
    const result: Record<string, unknown> = { id: str(), kind: str() };
    const style = varint();
    if (style > 0) result.style = styles[style - 1];
    for (let count = u8(); count > 0; count--) {
      const prop = u8();
      const name = prop === UNKNOWN_PROP ? str() : NODE_PROPS[prop];
      if (name === undefined) throw new Error(`Unknown node property ${prop}`);
      result[name] = value(0);
    }
    result.children = Array.from({ length: varint() }, () => node(styles));
    return result as unknown as NativeNode;
  };
  const document = (): SceneDocument => {
    const meta = value(0) as Record<string, unknown>;
    return { ...meta, root: tree(node) } as SceneDocument;
  };
  const command = (): NativeCommand | SceneDocument => {
    const code = u8();
    const end = u32() + at;
    let result: NativeCommand | SceneDocument;
    switch (code) {
      case OP.DOCUMENT: result = document(); break;
      case OP.UPDATE: {
        const root = tree(node);
        result = at < end ? { type: "update", root, seenEditsById: value(0) as Record<string, number> } : { type: "update", root };
        break;
      }
      case OP.PATCH: result = { type: "patch", nodes: tree(styles => Array.from({ length: varint() }, () => node(styles))) }; break;
      case OP.MUTATE:
        result = {
          type: "mutate",
          mutations: tree(styles => Array.from({ length: varint() }, (): TreeMutation => {
            const kind = u8();
            if (kind === CREATE) return { type: "create", node: node(styles) };
            if (kind === PATCH) return { type: "patch", node: node(styles) };
            if (kind === CHILDREN) return { type: "children", id: str(), children: Array.from({ length: varint() }, str) };
            if (kind === REMOVE) return { type: "remove", id: str() };
            throw new Error(`Unknown wire mutation ${kind}`);
          })),
        };
        break;
      case OP.SET_NODES: {
        const count = varint();
        const mode = u8();
        if (mode & ~(SETS_HANDLES | SETS_RESET)) throw new Error(`Unknown wire node set mode ${mode}`);
        if (mode & SETS_RESET) handles.length = 0;
        const shape = mode & SETS_HANDLES ? Array.from({ length: u8() }, () => {
          const entry = STYLE_KEYS[u8() - 1];
          if (!entry) throw new Error("Unknown style key in a wire node set shape");
          return entry[0];
        }) : [];
        result = {
          type: "setNodes",
          nodes: Array.from({ length: count }, () => {
            let id: string | undefined;
            let shaped = false;
            if (mode & SETS_HANDLES) {
              const header = varint();
              const handle = Math.floor(header / 4);
              if (header & 1) {
                if (handle !== handles.length) throw new Error("Wire node handle out of order");
                handles.push(str());
              }
              id = handles[handle];
              if (id === undefined) throw new Error(`Unknown wire node handle ${handle}`);
              shaped = (header & 2) !== 0;
            } else {
              id = str();
            }
            const set: { id: string; style?: Record<string, unknown>; text?: string } = { id };
            if (shaped) {
              set.style = {};
              for (const name of shape) {
                if (at + 8 > bodyEnd) throw new Error("Wire frame is truncated");
                const number = view.getFloat64(at, true);
                at += 8;
                // Native reads -0 as JSON gives it: 0.
                set.style[name] = number === 0 ? 0 : number;
              }
              return set;
            }
            const flags = u8();
            if (flags & SET_STYLE) set.style = object();
            if (flags & SET_TEXT) set.text = str();
            return set;
          }),
        };
        break;
      }
      case OP.TO_WINDOW: result = { type: "toWindow", window: str(), command: command() as NativeCommand }; break;
      case OP.OPEN_WINDOW: result = { type: "openWindow", window: str(), document: document() }; break;
      case OP.JSON: result = JSON.parse(str()) as NativeCommand; break;
      default: throw new Error(`Unknown wire op ${code}`);
    }
    if (at !== end) throw new Error("Wire op length does not match its payload");
    return result;
  };
  const result = command();
  if (at !== bodyEnd) throw new Error("Wire op length does not match its payload");
  return result;
}
