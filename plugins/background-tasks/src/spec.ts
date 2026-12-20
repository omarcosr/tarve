/** What a handler answers: done, or run me again after a backoff. Returning nothing is success. */
export type BackgroundTaskResult = "success" | "retry";

export interface BackgroundTaskRun {
  readonly id: string;
  readonly handler: string;
  /** 1 on the first run, one more on each retry. */
  readonly attempt: number;
  /** Aborted when the time budget runs out; the run then ends as a retry. */
  readonly signal: AbortSignal;
  /** When the time budget runs out (`Date.now()` milliseconds). */
  readonly deadline: number;
}

export type BackgroundTaskHandler = (run: BackgroundTaskRun) => BackgroundTaskResult | void | Promise<BackgroundTaskResult | void>;

export interface BackgroundTaskConstraints {
  /** Run only with a network connection. */
  network?: boolean;
  /** Run only on external power. */
  charging?: boolean;
  /** Run only while the device is idle (Android, Windows; Linux refuses it). */
  idle?: boolean;
}

export interface BackgroundTaskRequest {
  /** The task's name, unique in the app: letters, digits, `_` and `-`. Registering it again replaces it. */
  id: string;
  /** The name a `defineBackgroundTask` call gave the handler that runs it. */
  handler: string;
  /** A one-off task: its earliest run, this many milliseconds from now (default 0). */
  delayMs?: number;
  /**
   * A periodic task instead: at most one run per interval, the first within the first interval.
   * At least 15 minutes on Android and 1 minute on Windows and Linux (Windows counts whole minutes).
   */
  intervalMs?: number;
  constraints?: BackgroundTaskConstraints;
  /** How long a run may take, in milliseconds: default 60 000, at most 600 000 (Android's limit). */
  budgetMs?: number;
}

/** A registered task, as `listBackgroundTasks` reports it. */
export interface BackgroundTask {
  id: string;
  handler: string;
  /** A one-off task: when it is due (`Date.now()` milliseconds). */
  runAt?: number;
  /** A periodic task: its interval in milliseconds. */
  intervalMs?: number;
  constraints: Required<BackgroundTaskConstraints>;
  budgetMs: number;
  /** Retries asked for since the last run that ended otherwise. */
  retries: number;
}

/** The OS-side record of a task: what the runner reschedules from. */
export interface StoredTask extends BackgroundTask {
  /** A retry, or a run its constraints put off, is due then (Windows, Linux). */
  retryAt?: number;
  /** New with each registerBackgroundTask; the runner's own rescheduling keeps it. */
  generation: string;
}

/** Thrown where background tasks cannot run: macOS, or Linux without a user systemd. */
export class BackgroundTasksUnsupportedError extends Error {
  override name = "BackgroundTasksUnsupportedError";
}

export const NAME = /^[A-Za-z0-9_-]{1,64}$/;
export const DEFAULT_BUDGET_MS = 60_000;
export const MAX_BUDGET_MS = 600_000;
/** JobInfo.getMinPeriodMillis(). */
export const ANDROID_MIN_INTERVAL_MS = 15 * 60_000;
/** Task Scheduler's shortest repetition, which the Linux timers share. */
export const DESKTOP_MIN_INTERVAL_MS = 60_000;
/** Task Scheduler's longest repetition. */
export const WINDOWS_MAX_INTERVAL_MS = 31 * 24 * 60 * 60_000;
/** How long past its budget the OS scheduler ends a run the runner did not end (Windows, Linux). */
export const KILL_MARGIN_MS = 60_000;
export const FIRST_BACKOFF_MS = 30_000;
/** JobInfo.MAX_BACKOFF_DELAY_MILLIS. */
export const MAX_BACKOFF_MS = 5 * 60 * 60_000;
/** A run its constraints put off is tried again this much later (Linux; a periodic one at most an interval later). */
export const DEFER_MS = 15 * 60_000;

/** Exit codes of a background run: the OS scheduler shows them, Android reads them. */
export const EXIT = { success: 0, failure: 1, retry: 75 } as const;

