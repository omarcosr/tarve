import { expect, test } from "bun:test";
import type { ChildProcess } from "node:child_process";
import { EventEmitter } from "node:events";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { restartOnChange, runRelaunched } from "./supervise";

/** TARVE_RELAUNCH's nonce and file ("<nonce>:<file>"). */
function relaunchOf(env: NodeJS.ProcessEnv): { nonce: string; file: string } {
  const [nonce, ...file] = env.TARVE_RELAUNCH!.split(":");
  return { nonce: nonce!, file: file.join(":") };
}
/** What the app does as Tarve loads under the CLI: takes the nonce out of the file. */
function take(env: NodeJS.ProcessEnv): string {
  const { nonce, file } = relaunchOf(env);
  expect(readFileSync(file, "utf8")).toBe(nonce);
  rmSync(file);
  return file;
}
/** What app.relaunch() does under the CLI: marks the file as it begins, then for the start once its cleanup ran. */
const beginRelaunch = (file: string) => writeFileSync(file, "");
const markStart = (file: string) => writeFileSync(file, "start");

test("an app that relaunched runs again in the same environment, with a nonce of its own, and the last run's code is the CLI's", async () => {
  const runs: NodeJS.ProcessEnv[] = [];
  const code = await runRelaunched(async env => {
    runs.push(env);
    const file = take(env);
    // The first run relaunches; the second quits with 7.
    if (runs.length === 1) {
      beginRelaunch(file);
      markStart(file);
      return 0;
    }
    return 7;
  }, { APP: "notes" }, new EventEmitter());
  expect(code).toBe(7);
  expect(runs.map(env => env.APP)).toEqual(["notes", "notes"]);
  const [first, second] = runs.map(relaunchOf);
  expect(second!.file).toBe(first!.file);
  expect(second!.nonce).not.toBe(first!.nonce);
  expect(existsSync(dirname(first!.file))).toBe(false);
});

test("an app that ends without relaunching runs once", async () => {
  let runs = 0;
  expect(await runRelaunched(async () => { runs++; return 3; }, {}, new EventEmitter())).toBe(3);
  expect(runs).toBe(1);
});

test("a stop that reaches the CLI while the app relaunches ends it instead of starting the app again", async () => {
  const signals = new EventEmitter();
  let runs = 0;
  const code = await runRelaunched(async env => {
    runs++;
    const file = take(env);
    beginRelaunch(file);
    // Ctrl+C after the app decided to start again: it marks the start all the same.
    signals.emit("SIGINT");
    markStart(file);
    return 0;
  }, {}, signals);
  expect({ runs, code }).toEqual({ runs: 1, code: 130 });
});

test("a relaunch the app did not start (it heard the stop, or ended with an error) ends the CLI with the app's code", async () => {
  let runs = 0;
  const code = await runRelaunched(async env => {
    runs++;
    beginRelaunch(take(env));
    return 130;
  }, {}, new EventEmitter());
  expect({ runs, code }).toEqual({ runs: 1, code: 130 });
});

test("a stop before the relaunch began, which the app kept running through, does not stop it", async () => {
  const signals = new EventEmitter();
  let runs = 0;
  const code = await runRelaunched(async env => {
    if (++runs > 1) return 7;
    // Before the app took the nonce, and after.
    signals.emit("SIGINT");
    const file = take(env);
    signals.emit("SIGINT");
    beginRelaunch(file);
    markStart(file);
    return 0;
  }, {}, signals);
  expect({ runs, code }).toEqual({ runs: 2, code: 7 });
});

/**
 * restartOnChange's runs of an app that each `outcomes` ends as it says: "failed" by an error it
 * threw (src/main-thread.ts makes TARVE_DEV_FAILURE's file), else that exit code. `whileWaiting`
 * runs as a failed run waits, given the change it reports and the signals it listens to.
 */
async function devRuns(outcomes: ("failed" | number)[], whileWaiting: (change: () => void, signals: EventEmitter) => void) {
  const signals = new EventEmitter();
  let change: () => void = () => {};
  signals.on("newListener", (name: string) => { if (name === "SIGINT") queueMicrotask(() => whileWaiting(change, signals)); });
  let runs = 0;
  const code = await restartOnChange(env => {
    const outcome = outcomes[runs++]!;
    const child = Object.assign(new EventEmitter(), { kill: () => true }) as unknown as ChildProcess;
    queueMicrotask(() => {
      if (outcome === "failed") writeFileSync(env.TARVE_DEV_FAILURE!, "");
      child.emit("exit", outcome === "failed" ? 1 : outcome, null);
    });
    return child;
  }, changed => {
    change = changed;
    return () => {};
  }, signals);
  return { runs, code };
}

test("tarve dev on macOS: an app that failed starts again with the next change, and one that closed ends tarve dev with its code", async () => {
  expect(await devRuns(["failed", 0], change => change())).toEqual({ runs: 2, code: 0 });
  expect(await devRuns([3], () => {})).toEqual({ runs: 1, code: 3 });
});

test("tarve dev on macOS: a stop signal while a failed app waits for a change ends tarve dev as the signal says", async () => {
  expect(await devRuns(["failed"], (_change, signals) => signals.emit("SIGINT"))).toEqual({ runs: 1, code: 130 });
});

/** restartOnChange's exit code and runs, the first a run `during` is given the change and exit of, any later one ending with 0. */
async function firstRun(during: (change: () => void, exit: (code: number) => void, failure: string) => void) {
  let change: () => void = () => {};
  let runs = 0;
  const code = await restartOnChange(env => {
    const child = Object.assign(new EventEmitter(), { kill: () => true }) as unknown as ChildProcess;
    const exit = (code: number) => { child.emit("exit", code, null); };
    const first = ++runs === 1;
    queueMicrotask(() => { if (first) during(change, exit, env.TARVE_DEV_FAILURE!); else exit(0); });
    return child;
  }, changed => {
    change = changed;
    return () => {};
  }, new EventEmitter());
  return { runs, code };
}

test("tarve dev on macOS: a stop signal ends tarve dev though the app's cleanup throws or a change was restarting it", async () => {
  expect(await firstRun((_change, exit, failure) => {
    process.emit("SIGINT");
    writeFileSync(failure, "");
    exit(1);
  })).toEqual({ runs: 1, code: 1 });
  expect(await firstRun((change, exit) => {
    change();
    process.emit("SIGINT");
    exit(130);
  })).toEqual({ runs: 1, code: 130 });
});

test("tarve dev on macOS: a change restarts an app that stayed open through a stop signal", async () => {
  expect(await firstRun((change, exit) => {
    process.emit("SIGINT");
    change();
    exit(143);
  })).toEqual({ runs: 2, code: 0 });
});
