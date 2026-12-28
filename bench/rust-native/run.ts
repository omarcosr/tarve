/**
 * Tarve's native Rust apps against the same app in TSX (Bun), Go, egui and Dioxus Native, measured
 * from outside every process by the same meter (harness/; scenes and measures in
 * harness/src/meter/scenes.rs). One command builds what is missing (build.ts) and measures all:
 *
 *   bun bench/rust-native/run.ts
 *
 * Method:
 * - Every run is one launch of one version for one scene; each round runs every (version, scene)
 *   once, warm, plus a cold start of every version for counter and list, all in an order shuffled
 *   by a seeded generator (SEED, printed), so drift on the machine hits every version alike.
 * - RUNS rounds (default and least 15); medians with quartiles and min/max of the runs.
 * - Warm: launched from where it was built, after one discarded launch per version. Cold: the
 *   files that ship are first copied with unbuffered I/O (robocopy /J) to a new folder, so they are
 *   not in the file cache (system DLLs, the GPU driver and Windows' own caches stay warm: there is
 *   no flushing those without administrator rights); cold runs stop at the first frame.
 * - Control: "rust-control" is a copy of the Rust executable, measured as a version of its own.
 *   Old against old, every headline metric must come out 1.00 (|control / rust − 1| < CONTROL_TOLERANCE,
 *   default 0.005; idle CPU within 0.1 points and idle frames equal), or the run does not count.
 * - Idle machine: before starting, 5 s of the whole machine must stay under IDLE_MAX_PCT % busy
 *   (default 3) or the run refuses to start; FORCE=1 starts anyway and flags every output NOT IDLE.
 *   Each run also records the rest of the machine's CPU while it was measured; runs above
 *   OTHER_MAX_PCT (default 5) are flagged and counted.
 * - The pointer: the meter puts the real pointer on each input's point (Tarve hit-tests a click
 *   where the pointer is when it handles it), and other programs on the machine may move it.
 *   Before each round the pointer must rest POINTER_STILL_S (default 3), and the meter must be able
 *   to place it (with a program run as administrator in front, e.g. Task Manager, Windows drops the
 *   meter's input: every click and notch would be lost), or the round waits (up to POINTER_WAIT_S,
 *   default 600, then the run stops); an input during which the pointer left its point is
 *   disturbed: neither measured nor counted as lost.
 * - Lost or disturbed inputs: such a run is run again, up to RETRIES times (default 3); the
 *   repeats are counted and printed for each reason, and only the last attempt enters the
 *   statistics, so neither is ever averaged in. One still lost or disturbed after the limit makes
 *   the run INVALID. Every attempt, with the meter's record of those inputs (`diag`; DIAG=1 also
 *   records the first input that arrived), is in runs.jsonl.
 *
 * Env: RUNS, SCENES=counter,list,update,keyed,virtual, APPS=rust,tsx,go,egui,dioxus (the control
 * goes with rust), RENDERER=gpu|cpu (gpu: Tarve's default, D3D11; egui and Dioxus on wgpu, DX12.
 * cpu: Tarve's CPU renderer; egui and Dioxus have none), PROFILE=release|debug, SEED, FORCE=1,
 * SMOKE=1 (fewer runs allowed, no verdict: proves the scenes, not the numbers), SHOTS=0 (no
 * screenshots of the first round), OUT (default work/rust-native/<profile>-<renderer>).
 * Output: OUT/results.json (every metric: median, quartiles, min, max, n, ratio to Rust; sizes;
 * the control and idle verdicts), OUT/runs.jsonl (every run as the meter printed it), OUT/table.md
 * (the table, also printed), OUT/shots/ (BMP screenshots of the first round).
 */
