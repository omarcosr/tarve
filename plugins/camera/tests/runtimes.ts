// @tarve/plugin-camera on every runtime: runs runtime-entry.tsx under Bun (the reference), then
// built as a Node.js and a txiki.js executable (each embeds the camera library), and compares what
// each reports. Each run must exit on its own.
// bun plugins/camera/tests/runtimes.ts
import { spawnSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { build } from "../../../packages/core/build";
import { buildNative } from "../../../scripts/native";

const plugin = resolve(import.meta.dir, "..");
const root = resolve(plugin, "../..");
const entry = join(plugin, "tests/runtime-entry.tsx");
const cargo = spawnSync("cargo", ["build", "--release", "--manifest-path", join(plugin, "native/Cargo.toml"), "--target-dir", join(plugin, "native/target")], { stdio: "inherit" });
if (cargo.status !== 0) throw new Error("camera library build failed");
const directory = await mkdtemp(join(root, "work/camera-runtimes "));
try {
  const nativeLibrary = await buildNative(true);
  const run = async (name: string, command: string[]) => {
    const report = join(directory, `${name}.json`);
    // Bun takes the JSX settings from the tsconfig.json of its working directory.
    const child = Bun.spawn([...command, report], { cwd: root, stdout: "inherit", stderr: "inherit", env: { ...process.env, TARVE_NATIVE: nativeLibrary } });
    const timer = setTimeout(() => child.kill(), 60_000);
    const code = await child.exited;
    clearTimeout(timer);
    if (code !== 0) throw new Error(`camera runtimes: ${name} exited with ${code}`);
    return JSON.parse(await readFile(report, "utf8")) as Record<string, unknown>;
  };
  const reference = await run("bun", ["bun", entry]);
  const reports: Record<string, Record<string, unknown>> = { bun: reference };
  for (const runtime of ["node", "txiki"] as const) {
    const executable = join(directory, `camera-${runtime}${process.platform === "win32" ? ".exe" : ""}`);
    await build({ entrypoint: entry, outfile: executable, runtime, nativeLibrary });
    reports[runtime] = await run(runtime, [executable]);
  }
  console.log(JSON.stringify(reports, null, 2));
  const expected = JSON.stringify(reference);
  const differing = Object.entries(reports).filter(([, report]) => JSON.stringify(report) !== expected).map(([name]) => name);
  if (differing.length) {
    console.error(`@tarve/plugin-camera differs from Bun on: ${differing.join(", ")}`);
    process.exit(1);
  }
  console.log("@tarve/plugin-camera: Bun, Node.js and txiki.js agree");
} finally {
  await rm(directory, { recursive: true, force: true });
}
