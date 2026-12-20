import type { BackgroundTaskHandler, Launch, StoredTask } from "./spec";
import { backoff, DEFER_MS, EXIT, KILL_MARGIN_MS } from "./spec";

/** How a run ended: `timeout` is a retry the time budget forced, `stopped` one the system asked for. */
export type Outcome = "success" | "retry" | "failure" | "timeout" | "stopped";

/** Subscribes to the system's request to stop the run (Android's JobService): unsubscribes. */
export type StopSource = (stop: () => void) => () => void;

export interface Clock {
  now(): number;
  setTimeout(callback: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

export const systemClock: Clock = {
  now: () => Date.now(),
  setTimeout: (callback, ms) => setTimeout(callback, ms),
  clearTimeout: handle => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/**
 * Runs the launch's handler within its time budget. When the budget runs out, or `stops` says
 * the system stops the run, the run's signal aborts and the run ends there as a retry: what the
 * handler still does is not waited for.
 */
export function runHandler(handlers: ReadonlyMap<string, BackgroundTaskHandler>, launch: Launch, clock: Clock, report: (message: string) => void, stops?: StopSource): Promise<Outcome> {
  const handler = handlers.get(launch.handler);
  const label = `Background task ${launch.id}`;
  if (!handler) {
    report(`${label}: no handler named ${launch.handler} (defineBackgroundTask it before handleBackgroundLaunch runs)`);
    return Promise.resolve("failure");
  }
  const controller = new AbortController();
  const deadline = clock.now() + launch.budgetMs;
  return new Promise<Outcome>(resolve => {
    let settled = false;
    const settle = (outcome: Outcome) => {
      if (settled) return;
      settled = true;
      clock.clearTimeout(timer);
      unsubscribe?.();
      resolve(outcome);
    };
    const end = (outcome: "timeout" | "stopped", why: string) => {
      if (settled) return;
      report(`${label}: ${why}; it runs again later`);
      settle(outcome);
      controller.abort(new Error(`${label}: ${why}`));
    };
    const timer = clock.setTimeout(() => end("timeout", `its time budget of ${launch.budgetMs} ms ran out`), launch.budgetMs);
    const unsubscribe = stops?.(() => end("stopped", "the system stopped its run"));
    new Promise<unknown>(started => started(handler({ id: launch.id, handler: launch.handler, attempt: launch.attempt, signal: controller.signal, deadline }))).then(
      result => {
        if (result === undefined || result === "success") settle("success");
        else if (result === "retry") settle("retry");
        else {
          report(`${label}: handler ${launch.handler} returned ${JSON.stringify(result)}; it returns "success", "retry" or nothing`);
          settle("failure");
        }
      },
      error => {
        report(`${label} failed: ${describe(error)}`);
        settle("failure");
      },
    );
  });
}

/** The error and its frames: V8 and JavaScriptCore start the stack with "Name: message", QuickJS has only the frames. */
function describe(error: unknown): string {
  if (!(error instanceof Error)) return String(error);
  const header = `${error.name}: ${error.message}`;
  const stack = error.stack?.trimEnd() ?? "";
  return stack.startsWith(header) ? stack : [header, stack].filter(Boolean).join("\n");
}

/**
 * What a desktop scheduler keeps registered while `task` runs from `now`: the run counted as a
 * retry, due once the OS scheduler has surely ended the run, after the backoff. A run the OS
 * ends or that crashes so comes again as the next attempt; a run that ends registers afterRun's.
 */
export function runningRecord(task: StoredTask, now: number): StoredTask {
  const retries = task.retries + 1;
  return { ...task, retries, retryAt: now + task.budgetMs + KILL_MARGIN_MS + backoff(retries) };
}

/**
 * What a desktop scheduler keeps of `task` after a run that ended with `outcome` at `now`:
 * the task to register again, or undefined to remove it. `deferred`: its constraints kept the
 * run from starting.
 */
export function afterRun(task: StoredTask, outcome: Outcome | "deferred", now: number): StoredTask | undefined {
  const { retryAt: _retryAt, ...base } = task;
  switch (outcome) {
    case "retry":
    case "timeout":
    case "stopped": {
      const retries = task.retries + 1;
      return { ...base, retries, retryAt: now + backoff(retries) };
    }
    case "deferred":
      return { ...task, retryAt: now + Math.min(DEFER_MS, task.intervalMs ?? DEFER_MS) };
    default:
      return task.runAt === undefined ? { ...base, retries: 0 } : undefined;
  }
}

/** The exit code a run that ended with `outcome` reports. */
export function exitCode(outcome: Outcome | "deferred"): number {
  return outcome === "retry" || outcome === "timeout" || outcome === "stopped" ? EXIT.retry : outcome === "failure" ? EXIT.failure : EXIT.success;
}
