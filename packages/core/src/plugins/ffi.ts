// `ctx.loadLibrary`: opens a plugin's native library with the FFI of the JavaScript runtime
// the app runs on, from one typed symbol declaration. Bun: bun:ffi. Node.js 26.10+: node:ffi.
// txiki.js/QuickJS (and the Android host): the prelude's tjs:ffi, which mirrors bun:ffi.
// The Go runtime has no JavaScript and loads no plugins. Anything else fails with
// PluginFfiUnsupportedError rather than a cryptic module-not-found error.
import { HostFfiUnavailableError, runtimeHost, type FfiBackend, type HostLibrary } from "../host/index.ts";
import { repairAsset } from "#tarve/assets";
import type { AsyncQueue } from "./async-call";
import type { PointerFunction } from "./pointer";

type BindPointer = (address: number | bigint, signature: FfiSymbol & { readonly async?: false }) => (...args: never[]) => unknown;

/**
 * `async` symbols' queue maker and `pointerFunction` (for PluginLibrary.pointerFunction), registered by
 * ./async-call.ts (imported by @tarve/core's entry): this module stays free of the threadsafe-callback
 * and bridge modules they need.
 */
let asyncQueue: ((path: string, owner: string) => AsyncQueue) | undefined;
let bindPointer: BindPointer | undefined;
export function registerAsyncCalls(create: (path: string, owner: string) => AsyncQueue, pointer: BindPointer): void {
  asyncQueue = create;
  bindPointer = pointer;
}

export type { FfiBackend };

/** C types a plugin symbol takes or returns. */
export type FfiType =
  | "void" | "bool"
  | "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64"
  | "f32" | "f64"
  /** A raw address (number or bigint). */
  | "ptr"
  /** A TypedArray/Buffer passed by address: strings go in as NUL-terminated UTF-8 bytes. */
  | "buffer";

export interface FfiSymbol {
  readonly args: readonly FfiType[];
  /** Default: "void". */
  readonly returns?: FfiType;
  /**
   * Runs each call on the native worker thread of the library (its async calls run in order, one at
   * a time) and returns a Promise, so a slow call does not freeze the UI. Each open library has a
   * worker of its own: open it again for calls that should not wait on these. Buffer arguments are kept
   * alive until the call ends; do not change them meanwhile. i64/u64/ptr results come back as
   * BigInt. Up to 4 buffer arguments; stack arguments as `pointerFunction`.
   */
  readonly async?: boolean;
}

export type FfiSymbols = Readonly<Record<string, FfiSymbol>>;

type ArgValue<T> =
  T extends "bool" ? boolean :
  T extends "i64" | "u64" ? number | bigint :
  T extends "ptr" ? number | bigint | null :
  T extends "buffer" ? ArrayBufferView | null :
  number;

type ReturnValue<T> =
  T extends "void" | undefined ? void :
  T extends "bool" ? boolean :
  T extends "i64" | "u64" | "ptr" ? number | bigint :
  T extends "buffer" ? never :
  number;

/** What an `async` symbol's Promise resolves to: 64-bit integers and addresses always as BigInt. */
type AsyncReturnValue<T> =
  T extends "void" | undefined ? void :
  T extends "bool" ? boolean :
  T extends "i64" | "u64" | "ptr" ? bigint :
  number;

export type ArgValues<A extends readonly FfiType[]> = { -readonly [K in keyof A]: ArgValue<A[K]> };

/** The JavaScript functions a symbol declaration gives. */
export type FfiFunctions<S extends FfiSymbols> = {
  readonly [K in keyof S]: S[K] extends { readonly async: true } ? AsyncFunction<S[K]>
    : S[K] extends { readonly async: false } ? SyncFunction<S[K]>
    // `async` known only at run time (a `boolean`): either.
    : S[K] extends { readonly async: boolean } ? AsyncFunction<S[K]> | SyncFunction<S[K]>
    : SyncFunction<S[K]>;
};
type AsyncFunction<S extends FfiSymbol> = (...args: ArgValues<S["args"]>) => Promise<AsyncReturnValue<S["returns"]>>;
type SyncFunction<S extends FfiSymbol> = (...args: ArgValues<S["args"]>) => ReturnValue<S["returns"]>;

/** What `PluginLibrary.pointerFunction` binds: a Promise-returning function for `async: true`. */
export type LibraryPointerFunction<S extends FfiSymbol> =
  S extends { readonly async: true } ? AsyncFunction<S>
    // `args` keeps this from being a weak type, which a signature without `async` would not match.
    : S extends { readonly args: readonly FfiType[]; readonly async?: false } ? PointerFunction<S>
    // `async` known only at run time (a `boolean`, as in a plain FfiSymbol): either.
    : AsyncFunction<S> | PointerFunction<S>;

