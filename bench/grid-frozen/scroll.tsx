// Scrolls a 100,000-row DataGrid at 60 wheel turns a second, down then up, then sideways, and
// prints the frame phases: FROZEN=1 freezes a column at each side (the grid scrolls sideways
// under them), FROZEN=0 is the same columns with none of the column features.
import { setTimeout as sleep } from "node:timers/promises";
import { DataGrid, Window, createApp, type DataGridColumn, type Renderer } from "@tarve/core";

const rowCount = Number(process.env.ROWS ?? 100_000);
const frozen = process.env.FROZEN === "1";
type Entry = { id: number; label: string; size: number; city: string; note: string };
const rows: Entry[] = Array.from({ length: rowCount }, (_, id) => ({
  id, label: `Item ${id * 7919 % 10_000}`, size: id % 997, city: ["Lisbon", "Recife", "Osaka", "Quito"][id % 4]!, note: `Note ${id}: native layout and text`,
}));
const columns: DataGridColumn<Entry>[] = [
  { key: "id", header: "Id", width: 80, ...(frozen ? { frozen: "start" as const } : {}) },
  { key: "label", header: "Label", width: 220 },
  { key: "city", header: "City", width: 160 },
  { key: "note", header: "Note", width: 420 },
  { key: "size", header: "Size", width: 100, align: "end", ...(frozen ? { frozen: "end" as const } : {}) },
];
let offset = 0;
const app = createApp(() => (
  <Window title="Tarve grid scroll probe" width={760} height={600}>
    <DataGrid id="grid" rows={rows} rowKey={row => row.id} height={560} offset={offset}
      onScroll={next => { offset = next; app.update(); }} columns={columns} />
  </Window>
), { debug: true, renderer: (process.env.R ?? "auto") as Renderer });
const errors: string[] = [];
let maxScroll = 0;
app.onEvent(event => {
  if (event.type === "error") errors.push(event.message);
  if (event.type === "scroll" && event.id === "grid-body") maxScroll = Math.max(maxScroll, event.offsetY ?? event.offset);
});
/** Where the Label column's header is: a sideways scroll moves it, unseen by the app. */
const labelX = async () => (await app.inspect()).nodes.find(node => node.id === "grid-head-label")?.x ?? 0;
const result: Record<string, unknown> = { rowCount, frozen };
try {
  await app.ready;
  let snapshot = await app.inspect();
  while (!snapshot.frames) { await sleep(5); snapshot = await app.inspect(); }
  await sleep(1500);
  const body = snapshot.nodes.find(node => node.id === "grid-body")!;
  result.nodes = snapshot.nodes.length;
  app.debug({ type: "input", action: "move", x: body.x + body.width / 2, y: body.y + body.height / 2 });
  const busy = async (turn: (i: number) => { deltaX?: number; deltaY?: number }, count: number) => {
    const start = performance.now();
    for (let i = 0; i < count; i++) {
      app.debug({ type: "input", action: "wheel", ...turn(i) });
      await sleep(Math.max(0, start + (i + 1) * 16.667 - performance.now()));
    }
    await sleep(200);
  };
  const ms = (summary?: { p50: number; p95: number; p99: number }) => summary && [summary.p50, summary.p95, summary.p99];
  const phases = async (name: string, f0: number) => {
    const after = await app.inspect();
    const { js, native } = await app.stats();
    result[name] = {
      busyFrames: after.frames - f0, jsUpdateMs: ms(js.update), jsRenderMs: ms(js.render), applyMs: ms(native.phases?.apply),
      layoutMs: ms(native.phases?.layout), paintMs: ms(native.phases?.paint), frameMs: ms(native.phases?.frame),
    };
  };
  let f0 = (await app.inspect()).frames;
  await app.stats({ reset: true });
  await busy(i => ({ deltaY: i < 120 ? 120 : -120 }), 240);
  await phases("vertical", f0);
  f0 = (await app.inspect()).frames;
  await app.stats({ reset: true });
  await busy(i => ({ deltaX: i < 60 ? 24 : -24 }), 120);
  await phases("sideways", f0);
  const before = await labelX();
  await busy(() => ({ deltaX: 120 }), 1);
  const maxScrollX = before - await labelX();
  Object.assign(result, { maxScroll, maxScrollX });
  if (maxScroll < 1000) throw new Error(`The grid did not scroll: ${maxScroll}`);
  if (frozen && maxScrollX < 50) throw new Error(`The grid did not scroll sideways: ${maxScrollX}`);
  if (errors.length) throw new Error(errors.join("\n"));
  console.log(JSON.stringify(result));
} finally {
  app.close();
  await app.closed;
}