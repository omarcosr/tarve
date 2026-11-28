import type { AndroidHost } from "./host";

type Library = ReturnType<AndroidHost["dlopen"]>;

/**
 * The FFI the Android prelude publishes as `__tarveTxikiFfi` (src/host/txiki.ts reads it).
 * Tarve's own library (`nativePath`) is the runtime the activity loaded: `own` answers its bridge
 * symbols with host calls, and any export a caller declares beyond them (threadsafe callbacks,
 * async plugin calls) is bound from that same loaded library through the host's FFI and kept
 * open for the process. Any other library (a plugin's ctx.loadLibrary) goes through the host's FFI.
 */
export function androidFfi(host: Pick<AndroidHost, "dlopen">, nativePath: string, own: object) {
  const kept: Library[] = [];
  return {
    dlopen(path: string, definitions: Parameters<AndroidHost["dlopen"]>[1]): Library {
      if (path.replace(/^.*[\\/]/, "") !== nativePath) return host.dlopen(path, definitions);
      const exports = Object.fromEntries(Object.entries(definitions).filter(([name]) => !(name in own)));
      const symbols = own as Library["symbols"];
      if (!Object.keys(exports).length) return { symbols, close() {} };
      const library = host.dlopen(nativePath, exports);
      kept.push(library);
      return { symbols: { ...library.symbols, ...symbols }, close() {} };
    },
  };
}
