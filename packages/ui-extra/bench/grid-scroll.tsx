/**
 * Scrolling a GridView of 100,000 items: JS update cost per scroll step (render, diff, send) and
 * the nodes mounted, against the same tiles laid out by hand in a core VirtualList of rows (what
 * an app would write without GridView). Headless (the WebAssembly runtime), so it measures the JS
 * side and the tree the native side gets, not the GPU.
 *
 *   bun packages/ui-extra/bench/grid-scroll.tsx [steps]
 */
import { Row, Text, View, VirtualList, Window, type VNode } from "@tarve/core";
import { createHeadlessApp } from "@tarve/headless";
import { GridView } from "../src/index";

interface Tile { id: number; name: string }
const COUNT = 100_000;
const COLUMNS = 6;
const SIZE = 96, GAP = 6;
const WIDTH = COLUMNS * SIZE + (COLUMNS - 1) * GAP;
const HEIGHT = 600;
const STEPS = Number(process.argv[2] ?? 400);
const DELTA = 120;
const tiles: Tile[] = Array.from({ length: COUNT }, (_, id) => ({ id, name: `Tile ${id}` }));

const tile = (item: Tile) => <View style={{ flex: 1, background: "#cbd5e1", radius: 6 }}><Text size={11}>{item.name}</Text></View>;

let gridOffset = 0;
const grid = () => (
  <Window width={WIDTH} height={HEIGHT}>
    <GridView<Tile> id="grid" label="Tiles" items={tiles} itemKey={item => item.id} itemLabel={item => item.name} itemWidth={SIZE} itemHeight={SIZE} gap={GAP}
      height={HEIGHT} offset={gridOffset} onScroll={next => { gridOffset = next; }} renderItem={item => tile(item)} />
  </Window>
);

const rows = Array.from({ length: Math.ceil(COUNT / COLUMNS) }, (_, row) => row);
let listOffset = 0;
const list = () => (
  <Window width={WIDTH} height={HEIGHT}>
    <VirtualList<number> id="list" items={rows} itemHeight={SIZE + GAP} height={HEIGHT} offset={listOffset} onScroll={next => { listOffset = next; }}
      keyForItem={row => row} renderItem={row => (
        <Row gap={GAP} style={{ width: "100%", height: SIZE + GAP, padding: { bottom: GAP } }}>
          {tiles.slice(row * COLUMNS, row * COLUMNS + COLUMNS).map(item => <View key={item.id} style={{ width: SIZE, height: SIZE }}>{tile(item)}</View>)}
        </Row>
      )} />
  </Window>
);

async function measure(name: string, view: () => VNode, offset: () => number) {
  const app = await createHeadlessApp(view, { width: WIDTH, height: HEIGHT });
  await app.stats({ reset: true });
  app.debug({ type: "input", action: "move", x: WIDTH / 2, y: HEIGHT / 2 });
  const started = performance.now();
  for (let step = 0; step < STEPS; step++) {
    app.debug({ type: "input", action: "wheel", deltaY: step < STEPS / 2 ? DELTA : -DELTA / 2 });
    await app.settle();
  }
  const elapsed = performance.now() - started;
  const { js } = await app.stats();
  const nodes = (await app.inspect()).nodes.length;
  app.close();
  const round = (value: number) => Math.round(value * 1000) / 1000;
  return {
    name,
    steps: STEPS,
    offset: offset(),
    updates: js.update.count,
    updateP50: round(js.update.p50), updateP95: round(js.update.p95), updateMax: round(js.update.max),
    renderP50: round(js.render.p50), renderP95: round(js.render.p95),
    msPerStep: round(elapsed / STEPS),
    nodes,
    heapMb: round(js.heapUsedMb),
  };
}

const results = [await measure("GridView", grid, () => gridOffset), await measure("VirtualList rows", list, () => listOffset)];
console.table(results);
console.log(JSON.stringify(results));
