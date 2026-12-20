// The smoke on Android: smoke/app.tsx as an APK on an emulator or device, with a virtual controller
// that Android's own `uinput` shell command registers (Android 12 and later), driven through the
// same steps as smoke.ts; the rumble shows as the controller's force feedback playing. Its D-pad
// is keys, as many Android controllers' is: Android hands them to the app as arrow keys too, which
// must not move focus a second time.
// Pick the device with --device or ANDROID_SERIAL. Build the APK first:
//   bun plugins/gamepad/scripts/build-native.ts android-x64
//   bun packages/core/cli.ts build plugins/gamepad/smoke/app.tsx --target android-x64 --name GamepadSmoke --app-id dev.tarve.gamepadsmoke --outfile work/gamepad-smoke/GamepadSmoke.apk
//   bun plugins/gamepad/smoke/android.ts [--device <serial>] [--apk work/gamepad-smoke/GamepadSmoke.apk]
import { parseArgs } from "node:util";
import { Lines, exited, steps, type PadState } from "./steps";

const { values } = parseArgs({ options: { device: { type: "string" }, apk: { type: "string", default: "work/gamepad-smoke/GamepadSmoke.apk" } } });
const serial = values.device ?? process.env.ANDROID_SERIAL;
const target = serial ? ["-s", serial] : [];
const PACKAGE = "dev.tarve.gamepadsmoke";
/** What app.tsx prints; the runtime's own lines under the same tag are not the app's. */
const APP_LINE = /^(window|watching|connected|disconnected|focus|click|rumble) /;

/** A wedged adb or emulator fails the run here instead of holding the emulator. */
function adb(args: string[], timeout = 30_000): string {
  const run = Bun.spawnSync(["adb", ...target, ...args], { stdout: "pipe", stderr: "pipe", timeout });
  if (run.exitedDueToTimeout) throw new Error(`adb ${args.join(" ")}: no answer within ${timeout} ms`);
  if (run.exitCode !== 0) throw new Error(`adb ${args.join(" ")}: ${run.stderr.toString() || run.stdout.toString()}`);
  return run.stdout.toString();
}

// Linux input codes, which Android's Generic.kl maps (no layout file names this test USB id):
// BTN_A… as BUTTON_A…, KEY_UP/LEFT/RIGHT/DOWN as DPAD_UP….
const EV_SYN = 0, EV_KEY = 1, EV_ABS = 3, EV_FF = 0x15;
const BTN_A = 0x130, BTN_Y = 0x134;
const KEY_UP = 103, KEY_LEFT = 105, KEY_RIGHT = 106, KEY_DOWN = 108;
const ABS_X = 0x00;
const stick = { minimum: -32768, maximum: 32767, fuzz: 16, flat: 128, resolution: 0 };
const trigger = { minimum: 0, maximum: 255, fuzz: 0, flat: 0, resolution: 0 };
const REGISTER = {
  id: 1,
  command: "register",
  name: "Tarve Virtual Pad",
  // pid.codes' test id.
  vid: 0x1209,
  pid: 0x0001,
  bus: "usb",
  // UI_SET_EVBIT first (100), then UI_SET_KEYBIT (101), UI_SET_ABSBIT (103), UI_SET_FFBIT (107).
  configuration: [
    { type: 100, data: [EV_KEY, EV_ABS, EV_FF] },
    { type: 101, data: [0x130, 0x131, 0x133, 0x134, 0x136, 0x137, 0x13a, 0x13b, 0x13c, 0x13d, 0x13e, KEY_UP, KEY_LEFT, KEY_RIGHT, KEY_DOWN] },
    { type: 103, data: [0x00, 0x01, 0x02, 0x03, 0x04, 0x05] },
    { type: 107, data: [0x50] },
  ],
  ff_effects_max: 1,
  abs_info: [
    ...[0x00, 0x01, 0x03, 0x04].map(code => ({ code, info: { value: 0, ...stick } })),
    ...[0x02, 0x05].map(code => ({ code, info: { value: 0, ...trigger } })),
  ],
};

adb(["install", "-r", values.apk], 120_000);
adb(["shell", "am", "force-stop", PACKAGE]);
adb(["logcat", "-c"]);
const logcat = Bun.spawn(["adb", ...target, "logcat", "-v", "raw", "-s", "tarve:I"], { stdout: "pipe", stderr: "inherit" });
const uinput = Bun.spawn(["adb", ...target, "shell", "uinput", "-"], { stdin: "pipe", stdout: "pipe", stderr: "inherit" });
// `uinput` answers with JSON objects one after another.
const pad = new Lines("uinput", uinput.stdout, "}");
const app = new Lines("app", logcat.stdout);
const tell = (command: object) => {
  uinput.stdin.write(JSON.stringify(command));
  void uinput.stdin.flush();
};
let syncs = 0;
try {
  tell(REGISTER);
  adb(["shell", "monkey", "-p", PACKAGE, "-c", "android.intent.category.LAUNCHER", "1"]);
  const printed = await steps(app, {
    async set(state: PadState) {
      const token = `set-${++syncs}`;
      const x = Math.round((state.stickX ?? 0) * 32767);
      tell({ id: 1, command: "inject", events: [EV_KEY, BTN_A, Number(!!state.a), EV_KEY, BTN_Y, Number(!!state.y), EV_KEY, KEY_RIGHT, Number(!!state.dpadRight), EV_ABS, ABS_X, x, EV_SYN, 0, 0] });
      tell({ id: 1, command: "sync", syncToken: token });
      await pad.next(`inject ${token}`, record => record.includes(`"syncToken":"${token}"`));
    },
    played: () => pad.next("the controller plays the rumble", record => record.includes('"reason":"vibrating"') && record.includes('"status":1')).then(() => "vibrating"),
    async unplug() {
      // The end of its input unregisters the device.
      uinput.stdin.end();
      await exited(uinput, "uinput");
    },
  });
  const extra = app.unexpected().filter(line => APP_LINE.test(line));
  if (extra.length) throw new Error(`the app printed more than the steps took: ${JSON.stringify(extra)}`);
  console.log(`android: ${printed.join(" | ")}`);
} finally {
  uinput.kill();
  logcat.kill();
  adb(["shell", "am", "force-stop", PACKAGE]);
}
