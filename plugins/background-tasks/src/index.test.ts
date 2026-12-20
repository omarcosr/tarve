import { describe, expect, test } from "bun:test";
import { resolve } from "node:path";
import backgroundTasks, { defineBackgroundTask, desktopAppKey, desktopLaunch, handleBackgroundLaunch, registerAndroid, registerDesktop, runLaunch, systemStops, unregisterDesktop, type DesktopLaunch, type DesktopScheduler } from "./index";
import { takeRunCommand } from "./launch";
import type { Clock } from "./runner";
import type { BackgroundTaskResult, BackgroundTaskRun, StoredTask } from "./spec";
import { taskFor } from "./spec";

// The budget's timer never fires: a run ends when its handler settles.
const clock: Clock = { now: () => 5000, setTimeout: () => 0, clearTimeout: () => {} };
let answer: "success" | "retry" = "success";
const runs: number[] = [];
defineBackgroundTask("count", run => {
  runs.push(run.attempt);
  return answer;
});
/** A run the test ends: `gated()` resolves with it once its handler has started. */
let onGated: ((run: { run: BackgroundTaskRun; finish: (result: BackgroundTaskResult) => void }) => void) | undefined;
defineBackgroundTask("gate", run => new Promise<BackgroundTaskResult>(finish => onGated!({ run, finish })));
const gated = () => new Promise<{ run: BackgroundTaskRun; finish: (result: BackgroundTaskResult) => void }>(resolve => { onGated = resolve; });

/**
 * A scheduler in memory: what the runner registered and removed. `pauseRead()` holds the next
 * read once it has read, until released; `contended` resolves once a call waits for the lock.
 */
function memoryScheduler(tasks: StoredTask[], holds = true, waits = true) {
  const stored = new Map(tasks.map(task => [task.id, task]));
  const log: string[] = [];
  let pause: { reached: () => void; release: Promise<void> } | undefined;
  let lock = Promise.resolve();
  let holders = 0;
  let onContended!: () => void;
  const contended = new Promise<void>(resolve => { onContended = resolve; });
  const scheduler: DesktopScheduler = {
    register: async (task, app) => { log.push(`register ${app} ${task.id} retries=${task.retries} retryAt=${task.retryAt}`); stored.set(task.id, task); },
    unregister: async (app, id) => { log.push(`unregister ${app} ${id}`); return stored.delete(id); },
    list: async () => [...stored.values()],
    read: async (_app, id) => {
      const task = stored.get(id);
      const paused = pause;
      pause = undefined;
      if (paused) {
        paused.reached();
        await paused.release;
      }
      return task;
    },
    constraintsHold: () => holds,
    scheduled: async () => waits,
    async locked(_app, _id, body) {
      if (holders++ > 0) onContended();
      const previous = lock;
      let release!: () => void;
      lock = new Promise(resolve => { release = resolve; });
      await previous;
      try {
        return await body();
      } finally {
        holders--;
        release();
      }
    },
  };
  const pauseRead = () => {
    let release!: () => void;
    const reached = new Promise<void>(resolve => { pause = { reached: resolve, release: new Promise(done => { release = done; }) }; });
    return { reached, release: () => release() };
  };
  return { scheduler, log, stored, pauseRead, contended };
}

const none = { network: false, charging: false, idle: false };
const once: StoredTask = { id: "t", handler: "count", runAt: 0, constraints: none, budgetMs: 1000, retries: 0, generation: "g1" };
const launch = { id: "t", handler: "count", attempt: 1, budgetMs: 1000, app: "app.1" };
const command: DesktopLaunch = { command: ["/opt/app"], directory: "/opt", entry: "/opt/app" };
/** While a run is under way: a retry 1 s (budget) + 60 s (the OS's kill) + 30 s (first backoff) after it started at 5 s. */
const runningRetryAt = 5000 + 1000 + 60_000 + 30_000;

