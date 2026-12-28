/**
 * Pull-request performance gate (.github/workflows/perf.yml): runs two executables built from
 * examples/bench/bench.tsx through scripts/bench-compare.ts on this machine and compares them.
 *
 *   bun scripts/bench-gate.ts work/bench-base.exe work/bench-head.exe
 *
 * One warm-up round, then up to ROUNDS rounds (default 9, at least 2) of one run per executable and
 * cell (scene and renderer); within a round base and head alternate cell by cell and the order flips
 * every round (firstSide), so drift on the machine hits both alike. The run that comes first in a
 * round is slower on CI (first frame by a median 15–67 ms per scene) and an odd ROUNDS puts the PR
 * first once more than base, so each build's number is its balanced median (balancedMedian): the
 * mean of its median as the first and as the second run of a round, never the median of all its
 * rounds. A metric regresses when the PR's is worse than base's by more than both its relative and
 * its absolute threshold (THRESHOLDS). A cell stops early once no values the remaining rounds could
 * bring can change any of its verdicts (settledVerdict), so it gets the verdicts all ROUNDS rounds
 * would give; the summary names the rounds each cell used. A run that exits non-zero or reports no numbers
 * (bench-compare drops it) is a lost run; a lost run in any round, warm-up included, or a metric
 * measured on one side or in fewer rounds than the other, fails too, and such a cell runs every round.
 * In the rounds a settled cell skips, its PR build still launches up to its first frame
 * (FIRST_FRAME=1, a few seconds; a build that ignores it runs in full), so a crash at launch, at
 * the first frame or at exit is still a lost run; a crash only in the busy or minimized phase of a
 * skipped round is not seen.
 *
 * A regression fails only when a second measurement confirms it (runGate). The first measurement
 * holds every metric to SUSPICION times both its thresholds, early stop included; the cells with a
 * metric over that are measured again at once on this runner, up to ROUNDS rounds without a
 * warm-up and stopping once those metrics' verdicts are fixed, and the job fails on the ones the
 * second measurement finds over the full thresholds. A regression one measurement catches with
 * chance p then fails with about p times the chance it is suspected first, which is near 1 just
 * above the thresholds; holding both measurements to the full thresholds would give about p².
 * Threads are the exception: a run counts 15 to 20 at random, whatever the build, and medians of so
 * few whole numbers jump, so the confirmation compares their averages (`confirmByAverage`). That
 * takes all its rounds, about 1.6 minutes more. Simulated from the single runs of 33 components
 * jobs, drawn by position in the round, an unchanged build then fails 0.1% of the time instead of
 * 0.5%, and one with 2 threads more 69% instead of 56% (fixed: 72% instead of 60%; empty, whose
 * counts vary less: 85% instead of 88%). On
 * the saved CI rounds about a third of the jobs of unchanged pull requests are suspected and measure
 * again. In 24 A/A-like CI scene jobs (8 runs), the base–PR difference of first frame, memory,
 * threads and handles showed no share that stays with the job (estimate 0, p ≥ 0.5), so a second
 * measurement on this runner is as independent as one on another; for minimized working set,
 * threads and CPU the estimates were 28–34% (p 0.2–0.25): not detected, not ruled out. A lost run
 * or a missing number in either measurement fails (the first one's skips the confirmation), and a
 * confirmation that cannot run throws, which fails the job.
 *
 * The comparison goes to GITHUB_STEP_SUMMARY (stdout without it) and the rounds to OUT (default
 * work/bench-gate; the confirmation's as confirm-round-N.json). SCENES (default
 * empty,fixed,components) and RENDERERS (default cpu: no GPU on CI) make the cells; MINIMIZED
 * passes through to bench-compare.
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
 * worst 5-round difference (about 3× the 9-round noise or more). Frames never moved, so any
 * increase fails. A shared CI runner can be noisier: the perf workflow's A/A mode measures it.
 *
 * On CI (windows-2025; 88 scene jobs of 9 rounds from the Perf runs of December 2026, pull
 * requests that leave rendering alone: base and PR alike) the largest base–PR difference of
 * balanced medians, in units / in percent, was:
 *   first frame 10 ms / 13.5% (empty), 14.5 ms / 4.7% (fixed), 19.5 ms / 8.2% (components);
 *   private memory 6.25 MB / 3.75%; idle working set 4.5 MB / 3.7%; peak working set 5.25 MB / 2.95%
 *   (fixed), 3 MB / 3.7% (empty); minimized private memory 6 MB / 2.9% (fixed), 5.75 MB / 3.7%
 *   (empty; 7.75 MB / 5.1% in an 8-round job that settled, as its values jump between about 146
 *   and 157 MB); minimized working set 4 MB / 3.7%; threads 1.25 (single runs 16–20 since Bun 1.5);
 *   minimized threads 0.75; handles 3.75; idle CPU 0.6 points; busy CPU 2.7 points / 16%;
 *   minimized CPU 1.36 points (fixed: 0.34-point steps, single runs 0–4.4); phase p50s 0.07 ms;
 *   frames and GPU memory (CPU renderer) never moved.
 * Each threshold leaves every one of these below at least one of its two limits: idle working set,
 * minimized private memory (and its empty-scene limit), threads, handles and minimized CPU were
 * raised for it. The plain
 * median of all rounds, which this gate used before, differed by up to 74 ms or 31% in first frame
 * from the run order alone, and failed 74 of the 151 scene jobs of those runs; the balanced median
 * with these thresholds fails none.
 *
 * A second A/A run (Bun; images, vlist-100k and components on the CPU and GPU renderers; 8 runs per
 * cell) set the working sets, handles, minimized threads and GPU memory, from the largest A/A median
 * difference over every even split of the runs: idle working set 1 MB / 0.9%, minimized working
 * set 5 MB / 2.8%, handles 0 (single runs ±2), minimized threads 1, GPU memory 6.5 MB / 11.4%
 * (GPU renderer; 0 on the CPU one). The scenes it measured noisier than these thresholds get their
 * own (SCENE_THRESHOLDS).
 */
