// @tarve/plugin-audio-capture on an Android device or emulator (one on adb; pick it with
// ANDROID_SERIAL): builds the plugin's library and dist/AudioCaptureSmoke.apk from
// scripts/android-app.tsx, installs it fresh (RECORD_AUDIO not granted), taps the permission
// dialog's Allow button once the activity manager logs it displayed, and waits for the app's
// "tarve-audio-smoke <json>" logcat line. Reads the app's CPU time from /proc while it idles and
// while it captures.
//   bun plugins/audio-capture/scripts/android-smoke.ts [--abi x86_64|arm64-v8a]
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { parseArgs } from "node:util";

const { values } = parseArgs({ options: { abi: { type: "string", default: "x86_64" } } });
const abi = values.abi!;
const target = abi === "arm64-v8a" ? "android-arm64" : "android-x64";
const plugin = resolve(import.meta.dir, "..");
const root = resolve(plugin, "../..");
const pkg = "dev.tarve.audiocapturesmoke";
const apk = join(root, "dist/AudioCaptureSmoke.apk");
const BUILD_MS = 20 * 60_000;
const ADB_MS = 15_000;
const DEVICE_MS = 120_000;

let deadline = Number.POSITIVE_INFINITY;
let logcat: ChildProcess | undefined;
const logLines: string[] = [];

function fail(message: string): never {
  console.error(`android audio smoke: ${message}`);
  if (logLines.length) console.error(`logcat (tarve and the activity manager, last ${logLines.length} lines):\n${logLines.join("\n")}`);
  logcat?.kill("SIGKILL");
  process.exit(1);
}

/** Runs a command to completion, bounded by `limitMs` and by the device-phase deadline. */
function exec(command: string, args: string[], limitMs: number, options: { cwd?: string; check?: boolean } = {}): string {
  const line = `${command} ${args.join(" ")}`;
  const left = deadline - performance.now();
  if (left <= 0) fail(`deadline passed before ${line}`);
  const timeout = Math.ceil(Math.min(limitMs, left));
  const result = spawnSync(command, args, { cwd: options.cwd ?? root, encoding: "utf8", timeout, killSignal: "SIGKILL", stdio: ["ignore", "pipe", "inherit"] });
  if (result.error || result.signal) fail(`${line}: ${result.signal ? `killed after ${timeout} ms` : result.error!.message}`);
  if (options.check !== false && result.status !== 0) fail(`${line} exited with ${result.status}`);
  return result.stdout;
}
const run = (command: string, args: string[], cwd = root) => exec(command, args, BUILD_MS, { cwd });
const adb = (...args: string[]) => exec("adb", args, ADB_MS);

run("cargo", ["ndk", "-t", abi, "-P", "26", "build", "--release"], join(plugin, "native"));
run("bun", ["packages/core/cli.ts", "build", "plugins/audio-capture/scripts/android-app.tsx", "--target", target, "--name", "AudioCaptureSmoke", "--app-id", pkg, "--outfile", apk]);
deadline = performance.now() + DEVICE_MS;
exec("adb", ["uninstall", pkg], ADB_MS, { check: false });
adb("install", apk);
adb("logcat", "-c");

/** utime + stime of the app's process, in clock ticks. */
function cpuTicks(): number {
  const pid = exec("adb", ["shell", "pidof", pkg], ADB_MS, { check: false }).trim().split(/\s+/)[0];
  if (!pid) fail(`${pkg} is not running (pidof found no process)`);
  const fields = adb("shell", "cat", `/proc/${pid}/stat`).split(") ")[1]?.split(" ");
  if (!fields || fields.length < 13) fail(`unreadable /proc/${pid}/stat`);
  return Number(fields[11]) + Number(fields[12]);
}
const hz = Number(adb("shell", "getconf", "CLK_TCK").trim()) || 100;

/** Taps the displayed permission dialog's allow button (API 30+: "While using the app"). */
function allow(): void {
  adb("shell", "uiautomator", "dump", "/data/local/tmp/tarve-ui.xml");
  const xml = adb("shell", "cat", "/data/local/tmp/tarve-ui.xml");
  const node = xml.match(/<node[^>]*resource-id="com\.android\.permissioncontroller:id\/permission_allow_(?:foreground_only_)?button"[^>]*>/)?.[0];
  const bounds = node?.match(/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/);
  if (!bounds) fail("the permission dialog is displayed but has no allow button");
  const [x1, y1, x2, y2] = bounds.slice(1).map(Number) as [number, number, number, number];
  adb("shell", "input", "tap", String((x1 + x2) >> 1), String((y1 + y2) >> 1));
}

let result: Record<string, unknown> | undefined;
// The activity manager logs "Displayed …/GrantPermissionsActivity" once the dialog has drawn.
logcat = spawn("adb", ["logcat", "-s", "tarve:*", "ActivityTaskManager:I", "ActivityManager:I"], { stdio: ["ignore", "pipe", "inherit"] });
logcat.on("exit", (code, signal) => { if (!result) fail(`adb logcat ended (${signal ?? code}) before a result`); });
const timer = setTimeout(() => fail(`no result within ${DEVICE_MS / 1000} s`), Math.max(0, deadline - performance.now()));
adb("shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`);
const marks: Record<string, { ticks: number; at: number }> = {};
let dialog = false;
let allowed = false;
for await (const line of createInterface({ input: logcat.stdout! })) {
  logLines.push(line);
  if (logLines.length > 200) logLines.shift();
  const mark = line.match(/tarve-audio-smoke-(idle|asking|capturing|captured)\b/)?.[1];
  if (mark) marks[mark] = { ticks: cpuTicks(), at: performance.now() };
  if (/Displayed \S*permissioncontroller\S*GrantPermissionsActivity/.test(line)) dialog = true;
  if (dialog && marks.asking && !allowed) {
    allowed = true;
    allow();
  }
  const json = line.match(/tarve-audio-smoke (\{.*\})\s*$/)?.[1];
  if (json) {
    result = JSON.parse(json);
    break;
  }
}
if (!result) fail("logcat closed before a result");
clearTimeout(timer);
logcat.kill("SIGKILL");
deadline = Number.POSITIVE_INFINITY;
const percent = (from: string, to: string) => {
  const start = marks[from], end = marks[to];
  return start && end ? Number(((end.ticks - start.ticks) / hz / ((end.at - start.at) / 1000) * 100).toFixed(1)) : undefined;
};
const report = { ...result, idleCpuPercent: percent("idle", "asking"), captureCpuPercent: percent("capturing", "captured") };
console.log(JSON.stringify(report, null, 2));
adb("shell", "am", "force-stop", pkg);
process.exit(result?.ok === true ? 0 : 1);
