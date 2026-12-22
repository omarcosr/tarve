// The device services through the real native library with the fake provider
// (`TARVE_DEVICE=fake`, native/src/device/fake.rs): TS → protocol → native → event back,
// with deterministic answers instead of the share UI, a location source and Windows Hello.
// The same entry runs on Node and txiki in `smoke:runtime-parity device`.
import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "./bridge/runtime";

const root = resolve(import.meta.dirname, "../../..");
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
/** An app file on its own; on macOS through tarve run, which gives its window the main thread (src/main-thread.ts). */
const appCommand = (file: string) => process.platform === "darwin" ? [process.execPath, resolve(import.meta.dirname, "../cli.ts"), "run", file] : [process.execPath, file];

const entry = (core: string, missing: string) => `import { authenticate, createApp, getCurrentPosition, recognizeSpeech, share, watchPosition, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const app = createApp(() => jsx(Window, {}), { headless: true, renderer: "cpu" });
await app.ready;
const result: Record<string, unknown> = {};
const fixes = (count: number, highAccuracy: boolean) => new Promise<unknown[]>((done, fail) => {
  const answers: unknown[] = [];
  const timer = setTimeout(() => fail(new Error("watch: " + answers.length + " answers in 5 s")), 5000);
  const stop = watchPosition(answer => {
    answers.push(answer);
    if (answers.length === count) { clearTimeout(timer); stop(); setTimeout(() => done(answers), 300); }
  }, { highAccuracy });
});
// First a request that cannot open anything: a native without the fake provider stops here.
result.timeout = await getCurrentPosition({ timeoutMs: 0 });
if ((result.timeout as { error?: string }).error === "no fix within 0 ms") {
  result.share = await share({ title: "T", text: "x" });
  result.shareMissing = await share({ files: [${JSON.stringify(missing)}] });
  result.position = await getCurrentPosition({ highAccuracy: true, timeoutMs: 3000 });
  result.positionLow = await getCurrentPosition();
  result.watch = await fixes(3, true);
  result.cleared = await fixes(1, false);
  result.authenticate = await authenticate({ reason: "Unlock" });
  result.canceled = await authenticate({ reason: "Unlock [fake:canceled]" });
  result.unsupported = await authenticate({ reason: "[fake:unsupported]" });
  const heard: unknown[] = [];
  const session = recognizeSpeech({ language: "pt-BR", onReady: () => heard.push("ready"), onLevel: level => heard.push(level), onPartial: text => { heard.push(text); if (text === "comprar pão amanhã") session.stop(); }, onEnd: () => heard.push("end") });
  result.speech = await session.result;
  result.speechEvents = heard;
  const canceled = recognizeSpeech();
  canceled.cancel();
  result.speechCanceled = await canceled.result;
  const stopped = recognizeSpeech();
  stopped.stop();
  result.speechStopped = await stopped.result;
}
console.log("RESULT " + JSON.stringify(result));
app.close();
await app.closed;
process.exit(0);
`;

const fix = (index: number, accuracy: number) => ({
  latitude: [-23.5505, -23.5506, -23.5507][index], longitude: [-46.6333, -46.6332, -46.6331][index],
  accuracy, altitude: index === 2 ? 761 : 760, altitudeAccuracy: 4,
  heading: index === 0 ? null : 45, speed: index === 0 ? null : 1.5, timestamp: 1_700_000_000_000 + index * 1000,
});