import { appendFileSync, copyFileSync, mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { cpus, totalmem } from "node:os";
import { basename, dirname, join } from "node:path";
import { artifacts, build, root, type Artifact, type Profile, type VersionName } from "./build";

type Scene = "counter" | "list" | "update" | "keyed" | "virtual";
const SCENES: Scene[] = ["counter", "list", "update", "keyed", "virtual"];
const STARTUP: Scene[] = ["counter", "list"];

const smoke = process.env.SMOKE === "1";
const force = process.env.FORCE === "1";
const runs = Number(process.env.RUNS ?? 15);
if (!Number.isInteger(runs) || runs < 1) throw new Error(`RUNS is a whole number, not ${process.env.RUNS}`);
if (runs < 15 && !smoke) throw new Error(`RUNS=${runs}: the method takes at least 15 runs per version (SMOKE=1 for a smoke run)`);
const profile = (process.env.PROFILE ?? "release") as Profile;
const renderer = process.env.RENDERER ?? "gpu";
if (renderer !== "gpu" && renderer !== "cpu") throw new Error(`RENDERER is gpu or cpu, not ${renderer}`);
const scenes = (process.env.SCENES?.split(",") ?? SCENES) as Scene[];
for (const scene of scenes) if (!SCENES.includes(scene)) throw new Error(`unknown scene ${scene}`);
const seed = Number(process.env.SEED ?? (Date.now() % 2 ** 31));
const idleMax = Number(process.env.IDLE_MAX_PCT ?? 3);
const otherMax = Number(process.env.OTHER_MAX_PCT ?? 5);
const tolerance = Number(process.env.CONTROL_TOLERANCE ?? 0.005);
const out = process.env.OUT ?? join(root, "work/rust-native", `${profile}-${renderer}`);

interface Version {
  name: string;
  label: string;
  build: VersionName;
  env?: Record<string, string>;
  /** Scenes it has no equivalent of, and why. */
  missing?: Partial<Record<Scene, string>>;
  /** It keeps no frame count (idle frames not measured). */
  noFrames?: string;
  tarve: boolean;
}
const tarveEnv: Record<string, string> = renderer === "cpu" ? { TARVE_RENDERER: "cpu" } : {};
// The rivals' GPU path: wgpu on DX12 (the closest to Tarve's D3D11), the high-performance adapter
// (egui's own default; Dioxus's wgpu default has no preference).
const wgpuEnv = { WGPU_BACKEND: "dx12", WGPU_POWER_PREF: "high" };
const noCpu = (why: string) => Object.fromEntries(SCENES.map(scene => [scene, why])) as Record<Scene, string>;
const all: Version[] = [
  { name: "rust", label: "Tarve · Rust", build: "rust", env: tarveEnv, tarve: true },
  { name: "rust-control", label: "Tarve · Rust (control)", build: "rust", env: tarveEnv, tarve: true },
  { name: "tsx", label: "Tarve · TSX (Bun)", build: "tsx", env: tarveEnv, tarve: true },
  { name: "go", label: "Tarve · Go", build: "go", env: tarveEnv, tarve: true },
  {
    name: "egui", label: "egui", build: "egui", env: wgpuEnv, tarve: false,
    missing: renderer === "cpu" ? noCpu("egui has no CPU renderer") : undefined,
  },
  {
    name: "dioxus", label: "Dioxus Native", build: "dioxus", env: wgpuEnv, tarve: false,
    noFrames: "Dioxus Native gives no hook into its frames",
    missing: renderer === "cpu" ? noCpu("Dioxus Native has no CPU renderer") : {
      virtual: "Dioxus Native has no virtual list",
      // Its reverse already draws the list wrong, then it panics (blitz-dom 0.2.4 mutator.rs:411,
      // `insert_nodes_before`: the anchor has no parent). DIOXUS_KEYED=1 runs it anyway.
      ...(process.env.DIOXUS_KEYED === "1" ? {} : { keyed: "Dioxus Native 0.7.10 panics reordering a keyed list (blitz-dom 0.2.4)" }),
    },
  },
];
const apps = process.env.APPS?.split(",");
const versions = all.filter(version => !apps || apps.includes(version.build));
const supports = (version: Version, scene: Scene) => !version.missing?.[scene];

// ---- builds -------------------------------------------------------------------------------------
const needed = [...new Set(versions.filter(version => scenes.some(scene => supports(version, scene))).map(version => version.build))];
build(profile, ["harness", ...needed], process.env.BUILD !== "1");
const built = artifacts(profile);
const harness = built.harness;
const control = join(root, "work/rust-native", profile, "rust-control", basename(built.rust.exe));
mkdirSync(dirname(control), { recursive: true });
copyFileSync(built.rust.exe, control);
const artifactOf = (version: Version): Artifact => (version.name === "rust-control" ? { exe: control, ship: [control] } : built[version.build]);

// ---- sizes --------------------------------------------------------------------------------------
const mb = (bytes: number) => Math.round(bytes / 1048576 * 10) / 10;
const sizeOf = (path: string): number => (statSync(path).isDirectory() ? readdirSync(path).reduce((sum, entry) => sum + sizeOf(join(path, entry)), 0) : statSync(path).size);
mkdirSync(join(out, "zip"), { recursive: true });
function zipped(name: string, ship: string[]): number {
  const zip = join(out, "zip", `${name}.zip`);
  rmSync(zip, { force: true });
  const r = Bun.spawnSync(["tar", "-a", "-c", "-f", zip, ...ship.flatMap(path => ["-C", dirname(path), basename(path)])]);
  if (r.exitCode !== 0) throw new Error(r.stderr.toString());
  return statSync(zip).size;
}
const sizes: Record<string, { diskMb: number | null; zipMb: number | null; files: string[] }> = {};
for (const version of versions) {
  const { ship } = artifactOf(version);
  sizes[version.name] = ship.length
    ? { diskMb: mb(ship.reduce((sum, path) => sum + sizeOf(path), 0)), zipMb: mb(zipped(version.name, ship)), files: ship.map(path => basename(path)) }
    : { diskMb: null, zipMb: null, files: [] };
}

// ---- machine ------------------------------------------------------------------------------------
/** Longest one meter run may take (METER_TIMEOUT_S, default 900 s: a debug egui keyed run takes minutes). */
const meterTimeout = Number(process.env.METER_TIMEOUT_S ?? 900) * 1000;

/**
 * One run of the meter; `env` adds variables, an undefined one is removed. Past the timeout the
 * meter and the app it launched (its child) are ended together: never an app left open.
 */
async function meter(args: string[], env: Record<string, string | undefined> = {}): Promise<Record<string, any>> {
  const merged: Record<string, string | undefined> = { ...process.env };
  for (const [key, value] of Object.entries(env)) {
    if (value === undefined) delete merged[key];
    else merged[key] = value;
  }
  const child = Bun.spawn([harness, ...args], { env: merged, stdout: "pipe", stderr: "pipe" });
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    Bun.spawnSync(["taskkill", "/T", "/F", "/PID", String(child.pid)]);
  }, meterTimeout);
  const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  clearTimeout(timer);
  if (timedOut) return { error: `the meter took over ${meterTimeout / 1000} s; it and the app were ended` };
  const line = stdout.trim().split(/\r?\n/).pop() ?? "";
  try {
    return JSON.parse(line);
  } catch {
    return { error: line || stderr.slice(-400) || `meter exited with ${code}` };
  }
}
const toolVersion = (command: string[]) => {
  try {
    return Bun.spawnSync(command, { stdout: "pipe", stderr: "pipe" }).stdout.toString().trim().split(/\r?\n/)[0] ?? null;
  } catch {
    return null;
  }
};
const idle = await meter(["idle", "5000"]);
const notIdle = !(typeof idle.machineBusyPct === "number" && idle.machineBusyPct <= idleMax);
if (notIdle) {
  console.error(`The machine is not idle: ${idle.machineBusyPct ?? "?"}% busy over 5 s (limit ${idleMax}%). Busiest: ${(idle.top ?? []).map((p: any) => `${p.name} ${p.pct}%`).join(", ")}`);
  if (!force) {
    console.error("Refusing to start (FORCE=1 starts anyway and flags every output NOT IDLE).");
    process.exit(3);
  }
  console.error("FORCE=1: starting anyway; every output is flagged NOT IDLE.");
}