describe("runLaunch on a desktop scheduler", () => {
  test("a one-off task runs once, then is removed", async () => {
    const { scheduler, log } = memoryScheduler([once]);
    answer = "success";
    runs.length = 0;
    expect(await runLaunch(launch, clock, () => {}, scheduler)).toBe(0);
    expect(runs).toEqual([1]);
    expect(log).toEqual([`register app.1 t retries=1 retryAt=${runningRetryAt}`, "unregister app.1 t"]);
  });

  test("a retry is registered again with its backoff, and its exit code says so", async () => {
    const { scheduler, log } = memoryScheduler([once]);
    answer = "retry";
    expect(await runLaunch(launch, clock, () => {}, scheduler)).toBe(75);
    expect(log.at(-1)).toBe("register app.1 t retries=1 retryAt=35000");
  });

  test("while the handler runs its attempt is counted, so a run the OS kills or that crashes comes again as a retry", async () => {
    const { scheduler, stored } = memoryScheduler([{ ...once, handler: "gate" }]);
    const started = gated();
    const running = runLaunch({ ...launch, handler: "gate" }, clock, () => {}, scheduler);
    const { finish } = await started;
    expect(stored.get("t")).toMatchObject({ retries: 1, retryAt: runningRetryAt, generation: "g1" });
    finish("success");
    expect(await running).toBe(0);
    expect(stored.has("t")).toBe(false);
  });

  test("a periodic task that ran comes again an interval later, its retries reset", async () => {
    const { scheduler, stored } = memoryScheduler([{ ...once, runAt: undefined, intervalMs: 60_000, retries: 2, retryAt: 4000 }]);
    answer = "success";
    expect(await runLaunch(launch, clock, () => {}, scheduler)).toBe(0);
    expect(stored.get("t")).toEqual({ ...once, runAt: undefined, intervalMs: 60_000, retries: 0 });
  });

  test("a task no longer registered, or whose constraints do not hold, does not run", async () => {
    runs.length = 0;
    const reports: string[] = [];
    expect(await runLaunch(launch, clock, message => reports.push(message), memoryScheduler([]).scheduler)).toBe(0);
    expect(reports[0]).toContain("no longer registered");
    const { scheduler, log } = memoryScheduler([once], false);
    expect(await runLaunch(launch, clock, () => {}, scheduler)).toBe(0);
    expect(runs).toEqual([]);
    expect(log).toEqual([`register app.1 t retries=0 retryAt=${5000 + 15 * 60_000}`]);
  });

  test("on Android the system keeps the schedule: only the exit code", async () => {
    answer = "retry";
    expect(await runLaunch({ id: "t", handler: "count", attempt: 2, budgetMs: 1000 }, clock, () => {}, null)).toBe(75);
  });

  test("on Android a SIGTERM (TarveHeadless.stop, as JobScheduler stops the job) aborts the run's signal and ends it as a retry", async () => {
    const listeners = process.listenerCount("SIGTERM");
    const started = gated();
    const running = runLaunch({ id: "t", handler: "gate", attempt: 1, budgetMs: 1000 }, clock, () => {}, null, systemStops("android"));
    const { run } = await started;
    process.emit("SIGTERM", "SIGTERM");
    expect(run.signal.aborted).toBe(true);
    expect(await running).toBe(75);
    expect(process.listenerCount("SIGTERM")).toBe(listeners);
  });
});

describe("the app and a run of its task change the registration one at a time", () => {
  test("a registration the app makes while a run starts is not overwritten by the run's own record", async () => {
    const { scheduler, stored, pauseRead, contended } = memoryScheduler([once]);
    answer = "success";
    const paused = pauseRead();
    const running = runLaunch(launch, clock, () => {}, scheduler);
    await paused.reached;
    const newer = taskFor({ id: "t", handler: "count", delayMs: 60_000 }, "linux", clock.now(), "g2");
    const registering = registerDesktop(scheduler, "app.1", command, newer, clock.now());
    // The app's registration waits for the run's lock, or is made at once without one.
    await Promise.race([registering, contended]);
    paused.release();
    expect(await registering).toBe(newer);
    expect(await running).toBe(0);
    expect(stored.get("t")).toEqual(newer);
  });

  test("a removal the app makes while a run ends is not undone by the run's next registration", async () => {
    const { scheduler, stored, pauseRead, contended } = memoryScheduler([{ ...once, runAt: undefined, intervalMs: 60_000, handler: "gate" }]);
    const started = gated();
    const running = runLaunch({ ...launch, handler: "gate" }, clock, () => {}, scheduler);
    const { finish } = await started;
    const paused = pauseRead();
    finish("success");
    await paused.reached;
    const removing = unregisterDesktop(scheduler, "app.1", "t");
    await Promise.race([removing, contended]);
    paused.release();
    expect(await removing).toBe(true);
    expect(await running).toBe(0);
    expect(stored.has("t")).toBe(false);
  });
});

