/**
 * Synchronous node:fs on Android, over the host's file calls (native/src/android/qjs.rs), and
 * `watch` over inotify (native/src/fs_watch.rs). `content://` URIs (the photo picker's) read as
 * files: `readFileSync`, `statSync`, `existsSync` and `copyFileSync` take them.
 */
import { Buffer } from "../../txiki/shims/buffer";
import { EventEmitter } from "../../txiki/shims/events";
import { host, hostCall, nodeError } from "../host";

type Encoding = BufferEncoding | { encoding?: BufferEncoding | null; flag?: string; recursive?: boolean; withFileTypes?: boolean } | null | undefined;

function encodingOf(options: Encoding): BufferEncoding | undefined {
  return typeof options === "string" ? options : options?.encoding ?? undefined;
}

function failure(code: string, syscall: string, path: string): Error {
  return Object.assign(new Error(`${code}: no such file or directory, ${syscall} '${path}'`), { code, syscall, path });
}

export interface Stats {
  size: number;
  mtimeMs: number;
  mtime: Date;
  mode: number;
  uid: number;
  gid: number;
  nlink: number;
  isFile(): boolean;
  isDirectory(): boolean;
  isSymbolicLink(): boolean;
}

export function statSync(path: string, options?: { throwIfNoEntry?: boolean }): Stats {
  const stat = host.stat(String(path));
  if (!stat) {
    if (options?.throwIfNoEntry === false) return undefined as unknown as Stats;
    throw failure("ENOENT", "stat", path);
  }
  const [kind, size, mtimeMs, mode, uid, gid, nlink] = stat;
  return {
    size, mtimeMs, mtime: new Date(mtimeMs), mode, uid, gid, nlink,
    isFile: () => kind === 1, isDirectory: () => kind === 2, isSymbolicLink: () => false,
  };
}
export const lstatSync = statSync;

export function existsSync(path: string): boolean {
  return typeof path === "string" && host.stat(path) !== undefined;
}

/** node:fs.constants: the access modes and Linux's open(2) flags, as Node's on Linux. */
export const constants = {
  F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1,
  O_RDONLY: 0, O_WRONLY: 1, O_RDWR: 2, O_CREAT: 0o100, O_EXCL: 0o200, O_TRUNC: 0o1000, O_APPEND: 0o2000, O_SYNC: 0o4010000,
} as const;

export function accessSync(path: string, mode: number = constants.F_OK): void {
  hostCall(() => host.access(String(path), mode));
}

export function readFileSync(path: string, options?: Encoding): any {
  const bytes = Buffer.fromValue(hostCall(() => host.readFile(String(path))));
  const encoding = encodingOf(options);
  return encoding ? bytes.toString(encoding as "utf8") : bytes;
}

export function writeFileSync(path: string, data: string | Uint8Array, options?: Encoding): void {
  const flag = typeof options === "object" && options ? options.flag ?? "w" : "w";
  if (flag.includes("x") && existsSync(path)) throw Object.assign(new Error(`EEXIST: file already exists, open '${path}'`), { code: "EEXIST", syscall: "open", path });
  const bytes = typeof data === "string" ? Buffer.from(data, (encodingOf(options) ?? "utf8") as "utf8") : data;
  hostCall(() => host.writeFile(String(path), bytes, flag.startsWith("a")));
}

export function appendFileSync(path: string, data: string | Uint8Array, options?: Encoding): void {
  writeFileSync(path, data, { ...typeof options === "object" && options ? options : { encoding: options ?? undefined }, flag: "a" });
}

export function mkdirSync(path: string, options?: { recursive?: boolean } | number): string | undefined {
  const recursive = typeof options === "object" && !!options?.recursive;
  if (recursive && host.stat(path)?.[0] === 2) return undefined;
  hostCall(() => host.mkdir(String(path), recursive));
  return recursive ? path : undefined;
}

export function renameSync(from: string, to: string): void {
  hostCall(() => host.rename(String(from), String(to)));
}

export function copyFileSync(from: string, to: string): void {
  hostCall(() => host.copyFile(String(from), String(to)));
}

export function linkSync(existing: string, path: string): void {
  hostCall(() => host.link(String(existing), String(path)));
}

