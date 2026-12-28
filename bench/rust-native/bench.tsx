// bench/rust-native's scenes in TSX (the screen and the measures: harness/src/meter/scenes.rs).
// SCENE=counter|list|update|keyed|virtual. It answers "frames" on stdin with `@frames <n>`: frames
// native presented since it was last asked (the meter asks for the idle frames, and after an input
// that did not show).
import { Button, Column, Row, Scroll, Text, View, VirtualList, Window, createApp, type Child } from "@tarve/core";

const ROWS = 2000;
const APPENDED = 1000;
const VIRTUAL_ROWS = 100_000;
const scene = process.env.SCENE ?? "counter";

const label = (i: number) => `Record ${i}: native layout and text`;
const marker = (tick: number) => (tick === 0 ? "#ff00ff" : tick % 2 ? "#00ff00" : "#0000ff");
const row = (i: number, text = label(i)) => (
  <Row key={i} style={{ width: "100%", height: 36, shrink: 0 }} gap={12}><Text style={{ flex: 1 }}>{text}</Text><Button size="sm">Open</Button></Row>
);
const button = (text: string, onClick: () => void) => <Button style={{ width: 120, height: 32 }} onClick={onClick}>{text}</Button>;
const page = (top: Child, content: Child) => (
  <Window title="bench" width={1024} height={760}>
    <Column flex={1} style={{ background: "#ffffff" }}>
      <Row style={{ height: 48, shrink: 0 }}>{top}</Row>
      {content}
    </Column>
  </Window>
);
const magenta = <View style={{ width: 48, height: 48, background: "#ff00ff" }} />;
const spacer = (width: number) => <View style={{ width }} />;

let count = 0;
let tick = 0;
let next = ROWS;
let rows = Array.from({ length: ROWS }, (_, i) => i);
const take = (n: number) => Array.from({ length: n }, () => next++);
const items = scene === "virtual" ? Array.from({ length: VIRTUAL_ROWS }, (_, i) => i) : [];
let offset = 0;

function Bench() {
  switch (scene) {
    case "list":
    case "update":
      return page(
        <>{magenta}{spacer(16)}{button("Update", () => { tick++; })}</>,
        <Scroll id="list" flex={1}><Column>
          {Array.from({ length: ROWS }, (_, i) => (i === 1 && tick ? row(1, `${label(1)} ${tick}`) : row(i)))}
        </Column></Scroll>,
      );
    case "keyed":
      return page(
        <>
          <View style={{ width: 48, height: 48, background: marker(tick) }} />
          {spacer(16)}{button("Replace", () => { rows = take(ROWS); tick++; })}
          {spacer(8)}{button("Reverse", () => { rows = rows.toReversed(); tick++; })}
          {spacer(8)}{button("Append", () => { rows = rows.concat(take(APPENDED)); tick++; })}
        </>,
        <Scroll id="list" flex={1}><Column>{rows.map(id => row(id))}</Column></Scroll>,
      );
    case "virtual":
      return page(magenta,
        <VirtualList id="list" items={items} itemHeight={36} overscan={4} offset={offset} keyForItem={i => i} renderItem={i => row(i)}
          onScroll={value => { offset = value; }} style={{ flex: 1 }} />);
    default:
      return page(
        <>{magenta}{spacer(16)}{button("Increment", () => { count++; })}</>,
        <Row style={{ height: 36, shrink: 0 }}><Text>Count: {count}</Text></Row>,
      );
  }
}

const app = createApp(Bench);
let pending = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", async (chunk: string) => {
  pending += chunk;
  let end: number;
  while ((end = pending.indexOf("\n")) >= 0) {
    const line = pending.slice(0, end).trim();
    pending = pending.slice(end + 1);
    if (line !== "frames") continue;
    const stats = await app.stats({ reset: true });
    console.log(`@frames ${stats.native.phases?.present.count ?? "null"}`);
  }
});
await app.closed;
process.exit(0);
