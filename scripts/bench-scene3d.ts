// What the new 3D APIs (<buffer>, <texture>, <compute>, material.shader, <model vertices/indices>)
// cost, on the fox example's fire (examples/fox): the same work measured before and after a change.
//
//   bun scripts/bench-scene3d.ts [--runs 5] [--only native|app|fixtures] [--configs fire-survey,fox,...]
//     [--fps 60] [--warmup 4] [--seconds 6] [--size 1160x720] [--profile release] [--library <dll>]
//     [--no-timestamps]
//
// Configurations: fire-survey and fire-run (the fox ablaze), fire-idle (the fire mounted, emitting
// nothing: fox.tsx's dying window, held), fox (not burning: none of the new APIs mounted) and plain
// (examples/scene-ui, a scene without them). Each is measured --runs times, runs interleaved:
//
// native: scene3d::bench::measure_scene (native/src/scene3d/bench.rs, cargo test --profile <profile>)
//   renders each scene as the example's own view compiles it, frame by frame (fixtures made here
//   from examples/fox/fox.tsx and examples/scene-ui/scene-ui.tsx through a stand-in createApp), at
//   --size device pixels and --fps, on a device made as the window's Vello makes it: CPU per frame
//   (the scene's sync and render on its thread; the process's CPU time on all threads), GPU per pass
//   (timestamp queries: each compute pass, the model's vertex writes, Bevy's render passes; off with
//   --no-timestamps), all its GPU work (Windows GPU engine time, sampled from outside at the measured
//   frames' start and end), GPU memory (the device's allocator report, the process's video memory)
//   and process memory. Each frame waits for the GPU before the next, outside the timed CPU work.
// app: the example itself on the release library (--library, default native/target/release, made by
//   `bun run build`), driven over TARVE_CONTROL: the native frame phases (`scene` is Scenes::sync),
//   presented frames, the process's CPU time and GPU engine time (Windows GPU performance counters)
//   per frame, process and video memory. Windows only.
//
// Results: work/bench-scene3d/results.json (every run) and the tables printed at the end, each cell
// the median over runs of a run's median (p50), with the runs' range.
import { plugin } from "bun";
import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { createServer, type Socket } from "node:net";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { hostBuildTarget, targetConfig } from "../packages/core/targets";

const root = resolve(import.meta.dir, "..");
const work = join(root, "work", "bench-scene3d");
const { values } = parseArgs({
  args: process.argv.slice(2),
  options: {
    runs: { type: "string", default: "5" },
    only: { type: "string" },
    configs: { type: "string" },
    fps: { type: "string", default: "60" },
    warmup: { type: "string", default: "4" },
    seconds: { type: "string", default: "6" },
    size: { type: "string", default: "1160x720" },
    profile: { type: "string", default: "release" },
    library: { type: "string" },
    "no-timestamps": { type: "boolean" },
  },
});
const runs = Number(values.runs);
const fps = Number(values.fps);
const warmup = Number(values.warmup);
const seconds = Number(values.seconds);
const size = values.size!.split("x").map(Number) as [number, number];
if (![runs, fps, warmup, seconds, ...size].every(value => Number.isFinite(value) && value > 0)) throw new Error("--runs, --fps, --warmup, --seconds and --size take positive numbers");

const CONFIGS = {
  "fire-survey": "the fox ablaze, Survey clip",
  "fire-run": "the fox ablaze, Run clip",
  "fire-idle": "the fire mounted, emitting nothing (fox.tsx's dying window, held)",
  fox: "the fox not burning: none of the new APIs mounted",
  plain: "examples/scene-ui: a scene without the new APIs",
} as const;
type Config = keyof typeof CONFIGS;
/** The fire's state cannot be held in the running app. */
const APP_CONFIGS: readonly Config[] = ["fire-survey", "fire-run", "fox", "plain"];
const configs = (values.configs ? values.configs.split(",") : Object.keys(CONFIGS)) as Config[];
for (const config of configs) if (!(config in CONFIGS)) throw new Error(`Unknown config ${config}: ${Object.keys(CONFIGS).join(", ")}`);
if (values.only !== undefined && !["native", "app", "fixtures"].includes(values.only)) throw new Error("--only takes native, app or fixtures");
const measureNative = values.only === undefined || values.only === "native";
const measureApp = (values.only === undefined || values.only === "app") && process.platform === "win32";