export const THRESHOLDS: readonly Threshold[] = [
  { key: "firstFrameMs", label: "first frame", unit: "ms", percent: 10, least: 15 },
  { key: "privateMb", label: "private memory (idle)", unit: "MB", percent: 5, least: 10 },
  { key: "wsMb", label: "working set (idle)", unit: "MB", percent: 4, least: 5 },
  { key: "wsPeakMb", label: "peak working set", unit: "MB", percent: 3, least: 4 },
  { key: "minPrivateMb", label: "private memory (minimized)", unit: "MB", percent: 4, least: 6 },
  { key: "minWsMb", label: "working set (minimized)", unit: "MB", percent: 4, least: 6 },
  { key: "gpuMb", label: "GPU memory", unit: "MB", percent: 15, least: 8 },
  { key: "threads", label: "threads", unit: "", percent: 0, least: 1.5, confirmByAverage: true },
  { key: "minThreads", label: "threads (minimized)", unit: "", percent: 0, least: 1 },
  { key: "handles", label: "handles", unit: "", percent: 0, least: 4 },
  { key: "idleCpuPct", label: "idle CPU", unit: "% core", percent: 50, least: 1 },
  { key: "busyCpuPct", label: "busy CPU (scroll + hover)", unit: "% core", percent: 10, least: 5 },
  { key: "minCpuPct", label: "minimized CPU", unit: "% core", percent: 50, least: 1.5 },
  { key: "idleFrames", label: "idle frames", unit: "", percent: 0, least: 0 },
  { key: "minFrames", label: "minimized frames", unit: "", percent: 0, least: 0 },
  { key: "jsUpdateMs", label: "JS update p50", unit: "ms", percent: 25, least: 2.5 },
  { key: "layoutMs", label: "layout p50", unit: "ms", percent: 20, least: 0.25 },
  { key: "paintMs", label: "paint p50", unit: "ms", percent: 20, least: 0.25 },
  { key: "frameMs", label: "frame p50", unit: "ms", percent: 20, least: 0.25 },
];

/** The share of both thresholds over which the first measurement suspects a regression (runGate). */
export const SUSPICION = 0.6;

/**
 * Thresholds of the scenes whose A/A noise (the CI runs and the second run above) is above the
 * default, for that scene only: empty minimized private memory (the CI runs, above). Worst A/A
 * difference of the second run: images peak working set 17 MB / 9.7% (GPU renderer), minimized
 * private memory 10.5 MB / 4.3%, idle and minimized CPU 2.7 points (single runs spike to 2–2.7);
 * vlist-100k peak working set 12 MB / 4.4%, minimized private memory 13 MB / 4.7%, busy CPU
 * 10.9 points / 26% (its busy phase is 24 data updates, about half a second; 240 and 400 updates,
 * +5 s and +8 s per run, still left one renderer at 10–11%).
 */
