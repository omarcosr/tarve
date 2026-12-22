import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

/**
 * Loads core.mjs beside it with no `process`, runs an app on what tarve.dev's playground hands
 * `createApp` in place of the native window, and prints what went wrong. It runs in a process of
 * its own: what else runs in the test process needs `process` meanwhile (the esbuild service
 * other tests started writes to it every second).
 */
const probe = (builtins: string[]) => `${builtins.map(id => `await import(${JSON.stringify(id)});`).join("\n")}
class RecordingBridge {
  start(document, onEvent) {
    this.document = document;
    this.onEvent = onEvent;
    queueMicrotask(() => onEvent({ type: "ready" }));
  }
  send(command) {
    if (command.type === "close") queueMicrotask(() => this.onEvent?.({ type: "closed" }));
  }
  join() {}
}
const describe = error => (error instanceof Error && error.stack) || String(error);
const errors = [];
const bridge = new RecordingBridge();
const host = Object.getOwnPropertyDescriptor(globalThis, "process");
delete globalThis.process;
try {
  const { createApp, Column, Window } = await import("./core.mjs");
  const view = () => ({ type: Window, props: { title: "Example", children: { type: Column, props: { flex: 1 } } } });
  const app = createApp(view, { bridge, renderer: "cpu", onError: event => errors.push(describe(event.error)) });
  await app.ready;
  app.recognizeSpeech().stop();
  app.close();
} catch (error) {
  errors.push(describe(error));
} finally {
  Object.defineProperty(globalThis, "process", host);
}
console.log(JSON.stringify({ errors, document: bridge.document !== undefined }));
`;

// tarve.dev's playground runs core in the browser, which has no `process`: reading it while a
// module loads or an app starts stops every live example there, though everything under Bun passes.
test("core loads and runs an app where there is no process", async () => {
  // The playground stubs the built-ins; Bun's own read `process` as they load, so they load first.
  const builtins = new Set<string>();
  for (const file of new Bun.Glob("**/*.{ts,tsx}").scanSync(import.meta.dir)) {
    if (/\.test\.tsx?$/.test(file)) continue;
    for (const [, id] of readFileSync(join(import.meta.dir, file), "utf8").matchAll(/from\s+"((?:node|bun):[^"]+)"/g)) builtins.add(id!);
  }
  const out = mkdtempSync(join(tmpdir(), "tarve-no-process-"));
  try {
    const result = await Bun.build({
      entrypoints: [resolve(import.meta.dir, "index.ts")],
      outdir: out,
      naming: "core.mjs",
      target: "browser",
      format: "esm",
      external: ["node:*", "bun:*"],
      throw: false,
    });
    expect(result.logs.filter(log => log.level === "error").map(log => log.message)).toEqual([]);
    const file = join(out, "probe.mjs");
    writeFileSync(file, probe([...builtins]));
    const run = Bun.spawnSync([process.execPath, file], { cwd: out });
    const stderr = run.stderr.toString();
    expect(run.exitCode, stderr).toBe(0);
    expect(JSON.parse(run.stdout.toString()), stderr).toEqual({ errors: [], document: true });
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
