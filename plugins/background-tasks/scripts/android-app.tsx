// The app scripts/android-smoke.ts installs. Its first launch registers the smoke's tasks through
// the plugin's commands, logs "tarve-bg-registered <json>" and exits. Its second, while the
// periodic task runs, registers that task again as apps do at every start, tells the run it
// started (the file app-started), logs "tarve-bg-relaunched <json>" and exits. Its third logs what
// is left as "tarve-bg-left <json>" and unregisters it. Background runs log from the job's own
// process, with no window: "tarve-bg-start" as a handler that waits starts, "tarve-bg-aborted"
// when its signal aborts, "tarve-bg-run" as a run ends.
import { createApp, Text, Window } from "@tarve/core";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { watch } from "node:fs/promises";
import { join } from "node:path";
import backgroundTasks, { defineBackgroundTask, handleBackgroundLaunch, type BackgroundTaskRun } from "../src/index";

// The app's files directory, in its own process and in the jobs'.
const home = process.env.HOME!;
const started = join(home, "app-started");
const launches = join(home, "launches");
const log = (tag: string, value: object) => console.log(`${tag} ${JSON.stringify(value)}`);
const ran = (run: BackgroundTaskRun) => {
  let processName = "";
  try { processName = readFileSync("/proc/self/cmdline", "utf8").split("\0")[0]!; } catch (error) { processName = String(error); }
  log("tarve-bg-run", { id: run.id, attempt: run.attempt, budgetMs: run.deadline - Date.now(), process: processName });
};
const aborted = (run: BackgroundTaskRun) => run.signal.addEventListener("abort", () => log("tarve-bg-aborted", { id: run.id, reason: String(run.signal.reason) }));

defineBackgroundTask("mark", run => {
  ran(run);
  return run.id === "retry" && run.attempt === 1 ? "retry" : "success";
});
// Its first run waits for its signal: the smoke stops the job.
defineBackgroundTask("wait", run => {
  if (run.attempt > 1) return ran(run);
  log("tarve-bg-start", { id: run.id, attempt: run.attempt });
  aborted(run);
  return new Promise<never>(() => {});
});
// Its first run keeps the JavaScript busy past the budget: only the job's backstop ends it.
defineBackgroundTask("block", run => {
  if (run.attempt > 1) return ran(run);
  log("tarve-bg-start", { id: run.id, attempt: run.attempt });
  for (;;) { /* busy */ }
});
// Runs until the app has started meanwhile.
defineBackgroundTask("await-app", async run => {
  log("tarve-bg-start", { id: run.id, attempt: run.attempt });
  aborted(run);
  const watching = new AbortController();
  run.signal.addEventListener("abort", () => watching.abort(run.signal.reason));
  const changes = watch(home, { signal: watching.signal })[Symbol.asyncIterator]();
  // The first next() starts the watch: a file made from here on is a change.
  let change = changes.next();
  while (!existsSync(started)) {
    await change;
    change = changes.next();
  }
  watching.abort();
  await change.catch(() => {});
  ran(run);
});

const hourly = { id: "hourly", handler: "await-app", intervalMs: 3_600_000, constraints: { network: true, charging: true } };

if (!handleBackgroundLaunch()) {
  const app = createApp(() => <Window title="Background tasks"><Text>Background tasks smoke</Text></Window>, { plugins: [backgroundTasks] });
  await app.ready;
  const tasks = backgroundTasks.client(app);
  const launch = existsSync(launches) ? Number(readFileSync(launches, "utf8")) + 1 : 1;
  writeFileSync(launches, String(launch));
  if (launch === 1) {
    await tasks.register({ id: "once", handler: "mark", delayMs: 3_600_000, budgetMs: 20_000 });
    await tasks.register({ id: "retry", handler: "mark", delayMs: 3_600_000 });
    await tasks.register({ id: "stopped", handler: "wait", delayMs: 3_600_000 });
    await tasks.register({ id: "block", handler: "block", delayMs: 3_600_000, budgetMs: 2000 });
    await tasks.register(hourly);
    const short = await tasks.register({ id: "short", handler: "mark", intervalMs: 60_000 }).then(() => "registered", (error: Error) => error.message);
    log("tarve-bg-registered", { list: await tasks.list(), short });
    process.exit(0);
  } else if (launch === 2) {
    const again = await tasks.register(hourly);
    writeFileSync(started, "");
    log("tarve-bg-relaunched", { again, list: await tasks.list() });
    process.exit(0);
  } else {
    const left = await tasks.list();
    for (const task of left) await tasks.unregister(task.id);
    log("tarve-bg-left", { left, after: await tasks.list() });
  }
}
