// Android on-device smoke for async plugin symbols, threadsafe callbacks and keyboard focus. Build with
//   bun packages/core/cli.ts build scripts/smoke-android-features.tsx --target android-arm64 --name FeatureSmoke --app-id dev.tarve.featuresmoke --outfile dist/FeatureSmoke.apk
// (android-x64 for an emulator) and run `bun scripts/android-features-smoke.ts`, which installs and
// launches it, answers its markers and reads `adb logcat -s tarve`:
// - "tarve-features-ime <phase>": the script reads whether the soft keyboard is shown
//   (`dumpsys input_method` mInputShown) while the app holds that state for a few seconds;
// - "tarve-features-key-escape": the script sends a real Escape key (`input keyevent 111`).
// The app logs one "tarve-features <json>" line, each check `true` or an error string, and closes.
import { Column, Input, Modal, Pressable, Surface, Text, Window, createApp, openPluginLibrary, threadsafeCallback } from "@tarve/core";

const libc = "libc.so";
const fieldEvents: string[] = [];
const surfaceKeys: string[] = [];
let modalOpen = false;
let plainClicks = 0;
const app = createApp(() => (
  <Window title="Feature smoke">
    <Column id="main" style={{ padding: 16, gap: 12 }}>
      <Text id="title">Tarve feature smoke</Text>
      <Input id="field" placeholder="Type"
        onFocus={() => fieldEvents.push("focus")} onBlur={() => fieldEvents.push("blur")}
        onEscape={() => fieldEvents.push("escape")} onKeyDown={key => fieldEvents.push(`key:${key}`)} />
      <Pressable id="plain" focusable={false} onClick={() => { plainClicks++; }} style={{ height: 48, background: "#16a34a" }} />
      <Surface id="pane" focusable onFocus={() => surfaceKeys.push("focus")} onKeyDown={key => surfaceKeys.push(key)}
        style={{ height: 80, background: "#111827" }} />
      <Modal id="dlg" open={modalOpen} title="Dialog" onOpenChange={open => { modalOpen = open; app.update(); }}>
        <Input id="dlg-a" placeholder="First" />
        <Input id="dlg-b" placeholder="Second" />
      </Modal>
    </Column>
  </Window>
), { debug: true });

const results: Record<string, unknown> = { platform: process.platform, arch: process.arch };
const details: Record<string, unknown> = {};
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
async function until(what: string, condition: () => boolean, ms = 10_000): Promise<void> {
  const deadline = Date.now() + ms;
  while (!condition()) {
    if (Date.now() > deadline) throw new Error(`timed out after ${ms} ms waiting for ${what}`);
    await sleep(25);
  }
}
async function check(name: string, run: () => unknown | Promise<unknown>, ms = 30_000): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const timeout = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`timed out after ${ms} ms`)), ms); });
    const value = await Promise.race([Promise.resolve().then(run), timeout]);
    results[name] = value === true ? true : `FAILED ${typeof value === "string" ? value : JSON.stringify(value)}`;
  } catch (error) {
    results[name] = `ERROR ${(error as Error)?.message ?? error}`;
  } finally {
    clearTimeout(timer);
  }
}
const focused = async () => (await app.inspect()).focused ?? null;
async function press(id: string, dx = 0.5, dy = 0.5): Promise<void> {
  const node = (await app.inspect()).nodes.find(candidate => candidate.id === id);
  if (!node) throw new Error(`no node #${id}`);
  app.debug({ type: "input", action: "move", x: node.x + node.width * dx, y: node.y + node.height * dy });
  app.debug({ type: "input", action: "down" });
  app.debug({ type: "input", action: "up" });
}
/** Logs a soft-keyboard phase for the host script and holds the state while it reads it. */
async function imePhase(phase: string): Promise<void> {
  console.log(`tarve-features-ime ${phase}`);
  await sleep(3000);
}
const text = (value: string) => new TextEncoder().encode(`${value}\0`);

await app.ready;