type Json = Record<string, any>;
const median = (list: number[]): number => {
  const sorted = list.filter(Number.isFinite).sort((a, b) => a - b);
  return sorted.length ? sorted[Math.ceil(sorted.length / 2) - 1]! : NaN;
};
const sleep = (ms: number) => new Promise(done => setTimeout(done, ms));

// ---- Fixtures: the examples' own views, compiled frame by frame ----

interface Capture { views: (() => unknown)[]; frames: ((now: number) => void)[] }
const capture: Capture = { views: [], frames: [] };
(globalThis as { __tarveBenchScene3d?: Capture }).__tarveBenchScene3d = capture;
const coreIndex = join(root, "packages/core/src/index.ts").replaceAll("\\", "/");
// The examples' `createApp` hands their view here and their animation frames to `step`.
plugin({
  name: "bench-scene3d",
  setup(build) {
    build.module("@tarve/core", () => ({
      loader: "ts",
      contents: `export * from ${JSON.stringify(coreIndex)};
export function createApp(view) {
  const capture = globalThis.__tarveBenchScene3d;
  capture.views.push(view);
  return { requestAnimationFrame(callback) { capture.frames.push(callback); return capture.frames.length; },
    cancelAnimationFrame() {}, update() {}, closed: new Promise(() => {}) };
}`,
    }));
  },
});
const { compileTree } = await import(join(root, "packages/core/src/reconciler.ts"));
const { jsx } = await import(join(root, "packages/core/src/jsx-runtime.ts"));
type Compiled = { nodes: Map<string, Json>; handlers: Map<string, Record<string, (...args: unknown[]) => unknown>> };

async function viewOf(example: string): Promise<() => unknown> {
  const before = capture.views.length;
  let failed: unknown;
  void import(join(root, "examples", example)).catch(error => { failed = error; });
  while (capture.views.length === before) {
    if (failed) throw failed;
    await sleep(1);
  }
  return capture.views[before]!;
}

/** A scene node as the native tree reads it: its entities' kind, scene3d and src, no handlers. */
function entity(node: Json, children = true): Json {
  const out: Json = { id: node.id, kind: node.kind, children: children ? node.children.map((child: Json) => entity(child)) : [] };
  if (node.scene3d !== undefined) out.scene3d = node.scene3d;
  if (node.src !== undefined) out.src = node.src;
  return out;
}

function flatten(node: Json, into = new Map<string, Json>()): Map<string, Json> {
  into.set(node.id, node);
  for (const child of node.children) flatten(child, into);
  return into;
}

/** The vertices, triangles and clips Tarve reads from a glTF binary (as native/src/scene3d/tests.rs `fox_sum`). */
function glbCounts(path: string): { vertices: number; triangles: number; clips: string[] } {
  const bytes = readFileSync(path);
  const length = bytes.readUInt32LE(12);
  const gltf = JSON.parse(bytes.subarray(20, 20 + length).toString("utf8"));
  const count = (index: number) => gltf.accessors[index].count as number;
  let vertices = 0, triangles = 0;
  for (const node of gltf.nodes) {
    if (node.mesh === undefined) continue;
    for (const primitive of gltf.meshes[node.mesh].primitives) {
      vertices += count(primitive.attributes.POSITION);
      if ((primitive.mode ?? 4) === 4) triangles += Math.floor((primitive.indices !== undefined ? count(primitive.indices) : count(primitive.attributes.POSITION)) / 3);
    }
  }
  return { vertices, triangles, clips: (gltf.animations ?? []).map((clip: Json, index: number) => clip.name ?? String(index)) };
}

class Recorder {
  private now = performance.now();
  constructor(private readonly view: () => unknown, private readonly scene: string) {}

  compile(): Compiled { return compileTree(jsx(this.view, {})); }

  sceneNode(): Json {
    const node = this.compile().nodes.get(this.scene);
    if (!node) throw new Error(`no <scene id="${this.scene}"> in the view`);
    return entity(node);
  }

