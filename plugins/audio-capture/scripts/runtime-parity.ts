// @tarve/plugin-audio-capture on every runtime: runs scripts/runtime-entry.ts under Bun (the
// reference), then built as a Node.js and a txiki.js executable (the plugin's library embedded),
// and compares what each reports. Usage: bun plugins/audio-capture/scripts/runtime-parity.ts
import { mkdir, mkdtemp, readFile, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { build } from "../../../packages/core/build";
import { buildNative } from "../../../scripts/native";

const plugin = resolve(import.meta.dir, "..");
const root = resolve(plugin, "../..");
const entry = join(plugin, "scripts/runtime-entry.ts");
const cargo = Bun.spawn(["cargo", "build", "--release", "--manifest-path", "native/Cargo.toml", "--target-dir", "native/target"], { cwd: plugin, stdout: "inherit", stderr: "inherit" });
if (await cargo.exited !== 0) throw new Error("building the plugin's library failed");
await mkdir(join(root, "work"), { recursive: true });
const directory = await mkdtemp(join(root, "work/audio capture parity "));
try {
  const nativeLibrary = await buildNative(true);
  const run = async (name: string, command: string[]) => {
    const report = join(directory, `${name}.json`);
    const child = Bun.spawn([...command, report], { stdout: "inherit", stderr: "inherit", env: { ...process.env, TARVE_NATIVE: nativeLibrary } });
    if (await child.exited !== 0) throw new Error(`audio capture parity: ${name} exited with ${child.exitCode}`);
    return JSON.parse(await readFile(report, "utf8")) as Record<string, unknown>;
  };
  const reference = await run("bun", ["bun", entry]);
  const reports: Record<string, Record<string, unknown>> = { bun: reference };
  for (const runtime of ["node", "txiki"] as const) {
    const executable = join(directory, `audio-capture-${runtime}${process.platform === "win32" ? ".exe" : ""}`);
    await build({ entrypoint: entry, outfile: executable, runtime, nativeLibrary });
    reports[runtime] = await run(runtime, [executable]);
  }
  console.log(JSON.stringify(reports, null, 2));
  const failures = Object.entries(reference).filter(([, value]) => typeof value === "string" && /Error: /.test(value));
  if (failures.length) {
    console.error(`audio capture parity: Bun failed ${failures.map(([name]) => name).join(", ")}`);
    process.exit(1);
  }
  const expected = JSON.stringify(reference);
  const differing = Object.entries(reports).filter(([, report]) => JSON.stringify(report) !== expected).map(([name]) => name);
  if (differing.length) {
    console.error(`audio capture differs from Bun on: ${differing.join(", ")}`);
    process.exit(1);
  }
  console.log("audio capture: Bun, Node.js and txiki.js agree");
} finally {
  await rm(directory, { recursive: true, force: true });
}
