/**
 * First module of a Tarve txiki.js executable. It gives the core the Node globals it
 * expects, then extracts the native library and assets embedded in the executable into
 * the shared asset cache, before any app module runs (the bundle keeps this order, and
 * the top-level await holds the modules after it).
 */
import * as ffi from "tjs:ffi";
import { createHash } from "tjs:hashing";
import path from "tjs:path";
import { createFetch } from "./fetch";
import { installIntl } from "./intl";
import { Buffer } from "./shims/buffer";
import { EventEmitter } from "./shims/events";
import { withWindowsEncodings } from "./text-decoder";

declare const TARVE_TXIKI_PLATFORM: "win32" | "linux" | "darwin";
declare const TARVE_TXIKI_ARCH: "x64" | "arm64";
declare const TARVE_TXIKI_NATIVE_NAME: string;
/** The app's bundle a macOS executable embeds for its Worker (txiki-build.ts, src/main-thread.ts). */
const WORKER_BUNDLE = "tarve-app.js";

/** One file of the blob txiki-build.ts places before the txiki.js payload. */
interface EmbeddedFile {
  name: string;
  offset: number;
  length: number;
  size: number;
  sha256: string;
  gzip: boolean;
}

const TXIKI_MAGIC = "tx1k1.js";
const BLOB_MAGIC = "TARVEBLB";
const decoder = new TextDecoder();
const globals = globalThis as Record<string, unknown>;

installIntl();
globals.fetch = createFetch(globalThis.fetch.bind(globalThis));
globals.Buffer = Buffer;
globals.TextDecoder = withWindowsEncodings(globalThis.TextDecoder);
// tjs:ffi frees a library (FreeLibrary/dlclose) once its object is collected, even while its
// symbols are still held: a call then jumps into unmapped code (0xC0000005). Bun keeps a library
// loaded until close(), so this does too.
const openLibraries = new Set<object>();
globals.__tarveTxikiFfi = {
  ...ffi,
  dlopen(...args: Parameters<typeof ffi.dlopen>) {
    const library = ffi.dlopen(...args);
    openLibraries.add(library);
    return {
      symbols: library.symbols,
      close() {
        if (openLibraries.delete(library)) library.close();
      },
    };
  },
};
globals.__tarveDirname = path.dirname(tjs.exePath);
globals.setImmediate ??= (callback: (...args: unknown[]) => void, ...args: unknown[]) => setTimeout(callback, 0, ...args);
let exiting = false;
const process = {
  platform: TARVE_TXIKI_PLATFORM,
  arch: TARVE_TXIKI_ARCH,
  pid: tjs.pid,
  env: tjs.env,
  // A compiled app: [exe, ...args]. `tjs run app.js ...args` (debugging a bundle): [tjs, "run", app.js, ...args].
  argv: tjs.args[1] === "run" ? [tjs.exePath, ...tjs.args.slice(2)] : [tjs.exePath, tjs.exePath, ...tjs.args.slice(1)],
  execArgv: [],
  execPath: tjs.exePath,
  versions: { tjs: tjs.version, quickjs: String(tjs.engine.versions.quickjs) },
  exitCode: undefined as number | undefined,
  // Node emits "exit" before ending (pack boot confirmation and single-instance release
  // listen to it); a listener may still change exitCode, a throwing one ends with 1.
  exit(code?: number): never {
    if (code !== undefined) this.exitCode = code;
    if (!exiting) {
      exiting = true;
      try {
        processEvents.emit("exit", this.exitCode ?? 0);
      } catch (error) {
        console.error(error);
        return tjs.exit(1);
      }
    }
    return tjs.exit(this.exitCode ?? 0);
  },
  kill(pid: number, signal: string | number = "SIGTERM"): true {
    if (pid !== (pid | 0)) throw new TypeError(`The "pid" argument must be an integer. Received ${pid}`);
    if (signal === 0) processExists(pid);
    else tjs.kill(pid, signal);
    return true;
  },
  cwd: () => tjs.cwd,
  chdir: (directory: string) => tjs.chdir(directory),
  memoryUsage: () => ({ rss: 0, heapTotal: 0, heapUsed: 0, external: 0, arrayBuffers: 0 }),
  nextTick: (callback: (...args: unknown[]) => void, ...args: unknown[]) => queueMicrotask(() => callback(...args)),
  on(event: string, listener: (...args: any[]) => void) { processEvents.on(event, listener); watchSignal(event); return this; },
  once(event: string, listener: (...args: any[]) => void) { processEvents.once(event, listener); watchSignal(event); return this; },
  off(event: string, listener: (...args: any[]) => void) { processEvents.off(event, listener); watchSignal(event); return this; },
  removeListener(event: string, listener: (...args: any[]) => void) { processEvents.off(event, listener); watchSignal(event); return this; },
  emit: (event: string, ...args: unknown[]) => processEvents.listenerCount(event) > 0 && processEvents.emit(event, ...args),
  listenerCount: (event: string) => processEvents.listenerCount(event),
};
globals.process = process;