  handler(id: string, name: string): (...args: unknown[]) => unknown {
    const handler = this.compile().handlers.get(id)?.[name];
    if (!handler) throw new Error(`no ${name} on ${id}`);
    return handler;
  }

  click(id: string): void {
    this.handler(id, "onClick")();
    this.now = Math.max(this.now, performance.now());
  }

  /** Runs the view's animation frames for `count` frames at --fps. */
  step(count: number): void {
    for (let frame = 0; frame < count; frame++) {
      this.now += 1000 / fps;
      for (const callback of capture.frames.splice(0)) callback(this.now);
    }
  }

  /** The scene now and the nodes the view changes in each of `count` frames after it. */
  record(count: number): { scene: Json; frames: Json[][] } {
    const scene = this.sceneNode();
    const ids = (node: Json) => [...flatten(node).keys()].join(" ");
    let previous = flatten(scene);
    const frames: Json[][] = [];
    for (let frame = 0; frame < count; frame++) {
      this.step(1);
      const next = this.sceneNode();
      if (ids(next) !== ids(scene)) throw new Error("the scene's entities changed while recording");
      const nodes = flatten(next);
      const changed: Json[] = [];
      for (const [id, node] of nodes) {
        const own = entity(node, false);
        if (JSON.stringify(own) !== JSON.stringify(entity(previous.get(id)!, false))) changed.push(own);
      }
      frames.push(changed);
      previous = nodes;
    }
    return { scene, frames };
  }
}

/** Writes each configuration's fixture: the scene as its view compiles it, and its frames' changes. */
async function makeFixtures(): Promise<Map<Config, string>> {
  mkdirSync(work, { recursive: true });
  const written = new Map<Config, string>();
  const write = (config: Config, recorded: { scene: Json; frames: Json[][] }, model?: { vertices: number; triangles: number }) => {
    if (!configs.includes(config)) return;
    const path = join(work, `${config}.json`);
    writeFileSync(path, JSON.stringify({ name: config, size, fps, warmup, seconds, ...recorded, ...(model ? { model } : {}) }));
    written.set(config, path);
  };
  const recordFrames = Math.round(2 * fps);
  if (configs.some(config => config !== "plain")) {
    const fox = new Recorder(await viewOf("fox/fox.tsx"), "viewport");
    const counts = glbCounts(join(root, "examples/assets/models/Fox.glb"));
    const model = { vertices: counts.vertices, triangles: counts.triangles };
    fox.handler("fox", "onSceneLoad")({ clips: counts.clips, vertices: counts.vertices, triangles: counts.triangles });
    write("fox", { scene: fox.sceneNode(), frames: [] }, model);
    fox.click("fire");
    fox.step(Math.round(warmup * fps));
    write("fire-survey", fox.record(recordFrames), model);
    // Put out: the fire stays mounted, emitting nothing, until its 3 s have passed.
    fox.click("fire");
    fox.step(Math.round(2.5 * fps));
    write("fire-idle", { scene: fox.sceneNode(), frames: [] }, model);
    fox.click("fire");
    fox.click("clip-item-Run");
    fox.step(Math.round(warmup * fps));
    write("fire-run", fox.record(recordFrames), model);
  }
  if (configs.includes("plain")) {
    const plain = new Recorder(await viewOf("scene-ui/scene-ui.tsx"), "preview");
    write("plain", { scene: plain.sceneNode(), frames: [] });
  }
  return written;
}

// ---- Native: scene3d::bench::measure_scene ----

function nativeEnv(): NodeJS.ProcessEnv {
  const env = { ...process.env };
  // As scripts/native.ts builds the release library: the test shares its dependencies' builds.
  if (process.platform === "win32" && values.profile !== "dev") env.RUSTFLAGS = `${env.RUSTFLAGS ?? ""} -Ctarget-feature=+crt-static`.trim();
  return env;
}

