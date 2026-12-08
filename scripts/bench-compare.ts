/**
 * Compares compiled benchmark executables (built from examples/bench/bench.tsx)
 * scene by scene: first frame, memory, threads, idle/busy/minimized CPU, frames.
 *
 *   (cd examples && bun run tarve build bench/bench.tsx --outfile ../work/bench-head.exe)
 *   (cd examples && bun run tarve build bench/bench.tsx --runtime txiki --outfile ../work/bench-txiki.exe)
 *   bun run bench:compare work/bench-old.exe work/bench-head.exe
 *
 * SCENES=fixed,updates,components limits the scenes; RENDERERS=cpu,auto the renderers;
 * CELLS=fixed:cpu,components:auto measures just those scene:renderer pairs instead;
 * RUNS sets the runs per cell (default 3, the median is reported); MINIMIZED=0 skips the
 * minimized phase; FIRST_FRAME=1 ends each run at its first frame (startup only, no process
 * numbers), a run in about a second instead of about thirty. Process numbers are sampled by Windows at the app's `@mark` lines, so
 * Bun, Node.js and txiki.js builds are measured the same way. JSON=path writes the rows.
 * SCENES=boxes,text,list runs the stress scenes (see examples/bench/bench.tsx); SCENES=images
 * first draws its pictures into work/bench-images (IMAGES, IMAGE_COUNT); SCENES=remote serves them
 * over local HTTP, uncacheable, and counts the requests per run (`requests`). Runs alternate
 * between the executables.
 *
 * Every run is appended to HISTORY (default work/bench-history.jsonl; HISTORY=0 skips it),
 * named by LABEL="what changed", and each row is compared with the previous and the best
 * run of the same executable name, scene and renderer: "Δ last" and "Δ best" per metric,
 * lower is better, changes within ±5% shown as "≈". Keep a change when the numbers climb.
 */
import { existsSync } from "node:fs";
import { appendFile, mkdir } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";

const exes = process.argv.slice(2);
if (exes.length === 0) throw new Error("usage: bun run bench:compare <bench.exe> [<bench.exe> …]");
const cells = process.env.CELLS
  ? process.env.CELLS.split(",").map(cell => {
    const [scene, renderer, ...rest] = cell.split(":");
    if (!scene || !renderer || rest.length) throw new Error(`CELLS takes scene:renderer pairs, not ${cell}`);
    return { scene, renderer };
  })
  : (process.env.SCENES ?? "empty,fixed,components").split(",").flatMap(scene => (process.env.RENDERERS ?? "cpu,auto").split(",").map(renderer => ({ scene, renderer })));
const scenes = cells.map(cell => cell.scene);
const runs = Number(process.env.RUNS ?? 3);
const keys = ["firstFrameMs", "wsMb", "privateMb", "wsPeakMb", "threads", "handles", "idleCpuPct", "idleFrames", "busyCpuPct", "busyCpuMs", "busyMs", "busyFrames", "minWsMb", "minPrivateMb", "minThreads", "minCpuPct", "minFrames", "gpuMb", "minGpuMb", "requests", "imageDecodedMb", "imageEncodedMb", "presents"] as const;
/** [p50, p95, p99] milliseconds from app.stats() or per workload update. */
const phaseKeys = ["jsUpdateMs", "applyMs", "layoutMs", "paintMs", "presentMs", "frameMs", "newArrayMs", "mutateMs", "sortMs", "filterMs", "appendMs", "sparseMs", "markdownMs"] as const;
const median = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]!;
const mb = (bytes: number) => Math.round(bytes / 1048576);

/** One PowerShell for the whole run: a Get-Process per request in milliseconds, not a process start. */
const probe = Bun.spawn(["powershell", "-NoProfile", "-Command", [
  "$in = [Console]::In",
  "while (($line = $in.ReadLine()) -ne $null) {",
  "  $id = $line",
  "  $p = Get-Process -Id $id -ErrorAction SilentlyContinue; if ($p) { [Console]::Out.WriteLine(\"$($p.WorkingSet64) $($p.PrivateMemorySize64) $($p.Threads.Count) $($p.HandleCount) $($p.TotalProcessorTime.TotalMilliseconds) $($p.PeakWorkingSet64)\") } else { [Console]::Out.WriteLine('x') }",
  "  [Console]::Out.Flush()",
  "}",
].join("\n")], { stdin: "pipe", stdout: "pipe", stderr: "inherit" });
const probeLines = lines(probe.stdout);
let probeQueue = Promise.resolve();
function ask(request: string): Promise<string> {
  const answer = probeQueue.then(async () => {
    probe.stdin.write(request + "\n");
    probe.stdin.flush();
    return (await probeLines.next()).value ?? "x";
  });
  probeQueue = answer.then(() => undefined);
  return answer;
}
interface Snapshot { ws: number; priv: number; threads: number; handles: number; cpuMs: number; peak: number; at: number }
async function snapshot(pid: number): Promise<Snapshot | undefined> {
  const at = performance.now();
  const line = await ask(String(pid));
  if (line === "x") return undefined;
  const [ws, priv, threads, handles, cpuMs, peak] = line.split(" ").map(Number);
  return { ws: ws!, priv: priv!, threads: threads!, handles: handles!, cpuMs: cpuMs!, peak: peak!, at };
}
async function* lines(stream: ReadableStream<Uint8Array>): AsyncGenerator<string> {
  const decoder = new TextDecoder();
  let buffer = "";
  for await (const chunk of stream) {
    buffer += decoder.decode(chunk, { stream: true });
    let index: number;
    while ((index = buffer.indexOf("\n")) >= 0) {
      yield buffer.slice(0, index).replace(/\r$/, "");
      buffer = buffer.slice(index + 1);
    }
  }
  if (buffer) yield buffer;
}
const cpuPct = (from?: Snapshot, to?: Snapshot) => from && to ? +((to.cpuMs - from.cpuMs) / (to.at - from.at) * 100).toFixed(2) : NaN;

