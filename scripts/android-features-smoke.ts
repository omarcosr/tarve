// Installs dist/FeatureSmoke.apk (scripts/smoke-android-features.tsx) on a device or emulator,
// launches it and waits for its "tarve-features" logcat line; fails unless it says ok and the soft
// keyboard was shown or hidden as each "tarve-features-ime <phase>" expects. Answers
// "tarve-features-key-escape" with a real Escape key. Pick the device with --device or ANDROID_SERIAL.
//   bun scripts/android-features-smoke.ts [--device <serial>] [--apk dist/FeatureSmoke.apk]
import { parseArgs } from "node:util";

const { values } = parseArgs({ options: { device: { type: "string" }, apk: { type: "string", default: "dist/FeatureSmoke.apk" } } });
const serial = values.device ?? process.env.ANDROID_SERIAL;
const pkg = "dev.tarve.featuresmoke";
/** Whether the soft keyboard must be shown in each phase. */
const KEYBOARD: Record<string, boolean> = {
  "field-focused": true,
  "pressed-plain": false,
  blurred: false,
  surface: false,
  "modal-open": false,
  "modal-field": true,
  "modal-panel": false,
};

function adb(...args: string[]): string {
  const run = Bun.spawnSync(["adb", ...(serial ? ["-s", serial] : []), ...args], { stdout: "pipe", stderr: "pipe" });
  return run.stdout.toString() + run.stderr.toString();
}
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

// A fresh install, so nothing from an earlier run is kept.
adb("uninstall", pkg);
const installed = adb("install", values.apk!);
if (!installed.includes("Success")) throw new Error(`adb install failed: ${installed}`);
adb("logcat", "-c");
adb("shell", "monkey", "-p", pkg, "-c", "android.intent.category.LAUNCHER", "1");

const keyboard: Record<string, boolean> = {};
let escapeSent = false;
let line = "";
for (let tries = 0; tries < 600 && !line; tries++) {
  const log = adb("logcat", "-d", "-s", "tarve:I");
  line = log.split("\n").find(text => text.includes("tarve-features {"))?.trim() ?? "";
  for (const [, phase] of log.matchAll(/tarve-features-ime (\S+)/g)) {
    if (phase! in keyboard) continue;
    // The app holds the state for 3 s; let the keyboard finish showing or hiding first.
    await sleep(800);
    keyboard[phase!] = /mInputShown=true/.test(adb("shell", "dumpsys", "input_method"));
    console.log(`keyboard ${phase}: ${keyboard[phase!] ? "shown" : "hidden"}`);
  }
  if (!escapeSent && log.includes("tarve-features-key-escape")) {
    // Only into our own window.
    if (adb("shell", "dumpsys", "window").match(/mCurrentFocus.*/)?.[0].includes(pkg)) {
      adb("shell", "input", "keyevent", "111");
      escapeSent = true;
      console.log("sent Escape (keyevent 111)");
    }
  }
  await sleep(300);
}
console.log("--- logcat (tarve)");
console.log(adb("logcat", "-d", "-s", "tarve:*", "AndroidRuntime:E", "DEBUG:F").split("\n").slice(-60).join("\n"));
adb("uninstall", pkg);
if (!line) throw new Error("the app never logged tarve-features");
console.log(line);
const failures: string[] = [];
if (!line.includes('"ok":true')) failures.push(`app checks: ${line.slice(line.indexOf("{"))}`);
for (const [phase, shown] of Object.entries(KEYBOARD)) {
  if (keyboard[phase] !== shown) failures.push(`keyboard ${phase}: expected ${shown ? "shown" : "hidden"}, got ${keyboard[phase] === undefined ? "no reading" : keyboard[phase] ? "shown" : "hidden"}`);
}
if (failures.length) {
  console.error(`Android feature smoke failed:\n${failures.join("\n")}`);
  process.exit(1);
}
console.log("Android feature smoke passed");
