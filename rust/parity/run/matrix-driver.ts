// The matrix run (TARVE_PARITY_MATRIX=1): every fixture's style and class matrix, parity and the
// matrix's reactive cases, in one cargo invocation per batch. Batches are packed by the generated
// code they compile so that a build's peak memory stays under MATRIX_MEMORY_GB (peak MB = base +
// per-KB × KB; per-KB the largest seen in this run, MATRIX_MODEL="base,perKb" before the first).
// Before each build bun renders the batch's golden (dump.tsx --matrix): the instances TSX cannot
// render are left out of the Rust build too (TARVE_PARITY_MATRIX_SKIP). A build that fails leaves
// out each instance (or reactive case) an error falls in, and builds again.
// Run from the checkout it checks (full-run.ps1 runs it in a frozen copy); output in MATRIX_OUT
// (default rust/parity/out/matrix-run):
//   bun rust/parity/run/matrix-driver.ts
import { closeSync, copyFileSync, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const OUT = resolve(process.env.MATRIX_OUT ?? "rust/parity/out/matrix-run");
mkdirSync(OUT, { recursive: true });
const BUDGET_MB = Number(process.env.MATRIX_MEMORY_GB ?? "6") * 1024;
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
const fixtureOf = modules("rust/parity/src/matrix/mod.rs");
const reactiveOf = modules("rust/parity/src/matrix_reactive/mod.rs");
const moduleOf = (map: Map<string, string>, fixture: string) => [...map].find(([, f]) => f === fixture)?.[0];

/**
 * MATRIX_ONLY="style.content,class object-none": only those labels' instances, parity alone (no
 * reactive build), each batch's golden and Rust documents kept (the exemption check reads them).
 */
const ONLY = process.env.MATRIX_ONLY?.split(",").map(l => l.trim()).filter(Boolean);

/** KB of generated code a fixture adds to the build, the reactive cases' `inst!(…)` expanded. */
function compiledKb(fixture: string): number {
  let bytes = 0;
  const parity = moduleOf(fixtureOf, fixture);
  if (parity && ONLY) {
    // The instances of the labels chosen: each from its `/// Surface label` line to the next.
    const text = readFileSync(join("rust/parity/src/matrix", `${parity}.rs`), "utf8");
    // Another label's instance compiles as its placeholder (a Text): its block's second half.
    for (const block of text.split(/\n(?=\/\/\/ )/)) bytes += ONLY.some(label => block.startsWith(`/// ${fixture} ${label}\n`)) ? block.length : 200;
    return bytes / 1024;
  }
  if (parity) bytes += readFileSync(join("rust/parity/src/matrix", `${parity}.rs`)).length;
  const reactive = moduleOf(reactiveOf, fixture);
  if (reactive) {
    const text = readFileSync(join("rust/parity/src/matrix_reactive", `${reactive}.rs`), "utf8");
    const inst = /macro_rules! inst \{[\s\S]*?view! \{([\s\S]*?)\n {8}\}/.exec(text)?.[1]?.length ?? 0;
    bytes += text.length + (text.match(/\binst!\(/g)?.length ?? 0) * inst;
  }
  return bytes / 1024;
}

const all = [...new Set(fixtureOf.values())];
if (process.argv.includes("--sizes")) {
  const sizes = all.map(f => [f, compiledKb(f)] as const).sort((a, b) => b[1] - a[1]);
  console.log(`${all.length} fixtures, ${Math.round(sizes.reduce((s, [, kb]) => s + kb, 0))} KB; largest ${sizes.slice(0, 8).map(([f, kb]) => `${f} ${Math.round(kb)}`).join(", ")}`);
  process.exit(0);
}
const only = process.env.MATRIX_FIXTURES?.split(",").filter(Boolean);
const done = new Set(results.flatMap(r => r?.fixtures ?? []));
const queue = (only ?? all).filter(f => !done.has(f)).map(f => ({ fixture: f, kb: compiledKb(f) })).sort((a, b) => b.kb - a.kb);

const [base0, perKb0] = (process.env.MATRIX_MODEL ?? "1350,3.7").split(",").map(Number) as [number, number];
const points: [number, number][] = results.filter(r => r?.peakMb && r.built).map(r => [r.kb, r.peakMb]);
/** The base, and the largest MB per KB a matrix build has needed so far (`perKb0` before any). */
function model(): { base: number; perKb: number } {
  return { base: base0, perKb: points.length ? Math.max(...points.map(([kb, mb]) => (mb - base0) / kb)) : perKb0 };
}

function cargo(fixtures: string[], skip: string[], reactiveSkip: string[], golden: string, log: string): { code: number; seconds: number; peakMb?: number; built: boolean } {
  const fd = openSync(log, "w");
  const started = performance.now();
  const tests = ONLY ? ["--test", "parity"] : ["--features", "reactive", "--test", "parity", "--test", "reactive"];
  const run = Bun.spawnSync(["py", "-3", MEMJOB, "cargo", "test", "--manifest-path", "rust/Cargo.toml", "-p", "tarve-parity",
    "--no-fail-fast", ...tests, "--", "--nocapture"], {
    env: { ...process.env, TARVE_PARITY_MATRIX: "1", TARVE_PARITY_FIXTURES: fixtures.join(","), TARVE_PARITY_MATRIX_SKIP: skip.join(","), TARVE_PARITY_MATRIX_ONLY: ONLY?.join(",") ?? "", TARVE_PARITY_REACTIVE_SKIP: reactiveSkip.join(","), TARVE_PARITY_GOLDEN: golden },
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

/** The nearest `cfg(not(…name = "…"))` gate above a line: the instance or case group it falls in. */
function gateAbove(file: string, line: number, name: string): string | undefined {
  const lines = readFileSync(file, "utf8").split(/\r?\n/);
  for (let i = line - 1; i >= 0; i--) {
    const gate = new RegExp(`^#\\[cfg\\(not\\((?:any\\()?${name} = "((?:[^"\\\\]|\\\\.)*)"`).exec(lines[i]!);
    if (gate) return JSON.parse(`"${gate[1]}"`);
    // An error in a sweep's own function or the tables is no instance's.
    if (/^pub (fn|static) /.test(lines[i]!)) return undefined;
  }
  return undefined;
}

/** Parity failures by fixture: each first line with the `ts:` and `rust:` lines below it. */
const parityLines = (log: string, fixtures: string[]) => {
  const fails = new Map<string, string[]>();
  let summary: string | undefined, last: string[] | undefined;
  for (const line of readFileSync(log, "utf8").split(/\r?\n/)) {
    const m = /^([A-Za-z][\w]*)\/(matrix:[^\[#]*?(?:\[.*?\])?(?:#\d+)?): (.*)$/.exec(line);
    if (m && fixtures.includes(m[1]!)) {
      if (!fails.has(m[1]!)) fails.set(m[1]!, []);
      last = fails.get(m[1]!)!;
      last.push(`${m[2]}: ${m[3]}`);
      continue;
    }
    const detail = /^ {4}(ts|rust): +(.*)$/.exec(line);
    if (detail && last) { last[last.length - 1] += ` | ${detail[1]}: ${detail[2]}`; continue; }
    if (/scenarios, \d+ documents compared/.test(line)) summary = line;
    last = undefined;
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
  const fixtures = batch.map(x => x.fixture);
  const kb = batch.reduce((s, x) => s + x.kb, 0);
  const entry: any = { batch: b + 1, fixtures, kb, model: { base: Math.round(base), perKb: +perKb.toFixed(3) }, tsLeftOut: {}, tsFailed: [], compileSkip: {}, reactiveSkip: {}, unmapped: [], logs: [] };
  // TSX first: the instances it cannot render are left out of the Rust build as well.
  const golden = join(OUT, `B${b + 1}-golden.json`);
  const dump = Bun.spawnSync(["bun", "rust/parity/dump.tsx", "--matrix", "--fixtures", fixtures.join(","), "--out", golden, ...ONLY ? ["--only", ONLY.join(",")] : []], { stdout: "pipe", stderr: "pipe" });
  entry.dump = { code: dump.exitCode, out: dump.stdout.toString().trim().split(/\r?\n/).at(-1) };
  const goldenJson = JSON.parse(readFileSync(golden, "utf8"));
  for (const s of goldenJson.scenarios) for (const left of s.leftOut ?? []) entry.tsLeftOut[`${s.name.split("/")[0]} ${left.label}`] = left.error;
  entry.tsFailed = goldenJson.failed ?? [];
  const skip = new Map<string, string>(Object.entries(entry.tsLeftOut).map(([k, why]) => [k, `TSX cannot render it: ${why}`]));
  const reactiveSkip = new Map<string, string>();
  for (let attempt = 1; attempt <= 8; attempt++) {
    const log = join(OUT, `B${b + 1}-${attempt}.log`);
    const run = cargo(fixtures, [...skip.keys()], [...reactiveSkip.keys()], golden, log);
    entry.logs.push({ log, estimateMb: Math.round(base + perKb * kb), ...run });
    if (run.built) {
      Object.assign(entry, { built: true, peakMb: run.peakMb, seconds: run.seconds, parity: parityLines(log, fixtures) });
      if (run.peakMb) points.push([kb, run.peakMb]);
      const rust = join(TMP, "rust.json");
      if (existsSync(rust)) { copyFileSync(rust, join(OUT, `B${b + 1}-rust.json`)); entry.rust = `B${b + 1}-rust.json`; }
      entry.golden = `B${b + 1}-golden.json`;
      const reactive = join(TMP, "reactive.json");
      if (existsSync(reactive) && /cases followed/.test(readFileSync(log, "utf8"))) { copyFileSync(reactive, join(OUT, `B${b + 1}-reactive.json`)); entry.reactive = `B${b + 1}-reactive.json`; }
      break;
    }
    let fresh = 0;
    for (const e of errors(log)) {
      const matrix = /src[\\/]matrix[\\/](\w+)\.rs$/.exec(e.file);
      const reactive = /src[\\/]matrix_reactive[\\/](\w+)\.rs$/.exec(e.file);
      const gate = matrix ? gateAbove(e.file, e.line, "tarve_matrix_skip") : reactive ? gateAbove(e.file, e.line, "tarve_reactive_skip") : undefined;
      const into = matrix ? skip : reactiveSkip;
      if (gate) { if (!into.has(gate)) { into.set(gate, `${e.message} (${(matrix ?? reactive)![1]}.rs:${e.line})`); fresh++; } }
      else if (!/could not compile|aborting due to/.test(e.message)) entry.unmapped.push(`${e.message} at ${e.file}:${e.line}:${e.column}`);
    }
    if (entry.unmapped.length || !fresh) { entry.stuck = `build failed at attempt ${attempt} with nothing left to drop`; break; }
  }
  entry.compileSkip = Object.fromEntries([...skip].filter(([k]) => !(k in entry.tsLeftOut)));
  entry.reactiveSkip = Object.fromEntries(reactiveSkip);
  results[b] = entry;
  writeFileSync(resultsFile, JSON.stringify(results, null, 1));
  console.log(`batch ${b + 1}: ${fixtures.length} fixtures, ${Math.round(kb)} KB, peak ${entry.peakMb ?? "?"} MB (estimate ${entry.logs.at(-1)?.estimateMb} MB), ${entry.logs.map((l: any) => l.seconds + " s").join(" + ")}; TSX left out ${Object.keys(entry.tsLeftOut).length}, no compile ${Object.keys(entry.compileSkip).length}, reactive skip ${reactiveSkip.size}${entry.stuck ? `; STUCK: ${entry.stuck} ${entry.unmapped.slice(0, 3).join(" | ")}` : ""}`);
  if (entry.unmapped.length) { console.log("stopping: errors outside the generated instances"); break; }
}
console.log(`run took ${Math.round((performance.now() - started) / 1000)} s`);
