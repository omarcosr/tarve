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

test("with Bun's idle GC timer off, garbage is collected while updates keep coming less than a second apart", async () => {
  const printed = await run(`
    const { noteUpdate } = await import(${pacer});
    let collected = false;
    const registry = new FinalizationRegistry(() => { collected = true; });
    (() => { for (let i = 0; i < 100; i++) registry.register({ i }, i); })();
    const started = performance.now();
    while (!collected && performance.now() - started < 4000) { noteUpdate(); await Bun.sleep(200); }
    console.log(collected);`, { BUN_GC_TIMER_DISABLE: "0" });
  // "0" turns Bun's timer off too (only its presence counts): Tarve collects then as well.
  expect(printed).toBe("true");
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
