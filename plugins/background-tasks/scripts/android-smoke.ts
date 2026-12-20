// Background tasks on Android: builds scripts/android-app.tsx (the plugin's own package, so its
// tarve.android Java, service and permission go in), installs it, lets it register its tasks and
// exit, then, with the app not running, has JobScheduler run the jobs now
// (`cmd jobscheduler run -f`): each run must come from the job's own process with no activity,
// a one-off task is gone after its run, a retry stays for a second run. A run the system stops
// (`cmd jobscheduler timeout`) sees its signal abort and ends, its job kept for a second attempt;
// a run that keeps the JavaScript busy past its budget is ended by the job, kept the same way.
// The app started while the periodic task runs registers it again: the run goes on and the task
// stays. Launched once more, the app finds the periodic task left and unregisters it.
//   bun plugins/background-tasks/scripts/android-smoke.ts [--device <serial>] [--target android-x64]
// Needs native/android/<abi>/libtarve_native.so (bun scripts/build-android.ts --abi x86_64).
import { spawn, spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { parseArgs } from "node:util";

const { values } = parseArgs({ options: { device: { type: "string" }, target: { type: "string", default: "android-x64" } } });
const serial = values.device ?? process.env.ANDROID_SERIAL;
const root = resolve(import.meta.dirname, "../../..");
const pkg = "dev.tarve.bgsmoke";
const apk = join(root, "dist", "BgSmoke.apk");
const WAIT_MS = 90_000;
/** Bounds on each adb call, an APK install and the APK build: a wedged adb fails the run at once. */
const ADB_MS = 60_000;
const INSTALL_MS = 600_000;
const BUILD_MS = 1_800_000;
const device = serial ? ["-s", serial] : [];

function adbWithin(timeout: number, ...args: string[]): string {
  const run = spawnSync("adb", [...device, ...args], { encoding: "utf8", timeout, killSignal: "SIGKILL" });
  if (run.error) throw new Error(`adb ${args.join(" ")}: ${run.error.message}`);
  if (run.status !== 0) throw new Error(`adb ${args.join(" ")} failed: ${run.stdout}${run.stderr}`);
  return run.stdout;
}
const adb = (...args: string[]) => adbWithin(ADB_MS, ...args);
/** Uninstalls the app if it is there: adb answers non-zero when it is not. */
function uninstall(): void {
  const run = spawnSync("adb", [...device, "uninstall", pkg], { encoding: "utf8", timeout: ADB_MS, killSignal: "SIGKILL" });
  if (run.error) throw new Error(`adb uninstall ${pkg}: ${run.error.message}`);
}

/** BackgroundTasks.jobId: Java's String.hashCode of the task's key, with bit 30 set. */
function jobId(id: string): number {
  let hash = 0;
  for (const char of `dev.tarve.backgroundtasks:${id}`) hash = (Math.imul(hash, 31) + char.charCodeAt(0)) | 0;
  return hash | 0x40000000;
}

// logcat from here on, line by line: waits resolve on a line, or fail past WAIT_MS.
adb("logcat", "-c");
const logcat = spawn("adb", [...device, "logcat", "-v", "brief", "tarve:I", "ActivityManager:I", "*:S"]);
const lines: string[] = [];
const waiting = new Set<{ test: (line: string) => boolean; done: (line: string) => void }>();
createInterface({ input: logcat.stdout }).on("line", line => {
  lines.push(line);
  for (const waiter of [...waiting]) if (waiter.test(line)) { waiting.delete(waiter); waiter.done(line); }
});
function waitFor(label: string, test: (line: string) => boolean): Promise<string> {
  const seen = lines.find(test);
  if (seen) return Promise.resolve(seen);
  return new Promise((done, fail) => {
    const waiter = { test, done: (line: string) => { clearTimeout(timer); done(line); } };
    const timer = setTimeout(() => { waiting.delete(waiter); fail(new Error(`no ${label} within ${WAIT_MS} ms; logcat:\n${lines.slice(-40).join("\n")}`)); }, WAIT_MS);
    waiting.add(waiter);
  });
}
const json = (line: string, tag: string) => JSON.parse(line.slice(line.indexOf(tag) + tag.length + 1)) as Record<string, unknown>;
/** JobScheduler's state for a task's job: "unknown…" once the job is gone, and adb then exits non-zero. */
function jobState(id: string): string {
  const run = spawnSync("adb", [...device, "shell", "cmd", "jobscheduler", "get-job-state", pkg, String(jobId(id))], { encoding: "utf8", timeout: ADB_MS, killSignal: "SIGKILL" });
  if (run.error) throw new Error(`adb get-job-state ${id}: ${run.error.message}`);
  const out = `${run.stdout}${run.stderr}`.trim();
  if (run.status !== 0 && !out.includes("Could not find job")) throw new Error(`adb get-job-state ${id} failed: ${out}`);
  return out;
}

const checks: Record<string, unknown> = {};
try {
  const build = spawnSync(process.execPath, [join(root, "packages/core/cli.ts"), "build", join(import.meta.dirname, "android-app.tsx"), "--target", values.target!, "--name", "BgSmoke", "--app-id", pkg, "--outfile", apk], { cwd: root, stdio: "inherit", timeout: BUILD_MS, killSignal: "SIGKILL" });
  if (build.error) throw new Error(`building the APK: ${build.error.message}`);
  if (build.status !== 0) throw new Error("building the APK failed");
  // Off the charger, the periodic task (charging: true) waits for the smoke's forced run: the
  // system runs it on its own otherwise, and the jobs forced meanwhile wait out its run.
  adb("shell", "cmd", "battery", "unplug");
  uninstall();
  adbWithin(INSTALL_MS, "install", "-r", apk);
  const charging = adb("shell", "cmd", "jobscheduler", "get-battery-charging").trim();
  if (charging !== "false") throw new Error(`JobScheduler still sees the device charging (${charging}) after cmd battery unplug`);
  adb("shell", "am", "start", "-W", "-n", `${pkg}/dev.tarve.TarveActivity`);
  const registeredLine = await waitFor("registration", line => line.includes("tarve-bg-registered "));
  const registered = json(registeredLine, "tarve-bg-registered");
  const list = registered.list as { id: string; runAt?: number; intervalMs?: number; constraints: Record<string, boolean> }[];
  checks.registered = list.map(task => task.id).join(",") === "block,hourly,once,retry,stopped";
  checks.periodicConstraints = list.find(task => task.id === "hourly")?.constraints.charging === true;
  checks.shortIntervalRefused = String(registered.short).includes("at least 900000 on android");
  checks.jobsScheduled = ["once", "retry", "stopped", "block", "hourly"].every(id => !jobState(id).includes("unknown"));
  const pidOf = (line: string) => /\(\s*(\d+)\)/.exec(line)?.[1];
  // `am kill` spares a process that is not cached yet: the app ends itself, so no run below has it.
  const appExit = (line: string) => waitFor("the app's exit", text => text.includes(`Process ${pkg} (pid ${pidOf(line)})`) && text.includes("died"));
  await appExit(registeredLine);

  const start = (id: string) => {
    adb("shell", "cmd", "jobscheduler", "run", "-f", pkg, String(jobId(id)));
    return waitFor(`the start of ${id}`, text => text.includes("tarve-bg-start ") && text.includes(`"id":"${id}"`));
  };
  // The job's process ends after its run, once JobScheduler has the result.
  const ended = (id: string, line: string) => waitFor(`the end of ${id}'s process`, text => text.includes("ActivityManager") && text.includes(`${pkg}:tarve_background`) && text.includes(`(pid ${pidOf(line)})`) && /died|Killing/.test(text));
  const run = async (id: string, attempt: number) => {
    adb("shell", "cmd", "jobscheduler", "run", "-f", pkg, String(jobId(id)));
    const line = await waitFor(`run ${attempt} of ${id}`, text => text.includes("tarve-bg-run ") && text.includes(`"id":"${id}","attempt":${attempt}`));
    await ended(id, line);
    return json(line, "tarve-bg-run");
  };
  const once = await run("once", 1);
  checks.headlessProcess = once.process === `${pkg}:tarve_background`;
  checks.budget = Number(once.budgetMs) > 0 && Number(once.budgetMs) <= 20_000;
  checks.onceGone = jobState("once").includes("unknown");
  await run("retry", 1);
  checks.retryKept = !jobState("retry").includes("unknown");
  await run("retry", 2);
  checks.retryGoneAfterSuccess = jobState("retry").includes("unknown");

  // The system stops the run: its signal aborts, the run and its process end, the job stays.
  const stopping = await start("stopped");
  adb("shell", "cmd", "jobscheduler", "timeout", pkg, String(jobId("stopped")));
  await waitFor("the stopped run's signal aborting", text => text.includes("tarve-bg-aborted ") && text.includes('"id":"stopped"'));
  await ended("stopped", stopping);
  checks.stoppedKept = !jobState("stopped").includes("unknown");
  await run("stopped", 2);
  checks.stoppedRanAgain = jobState("stopped").includes("unknown");

  // A handler that keeps the JavaScript busy past its 2 s budget: the job ends the run as a retry.
  const blocking = await start("block");
  await waitFor("the job's budget backstop", text => text.includes("background task block ran past its budget"));
  await ended("block", blocking);
  checks.blockKept = !jobState("block").includes("unknown");
  await run("block", 2);
  checks.blockRanAgain = jobState("block").includes("unknown");

  // The app starts while the periodic task runs and registers it again: the run goes on.
  const during = await start("hourly");
  adb("shell", "am", "start", "-W", "-n", `${pkg}/dev.tarve.TarveActivity`);
  const relaunchedLine = await waitFor("the app's start during the run", line => line.includes("tarve-bg-relaunched "));
  const relaunched = json(relaunchedLine, "tarve-bg-relaunched") as { again: { id: string; retries: number } };
  const hourlyRun = await waitFor("the end of hourly's run", text => text.includes("tarve-bg-run ") && text.includes('"id":"hourly","attempt":1'));
  await ended("hourly", during);
  await appExit(relaunchedLine);
  checks.startDuringRun = pidOf(hourlyRun) === pidOf(during) && relaunched.again.id === "hourly"
    && !lines.some(text => text.includes("tarve-bg-aborted ") && text.includes('"id":"hourly"'));
  checks.periodicKept = !jobState("hourly").includes("unknown");

  adb("shell", "am", "start", "-W", "-n", `${pkg}/dev.tarve.TarveActivity`);
  const left = json(await waitFor("the second launch", line => line.includes("tarve-bg-left ")), "tarve-bg-left");
  checks.leftPeriodic = (left.left as { id: string; retries: number }[]).map(task => `${task.id}:${task.retries}`).join(",") === "hourly:0";
  checks.unregistered = (left.after as unknown[]).length === 0 && jobState("hourly").includes("unknown");
} finally {
  logcat.kill();
  uninstall();
  spawnSync("adb", [...device, "shell", "cmd", "battery", "reset"], { timeout: ADB_MS, killSignal: "SIGKILL" });
}
const failed = Object.entries(checks).filter(([, ok]) => ok !== true);
console.log(`${failed.length ? "FAIL" : "PASS"} android background tasks: ${JSON.stringify(checks)}`);
process.exit(failed.length ? 1 : 0);
