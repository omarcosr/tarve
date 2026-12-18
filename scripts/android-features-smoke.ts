// Installs dist/FeatureSmoke.apk (scripts/smoke-android-features.tsx, built from
// scripts/android-features/app.tsx) on a device or emulator, launches it through its App Link and
// waits for its "tarve-features" logcat line; fails unless it says ok and the soft keyboard was
// shown or hidden as each "tarve-features-ime <phase>" expects. Answers
// "tarve-features-key-escape" with a real Escape key, and each "tarve-features-host <action>":
// App Links and shares sent as intents (a refused type, a file:// stream), the app's own share
// sheet and the photo picker worked through uiautomator, a real tap, the vibration read back
// from dumpsys and the bar icons from dumpsys and a screenshot; it kills the app's process
// under the picker and in the background (`su`: a google_apis image) and waits for the
// "tarve-features-restart" line of the run an App Link restores. Around the app it
// serves the WebSocket echo (adb reverse), pushes the image the picker and a share hand over,
// emulates a display cutout, checks the APK's adaptive icon and splash resources, that it is not
// debuggable, and that a dev APK (`tarve dev`'s build) is. Pick the device with --device or
// ANDROID_SERIAL.
//   bun scripts/android-features-smoke.ts [--device <serial>] [--apk dist/FeatureSmoke.apk]
import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { buildAndroid } from "../packages/core/android-build";
import { devTarget } from "../packages/core/android-dev";
import { androidSdk, buildTools, exe } from "../packages/core/android-sdk";

const { values } = parseArgs({ options: { device: { type: "string" }, apk: { type: "string", default: "dist/FeatureSmoke.apk" } } });
const serial = values.device ?? process.env.ANDROID_SERIAL;
const pkg = "dev.tarve.featuresmoke";
const root = join(import.meta.dir, "..");
/** scripts/android-features/package.json's App Link. */
const LINK_HOST = "links.tarve-smoke.example.com";
const LINK = `https://${LINK_HOST}/items`;
/** The app's WebSocket echo server (scripts/smoke-android-features.tsx ECHO). */
const ECHO_PORT = 47811;
const CUTOUT = "com.android.internal.display.cutout.emulation.tall";
const image = readFileSync(join(root, "examples/fps/icon.png"));
const imageName = `tarve-smoke-${Date.now()}.png`;
const fnv = (bytes: Uint8Array) => [...bytes].reduce((hash, byte) => Math.imul(hash ^ byte, 0x01000193) >>> 0, 0x811c9dc5).toString(16);
/** Whether the soft keyboard must be shown in each phase. */
const KEYBOARD: Record<string, boolean> = {
  "field-focused": true,
  "pressed-plain": false,
  blurred: false,
  surface: false,
  "modal-open": false,
  "modal-field": true,
  "modal-panel": false,
};

function adb(...args: string[]): string {
  const run = Bun.spawnSync(["adb", ...(serial ? ["-s", serial] : []), ...args], { stdout: "pipe", stderr: "pipe" });
  return run.stdout.toString() + run.stderr.toString();
}
const api = Number(adb("shell", "getprop", "ro.build.version.sdk").trim());
/** A vibrator implementation (HAL library, service or manifest) on the vendor partition. */
const hasVibrator = adb("shell", "find", "/vendor", "-iname", "'*vibrator*'", "2>/dev/null").trim() !== "";
/** vibrate's answer where Vibrator.hasVibrator() is false (native/src/device/mobile.rs). */
const NO_VIBRATOR = "this device has no vibrator";
/** Physical pixels per dp (the app's logical pixel). */
const density = Number([...adb("shell", "wm", "density").matchAll(/(\d+)/g)].at(-1)?.[1] ?? 160) / 160;

/**
 * The status bar's icons against the bar behind them, from a screenshot: the pixels of its
 * left part (the clock, away from a cutout) that stand out from its most common shade.
 */