test.skipIf(!hasNative)("TARVE_DEVICE=fake answers every device request deterministically through the native library", async () => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "device-fake-"));
  try {
    const missing = join(directory, "missing.txt");
    const file = join(directory, "device-fake.ts");
    writeFileSync(file, entry(resolve(import.meta.dirname).replaceAll("\\", "/"), missing));
    const child = Bun.spawn(appCommand(file), {
      cwd: root, env: { ...process.env, TARVE_DEVICE: "fake" }, stdout: "pipe", stderr: "pipe",
    });
    const timer = setTimeout(() => child.kill(), 30_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    const result = JSON.parse(line!.slice(7));
    expect(result.timeout, "the native library predates the fake provider: run `bun run build:native`").toEqual({ supported: true, code: "timeout", error: "no fix within 0 ms" });
    expect(result).toEqual({
      timeout: { supported: true, code: "timeout", error: "no fix within 0 ms" },
      share: { supported: true },
      shareMissing: { supported: true, error: `cannot share ${missing}: no such file` },
      position: { supported: true, position: fix(0, 5) },
      positionLow: { supported: true, position: fix(0, 50) },
      watch: [0, 1, 2].map(index => ({ supported: true, position: fix(index, 5) })),
      // Stopped after the first fix: nothing follows `clear`.
      cleared: [{ supported: true, position: fix(0, 50) }],
      authenticate: { supported: true, success: true },
      canceled: { supported: true, success: false, code: "canceled", error: "fake authentication: canceled" },
      unsupported: { supported: false, success: false, code: "unsupported", error: "fake authentication: unsupported" },
      speech: { supported: true, text: "comprar pão amanhã" },
      speechEvents: ["ready", 0.5, "comprar", "comprar pão", "comprar pão amanhã", "end"],
      speechCanceled: { supported: true, code: "canceled" },
      // Stopped before the permission answer: the fake recogniser still answers what it heard.
      speechStopped: { supported: true, text: "comprar pão amanhã" },
    });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 60_000);

const storeEntry = (core: string) => `import { createApp, keepAlive, secureStore, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const app = createApp(() => jsx(Window, {}), { headless: true, renderer: "cpu" });
await app.ready;
const result: Record<string, unknown> = {};
const hold = keepAlive({ title: "T", text: "1 session open" });
result.keep = await hold.result;
result.keepUpdated = await hold.update({ text: "2 sessions open" });
await hold.release();
result.keepReleased = await hold.update({}).then(() => "updated", (error: Error) => error.message);
result.sealed = await secureStore.seal("vault.password", "hunter2");
result.has = secureStore.has("vault.password");
const opened = await secureStore.open("vault.password");
result.opened = { ...opened, data: opened.data && new TextDecoder().decode(opened.data) };
result.missing = await secureStore.open("nothing");
result.unsupported = await secureStore.seal("unsupported", new Uint8Array([1]));
// Every byte value, past the 64 KiB a poll buffer starts with: what comes back is what went in.
const binary = Uint8Array.from({ length: 70_001 }, (_, index) => (index * 31 + 7) & 255);
await secureStore.seal("vault.binary", binary);
const reopened = (await secureStore.open("vault.binary")).data;
result.binary = reopened?.length === binary.length && reopened.every((byte, index) => byte === binary[index]);
await secureStore.delete("vault.binary");
result.deleted = await secureStore.delete("vault.password");
result.hasAfterDelete = secureStore.has("vault.password");
result.badAlias = await secureStore.seal("../escape", "x").then(() => "sealed", (error: Error) => error.name);
console.log("RESULT " + JSON.stringify(result));
app.close();
await app.closed;
process.exit(0);
`;

const phoneEntry = (core: string) => `import { createApp, hapticFeedback, lockOrientation, pickMedia, readContent, setSystemBars, unlockOrientation, vibrate, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const app = createApp(() => jsx(Window, {}), { headless: true, renderer: "cpu" });
await app.ready;
const result: Record<string, unknown> = {};
result.vibrate = await vibrate([100, 50, 100]);
result.stop = await vibrate(0);
result.haptic = await hapticFeedback("confirm");
result.lock = await lockOrientation("portrait");
result.unlock = await unlockOrientation();
result.bars = await setSystemBars({ statusBar: false, navigationBar: false, behavior: "immersiveSticky", icons: "dark", edgeToEdge: true });
result.picked = await pickMedia({ media: "image", multiple: true, max: 2 });
result.video = await pickMedia({ media: "video" });
const uris = (result.picked as { uris?: string[] }).uris ?? [];
const read = uris.length ? await readContent(uris[0]) : await readContent("content://media/external/images/media/1");
result.read = { ...read, data: read.data && new TextDecoder().decode(read.data) };
result.missing = { ...await readContent("content://dev.tarve.fake/media/image/9") };
console.log("RESULT " + JSON.stringify(result));
app.close();
await app.closed;
process.exit(0);
`;

// The phone services through the native library: the fake provider's answers, and a desktop's own
// (the system provider): each says it is unsupported, with why.
test.skipIf(!hasNative).each(["fake", "system"])("TARVE_DEVICE=%s: vibrate, haptics, orientation, system bars and the photo picker answer through the native library", async provider => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "device-phone-"));
  try {
    const file = join(directory, "device-phone.ts");
    writeFileSync(file, phoneEntry(resolve(import.meta.dirname).replaceAll("\\", "/")));
    const child = Bun.spawn(appCommand(file), { cwd: root, env: { ...process.env, TARVE_DEVICE: provider }, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => child.kill(), 30_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    const result = JSON.parse(line!.slice(7));
    if (provider === "fake") {
      const done = { supported: true };
      expect(result).toEqual({
        vibrate: done, stop: done, haptic: { supported: true, performed: true }, lock: done, unlock: done, bars: done,
        picked: { supported: true, uris: ["content://dev.tarve.fake/media/image/1", "content://dev.tarve.fake/media/image/2"] },
        video: { supported: true, uris: ["content://dev.tarve.fake/media/video/1"] },
        read: { supported: true, data: "fake media content://dev.tarve.fake/media/image/1" },
        missing: { supported: true, error: "ENOENT: no fake content at content://dev.tarve.fake/media/image/9" },
      });
      return;
    }
    const unsupported = (what: string) => ({ supported: false, error: `${what} is available on Android only` });
    expect(result).toEqual({
      vibrate: unsupported("vibrate"), stop: unsupported("vibrate"),
      haptic: { ...unsupported("hapticFeedback"), performed: false },
      lock: unsupported("lockOrientation"), unlock: unsupported("lockOrientation"), bars: unsupported("setSystemBars"),
      picked: { ...unsupported("pickMedia"), uris: [] }, video: { ...unsupported("pickMedia"), uris: [] },
      read: unsupported("readContent"), missing: unsupported("readContent"),
    });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 60_000);

// Frames carry secureStore's bytes by byte handle; TARVE_WIRE=json as base64 both ways.
test.skipIf(!hasNative).each(["frames", "json"])("TARVE_DEVICE=fake: keepAlive holds and secureStore seals to the app's config directory (%s)", async wire => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "device-store-"));
  try {
    const file = join(directory, "device-store.ts");
    writeFileSync(file, storeEntry(resolve(import.meta.dirname).replaceAll("\\", "/")));
    const config = join(directory, "config");
    const env: Record<string, string | undefined> = { ...process.env, TARVE_DEVICE: "fake", APPDATA: config, XDG_CONFIG_HOME: config, HOME: config };
    if (wire === "json") env.TARVE_WIRE = "json";
    else delete env.TARVE_WIRE;
    const child = Bun.spawn(appCommand(file), { cwd: root, env, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => child.kill(), 30_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    expect(JSON.parse(line!.slice(7))).toEqual({
      keep: { supported: true },
      keepUpdated: { supported: true },
      keepReleased: "keepAlive was released",
      sealed: { supported: true },
      has: true,
      opened: { supported: true, data: "hunter2" },
      missing: { supported: true },
      unsupported: { supported: false, error: "secure storage is not available on this platform" },
      binary: true,
      deleted: { supported: true },
      hasAfterDelete: false,
      badAlias: "TypeError",
    });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 60_000);
