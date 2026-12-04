/**
 * Pull-request performance gate (.github/workflows/perf.yml): runs two executables built from
 * examples/bench/bench.tsx through scripts/bench-compare.ts on this machine and compares them.
 *
 *   bun scripts/bench-gate.ts work/bench-base.exe work/bench-head.exe
 *
 * One warm-up round, then up to ROUNDS rounds (default 9) of one run per executable and cell
 * (scene and renderer); within a round base and head alternate cell by cell and the order flips
 * every round, so drift on the machine hits both alike. A metric regresses when the PR median of
 * the ROUNDS rounds is worse than the base median by more than both its relative and its absolute
 * threshold (THRESHOLDS). A cell stops early once no values the remaining rounds could bring can
 * change any of its verdicts (settledVerdict), so it gets the verdicts all ROUNDS rounds would give;
 * the summary names the rounds each cell used. A run that exits non-zero or reports no numbers
 * (bench-compare drops it) is a lost run; a lost run in any round, warm-up included, or a metric
 * measured on one side or in fewer rounds than the other, fails too, and such a cell runs every round.
 * In the rounds a settled cell skips, its PR build still launches up to its first frame
 * (FIRST_FRAME=1, a few seconds; a build that ignores it runs in full), so a crash at launch, at
 * the first frame or at exit is still a lost run; a crash only in the busy or minimized phase of a
 * skipped round is not seen.
 * The comparison goes to GITHUB_STEP_SUMMARY (stdout without it) and the rounds to OUT (default
 * work/bench-gate). SCENES (default empty,fixed,components) and RENDERERS (default cpu: no GPU on
 * CI) make the cells; MINIMIZED passes through to bench-compare.
 *
 * Two executables that are the same build apart from what every build changes
 * (scripts/bench-identity.ts) cannot differ, so they are not measured; SKIP_IDENTICAL=0 measures
 * them anyway (an A/A run of the noise).
 *
 * GATE=fail (default) exits 1 on any of these; GATE=warn only annotates (the escape hatch).
 */
import { appendFile, mkdir } from "node:fs/promises";
import { basename, join, resolve } from "node:path";
import { sameBuild } from "./bench-identity";

/**
 * Lower is better for every metric; `percent` and `least` must both be exceeded.
 *
 * Set above the noise of A/A runs (one executable on both sides, CPU renderer, empty/fixed/
 * components; workstation, Windows 11). The largest A/A median difference per metric, in a 5-round
 * run and over every 5-round window of a 9-round run, then in the 9-round run itself:
 *   first frame 14 ms / 7.6% → 3 ms / 3.1%       private memory 8 MB / 3.7% → 3 MB / 1.4%
 *   peak working set 2 MB / 1.6% → 0             minimized private memory 1 MB → 1 MB
 *   busy CPU 3.5 points / 6.9% → 0.7 / 1.5%      idle and minimized CPU 0.34 points → 0.34
 *   JS update p50 1.7 ms / 18% → 0.08 ms / 1%    paint p50 0.09 ms / 16% → 0.03 ms / 3%
 *   layout and frame p50 ≈ 0                      threads, idle and minimized frames: never moved
 * Five rounds were too noisy to fail on, so ROUNDS defaults to 9, and each threshold clears the
 * worst 5-round difference (about 3× the 9-round noise or more). Threads and frames never moved, so
 * any increase fails. A shared CI runner can be noisier: the perf workflow's A/A mode measures it.
 *
 * A second A/A run (Bun; images, vlist-100k and components on the CPU and GPU renderers; 8 runs per
 * cell) set the working sets, handles, minimized threads and GPU memory, from the largest A/A median
 * difference over every even split of the runs: idle working set 1 MB / 0.9%, minimized working
 * set 5 MB / 2.8%, handles 0 (single runs ±2), minimized threads 1, GPU memory 6.5 MB / 11.4%
 * (GPU renderer; 0 on the CPU one). The scenes it measured noisier than these thresholds get their
 * own (SCENE_THRESHOLDS).
 */
