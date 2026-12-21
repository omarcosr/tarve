import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

// tarve.dev's playground loads core in the browser, which has no `process`: reading it while a
// module loads stops every live example there, though everything under Bun passes.
test("core loads where there is no process", async () => {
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
    const host = Object.getOwnPropertyDescriptor(globalThis, "process")!;
    delete (globalThis as { process?: unknown }).process;
    let error: unknown;
    try {
      await import(join(out, "core.mjs"));
    } catch (caught) {
      error = caught;
    } finally {
      Object.defineProperty(globalThis, "process", host);
    }
    expect(error).toBeUndefined();
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
