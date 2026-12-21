// Two copies of the native library loaded in one process (two @tarve/core copies, TARVE_NATIVE
// beside the packaged library, a development build rebuilt while the app runs): each starts its
// app and serves its own event and threadsafe wake pipes, on Bun and on Node.js.
import { expect, test } from "bun:test";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { hostBuildTarget, targetConfig } from "../../targets";
import { PROTOCOL_VERSION } from "../protocol";
import { nativePath } from "./runtime";

const root = resolve(import.meta.dirname, "../../../..");
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const node = Bun.which("node");
const nodeVersion = node ? Bun.spawnSync([node, "--version"]).stdout.toString().trim() : "";
const hasNodeFfi = /^v(?:2[7-9]|[3-9]\d)\.|^v26\.(?:1\d|[2-9]\d)\./.test(nodeVersion);
// The event pipe needs a started app: a hidden window, which Linux CI has no display for.
const windows = process.platform === "win32";

/** Opens each library given, starts a hidden app in each, then connects to every pipe they name. */
const entry = `import { createConnection } from "node:net";
import { runtimeHost } from ${JSON.stringify(pathToFileURL(join(import.meta.dirname, "../host/index.ts")).href)};
const symbols = {
  tarve_start: { args: ["buffer", "u32"], returns: "i32" },
  tarve_send: { args: ["buffer", "u32"], returns: "i32" },
  tarve_join: { args: [], returns: "i32" },
  tarve_event_pipe_name: { args: ["buffer", "u32"], returns: "i32" },
  tarve_threadsafe_pipe_name: { args: ["buffer", "u32"], returns: "i32" },
  tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
};
type Native = Record<keyof typeof symbols, (...args: unknown[]) => number>;
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const document = encoder.encode(JSON.stringify({
  version: ${PROTOCOL_VERSION}, renderer: "cpu",
  window: { title: "copies", width: 100, height: 100, minWidth: 10, minHeight: 10, background: "#000", visible: false },
  root: { id: "root", kind: "window", style: {}, children: [] },
}));
const lastError = (native: Native) => {
  const out = new Uint8Array(1024);
  return decoder.decode(out.subarray(0, Math.max(0, native.tarve_last_error(out, out.length))));
};
const pipeName = (native: Native, symbol: "tarve_event_pipe_name" | "tarve_threadsafe_pipe_name") => {
  const out = new Uint8Array(1024);
  const length = native[symbol](out, out.length);
  return length < 0 ? lastError(native) : decoder.decode(out.subarray(0, length));
};
const connect = (name: string) => new Promise<string>(resolve => {
  const socket = createConnection(name, () => { socket.destroy(); resolve("connected"); });
  socket.on("error", error => resolve(name + ": " + error.message));
});
const natives = process.argv.slice(2).map(path => runtimeHost().ffi.open(path, symbols).symbols as unknown as Native);
const started = natives.map(native => native.tarve_start(document, document.length) === 0 ? "started" : lastError(native));
const names = natives.flatMap(native => [pipeName(native, "tarve_event_pipe_name"), pipeName(native, "tarve_threadsafe_pipe_name")]);
const connected: string[] = [];
for (const name of names) connected.push(await connect(name));
console.log("RESULT " + JSON.stringify({ started, connected, distinct: new Set(names).size }));
const close = encoder.encode(JSON.stringify({ type: "close" }));
natives.forEach((native, index) => {
  if (started[index] !== "started") return;
  native.tarve_send(close, close.length);
  native.tarve_join();
});
process.exit(0);
`;

/** Runs the entry under `runtime` with two copies of the library, in their own directories. */
function runCopies(runtime: string[]): unknown {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "library-copies-"));
  try {
    const name = targetConfig(hostBuildTarget()!).nativeName;
    const copies = ["a", "b"].map(copy => {
      mkdirSync(join(directory, copy));
      const path = join(directory, copy, name);
      copyFileSync(nativePath(), path);
      return path;
    });
    const file = join(directory, "copies.ts");
    writeFileSync(file, entry);
    const result = Bun.spawnSync([...runtime, file, ...copies], { cwd: root, timeout: 30_000 });
    const line = result.stdout.toString().split("\n").find(text => text.startsWith("RESULT "));
    expect(line, `exit ${result.exitCode}\n${result.stderr.toString()}`).toBeDefined();
    expect(result.exitCode).toBe(0);
    return JSON.parse(line!.slice(7));
  } finally {
    // Windows may hold the just-unloaded libraries for a moment (EBUSY).
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}

const served = { started: ["started", "started"], connected: ["connected", "connected", "connected", "connected"], distinct: 4 };

test.skipIf(!windows || !hasNative)("two copies of the library in one Bun process each serve their own wake pipes", () => {
  expect(runCopies([process.execPath])).toEqual(served);
}, 60_000);

test.skipIf(!windows || !hasNative || !hasNodeFfi)("two copies of the library in one Node.js process each serve their own wake pipes", () => {
  expect(runCopies([node!, "--no-warnings"])).toEqual(served);
}, 60_000);