export const THRESHOLDS = [
  { key: "firstFrameMs", label: "first frame", unit: "ms", percent: 10, least: 15 },
  { key: "privateMb", label: "private memory (idle)", unit: "MB", percent: 5, least: 10 },
  { key: "wsMb", label: "working set (idle)", unit: "MB", percent: 3, least: 4 },
  { key: "wsPeakMb", label: "peak working set", unit: "MB", percent: 3, least: 4 },
  { key: "minPrivateMb", label: "private memory (minimized)", unit: "MB", percent: 3, least: 4 },
  { key: "minWsMb", label: "working set (minimized)", unit: "MB", percent: 4, least: 6 },
  { key: "gpuMb", label: "GPU memory", unit: "MB", percent: 15, least: 8 },
  { key: "threads", label: "threads", unit: "", percent: 0, least: 0 },
  { key: "minThreads", label: "threads (minimized)", unit: "", percent: 0, least: 1 },
  { key: "handles", label: "handles", unit: "", percent: 0, least: 3 },
  { key: "idleCpuPct", label: "idle CPU", unit: "% core", percent: 50, least: 1 },
  { key: "busyCpuPct", label: "busy CPU (scroll + hover)", unit: "% core", percent: 10, least: 5 },
  { key: "minCpuPct", label: "minimized CPU", unit: "% core", percent: 50, least: 1 },
  { key: "idleFrames", label: "idle frames", unit: "", percent: 0, least: 0 },
  { key: "minFrames", label: "minimized frames", unit: "", percent: 0, least: 0 },
  { key: "jsUpdateMs", label: "JS update p50", unit: "ms", percent: 25, least: 2.5 },
  { key: "layoutMs", label: "layout p50", unit: "ms", percent: 20, least: 0.25 },
  { key: "paintMs", label: "paint p50", unit: "ms", percent: 20, least: 0.25 },
  { key: "frameMs", label: "frame p50", unit: "ms", percent: 20, least: 0.25 },
] as const;

/**
 * Thresholds of the scenes whose A/A noise (the second run above) is above the default, for that
 * scene only. Worst A/A difference: images peak working set 17 MB / 9.7% (GPU renderer), minimized
 * private memory 10.5 MB / 4.3%, idle and minimized CPU 2.7 points (single runs spike to 2–2.7);
 * vlist-100k peak working set 12 MB / 4.4%, minimized private memory 13 MB / 4.7%, busy CPU
 * 10.9 points / 26% (its busy phase is 24 data updates, about half a second; 240 and 400 updates,
 * +5 s and +8 s per run, still left one renderer at 10–11%).
 */
export const SCENE_THRESHOLDS: Record<string, Record<string, { percent: number; least: number }>> = {
  images: {
    wsPeakMb: { percent: 10, least: 18 }, minPrivateMb: { percent: 5, least: 14 },
    idleCpuPct: { percent: 50, least: 3 }, minCpuPct: { percent: 50, least: 3 },
  },
  "vlist-100k": { wsPeakMb: { percent: 6, least: 15 }, minPrivateMb: { percent: 5, least: 14 }, busyCpuPct: { percent: 30, least: 12 } },
};

export type Row = Record<string, unknown>;
export type Threshold = { key: string; label: string; unit: string; percent: number; least: number };

/** The threshold of `threshold`'s metric in `scene`. */
export function thresholdFor(scene: string, threshold: Threshold): Threshold {
  const override = SCENE_THRESHOLDS[scene]?.[threshold.key];
  return override ? { ...threshold, ...override } : threshold;
}
export interface Cell { scene: string; renderer: string }
const SIDES = ["base", "head"] as const;
type Side = typeof SIDES[number];

export const cellLabel = (cell: Cell) => `${cell.scene} · ${cell.renderer}`;

/** Phase metrics are "p50/p95/p99" strings: their p50 counts. */
export function metric(row: Row, key: string): number | undefined {
  const value = row[key];
  const number = typeof value === "string" ? Number(value.split("/")[0]) : typeof value === "number" ? value : NaN;
  return Number.isFinite(number) ? number : undefined;
}

export function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2;
}

/** Whether the PR value is worse than the base value by more than both thresholds. */
export function regressed(base: number, head: number, threshold: Threshold): boolean {
  const delta = head - base;
  const percent = base === 0 ? (delta === 0 ? 0 : Infinity) : delta / base * 100;
  return delta > threshold.least && percent > threshold.percent;
}

/**
 * The lowest and highest median `rounds` values can have when `seen` of them are known. Every
 * gated metric is a duration, size, count or CPU share, so an unknown value lies in [0, ∞): the
 * j-th smallest of all values lies between the (j − unknown)-th smallest seen value (0 when there
 * is none) and the j-th smallest seen value (∞ when there is none).
 */
