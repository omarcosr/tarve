// Exclusive file locks held by this process (native/src/file_lock.rs), the same on Bun, Node.js,
// txiki.js and Android's QuickJS runtime.
import { ownLibraryPath } from "./bridge/binding";
import { runtimeHost } from "./host";

/** An exclusive lock on a file, held by this process (`lockFile`). */
export interface FileLock {
  /** The file locked, as given. */
  readonly path: string;
  /** Lets the lock go; the file stays. Again, or after `remove`, it does nothing. */
  release(): void;
  /** Deletes the file while still holding it, so no other locker takes it in between, then lets the lock go. */
  remove(): void;
}

/** Each writes its error into the buffer passed (UTF-8, then a 0 byte) when it returns -1. */
interface LockSymbols {
  tarve_file_lock(path: Uint8Array, length: number, error: Uint8Array, capacity: number): number;
  tarve_file_unlock(id: number, remove: number, error: Uint8Array, capacity: number): number;
}

let library: { symbols: LockSymbols } | undefined;

/** Opened on first use and kept for the process (txiki.js unloads a library whose handle is collected). */
function symbols(): LockSymbols {
  library ??= runtimeHost().ffi.open(ownLibraryPath("lockFile"), {
    tarve_file_lock: { args: ["buffer", "u32", "buffer", "u32"], returns: "i32" },
    tarve_file_unlock: { args: ["i32", "u32", "buffer", "u32"], returns: "i32" },
  }) as unknown as { symbols: LockSymbols };
  return library.symbols;
}

/** Node's error shape from native's message ("ENOENT: …"). */
function nativeError(out: Uint8Array, path: string): Error {
  const end = out.indexOf(0);
  const message = new TextDecoder().decode(out.subarray(0, end < 0 ? out.length : end));
  const code = /^([A-Z][A-Z0-9]*):/.exec(message)?.[1];
  return Object.assign(new Error(message), { path }, code ? { code } : {});
}

/**
 * Takes an exclusive lock on the file at `path` (made when missing) for this process, or returns
 * undefined while another holder has it: another process, or another lock of this one. The OS
 * lets it go when the process ends, however it ends (a crash, a kill), so a lock that is free
 * tells that its last holder is gone. Windows opens the file without sharing (no other program
 * opens it meanwhile); elsewhere it is `flock`, which only other lockers respect. Throws Node's
 * error (`code`: ENOENT when the folder is missing, EACCES or EPERM, EISDIR) when the file cannot
 * be opened. Bun, Node.js, txiki.js and Android's QuickJS runtime; not Bun on Android, whose
 * native library runs in another process.
 */
export function lockFile(path: string): FileLock | undefined {
  const native = symbols();
  const bytes = new TextEncoder().encode(path);
  const error = new Uint8Array(1024);
  const id = native.tarve_file_lock(bytes, bytes.length, error, error.length);
  if (id === 0) return undefined;
  if (id < 0) throw nativeError(error, path);
  let held = true;
  const unlock = (remove: boolean) => {
    if (!held) return;
    held = false;
    if (native.tarve_file_unlock(id, remove ? 1 : 0, error, error.length) < 0) throw nativeError(error, path);
  };
  return { path, release: () => unlock(false), remove: () => unlock(true) };
}
