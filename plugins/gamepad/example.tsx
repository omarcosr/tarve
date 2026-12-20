// Example app of @tarve/plugin-gamepad: every connected controller's buttons and sticks, a rumble
// per controller, and the D-pad (or left stick) moving focus through the buttons, A pressing them.
// Build the library first: `bun plugins/gamepad/scripts/build-native.ts`.
// Run from the repository: `bun packages/core/cli.ts run plugins/gamepad/example.tsx`.
import { Button, Column, Row, Text, Window, createApp } from "@tarve/core";
import gamepad, { STANDARD_BUTTONS, type Gamepad } from "./src/index";

let pads: Gamepad[] = [];
let status = "Starting…";
let pressed = "Press a button below with A, or click it";

function PadView(props: { pad: Gamepad }) {
  const { pad } = props;
  const held = pad.buttons.flatMap((button, index) => button.pressed ? [pad.mapping === "standard" ? STANDARD_BUTTONS[index] : `b${index}`] : []);
  return (
    <Column gap={6} padding={12} style={{ borderWidth: 1, borderColor: "#8884", radius: 8 }}>
      <Text weight={600}>{`#${pad.index} ${pad.name}`}</Text>
      <Text size={12}>{pad.id}</Text>
      <Text size={13}>{`Held: ${held.join(" ") || "nothing"}`}</Text>
      <Text size={13}>{`Axes: ${pad.axes.map(value => value.toFixed(2)).join("  ")}`}</Text>
      <Button
        id={`rumble-${pad.index}`}
        variant="outline"
        disabled={!pad.vibration}
        onClick={async () => {
          const result = await gamepad.client(app).rumble(pad.index, { strongMagnitude: 1, weakMagnitude: 0.6, duration: 400 });
          status = result.supported ? "Rumbled" : `Rumble: ${result.error}`;
          app.update();
        }}
      >{pad.vibration ? "Rumble" : "No motors"}</Button>
    </Column>
  );
}

function Example() {
  return (
    <Window title="Gamepad" width={640} height={520}>
      <Column padding={24} gap={14} flex={1}>
        <Text size={13}>{status}</Text>
        {pads.length ? pads.map(pad => <PadView key={pad.index} pad={pad} />) : <Text>Connect a controller (or press one of its buttons)</Text>}
        <Text size={13}>{pressed}</Text>
        {[0, 1].map(row => (
          <Row key={row} gap={10}>
            {[0, 1, 2].map(column => {
              const name = `Button ${row * 3 + column + 1}`;
              return <Button key={name} id={`grid-${row}-${column}`} onClick={() => { pressed = `${name} pressed`; }}>{name}</Button>;
            })}
          </Row>
        ))}
      </Column>
    </Window>
  );
}

const app = createApp(Example, { plugins: [gamepad] });
await app.ready;
const client = gamepad.client(app);
try {
  await client.subscribe(event => {
    pads = [...pads.filter(pad => pad.index !== event.gamepad.index), ...event.type === "disconnected" ? [] : [event.gamepad]].sort((a, b) => a.index - b.index);
    app.update();
  });
  await client.focusNavigation();
  const { backend } = await client.status();
  status = `Reading controllers through ${backend}`;
} catch (error) {
  status = (error as Error).message;
}
app.update();
await app.closed;