export function rmSync(path: string, options?: { force?: boolean; recursive?: boolean }): void {
  if (!existsSync(path)) {
    if (options?.force) return;
    throw failure("ENOENT", "rm", path);
  }
  if (host.stat(path)?.[0] === 2 && !options?.recursive) {
    throw Object.assign(new Error(`Path is a directory: rm returned EISDIR (is a directory) ${path}`), { code: "ERR_FS_EISDIR", path });
  }
  hostCall(() => host.remove(String(path), !!options?.recursive));
}

export function rmdirSync(path: string, options?: { recursive?: boolean }): void {
  hostCall(() => host.remove(String(path), !!options?.recursive));
}

export function unlinkSync(path: string): void {
  hostCall(() => host.remove(String(path), false));
}

export function readdirSync(path: string, options?: Encoding): any[] {
  const entries = hostCall(() => host.readDir(String(path)));
  const withFileTypes = typeof options === "object" && !!options?.withFileTypes;
  return entries.map(entry => {
    const directory = entry.endsWith("/");
    const name = directory ? entry.slice(0, -1) : entry;
    return withFileTypes ? { name, parentPath: path, path, isFile: () => !directory, isDirectory: () => directory, isSymbolicLink: () => false } : name;
  });
}

export function mkdtempSync(prefix: string): string {
  for (let attempt = 0; attempt < 16; attempt++) {
    const path = prefix + crypto.randomUUID().replace(/-/g, "").slice(0, 6);
    if (existsSync(path)) continue;
    hostCall(() => host.mkdir(path, false));
    return path;
  }
  throw Object.assign(new Error(`EEXIST: mkdtemp '${prefix}'`), { code: "EEXIST" });
}

export function realpathSync(path: string): string {
  return hostCall(() => host.realpath(String(path)));
}

/** A mode as Node takes it: a number, or an octal string. */
function modeOf(mode: number | string): number {
  return typeof mode === "string" ? Number.parseInt(mode, 8) : mode;
}

export function chmodSync(path: string, mode: number | string): void {
  hostCall(() => host.chmod(String(path), modeOf(mode)));
}

/** -1 keeps the owner or the group, as with Node. */
export function chownSync(path: string, uid: number, gid: number): void {
  hostCall(() => host.chown(String(path), uid, gid));
}

const { O_RDONLY, O_WRONLY, O_RDWR, O_CREAT, O_EXCL, O_TRUNC, O_APPEND, O_SYNC } = constants;
/** Node's string flags as open(2) flags. */
const FLAGS: Record<string, number> = {
  r: O_RDONLY, rs: O_RDONLY | O_SYNC, sr: O_RDONLY | O_SYNC,
  "r+": O_RDWR, "rs+": O_RDWR | O_SYNC, "sr+": O_RDWR | O_SYNC,
  w: O_TRUNC | O_CREAT | O_WRONLY, wx: O_TRUNC | O_CREAT | O_WRONLY | O_EXCL, xw: O_TRUNC | O_CREAT | O_WRONLY | O_EXCL,
  "w+": O_TRUNC | O_CREAT | O_RDWR, "wx+": O_TRUNC | O_CREAT | O_RDWR | O_EXCL, "xw+": O_TRUNC | O_CREAT | O_RDWR | O_EXCL,
  a: O_APPEND | O_CREAT | O_WRONLY, ax: O_APPEND | O_CREAT | O_WRONLY | O_EXCL, xa: O_APPEND | O_CREAT | O_WRONLY | O_EXCL,
  as: O_APPEND | O_CREAT | O_WRONLY | O_SYNC, sa: O_APPEND | O_CREAT | O_WRONLY | O_SYNC,
  "a+": O_APPEND | O_CREAT | O_RDWR, "ax+": O_APPEND | O_CREAT | O_RDWR | O_EXCL, "xa+": O_APPEND | O_CREAT | O_RDWR | O_EXCL,
  "as+": O_APPEND | O_CREAT | O_RDWR | O_SYNC, "sa+": O_APPEND | O_CREAT | O_RDWR | O_SYNC,
};

function openFlags(flags: string | number): number {
  if (typeof flags === "number") return flags;
  const value = FLAGS[flags];
  if (value === undefined) throw Object.assign(new TypeError(`The argument 'flags' is invalid. Received '${flags}'`), { code: "ERR_INVALID_ARG_VALUE" });
  return value;
}