describe("a registration made while a task runs stays", () => {
  /** What registerBackgroundTask stores for `request`: a new generation. */
  const registration = (request: Parameters<typeof taskFor>[0], generation: string) => taskFor(request, "linux", clock.now(), generation);

  test("a one-off task that registers itself again from its handler runs again", async () => {
    const { scheduler, stored } = memoryScheduler([]);
    defineBackgroundTask("reschedule", async () => {
      await registerDesktop(scheduler, "app.1", command, registration({ id: "next", handler: "reschedule", delayMs: 60_000 }, "g2"), clock.now());
    });
    await scheduler.register({ ...once, id: "next", handler: "reschedule" }, "app.1", command, 0);
    expect(await runLaunch({ ...launch, id: "next", handler: "reschedule" }, clock, () => {}, scheduler)).toBe(0);
    expect(stored.get("next")).toMatchObject({ generation: "g2", runAt: 65_000, retries: 0 });
  });

  test("the app's registration (or removal) during a one-off run is not undone by the run's end", async () => {
    const { scheduler, stored } = memoryScheduler([{ ...once, handler: "gate" }]);
    const started = gated();
    const running = runLaunch({ ...launch, handler: "gate" }, clock, () => {}, scheduler);
    const { finish } = await started;
    const periodic = registration({ id: "t", handler: "count", intervalMs: 3_600_000 }, "g2");
    await registerDesktop(scheduler, "app.1", command, periodic, clock.now());
    finish("success");
    await running;
    expect(stored.get("t")).toEqual(periodic);

    const removed = memoryScheduler([{ ...once, handler: "gate" }]);
    const again = gated();
    const removedRun = runLaunch({ ...launch, handler: "gate" }, clock, () => {}, removed.scheduler);
    const second = await again;
    await removed.scheduler.unregister("app.1", "t");
    second.finish("retry");
    expect(await removedRun).toBe(75);
    expect(removed.stored.has("t")).toBe(false);
  });

  test("a periodic run's retry does not overwrite a newer registration", async () => {
    const { scheduler, stored } = memoryScheduler([{ ...once, runAt: undefined, intervalMs: 60_000, handler: "gate" }]);
    const started = gated();
    const running = runLaunch({ ...launch, handler: "gate" }, clock, () => {}, scheduler);
    const { finish } = await started;
    const newer = registration({ id: "t", handler: "gate", intervalMs: 60_000, budgetMs: 5000 }, "g2");
    await registerDesktop(scheduler, "app.1", command, newer, clock.now());
    finish("retry");
    expect(await running).toBe(75);
    expect(stored.get("t")).toEqual(newer);
  });
});

test("registering the same periodic schedule again leaves it as it is; a change replaces it", async () => {
  const hourly = taskFor({ id: "h", handler: "count", intervalMs: 3_600_000, constraints: { network: true } }, "win32", 1000, "g1");
  const { scheduler, log, stored } = memoryScheduler([{ ...hourly, retries: 2, retryAt: 9000 }]);
  const again = taskFor({ id: "h", handler: "count", intervalMs: 3_600_000, constraints: { network: true } }, "win32", 2000, "g2");
  expect(await registerDesktop(scheduler, "app.1", command, again, 2000)).toMatchObject({ generation: "g1", retries: 2, retryAt: 9000 });
  expect(log).toEqual([]);
  const changed = taskFor({ id: "h", handler: "count", intervalMs: 3_600_000 }, "win32", 3000, "g3");
  expect(await registerDesktop(scheduler, "app.1", command, changed, 3000)).toBe(changed);
  expect(stored.get("h")).toBe(changed);
  const oneOff = taskFor({ id: "o", handler: "count", delayMs: 10 }, "win32", 1000, "g4");
  await registerDesktop(scheduler, "app.1", command, oneOff, 1000);
  const later = taskFor({ id: "o", handler: "count", delayMs: 10 }, "win32", 4000, "g5");
  expect(await registerDesktop(scheduler, "app.1", command, later, 4000)).toBe(later);
});

