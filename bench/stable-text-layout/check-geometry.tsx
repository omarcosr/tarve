import assert from "node:assert/strict";
import { setTimeout as sleep } from "node:timers/promises";
import { Button, Column, Row, Scroll, Text, Window, createApp } from "@tarve/core";

const prefix = process.env.CAPTURE_PREFIX;
assert(prefix, "CAPTURE_PREFIX names the captures to write");
let label = "Revision 0";
const rows = Array.from({ length: 300 }, (_, id) => id);
function App() {
  return <Window title="Geometry comparison" width={1024} height={760}>
    <Column padding={16} gap={12} flex={1}>
      <Text id="revision">{label}</Text>
      <Scroll id="list" flex={1}><Column style={{ width: "100%" }}>
        {rows.map(id => <Row key={id} style={{ height: 36, shrink: 0 }} gap={12}>
          <Text style={{ flex: 1 }}>Record {id}: native layout and text</Text>
          <Button size="sm">Open</Button>
        </Row>)}
      </Column></Scroll>
    </Column>
  </Window>;
}

const app = createApp(App, { debug: true, renderer: "cpu" });
const errors: string[] = [];
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
const views = [];
try {
  await app.ready;
  for (const [index, next] of [
    "Revision 9",
    "Revision 10",
    "Revision 341",
    "This text should wrap and increase the height. ".repeat(25).trimEnd(),
    "Revision 5",
    "Revision 506",
  ].entries()) {
    if (index === 2) {
      app.debug({ type: "resize", width: 440, height: 540 });
      await sleep(150);
    }
    label = next;
    app.update();
    app.flush();
    await sleep(40);
    await app.capture(`${prefix}-${index}.png`);
    const { nodes, width, height } = await app.inspect();
    const box = nodes.find(node => node.id === "revision")!;
    assert.equal(box.text, label);
    views.push({ width, height, box, nodes });
  }
  assert(views[3]!.box.height > views[2]!.box.height, "The long text must take a different layout path");
  assert.notEqual(views[0]!.width, views[2]!.width, "The viewport must resize");
  assert.deepEqual(errors, []);
  console.log(JSON.stringify(views));
} finally {
  app.close();
  await app.closed;
}