export type Platform = "win32" | "linux" | "android";

export function platformOf(platform: string): Platform {
  if (platform === "win32" || platform === "linux" || platform === "android") return platform;
  throw new BackgroundTasksUnsupportedError(`Background tasks are not supported on ${platform}: Windows, Linux and Android run them.`);
}

/** The task to store for `request`, registered at `now` as `generation`, or a TypeError naming what is wrong. */
export function taskFor(request: BackgroundTaskRequest, platform: Platform, now: number, generation: string): StoredTask {
  if (!request || typeof request !== "object") throw new TypeError("registerBackgroundTask needs a request object");
  const { id, handler, delayMs, intervalMs, budgetMs = DEFAULT_BUDGET_MS } = request;
  if (typeof id !== "string" || !NAME.test(id)) throw new TypeError(`Background task id must be 1-64 letters, digits, _ or - (got ${JSON.stringify(id)})`);
  if (typeof handler !== "string" || !NAME.test(handler)) throw new TypeError(`Background task ${id}: handler must be 1-64 letters, digits, _ or - (got ${JSON.stringify(handler)})`);
  if (delayMs !== undefined && intervalMs !== undefined) throw new TypeError(`Background task ${id}: give delayMs (one-off) or intervalMs (periodic), not both`);
  if (delayMs !== undefined && (!Number.isSafeInteger(delayMs) || delayMs < 0)) throw new TypeError(`Background task ${id}: delayMs must be a whole number of milliseconds, 0 or more`);
  if (!Number.isSafeInteger(budgetMs) || budgetMs < 1000 || budgetMs > MAX_BUDGET_MS) {
    throw new TypeError(`Background task ${id}: budgetMs must be a whole number of milliseconds from 1000 to ${MAX_BUDGET_MS}`);
  }
  if (intervalMs !== undefined) {
    const least = platform === "android" ? ANDROID_MIN_INTERVAL_MS : DESKTOP_MIN_INTERVAL_MS;
    if (!Number.isSafeInteger(intervalMs) || intervalMs < least) {
      throw new TypeError(`Background task ${id}: intervalMs must be a whole number of milliseconds, at least ${least} on ${platform}`);
    }
    if (platform === "win32" && intervalMs > WINDOWS_MAX_INTERVAL_MS) {
      throw new TypeError(`Background task ${id}: intervalMs must be at most ${WINDOWS_MAX_INTERVAL_MS} (31 days, Task Scheduler's longest repetition) on win32`);
    }
  }
  const given = request.constraints ?? {};
  if (typeof given !== "object") throw new TypeError(`Background task ${id}: constraints must be an object`);
  const constraints = { network: false, charging: false, idle: false };
  for (const key of Object.keys(given) as (keyof BackgroundTaskConstraints)[]) {
    if (!(key in constraints)) throw new TypeError(`Background task ${id}: unknown constraint ${key}`);
    if (typeof given[key] !== "boolean") throw new TypeError(`Background task ${id}: constraints.${key} must be a boolean`);
    constraints[key] = given[key]!;
  }
  if (constraints.idle && platform === "linux") {
    throw new BackgroundTasksUnsupportedError(`Background task ${id}: the idle constraint is not supported on Linux (systemd timers have no idle condition)`);
  }
  return {
    id, handler,
    ...intervalMs === undefined ? { runAt: now + (delayMs ?? 0) } : { intervalMs },
    constraints, budgetMs, retries: 0, generation,
  };
}

/** A registration's generation: unique to it. */
export function newGeneration(): string {
  return crypto.randomUUID();
}

/**
 * `task` registers what is registered already: the same periodic schedule, which registering
 * again leaves as it is (its next run, its retries, a run under way). A one-off registration
 * always sets its due time from now.
 */