// Async plugin symbols (one native worker per library, results posted back to the QuickJS loop).
const lib = openPluginLibrary(libc, {
  usleep: { args: ["u32"], returns: "i32", async: true },
  strlen: { args: ["buffer"], returns: "u64", async: true },
  memset: { args: ["buffer", "i32", "u64"], returns: "ptr", async: true },
  llabs: { args: ["i64"], returns: "i64", async: true },
  abs: { args: ["i32"], returns: "i32" },
});
await check("asyncOffThread", async () => {
  let ticks = 0;
  const timer = setInterval(() => ticks++, 10);
  const started = performance.now();
  const sleeping = lib.symbols.usleep(500_000);
  const returned = performance.now() - started;
  // The UI thread answers while the call sleeps on its worker.
  await app.inspect();
  const inspected = performance.now() - started;
  await sleeping;
  const total = performance.now() - started;
  clearInterval(timer);
  details.asyncOffThread = { returned, inspected, total, ticks };
  return returned < 50 && inspected < 450 && total >= 450 && ticks >= 10 || JSON.stringify(details.asyncOffThread);
});
await check("asyncOrderAndValues", async () => {
  const order: string[] = [];
  const bytes = new Uint8Array(6);
  const calls = [
    lib.symbols.usleep(200_000).then(() => order.push("sleep")),
    lib.symbols.memset(bytes.subarray(1), 0x2a, 4n).then(value => { order.push("memset"); return typeof value; }),
    lib.symbols.llabs(-(2n ** 40n) - 7n).then(value => { order.push("llabs"); return value; }),
    ...["a", "tarve", "async"].map(value => lib.symbols.strlen(text(value)).then(length => { order.push(`strlen:${value}`); return length; })),
  ];
  const [, memsetType, abs64, ...lengths] = await Promise.all(calls);
  const seen = { order, memsetType, abs64: String(abs64), lengths: lengths.map(String), bytes: [...bytes], sync: lib.symbols.abs(-3) };
  details.asyncOrderAndValues = seen;
  return JSON.stringify(seen) === JSON.stringify({
    order: ["sleep", "memset", "llabs", "strlen:a", "strlen:tarve", "strlen:async"],
    memsetType: "bigint", abs64: String(2n ** 40n + 7n), lengths: ["1", "5", "5"], bytes: [0, 42, 42, 42, 42, 0], sync: 3,
  }) || JSON.stringify(seen);
});
await check("asyncWakesIdleLoop", async () => {
  // No timer runs while this waits: only the posted result can wake the host loop.
  const started = performance.now();
  await lib.symbols.usleep(100_000);
  const elapsed = performance.now() - started;
  details.asyncWakesIdleLoop = elapsed;
  return elapsed < 600 || `took ${elapsed} ms`;
});
await check("asyncErrorsReject", async () => {
  const buffer = new ArrayBuffer(8);
  const bytes = new Uint8Array(buffer);
  buffer.transfer();
  const detached = await lib.symbols.memset(bytes, 1, 8n).then(() => "resolved", (error: Error) => `${error.name}: ${error.message}`);
  const notBuffer = await lib.symbols.strlen(42 as never).then(() => "resolved", (error: Error) => error.message);
  let missing = "opened";
  try { openPluginLibrary(libc, { no_such_symbol_here: { args: [], async: true } }); } catch (error) { missing = (error as Error).message; }
  details.asyncErrorsReject = { detached, notBuffer, missing };
  return detached.startsWith("TypeError") && notBuffer !== "resolved" && missing !== "opened" || JSON.stringify(details.asyncErrorsReject);
});
await check("asyncClose", async () => {
  // close() lets the call in flight finish, then unloads; later calls reject.
  const sleeping = lib.symbols.usleep(200_000).then(() => "finished", (error: Error) => error.message);
  lib.close();
  const inFlight = await sleeping;
  const after = await lib.symbols.strlen(text("x")).then(() => "resolved", (error: Error) => error.message);
  details.asyncClose = { inFlight, after };
  return inFlight === "finished" && /closed/.test(after) || JSON.stringify(details.asyncClose);
});

