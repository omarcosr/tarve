// Background tasks on the real OS scheduler (Windows Task Scheduler, Linux systemd user timers),
// with the app on each runtime: scripts/fixture.ts run by Bun, bundled for Node.js, built as a
// txiki.js executable, and run by `tarve run` on Bun and on Node.js (tarve-run, tarve-run-node),
// whose tasks the scheduler launches through `tarve run`. For each: four processes of the app take
// a task's lock 20 times each, never two at once; a one-off task runs by itself when due and removes itself; a
// task asking for a retry is registered again and its second run removes it (both runs started
// at once, as `schtasks /Run` and `systemctl --user start` do); a periodic task with a network
// condition lists (on Linux due by the wall clock an interval from now), then unregisters; the
// uninstaller's flag removes whatever is left (on Windows with the app's Task Scheduler folder).
// On Linux, a periodic task whose app was deleted (its launch fails) keeps its next run.
//   bun plugins/background-tasks/scripts/smoke.ts [--runtimes bun,node,txiki,tarve-run,tarve-run-node]
// Windows: run it in a signed-in session (build-lock --desktop): the tasks run as the user,
// only while signed in. Every wait is on an event (a line in runs.jsonl, a process ending), bounded.
import { spawn } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, watch, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { unitDirectory, unregister as unregisterLinux } from "../src/linux";
import { folderName, sidIn, system32, taskPath } from "../src/windows";

const fixture = resolve(import.meta.dirname, "fixture.ts");
const cliPath = resolve(import.meta.dirname, "../../../packages/core/cli.ts");
const windows = process.platform === "win32";
if (!windows && process.platform !== "linux") throw new Error(`Background tasks run on Windows and Linux desktops, not ${process.platform}`);
const { values } = parseArgs({ options: { runtimes: { type: "string", default: "bun,node,txiki,tarve-run,tarve-run-node" } } });
const runtimes = values.runtimes!.split(",");
for (const runtime of runtimes) if (!["bun", "node", "txiki", "tarve-run", "tarve-run-node"].includes(runtime)) throw new Error(`Unknown runtime ${runtime}`);
const WAIT_MS = 120_000;

type Result = { ok: true; value: unknown } | { ok: false; name: string; error: string };
interface Run { id: string; attempt: number; pid: number; budgetMs: number; argv: string[] }

/** Runs a command to its end: its exit code and output. Fails past WAIT_MS. */
function execute(command: string, args: readonly string[], options: { cwd?: string } = {}): Promise<{ code: number | null; output: string }> {
  return new Promise((done, fail) => {
    const child = spawn(command, args, { cwd: options.cwd, windowsHide: true });
    let output = "";
    child.stdout.on("data", chunk => { output += chunk; });
    child.stderr.on("data", chunk => { output += chunk; });
    const timer = setTimeout(() => { child.kill(); fail(new Error(`${command} ${args.join(" ")}: still running after ${WAIT_MS} ms\n${output}`)); }, WAIT_MS);
    child.on("error", error => { clearTimeout(timer); fail(error); });
    child.on("close", code => { clearTimeout(timer); done({ code, output }); });
  });
}

/** The command that runs the app; the fixture's arguments follow it. */
async function prepare(runtime: string, directory: string): Promise<string[]> {
  if (runtime === "bun" || runtime.startsWith("tarve-run")) {
    const app = join(directory, "app.ts");
    writeFileSync(app, `import ${JSON.stringify(fixture.replace(/\\/g, "/"))};\n`);
    if (runtime === "bun") return [process.execPath, app];
    return [process.execPath, cliPath, "run", app, ...runtime === "tarve-run-node" ? ["--runtime", "node"] : [], "--"];
  }
  if (runtime === "node") {
    const node = Bun.which("node");
    if (!node) throw new Error("node is not on PATH: the Node.js run needs it");
    const built = await Bun.build({ entrypoints: [fixture], target: "node", format: "esm" });
    if (!built.success) throw new Error(`bundling the fixture for Node.js failed: ${built.logs.join("\n")}`);
    const app = join(directory, "app.mjs");
    writeFileSync(app, await built.outputs[0]!.text());
    return [node, app];
  }
  const { build } = await import("../../../packages/core/build");
  const { buildNative } = await import("../../../scripts/native");
  const outfile = join(directory, windows ? "Fixture.exe" : "Fixture");
  await build({ entrypoint: fixture, outfile, runtime: "txiki", nativeLibrary: await buildNative(true) });
  return [outfile];
}

