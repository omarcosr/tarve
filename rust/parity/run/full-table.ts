// One table of a full-run.ps1 run, one row per fixture: static parity, the reactive check by kind
// (value: a prop A -> B and the style pairs; absent: absent -> A -> absent; children), the style
// and class matrix (its instances, then its reactive cases) and the event check; and failures.tsv
// with the first line of every failure. Matrix and events are compared again here from the
// goldens and Rust documents the drivers kept (rust/parity/compare.ts), static and reactive read
// from the drivers' results.
//   bun rust/parity/run/full-table.ts <run folder>   (from the frozen copy; reads <run folder>/{static,matrix,events};
//                                     FULL_FIXTURES: the fixtures a partial run named)
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

type Case = { fixture: string; name: string; absent: boolean };
type Report = { failures: string[]; exempted: string[]; unstable: string[] };
const RUN = resolve(process.argv[2]!);
const { compareRuns } = await import(join(process.cwd(), "rust/parity/compare.ts")) as { compareRuns: (golden: unknown[], actual: unknown[], filter?: string, fixtures?: string[]) => Report };
const casesOf = async (index: string) => (await import(join(process.cwd(), index)) as { cases: Case[] }).cases;
const reactiveCases = await casesOf("rust/parity/generated/reactive/index");
const matrixCases = await casesOf("rust/parity/generated/matrix/reactive/index");
const read = (file: string) => JSON.parse(readFileSync(file, "utf8"));
const entriesOf = (check: string): any[] | undefined => {
  const file = join(RUN, check, "results.json");
  return existsSync(file) ? (read(file) as any[]).filter(Boolean) : undefined;
};
const frozen = existsSync("FROZEN.txt") ? readFileSync("FROZEN.txt", "utf8").trim().split(/\r?\n/)[0]! : "FROZEN.txt missing";

const COLUMNS = ["static", "value", "absent", "children", "matrix", "matrix reactive", "events"] as const;
type Column = typeof COLUMNS[number];
const rows = new Map<string, Partial<Record<Column, string>>>();
const set = (fixture: string, column: Column, text: string) => rows.set(fixture, { ...rows.get(fixture), [column]: text });
const lines: string[] = [];
const fail = (fixture: string, check: string, line: string) => lines.push(`${fixture}\t${check}\t${line.split("\n").map(part => part.trim()).join(" | ")}`);
const summary: string[] = [];
const runs: string[] = [];
const ran = (check: string, entries: any[]) => {
  const logs = entries.flatMap(e => e.logs ?? []);
  const peak = Math.max(0, ...logs.map((l: any) => l.peakMb ?? 0));
  runs.push(`${check}: ${entries.length} build batch${entries.length === 1 ? "" : "es"}, ${logs.length} cargo runs, ${Math.round(logs.reduce((s: number, l: any) => s + (l.seconds ?? 0), 0) / 60)} min, peak ${peak} MB`);
};

/** The case a reactive failure line is about: the longest case name it starts with. */
function reactiveTally(cases: Case[], check: string, kinds: boolean) {
  const names = cases.map(c => c.name).sort((a, b) => b.length - a.length);
  const caseOf = (line: string) => names.find(n => line.startsWith(n + ": "));
  type Tally = { followed: number; failed: number; exempt: number; notCompiled: number; total: number };
  const tally = (): Tally => ({ followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 });
  const totals: Record<string, Tally> = {};
  const cell = (t: Tally) => t.total ? `${t.followed}/${t.total}${t.failed ? `, ${t.failed} fail${t.notCompiled ? ` (${t.notCompiled} no compile)` : ""}` : ""}${t.exempt ? `, ${t.exempt} exempt` : ""}` : "-";
  const kindOf = (c: Case) => !kinds ? "cases" : c.absent ? "absent" : / children |^\S+ items: /.test(c.name) ? "children" : "value";
  const byFixture = new Map<string, Case[]>();
  for (const c of cases) byFixture.set(c.fixture, [...byFixture.get(c.fixture) ?? [], c]);
  /** The tallies of `fixture`'s cases in a reactive.json (`reactive`), or undefined when none ran. */
  const of = (fixture: string, reactive: any, absentBuilt: boolean): Record<string, Tally> => {
    const failures = new Map<string, string>();
    for (const f of reactive?.failures ?? []) {
      const name = caseOf(f);
      if (name) failures.set(name, f.slice(name.length + 2));
    }
    const out: Record<string, Tally> = {};
    for (const c of byFixture.get(fixture) ?? []) {
      if (c.absent && !absentBuilt) continue;
      const t = out[kindOf(c)] ??= tally();
      t.total++;
      const why = failures.get(c.name);
      if (reactive?.exempt?.[c.name] !== undefined) t.exempt++;
      else if (why !== undefined) {
        t.failed++;
        if (/^does not compile/.test(why)) t.notCompiled++;
        fail(fixture, `${check} ${kindOf(c)}`, `${c.name}: ${why}`);
      } else t.followed++;
    }
    for (const [kind, t] of Object.entries(out)) {
      const sum = totals[kind] ??= tally();
      for (const key of Object.keys(t) as (keyof Tally)[]) sum[key] += t[key];
    }
    return out;
  };
  /** Failures of no fixture's case (the structural ones). */
  const unowned = (reactive: any) => {
    for (const f of reactive?.failures ?? []) {
      const name = caseOf(f);
      if (!name || !cases.find(c => c.name === name)?.fixture) fail("(no fixture)", check, f);
    }
  };
  return { of, cell, totals, unowned };
}

