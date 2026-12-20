// What test/fake-app.tsx must print, from the fake sensors' definition (native/src/fake.rs):
// continuous kinds report every 10 ms from EPOCH (reading n at EPOCH + 10n), on-change kinds a
// fixed sequence.
const EPOCH = 1_700_000_000_000;
const PERIOD = 10;
const at = (n: number) => EPOCH + n * PERIOD;
const fake = (kind: string) => ({ available: true, name: `Fake ${kind}`, vendor: "Tarve" });
const continuous = (kind: string) => ({ ...fake(kind), maxRateHz: 1000 / PERIOD });
const round = (value: number) => Math.round(value * 1e9) / 1e9;
const yaw = (n: number) => [0, 0, round(Math.sin((n * Math.PI) / 360)), round(Math.cos((n * Math.PI) / 360))];

export const EXPECTED = {
  availability: {
    accelerometer: continuous("accelerometer"),
    gyroscope: continuous("gyroscope"),
    magnetometer: continuous("magnetometer"),
    light: fake("light"),
    orientation: continuous("orientation"),
    proximity: fake("proximity"),
    stepCounter: { ...fake("stepCounter"), permission: "ACTIVITY_RECOGNITION" },
    compass: { available: false, reason: "fake: no compass" },
    screenOrientation: fake("screenOrientation"),
  },
  // 50 Hz of a 100 Hz sensor: every other reading; x = n, y = 2n.
  accelerometer: [0, 2, 4, 6].map(n => ({ time: at(n), x: n, y: 2 * n, z: 9.75 })),
  unsubscribed: false,
  gyroscope100: [0, 1, 2, 3].map(n => ({ time: at(n), x: n / 4, y: 0.5, z: 1 })),
  // 25 Hz: every fourth reading, 40 ms and one unit of x (n/4) apart.
  gyroscope25: [0, 1, 2].map(step => ({ after: step * 40, x: step, y: 0.5, z: 1 })),
  magnetometerBatched: true,
  magnetometer: [0, 1].map(n => ({ time: at(n), x: 20, y: n, z: 40 })),
  // A turn of n degrees about the vertical axis: alpha = n.
  orientation: [0, 1, 2].map(n => ({ time: at(n), quaternion: yaw(n), alpha: n, beta: 0, gamma: 0 })),
  light: [10, 20, 30].map((illuminance, n) => ({ time: at(n), illuminance })),
  proximity: [{ time: at(0), distance: 0, near: true }, { time: at(1), distance: 5, near: false }],
  // Behind ACTIVITY_RECOGNITION, which desktops grant at once.
  stepCounter: [100, 101, 102].map((steps, n) => ({ time: at(n), steps })),
  screenOrientation: ["normal", "left-up", "face-up"].map((orientation, n) => ({ time: at(n), orientation })),
  compass: "SensorError: fake: no compass",
  unknownKind: "TypeError: @tarve/plugin-sensors: unknown sensor kind barometer (one of accelerometer, gyroscope, magnetometer, light, orientation, proximity, stepCounter, compass, screenOrientation)",
};

/** Runs `command` with the fake sensors and returns what it printed after `RESULT `. */
export async function runFakeApp(command: string[], env: Record<string, string | undefined> = {}): Promise<unknown> {
  const child = Bun.spawn(command, { env: { ...process.env, ...env, TARVE_SENSORS: "fake" }, stdout: "pipe", stderr: "pipe" });
  const timer = setTimeout(() => child.kill(), 60_000);
  const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  clearTimeout(timer);
  const line = output.split(/\r?\n/).find(text => text.startsWith("RESULT "));
  if (!line) throw new Error(`${command.join(" ")} printed no RESULT (exit ${child.exitCode}):\n${output}\n${errors}`);
  return JSON.parse(line.slice("RESULT ".length));
}
