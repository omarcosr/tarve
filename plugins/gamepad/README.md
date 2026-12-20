# @tarve/plugin-gamepad

Game controllers for Tarve apps: connect and disconnect events, a snapshot per controller in the
[W3C Gamepad](https://w3c.github.io/gamepad/) "standard" layout, deadzones, rumble, several
controllers at once, and an opt-in focus navigation (the D-pad or left stick moves focus, LB and RB
go along the Tab order, A presses the focused control, B cancels).

```tsx
import { createApp } from "@tarve/core";
import gamepad, { STANDARD_BUTTONS } from "@tarve/plugin-gamepad";

const app = createApp(View, { plugins: [gamepad] });
const pads = gamepad.client(app);

const stop = await pads.subscribe(event => {
  if (event.type === "connected") console.log(event.gamepad.id);
  if (event.type === "input" && event.gamepad.buttons[0]!.pressed && !event.previous.buttons[0]!.pressed) {
    pads.rumble(event.gamepad.index, { strongMagnitude: 0.8, weakMagnitude: 0.4, duration: 250 });
  }
});
const stopNavigation = await pads.focusNavigation(); // opt-in
```

`plugins/gamepad/example.tsx` shows every connected controller, a rumble button for each and a grid
of buttons to move through with the D-pad.

## API

`gamepad.client(app)` (each call returns a promise, as plugin commands do):

| Call | What |
| --- | --- |
| `subscribe(listener, { deadzone?, pressThreshold? })` | Starts reading controllers and returns the unsubscribe. `listener` gets `{ type: "connected" }` (also for controllers connected before), `{ type: "disconnected" }` and `{ type: "input", gamepad, previous }` (at most once per animation frame, only when something changed past the deadzone and threshold). |
| `getGamepads(options?)` | The connected controllers while something subscribes; `[]` otherwise. |
| `rumble(index, { strongMagnitude?, weakMagnitude?, leftTrigger?, rightTrigger?, duration? })` | Runs the motors (W3C `dual-rumble`, and `trigger-rumble` on Windows). `duration` in ms, default 200, at most 65535; 0 stops. Answers `{ supported, error? }`. |
| `focusNavigation({ gamepad?, stickThreshold?, repeatDelay?, repeatInterval?, activateButton?, cancelButton?, previousButton?, nextButton? })` | Opt-in: the D-pad or left stick moves keyboard focus (`app.navigateFocus`), repeating while held (400 ms, then every 120 ms, on the frame clock). An open menu or Select takes it as its arrow keys; a focused control moves with it only along its own axis and up to its end (a slider a step, a text caret a character); in a group (radio buttons, tabs, toggle groups, a Calendar's days, a TreeView, a NavigationMenu's triggers and open links) focus goes to the nearest member that way on screen, without wrapping; a tree item opens on right and closes on left; a control's `onKeyDown` never gets it; otherwise focus moves to the nearest control that way on screen, and a scroll area showing none that way yet scrolls on first; a scroll area showing no control (a page of text) takes focus itself, with the theme's focus ring inside it, and scrolls to its end before focus leaves it, so a controller always gets out of a control and reaches what scrolls. LB and RB (buttons 4 and 5) go to the previous and next control of the Tab order as Shift+Tab and Tab, A (button 0) presses the focused control as Enter does (it opens a Select), B (button 1) acts as Escape; each button option takes another standard button index, or `null` for none. Returns the stop. |
| `status()` | `{ supported, backend, error? }`: `backend` is `"windows.gaming.input"`, `"xinput"`, `"evdev"` or `"android"` while subscribed, `null` before. |

A `Gamepad` has `id` (the name, `STANDARD GAMEPAD` and the USB ids, as browsers write it), `index`
(the lowest free slot when it connected, kept until it disconnects), `name`, `vendorId`,
`productId`, `connected`, `mapping` (`"standard"`, or `""` for a controller whose layout is unknown:
then `buttons` and `axes` are the device's own), `timestamp`, `buttons` (`{ pressed, touched, value }`,
in `STANDARD_BUTTONS` order: `a b x y leftShoulder rightShoulder leftTrigger rightTrigger back start
leftStick rightStick dpadUp dpadDown dpadLeft dpadRight guide`), `axes` (`leftX leftY rightX rightY`,
-1 to 1, down and right positive) and `vibration` (it has motors `rumble` drives).

**Deadzone** (default 0.1): a standard stick is radial (both of its axes together) and scaled, so
its value starts from 0 at the edge of the zone instead of jumping; axes of a non-standard
controller each get it on their own. `pressThreshold` (default 0.12) decides when an analog button,
a trigger, counts as pressed. Each subscriber has its own.

**Short presses**: on Linux and Android a press released before the next frame still shows, pressed
in that frame and released in the one after. Windows reads each controller's state once a frame
(Windows.Gaming.Input and XInput keep no history), so a press shorter than a frame can go unseen.

**Rumble** stops when its duration is up, when another rumble of the same controller replaces it,
and when the last subscriber leaves (or the app closes) mid-rumble.

## Cost

Nothing loads at startup: the native library opens on the first `subscribe` or
`focusNavigation`, and the last unsubscribe stops every thread, notification and controller handle.
While subscribed, the library tells JavaScript when something changed (`tarve_plugin_emit` on
`gamepad.wake`, once until the next poll) and JavaScript reads every controller in one call on its
next animation frame (`app.requestAnimationFrame`), so no thread spins and an idle app draws no
frames. Windows.Gaming.Input and XInput have no input notification: there the app polls on every
frame while a controller is connected (and, with XInput, while subscribed), and asks for no frames
while none is.

## Platforms

| Platform | Backend | Notes |
| --- | --- | --- |
| Windows | Windows.Gaming.Input; XInput where it cannot be activated | Windows.Gaming.Input lists every controller (Xbox ones in the standard layout, with the trigger motors; others raw), with names and USB ids, and says when one connects or goes. XInput is only the fallback (Windows Server Core has no Windows.Gaming.Input): four Xbox-compatible controllers, no names or ids, no connection events. Windows gives Windows.Gaming.Input's readings only to the app whose window is in the foreground: in the background, controllers read at rest (as in browsers, which give the Gamepad API only to the focused page). |
| Linux | evdev | `/dev/input/event*` read on a thread blocked in `poll`, new devices seen through inotify. The standard layout comes from SDL's [GameControllerDB](https://github.com/mdqinc/SDL_GameControllerDB) (bundled, zlib license: `native/gamecontrollerdb.LICENSE`; refresh with `bun plugins/gamepad/scripts/update-gamecontrollerdb.ts`), else from the kernel's gamepad codes (`BTN_SOUTH`…, `ABS_X`…) for a controller the database does not know. Rumble through force feedback (`FF_RUMBLE`) where the device node is writable. The user needs read access to the event nodes (the `input` group, or the uaccess rule distributions give game controllers). |
| Android | the activity's own input | Key and motion events of devices with the gamepad or joystick source, mapped as Chrome on Android maps them, from the input queue Tarve's runtime already reads (the plugin observes it before the runtime handles them); names, ids and vibrators from `InputDevice`, rumble through its vibrators (`VIBRATE`, which the plugin's package.json adds to the app's manifest). Android also hands a controller's D-pad keys to the app as arrow keys; while `focusNavigation` follows a controller (the one at `gamepad`, or every one), its D-pad keys reach only the plugin, so the D-pad moves focus once; other controllers' still reach the app as arrow keys. Runs with Tarve's own Android runtime; under `--runtime bun` the app runs in another process and `subscribe` rejects. |
| macOS | none | Not a published Tarve target: `status()` answers `{ supported: false }` and `subscribe`/`focusNavigation` reject with `GamepadUnsupportedError`. |

## Building the native library

The package ships `native/<target>/` libraries; from a checkout, build the host's with
`bun plugins/gamepad/scripts/build-native.ts` (or name targets: `win32-x64`, `linux-x64`,
`android-arm64`, `android-x64`; Android needs cargo-ndk). `tarve build` embeds the library in an
executable, and an Android build packs it into the APK.

## Tests

- `bun test plugins/gamepad`: the poll record, deadzones, the frame pacing (no poll before a wake
  or while idle), slots, rumble and focus navigation (with whose D-pad keys it takes), against a
  fake library and a controlled frame clock.
- `cargo test --manifest-path plugins/gamepad/native/Cargo.toml --lib`: the SDL mapping parser and
  database, the record encoding, short presses, the Android key map and D-pad keys taken (on every
  platform), and per platform the evdev key map and short presses (Linux) and the rumble stops'
  thread (Windows).
- `cargo test --manifest-path plugins/gamepad/native/Cargo.toml --test virtual_pad -- --ignored`:
  a virtual controller end to end (connects, input, rumble reaching it, a rumble stopped by
  unsubscribing, disconnects) — ViGEmBus on Windows (not installed by the test), `/dev/uinput` on
  Linux (root, or write access to it).
