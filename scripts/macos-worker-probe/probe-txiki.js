// txiki.js: the main thread blocks in probe_main_loop while a Worker calls into the same library.
// The same file is the main module and the Worker's (PROBE_ROLE, set by the main thread).
import { dlopen } from "tjs:ffi";

const env = tjs.env;
const mode = env.PROBE_MODE ?? "quit";
const isMain = typeof globalThis.postMessage !== "function";
const who = isMain ? "main" : "worker";
const REASONS = ["running", "quit", "SIGTERM", "SIGINT", "worker-thread-ended"];
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const ffi = dlopen(env.PROBE_LIB, {
  probe_is_main_thread: { args: [], returns: "i32" },
  probe_attach: { args: [], returns: "i32" },
  probe_set_exit_code: { args: ["i32"], returns: "void" },
  probe_exit_code: { args: [], returns: "i32" },
  probe_post_main: { args: [], returns: "void" },
  probe_main_jobs: { args: [], returns: "i32" },
  probe_listen: { args: [], returns: "i32" },
  probe_socket_path: { args: ["buffer", "i32"], returns: "i32" },
  probe_wake_socket: { args: [], returns: "void" },
  probe_quit: { args: [], returns: "void" },
  probe_main_loop: { args: [], returns: "i32" },
}).symbols;

async function record(line) {
  const file = await tjs.open(env.PROBE_RESULTS, "a");
  await file.write(encoder.encode(`${who}: ${line}\n`));
  await file.close();
}

async function readText(path) {
  const file = await tjs.open(path, "r");
  const chunks = [];
  for (;;) {
    const chunk = new Uint8Array(65536);
    const count = await file.read(chunk);
    if (!count) break;
    chunks.push(chunk.subarray(0, count));
  }
  await file.close();
  return chunks.map(chunk => decoder.decode(chunk)).join("");
}

const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

if (isMain) {
  await record(`runtime=txiki ${tjs.version} main-thread=${ffi.probe_is_main_thread()}`);
  if (ffi.probe_listen() !== 0) await record("listen failed");
  const worker = new Worker(new URL(import.meta.url).pathname);
  worker.addEventListener?.("error", event => void record(`worker error event: ${event?.message ?? event}`));
  const started = performance.now();
  const reason = ffi.probe_main_loop();
  await record(`loop ended reason=${REASONS[reason] ?? reason} after=${Math.round(performance.now() - started)}ms exit-code-from-worker=${ffi.probe_exit_code()}`);
  worker.terminate?.();
  const code = ffi.probe_exit_code();
  tjs.exit(code < 0 ? 0 : code);
} else {
  const attached = ffi.probe_attach();
  await record(`runtime=txiki ${tjs.version} main-thread=${ffi.probe_is_main_thread()} attached=${attached}`);
  const marker = `probe-marker-${mode}-${tjs.pid}`;
  console.log(`${marker} console.log`);
  console.error(`${marker} console.error`);
  await sleep(500);
  await record(`stdout live=${(await readText(env.PROBE_OUT)).includes(marker)} stderr live=${(await readText(env.PROBE_ERR)).includes(marker)}`);
  for (let i = 0; i < 3; i++) ffi.probe_post_main();
  const deadline = performance.now() + 3000;
  while (ffi.probe_main_jobs() < 3 && performance.now() < deadline) await sleep(10);
  await record(`main jobs ran=${ffi.probe_main_jobs()}/3`);
  const buffer = new Uint8Array(256);
  const path = decoder.decode(buffer.subarray(0, ffi.probe_socket_path(buffer, buffer.length)));
  let net;
  try {
    const connection = await tjs.connect("pipe", path);
    const { readable } = await connection.opened;
    ffi.probe_wake_socket();
    const reader = readable.getReader();
    const read = await Promise.race([reader.read(), sleep(3000).then(() => "timeout")]);
    net = read === "timeout" ? "timeout" : `ok (${read.value?.length ?? 0} byte)`;
    connection.close();
  } catch (error) {
    net = `error ${error?.message ?? error}`;
  }
  await record(`net ${net}`);
  if (mode === "quit") {
    await record("probe_quit");
    ffi.probe_quit();
  } else if (mode === "exit3") {
    await record("tjs.exit(3)");
    ffi.probe_set_exit_code(3);
    tjs.exit(3);
  } else if (mode === "throw") {
    await record("throwing");
    throw new Error("probe-uncaught");
  } else if (mode.startsWith("sig")) {
    await record("ready");
    setInterval(() => {}, 1000);
  } else {
    await record("ending naturally");
  }
}