// ---- the plan -----------------------------------------------------------------------------------
let state = seed >>> 0;
const random = () => {
  state = (state + 0x6d2b79f5) >>> 0;
  let t = state;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};
const shuffle = <T>(items: T[]): T[] => {
  const copy = [...items];
  for (let i = copy.length - 1; i > 0; i--) {
    const j = Math.floor(random() * (i + 1));
    [copy[i], copy[j]] = [copy[j]!, copy[i]!];
  }
  return copy;
};
interface Job { version: Version; scene: Scene; cold: boolean }
const coldSupported = (version: Version) => artifactOf(version).ship.length > 0;

/** Inputs whose change never reached the screen (update 3 s, keyed 5 s, virtual 1 s), over all runs. */
const LOST: [string, string, Scene][] = [
  ["update.ms.misses", "Update: lost clicks (all runs)", "update"],
  ["keyed.replace.ms.misses", "Keyed replace: lost clicks (all runs)", "keyed"],
  ["keyed.reverse.ms.misses", "Keyed reverse: lost clicks (all runs)", "keyed"],
  ["keyed.append.ms.misses", "Keyed append: lost clicks (all runs)", "keyed"],
  ["scroll.startMs.misses", "Virtual 100k: lost notches (all runs)", "virtual"],
];
const get = (row: Record<string, any>, path: string) => path.split(".").reduce<any>((value, key) => value?.[key], row);
const lostIn = (row: Record<string, any>) => LOST.reduce((n, [key]) => n + (Number(get(row, key)) || 0), 0);
/** Inputs during which something else moved the pointer off their point (neither measured nor lost). */
const disturbedIn = (row: Record<string, any>) => Number(row.disturbed) || 0;
/** A run that lost inputs, or whose inputs were disturbed, is run again, up to RETRIES times (default 3); the repeats are counted. */
const retries = Number(process.env.RETRIES ?? 3);
if (!Number.isInteger(retries) || retries < 0) throw new Error(`RETRIES is a whole number, not ${process.env.RETRIES}`);
const repeats: { version: string; scene: Scene; round: number; attempt: number; lost: number; disturbed: number }[] = [];
const repeatedFor = (reason: "lost" | "disturbed") => repeats.filter(r => r[reason] > 0);
const inputsOf = (list: typeof repeats, reason: "lost" | "disturbed") => list.reduce((n, r) => n + r[reason], 0);
/** Before each round the pointer must stay still for POINTER_STILL_S (default 3): other sessions move the real pointer. */
const pointerStill = Number(process.env.POINTER_STILL_S ?? 3);
/** How long a round waits for that (POINTER_WAIT_S, default 600) before the run stops. */
const pointerWait = Number(process.env.POINTER_WAIT_S ?? 600);
const pointerHolds: { round: number; checks: number; waitedS: number }[] = [];