/** What is wrong with a lock's log (`enter <pid>`, `exit <pid>`) of `holds` holds, each to end before the next begins; undefined when nothing is. */
function notAlone(log: string, holds: number): string | undefined {
  let holder: string | undefined;
  let count = 0;
  const lines = log.trim().split("\n");
  for (const [index, line] of lines.entries()) {
    const [event, pid] = line.split(" ");
    if (event === "enter" ? holder !== undefined : holder !== pid) return `line ${index + 1} of ${lines.length}: ${lines.slice(Math.max(0, index - 3), index + 2).join(" | ")}`;
    holder = event === "enter" ? pid : undefined;
    if (event === "enter") count++;
  }
  return count === holds && holder === undefined ? undefined : `${count} holds of ${holds}, last holder ${holder}`;
}

async function check(runtime: string): Promise<Record<string, unknown>> {
  // The temporary directory, where file watching works (it does not on WSL's /mnt/c).
  const directory = mkdtempSync(join(tmpdir(), `tarve background-tasks ${runtime} `));
  const command = await prepare(runtime, directory);
  const runsFile = join(directory, "runs.jsonl");
  /** The app run as `appCommand`, which answers in result.json in `appDirectory`. */
  const app = (appCommand: readonly string[], appDirectory: string) => {
    const resultFile = join(appDirectory, "result.json");
    const cli = async (...args: string[]): Promise<Result> => {
      rmSync(resultFile, { force: true });
      const { code, output } = await execute(appCommand[0]!, [...appCommand.slice(1), ...args], { cwd: appDirectory });
      if (!existsSync(resultFile)) throw new Error(`${runtime} ${args.join(" ")} answered nothing (exit ${code}): ${output}`);
      return JSON.parse(readFileSync(resultFile, "utf8")) as Result;
    };
    const value = async <T>(...args: string[]): Promise<T> => {
      const result = await cli(...args);
      if (!result.ok) throw new Error(`${runtime} ${args.join(" ")}: ${result.name}: ${result.error}`);
      return result.value as T;
    };
    return { cli, value };
  };
  const { cli, value } = app(command, directory);
  const runs = (): Run[] => existsSync(runsFile) ? readFileSync(runsFile, "utf8").trim().split("\n").map(line => JSON.parse(line) as Run) : [];
  /** The run of `id` number `attempt`, once runs.jsonl has it. */
  const waitForRun = (id: string, attempt: number) => new Promise<Run>((done, fail) => {
    const found = () => runs().find(run => run.id === id && run.attempt === attempt);
    const watcher = watch(directory, () => {
      const run = found();
      if (run) finish(() => done(run));
    });
    const timer = setTimeout(() => finish(() => fail(new Error(`${runtime}: run ${attempt} of ${id} did not come within ${WAIT_MS} ms; runs: ${JSON.stringify(runs())}`))), WAIT_MS);
    const finish = (then: () => void) => { clearTimeout(timer); watcher.close(); then(); };
    const run = found();
    if (run) finish(() => done(run));
  });
  /** The run's process has ended (its schedule is then kept). */
  const waitForEnd = async (run: Run) => {
    const { code, output } = windows
      ? await execute("powershell.exe", ["-NoProfile", "-Command", `Wait-Process -Id ${run.pid} -Timeout ${WAIT_MS / 1000} -ErrorAction SilentlyContinue; exit 0`])
      : await execute("tail", [`--pid=${run.pid}`, "-f", "/dev/null"]);
    if (code !== 0) throw new Error(`waiting for run ${run.pid} to end failed: ${output}`);
  };
  /** Linux: `timer` has elapsed at or after `since`; systemd touches its Persistent= stamp file as it does. */
  const waitForElapse = (timer: string, since: number) => new Promise<void>((done, fail) => {
    const stamps = join(process.env.XDG_DATA_HOME ?? join(homedir(), ".local", "share"), "systemd", "timers");
    let ended = false;
    const finish = (then: () => void) => {
      if (ended) return;
      ended = true;
      clearTimeout(limit);
      watcher.close();
      then();
    };
    const elapsed = () => execute("systemctl", ["--user", "show", "--property=LastTriggerUSec", "--timestamp=unix", timer]).then(({ output }) => {
      if (Number(/LastTriggerUSec=@(\d+)/.exec(output)?.[1]) * 1000 >= Math.floor(since / 1000) * 1000) finish(done);
    }, error => finish(() => fail(error)));
    const watcher = watch(stamps, () => void elapsed());
    const limit = setTimeout(() => finish(() => fail(new Error(`${runtime}: ${timer} did not elapse within ${WAIT_MS} ms`))), WAIT_MS);
    void elapsed();
  });
  /**
   * Linux: a periodic task of a copy of the app, registered, then the copy deleted: each launch
   * of it fails (ConditionPathExists=, WorkingDirectory=), so no run registers the next.
   */
  const registerGone = async () => {
    const goneDirectory = mkdtempSync(join(tmpdir(), `tarve background-tasks ${runtime} gone `));
    cpSync(directory, goneDirectory, { recursive: true });
    const gone = app(command.map(part => part.startsWith(directory) ? goneDirectory + part.slice(directory.length) : part), goneDirectory);
    const key = await gone.value<string>("key");
    await gone.value("register", JSON.stringify({ id: "repeat", handler: "mark", intervalMs: 60_000 }));
    const registered = Date.now();
    rmSync(goneDirectory, { recursive: true, force: true });
    return { name: `tarve-${key}-repeat`, key, registered };
  };
  const key = await value<string>("key");
  const sid = windows ? sidIn((await execute(system32("whoami.exe"), ["/user", "/fo", "csv", "/nh"])).output) : "";
  /** Starts the task's run now, as the scheduler would (systemctl waits for the oneshot to end). */
  const runNow = async (id: string) => {
    const { code, output } = windows
      ? await execute("schtasks.exe", ["/Run", "/TN", taskPath(key, sid, id)])
      : await execute("systemctl", ["--user", "start", `tarve-${key}-${id}.service`]);
    if (code !== 0) throw new Error(`starting ${id} failed: ${output}`);
  };
  const ids = async () => (await value<{ id: string }[]>("list")).map(task => task.id);
  const results: Record<string, unknown> = { key, command };
  let gone: Awaited<ReturnType<typeof registerGone>> | undefined;
  try {
    // Its timer elapses a minute from now, while the checks below run.
    if (!windows) gone = await registerGone();
    // Processes of the app taking a task's lock at once: one at a time.
    const lockLog = join(directory, "lock.log");
    const lockers = await Promise.all(Array.from({ length: 4 }, async (_, index) => {
      const answerFile = join(directory, `lock-${index}.json`);
      const { code, output } = await execute(command[0]!, [...command.slice(1), "lock", lockLog, answerFile], { cwd: directory });
      return { code, answer: existsSync(answerFile) ? JSON.parse(readFileSync(answerFile, "utf8")) as Result : `answered nothing: ${output}` };
    }));
    const lockProblem = notAlone(readFileSync(lockLog, "utf8"), 4 * 20);
    results.lockAlone = lockers.every(locker => locker.code === 0 && typeof locker.answer === "object" && locker.answer.ok) && lockProblem === undefined;
    if (!results.lockAlone) results.lockOutput = { lockers, lockProblem };
    // A one-off task runs by itself when due, then removes itself.
    const once = await value<{ runAt: number }>("register", JSON.stringify({ id: "once", handler: "mark", delayMs: 3000, budgetMs: 20_000 }));
    const first = await waitForRun("once", 1);
    results.ranWhenDue = first.budgetMs > 0 && first.budgetMs <= 20_000 && Date.now() >= once.runAt;
    await waitForEnd(first);
    results.onceRemoved = !(await ids()).includes("once");
    // A retry is registered again; its second run, a success, removes the task.
    await value("register", JSON.stringify({ id: "retry", handler: "mark", delayMs: 3_600_000 }));
    // Listed while pending (the one-off above may have run and gone before a listing).
    results.listedOneOff = (await ids()).includes("retry");
    await runNow("retry");
    await waitForEnd(await waitForRun("retry", 1));
    const retrying = (await value<{ id: string; retries: number }[]>("list")).find(task => task.id === "retry");
    results.retryRegistered = retrying?.retries === 1;
    await runNow("retry");
    await waitForEnd(await waitForRun("retry", 2));
    results.retryRemoved = !(await ids()).includes("retry");
    // A periodic task with a condition lists as registered, and unregisters.
    await value("register", JSON.stringify({ id: "hourly", handler: "mark", intervalMs: 3_600_000, constraints: { network: true } }));
    const hourly = (await value<{ id: string; intervalMs?: number; constraints: { network: boolean } }[]>("list")).find(task => task.id === "hourly");
    results.periodicListed = hourly?.intervalMs === 3_600_000 && hourly.constraints.network;
    if (runtime.startsWith("tarve-run")) {
      // The scheduler launches `tarve run`, the task's run after its --.
      const definition = windows
        ? (await execute("schtasks.exe", ["/Query", "/TN", taskPath(key, sid, "hourly"), "/XML"])).output
        : readFileSync(join(unitDirectory(), `tarve-${key}-hourly.service`), "utf8");
      results.launchesTarveRun = definition.includes(cliPath) && definition.includes('"--" "--tarve-background-task=');
    }
    if (windows) {
      const { output } = await execute("schtasks.exe", ["/Query", "/TN", taskPath(key, sid, "hourly"), "/XML"]);
      results.networkCondition = output.includes("<RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable>");
    } else {
      // A realtime timer, due an hour from now (systemd's own reading of it: "@<seconds since the epoch>").
      const { output } = await execute("systemctl", ["--user", "show", "--property=NextElapseUSecRealtime", "--timestamp=unix", `tarve-${key}-hourly.timer`]);
      const due = Number(/NextElapseUSecRealtime=@(\d+)/.exec(output)?.[1]) * 1000;
      results.periodicTimer = Math.abs(due - (Date.now() + 3_600_000)) < 60_000;
      // Registered again as it is, a timer with no next elapse (stopped here) is started again.
      await execute("systemctl", ["--user", "stop", `tarve-${key}-hourly.timer`]);
      await value("register", JSON.stringify({ id: "hourly", handler: "mark", intervalMs: 3_600_000, constraints: { network: true } }));
      const again = await execute("systemctl", ["--user", "show", "--property=ActiveState,NextElapseUSecRealtime", "--timestamp=unix", `tarve-${key}-hourly.timer`]);
      results.periodicRepaired = /^ActiveState=active$/m.test(again.output) && /^NextElapseUSecRealtime=@\d+$/m.test(again.output);
    }
    results.unregistered = await value<boolean>("unregister", "hourly");
    results.unregisterAgain = (await value<boolean>("unregister", "hourly")) === false;
    // Idle: Task Scheduler's condition; Linux has none and says so.
    const idle = await cli("register", JSON.stringify({ id: "idle", handler: "mark", delayMs: 3_600_000, constraints: { idle: true } }));
    results.idle = windows ? idle.ok : !idle.ok && idle.name === "BackgroundTasksUnsupportedError";
    results.runs = runs().map(run => `${run.id}#${run.attempt}`);
    if (gone) {
      // The launch failed, and the timer still has its next run, as systemctl --user list-timers shows it.
      await waitForElapse(`${gone.name}.timer`, gone.registered);
      const service = await execute("systemctl", ["--user", "show", "--property=ConditionResult", `${gone.name}.service`]);
      results.goneLaunchFailed = /^ConditionResult=no$/m.test(service.output);
      const timers = await execute("systemctl", ["--user", "list-timers", "--all", "--no-pager", `${gone.name}.timer`]);
      const line = timers.output.split("\n").find(text => text.includes(`${gone!.name}.timer`))?.trim() ?? "";
      results.goneListTimers = line;
      results.goneRepeats = line !== "" && !/^(-|n\/a)\s/.test(line);
    }
  } finally {
    if (gone) results.goneRemoved = await unregisterLinux(gone.key, "repeat");
    // What the uninstaller runs.
    const removal = await execute(command[0]!, [...command.slice(1), "--tarve-background-tasks-remove-all"], { cwd: directory });
    results.removeAll = removal.code === 0 && (await ids()).length === 0;
    if (removal.code !== 0) results.removeAllOutput = removal.output;
    if (windows) {
      // The folders left in \Tarve, or "absent" once \Tarve is gone too.
      const script = "$s = New-Object -ComObject Schedule.Service; $s.Connect(); $root = $s.GetFolder('\\').GetFolders(0) | Where-Object Name -eq 'Tarve'; if ($root) { 'folders:' + (($root.GetFolders(0) | ForEach-Object Name) -join ',') } else { 'absent' }";
      const { code, output } = await execute("powershell.exe", ["-NoProfile", "-Command", script]);
      const left = output.trim().startsWith("folders:") ? output.trim().slice("folders:".length).split(",").filter(Boolean) : [];
      results.folderRemoved = code === 0 && !left.includes(folderName(key, sid));
      // \Tarve stays only while another app has a folder in it.
      results.rootRemovedWhenEmpty = code === 0 && (output.trim() === "absent" || left.length > 0);
    }
    rmSync(directory, { recursive: true, force: true });
  }
  return results;
}

let failed = false;
for (const runtime of runtimes) {
  try {
    const results = await check(runtime);
    const bad = Object.entries(results).filter(([, ok]) => ok === false);
    failed ||= bad.length > 0;
    console.log(`${bad.length ? "FAIL" : "PASS"} ${runtime}: ${JSON.stringify(results)}`);
  } catch (error) {
    failed = true;
    console.log(`FAIL ${runtime}: ${(error as Error).stack ?? error}`);
  }
}
process.exit(failed ? 1 : 0);