export function unchanged(registered: StoredTask, task: StoredTask): boolean {
  return registered.intervalMs !== undefined && registered.intervalMs === task.intervalMs && registered.handler === task.handler
    && registered.budgetMs === task.budgetMs && (["network", "charging", "idle"] as const).every(key => registered.constraints[key] === task.constraints[key]);
}

/** The task a stored record describes, or undefined for one this plugin did not write. */
export function readStored(text: string): StoredTask | undefined {
  let value: unknown;
  try { value = JSON.parse(text); } catch { return undefined; }
  if (!value || typeof value !== "object") return undefined;
  const task = value as StoredTask;
  const number = (item: unknown) => item === undefined || Number.isSafeInteger(item);
  const ok = typeof task.id === "string" && NAME.test(task.id) && typeof task.handler === "string" && NAME.test(task.handler)
    && (task.runAt === undefined) !== (task.intervalMs === undefined) && number(task.runAt) && number(task.intervalMs) && number(task.retryAt)
    && Number.isSafeInteger(task.budgetMs) && Number.isSafeInteger(task.retries) && typeof task.generation === "string"
    && !!task.constraints && ["network", "charging", "idle"].every(key => typeof (task.constraints as unknown as Record<string, unknown>)[key] === "boolean");
  return ok ? task : undefined;
}

/** The task as `listBackgroundTasks` reports it: without the runner's bookkeeping. */
export function publicTask(task: StoredTask): BackgroundTask {
  const { retryAt: _retryAt, generation: _generation, ...rest } = task;
  return rest;
}

/** The wait before retry number `retries` (1 for the first): 30 s doubling, at most 5 hours. */
export function backoff(retries: number): number {
  return Math.min(MAX_BACKOFF_MS, FIRST_BACKOFF_MS * 2 ** Math.max(0, retries - 1));
}

// ---- the launch argument ---------------------------------------------------------------

export const LAUNCH_FLAG = "--tarve-background-task=";
/** The uninstaller runs the app with this (Windows setup `beforeUninstall`): it removes the app's tasks. */
export const REMOVE_ALL_FLAG = "--tarve-background-tasks-remove-all";

/** What a background launch of the app runs: in its one argument. */
export interface Launch {
  id: string;
  handler: string;
  attempt: number;
  budgetMs: number;
  /** Windows and Linux: the app's key, which names its tasks there (Android has none). */
  app?: string;
}

export function launchArgument(launch: Launch): string {
  const params = new URLSearchParams({ id: launch.id, handler: launch.handler, attempt: String(launch.attempt), budget: String(launch.budgetMs) });
  if (launch.app !== undefined) params.set("app", launch.app);
  return LAUNCH_FLAG + params.toString();
}

/** The launch `argv` asks for, undefined when it asks for none; throws on a malformed one. */
export function parseLaunch(argv: readonly string[]): Launch | undefined {
  const argument = argv.find(item => item.startsWith(LAUNCH_FLAG));
  if (argument === undefined) return undefined;
  const params = new URLSearchParams(argument.slice(LAUNCH_FLAG.length));
  const id = params.get("id") ?? "";
  const handler = params.get("handler") ?? "";
  const attempt = Number(params.get("attempt"));
  const budgetMs = Number(params.get("budget"));
  const app = params.get("app") ?? undefined;
  if (!NAME.test(id) || !NAME.test(handler) || !Number.isSafeInteger(attempt) || attempt < 1
    || !Number.isSafeInteger(budgetMs) || budgetMs < 1 || (app !== undefined && !APP_KEY.test(app))) {
    throw new TypeError(`Malformed background task launch: ${argument}`);
  }
  return { id, handler, attempt, budgetMs, ...app === undefined ? {} : { app } };
}

export const APP_KEY = /^[A-Za-z0-9._]{1,100}$/;

/** An app's name as the key of its tasks: letters, digits, `.` and `_` (no `-`, which ends it in a unit name). */
export function appKey(name: string): string {
  const key = name.replace(/[^A-Za-z0-9._]/g, "_").slice(0, 100).replace(/^\.+$/, "_");
  return key || "_";
}