function statusBarContrast(): { background: number; standingOut: number } {
  const local = join(tmpdir(), `tarve-bar-${serial ?? "device"}.raw`);
  adb("shell", "screencap", "/data/local/tmp/tarve-bar.raw");
  adb("pull", "/data/local/tmp/tarve-bar.raw", local);
  const shot = readFileSync(local);
  if (shot.byteLength < 16) throw new Error(`screencap gave ${shot.byteLength} bytes`);
  const data = new DataView(shot.buffer, shot.byteOffset, shot.byteLength);
  const width = data.getUint32(0, true), height = data.getUint32(4, true);
  const header = shot.byteLength - width * height * 4;
  const luminance: number[] = [];
  for (let y = 2; y < Math.round(20 * density); y++) {
    for (let x = Math.round(width * 0.02); x < Math.round(width * 0.3); x++) {
      const at = header + (y * width + x) * 4;
      luminance.push((0.2126 * shot[at]! + 0.7152 * shot[at + 1]! + 0.0722 * shot[at + 2]!) / 255);
    }
  }
  const buckets = new Array<number>(16).fill(0);
  for (const value of luminance) buckets[Math.min(15, Math.floor(value * 16))]!++;
  const mode = buckets.indexOf(Math.max(...buckets));
  const shade = luminance.filter(value => Math.min(15, Math.floor(value * 16)) === mode);
  const background = shade.reduce((sum, value) => sum + value, 0) / shade.length;
  return { background: Math.round(background * 100) / 100, standingOut: luminance.filter(value => Math.abs(value - background) > 0.35).length };
}
const pid = () => adb("shell", "pidof", pkg).trim();
/**
 * Kills the app's process as the system does when it needs the memory: once its activity, under
 * another window or in the background, has saved its state (the system drops one that has not).
 */
async function killApp(): Promise<boolean> {
  const running = pid();
  if (!running) return false;
  const saved = () => {
    const record = adb("shell", "dumpsys", "activity", "activities").split(/\n(?=\s*\* Hist)/).find(entry => entry.includes(`${pkg}/dev.tarve.TarveActivity`));
    return /mHaveState=true/.test(record ?? "");
  };
  for (let tries = 0; tries < 40 && !saved(); tries++) await sleep(250);
  adb("shell", "su", "0", "kill", "-9", running);
  for (let tries = 0; tries < 40 && pid() === running; tries++) await sleep(250);
  return pid() !== running;
}
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
/** One argument of an `adb shell` command line, quoted for the device's shell. */
const quote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;
const focus = () => adb("shell", "dumpsys", "window").match(/mCurrentFocus.*/)?.[0] ?? "";
const failures: string[] = [];

interface UiNode { text: string; description: string; id: string; x: number; y: number; top: number }
/** The screen's views as uiautomator sees them. */
function uiNodes(): UiNode[] {
  adb("shell", "uiautomator", "dump", "/sdcard/tarve-ui.xml");
  const xml = adb("shell", "cat", "/sdcard/tarve-ui.xml");
  const attribute = (node: string, name: string) => new RegExp(` ${name}="([^"]*)"`).exec(node)?.[1] ?? "";
  return [...xml.matchAll(/<node [^>]*>/g)].map(([node]) => {
    const [x1, y1, x2, y2] = (/bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/.exec(node)?.slice(1) ?? ["0", "0", "0", "0"]).map(Number);
    return { text: attribute(node, "text"), description: attribute(node, "content-desc"), id: attribute(node, "resource-id"), x: (x1! + x2!) >> 1, y: (y1! + y2!) >> 1, top: y1! };
  });
}
/** Waits for a system window (the share sheet, the photo picker) to take the focus. */
async function waitForFocus(what: string, pattern: RegExp): Promise<boolean> {
  for (let tries = 0; tries < 60; tries++) {
    if (pattern.test(focus())) return true;
    await sleep(500);
  }
  failures.push(`${what} never took the focus (${focus()})`);
  return false;
}
/** Taps the first node `pick` finds, looking again while the window fills in. */
async function tap(what: string, pick: (nodes: UiNode[]) => UiNode | undefined): Promise<void> {
  const [width, height] = [...adb("shell", "wm", "size").matchAll(/(\d+)x(\d+)/g)].at(-1)?.slice(1).map(Number) ?? [1080, 1920];
  for (let tries = 0; tries < 20; tries++) {
    // A node laid out off the screen (a share sheet's row below its fold) has empty bounds.
    const node = pick(uiNodes().filter(node => node.x > 0 && node.y > 0));
    if (node) {
      adb("shell", "input", "tap", String(node.x), String(node.y));
      console.log(`tapped ${what} at ${node.x},${node.y}`);
      return;
    }
    // Expands a sheet that shows only its first rows.
    if (tries % 4 === 3) adb("shell", "input", "swipe", String(width! >> 1), String(Math.round(height! * 0.85)), String(width! >> 1), String(Math.round(height! * 0.25)), "400");
    await sleep(500);
  }
  failures.push(`no ${what} to tap`);
}