export function openSync(path: string, flags: string | number = "r", mode: number | string = 0o666): number {
  return hostCall(() => host.open(String(path), openFlags(flags), modeOf(mode)));
}

export function closeSync(fd: number): void {
  hostCall(() => host.close(fd));
}

export function fsyncSync(fd: number): void {
  hostCall(() => host.fsync(fd));
}

// Node's argument checks for readSync and writeSync (lib/internal/validators.js,
// lib/internal/fs/utils.js) and the messages of its errors (lib/internal/errors.js): they run
// before the host is called, so a call they refuse reads and writes nothing.

/** Node's addNumericalSeparator. */
function separated(text: string): string {
  let grouped = "";
  let end = text.length;
  for (const start = text[0] === "-" ? 1 : 0; end >= start + 4; end -= 3) grouped = `_${text.slice(end - 3, end)}${grouped}`;
  return `${text.slice(0, end)}${grouped}`;
}

function outOfRange(name: string, range: string, value: number | bigint): RangeError {
  const received = typeof value === "bigint"
    ? `${value > 2n ** 32n || value < -(2n ** 32n) ? separated(String(value)) : String(value)}n`
    : Number.isInteger(value) && Math.abs(value) > 2 ** 32 ? separated(String(value)) : Object.is(value, -0) ? "-0" : String(value);
  return Object.assign(new RangeError(`The value of "${name}" is out of range. It must be ${range}. Received ${received}`), { code: "ERR_OUT_OF_RANGE" });
}

/** Node's determineSpecificType. */
function specificType(value: unknown): string {
  switch (typeof value) {
    case "undefined": return "undefined";
    case "bigint": return `type bigint (${value}n)`;
    case "number": return `type number (${Object.is(value, -0) ? "-0" : value})`;
    case "boolean": return `type boolean (${value})`;
    case "symbol": return `type symbol (${String(value)})`;
    case "function": return `function ${value.name}`;
    case "string": {
      const shown = value.length > 28 ? `${value.slice(0, 25)}...` : value;
      return shown.includes("'") ? `type string (${JSON.stringify(shown)})` : `type string ('${shown}')`;
    }
    default: {
      if (value === null) return "null";
      const name = (value as { constructor?: { name?: unknown } }).constructor?.name;
      if (typeof name === "string" && name !== "") return `an instance of ${name}`;
      return `[Object: null prototype]${Object.keys(value as object).length ? "" : " {}"}`;
    }
  }
}

function invalidArgType(name: string, expected: string, value: unknown): TypeError {
  return Object.assign(new TypeError(`The "${name}" argument must be ${expected}. Received ${specificType(value)}`), { code: "ERR_INVALID_ARG_TYPE" });
}

/** util.inspect of an empty Buffer, TypedArray or DataView. */
function inspectEmpty(view: ArrayBufferView): string {
  if (Buffer.isBuffer(view)) return "<Buffer >";
  if (!(view instanceof DataView)) return `${view.constructor.name}(0) []`;
  const bytes = new Uint8Array(view.buffer);
  const more = bytes.length - 100;
  const hex = Array.from(bytes.subarray(0, 100), byte => byte.toString(16).padStart(2, "0")).join(" ") + (more > 0 ? ` ... ${more} more byte${more > 1 ? "s" : ""}` : "");
  const entries = [`[Uint8Contents]: <${hex}>`, `[byteLength]: ${bytes.length}`];
  // On one line while it fits Node's breakLength, 80, two spaces in.
  const buffer = 29 + entries[0]!.length + entries[1]!.length <= 80 ? `ArrayBuffer { ${entries.join(", ")} }` : `ArrayBuffer {\n    ${entries.join(",\n    ")}\n  }`;
  return `DataView {\n  [byteLength]: 0,\n  [byteOffset]: ${view.byteOffset},\n  [buffer]: ${buffer}\n}`;
}

function emptyBuffer(view: ArrayBufferView): TypeError {
  const inspected = inspectEmpty(view);
  return Object.assign(new TypeError(`The argument 'buffer' is empty and cannot be written. Received ${inspected.length > 128 ? `${inspected.slice(0, 128)}...` : inspected}`), { code: "ERR_INVALID_ARG_VALUE" });
}