mkdirSync(join(out, "shots"), { recursive: true });
const jsonl = join(out, "runs.jsonl");
rmSync(jsonl, { force: true });
const results: Record<string, any>[] = [];
const started = new Date();
console.log(`bench/rust-native: ${profile}, renderer ${renderer}, ${runs} rounds, seed ${seed}, machine ${idle.machineBusyPct}% busy${notIdle ? " (NOT IDLE)" : ""}${smoke ? ", SMOKE RUN" : ""}`);

async function launch(job: Job, round: number, discard = false, attempt = 0): Promise<void> {
  const artifact = artifactOf(job.version);
  let exe = artifact.exe;
  let coldDir: string | undefined;
  if (job.cold) {
    coldDir = join(root, "work/rust-native/cold", `${job.version.name}-${round}-${Date.now()}`);
    mkdirSync(coldDir, { recursive: true });
    const byFolder = new Map<string, string[]>();
    for (const file of artifact.ship) byFolder.set(dirname(file), [...(byFolder.get(dirname(file)) ?? []), basename(file)]);
    for (const [folder, files] of byFolder) {
      const r = Bun.spawnSync(["robocopy", folder, coldDir, ...files, "/J", "/NJH", "/NJS", "/NFL", "/NDL", "/NP"]);
      if (r.exitCode >= 8) throw new Error(`robocopy failed (${r.exitCode}): ${r.stdout.toString()}`);
    }
    exe = join(coldDir, basename(artifact.exe));
  }
  const shot = round === 0 && !job.cold && !discard && process.env.SHOTS !== "0" ? join(out, "shots", `${job.version.name}-${job.scene}`) : undefined;
  const env: Record<string, string | undefined> = { ...artifact.env, ...job.version.env, SHOT: shot, FIRST_FRAME: job.cold || discard ? "1" : undefined, FRAMES: job.version.noFrames ? "0" : undefined };
  const result = await meter([job.scene, exe, ...(artifact.args ?? [])], env);
  if (result.scroll?.drawn === false) result.error = "the rows at the scrolled offset were never drawn (10 s)";
  if (coldDir) rmSync(coldDir, { recursive: true, force: true });
  if (discard) {
    if (result.error) throw new Error(`${job.version.name} did not start: ${result.error}`);
    return;
  }
  const row: Record<string, any> = { version: job.version.name, scene: job.scene, cold: job.cold, round, attempt, at: new Date().toISOString(), busy: (result.otherBusyPct ?? 0) > otherMax || (result.keyed?.extraFlips ?? 0) > 0 || result.idle?.userInput === true || result.userInput === true
    || (result.update?.coveredClicks ?? 0) > 0 || (result.keyed?.coveredClicks ?? 0) > 0, ...result };
  const lostInputs = lostIn(row);
  const disturbed = disturbedIn(row);
  if ((lostInputs || disturbed) && attempt < retries) {
    // Repeated, never averaged: the attempt stays in runs.jsonl only.
    row.repeated = true;
    repeats.push({ version: row.version, scene: row.scene, round, attempt, lost: lostInputs, disturbed });
    appendFileSync(jsonl, JSON.stringify(row) + "\n");
    const why = [lostInputs ? `${lostInputs} inputs never reached the screen` : "", disturbed ? `${disturbed} inputs disturbed (something else moved the pointer)` : ""].filter(Boolean).join(", ");
    console.log(`[${round + 1}/${runs}] ${job.version.name} ${job.scene}: ${why}; repeating (${attempt + 1} of ${retries})`);
    await Bun.sleep(1500);
    return launch(job, round, discard, attempt + 1);
  }
  results.push(row);
  appendFileSync(jsonl, JSON.stringify(row) + "\n");
  const brief = row.error ? `ERROR ${row.error}` : `first frame ${row.firstFrameMs} ms${row.memory ? `, private ${row.memory.privateMb} MB` : ""}${row.busy ? `, machine busy ${row.otherBusyPct}%` : ""}${attempt ? `, after ${attempt} repeats` : ""}${lostInputs ? `, ${lostInputs} inputs lost` : ""}${disturbed ? `, ${disturbed} inputs disturbed` : ""}`;
  console.log(`[${round + 1}/${runs}] ${job.version.name} ${job.scene}${job.cold ? " (cold)" : ""}: ${brief}`);
}

