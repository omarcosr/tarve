// @tarve/plugin-lottie on an Android emulator: builds test/android-app.tsx as an APK (the plugin's
// x86_64 library inside), installs it and launches it several times. Each launch plays an
// animation, closes the app and must end its process without a crash: the plugin host closes the
// plugin's library before the app's thread ends. Needs the emulator on adb (pick it with --device
// or ANDROID_SERIAL), Tarve's x86_64 runtime (`bun run build:native:android -- --abi x86_64`) and
// the plugin's (`bun plugins/lottie/scripts/build-native.ts android-x64`).
//   bun plugins/lottie/scripts/android-smoke.ts [--device <serial>] [--apk dist/LottieAndroidSmoke.apk] [--no-build] [--runs <n>]
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values } = parseArgs({ options: { device: { type: "string" }, "no-build": { type: "boolean" }, apk: { type: "string", default: "dist/LottieAndroidSmoke.apk" }, runs: { type: "string", default: "3" } } });
const root = resolve(import.meta.dir, "../../..");
const serial = values.device ?? process.env.ANDROID_SERIAL;
const pkg = "dev.tarve.lottieandroidsmoke";
const apk = resolve(root, values.apk!);
const runs = Number(values.runs);
const adbArgs = serial ? ["-s", serial] : [];
// A wedged adb or emulator ends the smoke at once instead of holding the emulator.
const adb = (args: string[], timeout = 60_000) => {
  const result = spawnSync("adb", [...adbArgs, ...args], { encoding: "utf8", timeout, maxBuffer: 64 << 20 });
  if (result.error) {
    console.error(`Android Lottie smoke failed: adb ${args.join(" ")}: ${result.error.message}`);
    process.exit(1);
  }
  return `${result.stdout ?? ""}${result.stderr ?? ""}`;
};
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
/** The app's pid, or "" when it does not run (or adb could not tell). */
const pidOf = () => /^\d+$/.exec(adb(["shell", "pidof", pkg]).trim())?.[0] ?? "";

if (!values["no-build"]) {
  const built = spawnSync(process.execPath, [join(root, "packages/core/cli.ts"), "build", join(root, "plugins/lottie/test/android-app.tsx"), "--target", "android-x64",
    "--name", "LottieAndroidSmoke", "--app-id", pkg, "--outfile", apk], { stdio: "inherit", cwd: root, timeout: 30 * 60_000 });
  if (built.error || built.status !== 0) throw new Error(`tarve build of the Lottie smoke APK failed: ${built.error?.message ?? `exit ${built.status}`}`);
}

const failures: string[] = [];
adb(["uninstall", pkg]);
const installed = adb(["install", apk], 5 * 60_000);
if (!installed.includes("Success")) throw new Error(`adb install failed: ${installed}`);

for (let run = 1; run <= runs; run++) {
  adb(["logcat", "-b", "all", "-c"]);
  adb(["shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`]);
  let pid = "";
  let closed = false;
  const deadline = Date.now() + 90_000;
  // The app's process lives until it closed and its threads ended.
  while (Date.now() < deadline) {
    const running = pidOf();
    if (running) pid = running;
    closed ||= adb(["logcat", "-d", "-s", "tarve:I"]).includes("tarve-lottie-android-closed");
    if (closed && pid && !running) break;
    await sleep(250);
  }
  const log = adb(["logcat", "-d", "-b", "all"]).split("\n");
  const shownLine = log.find(line => line.includes("tarve-lottie-android-shown "));
  const shown = shownLine && JSON.parse(shownLine.slice(shownLine.indexOf("{"))) as { frames: number; drawn: boolean };
  // A native crash (libc's line names the process: the kernel keeps the last 15 characters of
  // its name) or a Java one.
  const crashes = log.filter(line => (line.includes("Fatal signal") && line.includes(`(${pkg.slice(-15)})`)) || line.includes(`Process: ${pkg}`));
  console.log(`launch ${run}: pid ${pid || "none"}; shown ${JSON.stringify(shown)}; ${closed ? "closed" : "never closed"}${crashes.length ? "; crashed" : ""}`);
  if (!shown) failures.push(`launch ${run}: the app never logged tarve-lottie-android-shown`);
  else if (!(shown.frames > 0 && shown.drawn)) failures.push(`launch ${run}: the animation did not draw: ${JSON.stringify(shown)}`);
  if (!closed) failures.push(`launch ${run}: the app never logged tarve-lottie-android-closed`);
  if (pidOf()) {
    failures.push(`launch ${run}: the app's process ${pid} still runs`);
    adb(["shell", "am", "force-stop", pkg]);
  }
  if (crashes.length) failures.push(`launch ${run}: the app crashed:\n${crashes.join("\n")}`);
}
adb(["uninstall", pkg]);
if (failures.length) {
  console.error(`Android Lottie smoke failed:\n${failures.join("\n")}`);
  process.exit(1);
}
console.log(`Android Lottie smoke passed: ${runs} launches closed without a crash`);