export const SCENE_THRESHOLDS: Record<string, Record<string, { percent: number; least: number }>> = {
  empty: { minPrivateMb: { percent: 6, least: 8 } },
  images: {
    wsPeakMb: { percent: 10, least: 18 }, minPrivateMb: { percent: 5, least: 14 },
    idleCpuPct: { percent: 50, least: 3 }, minCpuPct: { percent: 50, least: 3 },
  },
  "vlist-100k": { wsPeakMb: { percent: 6, least: 15 }, minPrivateMb: { percent: 5, least: 14 }, busyCpuPct: { percent: 30, least: 12 } },
};

export type Row = Record<string, unknown>;
export type Threshold = {
  key: string; label: string; unit: string; percent: number; least: number;
  /** A confirmation compares each build's averages in place of its medians. */
  confirmByAverage?: boolean;
};

/** The threshold of `threshold`'s metric in `scene`. */
export function thresholdFor(scene: string, threshold: Threshold): Threshold {
  const override = SCENE_THRESHOLDS[scene]?.[threshold.key];
  return override ? { ...threshold, ...override } : threshold;
}
export interface Cell { scene: string; renderer: string }
const SIDES = ["base", "head"] as const;
type Side = typeof SIDES[number];

/** The build that runs first in each cell of round `index` (0 is the warm-up). */
export const firstSide = (index: number): Side => index % 2 ? "head" : "base";

/** One build's values of one metric, by whether it ran first or second in the round. */
export interface Positions { first: number[]; second: number[] }
const count = (values: Positions) => values.first.length + values.second.length;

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

const average = (values: number[]) => values.reduce((sum, value) => sum + value, 0) / values.length;

/** As medianRange, for the average: one unknown value leaves it without an upper bound. */
function averageRange(seen: number[], rounds: number): [number, number] {
  const low = seen.reduce((sum, value) => sum + value, 0) / rounds;
  return [low, seen.length < rounds ? Infinity : low];
}

/** The mean of the median (or average) of the rounds a build ran first in and of those it ran second in. */
export function balancedMedian(values: Positions, byAverage = false): number {
  const centre = byAverage ? average : median;
  return (centre(values.first) + centre(values.second)) / 2;
}

/** The lowest and highest balancedMedian `side` can have after all `rounds` rounds, from the values seen so far. */
function balancedRange(values: Positions, side: Side, rounds: number, byAverage: boolean): [number, number] {
  const range = byAverage ? averageRange : medianRange;
  const first = Array.from({ length: rounds }, (_, index) => firstSide(index + 1)).filter(runsFirst => runsFirst === side).length;
  const [firstLow, firstHigh] = range(values.first, first), [secondLow, secondHigh] = range(values.second, rounds - first);
  return [(firstLow + secondLow) / 2, (firstHigh + secondHigh) / 2];
}

/**
 * The verdict (true: regressed) the balanced medians of all `rounds` rounds give, when the values
 * seen so far fix it whatever the remaining rounds bring; undefined while they could still flip it.
 * regressed() grows with the PR's balanced median and shrinks with base's, and a balanced median
 * grows with every value, so the extremes decide.
 */
export function settledVerdict(base: Positions, head: Positions, rounds: number, threshold: Threshold, byAverage = false): boolean | undefined {
  if ([base, head].some(values => [...values.first, ...values.second].some(value => value < 0))) return undefined;
  const [baseLow, baseHigh] = balancedRange(base, "base", rounds, byAverage), [headLow, headHigh] = balancedRange(head, "head", rounds, byAverage);
  if (regressed(baseHigh, headLow, threshold)) return true;
  if (!regressed(baseLow, headHigh, threshold)) return false;
  return undefined;
}

export interface Verdict { cell: string; metric: string; regressed: boolean }
/** A problem that fails the gate; `text` is the summary line, the other fields identify it (`key`: the metric's). */
export interface Problem { kind: "lost" | "missing" | "regression"; cell: string; round?: number; side?: Side; metric?: string; key?: string; text: string }
export interface Report { lines: string[]; problems: Problem[]; verdicts: Verdict[] }

