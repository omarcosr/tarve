/**
 * @tarve/router on the other runtimes: the scenarios `bun test` runs (packages/router/smoke)
 * run again under Node.js (`node --test` on the bundle `tarve run --runtime node` makes) and as a
 * txiki.js executable (`tarve build --runtime txiki`). Needs the WebAssembly runtime
 * (`bun run build:wasm`) and the native library the txiki.js build embeds (`bun run build:native`).
 *
 *   bun run smoke:router-runtimes
 */
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../packages/core/src/bridge/runtime";
import { runNode } from "../packages/core/node-dev";
import { buildTxiki } from "../packages/core/txiki-build";
import { removeDirectory } from "./remove-directory";

const root = resolve(import.meta.dirname, "..");
const smoke = join(root, "packages/router/smoke");
const failures: string[] = [];

console.log("[router runtimes] Node.js: node --test packages/router/smoke/scenarios.test.ts");
const nodeStatus = await runNode(join(smoke, "scenarios.test.ts"), ["--test"]);
if (nodeStatus !== 0) failures.push(`node --test exited with ${nodeStatus}`);

console.log("[router runtimes] txiki.js: packages/router/smoke/txiki.ts");
const work = join(root, "work/router-runtimes");
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
try {
  const executable = await buildTxiki({ entrypoint: join(smoke, "txiki.ts"), outfile: join(work, `router${process.platform === "win32" ? ".exe" : ""}`), nativeLibrary: nativePath() });
  const reportFile = join(work, "report.json");
  const child = Bun.spawn([executable, reportFile], { stdout: "inherit", stderr: "inherit" });
  const timer = setTimeout(() => child.kill(), 120_000);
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
console.log("[router runtimes] PASS: Node.js and txiki.js run every router scenario");
