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
      let threw = false;
      const exited = new Promise<number>(resolve => {
        worker.on("error", error => {
          threw = true;
          console.error(error);
        });
        worker.on("exit", resolve);
      });
      return { exitCode: () => exited, threw: () => threw };
    },
    ownStdio: () => ownStdio(bun ? bunStdin : nodeStdin),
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
 * descriptor 0 (`stdin` makes it), made at its first use as a main thread's is.
 */
function ownStdio(stdin: () => NodeJS.ReadStream): void {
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
  let input: NodeJS.ReadStream | undefined;
  Object.defineProperty(process, "stdout", { value: stdout, configurable: true, enumerable: true });
  Object.defineProperty(process, "stderr", { value: stderr, configurable: true, enumerable: true });
  Object.defineProperty(process, "stdin", { get: () => input ??= stdin(), configurable: true, enumerable: true });
  (globalThis as { console: unknown }).console = new Console({ stdout, stderr });
}

/** What a stream's reading state is to the runtime's own stdin (Node.js and Bun both reach into it). */
interface StdinInternals {
  _readableState: { reading: boolean };
  _handle?: { reading: boolean; readStop(): number } | null;
}

/**
 * Node.js: descriptor 0 as Node.js makes the main thread's `process.stdin`
 * (lib/internal/bootstrap/switches/is_main_thread.js, getStdin): a terminal or a pipe through a
 * handle that stops reading while the stream is paused, so that neither keeps the process alive
 * then nor takes the keys typed for the shell; a file through a plain read stream.
 */
function nodeStdin(): NodeJS.ReadStream {
  const fs = process.getBuiltinModule("node:fs") as typeof import("node:fs");
  const tty = process.getBuiltinModule("node:tty") as typeof import("node:tty");
  const net = process.getBuiltinModule("node:net") as typeof import("node:net");
  const stat = tty.isatty(0) ? undefined : fs.fstatSync(0);
  const stdin = (stat === undefined
    ? new tty.ReadStream(0)
    : stat.isFIFO() || stat.isSocket()
      ? new net.Socket({ fd: 0, readable: true, writable: false, manualStart: true } as ConstructorParameters<typeof net.Socket>[0])
      : fs.createReadStream("", { fd: 0, autoClose: false })) as unknown as NodeJS.ReadStream & StdinInternals;
  const stop = () => {
    stdin._readableState.reading = false;
    stdin._handle!.reading = false;
    stdin._handle!.readStop();
  };
  // It starts paused: not reading.
  if (stdin._handle) stop();
  stdin.on("pause", () => process.nextTick(() => {
    if (stdin._handle?.reading && !stdin.readableFlowing) stop();
  }));
  return stdin;
}

/**
 * Bun: descriptor 0 read as Bun reads the main thread's `process.stdin`
 * (src/js/builtins/ProcessObjectInternals.ts, getStdinStream), through Bun.stdin.stream(), whose
 * reader a pause lets go of: a read left pending would keep the process alive and take the next
 * key typed for the shell. While paused, the stream reads nothing ahead either, which would take
 * the reader again. The stream never closes the descriptor, which children share.
 */
function bunStdin(): NodeJS.ReadStream {
  const fs = process.getBuiltinModule("node:fs") as typeof import("node:fs");
  const tty = process.getBuiltinModule("node:tty") as typeof import("node:tty");
  const source = (globalThis as unknown as { Bun: { stdin: { stream(): ReadableStream<Uint8Array> } } }).Bun.stdin.stream();
  const stdin = (tty.isatty(0) ? new tty.ReadStream(0) : fs.createReadStream("", { fd: 0, autoClose: false })) as unknown as NodeJS.ReadStream & StdinInternals & {
    _read(size: number): void;
    _destroy(error: Error | null, done: (error: Error | null) => void): void;
  };
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  let paused = false;
  const wanted = () => stdin.readableFlowing || stdin.listenerCount("readable") > 0;
  stdin._read = () => {
    if (paused && !wanted()) {
      stdin._readableState.reading = false;
      return;
    }
    const current = reader ??= source.getReader();
    current.read().then(({ done, value }) => {
      // A pause may have let go of the reader since this read settled: what it read still counts.
      if (!done) {
        stdin.push(value);
        return;
      }
      if (current === reader) {
        reader = undefined;
        current.releaseLock();
      }
      stdin.push(null);
    }, (error: Error) => {
      // Let go of by a pause: the next read, once it flows again, reads on.
      if (current === reader) stdin.destroy(error);
    });
  };
  stdin._destroy = (error, done) => done(error);
  stdin.on("pause", () => process.nextTick(() => {
    if (wanted()) return;
    paused = true;
    if (!reader) return;
    const current = reader;
    reader = undefined;
    stdin._readableState.reading = false;
    current.releaseLock();
  }));
  stdin.on("resume", () => { paused = false; });
  return stdin;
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