/**
 * Holds the round back until the meter can place the pointer (no window of a program with higher
 * rights in front, which makes Windows drop its input) and the pointer stays still for
 * POINTER_STILL_S; past POINTER_WAIT_S the run stops.
 */
async function pointerAtRest(round: number): Promise<void> {
  const since = Date.now();
  for (let checks = 1; ; checks++) {
    const sample = await meter(["pointer", String(pointerStill * 1000)]);
    if (sample.error) throw new Error(`pointer check failed: ${sample.error}`);
    if (sample.movable && !sample.moved) {
      if (checks > 1) pointerHolds.push({ round, checks, waitedS: Math.round((Date.now() - since) / 1000) });
      return;
    }
    const why = !sample.movable
      ? `Windows drops the meter's input (SetCursorPos error ${sample.setCursorPos?.lastError}; in front: ${sample.foreground?.exe ?? "?"}, likely a program run as administrator)`
      : `the pointer moves by itself (${sample.moves} moves in ${pointerStill} s${sample.userInput ? ", with input to the session" : ""})`;
    console.log(`[${round + 1}/${runs}] ${why}; the round waits`);
    if (Date.now() - since > pointerWait * 1000) {
      console.error(`For ${pointerWait} s: ${why}. Stopping.`);
      process.exit(4);
    }
    await Bun.sleep(2000);
  }
}

