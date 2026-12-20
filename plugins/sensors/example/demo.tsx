// Demo of @tarve/plugin-sensors: what the device has, and the live readings of what you turn on.
// Build the library first: `bun run build:native` in plugins/sensors (Android:
// `bun run build:native:android`). Run: `bun ../../../packages/core/cli.ts run demo.tsx`, or on
// a phone `tarve build demo.tsx --target android-arm64`. With TARVE_SENSORS=fake in the
// environment, the plugin's fake sensors stand in for a machine without any.
import { Button, Column, Row, Text, Window, createApp, store } from "@tarve/core";
import sensorsPlugin, { sensorsClient, type SensorAvailability, type SensorKind, type SensorReading, type SensorSubscription } from "../src/index";

const KINDS: SensorKind[] = ["accelerometer", "gyroscope", "magnetometer", "light", "orientation", "proximity", "stepCounter", "compass", "screenOrientation"];

const state = store({
  availability: undefined as SensorAvailability | undefined,
  latest: {} as Partial<Record<SensorKind, string>>,
  errors: {} as Partial<Record<SensorKind, string>>,
});
const running = new Map<SensorKind, SensorSubscription>();

const format = (reading: SensorReading): string => {
  const { time, ...values } = reading;
  return Object.entries(values)
    .map(([name, value]) => `${name} ${Array.isArray(value) ? value.map(part => part.toFixed(3)).join(", ") : typeof value === "number" ? value.toFixed(2) : String(value)}`)
    .join("  ·  ") + `  (${new Date(time).toLocaleTimeString()})`;
};

async function toggle(kind: SensorKind) {
  const subscription = running.get(kind);
  if (subscription) {
    running.delete(kind);
    await subscription.unsubscribe();
    delete state.latest[kind];
    app.update();
    return;
  }
  try {
    running.set(kind, await sensors.subscribe(kind, readings => {
      state.latest[kind] = format(readings.at(-1)!);
      app.update();
    }, { rateHz: 30, onError: error => { running.delete(kind); state.errors[kind] = error.message; app.update(); } }));
    delete state.errors[kind];
  } catch (error) {
    state.errors[kind] = (error as Error).message;
  }
  app.update();
}

function Demo() {
  return (
    <Window title="Sensors" width={720} height={560}>
      <Column padding={20} gap={10}>
        <Text size={18} weight={600}>@tarve/plugin-sensors</Text>
        {state.availability === undefined ? <Text>Asking the platform…</Text> : KINDS.map(kind => {
          const info = state.availability![kind];
          return (
            <Column key={kind} gap={2}>
              <Row gap={10} align="center">
                <Button variant="outline" disabled={!info.available} onClick={() => toggle(kind)}>{running.has(kind) ? "Stop" : "Start"}</Button>
                <Text weight={600}>{kind}</Text>
                <Text size={12}>{info.available ? [info.name, info.vendor, info.maxRateHz && `${Math.round(info.maxRateHz)} Hz max`].filter(Boolean).join(" · ") : info.reason}</Text>
              </Row>
              {state.latest[kind] ? <Text size={12}>{state.latest[kind]}</Text> : null}
              {state.errors[kind] ? <Text size={12}>{`Error: ${state.errors[kind]}`}</Text> : null}
            </Column>
          );
        })}
      </Column>
    </Window>
  );
}

const app = createApp(Demo, { plugins: [sensorsPlugin] });
const sensors = sensorsClient(app);
await app.ready;
state.availability = await sensors.availability();
app.update();
await app.closed;
