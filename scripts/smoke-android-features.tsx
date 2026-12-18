// Android on-device smoke for async plugin symbols, threadsafe callbacks, keyboard focus, the phone
// services (safe area, system bars, orientation, haptics, photo picker), App Links, share targets,
// and WebSocket and fs.watch on QuickJS. Built from scripts/android-features/app.tsx (whose
// package.json declares the App Link, share targets, adaptive icon and splash) with
//   bun packages/core/cli.ts build scripts/android-features/app.tsx --target android-arm64 --name FeatureSmoke --app-id dev.tarve.featuresmoke --outfile dist/FeatureSmoke.apk
// (android-x64 for an emulator) and run `bun scripts/android-features-smoke.ts`, which installs it,
// launches it through its App Link, answers its markers and reads `adb logcat -s tarve`:
// - "tarve-features-ime <phase>": the script reads whether the soft keyboard is shown
//   (`dumpsys input_method` mInputShown) while the app holds that state for a few seconds;
// - "tarve-features-key-escape": the script sends a real Escape key (`input keyevent 111`);
// - "tarve-features-host <action>": the script sends an intent or works a system UI (below).
// The app logs one "tarve-features <json>" line, each check `true` or an error string. Then the
// script kills its process twice in the background: with the photo picker open (the process the
// app reopens in, whose activity hears the picker's answer, must not crash), and before an App
// Link restores it (the link must come as the launch's, replayed to a late listener); the restored app logs "tarve-features-restart
// <json>" and closes. The launch link's `api` query is the device's API level: before Android 11
// the window is laid out inside the bars, so the checks read its size instead of the insets.
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, statSync, watch, writeFileSync } from "node:fs";
import { watch as watchChanges } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { Column, Input, Modal, Pressable, Surface, Text, Window, createApp, openPluginLibrary, threadsafeCallback, viewport, type SharedContent, type Viewport } from "@tarve/core";