async function measure(exe: string, scene: string, renderer: string): Promise<Record<string, unknown> | undefined> {
  imageRequests = 0;
  const child = Bun.spawn([exe], { env: { ...process.env, SCENE: scene, R: renderer, IMAGES: imagesDir, IMAGE_COUNT: String(imageCount), IMAGE_BASE: imageServer && `http://127.0.0.1:${imageServer.port}` }, stdout: "pipe", stderr: "pipe" });
  const marks: Record<string, Snapshot | undefined> = {};
  let result: Record<string, unknown> | undefined;
  for await (const line of lines(child.stdout)) {
    const mark = /^@mark (\S+)/.exec(line)?.[1];
    if (mark) {
      marks[mark] = await snapshot(child.pid);
    } else if (line.startsWith("{")) result = JSON.parse(line);
  }
  const code = await child.exited;
  if (!result || code !== 0) {
    console.error(`${exe} ${scene} ${renderer}: exit code ${code}${result ? "" : ", no result"}: ${(await new Response(child.stderr).text()).slice(-400)}`);
    return undefined;
  }
  const idle = marks["idle-start"], min = marks["min-end"];
  const busyStart = marks["busy-start"], busyEnd = marks["busy-end"];
  Object.assign(result, {
    wsMb: idle && mb(idle.ws), privateMb: idle && mb(idle.priv), threads: idle?.threads, handles: idle?.handles,
    wsPeakMb: marks["busy-end"] && mb(marks["busy-end"].peak),
    idleCpuPct: cpuPct(idle, marks["idle-end"]),
    busyCpuPct: cpuPct(busyStart, busyEnd),
    busyCpuMs: busyStart && busyEnd && busyEnd.cpuMs - busyStart.cpuMs,
    minWsMb: min && mb(min.ws), minPrivateMb: min && mb(min.priv), minThreads: min?.threads,
    minCpuPct: cpuPct(marks["min-start"], min),
    requests: imageServer ? imageRequests : undefined,
  });
  return result;
}

/** The `images` scene's pictures: large JPEGs, and every eighth a PNG with transparency. */
function ensureImages(dir: string, count: number): void {
  if (existsSync(join(dir, `img-${String(count - 1).padStart(3, "0")}.${(count - 1) % 8 === 7 ? "png" : "jpg"}`))) return;
  const script = `
Add-Type -AssemblyName System.Drawing
$dir = '${dir.replaceAll("'", "''")}'
New-Item -ItemType Directory -Force $dir | Out-Null
$codec = [System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object MimeType -eq 'image/jpeg'
$params = New-Object System.Drawing.Imaging.EncoderParameters 1
$params.Param[0] = New-Object System.Drawing.Imaging.EncoderParameter ([System.Drawing.Imaging.Encoder]::Quality), 85L
for ($i = 0; $i -lt ${count}; $i++) {
  $png = $i % 8 -eq 7
  $w = if ($png) { 1200 } else { 2400 }; $h = if ($png) { 900 } else { 1600 }
  $bmp = New-Object System.Drawing.Bitmap $w, $h, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $r = New-Object System.Random $i
  if (-not $png) {
    $rect = New-Object System.Drawing.Rectangle 0, 0, $w, $h
    $a = [System.Drawing.Color]::FromArgb(255, $r.Next(256), $r.Next(256), $r.Next(256))
    $b = [System.Drawing.Color]::FromArgb(255, $r.Next(256), $r.Next(256), $r.Next(256))
    $g.FillRectangle((New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect, $a, $b, ($r.Next(360))), $rect)
  }
  for ($k = 0; $k -lt 80; $k++) {
    $brush = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::FromArgb($r.Next(80, 256), $r.Next(256), $r.Next(256), $r.Next(256)))
    $g.FillEllipse($brush, $r.Next(-200, $w), $r.Next(-200, $h), $r.Next(40, 600), $r.Next(40, 600))
    $brush.Dispose()
  }
  $g.Dispose()
  $name = Join-Path $dir ('img-{0:D3}.{1}' -f $i, $(if ($png) { 'png' } else { 'jpg' }))
  if ($png) { $bmp.Save($name, [System.Drawing.Imaging.ImageFormat]::Png) } else { $bmp.Save($name, $codec, $params) }
  $bmp.Dispose()
}`;
  const result = Bun.spawnSync(["powershell", "-NoProfile", "-Command", script], { stdout: "inherit", stderr: "inherit" });
  if (result.exitCode !== 0) throw new Error("generating the images scene's pictures failed");
}
const imagesDir = resolve(process.env.IMAGES ?? "work/bench-images");
const imageCount = Number(process.env.IMAGE_COUNT ?? 120);
if (scenes.includes("images") || scenes.includes("remote")) ensureImages(imagesDir, imageCount);
/** The `remote` scene's server: every response uncacheable, so each image the app wants is a request (`requests`). */
let imageRequests = 0;
const imageServer = scenes.includes("remote") ? Bun.serve({
  hostname: "127.0.0.1", port: 0,
  fetch(request) {
    imageRequests++;
    const name = new URL(request.url).pathname.slice(1);
    if (!/^img-\d{3}\.(jpg|png)$/.test(name)) return new Response(null, { status: 404 });
    return new Response(Bun.file(join(imagesDir, name)), { headers: { "Cache-Control": "no-store" } });
  },
}) : undefined;

