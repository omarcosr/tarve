import { describe, expect, test } from "bun:test";
import { join } from "node:path";
import { Gate, SUSPICION, THRESHOLDS, balancedMedian, firstSide, medianRange, regressed, runGate, settledVerdict, type Cell, type Positions, type Problem, type Row } from "./bench-gate";

describe("medianRange", () => {
  test("bounds the median of the remaining rounds by the seen order statistics", () => {
    // 9 rounds, 5 seen: the median (5th smallest) lies between the 1st and the 5th seen value.
    expect(medianRange([30, 10, 50, 20, 40], 9)).toEqual([10, 50]);
    // 7 of 9 seen: between the 3rd and the 5th.
    expect(medianRange([7, 1, 6, 2, 5, 3, 4], 9)).toEqual([3, 5]);
    // Too few seen for the low side: an unknown value can be 0; for the high side: ∞.
    expect(medianRange([5, 6], 9)).toEqual([0, Infinity]);
    // All seen: the median itself, even counts averaging the middle pair.
    expect(medianRange([4, 1, 3, 2], 4)).toEqual([2.5, 2.5]);
    expect(medianRange([1, 2, 3], 4)).toEqual([1.5, 2.5]);
  });
});

/** A deterministic generator, so a failure reproduces. */
function random(seed: number): () => number {
  let state = seed;
  return () => (state = (state * 1103515245 + 12345) % 2147483648) / 2147483648;
}

/** `side`'s values of rounds 1, 2, …, by its position in each round. */
const positions = (side: "base" | "head", values: number[]): Positions => ({
  first: values.filter((_, index) => firstSide(index + 1) === side),
  second: values.filter((_, index) => firstSide(index + 1) !== side),
});

describe("settledVerdict", () => {
  test("a settled verdict is the one every completion of the rounds gives", () => {
    const next = random(7);
    const threshold = { key: "x", label: "x", unit: "", percent: 10, least: 2 };
    // Few distinct values, so ties and exact threshold hits happen; completions include the extremes.
    const value = () => [0, 9, 10, 11, 12, 13, 20, 1000][Math.floor(next() * 8)]!;
    const verdictOf = (base: number[], head: number[]) => regressed(balancedMedian(positions("base", base)), balancedMedian(positions("head", head)), threshold);
    let settled = 0;
    for (let trial = 0; trial < 4000; trial++) {
      const rounds = [2, 5, 6, 7, 9][trial % 5]!;
      const seen = 1 + Math.floor(next() * rounds);
      const base = Array.from({ length: seen }, value), head = Array.from({ length: seen }, value);
      const verdict = settledVerdict(positions("base", base), positions("head", head), rounds, threshold);
      if (seen === rounds) expect(verdict).toBe(verdictOf(base, head));
      if (verdict === undefined) continue;
      settled++;
      const fill = (values: number[], next: () => number) => [...values, ...Array.from({ length: rounds - seen }, next)];
      for (const [low, high] of [[0, 1e9], [1e9, 0]] as const) {
        expect(verdictOf(fill(base, () => low), fill(head, () => high))).toBe(verdict);
      }
      for (let completion = 0; completion < 20; completion++) {
        expect(verdictOf(fill(base, value), fill(head, value))).toBe(verdict);
      }
    }
    expect(settled).toBeGreaterThan(1000);
  });

  test("any increase of a zero-tolerance metric is a regression", () => {
    const frames = THRESHOLDS.find(threshold => threshold.key === "idleFrames")!;
    const six = (value: number) => Array.from({ length: 6 }, () => value);
    expect(settledVerdict(positions("base", six(0)), positions("head", six(0)), 9, frames)).toBe(false);
    expect(settledVerdict(positions("base", six(0)), positions("head", six(1)), 9, frames)).toBe(true);
    // After 5 of 9 rounds the PR has run second only twice of 4: its median there is still open.
    expect(settledVerdict(positions("base", six(0).slice(1)), positions("head", six(0).slice(1)), 9, frames)).toBeUndefined();
  });
});

interface Fixture { keys: string[]; gates: Record<string, { cells: string[]; rounds: [cell: number, side: 0 | 1, values: (number | null)[]][][] }> }

const names = { base: "base.exe", head: "head.exe" };
const inCells = (cells: Cell[]) => (row: Row) => cells.some(cell => cell.scene === row.scene && cell.renderer === row.renderer);

/**
 * Runs recorded rounds through a gate with early stop and one without. A settled cell's full runs
 * never reach the gate; its PR build's first-frame run stands in for the recorded PR run (a run
 * that failed in the recording fails there too).
 */