// Shared storage comes up after the boot completes: a file pushed before it mounts is hidden
// under the mount, and the media store scans nothing until it attached the volume (Android 10+:
// until then a query on external_primary fails).
const volume = api >= 29 ? "external_primary" : "external";
const storageDeadline = Date.now() + 120_000;
let storage = "";
while (!/No result found|Row: /.test(storage = adb("shell", "content", "query", "--uri", `content://media/${volume}/images/media`, "--projection", "_id", "--where", "_id=0"))) {
  if (Date.now() > storageDeadline) throw new Error(`shared storage was not ready within 120 s: the media store answers for ${volume}: ${storage.trim()}`);
  await sleep(500);
}

// The image the photo picker and an image share hand over, newest in the media store. In
// Download, a root the document picker lists (its Recent may be empty, as on Android 10).
const imagePath = `/sdcard/Download/${imageName}`;
const pushed = Bun.spawnSync(["adb", ...(serial ? ["-s", serial] : []), "push", join(root, "examples/fps/icon.png"), imagePath], { stdout: "pipe", stderr: "pipe" });
if (pushed.exitCode !== 0) throw new Error(`adb push of the image to ${imagePath} failed: ${pushed.stdout}${pushed.stderr}`);
adb("shell", "touch", imagePath);
adb("shell", "am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE", "-d", `file://${imagePath}`);
let mediaId = "";
for (let tries = 0; tries < 40 && !mediaId; tries++) {
  mediaId = /_id=(\d+)/.exec(adb("shell", "content", "query", "--uri", "content://media/external/images/media", "--projection", "_id", "--where", quote(`_display_name='${imageName}'`)))?.[1] ?? "";
  if (!mediaId) await sleep(250);
}
if (!mediaId) throw new Error(`the media store never listed the pushed ${imagePath}`);
const mediaUri = `content://media/external/images/media/${mediaId}`;

// The WebSocket echo: closes with 4001 "bye" when asked; echoes the subprotocol it was offered.
const echo = Bun.serve({
  hostname: "127.0.0.1",
  port: ECHO_PORT,
  fetch(request, server) {
    const protocol = request.headers.get("sec-websocket-protocol")?.split(",")[0]?.trim();
    return server.upgrade(request, protocol ? { headers: { "Sec-WebSocket-Protocol": protocol } } : {}) ? undefined : new Response("WebSocket only", { status: 400 });
  },
  websocket: {
    message(socket, message) {
      if (message === "close-me") socket.close(4001, "bye");
      else socket.send(message);
    },
  },
});
adb("reverse", `tcp:${ECHO_PORT}`, `tcp:${ECHO_PORT}`);

// A display cutout, so the safe area has one to report.
const cutoutWasOn = new RegExp(`\\[x\\] ${CUTOUT.replaceAll(".", "\\.")}`).test(adb("shell", "cmd", "overlay", "list"));
if (!adb("shell", "cmd", "overlay", "list").includes(CUTOUT)) failures.push(`this device has no ${CUTOUT} overlay to emulate a display cutout`);
else if (!cutoutWasOn) adb("shell", "cmd", "overlay", "enable", CUTOUT);

