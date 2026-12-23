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
test("with Bun's idle GC timer off, a collection is requested while updates keep coming less than a second apart", async () => {
  const printed = await run(`
    let collected = false;
    Bun.gc = () => { collected = true; };
    const { noteUpdate } = await import(${pacer});
    const started = performance.now();
    while (!collected && performance.now() - started < 4000) { noteUpdate(); await Bun.sleep(200); }
    console.log(collected);`, { BUN_GC_TIMER_DISABLE: "1" });
  expect(printed).toBe("true");
});

test("only a value that turns Bun's idle GC timer off makes updates schedule collections", async () => {
  const printed = await run(`
    const { setTimeout } = globalThis;
    let timers = 0;
    globalThis.setTimeout = (...args) => { timers++; return setTimeout(...args); };
    const scheduling = [];
    for (const value of [undefined, "", "0", "false", "No", "OFF", "1", "true", "yes", "disabled"]) {
      if (value === undefined) delete process.env.BUN_GC_TIMER_DISABLE;
      else process.env.BUN_GC_TIMER_DISABLE = value;
      const { noteUpdate } = await import(${pacer} + "?" + value);
      timers = 0;
      noteUpdate();
      if (timers) scheduling.push(value);
    }
    console.log(scheduling.join());`, {});
  expect(printed).toBe("1,true,yes,disabled");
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