/** Node's validateInteger; validateInt32 is it with its range. */
function validateInteger(value: unknown, name: string, min = Number.MIN_SAFE_INTEGER, max = Number.MAX_SAFE_INTEGER): asserts value is number {
  if (typeof value !== "number") throw invalidArgType(name, "of type number", value);
  if (!Number.isInteger(value)) throw outOfRange(name, "an integer", value);
  if (value < min || value > max) throw outOfRange(name, `>= ${min} && <= ${max}`, value);
}

function validatePosition(position: unknown, length: number): void {
  if (typeof position === "number") validateInteger(position, "position", -1);
  else if (typeof position === "bigint") {
    const max = 2n ** 63n - 1n - BigInt(length);
    if (!(position >= -1n && position <= max)) throw outOfRange("position", `>= -1 && <= ${max}`, position);
  } else throw invalidArgType("position", "of type bigint or integer", position);
}

function validateOffsetLengthRead(offset: number, length: number, size: number): void {
  if (offset < 0) throw outOfRange("offset", ">= 0", offset);
  if (length < 0) throw outOfRange("length", ">= 0", length);
  if (offset + length > size) throw outOfRange("length", `<= ${size - offset}`, length);
}

function validateOffsetLengthWrite(offset: number, length: number, size: number): void {
  if (offset > size) throw outOfRange("offset", `<= ${size}`, offset);
  if (length > size - offset) throw outOfRange("length", `<= ${size - offset}`, length);
  if (length < 0) throw outOfRange("length", ">= 0", length);
  validateInteger(length, "length", 0, 2147483647);
}

/** Where a write goes, as Node's binding takes it: a safe integer, else (-1) where the descriptor is. */
function writePosition(position: unknown): number {
  return Number.isSafeInteger(position) ? position as number : -1;
}

const kinds = "an instance of Buffer, TypedArray, or DataView";

export interface ReadSyncOptions { offset?: number; length?: number; position?: number | bigint | null }
export interface WriteSyncOptions { offset?: number; length?: number; position?: number | null }

/** writeSync(fd, buffer, offset?, length?, position?), (fd, buffer, options?) or (fd, string, position?, encoding?), as Node's. */
export function writeSync(fd: number, data: string | ArrayBufferView, offsetOrOptions?: number | WriteSyncOptions | null, lengthOrEncoding?: number | BufferEncoding | null, position?: number | null): number {
  if (ArrayBuffer.isView(data)) {
    let offsetArg: unknown = offsetOrOptions;
    let lengthArg: unknown = lengthOrEncoding;
    let at: unknown = position;
    if (typeof offsetArg === "object") ({ offset: offsetArg = 0, length: lengthArg = data.byteLength - (offsetArg as unknown as number), position: at = null } = (offsetOrOptions ?? {}) as Record<string, unknown>);
    let offset = 0;
    if (offsetArg != null) {
      validateInteger(offsetArg, "offset", 0);
      offset = offsetArg;
    }
    const length = typeof lengthArg === "number" ? lengthArg : data.byteLength - offset;
    validateOffsetLengthWrite(offset, length, data.byteLength);
    const bytes = new Uint8Array(data.buffer, data.byteOffset + offset, length);
    const where = writePosition(at);
    return hostCall(() => host.write(fd, bytes, where));
  }
  if (typeof data !== "string") throw invalidArgType("buffer", `of type string or ${kinds}`, data);
  const bytes = Buffer.from(data, (typeof lengthOrEncoding === "string" ? lengthOrEncoding : "utf8") as "utf8");
  return hostCall(() => host.write(fd, bytes, writePosition(offsetOrOptions)));
}

