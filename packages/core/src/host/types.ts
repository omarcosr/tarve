// The JavaScript runtime the app runs on, behind one interface: Tarve's code asks the host instead
// of testing for Bun, Node.js or txiki.js. One adapter per runtime (bun.ts, node.ts, txiki.ts);
// index.ts picks one, once. A new runtime (scriptc, Porffor, PerryTS, another QuickJS host) is one
// more adapter.
import type { FfiSymbols } from "../plugins/ffi";

/** Runtimes with an adapter. `quickjs` is the Android host: QuickJS-ng with txiki.js's FFI shape. */
export type RuntimeKind = "bun" | "node" | "txiki" | "quickjs";

/** The FFI a library opened with (`PluginLibrary.ffi`): Android's QuickJS host mirrors tjs:ffi. */
export type FfiBackend = "bun" | "node" | "txiki";

/** A library opened through the runtime's FFI. */
export interface HostLibrary {
  readonly symbols: Record<string, unknown>;
  close(): void;
}

/** bun:ffi declarations, which tjs:ffi shares: types spelled as given, `ptr` taking a TypedArray. */
export type RawDefinitions = Readonly<Record<string, { readonly args: readonly string[]; readonly returns: string }>>;

/** The runtime has an FFI module, but it failed to load (node:ffi behind a missing flag). */
export class HostFfiUnavailableError extends Error {
  override readonly name = "HostFfiUnavailableError";
}

export interface HostFfi {
  /** Which FFI this runtime offers, or undefined with `unavailable` saying why it has none. */
  readonly backend: FfiBackend | undefined;
  readonly unavailable?: string;
  /**
   * Opens `path` and binds `symbols`. i64/u64/ptr arguments take a number or a BigInt on every
   * runtime (ptr also null); functions without such arguments are the FFI's own. Throws
   * HostFfiUnavailableError when the FFI module cannot load.
   */
  open(path: string, symbols: FfiSymbols): HostLibrary;
  /**
   * The FFI's dlopen with bun:ffi declarations as given (a `ptr` argument takes a TypedArray).
   * Bun and txiki.js only: node:ffi declares types differently.
   */
  openRaw?(path: string, definitions: RawDefinitions): HostLibrary;
}

/** An app's entry started again in a Worker (`HostThreads.start`). */
export interface AppWorker {
  /**
   * What the process exits with once the native loop returned `loopCode` (the Worker ended): the
   * Worker's own exit code where the runtime tells it, after an error it ended with is printed.
   */
  exitCode(loopCode: number): Promise<number>;
}

/**
 * Threads, for macOS: AppKit runs only on the process main thread, so the native window takes it
 * and the app runs in a Worker (src/main-thread.ts).
 */
export interface HostThreads {
  /** Whether this runs on the process main thread, not in a Worker. */
  readonly isMain: boolean;
  /** Starts the script this process runs again in a Worker, with this process's arguments and preloads. */
  start(): AppWorker;
  /**
   * In a Worker: `process.stdin` reads, and `console`, `process.stdout` and `process.stderr`
   * write, the process's descriptors themselves, where the runtime passes a Worker's stdio
   * through the main thread, which the native loop holds: the output would wait for the app to
   * end, and so would the Worker, and the input would never come.
   */
  ownStdio(): void;
  /**
   * Whether a Worker hears the process's stop signals itself (txiki.js: libuv watches them from
   * any thread); where not, native hands them to it (tarve_main_claim, src/main-thread.ts).
   */
  readonly hearsSignals: boolean;
  /**
   * In a Worker that never ends on its own (txiki.js's, a web Worker, lives until closed): ends
   * it. Undefined where a Worker ends once nothing is left to run, as a process does.
   */
  readonly close?: () => void;
}

/** Blocking reads and writes on a file descriptor. */
export interface BlockingFd {
  read(target: Uint8Array, offset: number, length: number): number;
  write(source: Uint8Array, offset: number, length: number): number;
}

export interface RuntimeHost {
  readonly kind: RuntimeKind;
  /** Name and version, as an error report shows them: "Bun 1.3.1", "Node.js 26.10.0", "txiki.js 26.1.0". */
  readonly label: string;
  /** The runtime's version; undefined where it reports none. */
  readonly version: string | undefined;
  readonly ffi: HostFfi;
  /** The entry script the runtime started (`Bun.main`); undefined where the runtime has no such notion. */
  readonly mainPath: string | undefined;
  /** `command` on PATH, or the runtime's own executable for its own name; undefined when unknown. */
  which(command: string): string | undefined;
  /** Synchronous I/O on an inherited descriptor (the Android bridge fd); throws where the runtime has none. */
  blockingFd(fd: number): BlockingFd;
  /** Whether this process is a single executable whose modules are embedded files (a Node.js SEA). */
  isSingleExecutable(): boolean;
  /** zstd decompression, where the runtime has it (only Bun executables embed zstd assets). */
  zstdDecompressSync?(bytes: Uint8Array): Uint8Array;
  /** The engine's own collection, cheap enough to pace to animation (`Bun.gc`); undefined elsewhere. */
  readonly pacedGc: ((sync: boolean) => void) | undefined;
  /** A full, synchronous collection, or null where the engine exposes none (txiki.js, QuickJS). */
  fullGc(): (() => void) | null;
  /** Workers for a macOS app (src/main-thread.ts); undefined where the runtime has none (Android's QuickJS). */
  readonly threads: HostThreads | undefined;
}
