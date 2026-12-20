// @tarve/plugin-background-tasks: the app's handlers, run by the OS scheduler while the app is in
// the background or not running, in a launch of the app with no window.
//
//   defineBackgroundTask("sync", async ({ signal }) => (await sync(signal)) ? "success" : "retry");
//   if (!handleBackgroundLaunch()) createApp(App, { plugins: [backgroundTasks] });
//   await registerBackgroundTask({ id: "sync", handler: "sync", intervalMs: 3_600_000, constraints: { network: true } });
import { definePlugin } from "@tarve/core";
import * as android from "./android";
import { desktopAppKey, desktopLaunch, type DesktopLaunch } from "./launch";
import * as linux from "./linux";
import { afterRun, exitCode, runHandler, runningRecord, systemClock, type Clock, type StopSource } from "./runner";
import type { BackgroundTask, BackgroundTaskHandler, BackgroundTaskRequest, Launch, Platform, StoredTask } from "./spec";
import { EXIT, NAME, newGeneration, parseLaunch, platformOf, publicTask, REMOVE_ALL_FLAG, taskFor, unchanged } from "./spec";
import * as windows from "./windows";

export type { BackgroundTask, BackgroundTaskConstraints, BackgroundTaskHandler, BackgroundTaskRequest, BackgroundTaskResult, BackgroundTaskRun } from "./spec";
export { BackgroundTasksUnsupportedError } from "./spec";
export { desktopAppKey, desktopLaunch, type DesktopLaunch } from "./launch";

const handlers = new Map<string, BackgroundTaskHandler>();

/**
 * Names `handler` for tasks to run. Define every handler at the top of the app's entry, before
 * `handleBackgroundLaunch`: a background launch runs the entry, then the task's handler.
 */
export function defineBackgroundTask(name: string, handler: BackgroundTaskHandler): void {
  if (typeof name !== "string" || !NAME.test(name)) throw new TypeError(`Background task handler names are 1-64 letters, digits, _ or - (got ${JSON.stringify(name)})`);
  if (typeof handler !== "function") throw new TypeError(`Background task handler ${name} must be a function`);
  if (handlers.has(name)) throw new Error(`Background task handler ${name} is already defined`);
  handlers.set(name, handler);
}

/** A desktop OS scheduler (windows.ts, linux.ts). */
export interface DesktopScheduler {
  register(task: StoredTask, app: string, launch: DesktopLaunch, now: number): Promise<void>;
  unregister(app: string, id: string): Promise<boolean>;
  list(app: string): Promise<StoredTask[]>;
  read(app: string, id: string): StoredTask | undefined | Promise<StoredTask | undefined>;
  /** The task's constraints hold now, where the runner checks them (Linux; Task Scheduler checks its own). */
  constraintsHold(task: StoredTask): boolean;
  /** The task's next run is scheduled (Linux: its timer waits to elapse; Task Scheduler's triggers repeat by themselves). */
  scheduled(app: string, id: string): Promise<boolean>;
  /** Runs `body` holding the task's lock, which every process of the user shares. */
  locked<T>(app: string, id: string, body: () => Promise<T>): Promise<T>;
}

const desktop = (platform: "win32" | "linux"): DesktopScheduler => platform === "win32"
  ? { ...windows, constraintsHold: () => true, scheduled: async () => true }
  : linux;

/** JobScheduler's side (android.ts). */
export interface AndroidScheduler {
  list(): StoredTask[];
  register(task: StoredTask, now: number): void;
}

/**
 * Registers a task, replacing one of the same id, unless the same periodic schedule is
 * registered (`unchanged`): what is registered.
 */
export async function registerBackgroundTask(request: BackgroundTaskRequest): Promise<BackgroundTask> {
  const platform = platformOf(process.platform);
  const now = Date.now();
  const task = taskFor(request, platform, now, newGeneration());
  if (platform === "android") return publicTask(registerAndroid(android, task, now));
  const launch = desktopLaunch();
  return publicTask(await registerDesktop(desktop(platform), desktopAppKey(launch.entry), launch, task, now));
}

/** Registers `task` with JobScheduler unless the same periodic schedule is registered, which a running job then keeps: what is registered. */
export function registerAndroid(scheduler: AndroidScheduler, task: StoredTask, now: number): StoredTask {
  const registered = scheduler.list().find(item => item.id === task.id);
  if (registered && unchanged(registered, task)) return registered;
  scheduler.register(task, now);
  return task;
}

/**
 * Registers `task` with a desktop scheduler unless the same periodic schedule is registered,
 * which is registered again only when its next run is not scheduled: what is registered.
 */
export function registerDesktop(scheduler: DesktopScheduler, app: string, launch: DesktopLaunch, task: StoredTask, now: number): Promise<StoredTask> {
  return scheduler.locked(app, task.id, async () => {
    const registered = await scheduler.read(app, task.id);
    if (registered && unchanged(registered, task)) {
      if (!(await scheduler.scheduled(app, task.id))) await scheduler.register(registered, app, launch, now);
      return registered;
    }
    await scheduler.register(task, app, launch, now);
    return task;
  });
}

