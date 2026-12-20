// End to end on an emulator or device without a Firebase project: delivers simulated FCM
// messages to plugins/push/example/android-smoke.tsx through TarvePushDebugReceiver, which hands
// them to TarvePush.handle as TarvePushService does FCM's, and checks what the app's
// JavaScript got (its `tarve-push-smoke` logcat lines):
//   - in front: a message reaches onMessage ("foreground") and nothing is shown;
//   - an intent any app could send TarveActivity (the action an earlier build took for a tap)
//     reports no tap;
//   - a new token reaches onToken;
//   - in the background: onMessage ("background"), the message shown through app.notify, and a
//     real tap on it (the notification shade, through uiautomator) reaching onOpened;
//   - the app's process gone: the plugin's Java shows the message and keeps it and a data-only
//     one in no_backup; the tap starts the app, which gets both (onMessage, "queued") and the
//     tapped one once (onOpened, through the click TarveActivity held for the runtime and the
//     kept message);
//   - a later process's notification leaves the one an earlier process showed.
// It also checks the register/unregister round trip reaches Firebase (whose own checks refuse
// the smoke's API key: no network or project involved).
//   bun plugins/push/scripts/android-smoke.ts [--device <serial>] [--apk <dev APK>]
// Without --apk it builds a dev APK (debuggable: the receiver ignores broadcasts otherwise) for
// the device's ABI, which needs the runtime (bun run build:native:android) and the plugin's
// library (cargo ndk, plugins/push/README.md). Process kills use `su` (a google_apis image).
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { buildAndroid } from "../../../packages/core/android-build";

const { values } = parseArgs({ options: { device: { type: "string" }, apk: { type: "string" } } });
const serial = values.device ?? process.env.ANDROID_SERIAL;
const root = resolve(import.meta.dir, "../../..");
const pkg = "dev.tarve.pushsmoke";
const RECEIVER = `${pkg}/dev.tarve.push.TarvePushDebugReceiver`;
const STEP_MS = 30_000;
const ADB_MS = 30_000;
// The dev APK carries a debug runtime of several hundred MiB.
const INSTALL_MS = 300_000;
const adbArgs = serial ? ["-s", serial] : [];

/** Runs adb, failing at once when it does not answer within `ms` (a wedged adb or emulator). */
function adbWithin(ms: number, args: string[]): string {
  const run = Bun.spawnSync(["adb", ...adbArgs, ...args], { stdout: "pipe", stderr: "pipe", timeout: ms });
  if (run.exitedDueToTimeout) throw new Error(`adb ${args.join(" ")}: no answer within ${ms / 1000} s`);
  return run.stdout.toString() + run.stderr.toString();
}
const adb = (...args: string[]) => adbWithin(ADB_MS, args);
/** One argument of an `adb shell` command line, quoted for the device's shell. */
const quote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;
const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
/** Polls device state (focus, processes, notifications) that has no event to wait on, failing at a deadline. */
async function until(what: string, test: () => boolean, ms = STEP_MS): Promise<void> {
  for (const deadline = Date.now() + ms; !test(); await sleep(250)) {
    if (Date.now() > deadline) throw new Error(`${what}: not within ${ms / 1000} s`);
  }
}