// A fresh install, so nothing from an earlier run is kept.
adb("uninstall", pkg);
const installed = adb("install", values.apk!);
if (!installed.includes("Success")) throw new Error(`adb install failed: ${installed}`);
// The App Link's host serves no assetlinks.json: the user's choice stands in for the verification.
if (api >= 31) {
  adb("shell", "pm", "set-app-links-user-selection", "--user", "cur", "--package", pkg, "true", LINK_HOST);
  const appLinks = adb("shell", "pm", "get-app-links", "--user", "cur", pkg);
  if (!appLinks.includes(LINK_HOST)) failures.push(`pm get-app-links does not list ${LINK_HOST}: ${appLinks.trim()}`);
} else {
  adb("shell", "pm", "set-app-link", pkg, "always");
}
// The system's one-time "viewing full screen" notice would take the focus and the first touch
// when the app hides its bars: a user who has seen it once.
adb("shell", "settings", "put", "secure", "immersive_mode_confirmations", "confirmed");
const debuggable = adb("shell", "run-as", pkg, "id");
if (!/not debuggable/.test(debuggable)) failures.push(`the release APK is debuggable: run-as said ${debuggable.trim()}`);
adb("logcat", "-c");
// Launched by its App Link: the browser would take it otherwise.
const launched = adb("shell", "am", "start", "-W", "-a", "android.intent.action.VIEW", "-c", "android.intent.category.BROWSABLE", "-d", quote(`${LINK}/launch?api=${api}`));
if (!launched.includes(pkg)) failures.push(`the App Link did not open the app: ${launched.trim()}`);

