/**
 * @tarve/plugin-lottie on the other runtimes: the scenarios `bun test` runs (test/scenarios.ts)
 * run again under Node.js (`node --test` on the bundle `tarve run --runtime node` makes; node:ffi
 * opens the library) and as a txiki.js executable (`tarve build --runtime txiki`, which embeds the
 * library; tjs:ffi opens it). Needs the plugin's library (bun run build:plugin:lottie), the Tarve
 * native library and the WebAssembly runtime.
 *
 *   bun run smoke:plugin:lottie
 */
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../../../packages/core/src/bridge/runtime";
import { runNode } from "../../../packages/core/node-dev";
import { buildTxiki } from "../../../packages/core/txiki-build";
import { hostLibrary, scenarios } from "../test/scenarios";

const root = resolve(import.meta.dirname, "..");
const test = join(root, "test");
const failures: string[] = [];
if (!hostLibrary()) throw new Error("Build the plugin's library first: bun run build:plugin:lottie");

console.log("[lottie runtimes] Node.js: node --test test/lottie.test.ts");
const nodeStatus = await runNode(join(test, "lottie.test.ts"), ["--test"]);
if (nodeStatus !== 0) failures.push(`node --test exited with ${nodeStatus}`);

console.log("[lottie runtimes] txiki.js: test/txiki.ts");
const work = join(root, "../../work/lottie-runtimes");
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
try {
  const executable = await buildTxiki({ entrypoint: join(test, "txiki.ts"), outfile: join(work, `scenarios${process.platform === "win32" ? ".exe" : ""}`), nativeLibrary: nativePath() });
  const reportFile = join(work, "report.json");
  const child = Bun.spawn([executable, reportFile], { stdout: "inherit", stderr: "inherit" });
  const timer = setTimeout(() => child.kill(), 300_000);
  const code = await child.exited;
  clearTimeout(timer);
  if (code !== 0 || !existsSync(reportFile)) {
    failures.push(`the txiki.js executable exited with ${code} and no report`);
  } else {
    const report = JSON.parse(readFileSync(reportFile, "utf8")) as { results: { name: string; error?: string }[] };
    if (report.results.length !== scenarios.length) failures.push(`txiki.js ran ${report.results.length} of ${scenarios.length} scenarios`);
    for (const result of report.results) if (result.error) failures.push(`txiki.js: "${result.name}": ${result.error}`);
  }
} finally {
  rmSync(work, { recursive: true, force: true });
}

if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log("[lottie runtimes] PASS: Node.js and txiki.js run every scenario");
