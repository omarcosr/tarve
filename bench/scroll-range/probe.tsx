import { setTimeout as sleep } from "node:timers/promises";
import { Button, Column, Row, Scroll, Text, Window, createApp, type Renderer } from "@tarve/core";

const rowCount = Number(process.env.ROWS ?? 10_000);
const rows = Array.from({ length: rowCount }, (_, i) => i);
function App() {
  return <Window title="Tarve scroll probe" width={1024} height={760}>
    <Column padding={16} gap={12} flex={1}>
      <Text>{rowCount} rows</Text>
      <Scroll id="list" flex={1}><Column style={{ width: "100%" }}>
        {rows.map(i => <Row key={i} style={{ width: "100%", height: 36, shrink: 0 }}>
          <Row flex={1} gap={12}>
            <Text style={{ flex: 1 }}>Record {i}: native layout and text</Text>
            <Button size="sm">Open</Button>
          </Row>
        </Row>)}
      </Column></Scroll>
    </Column>
  </Window>;
}

const start = performance.now();
const app = createApp(App, { debug: true, renderer: (process.env.R ?? "auto") as Renderer });
const errors: string[] = [];
let maxScroll = 0;
app.onEvent(event => {
  if (event.type === "error") errors.push(event.message);
  if (event.type === "scroll" && event.id === "list") maxScroll = Math.max(maxScroll, event.offset);
});
const mark = async (name: string) => { console.log(`@mark ${name}`); await sleep(350); };
const result: Record<string, unknown> = { rowCount };
try {
  await app.ready;
  let init = await app.inspect();
  while (!init.frames) { await sleep(5); init = await app.inspect(); }
  result.firstFrameMs = Math.round(performance.now() - start);
  await sleep(2300);
  await mark("idle-start");
  const before = await app.inspect();
  await sleep(1300);
  await mark("idle-end");
  const idleEnd = await app.inspect();
  result.idleFrames = idleEnd.frames - before.frames;
  result.nodes = idleEnd.nodes.length;
  const list = idleEnd.nodes.find(n => n.id === "list")!;
  result.scrollMax = list.scrollMax;
  app.debug({ type: "input", action: "move", x: list.x + 60, y: list.y + 60 });
  await mark("busy-start");
  await app.stats({ reset: true });
  const actions = 240;
  const busyStart = performance.now();
  maxScroll = 0;
  for (let i = 0; i < actions; i++) {
    app.debug({ type: "input", action: "wheel", delta: i < 120 ? 24 : -24 });
    const next = busyStart + (i + 1) * 16.667;
    await sleep(Math.max(0, next - performance.now()));
  }
  await sleep(200);
  if (process.env.CAPTURE) {
    for (let i = 0; i < 60; i++) app.debug({ type: "input", action: "wheel", delta: 24 });
    await sleep(200);
    const moved = (await app.inspect()).nodes.find(node => node.id === "list")?.scroll;
    if (moved !== 1440) throw new Error(`Unexpected capture scroll offset: ${moved}`);
    await app.capture(process.env.CAPTURE);
  }
  const busyEnd = performance.now();
  await mark("busy-end");
  const after = await app.inspect();
  const { js, native } = await app.stats();
  const ms = (summary?: { p50: number; p95: number; p99: number }) =>
    summary && [summary.p50, summary.p95, summary.p99];
  Object.assign(result, {
    actions, maxScroll, busyMs: Math.round(busyEnd - busyStart),
    busyFrames: after.frames - idleEnd.frames, presents: native.phases?.present?.count,
    jsUpdateMs: ms(js.update), applyMs: ms(native.phases?.apply), layoutMs: ms(native.phases?.layout),
    paintMs: ms(native.phases?.paint), presentMs: ms(native.phases?.present), frameMs: ms(native.phases?.frame),
    gpuMs: ms(native.phases?.gpu), gpuSamples: native.phases?.gpu?.count,
  });
  if (maxScroll < 100) throw new Error(`The scroll probe did not move: ${maxScroll}`);
  if (errors.length) throw new Error(errors.join("\n"));
  console.log(JSON.stringify(result));
} finally {
  app.close();
  await app.closed;
}
