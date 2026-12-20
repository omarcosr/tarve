# @tarve/plugin-sensors

Motion and environment sensors for [Tarve](https://github.com/omarcosr/tarve) apps on Android, Windows and Linux: accelerometer, gyroscope, magnetometer, ambient light, device orientation (quaternion and Euler angles), proximity, step counter, compass and screen orientation, each where the platform has it.

```tsx
import { createApp } from "@tarve/core";
import sensorsPlugin, { sensorsClient } from "@tarve/plugin-sensors";

const app = createApp(View, { plugins: [sensorsPlugin] });
const sensors = sensorsClient(app);

const { accelerometer } = await sensors.availability();
if (accelerometer.available) {
  const tilt = await sensors.subscribe("accelerometer", readings => {
    const { x, y, z, time } = readings.at(-1)!;   // m/s², time in ms since the epoch
    app.update();
  }, { rateHz: 30 });
  // later
  await tilt.unsubscribe();
}
```

## API

- `sensorsClient(app)` → `{ availability(), subscribe(kind, listener, options?) }`, typed per kind (`app.invoke("sensors.subscribe", …)` is the same command).
- `createSensorsPlugin({ background = "pause" })`: the plugin with options (see below); the default export is `createSensorsPlugin()`.
- `availability()` → for every kind `{ available, reason?, name?, vendor?, maxRateHz?, permission?, unit? }`. `reason` says why a kind is missing; `permission` names the Android permission `subscribe` asks for first.
- `subscribe(kind, listener, { rateHz = 60, batchMs = 100, onError? })` → `{ kind, active, unsubscribe() }`. Rejects with a `SensorError` (`kind`, `permission`) when the device has no such sensor or the user denied its permission.
  - `rateHz` applies to the continuous sensors (accelerometer, gyroscope, magnetometer, orientation): the sensor runs at the fastest rate any subscription asks for, within what it and the platform allow, and each subscription gets about its own rate. The other kinds report every change.
  - `listener` gets the readings in order, a batch at a time: once a reading has arrived it waits at most `batchMs` (0: at once) to travel with later ones, so 200 Hz reaches JavaScript as at most 10 deliveries a second by default. Subscriptions with the same `batchMs` travel in one delivery; one with a shorter `batchMs` does not hurry the others. On Android a sensor with a hardware queue may hold readings back for the shortest `batchMs` subscribed (hardware batching, which lets the processor sleep; sensors without one, such as fused rotation vectors, report at once), so there a reading can reach the listener up to twice `batchMs` after it was measured.
  - Every reading has `time` in milliseconds since the Unix epoch. On Android it is when the sensor measured it (the sensor's clock, time since boot), on Linux when it arrived (iio-sensor-proxy sends no time; read on CLOCK_BOOTTIME, which keeps counting through a suspend), on Windows the reading's `PerformanceCount` (the performance counter): each placed on the wall clock once per process, so a change of the system clock does not move them and every kind, and every resume, shares one timeline. Windows readings without a `PerformanceCount` (proximity, step counter, screen orientation, and sensors that do not report one) carry the `Timestamp` Windows puts on them, on the system clock.
  - `onError` hears that a sensor stopped on its own (its service went away, or it could not start again when the app became active again); the subscription has ended. Without it the error goes to `createApp`'s `onError` (`source: "plugin"`). A sensor that fails before `subscribe` resolved rejects it instead.

| Kind | Reading | Android | Windows | Linux |
| --- | --- | --- | --- | --- |
| `accelerometer` | `x, y, z` m/s², gravity included | ✓ | ✓ | — |
| `gyroscope` | `x, y, z` rad/s | ✓ | ✓ | — |
| `magnetometer` | `x, y, z` µT | ✓ | ✓ | — |
| `light` | `illuminance` lux (`availability().light.unit` otherwise) | ✓ | ✓ | ✓ |
| `orientation` | `quaternion [x, y, z, w]`, `alpha`, `beta`, `gamma` degrees | ✓ (rotation vector) | ✓ | — |
| `proximity` | `distance` cm or null, `near` or null | ✓ (distance) | ✓ | ✓ (near) |
| `stepCounter` | `steps` | ✓ (`ACTIVITY_RECOGNITION` on Android 10+) | ✓ (pedometer) | — |
| `compass` | `heading` degrees from magnetic north | — (use `orientation`) | ✓ | — (geoclue only) |
| `screenOrientation` | `orientation`: `normal`, `upside-down`, `left-up`, `right-up`, `face-up`, `face-down`, `unknown` | — | ✓ | ✓ (from the accelerometer) |

Axes are Android's on every platform: x to the right of the screen, y up it, z out of it; flat on a table the accelerometer reads z ≈ +9.81. Windows' g and degrees per second are converted. `orientation` is the rotation from the device to the earth frame (x east, y north, z up); `alpha`, `beta`, `gamma` are the same rotation as DOM `DeviceOrientationEvent` angles (Z, then X′, then Y″), also available as `quaternionToEuler([x, y, z, w])`.

- **Android**: the NDK sensor manager (`ASensorManager`, what `SensorManager` uses), a looper thread per sensor in use. The step counter needs `ACTIVITY_RECOGNITION` from Android 10, which the plugin does not add to every app's manifest: an app that uses the step counter declares it in its own package.json (`"tarve": { "android": { "permissions": ["ACTIVITY_RECOGNITION"] } }`, or `tarve build --permission ACTIVITY_RECOGNITION`), and `subscribe` asks for it through the app's permission flow (`app.requestPermissions`). Undeclared, Android denies it at once and `subscribe` rejects saying so.
- **Windows**: `Windows.Devices.Sensors`; readings arrive on Windows' thread pool. The step counter adds up Windows' walking, running and unknown step counts, starting from those it has when the subscription starts.
- **Linux**: [iio-sensor-proxy](https://gitlab.freedesktop.org/hadess/iio-sensor-proxy) on the system bus (`net.hadess.SensorProxy`): it claims a sensor while subscribed (the proxy only polls claimed sensors) and reports each change. Its accelerometer gives the screen orientation only; raw motion readings are not on its bus, and its compass is for geoclue only (its D-Bus policy), so `compass` is unavailable. A restarted iio-sensor-proxy is claimed again: a sensor waits up to 10 seconds for a new process to take its bus name, and once none has, its subscriptions end through `onError`. Without the service, `availability()` says `iio-sensor-proxy is not running`.
- **macOS** (and any target without the library): `availability()` reports every kind unavailable with the reason, and `subscribe` rejects.

Nothing runs until it is asked for: the library opens at the first `availability()` or `subscribe`, a sensor runs only while a subscription wants it, and one thread batches readings only while anything is subscribed. When the app closes, every sensor and thread stops before the library is unloaded.

By default nothing runs while the app is not active either: while `app.lifecycle()` is not `"active"` (on Android `"inactive"` from the activity's pause, such as when a permission prompt covers it, and `"background"` from its stop, such as after Home) every sensor and the batching thread stop. Subscriptions stay active and get no readings until the app is active again, when their sensors start again; readings not delivered yet when it paused are dropped. Desktops report `"active"` for now, so there sensors keep running in a minimized window.

An app that keeps working in the background (it holds `app.keepAlive`, say to count steps) installs the plugin with `background: "run"`, and its sensors keep running whatever the lifecycle:

```tsx
import { createSensorsPlugin } from "@tarve/plugin-sensors";

const app = createApp(View, { plugins: [createSensorsPlugin({ background: "run" })] });
```

`createSensorsPlugin({ background: "pause" })` is the default export.

## Testing without sensors

`TARVE_SENSORS=fake` in the app's environment replaces the platform's sensors with deterministic ones (every kind but `compass`; continuous kinds at 100 Hz from a fixed epoch; see `native/src/fake.rs`), through the same subscriptions, batches and events, on Bun, Node.js and txiki.js.

## Building

The package ships the native library per target (`tarve.native` in package.json; `tarve build` embeds the one for the build target, Android builds pack it into the APK). From a checkout:

```sh
bun run build:native            # this machine's library (cargo build --release)
bun run build:native:android    # android-arm64 and android-x64 (cargo-ndk)
bun test                        # TypeScript tests; test/fake-app.test.ts needs both libraries and fails without them
cargo test --manifest-path native/Cargo.toml   # native tests (Linux: needs dbus-daemon)
```

`bun run smoke:plugin-sensors` (from the repository root) runs `test/fake-app.tsx` on Bun and as Node.js and txiki.js executables; `bun plugins/sensors/scripts/android-smoke.ts` drives an emulator's virtual sensors from its console and checks the readings, that no sensor is held while nothing is subscribed or the app is not active (Home: `inactive`, then `background`; a permission prompt in front: `inactive` only), and that readings resume when the app is active again. `example/demo.tsx` lists the sensors and shows live readings.