const keyboard: Record<string, boolean> = {};
let vibration = "";
const barIcons: Record<string, string> = {};
const barContrast: Record<string, { background: number; standingOut: number }> = {};
let line = "";
let restartLine = "";
// The app's lines as it logs them: each marker is answered while the app holds its state.
const logcat = Bun.spawn(["adb", ...(serial ? ["-s", serial] : []), "logcat", "-s", "tarve:I"], { stdout: "pipe", stderr: "ignore" });
const giveUp = setTimeout(() => logcat.kill(), 25 * 60_000);
async function* logLines(): AsyncGenerator<string> {
  const decoder = new TextDecoder();
  let rest = "";
  for await (const chunk of logcat.stdout) {
    const parts = (rest + decoder.decode(chunk, { stream: true })).split("\n");
    rest = parts.pop()!;
    yield* parts;
  }
}
for await (const text of logLines()) {
  if (text.includes("tarve-features {")) line = text.trim();
  if (text.includes("tarve-features-restart {")) {
    restartLine = text.trim();
    break;
  }
  const ime = /tarve-features-ime (\S+)/.exec(text)?.[1];
  if (ime) {
    // The app holds the state for 3 s; let the keyboard finish showing or hiding first.
    await sleep(800);
    keyboard[ime] = /mInputShown=true/.test(adb("shell", "dumpsys", "input_method"));
    console.log(`keyboard ${ime}: ${keyboard[ime] ? "shown" : "hidden"}`);
  }
  if (text.includes("tarve-features-key-escape")) {
    // Only into our own window.
    for (let tries = 0; tries < 20 && !focus().includes(pkg); tries++) await sleep(250);
    adb("shell", "input", "keyevent", "111");
    console.log(`sent Escape (keyevent 111) to ${focus()}`);
  }
  const host = /tarve-features-host (\S+)(?: (\S+))?/.exec(text);
  if (host) {
    const [, action, argument] = host;
    console.log(`host ${action}${argument ? ` ${argument}` : ""}`);
    if (action === "applink") {
      adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-c", "android.intent.category.BROWSABLE", "-d", quote(`${LINK}/42?tab=2`));
    } else if (action === "share-text") {
      adb("shell", "am", "start", "-a", "android.intent.action.SEND", "-t", "text/plain", "--es", "android.intent.extra.TEXT", "https://tarve.dev/shared",
        "--es", "android.intent.extra.SUBJECT", quote("Smoke subject"), "-p", pkg);
    } else if (action === "share-image") {
      // `am start` grants only the data URI: it does not move EXTRA_STREAM into the clip data as an app's startActivity does.
      adb("shell", "am", "start", "-a", "android.intent.action.SEND", "-t", "image/png", "-d", mediaUri, "--eu", "android.intent.extra.STREAM", mediaUri, "--grant-read-uri-permission", "-p", pkg);
    } else if (action === "share-undeclared") {
      // No share target takes this type: only an explicit intent reaches the activity.
      adb("shell", "am", "start", "-a", "android.intent.action.SEND", "-t", "application/x-tarve-undeclared", "--es", "android.intent.extra.TEXT", "undeclared-probe", "-n", `${pkg}/dev.tarve.TarveActivity`);
    } else if (action === "share-private") {
      adb("shell", "am", "start", "-a", "android.intent.action.SEND", "-t", "image/png", "--es", "android.intent.extra.TEXT", "private-probe",
        "--eu", "android.intent.extra.STREAM", `file:///data/data/${pkg}/files/smoke-secret`, "-p", pkg);
    } else if (action === "share-self") {
      // A tap while the sheet still slides in is lost: tap again until it closes.
      for (let attempt = 0; attempt < 3 && await waitForFocus("the share sheet", /chooser|intentresolver/i); attempt++) {
        await tap("FeatureSmoke in the share sheet", nodes => nodes.find(node => node.text === "FeatureSmoke"));
        for (let tries = 0; tries < 20 && /chooser|intentresolver/i.test(focus()); tries++) await sleep(250);
        if (!/chooser|intentresolver/i.test(focus())) break;
      }
    } else if (action === "picker") {
      // The photo picker, or the document picker where the system has none.
      if (await waitForFocus("the photo picker", /photopicker|documentsui/i)) {
        // The document picker names a file in a list row's text or a grid cell's description.
        const pushed = (node: UiNode) => node.text === imageName || node.description.startsWith(`${imageName},`);
        if (/documentsui/i.test(focus())) {
          await tap("the document picker's roots", nodes => nodes.find(node => node.description === "Show roots"));
          await tap("the Downloads root", nodes => nodes.find(node => node.text === "Downloads" && node.id === "android:id/title"));
        }
        await tap("the pushed image in the picker", nodes => nodes.find(pushed)
          ?? nodes.filter(node => /^(photo|image)\b/i.test(node.description) || node.id.endsWith("icon_thumbnail")).sort((a, b) => a.top - b.top || a.x - b.x)[0]);
      }
    } else if (action === "picker-cancel") {
      if (await waitForFocus("the photo picker", /photopicker|documentsui/i)) adb("shell", "input", "keyevent", "4");
    } else if (action === "picker-death") {
      // The user leaves with the picker open and the process dies in the background; opening the
      // app again closes the picker over its re-created activity (singleTask), in a new process.
      if (await waitForFocus("the photo picker", /photopicker|documentsui/i)) {
        adb("shell", "input", "keyevent", "3");
        for (let tries = 0; tries < 40 && /photopicker|documentsui/i.test(focus()); tries++) await sleep(250);
        if (!await killApp()) failures.push("could not kill the app under the photo picker");
        adb("shell", "am", "start", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", `${pkg}/dev.tarve.TarveActivity`);
      }
    } else if (action === "home-kill-link") {
      // The app goes to the background and dies there; its App Link restores it from Recents.
      adb("shell", "input", "keyevent", "3");
      for (let tries = 0; tries < 40 && focus().includes(pkg); tries++) await sleep(250);
      await sleep(1000);
      if (!await killApp()) failures.push("could not kill the app in the background");
      adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-c", "android.intent.category.BROWSABLE", "-d", quote(`${LINK}/restart`));
    } else if (action === "tap") {
      // The app's point is in its window, which starts below a display cutout where the app
      // does not draw under the bars (before Android 11).
      const [x, y] = argument!.split(",").map(Number);
      const windows = adb("shell", "dumpsys", "window", "windows");
      const frame = new RegExp(`Window\\{[^}]* ${pkg.replaceAll(".", "\\.")}/[^}]*\\}:[\\s\\S]*?\\bm?[Ff]rame=\\[(-?\\d+),(-?\\d+)\\]`).exec(windows);
      if (!frame) failures.push(`no window frame for ${pkg} in dumpsys window`);
      const [left, top] = frame ? [Number(frame[1]), Number(frame[2])] : [0, 0];
      adb("shell", "input", "tap", String(left + Math.round(x! * density)), String(top + Math.round(y! * density)));
    } else if (action === "vibrated") {
      vibration = adb("shell", "dumpsys", api >= 31 ? "vibrator_manager" : "vibrator");
    } else if (action === "bar-icons") {
      // `AppearanceRegion{LIGHT_STATUS_BARS ...}`: light bars, so dark icons.
      if (api >= 30) barIcons[argument!] = /mLastStatusBarAppearanceRegions=\s*(AppearanceRegion\{[^}]*\})/.exec(adb("shell", "dumpsys", "window"))?.[1] ?? "none";
      barContrast[argument!] = statusBarContrast();
      // The app keeps the icons until the script read them.
      adb("shell", "am", "start", "-a", "android.intent.action.VIEW", "-c", "android.intent.category.BROWSABLE", "-d", quote(`${LINK}/read/bar-icons-${argument}`));
    }
  }
}
clearTimeout(giveUp);
logcat.kill();
console.log("--- logcat (tarve)");
console.log(adb("logcat", "-d", "-s", "tarve:*", "AndroidRuntime:E", "DEBUG:F").split("\n").slice(-60).join("\n"));
const detailsLine = adb("logcat", "-d", "-s", "tarve:I").split("\n").find(text => text.includes("tarve-features-details {")) ?? "";
// Neither restart may crash the app (a picker answering into a runtime that is gone).
const crashes = adb("logcat", "-d", "-s", "AndroidRuntime:E").split("\n").filter(text => text.includes(pkg) || /UnsatisfiedLinkError/.test(text));
if (crashes.length) failures.push(`the app crashed:\n${crashes.join("\n")}`);
if (!restartLine) failures.push("the app restored by an App Link after its process was killed never logged tarve-features-restart");
else if (!restartLine.includes('"ok":true')) failures.push(`after the restart: ${restartLine.slice(restartLine.indexOf("{"))}`);
adb("uninstall", pkg);
echo.stop(true);
adb("reverse", "--remove", `tcp:${ECHO_PORT}`);
if (!cutoutWasOn) adb("shell", "cmd", "overlay", "disable", CUTOUT);
if (mediaId) adb("shell", "content", "delete", "--uri", mediaUri);
adb("shell", "rm", "-f", imagePath, "/sdcard/tarve-ui.xml");
if (!line) throw new Error(`the app never logged tarve-features${failures.length ? `\n${failures.join("\n")}` : ""}`);
console.log(line);
if (!line.includes('"ok":true')) failures.push(`app checks: ${line.slice(line.indexOf("{"))}`);
for (const [phase, shown] of Object.entries(KEYBOARD)) {
  if (keyboard[phase] !== shown) failures.push(`keyboard ${phase}: expected ${shown ? "shown" : "hidden"}, got ${keyboard[phase] === undefined ? "no reading" : keyboard[phase] ? "shown" : "hidden"}`);
}