for (const version of versions.filter(v => supports(v, "counter"))) await launch({ version, scene: "counter", cold: false }, -1, true);
for (let round = 0; round < runs; round++) {
  await pointerAtRest(round);
  const jobs: Job[] = [];
  for (const version of versions) {
    for (const scene of scenes) {
      if (!supports(version, scene)) continue;
      jobs.push({ version, scene, cold: false });
      if (STARTUP.includes(scene) && coldSupported(version)) jobs.push({ version, scene, cold: true });
    }
  }
  for (const job of shuffle(jobs)) {
    await launch(job, round);
    await Bun.sleep(1500);
  }
}

// ---- statistics ---------------------------------------------------------------------------------
/** `sum`: the total over the runs instead of their median. */
interface Metric { key: string; label: string; scenes: Scene[]; cold?: boolean; headline?: boolean; absolute?: number; sum?: boolean }
const METRICS: Metric[] = [
  { key: "firstFrameMs", label: "First frame, warm (ms)", scenes: SCENES, headline: true },
  { key: "firstFrameMs", label: "First frame, cold (ms)", scenes: STARTUP, cold: true, headline: true },
  { key: "memory.privateMb", label: "Private memory (MB)", scenes: SCENES, headline: true },
  { key: "memory.privateWsMb", label: "Private working set (MB)", scenes: SCENES },
  { key: "idle.cpuPct", label: "Idle CPU, 10 s (% of a core)", scenes: STARTUP, headline: true, absolute: 0.1 },
  { key: "idle.frames", label: "Idle frames, 10 s", scenes: STARTUP, headline: true, absolute: 0 },
  { key: "update.ms.p50", label: "Update: click → pixels, median (ms)", scenes: ["update"], headline: true },
  { key: "update.ms.p95", label: "Update: click → pixels, p95 (ms)", scenes: ["update"] },
  { key: "update.mcycles.mean", label: "Update: CPU per update (Mcycles)", scenes: ["update"], headline: true },
  { key: "update.cpuMs", label: "Update: CPU per update (ms, tick resolution)", scenes: ["update"] },
  ...(["replace", "reverse", "append"] as const).flatMap(op => [
    { key: `keyed.${op}.ms.p50`, label: `Keyed ${op}: click → pixels, median (ms)`, scenes: ["keyed"] as Scene[], headline: true },
    { key: `keyed.${op}.mcycles.mean`, label: `Keyed ${op}: CPU (Mcycles)`, scenes: ["keyed"] as Scene[], headline: true },
  ]),
  { key: "scroll.startMs.p50", label: "Virtual 100k: notch → pixels, median (ms)", scenes: ["virtual"], headline: true },
  { key: "scroll.streamCpuPct", label: "Virtual 100k: CPU while scrolling (% of a core)", scenes: ["virtual"], headline: true },
  { key: "scroll.streamMcycles", label: "Virtual 100k: CPU for 120 notches (Mcycles)", scenes: ["virtual"] },
  { key: "closeMs", label: "Close: WM_CLOSE → process gone (ms)", scenes: SCENES },
  ...LOST.map(([key, label, scene]) => ({ key, label, scenes: [scene], sum: true })),
];
const quantile = (sorted: number[], q: number) => {
  const at = (sorted.length - 1) * q;
  const low = Math.floor(at);
  return sorted[low]! + (sorted[Math.ceil(at)]! - sorted[low]!) * (at - low);
};
const round2 = (value: number) => Math.round(value * 100) / 100;
interface Cell { median: number; p25: number; p75: number; min: number; max: number; n: number; busyRuns: number; errors: number; ratio?: number }
function cell(version: Version, scene: Scene, metric: Metric): Cell | string {
  if (!supports(version, scene)) return `n/a: ${version.missing![scene]}`;
  if (metric.cold && !coldSupported(version)) return "n/a: runs from source (debug)";
  if (metric.key === "idle.frames" && version.noFrames) return `n/a: ${version.noFrames}`;
  const rows = results.filter(row => row.version === version.name && row.scene === scene && row.cold === !!metric.cold);
  const values = rows.filter(row => !row.error).map(row => get(row, metric.key)).filter((v): v is number => typeof v === "number" && Number.isFinite(v)).sort((a, b) => a - b);
  if (!values.length) return rows.some(row => row.error) ? `error: ${rows.find(row => row.error)!.error}` : "—";
  if (metric.sum) {
    const total = values.reduce((a, b) => a + b, 0);
    return { median: total, p25: total, p75: total, min: values[0]!, max: values[values.length - 1]!, n: values.length, busyRuns: rows.filter(row => row.busy).length, errors: rows.filter(row => row.error).length };
  }
  return {
    median: round2(quantile(values, 0.5)), p25: round2(quantile(values, 0.25)), p75: round2(quantile(values, 0.75)),
    min: values[0]!, max: values[values.length - 1]!, n: values.length, busyRuns: rows.filter(row => row.busy).length, errors: rows.filter(row => row.error).length,
  };
}
const table: { metric: Metric; scene: Scene; cells: Record<string, Cell | string> }[] = [];
for (const scene of scenes) {
  for (const metric of METRICS.filter(m => m.scenes.includes(scene))) {
    const cells = Object.fromEntries(versions.map(version => [version.name, cell(version, scene, metric)]));
    const base = cells.rust;
    if (base && typeof base === "object") {
      for (const value of Object.values(cells)) if (typeof value === "object" && base.median !== 0) value.ratio = round2(value.median / base.median);
    }
    table.push({ metric, scene, cells });
  }
}

