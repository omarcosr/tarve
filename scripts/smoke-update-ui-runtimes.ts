/**
 * @tarve/update-ui on the other runtimes: the scenarios `bun test` runs (test/scenarios.ts) run
 * again under Node.js (`node --test` on the bundle `tarve run --runtime node` makes) and as a
 * txiki.js executable (`tarve build --runtime txiki`). Needs the native library and the headless
 * WebAssembly runtime (`bun run build:native`, `bun run build:wasm`).
 *
 *   bun run smoke:update-ui-runtimes
 */
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../packages/core/src/bridge/runtime";
import { runNode } from "../packages/core/node-dev";
import { buildTxiki } from "../packages/core/txiki-build";
import { scenarios } from "../packages/update-ui/test/scenarios";
import { removeDirectory } from "./remove-directory";

const root = resolve(import.meta.dirname, "..");
const tests = join(root, "packages/update-ui/test");
const failures: string[] = [];

console.log("[update-ui runtimes] Node.js: node --test packages/update-ui/test/scenarios.test.ts");
const nodeStatus = await runNode(join(tests, "scenarios.test.ts"), ["--test"]);
if (nodeStatus !== 0) failures.push(`node --test exited with ${nodeStatus}`);

console.log("[update-ui runtimes] txiki.js: packages/update-ui/test/txiki.ts");
const work = join(root, "work/update-ui-runtimes");
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
try {
  const executable = await buildTxiki({ entrypoint: join(tests, "txiki.ts"), outfile: join(work, `scenarios${process.platform === "win32" ? ".exe" : ""}`), nativeLibrary: nativePath() });
  const reportFile = join(work, "report.json");
  const child = Bun.spawn([executable, reportFile], { stdout: "inherit", stderr: "inherit" });
  const timer = setTimeout(() => child.kill(), 180_000);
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
  await removeDirectory(work);
}

if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log(`[update-ui runtimes] PASS: Node.js and txiki.js run all ${scenarios.length} scenarios`);
