// Pan and zoom frame times of @tarve/plugin-maps on an Android device or emulator: builds
// android-bench-app.tsx into an APK (--target android-x64, or android-arm64 for a phone), serves
// the demo tiles here and brings them to the device with `adb reverse`, runs the app and prints
// its "tarve-maps-bench" logcat line. Pick the device with ANDROID_SERIAL.
//   bun plugins/maps/scripts/android-bench.ts [--target android-x64]
import { join } from "node:path";
import { parseArgs } from "node:util";
import { serveDemoTiles } from "../../../examples/maps/demo-tiles";
import { ANDROID_BENCH_PORT } from "./bench-core";

const { values } = parseArgs({ options: { target: { type: "string", default: "android-x64" } } });
const root = join(import.meta.dir, "../../..");
const apk = join(root, "dist/MapsBench.apk");
const pkg = "dev.tarve.mapsbench";
const serial = process.env.ANDROID_SERIAL;
const DEADLINE_MS = 10 * 60_000;
// A wedged adb or build fails the run instead of holding the emulator.
const ADB_TIMEOUT_MS = 120_000;
const BUILD_TIMEOUT_MS = 20 * 60_000;

function adb(...args: string[]): string {
  const run = Bun.spawnSync(["adb", ...(serial ? ["-s", serial] : []), ...args], { stdout: "pipe", stderr: "pipe", timeout: ADB_TIMEOUT_MS });
  if (run.exitedDueToTimeout) throw new Error(`adb ${args.join(" ")} timed out after ${ADB_TIMEOUT_MS / 1000} s`);
  return run.stdout.toString() + run.stderr.toString();
}

const build = Bun.spawnSync([process.execPath, join(root, "packages/core/cli.ts"), "build", join(import.meta.dir, "android-bench-app.tsx"),
  "--target", values.target!, "--name", "MapsBench", "--app-id", pkg, "--outfile", apk], { cwd: root, stdout: "inherit", stderr: "inherit", timeout: BUILD_TIMEOUT_MS });
if (build.exitedDueToTimeout) console.error(`the APK build timed out after ${BUILD_TIMEOUT_MS / 60_000} min`);
if (build.exitCode !== 0) process.exit(1);

// The app's port reaches this one: the demo tiles, served here.
const tiles = await serveDemoTiles();
const port = Number(new URL(tiles.url.replace(/\{\w+\}/g, "0")).port);
const logcat = Bun.spawn(["adb", ...(serial ? ["-s", serial] : []), "logcat", "-s", "tarve:I"], { stdout: "pipe", stderr: "ignore" });
let code = 1;
try {
  adb("uninstall", pkg);
  const installed = adb("install", apk);
  if (!installed.includes("Success")) throw new Error(`adb install failed: ${installed}`);
  adb("reverse", `tcp:${ANDROID_BENCH_PORT}`, `tcp:${port}`);
  adb("logcat", "-c");
  adb("shell", "am", "start", "-W", "-n", `${pkg}/dev.tarve.TarveActivity`);
  const line = await new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`no tarve-maps-bench line within ${DEADLINE_MS / 1000} s`)), DEADLINE_MS);
    void (async () => {
      const decoder = new TextDecoder();
      let rest = "";
      for await (const chunk of logcat.stdout) {
        const parts = (rest + decoder.decode(chunk, { stream: true })).split("\n");
        rest = parts.pop()!;
        const found = parts.find(text => text.includes("tarve-maps-bench {"));
        if (found) {
          clearTimeout(timer);
          resolve(found.slice(found.indexOf("{")));
          return;
        }
      }
    })();
  });
  const report = JSON.parse(line) as { result: string };
  const device = { model: adb("shell", "getprop", "ro.product.model").trim(), api: adb("shell", "getprop", "ro.build.version.sdk").trim(), abi: adb("shell", "getprop", "ro.product.cpu.abi").trim() };
  console.log(JSON.stringify({ device, tilesServed: tiles.served, ...report }, null, 2));
  code = report.result === "PASS" ? 0 : 1;
} finally {
  logcat.kill();
  adb("reverse", "--remove", `tcp:${ANDROID_BENCH_PORT}`);
  adb("shell", "am", "force-stop", pkg);
  adb("uninstall", pkg);
  await tiles.close();
}
process.exit(code);
