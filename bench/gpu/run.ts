/**
 * A/B of the D3D11 renderer's damage tracking on bench/gpu/scenes.tsx, built once as a Bun
 * executable. Runs are interleaved round by round; each GPU is chosen per executable through
 * Windows' per-app GPU preference (removed again at the end).
 *   bun bench/gpu/run.ts    RUNS=3 DURATION=6000 GPUS=igpu,dgpu SCENES=... VARIANTS=...
 * → work/gpu/results.jsonl (every run) and a table of medians on stdout.
 */
import { appendFileSync, mkdirSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dir, "../..");
const out = join(root, "work/gpu");
const exe = join(out, "scenes.exe");
const results = join(out, "results.jsonl");
const runs = Number(process.env.RUNS ?? 3);
const duration = process.env.DURATION ?? "6000";
const list = (name: string, fallback: string) => (process.env[name] ?? fallback).split(",");
const gpus = list("GPUS", "igpu,dgpu");
const scenes = list("SCENES", "static,caret,panel,spread,full");
const variants: Record<string, Record<string, string>> = {
  default: {},
  tile32: { TARVE_GPU_DAMAGE_TILE: "32" },
  tile64: { TARVE_GPU_DAMAGE_TILE: "64" },
  tile256: { TARVE_GPU_DAMAGE_TILE: "256" },
  fullRedraw: { TARVE_GPU_FULL_REDRAW: "1" },
  noReuse: { TARVE_GPU_NO_REUSE: "1" },
  msaa4: { TARVE_MSAA: "4" },
};
const chosen = list("VARIANTS", Object.keys(variants).join(","));
const preference: Record<string, string> = { igpu: "GpuPreference=1;", dgpu: "GpuPreference=2;" };
const key = "HKCU\\Software\\Microsoft\\DirectX\\UserGpuPreferences";

mkdirSync(out, { recursive: true });
rmSync(results, { force: true });
const build = Bun.spawnSync(["bun", join(root, "packages/core/cli.ts"), "build", "../bench/gpu/scenes.tsx", "--outfile", exe], { cwd: join(root, "examples"), stdout: "pipe", stderr: "pipe" });
if (build.exitCode !== 0) throw new Error(build.stderr.toString().slice(-1500));

const reg = (args: string[]) => Bun.spawnSync(["reg", ...args], { stdout: "pipe", stderr: "pipe" });
type Run = Record<string, unknown> & { gpu: string; scene: string; variant: string };
const all: Run[] = [];
try {
  for (let round = 0; round < runs; round++) {
    for (const gpu of gpus) {
      if (reg(["add", key, "/v", exe, "/t", "REG_SZ", "/d", preference[gpu]!, "/f"]).exitCode !== 0) throw new Error(`reg add failed for ${gpu}`);
      for (const scene of scenes) {
        // A static window draws nothing after its first frame: variants change nothing there.
        for (const variant of scene === "static" ? ["default"] : chosen) {
          const run = Bun.spawnSync([exe], {
            env: { ...process.env, SCENE: scene, DURATION: duration, TARVE_TRACE_GPU: "1", ...variants[variant] },
            stdout: "pipe", stderr: "pipe",
          });
          const stdout = run.stdout.toString().trim().split("\n").at(-1) ?? "";
          if (run.exitCode !== 0 || !stdout.startsWith("{")) throw new Error(`${gpu} ${scene} ${variant}: exit ${run.exitCode}\n${run.stderr.toString().slice(-1500)}`);
          const stats = JSON.parse(stdout);
          // The trace lines of the measured frames: the last `frames` retained draws.
          const traced = [...run.stderr.toString().matchAll(/^gpu bounds=\S+ damage=(\S+) draw\+copy=(\S+) .*redrawn=(\S+)/gm)]
            .slice(-Math.max(stats.frames, 1));
          const entry: Run = {
            gpu, scene, variant, round, ...stats,
            damageMs: median(traced.map(m => Number(m[1]))),
            drawCopyMs: median(traced.map(m => Number(m[2]))),
            redrawn: traced.length ? traced.reduce((sum, m) => sum + Number(m[3]), 0) / traced.length : null,
          };
          all.push(entry);
          appendFileSync(results, JSON.stringify(entry) + "\n");
          console.error(`round ${round + 1}/${runs} ${gpu} ${scene} ${variant}: cpu ${stats.cpuPercent.toFixed(1)}% gpu p50 ${stats.gpuTime?.p50}`);
        }
      }
    }
  }
} finally {
  reg(["delete", key, "/v", exe, "/f"]);
}

function median(values: number[]): number | null {
  const sorted = values.filter(Number.isFinite).sort((a, b) => a - b);
  if (!sorted.length) return null;
  const middle = sorted.length >> 1;
  return sorted.length % 2 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2;
}

const pick = (runs: Run[], get: (run: any) => number | null | undefined) => median(runs.map(get).filter((v): v is number => v != null));
const cell = (value: number | null, digits = 2) => (value == null ? "—" : value.toFixed(digits));
console.log("| GPU | Scene | Variant | CPU % | Frames | Frame CPU p50 ms | GPU p50 ms | GPU p95 ms | Damage ms | Draw+copy ms | Redrawn % | VRAM MB |");
console.log("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
for (const gpu of gpus) for (const scene of scenes) for (const variant of scene === "static" ? ["default"] : chosen) {
  const group = all.filter(run => run.gpu === gpu && run.scene === scene && run.variant === variant);
  if (!group.length) continue;
  const redrawn = pick(group, run => run.redrawn);
  console.log(`| ${gpu} | ${scene} | ${variant} | ${cell(pick(group, r => r.cpuPercent), 1)} | ${cell(pick(group, r => r.frames), 0)} | ${cell(pick(group, r => r.frame?.p50))} | ${cell(pick(group, r => r.gpuTime?.p50), 3)} | ${cell(pick(group, r => r.gpuTime?.p95), 3)} | ${cell(pick(group, r => r.damageMs))} | ${cell(pick(group, r => r.drawCopyMs))} | ${redrawn == null ? "—" : (redrawn * 100).toFixed(1)} | ${cell(pick(group, r => r.gpuMb), 1)} |`);
}