// The library objects are kept, not only their symbols: tjs:ffi unloads a collected library.
let kernelProbe: ReturnType<typeof openKernelProbe> | undefined;
const openKernelProbe = () => ffi.dlopen("kernel32.dll", {
  OpenProcess: { args: ["u32", "i32", "u32"], returns: "u64" },
  WaitForSingleObject: { args: ["u64", "u32"], returns: "u32" },
  CloseHandle: { args: ["u64"], returns: "i32" },
  GetLastError: { args: [], returns: "u32" },
});
let libcProbe: ReturnType<typeof openLibcProbe> | undefined;
const openLibcProbe = () => ffi.dlopen(TARVE_TXIKI_PLATFORM === "darwin" ? "libSystem.B.dylib" : "libc.so.6", { kill: { args: ["i32", "i32"], returns: "i32" } });

/**
 * process.kill(pid, 0), which tjs.kill refuses: throws ESRCH when no such process runs and EPERM
 * when it runs but this user may not signal it, as libuv's uv_kill does for Node.js and Bun.
 */
function processExists(pid: number): void {
  let code: "ESRCH" | "EPERM" | undefined;
  if (TARVE_TXIKI_PLATFORM === "win32") {
    const k = (kernelProbe ??= openKernelProbe()).symbols;
    // libuv's access: PROCESS_TERMINATE | PROCESS_QUERY_INFORMATION | SYNCHRONIZE.
    const handle = Number(k.OpenProcess(0x1 | 0x400 | 0x100000, 0, pid));
    if (!handle) code = k.GetLastError() === 5 ? "EPERM" : "ESRCH";
    else {
      // Signalled: it exited and only an open handle keeps it; WAIT_TIMEOUT: it runs.
      if (k.WaitForSingleObject(handle, 0) !== 0x102) code = "ESRCH";
      k.CloseHandle(handle);
    }
  } else if ((libcProbe ??= openLibcProbe()).symbols.kill(pid, 0) !== 0) {
    code = ffi.errno() === 1 ? "EPERM" : "ESRCH";
  }
  if (code) throw Object.assign(new Error(`kill ${code}`), { code, syscall: "kill" });
}
// txiki.js reports uncaught errors and unhandled rejections as window events; Node's process
// events (createApp's onError listens to them) take them when they have a listener.
const processEvents = new EventEmitter();
// Node's signal events ("SIGINT", …): txiki.js watches a signal while the process event has a
// listener, and leaves it to its default action (ending the process) otherwise.
const signalWatchers = new Map<string, () => void>();
function watchSignal(event: string): void {
  if (!event.startsWith("SIG")) return;
  const watcher = signalWatchers.get(event);
  if (processEvents.listenerCount(event) === 0) {
    if (watcher) tjs.removeSignalListener(event, watcher);
    signalWatchers.delete(event);
  } else if (!watcher) {
    const deliver = () => { processEvents.emit(event, event); watchSignal(event); };
    try {
      tjs.addSignalListener(event, deliver);
    } catch {
      // Not a signal on this platform: a plain event, as in Node.
      return;
    }
    signalWatchers.set(event, deliver);
  }
}
const windowEvents = globalThis as unknown as { addEventListener?(type: string, listener: (event: Event & { reason?: unknown; promise?: unknown; error?: unknown }) => void): void };
windowEvents.addEventListener?.("unhandledrejection", event => {
  if (processEvents.listenerCount("unhandledRejection") && processEvents.emit("unhandledRejection", event.reason, event.promise)) event.preventDefault();
});
// A timer callback that throws ends txiki.js without an event: with an "uncaughtException"
// listener the error is the listener's, as in Node; without one it still ends the process.
for (const name of ["setTimeout", "setInterval"] as const) {
  const schedule = globals[name] as (callback: (...args: unknown[]) => void, delay?: number, ...args: unknown[]) => unknown;
  globals[name] = (callback: (...args: unknown[]) => void, delay?: number, ...args: unknown[]) => schedule((...values: unknown[]) => {
    try {
      callback(...values);
    } catch (error) {
      if (!processEvents.listenerCount("uncaughtException")) throw error;
      processEvents.emit("uncaughtException", error, "uncaughtException");
    }
  }, delay, ...args);
}

