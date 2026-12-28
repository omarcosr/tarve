// The event check's full run (TARVE_PARITY_EVENTS=1), one cargo build of all its
// scenarios (194 KB of generated code; EVENTS_FIXTURES="Input,rows" only those fixtures'). TSX's
// golden first (dump.tsx --events); a build that fails leaves out each scenario an error falls in
// (TARVE_PARITY_EVENTS_SKIP) and builds again.
// Run from the checkout it checks (full-run.ps1 runs it in a frozen copy); output in EVENTS_OUT
// (default rust/parity/out/events-run):
//   bun rust/parity/run/events-driver.ts
import { closeSync, copyFileSync, existsSync, mkdirSync, openSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const OUT = resolve(process.env.EVENTS_OUT ?? "rust/parity/out/events-run");
mkdirSync(OUT, { recursive: true });
const TMP = join(process.env.CARGO_TARGET_DIR ?? "rust/target", "tmp", "parity");
const MEMJOB = join(import.meta.dir, "memjob.py");

function errors(log: string): { file: string; line: number; message: string }[] {
  const out: { file: string; line: number; message: string }[] = [];
  let message: string | undefined;
  for (const line of readFileSync(log, "utf8").split(/\r?\n/)) {
    const head = /^(error|warning)(\[\w+\])?: (.*)$/.exec(line);
    if (head) { message = head[1] === "error" ? `${head[2] ?? ""} ${head[3]}`.trim() : undefined; continue; }
    const at = /^\s*--> (.*):(\d+):(\d+)$/.exec(line);
    if (at && message) { out.push({ file: at[1]!, line: Number(at[2]), message }); message = undefined; }
  }
  return out;
}

/** The scenario whose `cfg(not(tarve_events_skip = "…"))` gate is the nearest above a line. */
function gateAbove(file: string, line: number): string | undefined {
  const lines = readFileSync(file, "utf8").split(/\r?\n/);
  for (let i = line - 1; i >= 0; i--) {
    const gate = /^#\[cfg\(not\(tarve_events_skip = "((?:[^"\\]|\\.)*)"\)\)\]/.exec(lines[i]!);
    if (gate) return JSON.parse(`"${gate[1]}"`);
    if (/^pub static /.test(lines[i]!)) return undefined;
  }
  return undefined;
}

const golden = join(OUT, "golden.json");
const dump = Bun.spawnSync(["bun", "rust/parity/dump.tsx", "--events", "--out", golden], { stdout: "pipe", stderr: "pipe" });
const FIXTURES = process.env.EVENTS_FIXTURES ?? "";
const result: any = { fixtures: FIXTURES ? FIXTURES.split(",") : undefined, dump: { code: dump.exitCode, out: dump.stdout.toString().trim().split(/\r?\n/).at(-1), failed: JSON.parse(readFileSync(golden, "utf8")).failed }, skip: {}, logs: [] };
const skip = new Map<string, string>();
for (let attempt = 1; attempt <= 12; attempt++) {
  const log = join(OUT, `build-${attempt}.log`);
  const fd = openSync(log, "w");
  const started = performance.now();
  const run = Bun.spawnSync(["py", "-3", MEMJOB, "cargo", "test", "--manifest-path", "rust/Cargo.toml", "-p", "tarve-parity", "--test", "parity", "--", "--nocapture"], {
    env: { ...process.env, TARVE_PARITY_EVENTS: "1", TARVE_PARITY_FIXTURES: FIXTURES, TARVE_PARITY_EVENTS_SKIP: [...skip.keys()].join(","), TARVE_PARITY_GOLDEN: golden },
    stdout: fd, stderr: fd,
  });
  closeSync(fd);
  const text = readFileSync(log, "utf8");
  const peak = /MEMJOB peak-process-mb=(\d+) peak-job-mb=(\d+)/.exec(text);
  result.logs.push({ log, code: run.exitCode, seconds: Math.round((performance.now() - started) / 1000), peakMb: peak ? Number(peak[1]) : undefined, jobMb: peak ? Number(peak[2]) : undefined });
  if (/^\s+Running tests[\\/]/m.test(text)) {
    result.built = true;
    if (existsSync(join(TMP, "rust.json"))) copyFileSync(join(TMP, "rust.json"), join(OUT, "rust.json"));
    result.summary = /^.*scenarios, \d+ documents compared.*$/m.exec(text)?.[0];
    break;
  }
  let fresh = 0;
  for (const e of errors(log)) {
    const events = /src[\\/]events[\\/](\w+)\.rs$/.exec(e.file);
    const gate = events ? gateAbove(e.file, e.line) : undefined;
    if (gate && !skip.has(gate)) { skip.set(gate, `${e.message} (${events![1]}.rs:${e.line})`); fresh++; }
    else if (!gate && !/could not compile|aborting due to/.test(e.message)) (result.unmapped ??= []).push(`${e.message} at ${e.file}:${e.line}`);
  }
  if (result.unmapped?.length || !fresh) { result.stuck = `build failed at attempt ${attempt} with nothing left to drop`; break; }
}
result.skip = Object.fromEntries(skip);
writeFileSync(join(OUT, "result.json"), JSON.stringify(result, null, 1));
console.log(JSON.stringify({ dump: result.dump.out, built: result.built, summary: result.summary, skipped: skip.size, logs: result.logs.map((l: any) => `${l.seconds}s ${l.peakMb}/${l.jobMb} MB`), stuck: result.stuck }));