// What only this side can tell: the bytes the app read are the image pushed, the cutout reached
// the safe area, the vibrator ran for the app.
const details = JSON.parse(detailsLine.slice(detailsLine.indexOf("{")) || "{}") as {
  picked?: { fnv: string }; sharedImage?: { fnv: string }; safeArea?: { insets: { displayCutout: { top: number } } };
  haptics?: { vibrated: { supported: boolean; error?: string } };
};
const expected = fnv(image);
if (details.picked?.fnv !== expected) failures.push(`the picked image's bytes: fnv ${details.picked?.fnv}, the pushed image's ${expected}`);
if (details.sharedImage?.fnv !== expected) failures.push(`the shared image's bytes: fnv ${details.sharedImage?.fnv}, the pushed image's ${expected}`);
// Before Android 11 the window is laid out inside the bars and the cutout: no insets come.
if (api >= 30 && !((details.safeArea?.insets.displayCutout.top ?? 0) > 0)) failures.push(`no display cutout in the safe area: ${JSON.stringify(details.safeArea)}`);
// An emulator image may have no vibrator (no implementation in /vendor): then vibrate says so.
if (hasVibrator) {
  if (!vibration.includes(pkg)) failures.push(`dumpsys ${api >= 31 ? "vibrator_manager" : "vibrator"} has no vibration from ${pkg}`);
} else if (details.haptics?.vibrated.supported !== false || details.haptics.vibrated.error !== NO_VIBRATOR) {
  failures.push(`a device without a vibrator answered vibrate with ${JSON.stringify(details.haptics?.vibrated)}`);
} else console.log(`haptics: this device has no vibrator; vibrate answered ${JSON.stringify(details.haptics.vibrated)}`);
if (api >= 30 && (/LIGHT_STATUS_BARS/.test(barIcons.light ?? "LIGHT_STATUS_BARS") || !/LIGHT_STATUS_BARS/.test(barIcons.dark ?? ""))) {
  failures.push(`status bar icons: light gave ${barIcons.light}, dark gave ${barIcons.dark}`);
}
// The app's light background is behind the bars on every API: dark icons, chosen or following
// it, stand out from it.
for (const mode of ["dark", "auto"]) {
  const contrast = barContrast[mode];
  if (!contrast || contrast.standingOut < 15) failures.push(`status bar icons "${mode}" do not stand out from the bar: ${JSON.stringify(contrast)}`);
}
console.log(`status bar contrast: ${JSON.stringify(barContrast)}`);

