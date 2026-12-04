import { expect, test } from "bun:test";
import { createHash, randomUUID } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { materializeAsset } from "#tarve/assets";

// The npm package bundles the core into dist/npm/index.js with #tarve/assets left out
// (scripts/package.ts): the repair a launch registers there must be the one the bundle runs.
test("a bundled core repairs the cached libraries #tarve/assets extracted, Tarve's and plugins'", async () => {
  const directory = mkdtempSync(join(import.meta.dir, "..", ".bundle-test-"));
  const sources = mkdtempSync(join(tmpdir(), "tarve-bundle-src-"));
  const cached: string[] = [];
  try {
    const entry = join(directory, "entry.ts");
    writeFileSync(entry, [
      `export { openLibrary } from ${JSON.stringify(join(import.meta.dir, "bridge", "binding.ts"))};`,
      `export { openPluginLibrary } from ${JSON.stringify(join(import.meta.dir, "plugins", "ffi.ts"))};`,
      `export { createTxikiHost, replaceRuntimeHost } from ${JSON.stringify(join(import.meta.dir, "host", "index.ts"))};`,
    ].join("\n"));
    // Not entry.js: Bun resolves that to entry.ts beside it.
    const built = await Bun.build({ entrypoints: [entry], outdir: directory, naming: "bundle.js", target: "bun", external: ["#tarve/runtime", "#tarve/assets"] });
    expect(built.success).toBe(true);
    const bundle = await import(join(directory, "bundle.js"));
    const valid = new Map<string, string>();
    bundle.replaceRuntimeHost(bundle.createTxikiHost({
      dlopen(path: string, definitions: Record<string, unknown>) {
        if (readFileSync(path, "utf8") !== valid.get(path)) throw new Error("not a valid library");
        return { symbols: Object.fromEntries(Object.keys(definitions).map(name => [name, () => 1])), close() {} };
      },
    }, { version: "26.0.0" }));
    const damaged = (name: string) => {
      const content = `${name} ${randomUUID()}`;
      const source = join(sources, name);
      writeFileSync(source, content);
      const path = materializeAsset(source, name, { sha256: createHash("sha256").update(content).digest("hex"), size: content.length });
      writeFileSync(path, "x".repeat(content.length));
      valid.set(path, content);
      cached.push(path);
      return path;
    };
    expect(bundle.openLibrary(damaged("tarve.dll")).symbols.tarve_abi_version()).toBe(1);
    expect(bundle.openPluginLibrary(damaged("plugin.dll"), { Status: { args: [], returns: "u32" } }).symbols.Status()).toBe(1);
  } finally {
    rmSync(directory, { recursive: true, force: true });
    rmSync(sources, { recursive: true, force: true });
    for (const path of cached) rmSync(join(path, ".."), { recursive: true, force: true });
  }
});