// ---- control ------------------------------------------------------------------------------------
const controlChecks = table
  .filter(row => row.metric.headline && typeof row.cells.rust === "object" && typeof row.cells["rust-control"] === "object")
  .map(row => {
    const a = row.cells.rust as Cell, b = row.cells["rust-control"] as Cell;
    const ratio = a.median === 0 ? (b.median === 0 ? 1 : Infinity) : b.median / a.median;
    const pass = row.metric.absolute !== undefined ? Math.abs(b.median - a.median) <= row.metric.absolute : Math.abs(ratio - 1) < tolerance;
    return { scene: row.scene, metric: row.metric.label, rust: a.median, control: b.median, ratio: round2(ratio), pass };
  });
const controlEvaluated = !smoke && versions.some(v => v.name === "rust-control") && controlChecks.length > 0;
const controlPass = controlEvaluated && controlChecks.every(check => check.pass);
const errors = results.filter(row => row.error).length;
const lost = results.reduce((sum, row) => sum + lostIn(row), 0);
const disturbedLeft = results.reduce((sum, row) => sum + disturbedIn(row), 0);
const busyRuns = results.filter(row => row.busy).length;
const sameWindow = scenes.every(scene => new Set(results.filter(row => row.scene === scene && Array.isArray(row.client)).map(row => row.client.join("x"))).size <= 1);
const verdict = smoke ? "SMOKE RUN: proves the scenes run, no conclusions" : notIdle ? "NOT IDLE: the machine was busy at the start; the run does not count"
  : !controlPass ? "INVALID: the control (Rust against a copy of itself) did not come out 1.00; the run does not count"
  : errors ? `INVALID: ${errors} runs failed`
  : lost ? `INVALID: ${lost} inputs never reached the screen (see the lost rows)`
  : disturbedLeft ? `INVALID: ${disturbedLeft} inputs were still disturbed after ${retries} repeats (something else moved the pointer)`
  : !sameWindow ? "INVALID: the versions' windows differ in size" : "VALID";

