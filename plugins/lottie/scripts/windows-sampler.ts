// Samples a Windows process from outside, five times a second: its CPU time (every thread) and
// the 3D utilisation of its GPU engines (Windows' GPU performance counters, as Task Manager shows
// them). scripts/bench.ts samples the app; scripts/bench-android.ts the emulator.
//
// CPU time comes two ways. `cpu` is what Task Manager adds up (GetProcessTimes): a thread is
// charged a whole clock tick when it runs at one, so work woken by timers, which ends before the
// next tick, is mostly missed. `cycles` counts the cycles its threads ran (QueryProcessCycleTime),
// turned into a single busy core's ms by the sampler's own cycles over 300 ms of spinning.
import { spawn } from "node:child_process";

export interface Sample {
  /** Epoch ms. */
  time: number;
  /** The process's CPU time so far, ms, as Windows charges it by clock ticks. */
  cpu: number;
  /** The process's CPU time so far, ms, from the cycles its threads ran. */
  cycles: number;
  /** 3D engine utilisation % summed over the process's engines. */
  gpu: number;
}

export interface Sampler {
  samples: Sample[];
  /** Starts sampling the process `pid`. */
  watch(pid: number): void;
  stop(): void;
}

/**
 * A sampler, once ready to sample at its rate: the first query of the GPU counters in a process
 * takes seconds, so it is made before any process is watched.
 */
export function startSampler(): Promise<Sampler> {
  const samples: Sample[] = [];
  const sampler = spawn("powershell", ["-NoProfile", "-Command", `
$ProgressPreference = 'SilentlyContinue'
$invariant = [Globalization.CultureInfo]::InvariantCulture
$null = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue
Add-Type -Namespace TarveBench -Name Cycles -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool QueryProcessCycleTime(IntPtr process, out ulong cycles);'
function Cycles($handle) {
  $cycles = [uint64]0
  if (-not [TarveBench.Cycles]::QueryProcessCycleTime($handle, [ref]$cycles)) { throw "QueryProcessCycleTime failed" }
  $cycles
}
$self = [Diagnostics.Process]::GetCurrentProcess()
$before = Cycles $self.Handle
$watch = [Diagnostics.Stopwatch]::StartNew()
while ($watch.ElapsedMilliseconds -lt 300) {}
$perMs = ((Cycles $self.Handle) - $before) / $watch.Elapsed.TotalMilliseconds
Write-Output ready
$id = [int][Console]::In.ReadLine()
while ($process = Get-Process -Id $id -ErrorAction SilentlyContinue) {
  $engines = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue | Where-Object { $_.Name -like "pid_$($id)_*engtype_3D" }
  $gpu = [double](($engines | Measure-Object -Property UtilizationPercentage -Sum).Sum)
  Write-Output ([string]::Format($invariant, '{0} {1} {2} {3}', [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds(), $process.TotalProcessorTime.TotalMilliseconds, (Cycles $process.Handle) / $perMs, $gpu))
  Start-Sleep -Milliseconds 200
}`], { stdio: ["pipe", "pipe", "inherit"] });
  return new Promise((resolve, reject) => {
    // Benchmarks run under a shared lock: a sampler that never gets ready fails instead of holding it.
    const giveUp = setTimeout(() => {
      sampler.kill();
      reject(new Error("the sampler was not ready within 60 s"));
    }, 60_000);
    sampler.once("exit", code => {
      clearTimeout(giveUp);
      reject(new Error(`the sampler exited (${code}) before it was ready`));
    });
    let pending = "";
    sampler.stdout!.on("data", (chunk: Buffer) => {
      const lines = (pending + chunk.toString()).split(/\r?\n/);
      pending = lines.pop()!;
      for (const line of lines) {
        if (line.trim() === "ready") {
          clearTimeout(giveUp);
          resolve({ samples, watch: pid => sampler.stdin!.write(`${pid}\n`), stop: () => sampler.kill() });
          continue;
        }
        const [time, cpu, cycles, gpu] = line.trim().split(" ").map(Number);
        if ([time, cpu, cycles, gpu].every(Number.isFinite)) samples.push({ time: time!, cpu: cpu!, cycles: cycles!, gpu: gpu! });
      }
    });
  });
}

/** CPU % (one core = 100) between the first and the last sample from `from` to `to` (epoch ms), by `cpu` or `cycles`. */
export function cpuPercent(samples: readonly Sample[], from: number, to: number, by: "cpu" | "cycles" = "cpu"): number {
  const inside = samples.filter(sample => sample.time >= from && sample.time <= to);
  if (inside.length < 2) throw new Error(`Fewer than two CPU samples from ${new Date(from).toISOString()} to ${new Date(to).toISOString()}`);
  const first = inside[0]!, last = inside.at(-1)!;
  return Math.round((last[by] - first[by]) / (last.time - first.time) * 1000) / 10;
}

/** Mean 3D utilisation of the samples from `from` to `to`. */
export function gpuPercent(samples: readonly Sample[], from: number, to: number): number {
  const inside = samples.filter(sample => sample.time >= from && sample.time <= to);
  if (!inside.length) throw new Error(`No GPU samples from ${new Date(from).toISOString()} to ${new Date(to).toISOString()}`);
  return Math.round(inside.reduce((sum, sample) => sum + sample.gpu, 0) / inside.length * 10) / 10;
}
