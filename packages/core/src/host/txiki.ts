// txiki.js, and Android's QuickJS-ng host: the prelude's FFI (__tarveTxikiFfi), which mirrors
// bun:ffi. txiki.js's own tjs:ffi takes 64-bit integers as numbers and `ptr` only as a TypedArray,
// so raw addresses go as u64 numbers there; the Android host's takes them as bun:ffi does.
import { bunDefinitions, txikiDefinitions, txikiWide, widenFunctions } from "./ffi-types.ts";
import type { HostLibrary, HostThreads, RawDefinitions, RuntimeHost } from "./types.ts";

interface TxikiScope {
  /** Defined in a Worker only. */
  postMessage?: unknown;
  close?: () => void;
  Worker: new (specifier: string) => unknown;
  /** The app's bundle as a file a Worker loads, extracted by the prelude of a macOS executable (txiki-build.ts). */
  __tarveWorkerEntry?: string;
}

/**
 * txiki.js's Workers use the process's descriptors and hear its signals themselves, and, as web
 * Workers, live until closed: a macOS app's ends once the app is done (src/main-thread.ts).
 */
function txikiThreads(): HostThreads {
  const scope = globalThis as unknown as TxikiScope;
  return {
    get isMain() { return typeof scope.postMessage !== "function"; },
    start() {
      const entry = scope.__tarveWorkerEntry;
      if (!entry) throw new Error("This txiki.js executable holds no app bundle for a Worker: build it with tarve build --runtime txiki --target darwin-*.");
      // An error the Worker ends with is printed there, and ends the native loop with 1 (tarve_main_attach).
      new scope.Worker(entry);
      return { exitCode: loopCode => Promise.resolve(loopCode) };
    },
    ownStdio() {},
    hearsSignals: true,
    close: () => scope.close!(),
  };
}

/** What the prelude (txiki/prelude.ts, android/prelude.ts) publishes as __tarveTxikiFfi. */
export interface TxikiFfi {
  dlopen(path: string, definitions: RawDefinitions): HostLibrary;
}

/** `tjs` is txiki.js's global; the Android prelude defines one without a version. */
export function createTxikiHost(ffi: TxikiFfi, tjs: { readonly version?: unknown } | undefined): RuntimeHost {
  const version = typeof tjs?.version === "string" ? tjs.version : undefined;
  const txiki = version !== undefined;
  return {
    kind: txiki ? "txiki" : "quickjs",
    label: `txiki.js ${version ?? ""}`.trim(),
    version,
    ffi: {
      backend: "txiki",
      open(path, symbols) {
        if (!txiki) return ffi.dlopen(path, bunDefinitions(symbols));
        const library = ffi.dlopen(path, txikiDefinitions(symbols));
        return { symbols: widenFunctions(library.symbols, symbols, "number", txikiWide), close: () => library.close() };
      },
      openRaw: (path, definitions) => ffi.dlopen(path, definitions),
    },
    mainPath: undefined,
    which: () => undefined,
    blockingFd() {
      throw new Error("Synchronous file descriptor I/O is not available on txiki.js/QuickJS");
    },
    isSingleExecutable: () => false,
    pacedGc: undefined,
    fullGc: () => null,
    // Android's QuickJS host runs beside the activity's own main thread.
    threads: txiki ? txikiThreads() : undefined,
  };
}