function replay(cells: Cell[], rows: Row[][], scale = 1) {
  const rounds = rows.length - 1;
  const full = new Gate(cells, names, rounds, false, { scale }), early = new Gate(cells, names, rounds, true, { scale });
  let runs = 0;
  for (let index = 0; index <= rounds; index++) {
    full.add(index, cells, rows[index]!);
    const active = early.active(index), probed = early.probed(index);
    early.add(index, active, rows[index]!.filter(inCells(active)));
    early.addProbes(index, probed, rows[index]!.filter(row => inCells(probed)(row) && row.exe === names.head));
    if (index > 0) runs += 2 * active.length;
  }
  return { full, early, runs };
}

/** A problem without its summary line, whose medians are those of the rounds a cell ran. */
const identity = (problems: Problem[]) => problems.map(({ text: _, ...problem }) => problem).sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));

describe("early stop on recorded gates", async () => {
  const fixture = await Bun.file(join(import.meta.dir, "../tests/fixtures/bench-gate/rounds.json")).json() as Fixture;
  const recordedGates = Object.entries(fixture.gates).map(([name, recorded]) => {
    const cells: Cell[] = recorded.cells.map(cell => ({ scene: cell.split(":")[0]!, renderer: cell.split(":")[1]! }));
    const rows = recorded.rounds.map(round => round.map(([cell, side, values]) => ({
      exe: side ? names.head : names.base, ...cells[cell], ...Object.fromEntries(fixture.keys.map((key, index) => [key, values[index]])),
    }) as Row));
    return { name, cells, rows };
  });

  for (const { name, cells, rows } of recordedGates) {
    test(`${name}: every verdict and problem matches all rounds`, () => {
      const { full, early, runs } = replay(cells, rows);
      const rounds = rows.length - 1;
      expect(early.report().verdicts).toEqual(full.report().verdicts);
      expect(identity(early.report().problems)).toEqual(identity(full.report().problems));
      expect(runs).toBeLessThan(2 * rounds * cells.length);
      console.log(`${name}: ${runs}/${2 * rounds * cells.length} runs; rounds used ${cells.map(cell => early.used.get(`${cell.scene} · ${cell.renderer}`)).join(" ")}`);
    });

    test(`${name}: at the suspicion threshold too`, () => {
      const { full, early } = replay(cells, rows, SUSPICION);
      expect(early.report().verdicts).toEqual(full.report().verdicts);
      expect(identity(early.report().problems)).toEqual(identity(full.report().problems));
    });
  }

  test("a PR run lost in round 7 of a cell settled before it fails the gate", () => {
    const { name, cells, rows } = recordedGates.find(({ name }) => name === "gate6-bun")!;
    const settled = cells.find(cell => replay(cells, rows).early.used.get(`${cell.scene} · ${cell.renderer}`)! < 7);
    expect(settled, `${name} has a cell settled before round 7`).toBeDefined();
    const lost = rows.map((round, index) => index === 7 ? round.filter(row => !(inCells([settled!])(row) && row.exe === names.head)) : round);
    const { full, early } = replay(cells, lost);
    const loss = expect.objectContaining({ kind: "lost", round: 7, side: "head", cell: `${settled!.scene} · ${settled!.renderer}` });
    // Both fail on the lost run; the full run also counts the metrics that round lacks.
    expect(early.report().problems).toContainEqual(loss);
    expect(full.report().problems).toContainEqual(loss);
  });
});

describe("Gate", () => {
  const cells = [{ scene: "fixed", renderer: "cpu" }];
  const row = (exe: string, without?: string): Row => ({
    exe, scene: "fixed", renderer: "cpu", ...Object.fromEntries(THRESHOLDS.filter(({ key }) => key !== without).map(({ key }) => [key, 1])),
  });

  test("a metric missing on both sides never settles a cell", () => {
    const gate = new Gate(cells, names, 9);
    for (let index = 0; index <= 9; index++) gate.add(index, gate.active(index), [row(names.base, "minFrames"), row(names.head, "minFrames")]);
    expect(gate.used.get("fixed · cpu")).toBe(9);
    const settling = new Gate(cells, names, 9);
    for (let index = 0; index <= 9; index++) settling.add(index, settling.active(index), [row(names.base), row(names.head)]);
    expect(settling.used.get("fixed · cpu")).toBeLessThan(9);
  });

  test("ROUNDS must be an integer of at least 2", () => {
    for (const rounds of [0, 1, -1, 2.5, Number.NaN]) expect(() => new Gate(cells, names, rounds)).toThrow("ROUNDS must be an integer of at least 2");
  });

  /** The problems of a 9-round gate whose runs measure `firstFrameMs(side, ran first in its round)` and 1 for every other metric. */
  function firstFrameProblems(firstFrameMs: (side: "base" | "head", first: boolean) => number): string[] {
    const gate = new Gate(cells, names, 9);
    for (let index = 0; index <= 9; index++) {
      const rows = (["base", "head"] as const).map((side): Row => ({ ...row(names[side]), firstFrameMs: firstFrameMs(side, firstSide(index) === side) }));
      gate.add(index, gate.active(index), rows);
      gate.addProbes(index, gate.probed(index), rows.filter(row => row.exe === names.head));
    }
    return gate.report().problems.map(problem => problem.text);
  }

  test("the run that comes first in a round being slower fails neither build", () => {
    // CI, fixed scene: a first frame of about 390 ms as the first run of a round, 300 ms as the second, on both builds.
    expect(firstFrameProblems((_, first) => first ? 390 : 300)).toEqual([]);
  });

  test("a PR slower in both positions still fails", () => {
    expect(firstFrameProblems((side, first) => (first ? 390 : 300) * (side === "head" ? 1.2 : 1))).toEqual([expect.stringContaining("first frame")]);
  });
});