export interface PluginLibrary<S extends FfiSymbols> {
  /** Absolute path of the opened library. */
  readonly path: string;
  /** Which FFI opened it. */
  readonly ffi: FfiBackend;
  readonly symbols: FfiFunctions<S>;
  /**
   * Binds the C function at `address` (a COM method from a vtable, a function GetProcAddress or
   * dlsym found) with `signature`, as `pointerFunction` does. With `async: true` each call runs on
   * this library's worker thread, in order with its async symbols and other async pointer
   * functions, and returns a Promise: what needs one thread (CoInitializeEx, then the COM objects
   * created and called there) can share it. Throws once the library is closed.
   */
  pointerFunction<const P extends FfiSymbol>(address: number | bigint, signature: P): LibraryPointerFunction<P>;
  /** Closes the library; the plugin host also closes it when the app closes. */
  close(): void;
}

/** This runtime has no FFI Tarve plugins can use. */
export class PluginFfiUnsupportedError extends Error {
  override readonly name = "PluginFfiUnsupportedError";
}

const RETURN_TYPES = new Set<FfiType>(["void", "bool", "i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64", "f32", "f64", "ptr"]);
const ARG_TYPES = new Set<FfiType>([...RETURN_TYPES, "buffer" as const].filter(type => type !== "void"));

export function validateSymbols(symbols: FfiSymbols): void {
  const names = Object.keys(symbols);
  if (!names.length) throw new TypeError("loadLibrary needs at least one symbol declaration");
  for (const name of names) {
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) throw new TypeError(`Invalid native symbol name: ${name}`);
    const symbol = symbols[name]!;
    if (!symbol || !Array.isArray(symbol.args)) throw new TypeError(`Native symbol ${name} needs an args array`);
    for (const type of symbol.args) if (!ARG_TYPES.has(type)) throw new TypeError(`Native symbol ${name}: unsupported argument type ${String(type)}`);
    if (symbol.returns !== undefined && !RETURN_TYPES.has(symbol.returns)) {
      throw new TypeError(`Native symbol ${name}: unsupported return type ${String(symbol.returns)}`);
    }
    if (symbol.async !== undefined && typeof symbol.async !== "boolean") throw new TypeError(`Native symbol ${name}: async must be a boolean`);
  }
}

/** Which FFI this process offers plugins, or why it offers none. */
export function detectFfi(): { backend: FfiBackend } | { backend: undefined; reason: string } {
      const { ffi } = runtimeHost();
      return ffi.backend ? { backend: ffi.backend } : { backend: undefined, reason: ffi.unavailable ?? "this JavaScript runtime exposes no FFI" };
}

/** Opens `path` and binds `symbols`. Throws PluginFfiUnsupportedError when the runtime has no FFI. */
export function openPluginLibrary<const S extends FfiSymbols>(path: string, symbols: S, owner = "plugin"): PluginLibrary<S> {
      validateSymbols(symbols);
      const { ffi } = runtimeHost();
      if (!ffi.backend) {
        throw new PluginFfiUnsupportedError(`${owner}: cannot load native library ${path}: ${ffi.unavailable ?? "this JavaScript runtime exposes no FFI"}.`);
      }
      let library: HostLibrary;
      try {
        try {
          library = ffi.open(path, symbols);
        } catch (error) {
          // A cached copy is trusted by its size; one that does not load is extracted again, once.
          if (error instanceof HostFfiUnavailableError || !repairAsset(path)) throw error;
          library = ffi.open(path, symbols);
        }
      } catch (error) {
        if (error instanceof HostFfiUnavailableError) throw new PluginFfiUnsupportedError(`${owner}: ${error.message}.`);
        throw new Error(`${owner}: could not load native library ${path}: ${(error as Error).message}`, { cause: error });
      }
      const asyncNames = Object.keys(symbols).filter(name => symbols[name]!.async);
      let queue: AsyncQueue | undefined;
      // Opened with the first async symbol or pointer function: one worker for all of them.
      const openQueue = (): AsyncQueue => {
        if (!asyncQueue) throw new Error(`${owner}: async calls need @tarve/core's entry module (plugins/async-call.ts) loaded`);
        return queue ??= asyncQueue(path, owner);
      };
      let bound = library.symbols;
      if (asyncNames.length) {
        try {
          const created = openQueue();
          bound = { ...library.symbols, ...Object.fromEntries(asyncNames.map(name => [name, created.bind(name, symbols[name]!)])) };
        } catch (error) {
          if (queue) queue.close(() => library.close());
          else library.close();
          throw error;
        }
      }
      let closed = false;
      return {
        path,
        ffi: ffi.backend,
        symbols: bound as FfiFunctions<S>,
        pointerFunction<const P extends FfiSymbol>(address: number | bigint, signature: P): LibraryPointerFunction<P> {
          if (closed) throw new Error(`${owner}: pointerFunction: ${path} is closed`);
          validateSymbols({ pointerFunction: signature });
          if (signature.async) return openQueue().bindAddress(address, signature) as LibraryPointerFunction<P>;
          if (!bindPointer) throw new Error(`${owner}: pointerFunction needs @tarve/core's entry module (plugins/async-call.ts) loaded`);
          return bindPointer(address, signature as FfiSymbol & { readonly async?: false }) as LibraryPointerFunction<P>;
        },
        close() {
          if (closed) return;
          closed = true;
          // Async calls in flight run to their end before the library goes away.
          if (queue) queue.close(() => library.close());
          else library.close();
        },
      };
}