// ---- output -------------------------------------------------------------------------------------
const show = (value: Cell | string | undefined) => {
  if (value === undefined) return "";
  if (typeof value === "string") return value;
  const spread = value.p25 === value.p75 ? "" : ` (${value.p25}–${value.p75})`;
  const ratio = value.ratio !== undefined ? ` ${value.ratio.toFixed(2)}×` : "";
  return `${value.median}${spread}${ratio}${value.busyRuns ? ` !${value.busyRuns}` : ""}`;
};
const lines = [
  `# bench/rust-native — ${verdict}`,
  "",
  `${started.toISOString()} · ${profile} builds · renderer ${renderer} · ${runs} rounds · seed ${seed} · machine ${idle.machineBusyPct}% busy at start${notIdle ? " **(NOT IDLE)**" : ""} · ${busyRuns} runs with the rest of the machine over ${otherMax}%${sameWindow ? "" : " · **window sizes differ between versions**"}`,
  `Repeated runs (limit ${retries} per run): ${repeatedFor("disturbed").length} because something else moved the pointer during an input (${inputsOf(repeats, "disturbed")} inputs), ${repeatedFor("lost").length} because inputs never reached the screen (${inputsOf(repeats, "lost")} inputs). Rounds held back until the pointer rested ${pointerStill} s: ${pointerHolds.length} (${pointerHolds.reduce((n, h) => n + h.waitedS, 0)} s).`,
  "",
  "Median (25th–75th percentile) and ratio to Tarve · Rust; lower is better everywhere. `!n`: n runs measured while the rest of the machine was over the limit, or that saw input from elsewhere (idle, update, keyed: mouse or keyboard used; another window under a click's point; keyed: a marker flipped twice).",
  "",
  `| Scene | Metric | ${versions.map(v => v.label).join(" | ")} |`,
  `| --- | --- | ${versions.map(() => "---:").join(" | ")} |`,
  `| all | Disk (MB) | ${versions.map(v => sizes[v.name]!.diskMb ?? "n/a").join(" | ")} |`,
  `| all | Zipped (MB) | ${versions.map(v => sizes[v.name]!.zipMb ?? "n/a").join(" | ")} |`,
  ...table.map(row => `| ${row.scene} | ${row.metric.label} | ${versions.map(v => show(row.cells[v.name])).join(" | ")} |`),
  "",
  controlEvaluated
    ? `Control: ${controlPass ? "PASS" : "FAIL"} — ${controlChecks.map(c => `${c.scene} ${c.metric} ${c.ratio.toFixed(2)}${c.pass ? "" : " ✗"}`).join("; ")}`
    : `Control: not evaluated${smoke ? " (smoke run)" : ""}.`,
];
const text = lines.join("\n");
writeFileSync(join(out, "table.md"), text + "\n");
writeFileSync(join(out, "results.json"), JSON.stringify({
  verdict, started: started.toISOString(), finished: new Date().toISOString(), profile, renderer, runs, seed, smoke,
  idle: { ...idle, limitPct: idleMax, notIdle, forced: force }, otherMaxPct: otherMax, busyRuns, errors, lostInputs: lost, disturbedInputs: disturbedLeft,
  repeated: {
    limit: retries, runs: repeats.length,
    disturbed: { runs: repeatedFor("disturbed").length, inputs: inputsOf(repeats, "disturbed") },
    lost: { runs: repeatedFor("lost").length, inputs: inputsOf(repeats, "lost") },
    list: repeats,
  },
  pointer: { stillS: pointerStill, waitS: pointerWait, roundsHeld: pointerHolds },
  sameWindow,
  control: { evaluated: controlEvaluated, pass: controlPass, tolerance, checks: controlChecks },
  machine: { cpu: cpus()[0]?.model, threads: cpus().length, memoryGb: Math.round(totalmem() / 2 ** 30), os: process.platform },
  tools: { bun: Bun.version, go: toolVersion(["go", "version"]), rustc: toolVersion(["rustc", "--version"]) },
  versions: versions.map(v => ({ name: v.name, label: v.label, env: v.env, missing: v.missing, noFrames: v.noFrames, artifact: artifactOf(v), size: sizes[v.name] })),
  table: table.map(row => ({ scene: row.scene, metric: row.metric.key, label: row.metric.label, cold: !!row.metric.cold, headline: !!row.metric.headline, cells: row.cells })),
}, null, 2));
console.log("\n" + text + `\n\n${join(out, "results.json")}`);
process.exit(verdict === "VALID" || smoke ? 0 : notIdle ? 3 : controlEvaluated && !controlPass ? 2 : 1);
