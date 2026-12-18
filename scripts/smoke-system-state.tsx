// System state through the real native library and a window: every topic an app follows reports
// its state at once (Windows and Linux: supported), one-off reads agree, start at login turns on
// and off (a Run value or autostart entry of its own, removed after), keep-awake holds are taken
// and released, and a window that follows every topic (the monitors too) draws no frame while idle.
import { createApp, Text, Window } from "@tarve/core-internal";
import type { BatteryStatus, MemoryPressure, NetworkStatus, PowerChange, SystemLocale } from "@tarve/core-internal";
import { strict as assert } from "node:assert";

const errors: string[] = [];
const app = createApp(() => <Window title="Tarve system state smoke" width={360} height={200}><Text>system state</Text></Window>, {
  debug: true,
  onError: event => errors.push(event.error.message),
}) as any;
await app.ready;

/** The first value a listener gets, or a failure after `ms`. */
function first<T>(subscribe: (listener: (value: T) => void) => () => void, name: string, ms = 15_000): { value: Promise<T>; stop: () => void } {
  let stop = () => {};
  const value = new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${name}: no state within ${ms} ms`)), ms);
    stop = subscribe(state => { clearTimeout(timer); resolve(state); });
  });
  return { value, stop: () => stop() };
}

const power = first<PowerChange>(listener => app.onPowerChange(listener), "onPowerChange");
const battery = first<BatteryStatus>(listener => app.onBatteryChange(listener), "onBatteryChange");
const network = first<NetworkStatus>(listener => app.onNetworkChange(listener), "onNetworkChange");
const memory = first<MemoryPressure>(listener => app.onMemoryPressure(listener), "onMemoryPressure");
const locale = first<SystemLocale>(listener => app.onLocaleChange(listener), "onLocaleChange");
const screens: unknown[] = [];
const stopScreens = app.onScreensChange((list: unknown) => screens.push(list));
const followed = { power: await power.value, battery: await battery.value, network: await network.value, memory: await memory.value, locale: await locale.value };
console.log(JSON.stringify(followed));
for (const [topic, state] of Object.entries(followed)) assert.equal(state.supported, true, `${topic}: ${JSON.stringify(state)}`);
const formats = followed.locale as Extract<SystemLocale, { supported: true }>;
assert.ok(formats.languages.length > 0 && formats.formatLocale && formats.shortDate && formats.longTime, JSON.stringify(formats));
assert.ok(formats.firstDayOfWeek >= 1 && formats.firstDayOfWeek <= 7);

// One-off reads answer the same.
assert.deepEqual(await app.locale(), followed.locale);
assert.equal((await app.powerState()).supported, true);
assert.equal((await app.battery()).supported, true);
assert.deepEqual(await app.network(), followed.network);

// Following every topic draws nothing while idle.
await Bun.sleep(1000);
const frames = (await app.inspect()).frames;
await Bun.sleep(3000);
assert.equal((await app.inspect()).frames - frames, 0, "a window following every topic drew frames while idle");

for (const list of screens) assert.ok(Array.isArray(list) && list.length > 0, "a screens change lists the monitors");
stopScreens();

// Start at login: an entry of its own, on, read back, off.
const id = `Tarve.Smoke.SystemState.${process.pid}`;
try {
  assert.deepEqual(await app.startAtLogin({ id }), { supported: true, enabled: false });
  assert.deepEqual(await app.setStartAtLogin(true, { id, args: ["--smoke"] }), { supported: true, enabled: true });
  assert.deepEqual(await app.startAtLogin({ id }), { supported: true, enabled: true });
} finally {
  assert.deepEqual(await app.setStartAtLogin(false, { id }), { supported: true, enabled: false });
}

// Keep awake: a display hold and a system hold, released.
const video = app.keepAwake({ display: true, reason: "Tarve smoke" });
const download = app.keepAwake();
assert.deepEqual(await video.result, { supported: true });
assert.deepEqual(await download.result, { supported: true });
await video.release();
await download.release();

for (const watch of [power, battery, network, memory, locale]) watch.stop();
assert.deepEqual(errors, []);
app.close();
await app.closed;
console.log("system state smoke ok");
process.exit(0);