function nativeTest(): string {
  const built = spawnSync("cargo", ["test", "--locked", "--manifest-path", join(root, "native/Cargo.toml"), "-p", "tarve_native", "--profile", values.profile!, "--lib", "--no-run", "--message-format=json-render-diagnostics"],
    { cwd: root, env: nativeEnv(), encoding: "utf8", stdio: ["ignore", "pipe", "inherit"], maxBuffer: 1 << 28 });
  if (built.status !== 0) throw new Error("the native test did not build");
  for (const line of built.stdout.split("\n")) {
    if (!line.startsWith("{")) continue;
    const message = JSON.parse(line);
    if (message.reason === "compiler-artifact" && message.target?.name === "tarve_native" && message.profile?.test && message.executable) return message.executable;
  }
  throw new Error("cargo named no tarve_native test executable");
}

/** GPU engine time (ms, by engine type) and CPU time between two samples of a process. */
function engineTime(start: Sample, end: Sample): { cpuMs: number; gpuMs: number; byEngine: Record<string, number> } {
  const byEngine: Record<string, number> = {};
  for (const engine of end.engines) {
    const ms = (engine.running - (start.engines.find(other => other.name === engine.name)?.running ?? 0)) / 1e4;
    const type = engine.name.replace(/^.*engtype_/, "");
    if (ms > 0) byEngine[type] = (byEngine[type] ?? 0) + ms;
  }
  return { cpuMs: end.cpuMs - start.cpuMs, gpuMs: Object.values(byEngine).reduce((sum, ms) => sum + ms, 0), byEngine };
}

/** One run of measure_scene on `fixture`; on Windows its process is sampled from outside at the measured frames' start and end. */
async function runNative(executable: string, fixture: string): Promise<Json> {
  const outside = process.platform === "win32";
  const child = spawn(executable, ["scene3d::bench::measure_scene", "--exact", "--ignored", "--nocapture", "--test-threads=1"], {
    cwd: join(root, "native"), stdio: ["pipe", "pipe", "pipe"],
    env: { ...process.env, TARVE_SCENE3D_BENCH: fixture, ...(outside ? { TARVE_SCENE3D_BENCH_SYNC: "1" } : {}), ...(values["no-timestamps"] ? { TARVE_SCENE3D_TIMESTAMPS: "0" } : {}) },
  });
  const os = outside ? sampler(child.pid!) : undefined;
  let stdout = "", stderr = "", buffer = "", result: Json | undefined, start: Sample | undefined, end: Sample | undefined;
  child.stderr!.setEncoding("utf8").on("data", chunk => { stderr += chunk; });
  const lines: Promise<void>[] = [];
  child.stdout!.setEncoding("utf8").on("data", chunk => {
    stdout += chunk;
    buffer += chunk;
    let at;
    while ((at = buffer.indexOf("\n")) >= 0) {
      // The test harness writes `test <name> ... ` before the test's first line.
      const full = buffer.slice(0, at);
      const line = full.slice(Math.max(0, full.indexOf("SCENE3D_BENCH"))).trim();
      buffer = buffer.slice(at + 1);
      if (line === "SCENE3D_BENCH_START" || line === "SCENE3D_BENCH_END") {
        lines.push(os!.sample().then(sample => {
          if (line.endsWith("START")) start = sample; else end = sample;
          child.stdin!.write("\n");
        }));
      } else if (line.startsWith("SCENE3D_BENCH ")) {
        result = JSON.parse(line.slice("SCENE3D_BENCH ".length));
      }
    }
  });
  const status = await new Promise<number | null>(done => child.once("exit", done));
  await Promise.all(lines);
  os?.close();
  if (status !== 0 || !result) throw new Error(`measure_scene failed (${fixture}):\n${stdout}\n${stderr}`);
  if (start && end) {
    const time = engineTime(start, end);
    result.outside = { cpuPerFrame: time.cpuMs / result.frames, gpuPerFrame: time.gpuMs / result.frames, byEngine: Object.fromEntries(Object.entries(time.byEngine).map(([type, ms]) => [type, ms / result!.frames])) };
  }
  return result;
}

// ---- App: the example itself, over TARVE_CONTROL ----

