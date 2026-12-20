// The app scripts/android-smoke.ts drives on an emulator, whose virtual sensors it sets from the
// emulator console. It logs (adb logcat -s tarve:I):
//   tarve-sensors-first-render <state>   app.lifecycle() as the first view renders
//   tarve-sensors-heard <state>          each call of a listener added right after createApp
//   tarve-sensors-availability <json>    what the device has
//   tarve-sensors-idle                   nothing subscribed; waits for Back
//   tarve-sensors-subscribed <json>      each available kind subscribed (or why not)
//   tarve-sensors-reading <kind> <json>  a reading whose values differ from the last one logged
//   tarve-sensors-lifecycle <state>      app.lifecycle() at first, then each change, once the
//                                        plugin paused or resumed its sensors for it
//   tarve-sensors-permission <json>      after the next Back, the answer to a permission prompt
//   tarve-sensors-unsubscribed           after the Back after that
import { Column, Text, Window, createApp, store, type AppHandle } from "@tarve/core";
import sensorsPlugin, { sensorsClient, type SensorKind, type SensorReading, type SensorSubscription } from "../src/index";

const ui = store({ phase: "starting", lines: [] as string[] });
// The first view renders inside createApp, before it returns the handle: the rendering app's slot.
const rendering = () => (globalThis as Record<symbol, AppHandle | undefined>)[Symbol.for("tarve.activeApp")];
let rendered = false;
const app = createApp(() => {
  if (!rendered) {
    rendered = true;
    console.log(`tarve-sensors-first-render ${rendering()?.lifecycle()}`);
  }
  return (
    <Window title="Sensors smoke">
      <Column style={{ padding: 24, gap: 6 }}>
        <Text>{`Sensors: ${ui.phase}`}</Text>
        {ui.lines.map(line => <Text key={line}>{line}</Text>)}
      </Column>
    </Window>
  );
}, { plugins: [sensorsPlugin] });
app.onLifecycleChange(state => console.log(`tarve-sensors-heard ${state}`));
await app.ready;
const sensors = sensorsClient(app);
const back = () => new Promise<void>(resolve => { const off = app.onBack(() => { off(); resolve(); return true; }); });

const availability = await sensors.availability();
console.log(`tarve-sensors-availability ${JSON.stringify(availability)}`);
// The plugin follows the lifecycle from its first call (above), so its listener runs first, and
// the library's calls run in order: this availability answers once its pause or resume ran.
app.onLifecycleChange(state => {
  void sensors.availability().then(() => console.log(`tarve-sensors-lifecycle ${state}`));
});
ui.phase = "idle: press Back";
app.update();
const started = back();
console.log("tarve-sensors-idle");
await started;

const kinds: SensorKind[] = ["accelerometer", "gyroscope", "magnetometer", "light", "proximity", "orientation", "stepCounter"];
const subscriptions: SensorSubscription[] = [];
const subscribed: Record<string, string> = {};
for (const kind of kinds) {
  if (!availability[kind].available) {
    subscribed[kind] = `unavailable: ${availability[kind].reason}`;
    continue;
  }
  let last = "";
  const subscription = await sensors.subscribe(kind, readings => {
    const reading = readings.at(-1)! as SensorReading;
    const { time, ...values } = reading;
    const text = JSON.stringify(values);
    if (text === last) return;
    last = text;
    console.log(`tarve-sensors-reading ${kind} ${JSON.stringify({ ...reading, now: Date.now(), batch: readings.length })}`);
  }, { rateHz: 10, batchMs: 50 }).catch((error: Error) => error);
  if (subscription instanceof Error) subscribed[kind] = `${subscription.name}: ${subscription.message}`;
  else {
    subscriptions.push(subscription);
    subscribed[kind] = "subscribed";
  }
}
ui.phase = "subscribed: press Back for a permission prompt";
ui.lines = Object.entries(subscribed).map(([kind, state]) => `${kind}: ${state}`);
app.update();
const prompt = back();
console.log(`tarve-sensors-subscribed ${JSON.stringify(subscribed)}`);
await prompt;
// A system dialog in front of the activity (the smoke build declares the permission).
const answer = await app.requestPermissions(["ACTIVITY_RECOGNITION"]);
ui.phase = "subscribed: press Back to stop";
app.update();
const stopped = back();
console.log(`tarve-sensors-permission ${JSON.stringify(answer)}`);
await stopped;
await Promise.all(subscriptions.map(subscription => subscription.unsubscribe()));
ui.phase = "unsubscribed";
app.update();
console.log("tarve-sensors-unsubscribed");