const failures: string[] = [];
function check(name: string, ok: boolean, detail: unknown): void {
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${ok ? "" : `: ${JSON.stringify(detail)}`}`);
  if (!ok) failures.push(name);
}

const abi = adb("shell", "getprop", "ro.product.cpu.abi").trim();
const target = abi === "x86_64" ? "android-x64" : abi === "arm64-v8a" ? "android-arm64" : undefined;
if (!target) throw new Error(`no device with an x86_64 or arm64-v8a ABI on adb (getprop said ${JSON.stringify(abi)})`);
const api = Number(adb("shell", "getprop", "ro.build.version.sdk").trim());
const apk = values.apk ?? await buildAndroid({
  entrypoint: join(root, "plugins/push/example/android-smoke.tsx"),
  target, name: "PushSmoke", appId: pkg, dev: true,
  outfile: join(root, "dist/PushSmoke.apk"),
});

adb("uninstall", pkg);
const installed = adbWithin(INSTALL_MS, ["install", apk]);
if (!installed.includes("Success")) throw new Error(`adb install failed: ${installed}`);
if (api >= 33) adb("shell", "pm", "grant", pkg, "android.permission.POST_NOTIFICATIONS");
adb("logcat", "-c");

type Entry = { kind: string; [key: string]: unknown };
type Message = { id: string; data: Record<string, string>; notification?: { title: string; body?: string }; delivery: string };
const entries: Entry[] = [];
const other: string[] = [];
const waiters = new Set<() => void>();
const logcat = Bun.spawn(["adb", ...adbArgs, "logcat", "-v", "raw", "-s", "tarve:V", "tarve-push:V", "AndroidRuntime:E"], { stdout: "pipe", stderr: "ignore" });
void (async () => {
  let pending = "";
  for await (const chunk of logcat.stdout.pipeThrough(new TextDecoderStream())) {
    pending += chunk;
    const lines = pending.split(/\r?\n/);
    pending = lines.pop()!;
    for (const line of lines) {
      const at = line.indexOf("tarve-push-smoke ");
      if (at < 0) { if (line.trim()) other.push(line); continue; }
      try { entries.push(JSON.parse(line.slice(at + 17)) as Entry); } catch { other.push(line); }
    }
    for (const wake of [...waiters]) wake();
  }
})();
/** The first app line from `since` on that `match` takes, as it arrives (logcat streams it). */
function next(what: string, since: number, match: (entry: Entry) => boolean): Promise<Entry> {
  return new Promise((resolve, reject) => {
    const look = () => {
      const found = entries.slice(since).find(match);
      if (!found) return false;
      clearTimeout(timer);
      waiters.delete(look);
      resolve(found);
      return true;
    };
    const timer = setTimeout(() => {
      waiters.delete(look);
      reject(new Error(`${what}: no app line within ${STEP_MS / 1000} s; the app's lines since:\n${entries.slice(since).map(entry => JSON.stringify(entry)).join("\n")}\nlast log lines:\n${other.slice(-20).join("\n")}`));
    }, STEP_MS);
    if (!look()) waiters.add(look);
  });
}
const message = (id: string) => (entry: Entry) => entry.kind === "message" && (entry.message as Message).id === id;
const opened = (id: string) => (entry: Entry) => entry.kind === "opened" && (entry.message as Message).id === id;
const deliver = (extras: Record<string, string>) => {
  const answer = adb("shell", "am", "broadcast", "-n", RECEIVER, ...Object.entries(extras).flatMap(([key, value]) => ["--es", quote(key), quote(value)]));
  if (!/Broadcast completed/.test(answer)) throw new Error(`the broadcast to ${RECEIVER} failed: ${answer.trim()}`);
};
const shown = (title: string) => adb("shell", "dumpsys", "notification", "--noredact").includes(`android.title=String (${title})`);
const focused = () => /mCurrentFocus=Window\{[^}]*dev\.tarve\.pushsmoke/.test(adb("shell", "dumpsys", "window"));
const pid = () => adb("shell", "pidof", pkg).trim();
/** Ends the app's process (`su`: a google_apis image); the next delivery starts another. */
async function kill(): Promise<void> {
  const running = pid();
  // A process started only for a delivery may already be gone (Android reclaims cached ones).
  if (!running) return;
  adb("shell", "su", "0", "kill", "-9", running);
  await until("the app's process ending", () => pid() !== running);
}
async function home(): Promise<void> {
  adb("shell", "input", "keyevent", "KEYCODE_HOME");
  await until("the app leaving the front", () => !focused());
}
const UI_DUMP = "/sdcard/tarve-push-ui.xml";
/** Where each tap went, for a failure's report. */
const taps: string[] = [];
/**
 * Taps the notification titled `title` in the notification shade, once two looks in a row find
 * it at the same place: the shade may still be moving after `expand-notifications` answered.
 * It must be the app's only notification: Android groups an app's notifications (Android 16
 * from two on), and a tap on a collapsed group runs the group's own intent, which opens the app
 * without the tap of any notification in it.
 */