// Static parity and the reactive check (static-driver.ts: one build per batch, both tests).
const staticEntries = entriesOf("static");
if (staticEntries) {
  ran("static + reactive", staticEntries);
  const reactive = reactiveTally(reactiveCases, "reactive", true);
  const counts = { equal: 0, differ: 0, noCompile: 0, noResult: 0 };
  for (const entry of staticEntries) {
    const file = entry.reactive ? read(join(RUN, "static", entry.reactive)) : undefined;
    reactive.unowned(file);
    const absentBuilt = String(entry.features ?? "").split(",").includes("absent");
    for (const fixture of entry.fixtures as string[]) {
      const compile = entry.parityCompile?.[fixture];
      if (compile) {
        set(fixture, "static", `does not compile: ${compile}`); counts.noCompile++;
        fail(fixture, "static", `does not compile: ${compile}`);
        for (const column of ["value", "absent", "children"] as const) set(fixture, column, "not run");
        continue;
      }
      if (!entry.built || !entry.parity?.summary) {
        set(fixture, "static", entry.stuck ? `no result (${entry.stuck})` : "no result"); counts.noResult++;
      } else {
        const differ: string[] = entry.parity.fails[fixture] ?? [];
        set(fixture, "static", differ.length ? `${differ.length} differ` : "all equal");
        if (differ.length) counts.differ++; else counts.equal++;
        for (const d of differ) fail(fixture, "static", d);
      }
      if (!file) { for (const column of ["value", "absent", "children"] as const) set(fixture, column, "no result"); continue; }
      const t = reactive.of(fixture, file, absentBuilt);
      set(fixture, "value", reactive.cell(t.value ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 }));
      set(fixture, "absent", absentBuilt ? reactive.cell(t.absent ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 }) : "not built");
      set(fixture, "children", reactive.cell(t.children ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 }));
    }
  }
  const every = [...readFileSync("rust/parity/src/fixtures/mod.rs", "utf8").matchAll(/^\s*\/\/\/ (.+)\r?\n(?:\s*#\[.*\]\r?\n)*\s*pub mod \w+;/gm)].map(m => m[1]!.trim());
  // A run on part of the fixtures (full-run.ps1 -Fixtures) names no other.
  const held = new Set(staticEntries.flatMap(e => e.fixtures as string[]));
  if (!process.env.FULL_FIXTURES) for (const fixture of every.filter(f => !held.has(f))) { set(fixture, "static", "not run"); counts.noResult++; }
  summary.push(`static: ${counts.equal} fixtures all equal, ${counts.differ} differ, ${counts.noCompile} do not compile${counts.noResult ? `, ${counts.noResult} no result` : ""}`);
  summary.push(`reactive: value ${reactive.cell(reactive.totals.value ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 })}; absent ${reactive.cell(reactive.totals.absent ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 })}; children ${reactive.cell(reactive.totals.children ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 })}`);
} else summary.push("static + reactive: not run");

/** The golden scenario a failure line is about: the longest name it starts with (then `#`, `:` or ` (`). */
const scenarioOf = (names: string[]) => {
  const sorted = [...names].sort((a, b) => b.length - a.length);
  return (line: string) => sorted.find(n => line.startsWith(n) && /^(#|: | \()/.test(line.slice(n.length)));
};

// The matrix: a surface's style and class sweeps, each instance compared apart (`Name/matrix:style[label]`);
// an instance TSX cannot render is left out of both sides, one Rust cannot compile is a placeholder.
const matrixEntries = entriesOf("matrix");
if (matrixEntries) {
  ran("matrix", matrixEntries);
  const reactive = reactiveTally(matrixCases, "matrix reactive", false);
  const counts = { instances: 0, equal: 0, differ: 0, exempt: 0, noCompile: 0, tsx: 0, noResult: 0 };
  for (const entry of matrixEntries) {
    if (!entry.built || !entry.golden || !entry.rust) {
      for (const fixture of entry.fixtures as string[]) { set(fixture, "matrix", entry.stuck ? `no result (${entry.stuck})` : "no result"); counts.noResult++; }
      continue;
    }
    const golden = read(join(RUN, "matrix", entry.golden)), rust = read(join(RUN, "matrix", entry.rust));
    const report = compareRuns(golden.scenarios, rust.scenarios);
    // Each instance (`label`: its own, or the scenario's after `/matrix:` when it holds one alone).
    const units = (golden.scenarios as { name: string; instances?: string[] }[]).flatMap(s => s.instances
      ? s.instances.map(label => ({ name: `${s.name}[${label}]`, fixture: s.name.split("/")[0]!, label }))
      : [{ name: s.name, fixture: s.name.split("/")[0]!, label: s.name.split("/matrix:")[1] ?? s.name }]);
    const unitOf = scenarioOf(units.map(u => u.name));
    const scenarioNameOf = scenarioOf((golden.scenarios as { name: string }[]).map(s => s.name));
    const failed = new Map<string, string>();
    for (const f of report.failures) {
      const name = unitOf(f);
      if (name) { if (!failed.has(name)) failed.set(name, f); continue; }
      // A failure of a whole sweep (its document not comparable instance by instance).
      const scenario = scenarioNameOf(f);
      fail(scenario ? scenario.split("/")[0]! : "(matrix)", "matrix", f);
      if (scenario) for (const u of units) if (u.name.startsWith(`${scenario}[`) && !failed.has(u.name)) failed.set(u.name, f);
    }
    const exempted = new Set(report.exempted);
    const file = entry.reactive ? read(join(RUN, "matrix", entry.reactive)) : undefined;
    reactive.unowned(file);
    for (const fixture of entry.fixtures as string[]) {
      const own = units.filter(u => u.fixture === fixture);
      const tsx = Object.keys(entry.tsLeftOut ?? {}).filter(k => k.split(" ")[0] === fixture).length;
      let differ = 0, noCompile = 0, exempt = 0;
      for (const u of own) {
        const f = failed.get(u.name);
        if (!f) { if (exempted.has(u.name)) exempt++; continue; }
        if (entry.compileSkip?.[`${fixture} ${u.label}`] !== undefined) { noCompile++; fail(fixture, "matrix", `${u.name}: does not compile: ${entry.compileSkip[`${fixture} ${u.label}`]}`); continue; }
        differ++;
        if (unitOf(f) === u.name) fail(fixture, "matrix", f);
      }
      const equal = own.length - differ - noCompile - exempt;
      Object.assign(counts, { instances: counts.instances + own.length, equal: counts.equal + equal, differ: counts.differ + differ, exempt: counts.exempt + exempt, noCompile: counts.noCompile + noCompile, tsx: counts.tsx + tsx });
      set(fixture, "matrix", `${equal}/${own.length} equal${differ ? `, ${differ} differ` : ""}${exempt ? `, ${exempt} exempt` : ""}${noCompile ? `, ${noCompile} no compile` : ""}${tsx ? `, ${tsx} TSX left out` : ""}`);
      const t = file ? reactive.of(fixture, file, true).cases : undefined;
      set(fixture, "matrix reactive", file ? reactive.cell(t ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 }) : "no result");
    }
  }
  summary.push(`matrix: ${counts.equal}/${counts.instances} instances equal, ${counts.differ} differ, ${counts.exempt} exempt, ${counts.noCompile} do not compile, ${counts.tsx} TSX left out${counts.noResult ? `; ${counts.noResult} surfaces no result` : ""}`);
  summary.push(`matrix reactive: ${reactive.cell(reactive.totals.cases ?? { followed: 0, failed: 0, exempt: 0, notCompiled: 0, total: 0 })}`);
} else summary.push("matrix: not run");

// The event check: each scenario's failures (a difference, `node lost`, `focus lost`, `root replaced`).
const eventsResult = existsSync(join(RUN, "events", "result.json")) ? read(join(RUN, "events", "result.json")) : undefined;
if (eventsResult) {
  runs.push(`events: ${eventsResult.logs.length} cargo runs, ${Math.round(eventsResult.logs.reduce((s: number, l: any) => s + (l.seconds ?? 0), 0) / 60)} min, peak ${Math.max(0, ...eventsResult.logs.map((l: any) => l.peakMb ?? 0))} MB`);
  const golden = read(join(RUN, "events", "golden.json"));
  const fixtures: string[] | undefined = eventsResult.fixtures;
  const scenarios = (golden.scenarios as { name: string }[]).filter(s => !fixtures || fixtures.includes(s.name.split("/")[0]!));
  const counts = { scenarios: scenarios.length, equal: 0, failed: 0, unstable: 0 };
  const kinds = new Map<string, number>();
  for (const f of golden.failed ?? []) fail(String(f.name ?? "?").split("/")[0]!, "events", `TSX stopped: ${f.name}: ${f.error}`);
  if (!eventsResult.built) {
    for (const s of scenarios) set(s.name.split("/")[0]!, "events", `no result (${eventsResult.stuck ?? "not built"})`);
    summary.push(`events: no result (${eventsResult.stuck ?? "not built"})`);
  } else {
    const rust = read(join(RUN, "events", "rust.json"));
    const report = compareRuns(golden.scenarios, rust.scenarios, undefined, fixtures);
    const nameOf = scenarioOf(scenarios.map(s => s.name));
    const byScenario = new Map<string, string[]>();
    for (const f of report.failures) {
      const name = nameOf(f);
      if (!name) { fail("(events)", "events", f); continue; }
      byScenario.set(name, [...byScenario.get(name) ?? [], f]);
    }
    const unstable = new Set(report.unstable.map(u => u.slice(0, u.indexOf(": "))));
    const kindOf = (f: string) => /: node lost: /.test(f) ? "node lost" : /: focus lost: /.test(f) ? "focus lost" : /: root replaced: /.test(f) ? "root replaced"
      : /: not rendered by Rust$/.test(f) ? (eventsResult.skip?.[nameOf(f)!] ? "no compile" : "not rendered") : /: Rust failed: /.test(f) ? "Rust failed" : "document differs";
    const byFixture = new Map<string, { total: number; equal: number; unstable: number; kinds: Map<string, number> }>();
    for (const s of scenarios) {
      const fixture = s.name.split("/")[0]!;
      const row = byFixture.get(fixture) ?? { total: 0, equal: 0, unstable: 0, kinds: new Map() };
      byFixture.set(fixture, row);
      row.total++;
      const found = byScenario.get(s.name);
      if (unstable.has(s.name)) { row.unstable++; counts.unstable++; continue; }
      if (!found) { row.equal++; counts.equal++; continue; }
      counts.failed++;
      for (const kind of new Set(found.map(kindOf))) { row.kinds.set(kind, (row.kinds.get(kind) ?? 0) + 1); kinds.set(kind, (kinds.get(kind) ?? 0) + 1); }
      for (const f of found) fail(fixture, "events", eventsResult.skip?.[s.name] && /not rendered by Rust$/.test(f) ? `${f}: ${eventsResult.skip[s.name]}` : f);
    }
    for (const [fixture, row] of byFixture) {
      set(fixture, "events", `${row.equal}/${row.total} equal${[...row.kinds].map(([kind, n]) => `, ${n} ${kind}`).join("")}${row.unstable ? `, ${row.unstable} TSX unstable` : ""}`);
    }
    summary.push(`events: ${counts.equal}/${counts.scenarios} scenarios equal, ${counts.failed} fail (${[...kinds].map(([kind, n]) => `${n} ${kind}`).join(", ") || "none"})${counts.unstable ? `, ${counts.unstable} TSX unstable` : ""}`);
  }
} else summary.push("events: not run");

const cell = (text: string | undefined) => (text ?? "").replace(/\|/g, "\\|");
const table = [
  `# ${frozen}`, "", ...summary.map(s => `- ${s}`), "", ...runs.map(r => `- ${r}`), "",
  `| fixture | ${COLUMNS.join(" | ")} |`, `|${COLUMNS.map(() => "---|").join("")}---|`,
  ...[...rows].sort(([a], [b]) => a.localeCompare(b)).map(([fixture, row]) => `| ${fixture} | ${COLUMNS.map(c => cell(row[c])).join(" | ")} |`),
].join("\n") + "\n";
writeFileSync(join(RUN, "TABLE.md"), table);
writeFileSync(join(RUN, "failures.tsv"), [`# ${frozen}`, ...summary.map(s => `# ${s}`), "# fixture<TAB>check<TAB>first line", ...lines].join("\n") + "\n");
console.log(summary.join("\n"));
console.log(`${rows.size} fixtures, ${lines.length} failure lines -> ${join(RUN, "TABLE.md")}, failures.tsv`);