/** The rounds of one gate: what each cell measured, which cells are settled, the lost runs. */
export class Gate {
  /** samples[cell][side][metric] = one value per round it was measured in, by the build's position in the round. */
  readonly samples = new Map<string, Record<Side, Map<string, Positions>>>();
  /** Measured rounds (warm-up excluded) each cell ran in. */
  readonly used = new Map<string, number>();
  readonly settled = new Set<string>();
  readonly lost: Problem[] = [];
  readonly lostCells = new Set<string>();
  readonly metrics?: ReadonlyMap<string, ReadonlySet<string>>;
  readonly scale: number;

  /**
   * `metrics`: the metric keys each cell measures (a confirmation's, by cell label), every metric
   * when absent; `scale`: the share of both thresholds every verdict holds the numbers to.
   */
  constructor(readonly cells: Cell[], readonly names: Record<Side, string>, readonly rounds: number, readonly earlyStop = true, { metrics, scale = 1 }: { metrics?: ReadonlyMap<string, ReadonlySet<string>>; scale?: number } = {}) {
    if (!Number.isInteger(rounds) || rounds < 2) throw new Error(`ROUNDS must be an integer of at least 2 (each build runs first in a round and second in another), not ${rounds}.`);
    this.metrics = metrics;
    this.scale = scale;
    for (const cell of cells) {
      this.samples.set(cellLabel(cell), { base: new Map(), head: new Map() });
      this.used.set(cellLabel(cell), 0);
    }
  }

  /** The thresholds of the metrics `cell` measures, with its scene's own. */
  private thresholds(cell: Cell): Threshold[] {
    const keys = this.metrics?.get(cellLabel(cell));
    return THRESHOLDS.filter(threshold => !keys || keys.has(threshold.key)).map(threshold => thresholdFor(cell.scene, threshold));
  }

  /** What this gate holds a metric's numbers to: `scale` of both its thresholds. */
  private held(threshold: Threshold): Threshold {
    return { ...threshold, percent: threshold.percent * this.scale, least: threshold.least * this.scale };
  }

