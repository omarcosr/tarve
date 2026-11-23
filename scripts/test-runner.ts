// One runner for every smoke and parity scenario (scripts/test-registry.ts).
//
//   bun scripts/test-runner.ts [--tag a,b] [--only name,...] [--list] [--skip-build] [--bail] [--json out.json] [--timeout seconds]
//
// Builds the native library once if a selected scenario needs it, runs setup:examples
// once if one needs the examples, then runs the scenarios one after another (they open
// real windows), prints a summary table and writes a JSON report (default
// work/test-report.json). Same environment as `bun run verify`: windows open in the
// background and every D3D11 partial redraw is checked against a full one.
import { mkdirSync, openSync, readFileSync, rmSync, writeFileSync, closeSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { DEFAULT_TIMEOUT_MS, OPT_IN_TAGS, SCENARIOS, timeoutFor, type HostPlatform, type Scenario } from "./test-registry";

export interface RunnerOptions {
  tags: string[];
  only: string[];
  list: boolean;
  skipBuild: boolean;
  bail: boolean;
  json?: string;
  /** Per-scenario timeout in seconds, over the registry's. */
  timeoutSec?: number;
}

export interface Skipped { scenario: Scenario; reason: string }
export interface Selection { selected: Scenario[]; skipped: Skipped[] }
export interface Host { platform: string; background: boolean }

function splitList(value: string | undefined, flag: string): string[] {
  if (value === undefined || value.startsWith("--")) throw new Error(`${flag} needs a value`);
  return value.split(",").map(item => item.trim()).filter(Boolean);
}

export function parseArgs(argv: string[]): RunnerOptions {
  const options: RunnerOptions = { tags: [], only: [], list: false, skipBuild: false, bail: false };
  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index]!;
    const [flag, inline] = arg.includes("=") ? [arg.slice(0, arg.indexOf("=")), arg.slice(arg.indexOf("=") + 1)] : [arg, undefined];
    const value = () => inline ?? argv[++index];
    switch (flag) {
      case "--tag": case "--tags": options.tags.push(...splitList(value(), flag)); break;
      case "--only": options.only.push(...splitList(value(), flag)); break;
      case "--list": options.list = true; break;
      case "--skip-build": options.skipBuild = true; break;
      case "--bail": options.bail = true; break;
      case "--json": {
        const path = value();
        if (!path || path.startsWith("--")) throw new Error("--json needs a path");
        options.json = path;
        break;
      }
      case "--timeout": {
        const seconds = Number(value());
        if (!Number.isFinite(seconds) || seconds <= 0) throw new Error("--timeout needs a number of seconds");
        options.timeoutSec = seconds;
        break;
      }
      default: throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return options;
}

export function allTags(registry: readonly Scenario[] = SCENARIOS): string[] {
  return [...new Set(registry.flatMap(scenario => scenario.tags))].sort();
}

/**
 * Picks the scenarios to run. --only names them (any tag, opt-in ones too); --tag keeps
 * those with any of the tags. Opt-in tags (manual, android) are left out unless a requested
 * tag or name asks for them. Scenarios for another host, or that need the keyboard focus
 * while windows open in the background, are reported as skipped.
 */
export function selectScenarios(
  registry: readonly Scenario[],
  options: Pick<RunnerOptions, "tags" | "only">,
  host: Host,
): Selection {
  const names = new Set(registry.map(scenario => scenario.name));
  const unknownNames = options.only.filter(name => !names.has(name));
  if (unknownNames.length) throw new Error(`Unknown scenario(s): ${unknownNames.join(", ")}`);
  const known = new Set(allTags(registry));
  const unknownTags = options.tags.filter(tag => !known.has(tag));
  if (unknownTags.length) throw new Error(`Unknown tag(s): ${unknownTags.join(", ")} (known: ${[...known].join(", ")})`);

  const only = new Set(options.only);
  const tags = new Set(options.tags);
  const optIn = new Set<string>(OPT_IN_TAGS.filter(tag => !tags.has(tag)));
  const wanted = registry.filter(scenario => {
    if (only.size) return only.has(scenario.name);
    if (tags.size && !scenario.tags.some(tag => tags.has(tag))) return false;
    return !scenario.tags.some(tag => optIn.has(tag));
  });

  const selection: Selection = { selected: [], skipped: [] };
  for (const scenario of wanted) {
    if (scenario.platforms && !scenario.platforms.includes(host.platform as HostPlatform)) {
      selection.skipped.push({ scenario, reason: `runs on ${scenario.platforms.join("/")} only` });
    } else if (scenario.foreground && host.background && scenario.env?.TARVE_BACKGROUND !== "0") {
      selection.skipped.push({ scenario, reason: "drives the real keyboard/mouse (run with TARVE_BACKGROUND=0)" });
    } else {
      selection.selected.push(scenario);
    }
  }
  return selection;
}

/** Root package scripts to run once before the scenarios, in order. */
export function planSetup(selected: readonly Scenario[], skipBuild: boolean): string[] {
  const steps: string[] = [];
  if (!skipBuild && selected.some(scenario => scenario.needsNative)) steps.push("build:native");
  if (selected.some(scenario => scenario.needsExamples)) steps.push("setup:examples");
  for (const scenario of selected) for (const step of scenario.setup ?? []) if (!steps.includes(step)) steps.push(step);
  return steps;
}

/** Last `count` non-empty lines of a process's output. */
export function tail(text: string, count: number): string {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  while (lines.length && lines[lines.length - 1]!.trim() === "") lines.pop();
  return lines.slice(-count).join("\n");
}

export function formatTable(rows: string[][]): string {
  const widths = rows[0]!.map((_, column) => Math.max(...rows.map(row => row[column]!.length)));
  const line = (row: string[]) => row.map((cell, column) => cell.padEnd(widths[column]!)).join("  ").trimEnd();
  return [line(rows[0]!), widths.map(width => "-".repeat(width)).join("  "), ...rows.slice(1).map(line)].join("\n");
}

export function formatDuration(ms: number): string {
  return ms < 60_000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.floor(ms / 60_000)}m${String(Math.round((ms % 60_000) / 1000)).padStart(2, "0")}s`;
}

export type Status = "pass" | "fail" | "timeout" | "skip" | "known-fail";

/** A scenario's result: a known failure that fails (or times out) does not fail the run. */
export function classify(scenario: Scenario, outcome: { exitCode: number | null; timedOut: boolean }): { status: Status; reason?: string } {
  const passed = !outcome.timedOut && outcome.exitCode === 0;
  if (scenario.knownFailure) {
    return passed
      ? { status: "pass", reason: "known failure passed: drop knownFailure from the registry" }
      : { status: "known-fail", reason: `${outcome.timedOut ? "timed out" : "failed"} as known: ${scenario.knownFailure}` };
  }
  return { status: passed ? "pass" : outcome.timedOut ? "timeout" : "fail" };
}

const preload = resolve(import.meta.dir, "test-runner-preload.ts");

/** argv to spawn: Bun scenarios get the current Bun and the exit-on-error preload. */
export function scenarioArgv(command: readonly string[], bun: string, preloadPath: string | undefined): string[] {
  if (command[0] !== "bun") return [...command];
  return preloadPath && command[1] !== "run" ? [bun, "--preload", preloadPath, ...command.slice(1)] : [bun, ...command.slice(1)];
}
interface Result {
  name: string;
  status: Status;
  exitCode: number | null;
  durationMs: number;
  command: string[];
  tags: string[];
  reason?: string;
  outputTail?: string;
}

const root = resolve(import.meta.dir, "..");
const TAIL_LINES = 40;
const bunPath = Bun.which("bun") ?? process.execPath;

async function pump(stream: ReadableStream<Uint8Array>, sink: NodeJS.WriteStream, chunks: string[]): Promise<void> {
  const decoder = new TextDecoder();
  for await (const chunk of stream) {
    sink.write(chunk);
    chunks.push(decoder.decode(chunk, { stream: true }));
  }
}

/** Ends a scenario and what it started (powershell helpers, child apps): on Windows a plain kill leaves them running. */
function killTree(child: { pid: number; kill(): void }): void {
  if (process.platform === "win32") Bun.spawnSync(["taskkill", "/T", "/F", "/PID", String(child.pid)], { stdout: "ignore", stderr: "ignore" });
  else child.kill();
}

function alive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (error) { return (error as NodeJS.ErrnoException).code === "EPERM"; }
}

/**
 * One runner at a time: scenarios open real windows, look them up by title and send real
 * input, so two runs side by side break each other. A lock left by a dead runner is taken over.
 */
export function acquireLock(path: string): () => void {
  mkdirSync(dirname(path), { recursive: true });
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const fd = openSync(path, "wx");
      writeFileSync(fd, String(process.pid));
      closeSync(fd);
      let released = false;
      const release = () => { if (!released) { released = true; rmSync(path, { force: true }); } };
      process.once("exit", release);
      return release;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
      const owner = Number(readFileSync(path, "utf8").trim());
      if (owner && owner !== process.pid && alive(owner)) throw new Error(`Another test runner (pid ${owner}) is running; wait for it to finish (lock: ${path}).`);
      rmSync(path, { force: true });
    }
  }
  throw new Error(`Could not take the test runner lock: ${path}`);
}
async function run(command: string[], env: Record<string, string | undefined>, timeoutMs: number, preloadPath?: string) {
  const argv = scenarioArgv(command, bunPath, preloadPath);
  const started = performance.now();
  const child = Bun.spawn(argv, { cwd: root, env, stdin: "ignore", stdout: "pipe", stderr: "pipe" });
  const chunks: string[] = [];
  let timedOut = false;
  // One-shot deadline, cleared when the process exits.
  const timer = setTimeout(() => { timedOut = true; killTree(child); }, timeoutMs);
  await Promise.all([pump(child.stdout, process.stdout, chunks), pump(child.stderr, process.stderr, chunks), child.exited]);
  clearTimeout(timer);
  return { exitCode: child.exitCode, timedOut, durationMs: performance.now() - started, output: chunks.join("") };
}

/** The scenario's command with its own environment in front, as a shell would read it. */
export function commandLine(scenario: Scenario): string {
  return [...Object.entries(scenario.env ?? {}).map(([key, value]) => `${key}=${value}`), ...scenario.command].join(" ");
}
function printList(selection: Selection): void {
  const rows = [["name", "tags", "native", "examples", "platforms", "command"]];
  for (const scenario of selection.selected) {
    rows.push([scenario.name, scenario.tags.join(","), scenario.needsNative ? "yes" : "", scenario.needsExamples ? "yes" : "", scenario.platforms?.join(",") ?? "all", commandLine(scenario)]);
  }
  console.log(formatTable(rows));
  console.log(`\n${selection.selected.length} scenario(s) selected`);
  for (const { scenario, reason } of selection.skipped) console.log(`skipped ${scenario.name}: ${reason}`);
  console.log(`tags: ${allTags().join(", ")} (opt-in: ${OPT_IN_TAGS.join(", ")})`);
}

async function main(): Promise<number> {
  const options = parseArgs(process.argv.slice(2));
  const env: Record<string, string | undefined> = { TARVE_BACKGROUND: "1", TARVE_GPU_DAMAGE_CHECK: "1", TARVE_REDUCED_MOTION: "0", ...process.env };
  const host: Host = { platform: process.platform, background: env.TARVE_BACKGROUND !== "0" };
  const selection = selectScenarios(SCENARIOS, options, host);
  if (options.list) { printList(selection); return 0; }
  if (selection.selected.length === 0) { console.error("No scenario selected."); return 1; }
  const release = acquireLock(resolve(root, "work", "test-runner.lock"));
  try {
    return await runSelection(options, selection, env, host);
  } finally {
    release();
  }
}

async function runSelection(options: RunnerOptions, selection: Selection, env: Record<string, string | undefined>, host: Host): Promise<number> {
  const startedAt = new Date().toISOString();
  const setup: { script: string; exitCode: number | null; durationMs: number }[] = [];
  const results: Result[] = selection.skipped.map(({ scenario, reason }) => ({
    name: scenario.name, status: "skip", exitCode: null, durationMs: 0, command: scenario.command, tags: scenario.tags, reason,
  }));
  let setupFailed: string | undefined;
  for (const script of planSetup(selection.selected, options.skipBuild)) {
    console.log(`\n[test-runner] setup: bun run ${script}`);
    const outcome = await run(["bun", "run", script], env, DEFAULT_TIMEOUT_MS * 3);
    setup.push({ script, exitCode: outcome.exitCode, durationMs: Math.round(outcome.durationMs) });
    if (outcome.exitCode !== 0) { setupFailed = script; break; }
  }

  let bailed = false;
  for (const [index, scenario] of selection.selected.entries()) {
    if (setupFailed || bailed) {
      results.push({ name: scenario.name, status: "skip", exitCode: null, durationMs: 0, command: scenario.command, tags: scenario.tags, reason: setupFailed ? `setup ${setupFailed} failed` : "bail" });
      continue;
    }
    console.log(`\n[test-runner] (${index + 1}/${selection.selected.length}) ${scenario.name}: ${commandLine(scenario)}`);
    const outcome = await run(scenario.command, { ...env, ...scenario.env }, options.timeoutSec ? options.timeoutSec * 1000 : timeoutFor(scenario), preload);
    const { status, reason } = classify(scenario, outcome);
    results.push({
      name: scenario.name, status, exitCode: outcome.exitCode, durationMs: Math.round(outcome.durationMs),
      command: scenario.command, tags: scenario.tags, reason, outputTail: tail(outcome.output, TAIL_LINES),
    });
    if ((status === "fail" || status === "timeout") && options.bail) bailed = true;
  }

  const order = new Map(SCENARIOS.map((scenario, index) => [scenario.name, index]));
  results.sort((a, b) => order.get(a.name)! - order.get(b.name)!);
  const count = (status: Status) => results.filter(result => result.status === status).length;
  const totals = { pass: count("pass"), fail: count("fail"), timeout: count("timeout"), knownFail: count("known-fail"), skip: count("skip") };
  const rows = [["scenario", "result", "exit", "time", "note"]];
  for (const result of results) {
    rows.push([result.name, result.status.toUpperCase(), result.exitCode === null ? "-" : String(result.exitCode), result.status === "skip" ? "-" : formatDuration(result.durationMs), result.reason ?? ""]);
  }
  console.log(`\n[test-runner] summary\n${formatTable(rows)}`);
  for (const step of setup) if (step.exitCode !== 0) console.log(`setup ${step.script} failed (exit ${step.exitCode})`);
  const ok = !setupFailed && totals.fail === 0 && totals.timeout === 0;
  console.log(`\n${ok ? "PASS" : "FAIL"}: ${totals.pass} passed, ${totals.fail} failed, ${totals.timeout} timed out, ${totals.knownFail} known failure(s), ${totals.skip} skipped`);

  const report = resolve(root, options.json ?? "work/test-report.json");
  mkdirSync(dirname(report), { recursive: true });
  writeFileSync(report, JSON.stringify({
    startedAt, finishedAt: new Date().toISOString(), host: { platform: process.platform, arch: process.arch, background: host.background },
    options, setup, totals, ok, results,
  }, null, 2) + "\n");
  console.log(`report: ${report}`);
  return ok ? 0 : 1;
}

if (import.meta.main) {
  try {
    process.exitCode = await main();
  } catch (error) {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 2;
  }
}
