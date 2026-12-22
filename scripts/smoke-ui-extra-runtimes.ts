/**
 * @tarve/ui-extra on the other runtimes: the tests `bun test packages/ui-extra` runs
 * (packages/ui-extra/test/scenarios.tsx: the widgets headless, and locale parsing and formatting
 * through each runtime's Intl) run again under Node.js (`node --test` on the bundle
 * `tarve run --runtime node` makes) and as a txiki.js executable (`tarve build --runtime txiki`).
 *
 *   bun run smoke:ui-extra-runtimes
 */
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../packages/core/src/bridge/runtime";
import { runNode } from "../packages/core/node-dev";
import { buildTxiki } from "../packages/core/txiki-build";
import { removeDirectory } from "./remove-directory";

const root = resolve(import.meta.dirname, "..");
const tests = join(root, "packages/ui-extra/test");
const wasm = join(root, "packages/headless/wasm");
for (const file of ["tarve_web.js", "tarve_web_bg.wasm", "baseline/tarve_web.js", "baseline/tarve_web_bg.wasm"]) {
  if (!existsSync(join(wasm, file))) throw new Error(`packages/headless/wasm/${file} is missing: run bun run build:wasm`);
}

const failures: string[] = [];

console.log("[ui-extra runtimes] Node.js: node --test packages/ui-extra/test/scenarios.test.ts");
const nodeStatus = await runNode(join(tests, "scenarios.test.ts"), ["--test"]);
if (nodeStatus !== 0) failures.push(`node --test exited with ${nodeStatus}`);

console.log("[ui-extra runtimes] txiki.js: packages/ui-extra/test/txiki.ts");
const work = join(root, "work/ui-extra-runtimes");
rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
try {
  const executable = await buildTxiki({ entrypoint: join(tests, "txiki.ts"), outfile: join(work, `ui-extra${process.platform === "win32" ? ".exe" : ""}`), nativeLibrary: nativePath() });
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
    for (const result of report.results) {
      if (result.error) failures.push(`txiki.js: "${result.name}": ${result.error}`);
    }
  }
} finally {
  await removeDirectory(work);
}

if (failures.length > 0) {
  console.error(failures.join("\n"));
  process.exit(1);
}
console.log("[ui-extra runtimes] PASS: Node.js and txiki.js run every scenario");