  /** Whether this gate, a confirmation, compares the metric's averages. */
  private byAverage(threshold: Threshold): boolean {
    return this.metrics !== undefined && threshold.confirmByAverage === true;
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
        const values = this.samples.get(label)![side], position = firstSide(index) === side ? "first" : "second";
        for (const { key } of THRESHOLDS) {
          const value = metric(row, key);
          if (value === undefined) continue;
          const positions = values.get(key) ?? { first: [], second: [] };
          positions[position].push(value);
          values.set(key, positions);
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
    return this.thresholds(cell).every(threshold => {
      const base = sides.base.get(threshold.key), head = sides.head.get(threshold.key);
      return base && head && count(base) === used && count(head) === used && settledVerdict(base, head, this.rounds, this.held(threshold), this.byAverage(threshold)) !== undefined;
    });
  }

  /**
   * The summary's cell sections (headed `heading` and the cell), the problems (lost runs first; their
   * text starts with `heading` too) and every metric's verdict.
   */
  report(heading = ""): Report {
    const format = (value: number) => Number.isInteger(value) ? String(value) : value.toFixed(2);
    const range = (values: number[]) => `${format(Math.min(...values))}–${format(Math.max(...values))}`;
    // A threshold times the scale is shown as the decimal it stands for.
    const limitOf = (threshold: Threshold) => `+${Number(threshold.percent.toPrecision(12))}% and +${Number(threshold.least.toPrecision(12))} ${threshold.unit}`.trimEnd();
    const kind = this.scale === 1 ? "threshold" : "suspicion threshold";
    const lines: string[] = [], problems: Problem[] = this.lost.map(problem => ({ ...problem, text: heading + problem.text })), verdicts: Verdict[] = [];
    for (const cell of this.cells) {
      const label = cellLabel(cell), used = this.used.get(label)!, sides = this.samples.get(label)!;
      lines.push(
        `### ${heading}${label}`, "",
        this.settled.has(label)
          ? `${used} of ${this.rounds} rounds: the remaining rounds could not change any verdict below.`
          : `${used} of ${this.rounds} rounds.`,
        "", `| metric | base | PR | change | base range | PR range | ${kind} |`, "| --- | ---: | ---: | ---: | ---: | ---: | --- |",
      );
      for (const threshold of this.thresholds(cell)) {
        const held = this.held(threshold);
        const none = { first: [], second: [] };
        const base: Positions = sides.base.get(threshold.key) ?? none, head: Positions = sides.head.get(threshold.key) ?? none;
        const all = (values: Positions) => [...values.first, ...values.second];
        const limit = this.scale === 1 ? limitOf(threshold) : `${limitOf(held)} (${this.scale} × ${limitOf(threshold)})`;
        // Neither side reports it (MINIMIZED=0, an app without app.stats()): nothing to compare. A
        // metric named in `metrics` was measured before, so there it is missing.
        if (!count(base) && !count(head) && !this.metrics) continue;
        const show = (values: Positions) => count(values) ? format(median(all(values))) : "not measured";
        const shown = (values: Positions) => count(values) ? range(all(values)) : "";
        if (count(base) < used || count(head) < used) {
          problems.push({ kind: "missing", cell: label, metric: threshold.label, key: threshold.key, text: `${heading}${label}: ${threshold.label} measured in ${count(base)}/${used} base and ${count(head)}/${used} PR rounds` });
          lines.push(`| ${threshold.label} | ${show(base)} | ${show(head)} | ${count(base)}/${used} vs ${count(head)}/${used} rounds :x: | ${shown(base)} | ${shown(head)} | ${limit} |`);
          verdicts.push({ cell: label, metric: threshold.label, regressed: true });
          continue;
        }
        const byAverage = this.byAverage(threshold);
        const b = balancedMedian(base, byAverage), h = balancedMedian(head, byAverage), delta = h - b;
        const percent = b === 0 ? (delta === 0 ? 0 : Infinity) : delta / b * 100;
        // A settled cell's verdict is the one every completion of its rounds gives.
        const worse = settledVerdict(base, head, this.rounds, held, byAverage) ?? regressed(b, h, held);
        verdicts.push({ cell: label, metric: threshold.label, regressed: worse });
        const change = `${delta >= 0 ? "+" : ""}${format(delta)} (${Number.isFinite(percent) ? `${percent >= 0 ? "+" : ""}${percent.toFixed(1)}%` : "new"})`;
        lines.push(`| ${threshold.label} | ${format(b)} | ${format(h)} | ${change}${worse ? " :x:" : ""} | ${range(all(base))} | ${range(all(head))} | ${limit} |`);
        if (worse) problems.push({ kind: "regression", cell: label, metric: threshold.label, key: threshold.key, text: `${heading}${label}: ${threshold.label} ${format(b)} → ${`${format(h)} ${threshold.unit}`.trimEnd()} (${change}), over the ${kind} ${limit}` });
      }
      lines.push("");
    }
    return { lines, problems, verdicts };
  }
}

/**
 * One bench-compare call: one run of each build in `order` for each of `cells`, its rows saved as
 * `name`.json; `firstFrame` ends each run at its first frame. It throws when bench-compare fails.
 */
export type RunRound = (round: { name: string; order: Side[]; cells: Cell[]; firstFrame: boolean }) => Promise<Row[]>;

/** Runs `gate`'s rounds from round `start` (0: the warm-up first), its files named after `prefix`; `probe`: settled cells' PR build still runs to its first frame. */
async function measure(gate: Gate, start: number, prefix: string, probe: boolean, run: RunRound): Promise<void> {
  for (let index = start; index <= gate.rounds; index++) {
    const cells = gate.active(index), probed = probe ? gate.probed(index) : [];
    const order: Side[] = firstSide(index) === "head" ? ["head", "base"] : ["base", "head"];
    if (cells.length) {
      console.log(`\n== ${prefix}round ${index}${index === 0 ? " (warm-up, discarded)" : ""}: ${order.map(side => gate.names[side]).join(", ")}; ${cells.map(cellLabel).join(", ")}`);
      gate.add(index, cells, await run({ name: `${prefix}round-${index}`, order, cells, firstFrame: false }));
    }
    if (probed.length) {
      console.log(`\n== ${prefix}round ${index}, settled cells: ${gate.names.head} up to its first frame; ${probed.map(cellLabel).join(", ")}`);
      gate.addProbes(index, probed, await run({ name: `${prefix}round-${index}-first-frame`, order: ["head"], cells: probed, firstFrame: true }));
    }
  }
}

/**
 * Both measurements; `problems` fail the gate. `unconfirmed`: the first measurement's suspicions
 * that do not fail it, those the confirmation did not find over the thresholds, or all of them when
 * a lost run or a missing number fails the gate and the confirmation does not run.
 */
export interface Outcome { first: Gate; confirmation?: Gate; problems: Problem[]; unconfirmed: Problem[] }

/** Measures `cells` up to `rounds` rounds and confirms their suspected regressions with a second measurement (see the header). */
export async function runGate(cells: Cell[], names: Record<Side, string>, rounds: number, run: RunRound): Promise<Outcome> {
  const first = new Gate(cells, names, rounds, true, { scale: SUSPICION });
  await measure(first, 0, "", true, run);
  const { problems } = first.report();
  const suspects = problems.filter(problem => problem.kind === "regression");
  if (suspects.length < problems.length) return { first, problems: problems.filter(problem => problem.kind !== "regression"), unconfirmed: suspects };
  if (!suspects.length) return { first, problems, unconfirmed: [] };
  const metrics = new Map<string, Set<string>>();
  for (const { cell, key } of suspects) metrics.set(cell, (metrics.get(cell) ?? new Set()).add(key!));
  const confirmation = new Gate(cells.filter(cell => metrics.has(cellLabel(cell))), names, rounds, true, { metrics });
  await measure(confirmation, 1, "confirm-", false, run);
  const confirmed = confirmation.report("confirmation: ").problems;
  const unconfirmed = suspects.filter(suspect => !confirmed.some(problem => problem.cell === suspect.cell && problem.key === suspect.key));
  return { first, confirmation, problems: confirmed, unconfirmed };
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
  const cells = scenes.flatMap(scene => renderers.map(renderer => ({ scene, renderer })));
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
  const exePaths = { base: baseExe, head: headExe };
  const { first, confirmation, problems, unconfirmed } = await runGate(cells, names, rounds, async ({ name, order, cells, firstFrame }) => {
    const json = join(out, `${name}.json`);
    const env = { ...process.env, RUNS: "1", HISTORY: "0", CELLS: cells.map(cell => `${cell.scene}:${cell.renderer}`).join(","), JSON: json, ...firstFrame ? { FIRST_FRAME: "1" } : {} };
    const child = Bun.spawn([process.execPath, compare, ...order.map(side => exePaths[side])], { env, stdout: "inherit", stderr: "inherit" });
    if (await child.exited !== 0) throw new Error(`bench-compare failed in ${name}.`);
    return await Bun.file(json).json();
  });

  const markdown = [
    "## Performance",
    "",
    `Up to ${rounds} interleaved rounds per build on this runner (renderer ${renderers.join(", ")}), after one warm-up round; ` +
    "base and PR are each build's mean of its median as the first and as the second run of a round (the first run of a round is slower), " +
    "and the ranges span all its rounds; a cell stops early once no remaining round could change any of its verdicts. " +
    `This first measurement suspects a metric when the PR is worse than base by more than ${SUSPICION} of both its thresholds; ` +
    "a cell with a suspect metric is measured again right after (confirmation), and fails on the metrics that second measurement finds worse by more than both full thresholds (threads: by their averages, not medians). " +
    (mode === "fail" ? "**A confirmed regression, a lost run or a missing number fails this job.**" : "Warnings only (GATE=warn)."),
    "",
    ...first.report().lines,
    ...confirmation ? confirmation.report("confirmation: ").lines : [],
    ...unconfirmed.length ? [
      confirmation ? "Suspected, but not over the threshold in the confirmation, so not failing:" : "Suspected, not measured again (the problems below fail this job):",
      "", ...unconfirmed.map(problem => `- ${problem.text}`), "",
    ] : [],
    ...problems.length ? [`**${problems.length} problem(s).**`, "", ...problems.map(problem => `- :x: ${problem.text}`), ""] : ["No confirmed regression above the thresholds, no lost runs.", ""],
  ].join("\n");
  await publish(markdown);
  const used = (measured: Gate) => measured.cells.map(cell => `${cellLabel(cell)} ${measured.used.get(cellLabel(cell))}/${rounds}`).join(", ");
  console.log(`rounds used: ${used(first)}${confirmation ? `; confirmation: ${used(confirmation)}` : ""}`);
  for (const problem of problems) console.log(`::${mode === "fail" ? "error" : "warning"} title=Performance::${problem.text}`);
  if (mode === "fail" && problems.length) process.exit(1);
}
