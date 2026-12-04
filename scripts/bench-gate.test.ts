import { describe, expect, test } from "bun:test";
import { join } from "node:path";
import { Gate, THRESHOLDS, median, medianRange, regressed, settledVerdict, type Cell, type Problem, type Row } from "./bench-gate";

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

describe("settledVerdict", () => {
  test("a settled verdict is the one every completion of the rounds gives", () => {
    const next = random(7);
    const threshold = { key: "x", label: "x", unit: "", percent: 10, least: 2 };
    // Few distinct values, so ties and exact threshold hits happen; completions include the extremes.
    const value = () => [0, 9, 10, 11, 12, 13, 20, 1000][Math.floor(next() * 8)]!;
    let settled = 0;
    for (let trial = 0; trial < 4000; trial++) {
      const rounds = [5, 6, 7, 9][trial % 4]!;
      const seen = 1 + Math.floor(next() * rounds);
      const base = Array.from({ length: seen }, value), head = Array.from({ length: seen }, value);
      const verdict = settledVerdict(base, head, rounds, threshold);
      if (seen === rounds) expect(verdict).toBe(regressed(median(base), median(head), threshold));
      if (verdict === undefined) continue;
      settled++;
      const fill = (values: number[], next: () => number) => [...values, ...Array.from({ length: rounds - seen }, next)];
      for (const [low, high] of [[0, 1e9], [1e9, 0]] as const) {
        expect(regressed(median(fill(base, () => low)), median(fill(head, () => high)), threshold)).toBe(verdict);
      }
      for (let completion = 0; completion < 20; completion++) {
        expect(regressed(median(fill(base, value)), median(fill(head, value)), threshold)).toBe(verdict);
      }
    }
    expect(settled).toBeGreaterThan(1000);
  });

  test("any increase of a zero-tolerance metric is a regression", () => {
    const threads = THRESHOLDS.find(threshold => threshold.key === "threads")!;
    expect(settledVerdict([24, 24, 24, 24, 24], [24, 24, 24, 24, 24], 9, threads)).toBe(false);
    expect(settledVerdict([24, 24, 24, 24, 24], [25, 25, 25, 25, 25], 9, threads)).toBe(true);
    expect(settledVerdict([24, 24, 24, 24], [24, 24, 24, 24], 9, threads)).toBeUndefined();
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
function replay(cells: Cell[], rows: Row[][]) {
  const rounds = rows.length - 1;
  const full = new Gate(cells, names, rounds, false), early = new Gate(cells, names, rounds);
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

  test("ROUNDS must be a positive integer", () => {
    for (const rounds of [0, -1, 2.5, Number.NaN]) expect(() => new Gate(cells, names, rounds)).toThrow("ROUNDS must be a positive integer");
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
      ["handles", "handles", 402, 406],
    ];
    for (const [key, label, base, head] of changes) {
      expect(regressions([cell("components")], { [key]: base }, { [key]: head })).toEqual([`components · auto: ${label}`]);
      expect(regressions([cell("components")], { [key]: base }, { [key]: base })).toEqual([]);
    }
  });

  test("a scene's own thresholds apply to that scene only", () => {
    // Above the defaults, within the images and vlist-100k thresholds.
    const base = { wsPeakMb: 200, minPrivateMb: 300, idleCpuPct: 0.34, minCpuPct: 0.34, busyCpuPct: 30 };
    const head = { wsPeakMb: 210, minPrivateMb: 310, idleCpuPct: 2.04, minCpuPct: 2.04, busyCpuPct: 38 };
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
