// Node.js 26.10+: node:ffi, node:sea, V8's collector through node:v8.
import { createRequire } from "node:module";
import { nodeDefinitions, nodeWide, widenFunctions } from "./ffi-types.ts";
import { HostFfiUnavailableError, type BlockingFd, type HostFfi, type HostThreads, type RuntimeHost } from "./types.ts";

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

/**
 * Workers through node:worker_threads, looked up at run time as node:fs is. Bun shares them: its
 * Workers take its `--preload` modules (framework plugins, src/main-thread.ts) and `--smol` only
 * when given; Node.js passes its options on to them itself.
 */
export function nodeThreads(entry: () => string, bun: boolean): HostThreads {
  const threads = () => process.getBuiltinModule("node:worker_threads") as typeof import("node:worker_threads");
  return {
    get isMain() { return threads().isMainThread; },
    start() {
      const worker = new (threads().Worker)(entry(), { argv: process.argv.slice(2), ...(bun ? bunWorkerOptions(process.execArgv) : {}) });
      const exited = new Promise<number>(resolve => {
        worker.on("error", error => console.error(error));
        worker.on("exit", resolve);
      });
      return { exitCode: () => exited };
    },
    ownStdio,
    hearsSignals: false,
  };
}

/** Bun's Worker options for what its command line asked of the main thread: preloads and `--smol`. */
export function bunWorkerOptions(execArgv: readonly string[]): { preload: string[]; smol: boolean } {
  const preload: string[] = [];
  for (let index = 0; index < execArgv.length; index++) {
    const arg = execArgv[index]!;
    if (arg === "--preload" || arg === "-r") {
      const module = execArgv[++index];
      if (module !== undefined) preload.push(module);
    } else if (arg.startsWith("--preload=")) {
      preload.push(arg.slice("--preload=".length));
    }
  }
  return { preload, smol: execArgv.includes("--smol") };
}

/**
 * HostThreads.ownStdio: a Console over streams on descriptors 1 and 2, and `process.stdin` on
 * descriptor 0, made at its first use as a main thread's is.
 */
function ownStdio(): void {
  const fs = process.getBuiltinModule("node:fs") as typeof import("node:fs");
  const tty = process.getBuiltinModule("node:tty") as typeof import("node:tty");
  const { Writable } = process.getBuiltinModule("node:stream") as typeof import("node:stream");
  const { Console } = process.getBuiltinModule("node:console") as typeof import("node:console");
  const stream = (fd: number) => tty.isatty(fd) ? new tty.WriteStream(fd) : Object.assign(new Writable({
    write(chunk: Uint8Array, _encoding, done) {
      for (let written = 0; written < chunk.length;) written += fs.writeSync(fd, chunk, written);
      done();
    },
  }), { fd });
  const stdout = stream(1);
  const stderr = stream(2);
  let stdin: NodeJS.ReadableStream | undefined;
  Object.defineProperty(process, "stdout", { value: stdout, configurable: true, enumerable: true });
  Object.defineProperty(process, "stderr", { value: stderr, configurable: true, enumerable: true });
  Object.defineProperty(process, "stdin", {
    get: () => stdin ??= tty.isatty(0) ? new tty.ReadStream(0) : fs.createReadStream("", { fd: 0, autoClose: false }),
    configurable: true, enumerable: true,
  });
  (globalThis as { console: unknown }).console = new Console({ stdout, stderr });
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
    // The script Node.js runs: `tarve run`'s bundle.
    threads: nodeThreads(() => process.argv[1]!, false),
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