const libc = "libc.so";
/** The App Link the script launches the app with and sends while it runs (scripts/android-features/package.json). */
const LINK = "https://links.tarve-smoke.example.com/items";
/** The script's WebSocket echo server, reached through `adb reverse`. */
const ECHO = "ws://127.0.0.1:47811/echo";
const fieldEvents: string[] = [];
const surfaceKeys: string[] = [];
let modalOpen = false;
let plainClicks = 0;
/** The viewport as the last render read it: renders again on every size or safe area change. */
let seen: Viewport | undefined;
const app = createApp(() => (seen = viewport(),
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
async function until(what: string, condition: () => boolean | Promise<boolean>, ms = 10_000): Promise<void> {
  const deadline = Date.now() + ms;
  while (!await condition()) {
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
/** Asks the host script for an intent or a tap in a system UI. */
const host = (action: string) => console.log(`tarve-features-host ${action}`);
/** FNV-1a: the script compares it with the file it pushed. */
const fnv = (bytes: Uint8Array) => [...bytes].reduce((hash, byte) => Math.imul(hash ^ byte, 0x01000193) >>> 0, 0x811c9dc5).toString(16);
const mainY = async () => (await app.inspect()).nodes.find(node => node.id === "main")?.y ?? NaN;
const view = () => {
  if (!seen) throw new Error("no render read the viewport");
  return seen;
};

const opened: { url: string; initial: boolean }[] = [];
const shared: { content: SharedContent; initial: boolean }[] = [];
app.onOpenUrl((url, event) => { opened.push({ url, initial: event.initial }); });
app.onShareReceived((content, event) => { shared.push({ content, initial: event.initial }); });

/** Which run this is: the first, or one the script restarted by killing the process. */
const PHASE = join(homedir(), "smoke-phase");
/** A private file a share must not hand over (`share-private`). */
const SECRET = join(homedir(), "smoke-secret");
const phase = existsSync(PHASE) ? readFileSync(PHASE, "utf8") : "main";

await app.ready;

if (phase !== "main") {
  const restart: Record<string, unknown> = { phase };
  if (phase === "picker-death") {
    // Restarted after a kill while the picker was open: the picker's answer had nobody to reach.
    writeFileSync(PHASE, "restart-link");
    restart.ok = true;
    console.log(`tarve-features-phase ${JSON.stringify(restart)}`);
    host("home-kill-link");
  } else {
    // Restored by an App Link after a kill in the background: the link is the launch's.
    await until("the restoring App Link", () => opened.some(open => open.url === `${LINK}/restart`), 30_000).catch(() => {});
    const first = opened.find(open => open.url === `${LINK}/restart`);
    const late: boolean[] = [];
    app.onOpenUrl((url, event) => { if (url === `${LINK}/restart`) late.push(event.initial); });
    await until("the replay to a late listener", () => late.length > 0, 5000).catch(() => {});
    Object.assign(restart, { opened, late, ok: first?.initial === true && late[0] === true });
    console.log(`tarve-features-restart ${JSON.stringify(restart)}`);
    await sleep(500);
    app.close();
  }
  await new Promise(() => {});
}

let api = 0;
// The script launched the app through its App Link; it sends another while the app runs.
await check("appLinkLaunch", async () => {
  await until("the launch's App Link", () => opened.some(open => open.url.startsWith(`${LINK}/launch`)));
  const launch = opened.find(open => open.url.startsWith(`${LINK}/launch`))!;
  api = Number(new URL(launch.url).searchParams.get("api"));
  return launch.initial === true && api >= 26 || JSON.stringify(opened);
});
/** Before Android 11 the window is laid out inside the bars and the keyboard: no insets come. */
const insets = () => api >= 30;
let fullHeight = 0;
/** Before Android 11, where the UI starts inside the bars (the window extends under the status bar). */
let insideY = 0;
/** Where the UI starts with the bars shown. */
const insideTop = () => insets() ? view().safeArea.top : insideY;
await check("appLinkRunning", async () => {
  host("applink");
  await until("the App Link sent while running", () => opened.some(open => open.url === `${LINK}/42?tab=2`), 20_000);
  details.opened = [...opened];
  return opened.find(open => open.url === `${LINK}/42?tab=2`)?.initial === false || JSON.stringify(opened);
});

// The layout keeps inside what covers the window; JS reads it from viewport().
await check("safeArea", async () => {
  if (!insets()) {
    await until("a render", () => seen !== undefined);
    fullHeight = view().height;
    insideY = await mainY();
    details.safeArea = { safeArea: view().safeArea, height: fullHeight, mainY: insideY };
    return Object.values(view().safeArea).every(edge => edge === 0) || JSON.stringify(details.safeArea);
  }
  await until("the system bar insets", () => view().insets.systemBars.top > 0 && view().insets.systemBars.bottom > 0);
  const { safeArea, insets: covered } = view();
  const y = await mainY();
  details.safeArea = { safeArea, insets: covered, mainY: y };
  return safeArea.top >= Math.max(covered.systemBars.top, covered.displayCutout.top) && safeArea.bottom >= covered.systemBars.bottom
    && Math.abs(y - safeArea.top) < 1 || JSON.stringify(details.safeArea);
});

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
await check("keyboardInset", async () => {
  if (!insets()) {
    await until("the window above the keyboard", () => view().height < fullHeight);
    return true;
  }
  const came = await until("the keyboard inset", () => view().insets.keyboard.bottom > 0).then(() => true, () => false);
  const { safeArea, insets: covered } = view();
  if (!came) return `no keyboard inset came: ${JSON.stringify({ safeArea, insets: covered, focused: await focused() })}`;
  details.keyboardInset = covered.keyboard;
  return safeArea.bottom >= covered.keyboard.bottom || JSON.stringify({ safeArea, keyboard: covered.keyboard });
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
await check("keyboardInsetGone", async () => {
  if (!insets()) await until("the window back to its height", () => view().height === fullHeight);
  else await until("the keyboard inset to clear", () => view().insets.keyboard.bottom === 0);
  return true;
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

// System bars: hidden (immersive sticky) and back, their icons, and the UI laid out under them.
const barsHidden = () => insets() ? view().insets.systemBars.top === 0 && view().insets.systemBars.bottom === 0 : view().height > fullHeight;
const barsShown = () => insets() ? view().insets.systemBars.top > 0 && view().insets.systemBars.bottom > 0 : view().height === fullHeight;
await check("systemBarsHide", async () => {
  const result = await app.setSystemBars({ statusBar: false, navigationBar: false, behavior: "immersiveSticky" });
  if (!result.supported || result.error) return JSON.stringify(result);
  // Nothing covers the top any more but a display cutout.
  await until("the UI at the top", async () => Math.abs(await mainY() - view().safeArea.top) < 1);
  return true;
});
await check("systemBarsShow", async () => {
  const result = await app.setSystemBars({ statusBar: true, navigationBar: true, behavior: "default" });
  if (!result.supported || result.error) return JSON.stringify(result);
  await until("the bars to come back", barsShown);
  await until("the UI inside them again", async () => Math.abs(await mainY() - insideTop()) < 1);
  return true;
});
// Hidden with the default behavior, a tap reaches the app and leaves the bars hidden.
await check("systemBarsTapThrough", async () => {
  const result = await app.setSystemBars({ statusBar: false, navigationBar: false });
  if (!result.supported || result.error) return JSON.stringify(result);
  await until("the bars to hide", barsHidden);
  // The tap is placed from the layout with the bars gone: the UI at the top.
  await until("the UI at the top", async () => Math.abs(await mainY() - view().safeArea.top) < 1);
  await sleep(500);
  const node = (await app.inspect()).nodes.find(candidate => candidate.id === "plain")!;
  const clicks = plainClicks;
  let hidden = false;
  try {
    host(`tap ${node.x + node.width / 2},${node.y + node.height / 2}`);
    await until("the tap on the plain button", () => plainClicks > clicks, 15_000);
    // The bars would come back at once on the touch.
    await sleep(1000);
    hidden = barsHidden();
  } finally {
    const shown = await app.setSystemBars({ statusBar: true, navigationBar: true });
    const back = await until("the bars to come back", barsShown).then(() => true, () => false);
    if (!back) throw new Error(`the bars never came back: ${JSON.stringify({ shown, insets: view().insets, height: view().height, fullHeight, hidden, tapped: plainClicks > clicks })}`);
  }
  return hidden || JSON.stringify({ insets: view().insets, height: view().height, fullHeight });
}, 45_000);
// The script reads the icons from the screen and dumpsys: they must stand out from the bar behind them.
await check("systemBarIcons", async () => {
  /** Holds the icons until the script, having read them, opens `${LINK}/read/bar-icons-<icons>`. */
  const read = async (icons: string) => {
    await sleep(1000);
    host(`bar-icons ${icons}`);
    await until(`the script to read the ${icons} icons`, () => opened.some(open => open.url === `${LINK}/read/bar-icons-${icons}`), 20_000);
  };
  const light = await app.setSystemBars({ icons: "light" });
  await read("light");
  const dark = await app.setSystemBars({ icons: "dark" });
  await read("dark");
  const auto = await app.setSystemBars({ icons: "auto" });
  await read("auto");
  const wrong = await app.setSystemBars({ icons: "pink" as never }).then(result => result.error ?? "no error", (error: Error) => error.message);
  details.systemBarIcons = { light, dark, auto, wrong };
  return [light, dark, auto].every(result => result.supported && !result.error) && wrong !== "no error" || JSON.stringify(details.systemBarIcons);
});
await check("edgeToEdge", async () => {
  const inside = await mainY();
  const on = await app.setSystemBars({ edgeToEdge: true });
  if (!insets()) return on.supported && /Android 11/.test(on.error ?? "") || JSON.stringify(on);
  if (!on.supported || on.error) return JSON.stringify(on);
  await until("the UI under the bars", async () => await mainY() === 0);
  const top = view().safeArea.top;
  const off = await app.setSystemBars({ edgeToEdge: false });
  await until("the UI inside the bars again", async () => Math.abs(await mainY() - inside) < 1);
  details.edgeToEdge = { inside, top, off };
  return inside > 0 && top > 0 && !off.error || JSON.stringify(details.edgeToEdge);
});

// Orientation: locked one way, then the other, then free again.
await check("orientationLock", async () => {
  const landscape = await app.lockOrientation("landscape");
  if (!landscape.supported || landscape.error) return JSON.stringify(landscape);
  await until("landscape", () => view().width > view().height && view().orientation === "landscape", 15_000);
  const portrait = await app.lockOrientation("portrait");
  await until("portrait", () => view().height > view().width && view().orientation === "portrait", 15_000);
  const unlocked = await app.unlockOrientation();
  details.orientation = { landscape, portrait, unlocked };
  return !portrait.error && unlocked.supported && !unlocked.error || JSON.stringify(details.orientation);
});

// Haptics: the script reads the vibration from `dumpsys vibrator_manager`.
await check("haptics", async () => {
  const vibrated = await app.vibrate([80, 60, 80]);
  const feedback = await app.hapticFeedback("confirm");
  const unknown = await app.hapticFeedback("buzz" as never).then(result => result.error ?? "no error", (error: Error) => error.message);
  details.haptics = { vibrated, feedback, unknown };
  host("vibrated");
  await sleep(1500);
  // The script holds the answer against the device: it vibrated, or the device has no vibrator.
  const answered = vibrated.supported ? !vibrated.error : vibrated.error === "this device has no vibrator";
  return answered && feedback.supported && !feedback.error && unknown !== "no error" || JSON.stringify(details.haptics);
});

// Share targets: text and an image from intents the script sends, two images from this app's own share sheet.
await check("shareReceivedText", async () => {
  host("share-text");
  await until("the shared text", () => shared.some(share => share.content.text === "https://tarve.dev/shared"), 20_000);
  const share = shared.find(share => share.content.text === "https://tarve.dev/shared")!;
  return share.content.subject === "Smoke subject" && share.content.mimeType === "text/plain" && !share.initial && share.content.files.length === 0
    || JSON.stringify(share);
});
await check("shareReceivedImage", async () => {
  host("share-image");
  await until("the shared image", () => shared.some(share => share.content.mimeType === "image/png" && share.content.files.length === 1), 20_000);
  const share = shared.find(share => share.content.mimeType === "image/png" && share.content.files.length === 1)!;
  const bytes = readFileSync(share.content.files[0]!) as Uint8Array;
  details.sharedImage = { file: share.content.files[0], size: bytes.length, fnv: fnv(bytes) };
  return bytes[0] === 0x89 && bytes[1] === 0x50 && !share.initial || JSON.stringify(details.sharedImage);
});
// A share of a type the app declared no target for, sent straight to its activity, and a file://
// stream naming the app's own private file: neither reaches it (the second's text does).
await check("shareRefused", async () => {
  writeFileSync(SECRET, "private");
  host("share-undeclared");
  host("share-private");
  await until("the share naming a private file", () => shared.some(share => share.content.text === "private-probe"), 20_000);
  const probe = shared.find(share => share.content.text === "private-probe")!;
  const undeclared = shared.filter(share => share.content.text === "undeclared-probe").length;
  details.shareRefused = { files: probe.content.files, undeclared };
  return probe.content.files.length === 0 && undeclared === 0 || JSON.stringify(details.shareRefused);
});
await check("shareReceivedMultiple", async () => {
  const directory = mkdtempSync(join(tmpdir(), "share-"));
  const files = [1, 2].map(index => {
    const path = join(directory, `shared-${index}.png`);
    writeFileSync(path, new Uint8Array([0x89, 0x50, 0x4e, 0x47, index]));
    return path;
  });
  const result = await app.share({ files, title: "Feature smoke self share" });
  if (!result.supported || result.error) return JSON.stringify(result);
  host("share-self");
  await until("the share sent through the share sheet", () => shared.some(share => share.content.files.length === 2), 45_000);
  const share = shared.find(share => share.content.files.length === 2)!;
  const contents = share.content.files.map(path => [...readFileSync(path) as Uint8Array].join(","));
  details.sharedMultiple = { mimeType: share.content.mimeType, contents };
  return share.content.mimeType === "image/png" && contents[0] === "137,80,78,71,1" && contents[1] === "137,80,78,71,2" || JSON.stringify(details.sharedMultiple);
}, 60_000);

// The photo picker: the script taps the image it pushed, then dismisses a second picker. The
// picked image is read a few seconds after the picker closed: the grant lasts while the app runs.
await check("pickMedia", async () => {
  host("picker");
  const picked = await app.pickMedia({ media: "image" });
  if (!picked.supported || picked.error || picked.uris.length !== 1) return JSON.stringify(picked);
  await sleep(3000);
  const uri = picked.uris[0]!;
  const bytes = readFileSync(uri) as Uint8Array;
  const size = statSync(uri).size;
  const read = await app.readContent(uri);
  const content = { uri, size, fnv: fnv(bytes) };
  details.picked = content;
  return uri.startsWith("content://") && size === bytes.length && read.supported && !read.error && read.data !== undefined && fnv(read.data) === fnv(bytes)
    || JSON.stringify({ ...content, read: { ...read, data: read.data?.length } });
}, 60_000);
await check("pickMediaCancel", async () => {
  host("picker-cancel");
  const picked = await app.pickMedia({ media: "image", multiple: true, max: 3 });
  return picked.supported && !picked.error && picked.uris.length === 0 || JSON.stringify(picked);
}, 60_000);

// fs.watch and fs.promises.watch over inotify, reported as Node reports them on Linux.
await check("fsWatch", async () => {
  const directory = mkdtempSync(join(tmpdir(), "watch-"));
  mkdirSync(join(directory, "sub"));
  const events: string[] = [];
  const watcher = watch(directory, { recursive: true }, (type, name) => { events.push(`${type}:${name}`); });
  writeFileSync(join(directory, "a.txt"), "one");
  appendFileSync(join(directory, "a.txt"), "two");
  writeFileSync(join(directory, "sub", "b.txt"), "x");
  renameSync(join(directory, "a.txt"), join(directory, "c.txt"));
  const expected = ["rename:a.txt", "change:a.txt", "rename:sub/b.txt", "rename:c.txt"];
  await until("the watcher's events", () => expected.every(event => events.includes(event)));
  let closed = false;
  watcher.on("close", () => { closed = true; });
  watcher.close();
  await until("the close event", () => closed);
  const count = events.length;
  writeFileSync(join(directory, "late.txt"), "late");
  await sleep(300);
  const controller = new AbortController();
  const iterated: string[] = [];
  const iterating = (async () => {
    try {
      for await (const event of watchChanges(directory, { signal: controller.signal })) {
        iterated.push(`${event.eventType}:${event.filename}`);
        if (event.filename === "e.txt") controller.abort();
      }
    } catch (error) {
      iterated.push(`${(error as Error).name}`);
    }
  })();
  await sleep(50);
  writeFileSync(join(directory, "e.txt"), "e");
  await iterating;
  details.fsWatch = { events, iterated };
  return events.length === count && iterated[0] === "rename:e.txt" && iterated.at(-1) === "AbortError" || JSON.stringify(details.fsWatch);
});

// WebSocket against the script's echo server.
await check("webSocket", async () => {
  const socket = new WebSocket(ECHO, ["tarve-echo"]);
  socket.binaryType = "arraybuffer";
  const messages: string[] = [];
  socket.onmessage = event => { messages.push(typeof event.data === "string" ? event.data : [...new Uint8Array(event.data as ArrayBuffer)].join(",")); };
  const states = [socket.readyState];
  await new Promise<void>((resolve, reject) => {
    socket.onopen = () => resolve();
    socket.onerror = () => reject(new Error("error before open"));
  });
  states.push(socket.readyState);
  socket.send("hello");
  socket.send(new Uint8Array([1, 2, 3]));
  await until("the echoes", () => messages.length === 2);
  // The server closes on this one: its code and reason come back.
  socket.send("close-me");
  const closed = await new Promise<{ code: number; reason: string; wasClean: boolean }>(resolve => {
    socket.onclose = event => resolve({ code: event.code, reason: event.reason, wasClean: event.wasClean });
  });
  states.push(socket.readyState);
  const client = new WebSocket(ECHO);
  await new Promise(resolve => { client.onopen = resolve; });
  client.close(4000, "done");
  const closing = client.readyState;
  const clientClosed = await new Promise<{ code: number; wasClean: boolean }>(resolve => {
    client.onclose = event => resolve({ code: event.code, wasClean: event.wasClean });
  });
  const refused = new WebSocket("ws://127.0.0.1:1/");
  const failure: string[] = [];
  await new Promise<void>(resolve => {
    refused.onerror = () => { failure.push("error"); };
    refused.onclose = event => { failure.push(`close:${event.code}:${event.wasClean}`); resolve(); };
  });
  details.webSocket = { messages, states, protocol: socket.protocol, closed, closing, clientClosed, failure };
  return JSON.stringify({ messages, states, protocol: socket.protocol, closed, closing, clean: clientClosed.wasClean, failure }) === JSON.stringify({
    messages: ["hello", "1,2,3"], states: [0, 1, 3], protocol: "tarve-echo", closed: { code: 4001, reason: "bye", wasClean: true },
    closing: 2, clean: true, failure: ["error", "close:1006:false"],
  }) || JSON.stringify(details.webSocket);
});

details.plainClicks = plainClicks;
console.log(`tarve-features-details ${JSON.stringify(details)}`);
const ok = Object.entries(results).every(([key, value]) => key === "platform" ? value === "android" : key === "arch" || value === true);
console.log(`tarve-features ${JSON.stringify({ ok, ...results })}`);
// The script kills the process while this picker is open: it never answers.
writeFileSync(PHASE, "picker-death");
host("picker-death");
await app.pickMedia({ media: "image" });
