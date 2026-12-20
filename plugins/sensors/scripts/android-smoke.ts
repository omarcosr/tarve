// @tarve/plugin-sensors on an Android emulator: builds test/android-app.tsx as an APK (the plugin's
// x86_64 library inside), installs and starts it, sets the emulator's virtual sensors from its
// console (`adb emu sensor set`), each to a starting value before the app subscribes and to the
// values checked once the app logged that one, and waits for the app to log them, then checks with
// `dumpsys sensorservice` that the app holds no sensor before it subscribes, while it is not
// active (Home: `inactive`, then `background`, and no reading arrives; a permission prompt in
// front: `inactive` alone) and after it unsubscribes, and that readings come again once it is
// active again. A launch renders its first view `inactive` and its listener hears `inactive`,
// then `active`; launched again with Home during its boot, it still renders `inactive` and ends
// `background`. Needs the emulator on adb (pick it with --device or
// ANDROID_SERIAL), Tarve's x86_64 runtime (`bun run build:native:android -- --abi x86_64`) and
// the plugin's (`bun run build:native:android` in plugins/sensors).
//   bun plugins/sensors/scripts/android-smoke.ts [--device <serial>] [--no-build]
import { spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

const { values } = parseArgs({ options: { device: { type: "string" }, "no-build": { type: "boolean" } } });
const root = resolve(import.meta.dir, "../../..");
const serial = values.device ?? process.env.ANDROID_SERIAL;
const pkg = "dev.tarve.sensorssmoke";
const apk = join(root, "dist/SensorsSmoke.apk");
const adbArgs = serial ? ["-s", serial] : [];
let stopLogcat: (() => void) | undefined;
// A wedged adb or emulator ends the smoke at once instead of holding the emulator.
const adb = (args: string[], timeout = 60_000) => {
  const result = spawnSync("adb", [...adbArgs, ...args], { encoding: "utf8", timeout });
  if (result.error) {
    stopLogcat?.();
    console.error(`Android sensors smoke failed: adb ${args.join(" ")}: ${result.error.message}`);
    process.exit(1);
  }
  return `${result.stdout ?? ""}${result.stderr ?? ""}`;
};

if (!values["no-build"]) {
  const built = spawnSync(process.execPath, [join(root, "packages/core/cli.ts"), "build", join(root, "plugins/sensors/test/android-app.tsx"), "--target", "android-x64",
    "--name", "SensorsSmoke", "--app-id", pkg, "--permission", "ACTIVITY_RECOGNITION", "--outfile", apk], { stdio: "inherit", cwd: root, timeout: 30 * 60_000 });
  if (built.error || built.status !== 0) throw new Error(`tarve build of the sensors smoke APK failed: ${built.error?.message ?? `exit ${built.status}`}`);
}

const failures: string[] = [];
adb(["uninstall", pkg]);
const installed = adb(["install", apk], 5 * 60_000);
if (!installed.includes("Success")) throw new Error(`adb install failed: ${installed}`);
adb(["logcat", "-c"]);
adb(["shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`]);

const logcat = Bun.spawn(["adb", ...adbArgs, "logcat", "-s", "tarve:I"], { stdout: "pipe", stderr: "ignore" });
stopLogcat = () => logcat.kill();
const giveUp = setTimeout(() => logcat.kill(), 10 * 60_000);
const lines: string[] = [];
let wake: (() => void) | undefined;
void (async () => {
  const decoder = new TextDecoder();
  let rest = "";
  for await (const chunk of logcat.stdout) {
    const parts = (rest + decoder.decode(chunk, { stream: true })).split("\n");
    rest = parts.pop()!;
    for (const part of parts) {
      const at = part.indexOf("tarve-sensors-");
      if (at >= 0) lines.push(part.slice(at).trim());
    }
    wake?.();
  }
  wake?.();
})();

/** The first line from `from` on that `match` accepts; fails after `ms` without one. */
async function waitFor(what: string, match: (line: string) => boolean, ms = 60_000, from = 0): Promise<string> {
  const deadline = Date.now() + ms;
  for (;;) {
    const line = lines.slice(from).find(match);
    if (line) return line;
    if (Date.now() > deadline || logcat.killed) throw new Error(`no ${what} within ${ms / 1000} s; the app logged:\n${lines.join("\n")}`);
    await new Promise<void>(resolve => {
      wake = resolve;
      setTimeout(resolve, Math.max(0, deadline - Date.now()));
    });
  }
}

const json = (line: string, prefix: string) => JSON.parse(line.slice(prefix.length));
const uid = /uid:(\d+)/.exec(adb(["shell", "pm", "list", "packages", "-U", pkg]))?.[1];
if (!uid) throw new Error(`no uid for ${pkg} in pm list packages`);
let connections = "";
/** Whether `dumpsys sensorservice` lists a connection of the app's uid before its history of past
 *  registrations, that is one that holds a sensor. NDK event queues carry no package name there. */
const holdsSensors = () => {
  const dump = adb(["shell", "dumpsys", "sensorservice"]);
  const end = dump.indexOf("Previous Registrations");
  if (end < 0) throw new Error(`dumpsys sensorservice has no "Previous Registrations" section:\n${dump.slice(0, 4000)}`);
  const start = dump.search(/\d+ active connections/);
  connections = dump.slice(start < 0 ? 0 : start, end);
  return new RegExp(`\\| uid ${uid} \\|`).test(connections);
};
const holding = (what: string) => `${what}; dumpsys sensorservice:\n${connections.trim()}`;
const focus = () => adb(["shell", "dumpsys", "window"]).match(/mCurrentFocus.*/)?.[0] ?? "";
const appWindow = new RegExp(pkg.replaceAll(".", "\\."));
/** Sends Back once `window` names the focused window: a key goes to that window alone, and one
 *  sent before it has the focus is lost. Fails after 30 s without it. */
async function backTo(what: string, window: RegExp) {
  const deadline = Date.now() + 30_000;
  while (!window.test(focus())) {
    if (Date.now() > deadline) throw new Error(`${what} never took the focus (${focus()})`);
    await Bun.sleep(250);
  }
  adb(["shell", "input", "keyevent", "4"]);
}

const firstRender = "tarve-sensors-first-render ";
const heard = "tarve-sensors-heard ";
/** What the launch that logged line `from` on rendered first, and what its listener heard up to line `to`. */
const launched = (from: number, to = lines.length) => ({
  rendered: lines.slice(from, to).find(line => line.startsWith(firstRender))?.slice(firstRender.length),
  heard: lines.slice(from, to).filter(line => line.startsWith(heard)).map(line => line.slice(heard.length)),
});

try {
  const availability = json(await waitFor("availability", line => line.startsWith("tarve-sensors-availability ")), "tarve-sensors-availability ") as Record<string, { available: boolean; reason?: string; name?: string }>;
  console.log(`availability: ${JSON.stringify(availability, null, 2)}`);
  await waitFor("idle", line => line === "tarve-sensors-idle");
  // The activity is starting while the first view renders; it resumes once the runtime runs.
  await waitFor("the app active after its launch", line => line === `${heard}active`, 30_000);
  const launch = launched(0, lines.indexOf(`${heard}active`) + 1);
  console.log(`launch: first render ${launch.rendered}; heard ${launch.heard.join(", ")}`);
  if (launch.rendered !== "inactive" || launch.heard.join() !== "inactive,active") failures.push(`launch: the first render read ${launch.rendered} and the listener heard ${launch.heard.join(", ")}, not inactive, then inactive, active`);
  if (holdsSensors()) failures.push(holding("the app holds a sensor before subscribing"));

  const close = (a: number, b: number) => Math.abs(a - b) < 0.02;
  const xyz = (value: string) => {
    const [x, y, z] = value.split(":").map(Number);
    return (r: Record<string, unknown>) => close(r.x as number, x) && close(r.y as number, y) && close(r.z as number, z);
  };
  // The emulator keeps the values an earlier run set, and the app logs a reading only when its
  // values change: each sensor starts at the first of its values, set before the app subscribes,
  // and each next value goes in once the app logged the one before.
  const scenarios: { kind: string; sensor: string; values: string[]; matches(value: string): (reading: Record<string, unknown>) => boolean }[] = [
    { kind: "accelerometer", sensor: "acceleration", values: ["0:9.8:0", "1.5:2.5:9"], matches: xyz },
    { kind: "gyroscope", sensor: "gyroscope", values: ["0:0:0", "0.1:0.2:0.3"], matches: xyz },
    { kind: "magnetometer", sensor: "magnetic-field", values: ["0:20:-40", "10:20:30"], matches: xyz },
    { kind: "light", sensor: "light", values: ["100", "321"], matches: value => r => close(r.illuminance as number, Number(value)) },
    { kind: "proximity", sensor: "proximity", values: ["1", "0", "1"], matches: value => r => r.distance === Number(value) },
  ];
  const sensorSet = (sensor: string, value: string) => {
    const set = adb(["emu", "sensor", "set", sensor, value]);
    if (!/OK/.test(set)) failures.push(`emulator console: sensor set ${sensor} ${value}: ${set.trim()}`);
  };
  for (const scenario of scenarios) sensorSet(scenario.sensor, scenario.values[0]);
  const subscribing = lines.length;
  await backTo("the app", appWindow);
  const subscribed = json(await waitFor("subscriptions", line => line.startsWith("tarve-sensors-subscribed ")), "tarve-sensors-subscribed ");
  console.log(`subscribed: ${JSON.stringify(subscribed)}`);
  if (!holdsSensors()) failures.push(holding("the app holds no sensor while subscribed"));

  for (const { kind, sensor, values, matches } of scenarios) {
    if (subscribed[kind] !== "subscribed") {
      failures.push(`${kind} is not subscribed on this emulator: ${subscribed[kind]}`);
      continue;
    }
    const prefix = `tarve-sensors-reading ${kind} `;
    const reading = (value: string, from: number) => waitFor(`${kind} = ${value}`, text => text.startsWith(prefix) && matches(value)(json(text, prefix)), 20_000, from);
    try {
      let line = await reading(values[0], subscribing);
      for (const value of values.slice(1)) {
        const from = lines.indexOf(line) + 1;
        sensorSet(sensor, value);
        line = await reading(value, from);
        const logged = json(line, prefix) as { time: number; now: number };
        console.log(`${sensor} ${value} -> ${line.slice(prefix.length)}`);
        // Event times are on the epoch clock: within seconds of when the app got them.
        if (!(Math.abs(logged.now - logged.time) < 5000)) failures.push(`${kind}: reading time ${logged.time} is ${logged.now - logged.time} ms from Date.now()`);
      }
    } catch (error) {
      failures.push((error as Error).message);
    }
  }
  // The orientation follows what the emulator's model makes of its pose: a reading is enough.
  if (availability.orientation?.available && subscribed.orientation !== "subscribed") {
    failures.push(`orientation is available but not subscribed: ${subscribed.orientation}`);
  } else if (subscribed.orientation === "subscribed") {
    const line = await waitFor("an orientation reading", text => text.startsWith("tarve-sensors-reading orientation "), 20_000).catch((error: Error) => error);
    if (line instanceof Error) failures.push(line.message);
    else {
      const reading = json(line, "tarve-sensors-reading orientation ") as { quaternion: number[]; alpha: number; beta: number; gamma: number };
      const norm = Math.hypot(...reading.quaternion);
      console.log(`orientation -> ${JSON.stringify(reading)}`);
      if (!(Math.abs(norm - 1) < 0.01)) failures.push(`orientation quaternion is not a unit quaternion: ${JSON.stringify(reading.quaternion)}`);
    }
  }

  const lifecycle = "tarve-sensors-lifecycle ";
  /** The lifecycle states the app logged from line `from` to line `to`. */
  const states = (from: number, to = lines.length) => lines.slice(from, to).filter(line => line.startsWith(lifecycle)).map(line => line.slice(lifecycle.length));
  const activeAgain = async (what: string, from: number) => {
    await waitFor(what, line => line === `${lifecycle}active`, 30_000, from);
    return lines.findIndex((line, index) => index >= from && line === `${lifecycle}active`);
  };

  // Home: the activity pauses, then stops; it holds no sensor and gets no reading. Back in
  // front it starts, then resumes, and readings come again.
  if (subscribed.light === "subscribed") {
    const away = lines.length;
    adb(["shell", "input", "keyevent", "3"]);
    await waitFor("the app in the background", line => line === `${lifecycle}background`, 30_000, away);
    if (states(away).join() !== "inactive,background") failures.push(`Home: the app went ${states(away).join(", ")}, not inactive, background`);
    if (holdsSensors()) failures.push(holding("the app holds a sensor in the background"));
    adb(["emu", "sensor", "set", "light", "111"]);
    const back = lines.length;
    adb(["shell", "am", "start", "-n", `${pkg}/dev.tarve.TarveActivity`]);
    const backAt = await activeAgain("the app active again", back);
    if (states(back, backAt + 1).join() !== "inactive,active") failures.push(`back from Home: the app went ${states(back, backAt + 1).join(", ")}, not inactive, active`);
    // Logcat can deliver readings logged before Home took effect after `away`: the app is not
    // active from its first lifecycle line on, which it logs once the plugin paused, until the
    // listener heard `active`. The plugin resumes after that listener, and the light sensor then
    // reports its 111 at once, which can come before the lifecycle line.
    const inactiveAt = lines.findIndex((line, index) => index >= away && line.startsWith(lifecycle));
    const resumedAt = lines.findIndex((line, index) => index >= back && line === `${heard}active`);
    const meanwhile = lines.slice(inactiveAt, resumedAt).filter(line => line.startsWith("tarve-sensors-reading "));
    if (meanwhile.length) failures.push(`readings arrived while the app was not active:\n${meanwhile.join("\n")}`);
    if (!holdsSensors()) failures.push(holding("the app holds no sensor active again"));
    adb(["emu", "sensor", "set", "light", "654"]);
    const prefix = "tarve-sensors-reading light ";
    const line = await waitFor("light = 654 active again", text => text.startsWith(prefix) && close(json(text, prefix).illuminance as number, 654), 20_000, back)
      .catch((error: Error) => error);
    if (line instanceof Error) failures.push(line.message);
    else console.log(`active again: light 654 -> ${line.slice(prefix.length)}`);
  }

  // A permission prompt in front: the activity pauses without stopping, and holds no sensor.
  // Back dismisses the prompt and the app is active again.
  const asking = lines.length;
  await backTo("the app", appWindow);
  await waitFor("the app inactive under the permission prompt", line => line === `${lifecycle}inactive`, 30_000, asking);
  if (holdsSensors()) failures.push(holding("the app holds a sensor under the permission prompt"));
  const dismissed = lines.length;
  await backTo("the permission prompt", /permissioncontroller/i);
  const answer = await waitFor("the permission's answer", line => line.startsWith("tarve-sensors-permission "), 30_000, asking);
  const answeredAt = await activeAgain("the app active after the prompt", dismissed);
  console.log(`permission prompt: ${answer.slice("tarve-sensors-permission ".length)}; the app went ${states(asking, answeredAt + 1).join(", ")}`);
  if (states(asking, answeredAt + 1).join() !== "inactive,active") failures.push(`permission prompt: the app went ${states(asking, answeredAt + 1).join(", ")}, not inactive, active`);
  if (subscribed.light === "subscribed" && !holdsSensors()) failures.push(holding("the app holds no sensor after the permission prompt"));

  const before = lines.length;
  await backTo("the app", appWindow);
  await waitFor("unsubscribe", line => line === "tarve-sensors-unsubscribed", 30_000, before);
  if (holdsSensors()) failures.push(holding("the app still holds a sensor after unsubscribing"));

  // Home while the app boots: once the system launched its activity (`wm_restart_activity`; Home
  // before that leaves the activity unlaunched in a process that runs nothing) and before its first
  // view. The activity is still starting then, so that view reads `inactive`.
  adb(["shell", "am", "force-stop", pkg]);
  adb(["logcat", "-b", "events", "-c"]);
  const relaunch = lines.length;
  adb(["shell", `am start -n ${pkg}/dev.tarve.TarveActivity > /dev/null && until logcat -d -b events | grep -q "wm_restart_activity.*${pkg}/"; do :; done; input keyevent 3`]);
  await waitFor("the relaunched app in the background", line => line === `${heard}background`, 60_000, relaunch);
  const behind = launched(relaunch);
  console.log(`Home during the boot: first render ${behind.rendered}; heard ${behind.heard.join(", ")}`);
  const repeated = behind.heard.some((state, index) => index > 0 && state === behind.heard[index - 1]);
  if (behind.rendered !== "inactive" || behind.heard[0] !== "inactive" || behind.heard.at(-1) !== "background" || repeated) {
    failures.push(`Home during the boot: the first render read ${behind.rendered} and the listener heard ${behind.heard.join(", ")}, not inactive, then from inactive to background`);
  }
  // The log orders the relaunch, the launcher's start (Home) and the first view.
  const log = adb(["logcat", "-d", "-s", "tarve:I", "ActivityTaskManager:I"]).split("\n");
  const startedAt = log.findLastIndex(line => line.includes(`START u0 {`) && line.includes(`cmp=${pkg}/`));
  const homeAt = log.findLastIndex(line => line.includes(`START u0 {`) && line.includes("android.intent.category.HOME"));
  const renderedAt = log.findLastIndex(line => line.includes(firstRender));
  if (!(startedAt >= 0 && startedAt < homeAt && homeAt < renderedAt)) {
    failures.push(`Home did not land during the boot (relaunch at line ${startedAt}, Home at ${homeAt}, first view at ${renderedAt}):\n${log.slice(Math.max(0, startedAt)).join("\n")}`);
  }
} catch (error) {
  failures.push((error as Error).message);
} finally {
  clearTimeout(giveUp);
  logcat.kill();
}
const crashes = adb(["logcat", "-d", "-s", "AndroidRuntime:E", "DEBUG:F"]).split("\n").filter(line => line.includes(pkg) || /SIGSEGV|UnsatisfiedLinkError/.test(line));
if (crashes.length) failures.push(`the app crashed:\n${crashes.join("\n")}`);
adb(["uninstall", pkg]);
if (failures.length) {
  console.error(`Android sensors smoke failed:\n${failures.join("\n")}`);
  process.exit(1);
}
console.log("Android sensors smoke passed");
process.exit(0);