export function medianRange(seen: number[], rounds: number): [number, number] {
  const sorted = [...seen].sort((a, b) => a - b);
  const unknown = rounds - sorted.length;
  const order = (j: number): [number, number] => [j - unknown >= 0 ? sorted[j - unknown]! : 0, j < sorted.length ? sorted[j]! : Infinity];
  const middle = Math.floor(rounds / 2);
  if (rounds % 2) return order(middle);
  const [lowA, highA] = order(middle - 1), [lowB, highB] = order(middle);
  return [(lowA + lowB) / 2, (highA + highB) / 2];
}

/**
 * The verdict (true: regressed) the medians of all `rounds` rounds give, when the values seen so
 * far fix it whatever the remaining rounds bring; undefined while they could still flip it.
 * regressed() grows with the PR median and shrinks with the base median, so the extremes decide.
 */
export function settledVerdict(base: number[], head: number[], rounds: number, threshold: Threshold): boolean | undefined {
  if ([...base, ...head].some(value => value < 0)) return undefined;
  const [baseLow, baseHigh] = medianRange(base, rounds), [headLow, headHigh] = medianRange(head, rounds);
  if (regressed(baseHigh, headLow, threshold)) return true;
  if (!regressed(baseLow, headHigh, threshold)) return false;
  return undefined;
}

export interface Verdict { cell: string; metric: string; regressed: boolean }
/** A problem that fails the gate; `text` is the summary line, the other fields identify it. */
export interface Problem { kind: "lost" | "missing" | "regression"; cell: string; round?: number; side?: Side; metric?: string; text: string }

/** The rounds of one gate: what each cell measured, which cells are settled, the lost runs. */
export class Gate {
  /** samples[cell][side][metric] = one value per round it was measured in. */
  readonly samples = new Map<string, Record<Side, Map<string, number[]>>>();
  /** Measured rounds (warm-up excluded) each cell ran in. */
  readonly used = new Map<string, number>();
  readonly settled = new Set<string>();
  readonly lost: Problem[] = [];
  readonly lostCells = new Set<string>();

  constructor(readonly cells: Cell[], readonly names: Record<Side, string>, readonly rounds: number, readonly earlyStop = true) {
    if (!Number.isInteger(rounds) || rounds < 1) throw new Error(`ROUNDS must be a positive integer, not ${rounds}.`);
    for (const cell of cells) {
      this.samples.set(cellLabel(cell), { base: new Map(), head: new Map() });
      this.used.set(cellLabel(cell), 0);
    }
  }

  /** The cells round `index` runs: all of them in the warm-up, then the ones a round could still change. */
  active(index: number): Cell[] {
    return index === 0 ? this.cells : this.cells.filter(cell => !this.settled.has(cellLabel(cell)));
  }

  /** The settled cells, whose PR build round `index` still launches up to its first frame. */
  probed(index: number): Cell[] {
    return index === 0 ? [] : this.cells.filter(cell => this.settled.has(cellLabel(cell)));
  }

  private row(rows: Row[], cell: Cell, side: Side): Row | undefined {
    return rows.find(row => row.scene === cell.scene && row.renderer === cell.renderer && row.exe === this.names[side]);
  }

  private lose(index: number, side: Side, cell: Cell, run: string): void {
    const label = cellLabel(cell);
    this.lost.push({
      kind: "lost", cell: label, round: index, side,
      text: `round ${index}${index === 0 ? " (warm-up)" : ""}: ${side === "base" ? "base" : "PR"} ${label}${run} exited non-zero or reported no numbers`,
    });
    this.lostCells.add(label);
  }

  /** Records the first-frame runs of round `index` (rows of FIRST_FRAME=1): only whether they ran. */
  addProbes(index: number, cells: Cell[], rows: Row[]): void {
    for (const cell of cells) if (!this.row(rows, cell, "head")) this.lose(index, "head", cell, " (first-frame run)");
  }

  /** Records round `index` of `cells` from bench-compare's rows. */
  add(index: number, cells: Cell[], rows: Row[]): void {
    for (const cell of cells) {
      const label = cellLabel(cell);
      for (const side of SIDES) {
        const row = this.row(rows, cell, side);
        if (!row) {
          this.lose(index, side, cell, "");
          continue;
        }
        if (index === 0) continue;
        const values = this.samples.get(label)![side];
        for (const { key } of THRESHOLDS) {
          const value = metric(row, key);
          if (value !== undefined) values.set(key, [...values.get(key) ?? [], value]);
        }
      }
      if (index === 0) continue;
      this.used.set(label, index);
      if (this.earlyStop && index < this.rounds && !this.lostCells.has(label) && this.fixed(cell)) this.settled.add(label);
    }
  }

