// The static run: every fixture, parity and the reactive check (TABLE_FEATURES, default
// `reactive,absent`) in one cargo invocation per batch, so that each batch builds the parity crate
// once. Batches are packed by the generated code they compile so that a build's peak memory stays
// under TABLE_MEMORY_GB: each build's peak is measured (memjob.py) and the model (peak MB = base +
// per-KB × KB, TABLE_MODEL="base,perKb" to start) takes the largest per-KB seen before the next batch.
// A batch whose build fails drops the fixtures whose module does not compile and leaves the
// reactive groups that do not compile out (TARVE_PARITY_REACTIVE_SKIP), then builds again.
// Run from the checkout it checks (full-run.ps1 runs it in a frozen copy); output in TABLE_OUT
// (default rust/parity/out/table-run):
//   bun rust/parity/run/static-driver.ts
import { closeSync, copyFileSync, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const OUT = resolve(process.env.TABLE_OUT ?? "rust/parity/out/table-run");
mkdirSync(OUT, { recursive: true });
const FEATURES = process.env.TABLE_FEATURES ?? "reactive,absent";
const ABSENT = FEATURES.split(",").includes("absent");
const BUDGET_MB = Number(process.env.TABLE_MEMORY_GB ?? "6") * 1024;
const TMP = join(process.env.CARGO_TARGET_DIR ?? "rust/target", "tmp", "parity");
const MEMJOB = join(import.meta.dir, "memjob.py");
const resultsFile = join(OUT, "results.json");
const results: any[] = existsSync(resultsFile) ? JSON.parse(readFileSync(resultsFile, "utf8")) : [];

/** Generated module -> fixture, from the `/// Name` line above each `pub mod`. */
function modules(index: string): Map<string, string> {
  const out = new Map<string, string>();
  let fixture: string | undefined;
  for (const line of readFileSync(index, "utf8").split(/\r?\n/).map(l => l.trim())) {
    if (line.startsWith("/// ")) fixture = line.slice(4);
    else if (line.startsWith("pub mod ") && fixture) { out.set(line.slice(8, -1), fixture); fixture = undefined; }
  }
  return out;
}
const fixtureOf = modules("rust/parity/src/fixtures/mod.rs");
const reactiveOf = modules("rust/parity/src/reactive/mod.rs");
const moduleOf = (map: Map<string, string>, fixture: string) => [...map].find(([, f]) => f === fixture)?.[0];

/**
 * KB of generated code a fixture adds to the build, its macros expanded: each `inst!(…)`/`kids!(…)`
 * case is the base's markup again (its absent cases only with the feature).
 */
function compiledKb(fixture: string): number {
  let bytes = 0;
  const parity = moduleOf(fixtureOf, fixture);
  if (parity) bytes += readFileSync(join("rust/parity/src/fixtures", `${parity}.rs`)).length;
  const reactive = moduleOf(reactiveOf, fixture);
  if (reactive) {
    const text = readFileSync(join("rust/parity/src/reactive", `${reactive}.rs`), "utf8");
    const body = (name: string) => new RegExp(`macro_rules! ${name} \\{[\\s\\S]*?view! \\{([\\s\\S]*?)\\n {8}\\}`).exec(text)?.[1]?.length ?? 0;
    const expanded: Record<string, number> = { inst: body("inst"), kids: body("kids") };
    // An absent arm: its cfg line, then the arm, up to the next arm or the end of the match.
    let state: "out" | "cfg" | "arm" = "out";
    for (const line of text.split(/\r?\n/)) {
      if (/^ {12}#\[cfg\(feature = "absent"\)\]$/.test(line)) state = "cfg";
      else if (/^ {12}(\d+|_) => /.test(line)) state = state === "cfg" ? "arm" : "out";
      else if (state === "arm" && (/^ {12}#\[cfg/.test(line) || /^ {0,8}[^\s<]/.test(line))) state = "out";
      if (state !== "out" && !ABSENT) continue;
      bytes += line.length + 1;
      for (const call of line.matchAll(/\b(inst|kids)!\(/g)) bytes += expanded[call[1]!]!;
    }
  }
  return bytes / 1024;
}

const all = [...new Set(fixtureOf.values())];
if (process.argv.includes("--sizes")) {
  const sizes = all.map(f => [f, compiledKb(f)] as const).sort((a, b) => b[1] - a[1]);
  console.log(`${FEATURES}: ${all.length} fixtures, ${Math.round(sizes.reduce((s, [, kb]) => s + kb, 0))} KB; largest ${sizes.slice(0, 8).map(([f, kb]) => `${f} ${Math.round(kb)}`).join(", ")}`);
  const named = process.env.TABLE_FIXTURES?.split(",").filter(Boolean) ?? [];
  if (named.length) console.log(`named: ${Math.round(named.reduce((s, f) => s + compiledKb(f), 0))} KB`);
  process.exit(0);
}
const only = process.env.TABLE_FIXTURES?.split(",").filter(Boolean);
const done = new Set(results.flatMap(r => r?.fixtures ?? []));
const queue = (only ?? all).filter(f => !done.has(f)).map(f => ({ fixture: f, kb: compiledKb(f) })).sort((a, b) => b.kb - a.kb);

const [base0, perKb0] = (process.env.TABLE_MODEL ?? "1350,3.7").split(",").map(Number) as [number, number];
const points: [number, number][] = results.filter(r => r?.peakMb && r.built).map(r => [r.kb, r.peakMb]);
/**
 * The model: the base, and the largest MB per KB a build has needed so far. Peaks vary by fixture
 * far more than a straight line fits (the 01:56 run: 2.7 to 4.0 MB/KB), so the worst ratio packs.
 */
function model(): { base: number; perKb: number } {
  return { base: base0, perKb: Math.max(perKb0, ...points.map(([kb, mb]) => (mb - base0) / kb)) };
}

function cargo(fixtures: string[], skip: string[], log: string): { code: number; seconds: number; peakMb?: number; built: boolean } {
  const fd = openSync(log, "w");
  const started = performance.now();
  const run = Bun.spawnSync(["py", "-3", MEMJOB, "cargo", "test", "--manifest-path", "rust/Cargo.toml", "-p", "tarve-parity", "--features", FEATURES,
    "--no-fail-fast", "--test", "parity", "--test", "reactive", "--", "--nocapture"], {
    env: { ...process.env, TARVE_PARITY_FIXTURES: fixtures.join(","), TARVE_PARITY_REACTIVE_SKIP: skip.join(",") },
    stdout: fd, stderr: fd,
  });
  closeSync(fd);
  const text = readFileSync(log, "utf8");
  const peak = /MEMJOB peak-process-mb=(\d+)/.exec(text);
  return { code: run.exitCode ?? -1, seconds: Math.round((performance.now() - started) / 1000), peakMb: peak ? Number(peak[1]) : undefined, built: /^\s+Running tests[\\/]/m.test(text) };
}

/** Compile errors: file, line, column, message of each error's primary span. */
function errors(log: string): { file: string; line: number; column: number; message: string }[] {
  const out: { file: string; line: number; column: number; message: string }[] = [];
  let message: string | undefined;
  for (const line of readFileSync(log, "utf8").split(/\r?\n/)) {
    const head = /^(error|warning)(\[\w+\])?: (.*)$/.exec(line);
    if (head) { message = head[1] === "error" ? `${head[2] ?? ""} ${head[3]}`.trim() : undefined; continue; }
    const at = /^\s*--> (.*):(\d+):(\d+)$/.exec(line);
    if (at && message) { out.push({ file: at[1]!, line: Number(at[2]), column: Number(at[3]), message }); message = undefined; }
  }
  return out;
}

/** The skip key of a reactive case group that does not compile: the need its cfg names at the error. */
function skipKey(module: string, line: number, column: number): string | undefined {
  const lines = readFileSync(join("rust/parity/src/reactive", `${module}.rs`), "utf8").split(/\r?\n/);
  let needs: string[] | undefined;
  for (let i = line - 1; i >= 0 && !needs; i--) {
    const cfg = /^#\[cfg\(not\(any\((.*)\)\)\)\]$/.exec(lines[i]!);
    if (cfg) needs = [...cfg[1]!.matchAll(/tarve_reactive_skip = "([^"]+)"/g)].map(m => m[1]!);
  }
  if (!needs?.length) return undefined;
  const text = lines[line - 1] ?? "";
  const prop = /^([\w-]+)=\{/.exec(text.slice(column - 1))?.[1] ?? [...text.slice(0, column - 1).matchAll(/([\w-]+)=\{/g)].at(-1)?.[1];
  return needs.find(n => prop && n.endsWith(`.${prop}`)) ?? needs[0];
}

const parityLines = (log: string, fixtures: string[]) => {
  const fails = new Map<string, string[]>();
  let summary: string | undefined;
  for (const line of readFileSync(log, "utf8").split(/\r?\n/)) {
    // `Fixture/scenario#0: …`, `Fixture/sweep[label]#0: …` (a label may hold spaces and colons), `Fixture/scenario: …`.
    const m = /^([A-Za-z][\w]*)\/([^\s\[:#]+(?::.*?)?(?:\[.*?\])?(?:#\d+(?: \(after step \d+\))?)?): (.*)$/.exec(line);
    if (m && fixtures.includes(m[1]!)) fails.set(m[1]!, [...fails.get(m[1]!) ?? [], `${m[2]}: ${m[3]}`]);
    if (/scenarios, \d+ documents compared/.test(line)) summary = line;
  }
  return { fails: Object.fromEntries(fails), summary };
};

const started = performance.now();
for (let b = results.length; queue.length; b++) {
  const { base, perKb } = model();
  const room = (BUDGET_MB * 0.9 - base) / perKb;
  const batch = [queue.shift()!];
  for (let i = 0; i < queue.length;) {
    if (batch.reduce((s, x) => s + x.kb, 0) + queue[i]!.kb <= room) batch.push(...queue.splice(i, 1)); else i++;
  }
  let fixtures = batch.map(x => x.fixture);
  const entry: any = { batch: b + 1, features: FEATURES, fixtures: [...fixtures], model: { base: Math.round(base), perKb: +perKb.toFixed(3) }, parityCompile: {}, reactiveSkip: [], unmapped: [], logs: [] };
  for (let attempt = 1; attempt <= 6 && fixtures.length; attempt++) {
    const log = join(OUT, `B${b + 1}-${attempt}.log`);
    const kb = fixtures.reduce((s, f) => s + batch.find(x => x.fixture === f)!.kb, 0);
    const run = cargo(fixtures, entry.reactiveSkip, log);
    entry.logs.push({ log, kb: Math.round(kb), estimateMb: Math.round(base + perKb * kb), ...run });
    if (run.built) {
      Object.assign(entry, { built: true, kb, peakMb: run.peakMb, seconds: run.seconds, ran: fixtures, parity: parityLines(log, fixtures) });
      if (run.peakMb) points.push([kb, run.peakMb]);
      const reactive = join(TMP, "reactive.json");
      if (existsSync(reactive) && /cases followed/.test(readFileSync(log, "utf8"))) { copyFileSync(reactive, join(OUT, `B${b + 1}-reactive.json`)); entry.reactive = `B${b + 1}-reactive.json`; }
      break;
    }
    const bad = new Map<string, string>(), skip = new Set<string>();
    for (const e of errors(log)) {
      const parity = /src[\\/]fixtures[\\/](\w+)\.rs$/.exec(e.file);
      const reactive = /src[\\/]reactive[\\/](\w+)\.rs$/.exec(e.file);
      const fixture = parity ? fixtureOf.get(parity[1]!) : undefined;
      if (fixture) { if (!bad.has(fixture)) bad.set(fixture, `${e.message} (${parity![1]}.rs:${e.line})`); continue; }
      const key = reactive ? skipKey(reactive[1]!, e.line, e.column) : undefined;
      if (key) skip.add(key);
      else if (!/could not compile/.test(e.message)) entry.unmapped.push(`${e.message} at ${e.file}:${e.line}:${e.column}`);
    }
    for (const [fixture, why] of bad) entry.parityCompile[fixture] = why;
    fixtures = fixtures.filter(f => !bad.has(f));
    const fresh = [...skip].filter(k => !entry.reactiveSkip.includes(k) && !bad.has(k.split(".")[0]!));
    entry.reactiveSkip.push(...fresh);
    if (entry.unmapped.length || (!bad.size && !fresh.length)) { entry.stuck = `build failed at attempt ${attempt} with nothing left to drop`; break; }
  }
  results[b] = entry;
  writeFileSync(resultsFile, JSON.stringify(results, null, 1));
  console.log(`batch ${b + 1}: ${entry.fixtures.length} fixtures, ${Math.round(entry.kb ?? 0)} KB, peak ${entry.peakMb ?? "?"} MB (estimate ${entry.logs.at(-1)?.estimateMb} MB), ${entry.logs.map((l: any) => l.seconds + " s").join(" + ")}; no compile ${Object.keys(entry.parityCompile).length}, skip ${entry.reactiveSkip.length}${entry.stuck ? `; STUCK: ${entry.stuck} ${entry.unmapped.slice(0, 3).join(" | ")}` : ""}`);
  if (entry.unmapped.length) { console.log("stopping: errors outside the generated modules"); break; }
}
console.log(`run took ${Math.round((performance.now() - started) / 1000)} s`);
