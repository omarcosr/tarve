// Bun and Node.js: the main thread blocks in probe_main_loop while a Worker calls into the same
// library. Results go to PROBE_RESULTS with synchronous appends, which need no other thread.
import { appendFileSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createConnection } from "node:net";
import { isMainThread, Worker } from "node:worker_threads";

const require = createRequire(import.meta.url);
const env = process.env;
const mode = env.PROBE_MODE ?? "quit";
const REASONS = ["running", "quit", "SIGTERM", "SIGINT", "worker-thread-ended"];
const DEFINITIONS = {
  probe_is_main_thread: [[], "i32"],
  probe_attach: [[], "i32"],
  probe_set_exit_code: [["i32"], "void"],
  probe_exit_code: [[], "i32"],
  probe_post_main: [[], "void"],
  probe_main_jobs: [[], "i32"],
  probe_listen: [[], "i32"],
  probe_socket_path: [["buffer", "i32"], "i32"],
  probe_wake_socket: [[], "void"],
  probe_quit: [[], "void"],
  probe_main_loop: [[], "i32"],
};
const who = isMainThread ? "main" : "worker";
const runtime = process.versions.bun ? `bun ${process.versions.bun}` : `node ${process.versions.node}`;
const record = line => appendFileSync(env.PROBE_RESULTS, `${who}: ${line}\n`);

function open() {
  if (process.versions.bun) {
    const { dlopen } = require("bun:ffi");
    const types = { i32: "i32", void: "void", buffer: "ptr" };
    return dlopen(env.PROBE_LIB, Object.fromEntries(Object.entries(DEFINITIONS).map(([name, [args, returns]]) => [name, { args: args.map(type => types[type]), returns: types[returns] }]))).symbols;
  }
  const { dlopen } = require("node:ffi");
  const types = { i32: "int32", void: "void", buffer: "buffer" };
  return dlopen(env.PROBE_LIB, Object.fromEntries(Object.entries(DEFINITIONS).map(([name, [args, returns]]) => [name, { arguments: args.map(type => types[type]), return: types[returns] }]))).functions;
}

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
const ffi = open();

if (isMainThread) {
  record(`runtime=${runtime} main-thread=${ffi.probe_is_main_thread()}`);
  if (ffi.probe_listen() !== 0) record("listen failed");
  const worker = new Worker(new URL(import.meta.url));
  worker.on("error", error => record(`worker error event: ${error?.message ?? error}`));
  worker.on("exit", code => {
    record(`worker exit event code=${code}`);
    process.exit(code);
  });
  const started = performance.now();
  const reason = ffi.probe_main_loop();
  record(`loop ended reason=${REASONS[reason] ?? reason} after=${Math.round(performance.now() - started)}ms exit-code-from-worker=${ffi.probe_exit_code()}`);
  setTimeout(() => {
    record("no worker exit event within 5 s");
    process.exit(90);
  }, 5000).unref();
  if (reason === 2 || reason === 3) {
    record("terminating the worker after a signal");
    void worker.terminate();
  }
} else {
  if (env.PROBE_STDIO === "direct") {
    // The worker writes to the process's descriptors itself instead of through the main thread.
    const { Console } = await import("node:console");
    const { Writable } = await import("node:stream");
    const tty = await import("node:tty");
    const { writeSync } = await import("node:fs");
    const stream = fd => tty.isatty(fd) ? new tty.WriteStream(fd) : new Writable({ write(chunk, _encoding, callback) { writeSync(fd, chunk); callback(); } });
    const stdout = stream(1);
    const stderr = stream(2);
    Object.defineProperty(process, "stdout", { value: stdout, configurable: true, enumerable: true });
    Object.defineProperty(process, "stderr", { value: stderr, configurable: true, enumerable: true });
    globalThis.console = new Console({ stdout, stderr });
  }
  const attached = ffi.probe_attach();
  record(`runtime=${runtime} main-thread=${ffi.probe_is_main_thread()} attached=${attached}`);
  process.on("exit", code => {
    ffi.probe_set_exit_code(code);
    record(`process exit event code=${code}`);
  });
  const marker = `probe-marker-${mode}-${process.pid}`;
  console.log(`${marker} console.log`);
  console.error(`${marker} console.error`);
  await sleep(500);
  const seen = file => readFileSync(file, "utf8").includes(marker);
  record(`stdout live=${seen(env.PROBE_OUT)} stderr live=${seen(env.PROBE_ERR)}`);
  for (let i = 0; i < 3; i++) ffi.probe_post_main();
  const deadline = performance.now() + 3000;
  while (ffi.probe_main_jobs() < 3 && performance.now() < deadline) await sleep(10);
  record(`main jobs ran=${ffi.probe_main_jobs()}/3`);
  const buffer = new Uint8Array(256);
  const path = new TextDecoder().decode(buffer.subarray(0, ffi.probe_socket_path(buffer, buffer.length)));
  const net = await new Promise(resolve => {
    const socket = createConnection(path);
    const timer = setTimeout(() => resolve("timeout"), 3000);
    socket.on("connect", () => ffi.probe_wake_socket());
    socket.on("data", data => {
      clearTimeout(timer);
      socket.destroy();
      resolve(`ok (${data.length} byte)`);
    });
    socket.on("error", error => {
      clearTimeout(timer);
      resolve(`error ${error.message}`);
    });
  });
  record(`net ${net}`);
  if (mode === "quit") {
    record("probe_quit");
    ffi.probe_quit();
  } else if (mode === "exit3") {
    record("process.exit(3)");
    process.exit(3);
  } else if (mode === "throw") {
    record("throwing");
    throw new Error("probe-uncaught");
  } else if (mode.startsWith("sig")) {
    record("ready");
    setInterval(() => {}, 1000);
  } else {
    record("ending naturally");
  }
}