// Threadsafe callbacks from system threads wake the QuickJS host loop.
await check("threadsafeFromThreads", async () => {
  const pthread = openPluginLibrary(libc, {
    pthread_create: { args: ["buffer", "ptr", "ptr", "ptr"], returns: "i32" },
    pthread_detach: { args: ["u64"], returns: "i32" },
  });
  const seen: bigint[] = [];
  let done!: () => void;
  const all = new Promise<void>(resolve => { done = resolve; });
  const callback = threadsafeCallback((value) => { seen.push(value as bigint); if (seen.length === 3) done(); }, { args: ["u64"] });
  const started = performance.now();
  for (const value of [1n, 2n, 3n]) {
    const thread = new Uint8Array(8);
    if (pthread.symbols.pthread_create(thread, 0n, callback.pointer, value) !== 0) throw new Error("pthread_create failed");
    pthread.symbols.pthread_detach(new DataView(thread.buffer).getBigUint64(0, true));
  }
  // No polling timer: the callbacks themselves must wake the loop.
  await all;
  const elapsed = performance.now() - started;
  callback.close();
  pthread.close();
  details.threadsafeFromThreads = { values: seen.map(String).sort(), elapsed };
  return seen.length === 3 && elapsed < 1000 || JSON.stringify(details.threadsafeFromThreads);
});

// Focus: the soft keyboard follows a focused text field.
await check("fieldFocusOnPress", async () => {
  await press("field");
  await until("the field to take focus", () => fieldEvents.includes("focus"));
  await imePhase("field-focused");
  return await focused() === "field" || `focused ${await focused()}`;
});
await check("inputKeyCallbacks", async () => {
  app.debug({ type: "input", action: "key", text: "ArrowLeft" });
  console.log("tarve-features-key-escape");
  await until("onEscape from a real Escape key", () => fieldEvents.includes("escape"), 15_000);
  details.fieldEvents = [...fieldEvents];
  return fieldEvents.includes("key:ArrowLeft") && await focused() === "field" || JSON.stringify({ fieldEvents, focused: await focused() });
});
await check("pressPlainReleasesField", async () => {
  await press("plain");
  await until("the plain press", () => plainClicks === 1);
  await imePhase("pressed-plain");
  return await focused() === null && fieldEvents.at(-1) === "blur" || JSON.stringify({ focused: await focused(), fieldEvents });
});
await check("appBlur", async () => {
  app.focus("field");
  await sleep(400);
  const before = await focused();
  app.blur();
  await sleep(300);
  await imePhase("blurred");
  return before === "field" && await focused() === null || JSON.stringify({ before, after: await focused() });
});
await check("focusableSurface", async () => {
  await press("field");
  await until("the field", () => fieldEvents.filter(event => event === "focus").length >= 3);
  await press("pane");
  await sleep(300);
  app.debug({ type: "input", action: "key", text: "ArrowUp" });
  await until("the surface key", () => surfaceKeys.includes("ArrowUp"));
  await imePhase("surface");
  details.surfaceKeys = [...surfaceKeys];
  return await focused() === "pane" && surfaceKeys[0] === "focus" || JSON.stringify({ focused: await focused(), surfaceKeys });
});
await check("modalPanelPress", async () => {
  modalOpen = true;
  app.update();
  await sleep(500);
  // Opening focuses its first control (the close button): no keyboard.
  await imePhase("modal-open");
  const first = await focused();
  await press("dlg-b");
  await sleep(300);
  await imePhase("modal-field");
  const onField = await focused();
  // The panel's bottom edge: plain dialog content.
  await press("dlg-content", 0.5, 0.97);
  await sleep(200);
  app.update();
  await sleep(300);
  await imePhase("modal-panel");
  const after = await focused();
  details.modal = { first, onField, after };
  modalOpen = false;
  app.update();
  return onField === "dlg-b" && after === null || JSON.stringify(details.modal);
});

details.plainClicks = plainClicks;
console.log(`tarve-features-details ${JSON.stringify(details)}`);
const ok = Object.entries(results).every(([key, value]) => key === "platform" ? value === "android" : key === "arch" || value === true);
console.log(`tarve-features ${JSON.stringify({ ok, ...results })}`);
await sleep(500);
app.close();