test("registering the same periodic schedule again registers it anew when its next run is not scheduled (a Linux timer that will not elapse)", async () => {
  const hourly = { ...taskFor({ id: "h", handler: "count", intervalMs: 3_600_000 }, "linux", 1000, "g1"), retries: 1 };
  const { scheduler, log } = memoryScheduler([hourly], true, false);
  const again = taskFor({ id: "h", handler: "count", intervalMs: 3_600_000 }, "linux", 2000, "g2");
  // Registered again as it is: its retries and its generation (a run of it under way keeps its schedule).
  expect(await registerDesktop(scheduler, "app.1", command, again, 2000)).toBe(hourly);
  expect(log).toEqual(["register app.1 h retries=1 retryAt=undefined"]);
});

test("on Android registering the same periodic schedule again leaves the job (and a run of it) as it is; a change replaces it", () => {
  const request = { id: "h", handler: "count", intervalMs: 3_600_000, constraints: { charging: true } };
  const jobs = new Map([["h", { ...taskFor(request, "android", 1000, "g1"), retries: 1 }]]);
  const scheduled: string[] = [];
  const scheduler = { list: () => [...jobs.values()], register: (task: StoredTask) => { scheduled.push(task.generation); jobs.set(task.id, task); } };
  expect(registerAndroid(scheduler, taskFor(request, "android", 2000, "g2"), 2000)).toMatchObject({ generation: "g1", retries: 1 });
  expect(scheduled).toEqual([]);
  const changed = taskFor({ ...request, constraints: {} }, "android", 3000, "g3");
  expect(registerAndroid(scheduler, changed, 3000)).toBe(changed);
  expect(scheduled).toEqual(["g3"]);
});

test("handlers are named once", () => {
  expect(() => defineBackgroundTask("count", () => {})).toThrow("already defined");
  expect(() => defineBackgroundTask("no spaces", () => {})).toThrow("handler names");
});

test("an ordinary launch is the app's own", () => {
  expect(handleBackgroundLaunch(["bun", "app.tsx", "--flag"])).toBe(false);
});

test("the scheduler launches the executable, or the runtime and its script, from its directory", () => {
  expect(desktopLaunch("/opt/notes/Notes", ["/opt/notes/Notes"], undefined)).toEqual({ command: ["/opt/notes/Notes"], directory: "/opt/notes", entry: "/opt/notes/Notes" });
  expect(desktopLaunch("/usr/bin/node", ["/usr/bin/node", "app.mjs"], undefined)).toEqual({ command: ["/usr/bin/node", resolve("app.mjs")], directory: resolve("."), entry: resolve("app.mjs") });
  expect(desktopLaunch("/opt/tjs", ["/opt/tjs", "/srv/app.js"], undefined).command).toEqual(["/opt/tjs", "run", resolve("/srv/app.js")]);
});

test("under tarve run it launches the command the CLI gave, which the app takes out of its environment", () => {
  const run = { command: ["/usr/bin/bun", "/repo/cli.ts", "run", "/work/app.tsx", "--runtime", "node", "--node=/opt/node/bin/node", "--"], cwd: "/work", entry: "/work/app.tsx" };
  const env: Record<string, string | undefined> = { TARVE_RUN_COMMAND: JSON.stringify(run), HOME: "/home/me" };
  const taken = takeRunCommand(env);
  expect(env).toEqual({ HOME: "/home/me" });
  expect(takeRunCommand(env)).toBeUndefined();
  expect(desktopLaunch("/usr/bin/node", ["/usr/bin/node", "/tmp/tarve-node-run-1/app.mjs"], taken)).toEqual({ command: run.command, directory: "/work", entry: "/work/app.tsx" });
});

test("an app's key follows its entry, ignoring case on Windows", () => {
  const key = desktopAppKey("C:\\Apps\\Acme Notes.exe", "win32");
  expect(key).toMatch(/^Acme_Notes\.[0-9a-f]{8}$/);
  expect(desktopAppKey("c:\\apps\\acme notes.exe", "win32")).toBe(key.replace("Acme_Notes", "acme_notes"));
  expect(desktopAppKey("/opt/notes/notes", "linux")).not.toBe(desktopAppKey("/opt/notes2/notes", "linux"));
  expect(desktopAppKey("/opt/notes/notes", "linux")).not.toBe(desktopAppKey("/opt/Notes/notes", "linux"));
});

test("the plugin offers register, unregister and list as app commands", async () => {
  expect(backgroundTasks.namespace).toBe("backgroundTasks");
  expect(Object.keys(await backgroundTasks.setup({} as never) ?? {})).toEqual(["register", "unregister", "list"]);
});