async function readAt(file: TjsFileHandle, position: number, length: number): Promise<Uint8Array> {
  const bytes = new Uint8Array(length);
  let read = 0;
  while (read < length) {
    const count = await file.read(bytes.subarray(read), position + read);
    if (!count) throw new Error("The executable is truncated: rebuild it.");
    read += count;
  }
  return bytes;
}

function uint32(bytes: Uint8Array, offset: number): number {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(offset, true);
}

async function embeddedFiles(): Promise<{ files: EmbeddedFile[]; read(file: EmbeddedFile): Promise<Uint8Array>; close(): Promise<void> }> {
  const exe = await tjs.open(tjs.exePath, "r");
  const blob = { read: (file: EmbeddedFile) => readAt(exe, file.offset, file.length), close: () => exe.close() };
  const { size } = await exe.stat();
  const trailer = await readAt(exe, size - 12, 12);
  if (decoder.decode(trailer.subarray(0, 8)) !== TXIKI_MAGIC) return { files: [], ...blob };
  const payload = uint32(trailer, 8);
  const header = await readAt(exe, payload - 16, 16);
  if (decoder.decode(header.subarray(8)) !== BLOB_MAGIC) return { files: [], ...blob };
  const indexLength = uint32(header, 0);
  const index = await readAt(exe, payload - 16 - indexLength, indexLength);
  return { files: JSON.parse(decoder.decode(index)) as EmbeddedFile[], ...blob };
}

/** Compressed bytes given to DecompressionStream at a time: 256 KiB extracts faster than 16, 64 or 1024. */
const INFLATE_CHUNK = 256 * 1024;

/** `file`'s bytes, in the pieces DecompressionStream gives them, once they match the size and sha256 the build recorded. */
async function contents(file: EmbeddedFile, stored: Uint8Array): Promise<Uint8Array[]> {
  const pieces: Uint8Array[] = [];
  const hash = createHash("sha256");
  let size = 0;
  const add = (bytes: Uint8Array) => {
    pieces.push(bytes);
    hash.update(bytes);
    size += bytes.length;
  };
  if (!file.gzip) add(stored);
  else {
    const stream = new DecompressionStream("gzip");
    const writer = stream.writable.getWriter();
    const reader = stream.readable.getReader();
    const input = (async () => {
      for (let at = 0; at < stored.length; at += INFLATE_CHUNK) await writer.write(stored.subarray(at, at + INFLATE_CHUNK) as Uint8Array<ArrayBuffer>);
      await writer.close();
    })();
    const output = (async () => {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) return;
        add(value);
      }
    })();
    await Promise.all([input, output]);
  }
  if (size !== file.size || hash.digest("hex") !== file.sha256) {
    throw new Error(`Embedded file ${file.name} does not match its build-time digest; rebuild the executable.`);
  }
  return pieces;
}

async function sizeOf(file: string): Promise<number | undefined> {
  try { return (await tjs.stat(file)).size; } catch { return undefined; }
}

/** The per-user asset cache of materializeAsset (src/embedded-assets.ts, assetCacheRoot). */
function assetCacheRoot(): string {
  if (TARVE_TXIKI_PLATFORM === "win32") return path.join(tjs.tmpDir, "tarve-assets");
  const xdg = tjs.env.XDG_CACHE_HOME;
  return path.join(xdg?.startsWith("/") ? xdg : path.join(tjs.homeDir, ".cache"), "tarve", "assets");
}

let temporaryRoot: Promise<string> | undefined;

/** Where the cache goes when the home is not writable: <tmp>/tarve-assets-<uid>, only as this user's own 0700 directory. */
function privateTemporaryRoot(): Promise<string> {
  return temporaryRoot ??= (async () => {
    const uid = tjs.system.userInfo.userId;
    const directory = path.join(tjs.tmpDir, `tarve-assets-${uid}`);
    await tjs.makeDir(directory, { mode: 0o700 }).catch(() => {});
    const stat = await tjs.lstat(directory);
    if (!stat.isDirectory || stat.isSymbolicLink || stat.uid !== uid || (stat.mode & 0o077) !== 0) {
      throw new Error(`The asset cache ${directory} is not a private directory of this user; remove it and retry.`);
    }
    return directory;
  })();
}

