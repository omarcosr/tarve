import { expect, test } from "bun:test";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { collectInBackground } from "./gc-pacer";

const pacer = JSON.stringify(pathToFileURL(join(import.meta.dir, "gc-pacer.ts")).href);
/** Runs `source` in a fresh Bun with `env` added and returns what it printed. */
async function run(source: string, env: Record<string, string>): Promise<string> {
  const base = { ...process.env };
  delete base.BUN_GC_TIMER_DISABLE;
  const child = Bun.spawn([process.execPath, "-e", source], { env: { ...base, ...env }, stdout: "pipe" });
  return (await new Response(child.stdout).text()).trim();
}

// Asks whether a collection was requested, not whether garbage went: about one Bun process in a
// hundred leaves it after an asynchronous collection, its own timer's included.
test("with Bun's idle GC timer off, collections are requested as long as updates keep coming less than a second apart", async () => {
  const printed = await run(`
    let requests = 0;
    Bun.gc = () => { requests++; };
    const { noteUpdate } = await import(${pacer});
    const started = performance.now();
    while (requests < 2 && performance.now() - started < 4000) { noteUpdate(); await Bun.sleep(200); }
    console.log(requests);`, { BUN_GC_TIMER_DISABLE: "1" });
  expect(printed).toBe("2");
});

test("only a value that turns Bun's idle GC timer off makes updates schedule collections", async () => {
  const source = `
    const { noteUpdate } = await import(${pacer});
    let timers = 0;
    globalThis.setTimeout = () => { timers++; return {}; };
    noteUpdate();
    console.log(timers);`;
  const schedules = async (env: Record<string, string>) => await run(source, env) === "1";
  const values = ["", "0", "false", "No", "OFF", "1", "true", "yes", "disabled"];
  const scheduling = await Promise.all(values.map(value => schedules({ BUN_GC_TIMER_DISABLE: value })));
  expect(values.filter((_, index) => scheduling[index])).toEqual(["1", "true", "yes", "disabled"]);
  expect(await schedules({})).toBe(false);
});

test("a pending collection does not keep the process alive", async () => {
  const printed = await run(`
    let collected = false;
    Bun.gc = () => { collected = true; };
    const { noteUpdate } = await import(${pacer});
    noteUpdate();
    process.on("exit", () => console.log(collected));`, { BUN_GC_TIMER_DISABLE: "1" });
  expect(printed).toBe("false");
});


test("windows hidden together share one collection, then release once", async () => {
  let released = 0;
  collectInBackground(() => { released++; });
  collectInBackground(() => { released++; });
  expect(released).toBe(0);
  await new Promise(resolve => setTimeout(resolve, 5));
  expect(released).toBe(1);
  collectInBackground(() => { released++; });
  await new Promise(resolve => setTimeout(resolve, 5));
  expect(released).toBe(2);
});
