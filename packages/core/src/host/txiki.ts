// txiki.js, and Android's QuickJS-ng host: the prelude's FFI (__tarveTxikiFfi), which mirrors
// bun:ffi. txiki.js's own tjs:ffi takes 64-bit integers as numbers and `ptr` only as a TypedArray,
// so raw addresses go as u64 numbers there; the Android host's takes them as bun:ffi does.
import { bunDefinitions, txikiDefinitions, txikiWide, widenFunctions } from "./ffi-types.ts";
import type { HostLibrary, RawDefinitions, RuntimeHost } from "./types.ts";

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
  };
}
