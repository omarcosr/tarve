// @tarve/plugin-sensors on every runtime: builds the plugin's library, runs test/fake-app.tsx
// with the fake sensors under Bun, then built as a Node.js and a txiki.js executable (`tarve build`
// embeds the plugin's library in each), and checks that each prints what the fake sensors define.
//   bun plugins/sensors/scripts/runtime-smoke.ts        (bun run smoke:plugin-sensors)
import { execFileSync } from "node:child_process";
import { mkdtemp } from "node:fs/promises";
import { join, resolve } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { build } from "../../../packages/core/build";
import { buildNative } from "../../../scripts/native";
import { removeDirectory } from "../../../scripts/remove-directory";
import { EXPECTED, runFakeApp } from "../test/expected";

const root = resolve(import.meta.dir, "../../..");
const plugin = join(root, "plugins/sensors");
const entry = join(plugin, "test/fake-app.tsx");
execFileSync(process.execPath, ["run", "build:native"], { cwd: plugin, stdio: "inherit" });
const nativeLibrary = await buildNative(true);
const env = { TARVE_NATIVE: nativeLibrary };
// Inside the plugin's package, so `tarve build` finds and embeds its library.
const directory = await mkdtemp(join(plugin, "test/.runtime-smoke-"));
const failures: string[] = [];
try {
  const reports: Record<string, unknown> = { bun: await runFakeApp([process.execPath, entry], env) };
  for (const runtime of ["node", "txiki"] as const) {
    const executable = join(directory, `sensors-${runtime}${process.platform === "win32" ? ".exe" : ""}`);
    await build({ entrypoint: entry, outfile: executable, runtime, nativeLibrary });
    reports[runtime] = await runFakeApp([executable], env);
  }
  for (const [runtime, report] of Object.entries(reports)) {
    if (!isDeepStrictEqual(report, EXPECTED)) failures.push(`${runtime}: ${JSON.stringify(report)}`);
  }
} finally {
  await removeDirectory(directory);
}
if (failures.length) {
  console.error(`@tarve/plugin-sensors differs from the fake sensors' definition:\n${failures.join("\n")}\nexpected: ${JSON.stringify(EXPECTED)}`);
  process.exit(1);
}
console.log("@tarve/plugin-sensors: Bun, Node.js and txiki.js report the fake sensors alike");