// The APK's launcher icon and splash screen (package.json adaptiveIcon and splash).
const aapt2 = join(buildTools(androidSdk()), exe("aapt2"));
const dump = (...args: string[]) => {
  const run = Bun.spawnSync([aapt2, "dump", ...args], { stdout: "pipe", stderr: "pipe" });
  return run.stdout.toString() + run.stderr.toString();
};
const icon = dump("xmltree", "--file", "res/mipmap-anydpi-v26/ic_launcher.xml", values.apk!);
if (!["adaptive-icon", "foreground", "background", "monochrome"].every(tag => icon.includes(tag))) failures.push(`no adaptive icon with foreground, background and monochrome layers:\n${icon}`);
// aapt2 prints framework attributes by id: android.R.attr.windowSplashScreenBackground and windowSplashScreenAnimatedIcon.
const splashTheme = /\(v31\) \(style\)[^]*?(?=\n\s*\(|$)/.exec(dump("resources", values.apk!))?.[0] ?? "";
if (!splashTheme.includes("0x0101062c=@color/tarve_splash_background") || !splashTheme.includes("0x0101062d=@drawable/tarve_splash_icon")) {
  failures.push(`no SplashScreen API theme (windowSplashScreenBackground, windowSplashScreenAnimatedIcon) on Android 12+:\n${splashTheme}`);
}
const badging = dump("badging", values.apk!);
if (badging.includes("application-debuggable")) failures.push("the release APK is marked debuggable");
// The app vibrates, so its APK declares VIBRATE (an app that does not, does not).
if (!badging.includes("uses-permission: name='android.permission.VIBRATE'")) failures.push("the APK of an app that vibrates does not declare VIBRATE");

// The dev APK `tarve dev` installs is debuggable.
const devPackage = `${pkg}.dev`;
const devApk = await buildAndroid({
  entrypoint: join(root, "scripts/android-features/app.tsx"), target: devTarget(undefined, adb("shell", "getprop", "ro.product.cpu.abi")),
  format: "apk", dev: true, name: "FeatureSmokeDev", appId: devPackage, outfile: join(root, "dist/FeatureSmokeDev.apk"),
});
if (!dump("badging", devApk).includes("application-debuggable")) failures.push("the dev APK is not marked debuggable");
adb("uninstall", devPackage);
const devInstalled = adb("install", devApk);
const devRunAs = adb("shell", "run-as", devPackage, "id");
adb("uninstall", devPackage);
if (!devInstalled.includes("Success")) failures.push(`adb install of the dev APK failed: ${devInstalled}`);
else if (!/uid=\d+/.test(devRunAs)) failures.push(`run-as does not take the dev APK: ${devRunAs.trim()}`);
else console.log(`dev APK debuggable: run-as ${devRunAs.trim()}`);

if (failures.length) {
  console.error(`Android feature smoke failed:\n${failures.join("\n")}`);
  process.exit(1);
}
console.log("Android feature smoke passed");