describe("confirmation", () => {
  const cells = [{ scene: "fixed", renderer: "cpu" }];
  const ones = Object.fromEntries(THRESHOLDS.map(({ key }) => [key, 1]));

  /**
   * runGate over one cell whose runs report 1 for every metric and a 200 ms first frame, changed by
   * `change(side, round, confirming)`: null loses the run, an undefined value leaves a metric out;
   * `fail` makes the confirmation's bench-compare fail. Also returns the names of the bench-compare calls.
   */
  async function gate(change: (side: "base" | "head", round: number, confirming: boolean) => Row | null, fail = false) {
    const calls: string[] = [];
    const outcome = await runGate(cells, names, 9, async ({ name, order, cells }) => {
      const confirming = name.startsWith("confirm-"), round = Number(/round-(\d+)/.exec(name)![1]);
      if (fail && confirming) throw new Error(`bench-compare failed in ${name}.`);
      calls.push(name);
      return order.flatMap(side => {
        const changed = change(side, round, confirming);
        return changed === null ? [] : cells.map(cell => ({ exe: names[side], ...cell, ...ones, firstFrameMs: 200, ...changed }));
      });
    });
    return { ...outcome, calls, failing: outcome.problems.map(({ kind, metric }) => `${kind}${metric ? `: ${metric}` : ""}`) };
  }
  /** The PR's first frame: `first` ms in the first measurement, `second` in the confirmation (base: 200). */
  const prFirstFrame = (first: number, second: number) => (side: "base" | "head", _round: number, confirming: boolean): Row => side === "head" ? { firstFrameMs: confirming ? second : first } : {};
  // First frame's thresholds are +10% and +15 ms; 214 ms is over 0.6 of both, not over both.
  const suspected = 214;

  test("a gate without a suspicion measures nothing more", async () => {
    const { failing, calls } = await gate(() => ({}));
    expect(failing).toEqual([]);
    expect(calls.filter(name => name.startsWith("confirm-"))).toEqual([]);
  });

  test("a regression the confirmation does not find over the threshold passes, named as a suspicion", async () => {
    const { failing, unconfirmed, calls } = await gate(prFirstFrame(300, suspected));
    expect(failing).toEqual([]);
    expect(unconfirmed.map(problem => problem.text)).toEqual([expect.stringContaining("first frame 200 → 300 ms (+100 (+50.0%)), over the suspicion threshold +6% and +9 ms (0.6 × +10% and +15 ms)")]);
    expect(calls).toContain("confirm-round-1");
  });

  test("a regression the confirmation repeats fails, named with its threshold", async () => {
    const { failing, problems } = await gate(prFirstFrame(300, 300));
    expect(failing).toEqual(["regression: first frame"]);
    expect(problems[0]!.text).toEndWith("first frame 200 → 300 ms (+100 (+50.0%)), over the threshold +10% and +15 ms");
  });

  test("a first measurement under the threshold but over the suspicion threshold is confirmed", async () => {
    expect((await gate(prFirstFrame(suspected, 300))).failing).toEqual(["regression: first frame"]);
  });

  test("threads whose medians alone jump past the threshold pass the confirmation, and 2 more threads fail it", async () => {
    // Runs of 17 or 19 threads, three more of 19 on the PR: 2 apart by medians, 0.7 by averages.
    const threads = (more: number) => (side: "base" | "head", round: number, confirming: boolean): Row => {
      if (!confirming) return { threads: side === "head" ? 20 : 17 };
      return { threads: side === "head" ? (round > 3 ? 19 : 17) + more : round > 6 ? 19 : 17 };
    };
    const chance = await gate(threads(0));
    expect(chance.failing).toEqual([]);
    expect(chance.unconfirmed.map(problem => problem.metric)).toEqual(["threads"]);
    expect((await gate(threads(2))).failing).toEqual(["regression: threads"]);
  });

  test("a confirmation that loses a run, misses the number on one or both sides, or cannot run fails", async () => {
    const regression = prFirstFrame(300, 300);
    const lost = await gate((side, round, confirming) => confirming && side === "head" ? null : regression(side, round, confirming));
    expect(lost.failing).toContain("lost");
    const missing = await gate((side, round, confirming) => confirming && side === "head" ? { firstFrameMs: undefined } : regression(side, round, confirming));
    expect(missing.failing).toEqual(["missing: first frame"]);
    const neither = await gate((side, round, confirming) => confirming ? { firstFrameMs: undefined } : regression(side, round, confirming));
    expect(neither.failing).toEqual(["missing: first frame"]);
    await expect(gate(regression, true)).rejects.toThrow("bench-compare failed in confirm-round-1.");
  });

  test("a first measurement with a regression and a lost run or a missing number fails whatever the confirmation would find", async () => {
    const clean = prFirstFrame(300, 200);
    const lost = await gate((side, round, confirming) => side === "head" && round === 0 && !confirming ? null : clean(side, round, confirming));
    expect(lost.failing).toEqual(["lost"]);
    const missing = await gate((side, round, confirming) => side === "head" && round === 1 && !confirming ? { ...clean(side, round, confirming), threads: undefined } : clean(side, round, confirming));
    expect(missing.failing).toEqual(["missing: threads"]);
  });
});

