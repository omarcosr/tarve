// The slice of the txiki.js (tjs) runtime API the Tarve txiki runtime uses.
// https://txikijs.org/docs/api

interface TjsFileHandle {
  read(buffer: Uint8Array, position?: number): Promise<number | null>;
  write(buffer: Uint8Array, position?: number): Promise<number>;
  /** fsync(2): the file's data and metadata on disk. */
  sync(): Promise<void>;
  stat(): Promise<{ size: number }>;
  close(): Promise<void>;
}

/** A WinterTC-style socket: streams arrive with `opened`. */
interface TjsConnection {
  readonly opened: Promise<{ readable: ReadableStream<Uint8Array>; writable: WritableStream<Uint8Array> }>;
  close(): void;
}

interface TjsGlobal {
  readonly args: string[];
  readonly env: Record<string, string | undefined>;
  readonly exePath: string;
  readonly tmpDir: string;
  readonly homeDir: string;
  readonly version: string;
  readonly engine: { versions: Record<string, string | number> };
  readonly cwd: string;
  readonly pid: number;
  chdir(directory: string): void;
  exit(code?: number): never;
  /** Throws RangeError for signal 0. */
  kill(pid: number, signal?: string | number): void;
  /** Throws for a name that is not a signal on this platform. */
  addSignalListener(signal: string, listener: () => void): void;
  removeSignalListener(signal: string, listener: () => void): void;
  open(path: string, mode: string): Promise<TjsFileHandle>;
  stat(path: string): Promise<{ size: number }>;
  /** Of a link itself, not what it points to. */
  lstat(path: string): Promise<{ mode: number; uid: number; isDirectory: boolean; isSymbolicLink: boolean }>;
  readonly system: { readonly userInfo: { readonly userId: number } };
  makeDir(path: string, options?: { recursive?: boolean; mode?: number }): Promise<void>;
  writeFile(path: string, data: Uint8Array): Promise<void>;
  rename(from: string, to: string): Promise<void>;
  remove(path: string): Promise<void>;
  connect(transport: "pipe" | "tcp", host: string, port?: number): Promise<TjsConnection>;
  /** Accepted connections arrive on `opened.readable`. */
  listen(transport: "pipe" | "tcp", host: string, port?: number): Promise<{ readonly opened: Promise<{ readable: ReadableStream<TjsConnection> }>; close(): void }>;
}

declare var tjs: TjsGlobal;

declare module "tjs:ffi" {
  type FfiType = "void" | "u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "u64" | "i64" | "f32" | "f64" | "ptr" | "buffer" | "string" | "size_t";
  export interface SymbolDefinition { args: readonly FfiType[]; returns: FfiType }
  export function dlopen<T extends Record<string, SymbolDefinition>>(path: string, symbols: T): {
    symbols: { [K in keyof T]: (...args: any[]) => any };
    close(): void;
  };
  /** The address of a buffer's bytes (`toString()` gives it as `0x…`); valid while the buffer lives. */
  export function bufferToPointer(buffer: Uint8Array): { toString(): string };
  /** Reads a value at a byte offset of a pointer (a `ptr` result or `bufferToPointer`). */
  export const read: Record<"u8" | "i8" | "u16" | "i16" | "u32" | "i32" | "f32" | "f64", (pointer: unknown, offset?: number) => number> & Record<"u64" | "i64" | "ptr", (pointer: unknown, offset?: number) => unknown>;
  /** errno after the last foreign call. */
  export function errno(): number;
}

declare module "tjs:hashing" {
  export function createHash(algorithm: string): {
    update(data: Uint8Array): unknown;
    digest(encoding: "hex"): string;
  };
}

declare module "tjs:path" {
  import type * as path from "node:path";
  const value: typeof path;
  export default value;
}
