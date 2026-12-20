// @tarve/documents on every runtime: packages/documents/scripts/scenarios.ts under Bun, under
// Node.js (bundled as `tarve run --runtime node` bundles apps) and as a txiki.js executable
// (`tarve build --runtime txiki`). Android's QuickJS runs them in the emulator smoke
// (scripts/smoke-android-ci.tsx).
//   bun run smoke:documents-runtimes
import { chmodSync, linkSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../packages/core/src/bridge/runtime";
import { runNode } from "../packages/core/node-dev";
import { buildTxiki } from "../packages/core/txiki-build";

const root = resolve(import.meta.dir, "..");
const entry = join(root, "packages/documents/scripts/run-scenarios.ts");
const work = join(root, "work/documents-runtimes");
const failures: string[] = [];
/** A runtime that hangs fails the smoke instead of holding the machine. */
const LIMIT = 120_000;
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });

/** The links the scenarios save through, made fresh for each runtime (TARVE_DOCUMENTS_FIXTURES). */
function fixtures(name: string): void {
  const folder = join(work, `fixtures-${name}`);
  mkdirSync(join(folder, "real"), { recursive: true });
  writeFileSync(join(folder, "real", "kept.txt"), "v1");
  if (process.platform !== "win32") chmodSync(join(folder, "real", "kept.txt"), 0o640);
  symlinkSync(join(folder, "real"), join(folder, "linked"), "junction");
  writeFileSync(join(folder, "twin.txt"), "shared");
  linkSync(join(folder, "twin.txt"), join(folder, "twin-link.txt"));
  process.env.TARVE_DOCUMENTS_FIXTURES = folder;
}

async function run(name: string, command: string[]): Promise<void> {
  const child = Bun.spawn(command, { stdout: "inherit", stderr: "inherit", env: process.env, timeout: LIMIT, killSignal: "SIGKILL" });
  const code = await child.exited;
  if (code !== 0) failures.push(child.signalCode ? `${name} gave no end in ${LIMIT / 1000} s` : `${name} exited with ${code}`);
}

try {
  console.log("[documents runtimes] Bun");
  fixtures("bun");
  await run("bun", [process.execPath, entry]);

  console.log("[documents runtimes] Node.js");
  fixtures("node");
  const node = await runNode(entry);
  if (node !== 0) failures.push(`node exited with ${node}`);

  console.log("[documents runtimes] txiki.js");
  const executable = await buildTxiki({ entrypoint: entry, outfile: join(work, `documents${process.platform === "win32" ? ".exe" : ""}`), nativeLibrary: nativePath() });
  fixtures("txiki");
  await run("the txiki.js executable", [executable]);
} finally {
  rmSync(work, { recursive: true, force: true });
}

if (failures.length) {
  console.error(`[documents runtimes] FAIL\n${failures.join("\n")}`);
  process.exit(1);
}
console.log("[documents runtimes] PASS: Bun, Node.js and txiki.js run every scenario");