/** readSync(fd, buffer, offset, length, position) or (fd, buffer, options?), as Node's: the bytes read into `buffer` at `offset`. */
export function readSync(fd: number, buffer: ArrayBufferView, offsetOrOptions?: number | ReadSyncOptions | null, length?: number, position?: number | bigint | null): number {
  if (!ArrayBuffer.isView(buffer)) throw invalidArgType("buffer", kinds, buffer);
  let offsetArg: unknown = offsetOrOptions;
  let size: unknown = length;
  let at: unknown = position;
  if (arguments.length <= 3 || typeof offsetOrOptions === "object") {
    if (offsetOrOptions !== undefined && (typeof offsetOrOptions !== "object" || Array.isArray(offsetOrOptions))) throw invalidArgType("options", "of type object", offsetOrOptions);
    ({ offset: offsetArg = 0, length: size = buffer.byteLength - (offsetArg as number), position: at = null } = (offsetOrOptions ?? {}) as Record<string, unknown>);
  }
  let offset = 0;
  if (offsetArg !== undefined) {
    validateInteger(offsetArg, "offset", 0);
    offset = offsetArg;
  }
  const count = (size as number) | 0;
  if (at == null) at = -1;
  else validatePosition(at, count);
  if (count === 0) return 0;
  if (buffer.byteLength === 0) throw emptyBuffer(buffer);
  validateOffsetLengthRead(offset, count, buffer.byteLength);
  const from = Number(at);
  const bytes = hostCall(() => host.read(fd, count, from));
  new Uint8Array(buffer.buffer, buffer.byteOffset, buffer.byteLength).set(bytes, offset);
  return bytes.length;
}

export interface WatchOptions {
  /** Keep the app running while watching (default true), as `ref()`/`unref()` change later. */
  persistent?: boolean;
  /** Also the directories under it; filenames are then relative paths. */
  recursive?: boolean;
  /** `"buffer"` reports filenames as Buffers. */
  encoding?: BufferEncoding | "buffer";
  signal?: AbortSignal;
}
export type WatchFilename = string | Buffer | null;
export type WatchListener = (eventType: "rename" | "change", filename: WatchFilename) => void;

const watchers = new Map<number, FSWatcher>();
let nextWatcher = 1;

/** What `watch` returns: `change` (eventType, filename), `close` and `error` events, as Node's. */
export class FSWatcher extends EventEmitter {
  #id: number | undefined;
  readonly #encoding: string;
  constructor(id: number, encoding: string) {
    super();
    this.#id = id;
    this.#encoding = encoding;
  }
  close(): void {
    const id = this.#id;
    if (id === undefined) return;
    this.#id = undefined;
    watchers.delete(id);
    host.unwatch(id);
    queueMicrotask(() => this.emit("close"));
  }
  ref(): this {
    if (this.#id !== undefined) host.watchRef(this.#id, true);
    return this;
  }
  unref(): this {
    if (this.#id !== undefined) host.watchRef(this.#id, false);
    return this;
  }
  /** A change native reported (`__tarveWatchEvent`). */
  report(eventType: string, filename: string | null): void {
    const name = filename === null ? null : this.#encoding === "buffer" ? Buffer.from(filename) : filename;
    this.emit("change", eventType, name);
  }
}

/** node:fs `watch`: inotify, reported as Node and Bun report it on Linux ("rename" or "change", and the entry's name). */
export function watch(filename: string | URL, options?: WatchOptions | BufferEncoding | "buffer" | WatchListener, listener?: WatchListener): FSWatcher {
  if (typeof options === "function") {
    listener = options;
    options = undefined;
  }
  const settings: WatchOptions = typeof options === "string" ? { encoding: options } : options ?? {};
  const path = filename instanceof URL ? decodeURIComponent(filename.pathname) : String(filename);
  const id = nextWatcher++;
  const watcher = new FSWatcher(id, settings.encoding ?? "utf8");
  try {
    host.watch(id, path, !!settings.recursive, settings.persistent !== false);
  } catch (error) {
    throw Object.assign(nodeError(error), { syscall: "watch", path, filename: path });
  }
  watchers.set(id, watcher);
  if (listener) watcher.on("change", listener);
  const signal = settings.signal;
  if (signal?.aborted) watcher.close();
  else signal?.addEventListener("abort", () => watcher.close());
  return watcher;
}

(globalThis as Record<string, unknown>).__tarveWatchEvent = (id: number, eventType: string, filename: string | null) => {
  watchers.get(id)?.report(eventType, filename);
};

export default {
  accessSync, appendFileSync, chmodSync, chownSync, closeSync, constants, copyFileSync, existsSync, FSWatcher, fsyncSync, linkSync, lstatSync, mkdirSync,
  mkdtempSync, openSync, readFileSync, readSync, readdirSync, realpathSync, renameSync, rmSync, rmdirSync, statSync,
  unlinkSync, watch, writeFileSync, writeSync,
};