async function tapNotification(title: string): Promise<void> {
  adb("shell", "cmd", "statusbar", "expand-notifications");
  let bounds: string | undefined;
  let previous: string | undefined;
  await until(`the notification "${title}" in the shade`, () => {
    previous = bounds;
    // /sdcard outlives the emulator's boots: a dump that failed would leave an earlier run's.
    adb("shell", "rm", "-f", UI_DUMP);
    adb("shell", "uiautomator", "dump", UI_DUMP);
    const node = [...adb("shell", "cat", UI_DUMP).matchAll(/<node [^>]*>/g)].map(([node]) => node).find(node => node.includes(` text="${title}"`));
    bounds = node === undefined ? undefined : /bounds="(\[\d+,\d+\]\[\d+,\d+\])"/.exec(node)?.[1];
    return bounds !== undefined && bounds === previous;
  });
  const [left, top, right, bottom] = bounds!.match(/\d+/g)!.map(Number) as [number, number, number, number];
  taps.push(`"${title}" at ${bounds}`);
  adb("shell", "input", "tap", String((left + right) >> 1), String((top + bottom) >> 1));
}

try {
  adb("shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`);
  await next("the app's start", 0, entry => entry.kind === "listening");
  const first = (kind: string) => entries.find(entry => entry.kind === kind)!;
  const support = first("support").support as { supported?: boolean; service?: string };
  check("support: FCM", support.supported === true && support.service === "fcm", first("support"));
  check("permission granted", first("permission").state === "granted", first("permission"));
  // Firebase Installations refuses the key before any request: Java ran register with the app's project.
  const register = first("register") as { error?: string };
  check("register reaches Firebase", /^push: .*API key/.test(register.error ?? ""), register);
  const unregister = first("unregister") as { value?: unknown; error?: string };
  check("unregister answers", JSON.stringify(unregister.value) === JSON.stringify({ supported: true }) || /^push: /.test(unregister.error ?? ""), unregister);

  // In front: onMessage only, nothing shown.
  let mark = entries.length;
  deliver({ "google.message_id": "fg-1", "gcm.n.e": "1", "gcm.notification.title": "Push smoke foreground", kind: "foreground" });
  const front = (await next("the foreground message", mark, message("fg-1"))).message as Message;
  check("foreground: onMessage", front.delivery === "foreground" && front.data.kind === "foreground" && front.notification?.title === "Push smoke foreground", front);
  check("foreground: not shown", !shown("Push smoke foreground"), "a notification was posted");

  // TarveActivity is exported: an intent naming the old tap action must report nothing. The link
  // sent after it reaches the activity, and the app, after anything that intent caused.
  mark = entries.length;
  adb("shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`, "-a", "dev.tarve.NOTIFICATION_CLICK", "--es", "id", "push:fg-1");
  adb("shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`, "-a", "android.intent.action.VIEW", "-d", "tarve-push-smoke://after-spoof");
  await next("the link sent after the spoofed tap", mark, entry => entry.kind === "url");
  check("a spoofed tap intent reports nothing", !entries.slice(mark).some(entry => entry.kind === "click" || entry.kind === "opened"), entries.slice(mark));

  // A new token.
  mark = entries.length;
  deliver({ action: "com.google.firebase.messaging.NEW_TOKEN", token: "smoke-token-1" });
  check("onToken", (await next("the new token", mark, entry => entry.kind === "token")).token === "smoke-token-1", entries.slice(mark));

  // In the background: onMessage, shown with app.notify, the tap reaches onOpened.
  await home();
  mark = entries.length;
  deliver({ "google.message_id": "bg-1", "gcm.n.e": "1", "gcm.notification.title": "Push smoke background", "gcm.notification.body": "Tap to open", kind: "background" });
  const back = (await next("the background message", mark, message("bg-1"))).message as Message;
  check("background: onMessage", back.delivery === "background" && back.data.kind === "background", back);
  await until("the background message shown", () => shown("Push smoke background"));
  await tapNotification("Push smoke background");
  const tapped = (await next("the background tap", mark, opened("bg-1"))).message as Message;
  check("background: tap reaches onOpened", tapped.data.kind === "background" && tapped.notification?.title === "Push smoke background", tapped);
  await until("the app back in front after the tap", focused);

  // The app's process gone: the plugin's Java shows and keeps; the tap starts the app.
  await home();
  await kill();
  mark = entries.length;
  deliver({ "google.message_id": "closed-1", "gcm.n.e": "1", "gcm.notification.title": "Push smoke closed", "gcm.notification.body": "Tap to start", kind: "closed" });
  deliver({ "google.message_id": "closed-2", kind: "data" });
  await until("the closed app's message shown", () => shown("Push smoke closed"));
  check("closed: nothing ran the app's JavaScript", !entries.slice(mark).some(entry => entry.kind === "message"), entries.slice(mark));
  // Android's backups and device transfers leave no_backup out: a restore elsewhere gets no token or message of this device.
  const files = adb("shell", "run-as", pkg, "ls", "no_backup", "shared_prefs");
  check("closed: what was kept is in no_backup only", /tarve-push\.json/.test(files) && !/tarve\.push/.test(files), files);
  await tapNotification("Push smoke closed");
  const [kept, data, cold] = await Promise.all([next("the kept message", mark, message("closed-1")), next("the kept data message", mark, message("closed-2")), next("the cold tap", mark, opened("closed-1"))]);
  check("closed: kept message reaches onMessage", (kept.message as Message).delivery === "queued" && (kept.message as Message).data.kind === "closed", kept);
  check("closed: data-only message reaches onMessage", (data.message as Message).delivery === "queued" && (data.message as Message).data.kind === "data", data);
  check("closed: tap starts the app and reaches onOpened", (cold.message as Message).data.kind === "closed" && (cold.message as Message).notification?.title === "Push smoke closed", cold);
  // A link sent now reaches the app after any repeat of the cold tap.
  adb("shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`, "-a", "android.intent.action.VIEW", "-d", "tarve-push-smoke://after-cold");
  await next("the link sent after the cold start", mark, entry => entry.kind === "url" && entry.url === "tarve-push-smoke://after-cold");
  check("closed: the cold tap reached onOpened once", entries.slice(mark).filter(opened("closed-1")).length === 1, entries.slice(mark).filter(opened("closed-1")));

  // Two processes started for a message each, each showing its first notification.
  await home();
  await kill();
  deliver({ "google.message_id": "earlier-1", "gcm.n.e": "1", "gcm.notification.title": "Push smoke earlier process", kind: "earlier" });
  await until("the earlier process's message shown", () => shown("Push smoke earlier process"));
  await kill();
  deliver({ "google.message_id": "later-1", "gcm.n.e": "1", "gcm.notification.title": "Push smoke later process", kind: "later" });
  await until("the later process's message shown", () => shown("Push smoke later process"));
  check("a later process's notification leaves an earlier process's shown", shown("Push smoke earlier process"), "replaced by the later process's");
  check("no errors reported", !entries.some(entry => entry.kind === "error"), entries.filter(entry => entry.kind === "error"));
} catch (error) {
  failures.push((error as Error).message);
  console.log(`FAIL ${(error as Error).message}`);
  console.log(`taps: ${taps.join("; ") || "none"}`);
  const records = adb("shell", "dumpsys", "notification", "--noredact").split(/\r?\n/).filter(line => line.includes(pkg) && /NotificationRecord\(|groupKey=/.test(line));
  console.log(`the app's notifications:\n${records.map(line => line.trim()).join("\n") || "none"}`);
  const screen = Bun.spawnSync(["adb", ...adbArgs, "exec-out", "screencap", "-p"], { stdout: "pipe", stderr: "pipe", timeout: ADB_MS });
  if (screen.success) {
    await Bun.write(join(root, "dist/push-smoke-failure.png"), screen.stdout);
    console.log(`the screen at the failure: ${join(root, "dist/push-smoke-failure.png")}`);
  }
} finally {
  logcat.kill();
  adb("shell", "cmd", "statusbar", "collapse");
  adb("uninstall", pkg);
}
console.log(failures.length ? `push smoke: ${failures.length} failed` : "push smoke: every check passed");
process.exit(failures.length ? 1 : 0);
