// Node.js 26.10+: node:ffi, node:sea, V8's collector through node:v8.
import { createRequire } from "node:module";
import { nodeDefinitions, nodeWide, widenFunctions } from "./ffi-types.ts";
import { HostFfiUnavailableError, type BlockingFd, type HostFfi, type RuntimeHost } from "./types.ts";

type NodeFfi = { dlopen(path: string, definitions: unknown): { functions: Record<string, unknown>; lib: { close(): void } } };

/**
 * node:fs looked up at run time, not imported: QuickJS bundles (txiki.js, Android) carry this file
 * too, and their fs shims have no readSync/writeSync. Bun shares it.
 */
export function nodeFsBlockingFd(fd: number): BlockingFd {
  const fs = process.getBuiltinModule("node:fs") as typeof import("node:fs");
  return {
    read: (target, offset, length) => fs.readSync(fd, target, offset, length, null),
    write: (source, offset, length) => fs.writeSync(fd, source, offset, length),
  };
}

/** node:ffi shipped in Node.js 26.10. */
function nodeFfiReason(node: string | undefined): string | undefined {
  if (!node) return "this JavaScript runtime exposes no FFI";
  const [major = 0, minor = 0] = node.split(".").map(Number);
  if (major < 26 || (major === 26 && minor < 10)) return `Node.js ${node} has no node:ffi; native plugins need Node.js 26.10+ or Bun`;
  return undefined;
}

export function createNodeHost(versions: Partial<Record<string, string>> = process.versions): RuntimeHost {
  const node = versions.node;
  const require = createRequire(import.meta.url);
  const unavailable = nodeFfiReason(node);
  const ffi: HostFfi = {
    backend: unavailable ? undefined : "node",
    unavailable,
    open(path, symbols) {
      let nodeFfi: NodeFfi;
      try {
        nodeFfi = require("node:ffi") as NodeFfi;
      } catch (error) {
        throw new HostFfiUnavailableError(`node:ffi is not available in Node.js ${node} (${(error as Error).message})`, { cause: error });
      }
      const library = nodeFfi.dlopen(path, nodeDefinitions(symbols));
      return { symbols: widenFunctions(library.functions, symbols, "bigint", nodeWide), close: () => library.lib.close() };
    },
  };
  let gc: (() => void) | null | undefined;
  return {
    kind: "node",
    label: `Node.js ${node ?? "unknown"}`,
    version: node,
    ffi,
    mainPath: undefined,
    which: command => command === "node" ? process.execPath : undefined,
    blockingFd: nodeFsBlockingFd,
    isSingleExecutable: () => (require("node:sea") as typeof import("node:sea")).isSea(),
    pacedGc: undefined,
    /** V8's full collection, exposed at run time. */
    fullGc() {
      if (gc !== undefined) return gc;
      gc = null;
      if (!node) return gc;
      try {
        (require("node:v8") as typeof import("node:v8")).setFlagsFromString("--expose-gc");
        const collect: unknown = (require("node:vm") as typeof import("node:vm")).runInNewContext("gc");
        if (typeof collect === "function") gc = collect as () => void;
      } catch {}
      return gc;
    },
  };
}