// Alternating runs: load from other processes falls on every executable alike.
const rows: Record<string, unknown>[] = [];
for (const { scene, renderer } of cells) {
  const samplesByExe = new Map(exes.map(exe => [exe, [] as Record<string, number>[]]));
  for (let run = 0; run < runs; run++) for (const exe of exes) {
    const sample = await measure(exe, scene, renderer);
    if (sample) samplesByExe.get(exe)!.push(sample as Record<string, number>);
    await Bun.sleep(1500);
  }
  for (const exe of exes) {
    const samples = samplesByExe.get(exe)!;
    if (samples.length === 0) continue;
    const row: Record<string, unknown> = { exe: exe.split(/[\\/]/).pop(), scene, renderer };
    for (const key of keys) row[key] = median(samples.map(sample => Number(sample[key])));
    for (const key of phaseKeys) {
      const values = samples.map(sample => (sample as Record<string, unknown>)[key]).filter(Array.isArray) as number[][];
      if (values.length) row[key] = [0, 1, 2].map(index => median(values.map(value => value[index]!))).join("/");
    }
    rows.push(row);
    console.log(JSON.stringify(row));
  }
}
probe.stdin.end();
imageServer?.stop(true);
console.table(rows.map(row => Object.fromEntries(["exe", "scene", "renderer", ...keys].map(key => [key, row[key]]))));

/** Lower is better for every tracked metric; phase metrics compare their p50. */
const trackedKeys = ["firstFrameMs", "privateMb", "idleCpuPct", "busyCpuPct", "minCpuPct", "gpuMb", "jsUpdateMs", "layoutMs", "paintMs", "frameMs"] as const;
function metric(row: Record<string, unknown>, key: string): number | undefined {
  const value = row[key];
  const number = typeof value === "string" ? Number(value.split("/")[0]) : typeof value === "number" ? value : NaN;
  return Number.isFinite(number) ? number : undefined;
}
function delta(now: number | undefined, then: number | undefined): string {
  if (now === undefined || then === undefined) return "";
  if (then === 0) return now === 0 ? "≈" : "new";
  const percent = (now - then) / Math.abs(then) * 100;
  return Math.abs(percent) <= 5 ? "≈" : `${percent > 0 ? "+" : ""}${percent.toFixed(0)}%`;
}
async function recordHistory(current: Record<string, unknown>[], path: string, label: string): Promise<void> {
  const file = Bun.file(path);
  const past: Record<string, unknown>[] = (await file.exists() ? await file.text() : "").split("\n").filter(Boolean).map(line => JSON.parse(line));
  const id = (row: Record<string, unknown>) => `${row.exe}|${row.scene}|${row.renderer}`;
  const comparison = current.map(row => {
    const same = past.filter(entry => id(entry) === id(row));
    const last = same.at(-1);
    const out: Record<string, unknown> = { scene: row.scene, renderer: row.renderer, exe: row.exe };
    for (const key of trackedKeys) {
      const now = metric(row, key);
      if (now === undefined) continue;
      const values = same.map(entry => metric(entry, key)).filter((value): value is number => value !== undefined);
      out[key] = `${now} (last ${delta(now, last && metric(last, key)) || "-"}, best ${delta(now, values.length ? Math.min(...values) : undefined) || "-"})`;
    }
    return out;
  });
  if (past.length) console.table(comparison);
  const commit = Bun.spawnSync(["git", "rev-parse", "--short", "HEAD"]).stdout.toString().trim();
  const at = new Date().toISOString();
  const lines = current.map(row => JSON.stringify({ at, label, commit, ...row })).join("\n") + "\n";
  await mkdir(dirname(path), { recursive: true });
  await appendFile(path, lines);
  console.log(`history: ${current.length} row(s) → ${path}${label ? ` (${label})` : ""}`);
}

if (process.env.JSON) await Bun.write(process.env.JSON, JSON.stringify(rows, null, 2));
if (process.env.HISTORY !== "0") await recordHistory(rows, process.env.HISTORY ?? "work/bench-history.jsonl", process.env.LABEL ?? "");
