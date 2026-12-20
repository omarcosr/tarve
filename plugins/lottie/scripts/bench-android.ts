// CPU per animation on Android: installs dist/LottieBench.apk (scripts/bench-app.tsx built for
// Android) on the device or emulator on adb, launches it and follows its logcat lines. The app's
// CPU time (every thread) is read from /proc/<pid>/stat at each scenario's begin and end lines;
// on an emulator running on this Windows machine, the emulator's GPU 3D share is sampled too (all
// of the guest's drawing: Android's compositor as well). Pick the device with --device or
// ANDROID_SERIAL.
//   bun run bench:plugin:lottie:android
import { spawn, spawnSync } from "node:child_process";
import { parseArgs } from "node:util";
import { gpuPercent, startSampler } from "./windows-sampler";

const { values } = parseArgs({ options: { device: { type: "string" }, apk: { type: "string", default: "dist/LottieBench.apk" } } });
const serial = values.device ?? process.env.ANDROID_SERIAL;
const PACKAGE = "dev.tarve.lottiebench";
const deviceArgs = serial ? ["-s", serial] : [];

/** Runs adb; one that has not finished in `seconds` is killed and fails, so a wedged adb holds nothing. */
function runAdb(args: string[], seconds = 30) {
  const run = spawnSync("adb", [...deviceArgs, ...args], { encoding: "utf8", timeout: seconds * 1000 });
  if (run.error || run.status === null) throw new Error(`adb ${args.join(" ")}: ${run.error?.message ?? `killed (${run.signal}) after the ${seconds} s limit`}`);
  return run;
}

function adb(args: string[], seconds?: number): string {
  const run = runAdb(args, seconds);
  if (run.status !== 0) throw new Error(`adb ${args.join(" ")}: ${run.stderr || run.stdout}`);
  return run.stdout;
}

const clockTicks = Number(adb(["shell", "getconf", "CLK_TCK"]).trim());
if (!(clockTicks > 0)) throw new Error("getconf CLK_TCK gave no clock rate");

/** The emulator's process on this machine (one emulator runs at a time), or undefined for a device. */
function emulatorPid(): number | undefined {
  const emulated = adb(["shell", "getprop", "ro.boot.qemu"]).trim() === "1" || adb(["shell", "getprop", "ro.kernel.qemu"]).trim() === "1";
  if (process.platform !== "win32" || !emulated) return undefined;
  const found = spawnSync("powershell", ["-NoProfile", "-Command", "(Get-Process -Name 'qemu-system-*' -ErrorAction SilentlyContinue | Select-Object -First 1).Id"], { encoding: "utf8", timeout: 30_000 });
  if (found.error || found.status !== 0) throw new Error(`finding the emulator's process: ${found.error?.message ?? (found.stderr || `exit ${found.status ?? found.signal}`)}`);
  const pid = Number(found.stdout.trim());
  return pid > 0 ? pid : undefined;
}

// Not installed yet is fine: only a timeout fails.
runAdb(["uninstall", PACKAGE]);
adb(["install", values.apk!], 180);
adb(["logcat", "-c"]);
const emulator = emulatorPid();
const sampler = emulator ? await startSampler() : undefined;
if (emulator) sampler!.watch(emulator);
const logcat = spawn("adb", [...deviceArgs, "logcat", "-s", "tarve:I"], { stdio: ["ignore", "pipe", "inherit"] });
adb(["shell", "monkey", "-p", PACKAGE, "-c", "android.intent.category.LAUNCHER", "1"]);

/** A /proc stat line's name and its CPU time (user + system) in ms. */
function statCpu(line: string): { name: string; cpu: number } {
  // Fields after the command's closing parenthesis: state is the 3rd field, utime the 14th, stime the 15th.
  const fields = line.slice(line.lastIndexOf(")") + 2).trim().split(/\s+/);
  return { name: line.slice(line.indexOf("(") + 1, line.lastIndexOf(")")), cpu: (Number(fields[11]) + Number(fields[12])) * 1000 / clockTicks };
}

