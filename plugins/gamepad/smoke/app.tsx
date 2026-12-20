// The app plugins/gamepad/smoke/smoke.ts drives with a virtual controller: it prints what the
// plugin tells it, one line each (`rest` when the controller is let go), and closes when the
// controller disconnects. Its two buttons are one roving group, as a toolbar's: an arrow key
// moves between them, so a D-pad press that also reached the app as an arrow key (Android) would
// move focus twice.
import { Pressable, Row, Text, Window, createApp } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import gamepad, { type Gamepad } from "../src/index";
import { STEP_MS } from "./steps";

const say = (line: string) => console.log(line);
const atRest = (pad: Gamepad) => pad.buttons.every(button => !button.pressed) && pad.axes.every(axis => axis === 0);

function View() {
  return (
    <Window title="Gamepad smoke" width={360} height={140}>
      {/* A navigation row, as core's NavigationMenu builds one (Row's props leave `control` out). */}
      {jsx(Row, {
        id: "sides",
        padding: 24,
        gap: 16,
        control: { role: "navigation", orientation: "horizontal" },
        children: ["left", "right"].map(side => (
          <Pressable key={side} id={side} padding={12} focusable rovingGroup control={{ role: "button", label: side }} onFocus={() => say(`focus ${side}`)} onClick={() => say(`click ${side}`)}>
            <Text>{side}</Text>
          </Pressable>
        )),
      })}
    </Window>
  );
}

const app = createApp(View, { plugins: [gamepad] });
await app.ready;
say(`window ${app.nativeHandle()}`);
const pads = gamepad.client(app);
await pads.subscribe(event => {
  const pad = event.gamepad;
  if (event.type === "connected") {
    const ids = `${pad.vendorId.toString(16)}:${pad.productId.toString(16)}`;
    say(`connected ${pad.index} ${pad.mapping} ${ids} buttons=${pad.buttons.length} axes=${pad.axes.length} vibration=${pad.vibration}`);
  } else if (event.type === "disconnected") {
    say(`disconnected ${pad.index}`);
    app.close();
  } else {
    if (pad.buttons[3]!.pressed && !event.previous.buttons[3]!.pressed) {
      // Y: rumble the controller.
      void pads.rumble(pad.index, { strongMagnitude: 1, weakMagnitude: 0.5, duration: 300 }).then(result => say(`rumble ${JSON.stringify(result)}`));
    }
    if (atRest(pad) && !atRest(event.previous)) say("rest");
  }
});
// A press held through a slow step never repeats: each step's line comes from its own press.
await pads.focusNavigation({ repeatDelay: 2 * STEP_MS });
say(`watching ${(await pads.status()).backend}`);
await app.closed;
