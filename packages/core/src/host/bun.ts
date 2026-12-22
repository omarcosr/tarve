// Bun: bun:ffi, Bun.main, Bun.which, Bun.gc, Bun.zstdDecompressSync.
// The Bun global arrives as an argument, never named here: QuickJS bundles carry this file too,
// and their build refuses unguarded uses of it (txiki-build.ts assertAvailable).
import { createRequire } from "node:module";
import { bunDefinitions } from "./ffi-types.ts";
import { nodeFsBlockingFd, nodeThreads } from "./node.ts";
import type { HostLibrary, RuntimeHost } from "./types.ts";

/** The parts of the Bun global the host uses. */
export interface BunGlobal {
  readonly main: string;
  which(command: string): string | null;
  gc(force: boolean): void;
  zstdDecompressSync(bytes: Uint8Array): Uint8Array;
}

export function createBunHost(bun: BunGlobal, version: string | undefined): RuntimeHost {
  let ffi: typeof import("bun:ffi") | undefined;
  const dlopen = (path: string, definitions: unknown): HostLibrary => {
    ffi ??= createRequire(import.meta.url)("bun:ffi") as typeof import("bun:ffi");
    return ffi.dlopen(path, definitions as Parameters<typeof ffi.dlopen>[1]) as unknown as HostLibrary;
  };
  const gc = bun.gc;
  return {
    kind: "bun",
    label: `Bun ${version}`,
    version,
    ffi: {
      backend: "bun",
      open: (path, symbols) => dlopen(path, bunDefinitions(symbols)),
      openRaw: dlopen,
    },
    get mainPath() { return bun.main; },
    which: command => bun.which(command) ?? undefined,
    blockingFd: nodeFsBlockingFd,
    isSingleExecutable: () => false,
    zstdDecompressSync: bytes => bun.zstdDecompressSync(bytes),
    pacedGc: gc,
    fullGc: () => () => gc(true),
    threads: nodeThreads(() => bun.main, true),
  };
}