const EXAMPLES: Record<string, { entry: string; scene: string; ready: (snapshot: Json) => boolean; clicks: string[] }> = {
  "fire-survey": { entry: "fox/fox.tsx", scene: "viewport", ready: snapshot => hasText(snapshot, " clips: "), clicks: ["Fire fox"] },
  "fire-run": { entry: "fox/fox.tsx", scene: "viewport", ready: snapshot => hasText(snapshot, " clips: "), clicks: ["Fire fox", "Run"] },
  fox: { entry: "fox/fox.tsx", scene: "viewport", ready: snapshot => hasText(snapshot, " clips: "), clicks: [] },
  plain: { entry: "scene-ui/scene-ui.tsx", scene: "preview", ready: snapshot => snapshot.frames > 0, clicks: [] },
};

const label = (node: Json): string => node.control?.label ?? node.text ?? "";
const hasText = (snapshot: Json, text: string) => snapshot.nodes.some((node: Json) => label(node).includes(text));

/** The node showing `text`, as `--tarve-script` clicks it: exact text first, the smallest box. */
function byText(snapshot: Json, text: string): Json {
  const visible = snapshot.nodes.filter((node: Json) => node.width > 0 && node.height > 0);
  const exact = visible.filter((node: Json) => label(node) === text);
  const found = (exact.length ? exact : visible.filter((node: Json) => label(node).includes(text)))
    .sort((a: Json, b: Json) => a.width * a.height - b.width * b.height)[0];
  if (!found) throw new Error(`no node shows ${JSON.stringify(text)}`);
  return found;
}

interface Sample { at: number; cpuMs: number; workingSet: number; private: number; engines: { name: string; running: number }[]; memory: { name: string; dedicated: number; shared: number }[] }

/** A PowerShell reading the process's CPU time and its GPU engines' running time (100 ns) when asked. */
function sampler(pid: number): { sample(): Promise<Sample>; close(): void } {
  const filter = `Name LIKE 'pid[_]${pid}[_]%'`;
  const script = `$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
while ($null -ne ($line = [Console]::In.ReadLine())) {
  $engines = @(Get-CimInstance -ClassName Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -Filter "${filter}")
  $memory = @(Get-CimInstance -ClassName Win32_PerfRawData_GPUPerformanceCounters_GPUProcessMemory -Filter "${filter}")
  $process = Get-Process -Id ${pid}
  [Console]::Out.WriteLine((@{ cpuMs = $process.TotalProcessorTime.TotalMilliseconds; workingSet = $process.WorkingSet64; private = $process.PrivateMemorySize64;
    engines = @($engines | ForEach-Object { @{ name = $_.Name; running = [double]$_.RunningTime } });
    memory = @($memory | ForEach-Object { @{ name = $_.Name; dedicated = [double]$_.DedicatedUsage; shared = [double]$_.SharedUsage } }) } | ConvertTo-Json -Compress -Depth 4))
}`;
  const shell = spawn("powershell", ["-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")], { stdio: ["pipe", "pipe", "inherit"] });
  shell.stdout!.setEncoding("utf8");
  let buffer = "";
  const waiting: ((line: string) => void)[] = [];
  shell.stdout!.on("data", chunk => {
    buffer += chunk;
    let end;
    while ((end = buffer.indexOf("\n")) >= 0) {
      const line = buffer.slice(0, end).trim();
      buffer = buffer.slice(end + 1);
      if (line) waiting.shift()?.(line);
    }
  });
  return {
    async sample() {
      const before = performance.now();
      const line = await new Promise<string>(done => { waiting.push(done); shell.stdin!.write("sample\n"); });
      return { at: (before + performance.now()) / 2, ...JSON.parse(line) };
    },
    close() { shell.stdin!.end(); },
  };
}

