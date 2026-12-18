import { expect, test } from "bun:test";
import { EventEmitter } from "node:events";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { runRelaunched } from "./supervise";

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
