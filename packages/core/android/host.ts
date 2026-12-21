/**
 * `__tarveHost`: what native/src/android/qjs.rs gives the bundle on Android. Every
 * Node, Bun or web API the core uses there is built from these.
 */
export interface AndroidHost {
  /** Rust's std::env::consts::ARCH: "aarch64" or "x86_64". */
  arch: string;
  /** What `process.argv` has after the bundle: a headless run's arguments (dev.tarve.TarveHeadless). */
  args: string[];
  filesDir: string;
  cacheDir: string;
  now(): number;
  log(level: 0 | 1 | 2, message: string): void;
  env(): Record<string, string>;
  /** Ends the process; in a headless run, ends the run with `code` (nothing of the app runs after it). */
  exit(code: number): never;

  abi(): number;
  start(payload: Uint8Array): number;
  send(payload: Uint8Array): number;
  /** `tarve_send_sets` (bridge/binding.ts): a `NodeSetsCommand`'s lists, encoded in Rust (native/src/qjs_sets.rs). */
  sendSets(ids: readonly string[], keys: readonly (string | undefined)[], values: readonly unknown[]): number;
  /** The events native queued, as one batch of `tarve_poll_events`. */
  poll(): Uint8Array | undefined;
  lastError(): string;
  openExternal(target: string): number;
  /** The address of the runtime's `tarve_plugin_emit` (ctx.emitAddress()). */
  pluginEmitAddress(): number;
  /**
   * Opens a plugin's native library (`libplugin.so` resolves inside the APK) and binds the
   * declared symbols, bun:ffi style (native/src/android/qjs/ffi.rs).
   */
  dlopen(path: string, definitions: Record<string, { args?: readonly string[]; returns?: string }>): { symbols: Record<string, (...args: unknown[]) => unknown>; close(): void };

  encode(text: string): Uint8Array;
  decode(bytes: Uint8Array): string;

  /** Each throws an Error whose message starts with the errno name ("ENOENT: …"). */
  readFile(path: string): Uint8Array;
  writeFile(path: string, data: Uint8Array, append?: boolean): void;
  /**
   * [kind (1 file, 2 directory, 0 other), size, mtimeMs, mode, uid, gid, nlink], or undefined when
   * missing. A `content://` document is a file of the app's (0644).
   */
  stat(path: string): [number, number, number, number, number, number, number] | undefined;
  /** open(2) with numeric flags (Linux's, as Node's fs.constants) and a mode: the descriptor. */
  open(path: string, flags: number, mode: number): number;
  close(fd: number): void;
  fsync(fd: number): void;
  /** Writes `data` at `position`, or where the descriptor is when it is below 0: the bytes written. */
  write(fd: number, data: Uint8Array, position: number): number;
  /** At most `length` bytes from `position`, or from where the descriptor is when it is below 0. */
  read(fd: number, length: number, position: number): Uint8Array;
  chmod(path: string, mode: number): void;
  /** -1 keeps the owner or the group. */
  chown(path: string, uid: number, gid: number): void;
  /** The path through every symbolic link; a `content://` document as it is. */
  realpath(path: string): string;
  /** access(2): F_OK, R_OK, W_OK, X_OK. */
  access(path: string, mode: number): void;
  mkdir(path: string, recursive?: boolean): void;
  rename(from: string, to: string): void;
  /** link(2): `path` as a hard link to `existing`. */
  link(existing: string, path: string): void;
  copyFile(from: string, to: string): void;
  remove(path: string, recursive?: boolean): void;
  /** Entry names; a directory's ends with "/". */
  readDir(path: string): string[];

  hash(algorithm: string, data: Uint8Array): Uint8Array;
  /** crypto.subtle primitives (native/src/android/qjs/subtle.rs). */
  ed25519Verify(key: Uint8Array, signature: Uint8Array, data: Uint8Array): boolean;
  /** AES-GCM with a 128-bit tag; decryption throws when the tag does not match. */
  aesGcm(encrypt: boolean, key: Uint8Array, iv: Uint8Array, data: Uint8Array, additionalData?: Uint8Array): Uint8Array;
  /** zlib-wrapped deflate ("deflate", with a level 0–9) or inflate ("inflate"); gzip members ("gzip", "gunzip"). */
  zlib(op: "deflate" | "inflate" | "gzip" | "gunzip", data: Uint8Array, level?: number): Uint8Array;
  random(size: number): Uint8Array;
  /** Resolved through `__tarveFetchDone(id, …)`; headers are flattened name/value pairs. */
  fetch(id: number, method: string, url: string, headers: string[], body?: Uint8Array): void;

  /**
   * A WebSocket connection (native/src/websocket.rs): its events come through
   * `__tarveWebSocketEvent(id, …)`, ending with "close". Headers are flattened name/value pairs.
   */
  wsOpen(id: number, url: string, protocols: string[], headers: string[]): void;
  /** False once the connection is not open. */
  wsSend(id: number, text: boolean, data: Uint8Array): boolean;
  /** `opening`: the app closed before "open" arrived, which fails the connection. */
  wsClose(id: number, opening: boolean, code?: number, reason?: string): void;
  /** Message bytes queued and not yet sent. */
  wsBuffered(id: number): number;

  /** Starts an inotify watch (native/src/fs_watch.rs); throws like readFile ("ENOENT: …"). Changes come through `__tarveWatchEvent(id, eventType, filename)`. */
  watch(id: number, path: string, recursive: boolean, persistent: boolean): void;
  /** Whether the watch keeps the app running (`ref()`/`unref()`). */
  watchRef(id: number, referenced: boolean): void;
  unwatch(id: number): void;
}

declare const __tarveHost: AndroidHost;

export const host: AndroidHost = __tarveHost;

/** Node's error shape (`code`, `syscall`, `path`) from the host's "ECODE: message". */
export function nodeError(error: unknown): Error {
  const message = error instanceof Error ? error.message : String(error);
  const code = /^([A-Z]+):/.exec(message)?.[1];
  return Object.assign(error instanceof Error ? error : new Error(message), code ? { code } : {});
}

export function hostCall<T>(call: () => T): T {
  try {
    return call();
  } catch (error) {
    throw nodeError(error);
  }
}