/** Removes a task from a desktop scheduler: true, or false when none had that id. */
export function unregisterDesktop(scheduler: DesktopScheduler, app: string, id: string): Promise<boolean> {
  return scheduler.locked(app, id, () => scheduler.unregister(app, id));
}

/** Removes a task: true, or false when none had that id. A run under way finishes (Android stops it). */
export async function unregisterBackgroundTask(id: string): Promise<boolean> {
  if (typeof id !== "string" || !NAME.test(id)) throw new TypeError(`Background task id must be 1-64 letters, digits, _ or - (got ${JSON.stringify(id)})`);
  const platform = platformOf(process.platform);
  return platform === "android" ? android.unregister(id) : unregisterDesktop(desktop(platform), desktopAppKey(desktopLaunch().entry), id);
}

/** The app's registered tasks, by id. */
export async function listBackgroundTasks(): Promise<BackgroundTask[]> {
  const platform = platformOf(process.platform);
  const tasks = platform === "android" ? android.list() : await desktop(platform).list(desktopAppKey(desktopLaunch().entry));
  return tasks.map(publicTask);
}

/**
 * Call it at the top of the app's entry, after `defineBackgroundTask`. False when this launch
 * is the app's own: go on and open the window. True when the scheduler launched the app to run
 * a task (or its uninstaller, with `--tarve-background-tasks-remove-all`, to remove them): it
 * runs that and ends the process, so open no window.
 */
export function handleBackgroundLaunch(argv: readonly string[] = process.argv): boolean {
  if (argv.includes(REMOVE_ALL_FLAG)) {
    void removeAll().then(() => process.exit(EXIT.success), error => {
      console.error(error);
      process.exit(EXIT.failure);
    });
    return true;
  }
  const launch = parseLaunch(argv);
  if (!launch) return false;
  const platform = platformOf(process.platform);
  void runLaunch(launch, systemClock, message => console.error(message), platform === "android" ? null : desktop(platform), systemStops(platform)).then(code => process.exit(code), error => {
    console.error(error);
    process.exit(EXIT.failure);
  });
  return true;
}

/** The system's requests to stop a run on `platform`: on Android, JobService's through TarveHeadless.stop ("SIGTERM"). */
export function systemStops(platform: Platform): StopSource | undefined {
  if (platform !== "android") return undefined;
  return stop => {
    process.once("SIGTERM", stop);
    return () => process.off("SIGTERM", stop);
  };
}

async function removeAll(): Promise<void> {
  for (const task of await listBackgroundTasks()) await unregisterBackgroundTask(task.id);
  if (process.platform === "win32") await windows.removeFolder(desktopAppKey(desktopLaunch().entry));
}

/**
 * Runs a launch's task: its exit code. On Windows and Linux it keeps the task's schedule: while
 * the handler runs, a retry stays registered (runningRecord); after it, a one-off task that ran
 * is removed, a retry is scheduled, a periodic task's next run comes an interval later. A
 * registration the app made (or a removal) while the handler ran stays as it is.
 */
export async function runLaunch(
  launch: Launch, clock: Clock, report: (message: string) => void,
  /** null on Android, where the system keeps the schedule. */
  scheduler: DesktopScheduler | null, stops?: StopSource,
): Promise<number> {
  if (!scheduler) return exitCode(await runHandler(handlers, launch, clock, report, stops));
  const app = launch.app;
  if (app === undefined) throw new TypeError(`Background task ${launch.id}: a launch on ${process.platform} names its app`);
  const command = desktopLaunch();
  // Under the task's lock: what is read is what is written over.
  const task = await scheduler.locked(app, launch.id, async (): Promise<StoredTask | "absent" | "deferred"> => {
    const task = await scheduler.read(app, launch.id);
    if (!task) return "absent";
    if (!scheduler.constraintsHold(task)) {
      await scheduler.register(afterRun(task, "deferred", clock.now())!, app, command, clock.now());
      return "deferred";
    }
    await scheduler.register(runningRecord(task, clock.now()), app, command, clock.now());
    return task;
  });
  if (task === "absent") {
    report(`Background task ${launch.id} is no longer registered: it does not run`);
    return EXIT.success;
  }
  if (task === "deferred") return exitCode("deferred");
  const outcome = await runHandler(handlers, launch, clock, report, stops);
  await scheduler.locked(app, launch.id, async () => {
    if ((await scheduler.read(app, launch.id))?.generation !== task.generation) return;
    const next = afterRun(task, outcome, clock.now());
    if (next) await scheduler.register(next, app, command, clock.now());
    else await scheduler.unregister(app, launch.id);
  });
  return exitCode(outcome);
}

const backgroundTasks = definePlugin({
  name: "@tarve/plugin-background-tasks",
  version: "0.16.0",
  namespace: "backgroundTasks",
  tarvePluginApi: 1,
  setup: () => ({
    register: registerBackgroundTask,
    unregister: unregisterBackgroundTask,
    list: listBackgroundTasks,
  }),
});

export default backgroundTasks;
