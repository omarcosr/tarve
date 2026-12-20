// CPU and GPU per animation on a Windows desktop: runs scripts/bench-app.tsx and samples its
// process from outside meanwhile (scripts/windows-sampler.ts), then prints each scenario's CPU,
// frames and GPU 3D share. Needs the plugin's library (bun run build:plugin:lottie) and the Tarve
// native library.
//   bun plugins/lottie/scripts/bench.ts
import { spawn } from "node:child_process";
import { join } from "node:path";
import { cpuPercent, gpuPercent, startSampler } from "./windows-sampler";

if (process.platform !== "win32") throw new Error("bench.ts samples Windows' counters; on Android run bench-android.ts");

const sampler = await startSampler();
const app = spawn(process.execPath, [join(import.meta.dirname, "bench-app.tsx")], { stdio: ["ignore", "pipe", "inherit"] });
sampler.watch(app.pid!);
const scenarios: { scenario: string; startedAt: number; endedAt: number; framesPerSecond: number; presentedPerSecond: number }[] = [];
let raster: { raster: unknown; side: number; scale: number } | undefined;
let output = "";
app.stdout!.on("data", (chunk: Buffer) => {
  const lines = (output + chunk.toString()).split(/\r?\n/);
  output = lines.pop()!;
  for (const line of lines) {
    const at = line.indexOf("tarve-lottie-bench ");
    if (at < 0) continue;
    console.log(line.slice(at));
    const value = JSON.parse(line.slice(at + "tarve-lottie-bench ".length));
    if ("raster" in value) raster = value;
    else scenarios.push(value);
  }
});

// The app takes about a minute; one that hangs is killed rather than holding the benchmark lock.
let timedOut = false;
const limit = setTimeout(() => {
  timedOut = true;
  app.kill();
}, 5 * 60_000);
const code = await new Promise<number>(resolve => app.once("exit", status => resolve(status ?? 1)));
clearTimeout(limit);
sampler.stop();
if (timedOut) throw new Error("bench-app.tsx did not finish within 5 minutes");
if (code !== 0) process.exit(code);
console.log(`\nRasterizer alone, ${raster!.side} px a side (scale ${raster!.scale}): ms per frame`, JSON.stringify(raster!.raster));
console.log("scenario        CPU % by ticks  CPU % by cycles (one core = 100)  frames/s  presented/s  GPU 3D %");
for (const { scenario, startedAt, endedAt, framesPerSecond, presentedPerSecond } of scenarios) {
  const cpu = cpuPercent(sampler.samples, startedAt, endedAt), cycles = cpuPercent(sampler.samples, startedAt, endedAt, "cycles");
  const gpu = gpuPercent(sampler.samples, startedAt, endedAt);
  console.log(`${scenario.padEnd(16)}${String(cpu).padStart(14)}${String(cycles).padStart(17)}${String(framesPerSecond).padStart(26)}${String(presentedPerSecond).padStart(13)}${String(gpu).padStart(10)}`);
}
