import { cp, mkdir, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";

// Packs the tarballs built from the repository root, each from a clean staging directory so its
// consumer-facing package.json carries no repository scripts, workspaces or dev dependencies:
// @tarve/core, and @tarve/android-runtime (packages/android-runtime), the dependency of it that
// holds the Android runtimes (native/android/<abi>/libtarve_native.so). Expects `bun run package`
// (or package:local) to have run.
const root = resolve(import.meta.dir, "..");
const dist = join(root, "dist");
const stage = join(dist, ".pack");
/** `--local` (pack:local) packs the host's own runtime only: package:local builds no other OS's. */
const local = process.argv.includes("--local");
const otherHostRuntimes = new Set(["native/win32-x64", "native/linux-x64"]);

const PUBLISHED_FIELDS = [
  "name", "version", "description", "license", "keywords", "homepage", "repository", "bugs",
  "publishConfig", "bin", "files", "os", "cpu", "type", "imports", "exports", "engines", "dependencies",
] as const;

/** Packs the manifest at `manifestPath`, each of its `files` entries copied from `source(entry)`; `optional` ones may be missing. */
async function pack(manifestPath: string, source: (entry: string) => string, optional: (entry: string) => boolean): Promise<void> {
  const manifest = await Bun.file(manifestPath).json() as Record<string, unknown> & { name: string; files: string[] };
  const published = Object.fromEntries(
    PUBLISHED_FIELDS.filter(field => manifest[field] !== undefined).map(field => [field, manifest[field]]),
  );
  await rm(stage, { recursive: true, force: true });
  await mkdir(stage, { recursive: true });
  try {
    await writeFile(join(stage, "package.json"), `${JSON.stringify(published, null, 2)}\n`);
    for (const entry of manifest.files) {
      const from = source(entry);
      if (!existsSync(from) && optional(entry)) {
        console.warn(`pack: ${manifest.name}: ${entry} not built, packed without it`);
        continue;
      }
      if (!existsSync(from)) throw new Error(`Packaged path is missing for ${manifest.name}: ${from}. Run \`bun run package\` first.`);
      await cp(from, join(stage, entry), { recursive: true });
    }
    const child = Bun.spawn([process.execPath, "pm", "pack", "--ignore-scripts", "--destination", dist], {
      cwd: stage, stdout: "inherit", stderr: "inherit",
    });
    if (await child.exited !== 0) throw new Error(`bun pm pack failed for ${manifest.name}`);
  } finally {
    await rm(stage, { recursive: true, force: true });
  }
}

await pack(join(root, "package.json"), entry => join(root, entry), entry => local && otherHostRuntimes.has(entry));
// Its libraries are built on a machine with the NDK (bun run build:native:android): CI packs the
// package without them; release:build requires them.
const androidRuntime = join(root, "packages/android-runtime");
const androidRuntimeFiles: Record<string, string> = { "README.md": join(androidRuntime, "README.md"), LICENSE: join(root, "LICENSE") };
await pack(join(androidRuntime, "package.json"), entry => androidRuntimeFiles[entry] ?? join(root, "native/android", entry), entry => !(entry in androidRuntimeFiles));