describe("thresholds", () => {
  /** The regressions of a 9-round gate whose every round measures `base` and `head` values for each cell. */
  function regressions(cells: Cell[], base: Record<string, number>, head: Record<string, number>): string[] {
    const row = (exe: string, cell: Cell, values: Record<string, number>): Row => ({ exe, ...cell, ...Object.fromEntries(THRESHOLDS.map(({ key }) => [key, 1])), ...values });
    const gate = new Gate(cells, names, 9);
    for (let index = 0; index <= 9; index++) {
      const active = gate.active(index), probed = gate.probed(index);
      gate.add(index, active, active.flatMap(cell => [row(names.base, cell, base), row(names.head, cell, head)]));
      gate.addProbes(index, probed, probed.map(cell => row(names.head, cell, head)));
    }
    const { problems } = gate.report();
    expect(problems.filter(problem => problem.kind !== "regression")).toEqual([]);
    return problems.map(problem => `${problem.cell}: ${problem.metric}`).sort();
  }
  const cell = (scene: string): Cell => ({ scene, renderer: "auto" });

  test("a real regression of each newly gated metric fails", () => {
    const changes: [string, string, number, number][] = [
      ["wsMb", "working set (idle)", 140, 150],
      ["minWsMb", "working set (minimized)", 170, 180],
      ["gpuMb", "GPU memory", 55, 66],
      ["minThreads", "threads (minimized)", 43, 45],
      ["handles", "handles", 402, 407],
    ];
    for (const [key, label, base, head] of changes) {
      expect(regressions([cell("components")], { [key]: base }, { [key]: head })).toEqual([`components · auto: ${label}`]);
      expect(regressions([cell("components")], { [key]: base }, { [key]: base })).toEqual([]);
    }
  });

  test("a scene's own thresholds apply to that scene only", () => {
    // Above the defaults, within the images and vlist-100k thresholds.
    const base = { wsPeakMb: 200, minPrivateMb: 300, idleCpuPct: 0.34, minCpuPct: 0.34, busyCpuPct: 30 };
    const head = { wsPeakMb: 210, minPrivateMb: 315, idleCpuPct: 2.04, minCpuPct: 2.04, busyCpuPct: 38 };
    expect(regressions([cell("images"), cell("vlist-100k"), cell("components")], base, head)).toEqual([
      "components · auto: busy CPU (scroll + hover)", "components · auto: idle CPU", "components · auto: minimized CPU",
      "components · auto: peak working set", "components · auto: private memory (minimized)",
      "images · auto: busy CPU (scroll + hover)",
      "vlist-100k · auto: idle CPU", "vlist-100k · auto: minimized CPU",
    ]);
    expect(regressions([cell("vlist-100k")], base, { ...base, busyCpuPct: 45 })).toEqual(["vlist-100k · auto: busy CPU (scroll + hover)"]);
    // Above the scene's own thresholds: a regression there too.
    expect(regressions([cell("images")], base, { wsPeakMb: 225, minPrivateMb: 320, idleCpuPct: 3.74, minCpuPct: 3.74 })).toEqual([
      "images · auto: idle CPU", "images · auto: minimized CPU", "images · auto: peak working set", "images · auto: private memory (minimized)",
    ]);
  });
});