/** The app's CPU time so far in ms, its threads' by name, and when (epoch ms) it was read. */
function readCpu(): { time: number; cpu: number; threads: Map<string, number> } {
  const pid = adb(["shell", "pidof", PACKAGE]).trim().split(/\s+/)[0];
  if (!pid) throw new Error(`${PACKAGE} is not running`);
  const time = Date.now();
  const { cpu } = statCpu(adb(["shell", "cat", `/proc/${pid}/stat`]));
  const threads = new Map<string, number>();
  for (const line of adb(["shell", `cat /proc/${pid}/task/*/stat`]).split(/\r?\n/).filter(line => line.includes(")"))) {
    const thread = statCpu(line);
    threads.set(thread.name, (threads.get(thread.name) ?? 0) + thread.cpu);
  }
  return { time, cpu, threads };
}

/** CPU % (one core = 100) of each thread name from `begin` to `end`, busiest first. */
function threadPercents(begin: { time: number; threads: Map<string, number> }, end: { time: number; threads: Map<string, number> }): Record<string, number> {
  const percents = [...end.threads].map(([name, cpu]) => [name, Math.round((cpu - (begin.threads.get(name) ?? 0)) / (end.time - begin.time) * 1000) / 10] as const);
  return Object.fromEntries(percents.filter(([, percent]) => percent >= 1).sort((a, b) => b[1] - a[1]));
}

interface Result { scenario: string; cpu: number; framesPerSecond: number; presentedPerSecond: number; gpu?: number; threads: Record<string, number> }
const results: Result[] = [];
let raster: { raster: unknown; side: number; scale: number } | undefined;
let begin: ReturnType<typeof readCpu> | undefined;

const finished = new Promise<void>((resolve, reject) => {
  const giveUp = setTimeout(() => reject(new Error("the app logged no tarve-lottie-bench-done within 10 minutes")), 10 * 60_000);
  let pending = "";
  logcat.stdout!.on("data", (chunk: Buffer) => {
    try {
      follow(chunk);
    } catch (error) {
      clearTimeout(giveUp);
      reject(error);
    }
  });
  const follow = (chunk: Buffer) => {
    const lines = (pending + chunk.toString()).split(/\r?\n/);
    pending = lines.pop()!;
    for (const line of lines) {
      if (line.includes("tarve-lottie-bench-begin ")) {
        begin = readCpu();
      } else if (line.includes("tarve-lottie-bench ")) {
        const value = JSON.parse(line.slice(line.indexOf("tarve-lottie-bench ") + "tarve-lottie-bench ".length));
        console.log(JSON.stringify(value));
        if ("raster" in value) {
          raster = value;
          continue;
        }
        const end = readCpu();
        if (!begin) throw new Error(`${value.scenario} ended without beginning`);
        const result: Result = {
          scenario: value.scenario, cpu: Math.round((end.cpu - begin.cpu) / (end.time - begin.time) * 1000) / 10,
          framesPerSecond: value.framesPerSecond, presentedPerSecond: value.presentedPerSecond,
          threads: threadPercents(begin, end),
        };
        if (sampler) result.gpu = gpuPercent(sampler.samples, begin.time, end.time);
        results.push(result);
        begin = undefined;
      } else if (line.includes("tarve-lottie-bench-done")) {
        clearTimeout(giveUp);
        resolve();
      }
    }
  };
  logcat.once("exit", () => reject(new Error("adb logcat ended before the app was done")));
});

try {
  await finished;
} finally {
  logcat.kill();
  sampler?.stop();
  runAdb(["shell", "am", "force-stop", PACKAGE]);
}
const model = adb(["shell", "getprop", "ro.product.model"]).trim();
console.log(`\n${model} (${emulator ? "emulator" : "device"}). Rasterizer alone, ${raster!.side} px a side (scale ${raster!.scale}): ms per frame`, JSON.stringify(raster!.raster));
console.log(`scenario        CPU % (one core = 100)  frames/s  presented/s  ${emulator ? "emulator GPU 3D %" : ""}`);
for (const { scenario, cpu, framesPerSecond, presentedPerSecond, gpu } of results) {
  console.log(`${scenario.padEnd(16)}${String(cpu).padStart(10)}${String(framesPerSecond).padStart(22)}${String(presentedPerSecond).padStart(13)}${gpu === undefined ? "" : String(gpu).padStart(12)}`);
}
console.log("\nCPU % by thread:");
for (const { scenario, threads } of results) console.log(`${scenario.padEnd(16)}${JSON.stringify(threads)}`);
