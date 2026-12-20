import { describe, expect, test } from "bun:test";
import { afterRun, exitCode, runHandler, runningRecord, type Clock } from "./runner";
import type { BackgroundTaskHandler, BackgroundTaskRun, StoredTask } from "./spec";

/** A clock the test moves: timers fire only from `advance`. */
function manualClock(start = 1000) {
  let now = start;
  const timers = new Map<number, { at: number; callback: () => void }>();
  let next = 1;
  const clock: Clock = {
    now: () => now,
    setTimeout: (callback, ms) => { timers.set(next, { at: now + ms, callback }); return next++; },
    clearTimeout: handle => { timers.delete(handle as number); },
  };
  const advance = (ms: number) => {
    now += ms;
    for (const [id, timer] of [...timers]) if (timer.at <= now) { timers.delete(id); timer.callback(); }
  };
  return { clock, advance, pending: () => timers.size };
}

const launch = { id: "sync", handler: "pull", attempt: 2, budgetMs: 5000 };
const run = (handler: BackgroundTaskHandler, clock = manualClock().clock, reports: string[] = []) =>
  runHandler(new Map([["pull", handler]]), launch, clock, message => reports.push(message));

describe("runHandler", () => {
  test("hands the handler the run and reports what it answered", async () => {
    let seen: BackgroundTaskRun | undefined;
    const { clock, pending } = manualClock(1000);
    expect(await run(value => { seen = value; }, clock)).toBe("success");
    expect(seen).toMatchObject({ id: "sync", handler: "pull", attempt: 2, deadline: 6000 });
    expect(seen!.signal.aborted).toBe(false);
    expect(pending()).toBe(0);
    expect(await run(async () => "success" as const)).toBe("success");
    expect(await run(async () => "retry" as const)).toBe("retry");
  });

  test("a throw or an unknown answer is a failure, reported", async () => {
    const reports: string[] = [];
    expect(await run(() => { throw new Error("offline"); }, undefined, reports)).toBe("failure");
    expect(await run(() => "later" as never, undefined, reports)).toBe("failure");
    expect(reports[0]).toContain("offline");
    expect(reports[1]).toContain('returned "later"');
    expect(await runHandler(new Map(), launch, manualClock().clock, message => reports.push(message))).toBe("failure");
    expect(reports[2]).toContain("no handler named pull");
  });

  test("a failure's report names the error and its frames when the stack lacks the message, as on QuickJS", async () => {
    const reports: string[] = [];
    const error = new TypeError("not a constructor");
    error.stack = "    at watch (app.js:1:16731)\n";
    expect(await run(() => { throw error; }, undefined, reports)).toBe("failure");
    expect(reports[0]).toBe("Background task sync failed: TypeError: not a constructor\n    at watch (app.js:1:16731)");
  });

  test("the budget running out aborts the signal and ends the run as a timeout", async () => {
    const { clock, advance } = manualClock();
    let signal: AbortSignal | undefined;
    const reports: string[] = [];
    const outcome = run(value => { signal = value.signal; return new Promise(() => {}); }, clock, reports);
    advance(4999);
    expect(signal!.aborted).toBe(false);
    advance(1);
    expect(await outcome).toBe("timeout");
    expect(signal!.aborted).toBe(true);
    expect(reports[0]).toContain("time budget of 5000 ms ran out");
  });

  test("the system's stop aborts the signal and ends the run as stopped, and the run unsubscribes", async () => {
    const { clock, pending } = manualClock();
    let stop: (() => void) | undefined;
    let signal: AbortSignal | undefined;
    const reports: string[] = [];
    const outcome = runHandler(new Map([["pull", (value: BackgroundTaskRun) => { signal = value.signal; return new Promise<never>(() => {}); }]]), launch, clock, message => reports.push(message),
      listener => { stop = listener; return () => { stop = undefined; }; });
    stop!();
    expect(await outcome).toBe("stopped");
    expect(signal!.aborted).toBe(true);
    expect(reports[0]).toContain("the system stopped its run");
    expect(stop).toBeUndefined();
    expect(pending()).toBe(0);
  });
});

describe("afterRun", () => {
  const once: StoredTask = { id: "a", handler: "h", runAt: 10, constraints: { network: false, charging: false, idle: false }, budgetMs: 1000, retries: 0, generation: "g1" };
  const periodic: StoredTask = { ...once, runAt: undefined, intervalMs: 60_000 };
  delete periodic.runAt;

  test("a one-off task that ran is removed; one that asked again backs off", () => {
    expect(afterRun(once, "success", 100)).toBeUndefined();
    expect(afterRun(once, "failure", 100)).toBeUndefined();
    const first = afterRun(once, "retry", 100)!;
    expect(first).toMatchObject({ retries: 1, retryAt: 100 + 30_000 });
    expect(afterRun(first, "timeout", 200)).toMatchObject({ retries: 2, retryAt: 200 + 60_000 });
    expect(afterRun(first, "stopped", 200)).toMatchObject({ retries: 2, retryAt: 200 + 60_000 });
    expect(afterRun(first, "success", 300)).toBeUndefined();
  });

  test("a periodic task stays, its retries reset after a run that ends otherwise", () => {
    expect(afterRun(periodic, "success", 100)).toEqual(periodic);
    const retrying = afterRun(periodic, "retry", 100)!;
    expect(retrying).toMatchObject({ retries: 1, retryAt: 30_100, intervalMs: 60_000 });
    expect(afterRun(retrying, "failure", 200)).toEqual(periodic);
  });

  test("a run its constraints held back comes again later (a periodic one at most an interval later) without counting as a retry", () => {
    expect(afterRun(once, "deferred", 100)).toEqual({ ...once, retryAt: 100 + 15 * 60_000 });
    expect(afterRun(periodic, "deferred", 100)).toEqual({ ...periodic, retryAt: 100 + 60_000 });
  });

  test("while a run is under way, its attempt counts and a retry is due once the OS has surely ended it", () => {
    // 1 s budget, the OS's 60 s past it, then the backoff of the run's attempt (30 s, then 60 s).
    expect(runningRecord(once, 100)).toEqual({ ...once, retries: 1, retryAt: 100 + 1000 + 60_000 + 30_000 });
    expect(runningRecord({ ...periodic, retries: 1, retryAt: 5 }, 100)).toEqual({ ...periodic, retries: 2, retryAt: 100 + 1000 + 60_000 + 60_000 });
  });
});

test("exit codes: 0 done, 75 run again, 1 failed", () => {
  expect(["success", "deferred", "retry", "timeout", "stopped", "failure"].map(outcome => exitCode(outcome as never))).toEqual([0, 0, 75, 75, 75, 1]);
});