  /**
   * Whether no remaining round can change a verdict of the cell: every metric is measured on both
   * sides in every round so far, with its verdict fixed. A metric missing so far could still turn
   * up in a later round (a problem the full run reports), so it keeps the cell going.
   */
  private fixed(cell: Cell): boolean {
    const label = cellLabel(cell), used = this.used.get(label)!, sides = this.samples.get(label)!;
    return THRESHOLDS.every(threshold => {
      const base = sides.base.get(threshold.key) ?? [], head = sides.head.get(threshold.key) ?? [];
      return base.length === used && head.length === used && settledVerdict(base, head, this.rounds, thresholdFor(cell.scene, threshold)) !== undefined;
    });
  }

  /** The summary's cell sections, the problems (lost runs first) and every metric's verdict. */
  report(): { lines: string[]; problems: Problem[]; verdicts: Verdict[] } {
    const format = (value: number) => Number.isInteger(value) ? String(value) : value.toFixed(2);
    const range = (values: number[]) => `${format(Math.min(...values))}–${format(Math.max(...values))}`;
    const lines: string[] = [], problems: Problem[] = [...this.lost], verdicts: Verdict[] = [];
    for (const cell of this.cells) {
      const label = cellLabel(cell), used = this.used.get(label)!, sides = this.samples.get(label)!;
      lines.push(
        `### ${label}`, "",
        this.settled.has(label)
          ? `${used} of ${this.rounds} rounds: the remaining rounds could not change any verdict below.`
          : `${used} of ${this.rounds} rounds.`,
        "", "| metric | base | PR | change | base range | PR range | threshold |", "| --- | ---: | ---: | ---: | ---: | ---: | --- |",
      );
      for (const threshold of THRESHOLDS.map(threshold => thresholdFor(cell.scene, threshold))) {
        const base = sides.base.get(threshold.key) ?? [], head = sides.head.get(threshold.key) ?? [];
        const limit = `+${threshold.percent}% and +${threshold.least} ${threshold.unit}`.trimEnd();
        // Neither side reports it (MINIMIZED=0, an app without app.stats()): nothing to compare.
        if (!base.length && !head.length) continue;
        const show = (values: number[]) => values.length ? format(median(values)) : "not measured";
        const shown = (values: number[]) => values.length ? range(values) : "";
        if (base.length < used || head.length < used) {
          problems.push({ kind: "missing", cell: label, metric: threshold.label, text: `${label}: ${threshold.label} measured in ${base.length}/${used} base and ${head.length}/${used} PR rounds` });
          lines.push(`| ${threshold.label} | ${show(base)} | ${show(head)} | ${base.length}/${used} vs ${head.length}/${used} rounds :x: | ${shown(base)} | ${shown(head)} | ${limit} |`);
          verdicts.push({ cell: label, metric: threshold.label, regressed: true });
          continue;
        }
        const b = median(base), h = median(head), delta = h - b;
        const percent = b === 0 ? (delta === 0 ? 0 : Infinity) : delta / b * 100;
        // A settled cell's verdict is the one every completion of its rounds gives.
        const worse = settledVerdict(base, head, this.rounds, threshold) ?? regressed(b, h, threshold);
        verdicts.push({ cell: label, metric: threshold.label, regressed: worse });
        const change = `${delta >= 0 ? "+" : ""}${format(delta)} (${Number.isFinite(percent) ? `${percent >= 0 ? "+" : ""}${percent.toFixed(1)}%` : "new"})`;
        lines.push(`| ${threshold.label} | ${format(b)} | ${format(h)} | ${change}${worse ? " :x:" : ""} | ${range(base)} | ${range(head)} | ${limit} |`);
        if (worse) problems.push({ kind: "regression", cell: label, metric: threshold.label, text: `${label}: ${threshold.label} ${format(b)} → ${`${format(h)} ${threshold.unit}`.trimEnd()} (${change})` });
      }
      lines.push("");
    }
    return { lines, problems, verdicts };
  }
}

