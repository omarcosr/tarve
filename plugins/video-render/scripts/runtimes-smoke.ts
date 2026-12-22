/**
 * @tarve/plugin-video-render on the other runtimes: the scenarios `bun test` runs
 * (test/scenarios.tsx) run again under Node.js (`node --test` on the bundle `tarve run --runtime
 * node` makes; node:ffi opens the library) and as a txiki.js executable (`tarve build --runtime
 * txiki`, which embeds the library; tjs:ffi opens it). Their video programs (test/videos) are
 * built the same way: Node.js bundles, txiki.js executables. Needs the plugin's library
 * (bun run build:plugin:video-render), the Tarve native library and the WebAssembly runtime.
 *
 *   bun run smoke:plugin:video-render
 */
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../../../packages/core/src/bridge/runtime";
import { bundleNode, runNode } from "../../../packages/core/node-dev";
import { buildTxiki } from "../../../packages/core/txiki-build";
import { removeDirectory } from "../../../scripts/remove-directory";

const root = resolve(import.meta.dirname, "..");
const test = join(root, "test");
const videos = ["film", "broken", "waiting", "hopping"];
const executableSuffix = process.platform === "win32" ? ".exe" : "";
const failures: string[] = [];
const work = join(root, "../../work/video-render-runtimes");
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });

try {
  console.log("[video-render runtimes] Node.js: node --test test/video-render.test.ts");
  const nodePrograms: Record<string, string> = {};
  for (const name of videos) {
    nodePrograms[name] = join(work, "node", `${name}.mjs`);
    await bundleNode(join(test, "videos", `${name}.tsx`), nodePrograms[name]);
  }
  process.env.TARVE_VIDEO_PROGRAMS = JSON.stringify(nodePrograms);
  const nodeStatus = await runNode(join(test, "video-render.test.ts"), ["--test"]);
  if (nodeStatus !== 0) failures.push(`node --test exited with ${nodeStatus}`);

  console.log("[video-render runtimes] txiki.js: test/txiki.ts");
  const txikiPrograms: Record<string, string> = {};
  for (const name of videos) {
    txikiPrograms[name] = await buildTxiki({ entrypoint: join(test, "videos", `${name}.tsx`), outfile: join(work, "txiki", `${name}${executableSuffix}`), nativeLibrary: nativePath() });
  }
  const executable = await buildTxiki({ entrypoint: join(test, "txiki.ts"), outfile: join(work, `scenarios${executableSuffix}`), nativeLibrary: nativePath() });
  const reportFile = join(work, "report.json");
  const child = Bun.spawn([executable, reportFile], { stdout: "inherit", stderr: "inherit", env: { ...process.env, TARVE_VIDEO_PROGRAMS: JSON.stringify(txikiPrograms) } });
  const timer = setTimeout(() => child.kill(), 300_000);
  const code = await child.exited;
  clearTimeout(timer);
  if (code !== 0 || !existsSync(reportFile)) {
    failures.push(`the txiki.js executable exited with ${code} and no report`);
  } else {
    const report = JSON.parse(readFileSync(reportFile, "utf8")) as { results: { name: string; error?: string }[] };
    if (report.results.length === 0) failures.push("txiki.js ran no scenarios");
    for (const result of report.results) if (result.error) failures.push(`txiki.js: "${result.name}": ${result.error}`);
  }
} finally {
  await removeDirectory(work);
}

if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log("[video-render runtimes] PASS: Node.js and txiki.js run every scenario");