async function launch(entry: string, library: string): Promise<{ pid: number; call: (method: string, params?: Json) => Promise<any>; close: () => Promise<void> }> {
  const address = `\\\\.\\pipe\\tarve-bench-scene3d-${process.pid}-${Date.now()}`;
  const pending = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  let socket: Socket | undefined;
  let hello!: (message: Json) => void;
  const helloed = new Promise<Json>(done => { hello = done; });
  const server = createServer(connection => {
    socket = connection;
    connection.setEncoding("utf8");
    let buffer = "";
    connection.on("data", chunk => {
      buffer += chunk;
      let end;
      while ((end = buffer.indexOf("\n")) >= 0) {
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + 1);
        if (!line.trim()) continue;
        const message = JSON.parse(line);
        if (message.type === "hello") hello(message);
        const waiting = typeof message.id === "number" ? pending.get(message.id) : undefined;
        if (!waiting) continue;
        pending.delete(message.id);
        if (message.error) waiting.reject(new Error(message.error)); else waiting.resolve(message.result);
      }
    });
  });
  await new Promise<void>(done => server.listen(address, done));
  const child: ChildProcess = spawn(process.execPath, [entry], {
    cwd: join(root, "examples"), stdio: ["ignore", "inherit", "inherit"],
    env: { ...process.env, TARVE_NATIVE: library, TARVE_CONTROL: address, TARVE_CONTROL_TOKEN: "bench-scene3d" },
  });
  const exited = new Promise<void>(done => child.once("exit", () => done()));
  const timeout = setTimeout(() => child.kill(), 120_000);
  const { pid } = await Promise.race([helloed, exited.then(() => { throw new Error(`${entry} exited before it connected`); })]);
  let next = 1;
  const call = (method: string, params: Json = {}) => new Promise<any>((resolve, reject) => {
    const id = next++;
    pending.set(id, { resolve, reject });
    socket!.write(JSON.stringify({ id, method, params }) + "\n");
  });
  return {
    pid, call,
    async close() {
      await call("close").catch(() => {});
      await Promise.race([exited, sleep(10_000).then(() => { child.kill(); })]);
      clearTimeout(timeout);
      server.close();
    },
  };
}

async function runApp(config: Config, library: string): Promise<Json> {
  const example = EXAMPLES[config]!;
  const app = await launch(example.entry, library);
  try {
    const deadline = performance.now() + 60_000;
    let snapshot = await app.call("settle");
    while (!example.ready(snapshot)) {
      if (performance.now() > deadline) throw new Error(`${example.entry} never became ready`);
      await sleep(100);
      snapshot = await app.call("inspect");
    }
    for (const text of example.clicks) {
      const node = byText(snapshot, text);
      await app.call("input", { action: "move", x: node.x + node.width / 2, y: node.y + node.height / 2 });
      await app.call("input", { action: "down" });
      await app.call("input", { action: "up" });
      await sleep(200);
      snapshot = await app.call("inspect");
    }
    const os = sampler(app.pid);
    try {
      await os.sample();
      await sleep(warmup * 1000);
      await app.call("stats", { reset: true });
      const startFrames = (await app.call("inspect")).frames;
      const start = await os.sample();
      await sleep(seconds * 1000);
      const end = await os.sample();
      const last = await app.call("inspect");
      const stats = await app.call("stats");
      const frames = last.frames - startFrames;
      const wall = end.at - start.at;
      const time = engineTime(start, end);
      const scene = last.nodes.find((node: Json) => node.id === example.scene);
      return {
        name: config, runtime: "bun", renderer: last.renderer, fps: frames / (wall / 1000), frames,
        sceneSize: scene ? [Math.round(scene.width * last.scale), Math.round(scene.height * last.scale)] : null,
        phases: stats.native.phases, js: { update: stats.js?.update, render: stats.js?.render },
        cpu: { perFrame: time.cpuMs / frames, percentOfCore: time.cpuMs / wall * 100 },
        gpu: { perFrame: time.gpuMs / frames, percent: time.gpuMs / wall * 100, byEngine: Object.fromEntries(Object.entries(time.byEngine).map(([type, ms]) => [type, ms / frames])) },
        memory: {
          workingSetMb: end.workingSet / 1048576, privateMb: end.private / 1048576, gpuMb: stats.native.memory?.current?.gpuMb ?? null,
          dedicatedMb: end.memory.reduce((sum, item) => sum + item.dedicated, 0) / 1048576,
          sharedMb: end.memory.reduce((sum, item) => sum + item.shared, 0) / 1048576,
        },
      };
    } finally {
      os.close();
    }
  } finally {
    await app.close();
  }
}

// ---- Tables ----

