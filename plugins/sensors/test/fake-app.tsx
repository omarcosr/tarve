// The whole path with the fake sensors (TARVE_SENSORS=fake, native/src/fake.rs): the plugin's
// library on its own threads → tarve_plugin_emit → the app's event loop → ctx.events → the
// listener. Prints one `RESULT <json>` line. Run by test/fake-app.test.ts under Bun and by
// scripts/runtime-smoke.ts under Bun and as Node.js and txiki.js executables, which must print
// the same.
import { Window, createApp } from "@tarve/core";
import sensorsPlugin, { sensorsClient, type SensorKind, type SensorReadings, type SubscribeOptions } from "../src/index";

const app = createApp(() => <Window title="sensors" />, { headless: true, renderer: "cpu", plugins: [sensorsPlugin] });
await app.ready;
const sensors = sensorsClient(app);
const result: Record<string, unknown> = {};

/** The first `count` readings of a subscription, and how many deliveries they took. */
async function take<K extends SensorKind>(kind: K, count: number, options: SubscribeOptions = {}) {
  const readings: SensorReadings[K][] = [];
  const sizes: number[] = [];
  let enough!: () => void;
  const done = new Promise<void>(resolve => { enough = resolve; });
  const timer = setTimeout(() => enough(), 5000);
  const subscription = await sensors.subscribe(kind, batch => {
    sizes.push(batch.length);
    readings.push(...batch);
    if (readings.length >= count) enough();
  }, options);
  await done;
  clearTimeout(timer);
  await subscription.unsubscribe();
  return { readings: readings.slice(0, count), deliveries: sizes, active: subscription.active };
}

const round = (value: number) => Math.round(value * 1e9) / 1e9;

result.availability = await sensors.availability();
const accelerometer = await take("accelerometer", 4, { rateHz: 50, batchMs: 0 });
result.accelerometer = accelerometer.readings;
result.unsubscribed = accelerometer.active;
// Two rates of one sensor at once: each subscription gets its own. The second joins a running
// sensor, at whichever reading comes next: its spacing and values are what is fixed.
const [fast, slow] = await Promise.all([take("gyroscope", 4, { rateHz: 100, batchMs: 0 }), take("gyroscope", 3, { rateHz: 25, batchMs: 0 })]);
result.gyroscope100 = fast.readings;
result.gyroscope25 = slow.readings.map(reading => ({ after: reading.time - slow.readings[0]!.time, x: reading.x - slow.readings[0]!.x, y: reading.y, z: reading.z }));
// Batches: at 100 Hz with 100 ms batches, the first delivery carries several readings.
const batched = await take("magnetometer", 12, { rateHz: 100, batchMs: 100 });
result.magnetometerBatched = batched.deliveries[0]! > 1;
result.magnetometer = batched.readings.slice(0, 2);
result.orientation = (await take("orientation", 3, { rateHz: 100, batchMs: 0 })).readings.map(reading => ({
  time: reading.time, quaternion: reading.quaternion.map(round), alpha: round(reading.alpha), beta: round(reading.beta), gamma: round(reading.gamma),
}));
// On-change sensors deliver every change, whatever the rate.
result.light = (await take("light", 3, { rateHz: 1, batchMs: 0 })).readings;
result.proximity = (await take("proximity", 2, { batchMs: 0 })).readings;
result.stepCounter = (await take("stepCounter", 3, { batchMs: 0 })).readings;
result.screenOrientation = (await take("screenOrientation", 3, { batchMs: 0 })).readings;
result.compass = await sensors.subscribe("compass", () => {}).then(() => "subscribed", (error: Error) => `${error.name}: ${error.message}`);
result.unknownKind = await sensors.subscribe("barometer" as SensorKind, () => {}).then(() => "subscribed", (error: Error) => `${error.name}: ${error.message}`);

console.log(`RESULT ${JSON.stringify(result)}`);
app.close();
await app.closed;
process.exit(0);
