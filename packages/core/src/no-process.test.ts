import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

/** What tarve.dev's playground hands `createApp` in place of the native window. */
class RecordingBridge {
  document: unknown;
  private onEvent?: (event: { type: string }) => void;
  start(document: unknown, onEvent: (event: { type: string }) => void): void {
    this.document = document;
    this.onEvent = onEvent;
    queueMicrotask(() => onEvent({ type: "ready" }));
  }
  send(command: { type: string }): void {
    if (command.type === "close") queueMicrotask(() => this.onEvent?.({ type: "closed" }));
  }
  join(): void {}
}

const describe = (error: unknown): string => (error instanceof Error && error.stack) || String(error);

async function withoutProcess<T>(run: () => Promise<T>): Promise<T> {
  const host = Object.getOwnPropertyDescriptor(globalThis, "process")!;
  delete (globalThis as { process?: unknown }).process;
  try {
    return await run();
  } finally {
    Object.defineProperty(globalThis, "process", host);
  }
}

// tarve.dev's playground runs core in the browser, which has no `process`: reading it while a
// module loads or an app starts stops every live example there, though everything under Bun passes.
test("core loads and runs an app where there is no process", async () => {
  // The playground stubs the built-ins; Bun's own read `process` as they load, so they load first.
  const builtins = new Set<string>();
  for (const file of new Bun.Glob("**/*.{ts,tsx}").scanSync(import.meta.dir)) {
    if (/\.test\.tsx?$/.test(file)) continue;
    for (const [, id] of readFileSync(join(import.meta.dir, file), "utf8").matchAll(/from\s+"((?:node|bun):[^"]+)"/g)) builtins.add(id!);
  }
  for (const id of builtins) await import(id);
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
    const errors: string[] = [];
    const bridge = new RecordingBridge();
    await withoutProcess(async () => {
      try {
        const { createApp, Column, Window } = await import(join(out, "core.mjs"));
        const view = () => ({ type: Window, props: { title: "Example", children: { type: Column, props: { flex: 1 } } } });
        const app = createApp(view, { bridge, renderer: "cpu", onError: (event: { error: unknown }) => errors.push(describe(event.error)) });
        await app.ready;
        app.close();
      } catch (error) {
        errors.push(describe(error));
      }
    });
    expect(errors).toEqual([]);
    expect(bridge.document).toBeDefined();
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