function cell(list: number[], digits = 2): string {
  const finite = list.filter(Number.isFinite);
  if (!finite.length) return "-";
  const [low, high] = [Math.min(...finite), Math.max(...finite)];
  return `${median(finite).toFixed(digits)} (${low.toFixed(digits)}–${high.toFixed(digits)})`;
}

function table(title: string, columns: string[], rows: [string, (config: string) => number[], number?][]): string {
  const lines = [`### ${title}`, "", `| metric | ${columns.join(" | ")} |`, `| --- | ${columns.map(() => "---:").join(" | ")} |`];
  for (const [name, values, digits] of rows) lines.push(`| ${name} | ${columns.map(column => cell(values(column), digits)).join(" | ")} |`);
  return lines.join("\n");
}

/** A compute pass's name: its key, after the scene's path. */
const passName = (label: string) => label === "tarve-model-vertices" ? "model vertices (skinning)" : label.replace(/^.*\//, "");
const passGroup = (name: string) => name.replace(/\d+$/, "");

function nativeTables(results: Json[], columns: string[]): string {
  const of = (config: string) => results.filter(result => result.name === config);
  const pick = (path: (result: Json) => number | undefined) => (config: string) => of(config).map(result => path(result) ?? NaN);
  const p50 = (value: Json | undefined) => value?.p50 as number | undefined;
  const memory = (result: Json, key: string) => result.memory.after?.[key] - result.memory.before?.[key];
  const rows: [string, (config: string) => number[], number?][] = [
    ["CPU scene ms/frame (sync + render, its thread)", pick(result => p50(result.cpu.scene))],
    ["  sync", pick(result => p50(result.cpu.sync))],
    ["  render (Bevy update, compute submit, render graph)", pick(result => p50(result.cpu.render))],
    ["CPU process ms/frame (all threads)", pick(result => result.cpu.processPerFrame)],
    ["apply (tree patch of the view's changes)", pick(result => p50(result.cpu.apply)), 3],
    ["GPU engine busy ms/frame (process, perf counters)", pick(result => result.outside?.gpuPerFrame), 3],
    ["GPU ms/frame: compute passes + vertex writes (timestamps)", pick(result => p50(result.gpu.computeTotal)), 3],
    ["GPU ms/frame: Bevy render passes (timestamps)", pick(result => p50(result.gpu.bevyTotal)), 3],
  ];
  const groups = new Set<string>();
  for (const result of results) for (const label of Object.keys(result.gpu.compute)) groups.add(passGroup(passName(label)));
  for (const group of groups) {
    rows.push([`  GPU ${group}`, pick(result => {
      const labels = Object.keys(result.gpu.compute).filter(label => passGroup(passName(label)) === group);
      return labels.length ? labels.reduce((sum, label) => sum + result.gpu.compute[label].p50, 0) : undefined;
    }), 3]);
  }
  const spans = new Set<string>();
  for (const result of results) for (const path of Object.keys(result.gpu.bevy)) if (path.endsWith("/elapsed_gpu")) spans.add(path);
  for (const span of [...spans].sort()) rows.push([`  GPU ${span.slice("render/".length, -"/elapsed_gpu".length)}`, pick(result => p50(result.gpu.bevy[span])), 3]);
  const memoryRows: [string, (config: string) => number[], number?][] = [
    ["GPU allocator: allocated MB", pick(result => result.memory.allocator?.allocatedMb), 1],
    ["GPU allocator: reserved MB", pick(result => result.memory.allocator?.reservedMb), 1],
    ["video memory added MB (DXGI, process)", pick(result => result.memory.videoAfterMb - result.memory.videoBeforeMb), 1],
    ["working set added MB", pick(result => memory(result, "workingSetMb")), 1],
    ["private bytes added MB", pick(result => memory(result, "privateMb")), 1],
  ];
  return [table("Native: per frame (ms)", columns, rows), "", table("Native: memory", columns, memoryRows)].join("\n");
}

function appTables(results: Json[], columns: string[]): string {
  const of = (config: string) => results.filter(result => result.name === config);
  const pick = (path: (result: Json) => number | undefined) => (config: string) => of(config).map(result => path(result) ?? NaN);
  const rows: [string, (config: string) => number[], number?][] = [
    ["presented fps", pick(result => result.fps), 1],
    ["native scene phase p50 ms (Scenes::sync)", pick(result => result.phases?.scene?.p50)],
    ["native frame phase p50 ms (CPU before present)", pick(result => result.phases?.frame?.p50)],
    ["JS update p50 ms", pick(result => result.js?.update?.p50)],
    ["process CPU ms/frame (all threads)", pick(result => result.cpu.perFrame)],
    ["process CPU % of one core", pick(result => result.cpu.percentOfCore), 1],
    ["GPU engine busy ms/frame (process)", pick(result => result.gpu.perFrame)],
    ["GPU engine busy %", pick(result => result.gpu.percent), 1],
    ["working set MB", pick(result => result.memory.workingSetMb), 1],
    ["private bytes MB", pick(result => result.memory.privateMb), 1],
    ["video memory MB (DXGI, process)", pick(result => result.memory.gpuMb ?? undefined), 1],
    ["GPU dedicated MB (perf counters)", pick(result => result.memory.dedicatedMb), 1],
  ];
  return table("App: the example itself (release library)", columns, rows);
}

// ---- Run ----

const results: { native: Json[]; app: Json[]; environment: Json } = { native: [], app: [], environment: { configs: CONFIGS, runs, fps, warmup, seconds, size, profile: values.profile } };
if (values.only === "fixtures") {
  console.log([...(await makeFixtures()).values()].join("\n"));
  process.exit(0);
}
if (measureNative) {
  const written = await makeFixtures();
  const executable = nativeTest();
  results.environment.nativeTest = executable;
  for (let run = 0; run < runs; run++) {
    for (const config of configs) {
      const result = await runNative(executable, written.get(config)!);
      results.native.push({ run, ...result });
      console.error(`native ${config} run ${run + 1}/${runs}: scene ${result.cpu.scene?.p50} ms, GPU ${result.gpu.computeTotal?.p50 ?? "-"} + ${result.gpu.bevyTotal?.p50 ?? "-"} ms${result.errors.length ? `, errors ${JSON.stringify(result.errors)}` : ""}`);
    }
  }
}
if (measureApp) {
  const target = hostBuildTarget();
  const library = values.library ? resolve(values.library) : join(root, "native/target/release", targetConfig(target!).nativeName);
  if (!existsSync(library)) throw new Error(`No release library at ${library}: run bun run build (or pass --library).`);
  results.environment.library = { path: library, modified: statSync(library).mtime.toISOString() };
  for (let run = 0; run < runs; run++) {
    for (const config of configs.filter(config => APP_CONFIGS.includes(config))) {
      const result = await runApp(config, library);
      results.app.push({ run, ...result });
      console.error(`app ${config} run ${run + 1}/${runs}: ${result.fps.toFixed(1)} fps, scene p50 ${result.phases?.scene?.p50} ms, CPU ${result.cpu.perFrame.toFixed(2)} ms/frame, GPU ${result.gpu.perFrame.toFixed(2)} ms/frame`);
    }
  }
}
mkdirSync(work, { recursive: true });
writeFileSync(join(work, "results.json"), JSON.stringify(results, null, 2));
const adapter = results.native[0]?.adapter;
console.log(`\n## bench-scene3d (${new Date().toISOString()})\n`);
if (adapter) console.log(`Native: ${adapter.name} (${adapter.type}), ${adapter.backend}, driver ${adapter.driver} ${adapter.driverInfo}; ${size.join("x")} px at ${fps} fps, cargo profile ${values.profile}; timestamps ${JSON.stringify(results.native[0]!.timestamps)}.`);
if (results.app.length) console.log(`App: renderer ${results.app[0]!.renderer}, scene ${JSON.stringify(results.app[0]!.sceneSize)} px, library ${results.environment.library.path} (${results.environment.library.modified}).`);
console.log(`Runs: ${runs} per configuration; cells are the median of the runs' p50 (min–max over runs).\n`);
if (results.native.length) console.log(nativeTables(results.native, configs) + "\n");
if (results.app.length) console.log(appTables(results.app, configs.filter(config => APP_CONFIGS.includes(config))) + "\n");
console.log(`Every run: ${join(work, "results.json")}`);