if (import.meta.main) {
  const exes = process.argv.slice(2);
  if (exes.length !== 2) throw new Error("usage: bun scripts/bench-gate.ts <base.exe> <head.exe>");
  const [baseExe, headExe] = exes as [string, string];
  const names = { base: basename(baseExe), head: basename(headExe) };
  if (names.base === names.head) throw new Error(`bench-compare labels rows by file name: give the two executables different names (both are ${names.base}).`);
  const rounds = Number(process.env.ROUNDS ?? 9);
  const scenes = (process.env.SCENES ?? "empty,fixed,components").split(",");
  const renderers = (process.env.RENDERERS ?? "cpu").split(",");
  const gate = new Gate(scenes.flatMap(scene => renderers.map(renderer => ({ scene, renderer }))), names, rounds);
  const mode = process.env.GATE || "fail";
  if (mode !== "fail" && mode !== "warn") throw new Error(`GATE must be fail or warn, not ${mode}.`);
  const out = resolve(process.env.OUT ?? "work/bench-gate");
  await mkdir(out, { recursive: true });
  const publish = async (markdown: string) => {
    if (process.env.GITHUB_STEP_SUMMARY) await appendFile(process.env.GITHUB_STEP_SUMMARY, markdown + "\n");
    console.log("\n" + markdown);
    await Bun.write(join(out, "summary.md"), markdown + "\n");
  };

  if (process.env.SKIP_IDENTICAL !== "0") {
    const identity = await sameBuild(baseExe, headExe);
    console.log(`identity: ${identity.reason}`);
    if (identity.same) {
      await publish(["## Performance", "", `Not measured: ${identity.reason}, so no number can differ.`, ""].join("\n"));
      process.exit(0);
    }
  }

  const compare = resolve(import.meta.dir, "bench-compare.ts");
  const run = async (index: number, exes: string[], cells: Cell[], json: string, extra: Record<string, string>): Promise<Row[]> => {
    const env = { ...process.env, RUNS: "1", HISTORY: "0", CELLS: cells.map(cell => `${cell.scene}:${cell.renderer}`).join(","), JSON: json, ...extra };
    const child = Bun.spawn([process.execPath, compare, ...exes], { env, stdout: "inherit", stderr: "inherit" });
    if (await child.exited !== 0) throw new Error(`bench-compare failed in round ${index}.`);
    return await Bun.file(json).json();
  };
  for (let index = 0; index <= rounds; index++) {
    const cells = gate.active(index), probed = gate.probed(index);
    const order = index % 2 ? [headExe, baseExe] : [baseExe, headExe];
    if (cells.length) {
      console.log(`\n== round ${index}${index === 0 ? " (warm-up, discarded)" : ""}: ${order.map(exe => basename(exe)).join(", ")}; ${cells.map(cellLabel).join(", ")}`);
      gate.add(index, cells, await run(index, order, cells, join(out, `round-${index}.json`), {}));
    }
    if (probed.length) {
      console.log(`\n== round ${index}, settled cells: ${names.head} up to its first frame; ${probed.map(cellLabel).join(", ")}`);
      gate.addProbes(index, probed, await run(index, [headExe], probed, join(out, `round-${index}-first-frame.json`), { FIRST_FRAME: "1" }));
    }
  }

  const { lines, problems } = gate.report();
  const markdown = [
    "## Performance",
    "",
    `Medians of up to ${rounds} interleaved rounds per build on this runner (renderer ${renderers.join(", ")}), after one warm-up round; ` +
    "a cell stops early once no remaining round could change any of its verdicts. " +
    "A metric regresses when the PR is worse than base by more than both thresholds. " +
    (mode === "fail" ? "**A regression, a lost run or a missing number fails this job.**" : "Warnings only (GATE=warn)."),
    "",
    ...lines,
    ...problems.length ? [`**${problems.length} problem(s).**`, "", ...problems.map(problem => `- :x: ${problem.text}`), ""] : ["No regression above the thresholds, no lost runs.", ""],
  ].join("\n");
  await publish(markdown);
  console.log(`rounds used: ${gate.cells.map(cell => `${cellLabel(cell)} ${gate.used.get(cellLabel(cell))}/${rounds}`).join(", ")}`);
  for (const problem of problems) console.log(`::${mode === "fail" ? "error" : "warning"} title=Performance::${problem.text}`);
  if (mode === "fail" && problems.length) process.exit(1);
}
