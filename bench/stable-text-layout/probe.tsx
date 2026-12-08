import { setTimeout as sleep } from "node:timers/promises";
import { Button, Column, Row, Scroll, Text, VirtualList, Window, createApp, signal, type Renderer } from "@tarve/core";

const scene = process.env.SCENE ?? "updates";
const variant = process.env.VARIANT ?? "base";
const rowCount = Number(process.env.ROWS ?? (scene === "stress" ? 10_000 : 2_000));
const rows = Array.from({ length: rowCount }, (_, i) => i);
const text = signal("Revision 0");
const value = signal(0);
let revision = 0;
let listOffset = 0;
let viewCalls = 0;
const virtual = variant === "virtual";
const bound = variant === "signal";
const bulk = scene === "bulk";
const update = scene === "updates" || scene === "stress" || bulk;
const scroll = scene === "scroll";
const renderRow = (i: number) => <Row flex={1} gap={12}>
  <Text style={{ flex: 1 }}>Record {i}: native layout and text{bulk ? " " : ""}{bulk ? (bound ? value : revision) : ""}</Text>
  <Button size="sm">Open</Button>
</Row>;
function App() {
  viewCalls++;
  return <Window title="Tarve performance probe" width={1024} height={760}>
    <Column padding={16} gap={12} flex={1}>
      <Text id="revision">{bound ? text : `Revision ${revision}`}</Text>
      {virtual ? <VirtualList id="list" items={rows} itemHeight={36} offset={listOffset} overscan={4}
        onScroll={offset => { listOffset = offset; app.update(); }} renderItem={renderRow} />
      : <Scroll id="list" flex={1}><Column style={{ width: "100%" }}>
        {rows.map(i => <Row key={i} style={{ width: "100%", height: 36, shrink: 0 }}>{renderRow(i)}</Row>)}
      </Column></Scroll>}
    </Column>
  </Window>;
}

const start = performance.now();
const app = createApp(App, { debug: true, renderer: (process.env.R ?? "auto") as Renderer });
const errors: string[] = [];
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
const mark = async (name: string) => { console.log(`@mark ${name}`); await sleep(350); };
const result: Record<string, unknown> = { scene, variant, rowCount };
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
  result.scrollMax = idleEnd.nodes.find(n => n.id === "list")?.scrollMax;
  const list = idleEnd.nodes.find(n => n.id === "list")!;
  if (scroll) app.debug({ type: "input", action: "move", x: list.x + 60, y: list.y + 60 });
  await mark("busy-start");
  await app.stats({ reset: true });
  const actions = 240;
  const busyStart = performance.now();
  const initialCalls = viewCalls;
  let maxScroll = 0;
  if (scroll) app.onEvent(event => {
    if (event.type === "scroll" && event.id === "list") maxScroll = Math.max(maxScroll, event.offset);
  });
  for (let i = 0; i < actions; i++) {
    if (scroll) app.debug({ type: "input", action: "wheel", delta: i < 120 ? 24 : -24 });
    if (update) {
      revision++;
      if (bound) {
        text.value = `Revision ${revision}`;
        if (bulk) value.value = revision;
      }
      else app.update();
      app.flush();
    }
    const next = busyStart + (i + 1) * 16.667;
    await sleep(Math.max(0, next - performance.now()));
  }
  await sleep(200);
  if (scroll && process.env.CAPTURE) {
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
    actions, viewCalls: viewCalls - initialCalls, maxScroll, busyMs: Math.round(busyEnd - busyStart),
    busyFrames: after.frames - idleEnd.frames, presents: native.phases?.present?.count,
    jsUpdateMs: ms(js.update), applyMs: ms(native.phases?.apply), layoutMs: ms(native.phases?.layout),
    paintMs: ms(native.phases?.paint), presentMs: ms(native.phases?.present), frameMs: ms(native.phases?.frame),
    gpuMs: ms(native.phases?.gpu), gpuSamples: native.phases?.gpu?.count,
  });
  if (scroll && maxScroll < 100) throw new Error(`The scroll probe did not move: ${maxScroll}`);
  const finalText = after.nodes.find(n => n.id === "revision")?.text;
  if (update && finalText !== `Revision ${actions}`) throw new Error(`Unexpected text: ${finalText}`);
  if (bulk && !after.nodes.some(n => n.text === `Record 0: native layout and text ${actions}`)) {
    throw new Error("Bulk update missed the first row");
  }
  if (errors.length) throw new Error(errors.join("\n"));
  console.log(JSON.stringify(result));
} finally {
  app.close();
  await app.closed;
}