/** The cache root each copy went to: plugins' libraries (materializeAsset) follow the native library. */
let usedRoot: string | undefined;

/**
 * Same cache layout as materializeAsset: <cache>/<sha256>/<name>, written once. A copy in the
 * per-user cache, else in the temporary one (a home that is not writable: a container's HOME=/,
 * systemd's ProtectHome). `broken`: a copy that did not load, replaced.
 */
async function materialize(file: EmbeddedFile, read: (file: EmbeddedFile) => Promise<Uint8Array>, broken?: string): Promise<string> {
  const preferred = assetCacheRoot();
  const cached = async (root: string | undefined) => {
    const target = root && path.join(root, file.sha256, file.name);
    if (!target || await sizeOf(target) !== file.size) return undefined;
    usedRoot = root;
    return target;
  };
  if (broken) await tjs.remove(broken).catch(() => {});
  else {
    const found = await cached(preferred) ?? (TARVE_TXIKI_PLATFORM === "win32" ? undefined : await cached(await privateTemporaryRootIfPresent()));
    if (found) return found;
  }
  const pieces = await contents(file, await read(file));
  let root = preferred;
  let target: string;
  try {
    target = await publish(path.join(root, file.sha256), file, pieces);
  } catch (error) {
    if (TARVE_TXIKI_PLATFORM === "win32") throw error;
    root = await privateTemporaryRoot();
    target = await publish(path.join(root, file.sha256), file, pieces);
  }
  usedRoot = root;
  return target;
}

/** The temporary cache when it exists already (a copy there is used only once it checks out). */
async function privateTemporaryRootIfPresent(): Promise<string | undefined> {
  if (await sizeOf(path.join(tjs.tmpDir, `tarve-assets-${tjs.system.userInfo.userId}`)) === undefined) return undefined;
  return privateTemporaryRoot();
}

async function publish(directory: string, file: EmbeddedFile, pieces: readonly Uint8Array[]): Promise<string> {
  const target = path.join(directory, file.name);
  await tjs.makeDir(directory, { recursive: true, mode: 0o700 });
  const temporary = `${target}.${crypto.randomUUID()}.tmp`;
  // Flushed before the rename: a crash leaves no truncated copy of the right name.
  const handle = await tjs.open(temporary, "wx");
  try {
    for (const bytes of pieces) for (let done = 0; done < bytes.length;) done += await handle.write(bytes.subarray(done));
    await handle.sync();
  } finally {
    await handle.close();
  }
  try {
    await tjs.rename(temporary, target);
  } catch (error) {
    // A simultaneous launch published it first (Windows refuses to replace a loaded DLL).
    await tjs.remove(temporary).catch(() => {});
    if (await sizeOf(target) !== file.size) throw error;
  }
  return target;
}

const blob = await embeddedFiles();
try {
  const paths: Record<string, string> = {};
  for (const file of blob.files) paths[file.name] = await materialize(file, blob.read);
  // A cached copy is trusted by its size: load the library here, while it can still be extracted
  // again, once, if it does not load. The handle stays open, so the app's own open reuses it.
  const native = blob.files.find(file => file.name === TARVE_TXIKI_NATIVE_NAME);
  if (native) {
    const definitions = { tarve_abi_version: { args: [], returns: "u32" } } as const;
    let library: object;
    try {
      library = ffi.dlopen(paths[native.name]!, definitions);
    } catch {
      paths[native.name] = await materialize(native, blob.read, paths[native.name]);
      library = ffi.dlopen(paths[native.name]!, definitions);
    }
    openLibraries.add(library);
  }
  globals.__tarveAssets = paths;
  globals.__tarveAssetCacheRoot = usedRoot;
  globals.__tarveNativePath = paths[TARVE_TXIKI_NATIVE_NAME] ?? tjs.env.TARVE_NATIVE;
  // `tjs run <bundle>` (a bundle TARVE_TXIKI_DEBUG kept): the bundle is the Worker's itself.
  globals.__tarveWorkerEntry = paths[WORKER_BUNDLE] ?? (tjs.args[1] === "run" ? path.resolve(tjs.cwd, tjs.args[2]!) : undefined);
} finally {
  await blob.close();
}
