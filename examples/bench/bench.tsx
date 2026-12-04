// Benchmark app for `bun run bench:compare`. Compile it per version with
// `tarve build bench.tsx` from that checkout's examples/ directory; SCENE picks empty,
// fixed (2,000-row list), updates (the same list re-rendered every tick), components,
// boxes (600 shadowed boxes changing size and color every tick), text (300 labels whose
// numbers change every tick), list (a 100,000-row VirtualList), images (a VirtualList of
// photo thumbnails from the IMAGES directory, which bench:compare fills), remote (the same
// pictures over HTTP from bench:compare's server, IMAGE_BASE), vlist, grid, vlist-100k or
// grid-100k (data updates, below), spinner (a Spinner turning on the native clock), markdown
// (a large Markdown document and a large Code block, both streamed to every tick; a stress test
// the synchronous parser cannot finish), markdown-small (the same, small enough for it); R picks
// the renderer.
const t0 = performance.now();
import { setTimeout as sleep } from "node:timers/promises";
import { Button, Code, Column, DataGrid, Image, Markdown, Row, Scroll, Spinner, Text, View, VirtualList, Window, createApp, type Renderer } from "@tarve/core";
import { App as ComponentsApp } from "../components/components-view";
import { lucideReactAdapter, phosphorReactAdapter, reactSvgAdapter } from "@tarve/react-icons";
const tImport = performance.now();
const scene = process.env.SCENE ?? "empty";
// R=default leaves the renderer to the app's options (lowPower picks cpu).
const renderer = (process.env.R === "default" ? undefined : process.env.R ?? "auto") as Renderer | undefined;
function Empty() { return <Window title="bench" width={800} height={600}><Text>hi</Text></Window>; }
function Spinning() { return <Window title="bench" width={800} height={600}><Row padding={16} gap={8}><Spinner /><Text>Loading</Text></Row></Window>; }
let tick = 0;
function Fixed() {
  return <Window title="bench" width={1024} height={760}><Column padding={16} gap={12} flex={1}>{scene === "updates" && <Text>Tick {tick}</Text>}<Scroll id="list" flex={1}><Column>
    {Array.from({ length: 2000 }, (_, i) => <Row key={i} style={{ height: 36, shrink: 0 }} gap={12}><Text style={{ flex: 1 }}>Record {i}: native layout and text</Text><Button size="sm">Open</Button></Row>)}
  </Column></Scroll></Column></Window>;
}
const color = (i: number) => "#" + [i * 37, i * 91 + 60, i * 53 + 120].map(v => (v % 200 + 40).toString(16).padStart(2, "0")).join("");
function Boxes() {
  return <Window title="bench" width={1024} height={760}><Column padding={8} gap={4}>
    {Array.from({ length: 20 }, (_, row) => <Row key={row} gap={4}>{Array.from({ length: 30 }, (_, col) => {
      const i = row * 30 + col;
      return <View key={col} style={{ width: 24 + (i + tick) % 4 * 2, height: 28, radius: 6, background: color(i + tick), boxShadow: { y: 2, blur: 6, color: "#00000040" } }} />;
    })}</Row>)}
  </Column></Window>;
}
function Labels() {
  return <Window title="bench" width={1024} height={760}><Row padding={8} gap={8}>
    {Array.from({ length: 6 }, (_, col) => <Column key={col} flex={1} gap={2}>{Array.from({ length: 50 }, (_, row) => {
      const i = col * 50 + row;
      return <Text key={row}>Label {i}: {(i * 7919 + tick * 31) % 100000}</Text>;
    })}</Column>)}
  </Row></Window>;
}
const rows = Array.from({ length: 100_000 }, (_, i) => i);
let listOffset = 0;
function List() {
  return <Window title="bench" width={1024} height={760}><Column padding={16} flex={1}>
    <VirtualList id="list" items={rows} itemHeight={28} offset={listOffset} onScroll={offset => { listOffset = offset; app.update(); }}
      renderItem={i => <Row key={i} style={{ height: 28 }} gap={12}><Text style={{ flex: 1 }}>Row {i}: virtualized</Text><Text>{i % 997}</Text></Row>} />
  </Column></Window>;
}
// vlist (a 10,000-item variable-height VirtualList) and grid (a 2,000-row DataGrid sorted by a
// column's values), or 100,000 of either (vlist-100k, grid-100k, with fewer busy ticks): every busy
// tick also changes the data one way, rendered at once (app.flush) and timed per kind: a copy with
// one changed item, an item mutated in place (a row's height input, or the sort column), the order
// flipped, a filter, an appended item, or every key switched between small integers and sparse
// negative fractions.
const dataScene = /^(vlist|grid)(-100k)?$/.test(scene) ? scene.replace("-100k", "") : undefined;
type Entry = { id: number; key: number; label: string; size: number };
let sparseKeys = false;
const entryKey = (id: number) => sparseKeys ? -(id * 7919) - 0.5 : id;
const entryLabel = (n: number) => `Item ${n % 10_000} ${n % 3 ? "draft" : "final"}`;
const newEntry = (id: number): Entry => ({ id, key: entryKey(id), label: entryLabel(id * 7919), size: id % 997 });
let entries: Entry[] = Array.from({ length: scene.endsWith("-100k") ? 100_000 : dataScene === "grid" ? 2000 : 10_000 }, (_, i) => newEntry(i));
let nextEntryId = entries.length;
let removedEntries: Entry[] = [];
let descending = false;
let gridFilter = "";
function VariableList() {
  return <Window title="bench" width={1024} height={760}><Column padding={16} flex={1}>
    <VirtualList id="vlist" items={entries} estimatedItemHeight={40} offset={listOffset} onScroll={offset => { listOffset = offset; app.update(); }}
      keyForItem={entry => entry.key}
      renderItem={entry => <Row style={{ height: 28 + entry.size % 3 * 14 }} gap={12}><Text style={{ flex: 1 }}>{entry.label}</Text><Text>{entry.size}</Text></Row>} />
  </Column></Window>;
}
function Grid() {
  return <Window title="bench" width={1024} height={760}><Column padding={16} flex={1}>
    <DataGrid id="grid" rows={entries} rowKey={entry => entry.key} height={700} offset={listOffset} onScroll={offset => { listOffset = offset; app.update(); }}
      sort={{ column: "label", direction: descending ? "desc" : "asc" }} filter={gridFilter}
      columns={[{ key: "label", header: "Label", sortable: true }, { key: "size", header: "Size", sortable: true, width: 120 }]} />
  </Column></Window>;
}
const updateKinds = { newArrayMs: [] as number[], mutateMs: [] as number[], sortMs: [] as number[], filterMs: [] as number[], appendMs: [] as number[], sparseMs: [] as number[] };
const kindNames = Object.keys(updateKinds) as (keyof typeof updateKinds)[];
function dataStep(i: number) {
  const j = (i * 7919) % entries.length;
  const kind = kindNames[i % kindNames.length]!;
  if (kind === "newArrayMs") entries = entries.map((entry, index) => index === j ? { ...entry, size: entry.size + 1 } : entry);
  else if (kind === "mutateMs" && dataScene === "grid") entries[j]!.label = entryLabel(i * 104_729 + j);
  // About the first row in view, so its height changes on screen.
  else if (kind === "mutateMs") entries[Math.min(entries.length - 1, Math.floor(listOffset / 42))]!.size++;
  else if (kind === "sortMs" && dataScene === "grid") descending = !descending;
  else if (kind === "sortMs") entries = [...entries].reverse();
  else if (kind === "filterMs" && dataScene === "grid") gridFilter = gridFilter ? "" : "final";
  else if (kind === "filterMs") {
    // Hides the rows of one id class and shows the ones hidden before, at the end.
    const hidden = i % 50;
    const shown = entries.filter(entry => entry.id % 50 !== hidden);
    const hiding = entries.filter(entry => entry.id % 50 === hidden);
    entries = [...shown, ...removedEntries];
    removedEntries = hiding;
  }
  else if (kind === "appendMs") entries = [...entries, newEntry(nextEntryId++)];
  else {
    sparseKeys = !sparseKeys;
    entries = entries.map(entry => ({ ...entry, key: entryKey(entry.id) }));
    removedEntries = removedEntries.map(entry => ({ ...entry, key: entryKey(entry.id) }));
  }
  const start = performance.now();
  app.update();
  app.flush();
  updateKinds[kind].push(performance.now() - start);
}
// Every eighth picture is a PNG with transparency, the rest large JPEGs (scripts/bench-compare.ts).
const imageCount = Number(process.env.IMAGE_COUNT ?? 120);
const imageBase = scene === "remote" ? process.env.IMAGE_BASE : process.env.IMAGES ?? "work/bench-images";
const imagePath = (i: number) => `${imageBase}/img-${String(i % imageCount).padStart(3, "0")}.${i % imageCount % 8 === 7 ? "png" : "jpg"}`;
const photoRows = Array.from({ length: 3000 }, (_, i) => i);
function Images() {
  return <Window title="bench" width={1024} height={760}><Column padding={16} gap={12} flex={1}>
    <Image src={imagePath(0)} width={320} height={180} fit="contain" />
    <VirtualList id="list" items={photoRows} itemHeight={64} offset={listOffset} onScroll={offset => { listOffset = offset; app.update(); }}
      renderItem={i => <Row key={i} style={{ height: 64 }} gap={12}><Image src={imagePath(i)} width={96} height={56} fit="cover" /><Text style={{ flex: 1 }}>Photo {i}</Text></Row>} />
  </Column></Window>;
}
// markdown: 135 KB of Markdown (prose, links, fenced TypeScript) beside 138 KB of TypeScript, each
// growing by a chunk every busy tick (to 189 KB and 155 KB), as an answer streams in.
const markdownChunk = (i: number) => `### Step ${i}\n\nStreaming **answer** text with \`inline code\`, a [link](https://example.com/${i}) and enough words to wrap across the line.\n\n\`\`\`ts\nexport function step${i}(value: number): number {\n  return value * ${i} + ${i % 7};\n}\n\`\`\`\n\n`;
const codeLine = (i: number) => `export const value${i} = compute(${i}, "label ${i}") * ${i % 13}; // line ${i}\n`;
// markdown-small: 1.3 KB of Markdown and 0.7 KB of TypeScript, growing by a streamed word every
// busy tick and a code line every twelfth (to 3.4 KB and 2.0 KB): under 5 ms of parsing per
// update on the synchronous path, so both sides keep up.
const small = scene === "markdown-small";
let markdownDoc = Array.from({ length: scene === "markdown" ? 600 : small ? 6 : 0 }, (_, i) => markdownChunk(i)).join("");
let codeDoc = Array.from({ length: scene === "markdown" ? 2000 : small ? 12 : 0 }, (_, i) => codeLine(i)).join("");
function MarkdownCode() {
  return <Window title="bench" width={1024} height={760}><Row padding={16} gap={12} flex={1}>
    <Scroll id="list" flex={1}><Markdown source={markdownDoc} /></Scroll>
    <Scroll flex={1}><Code code={codeDoc} language="ts" /></Scroll>
  </Row></Window>;
}
const animated = scene === "updates" || scene === "boxes" || scene === "text";
const SceneView = scene === "fixed" || scene === "updates" ? Fixed : scene === "components" ? ComponentsApp
  : scene === "boxes" ? Boxes : scene === "text" ? Labels : scene === "list" ? List
  : scene === "images" || scene === "remote" ? Images
  : dataScene === "vlist" ? VariableList : dataScene === "grid" ? Grid : scene === "spinner" ? Spinning
  : scene === "markdown" || small ? MarkdownCode : Empty;
const app = createApp(SceneView, { debug: true, renderer, lowPower: process.env.LOWPOWER === "1", componentAdapters: [reactSvgAdapter, lucideReactAdapter, phosphorReactAdapter] });
await app.ready;
let s = await app.inspect();
while (s.frames === 0) { await sleep(1); s = await app.inspect(); }
const tFrame = performance.now();
const r = Math.round;
// Process numbers come from the parent (bench:compare samples Windows at each mark), so every
// runtime, txiki.js included, is measured the same way.
const mark = async (name: string) => { console.log(`@mark ${name}`); await sleep(600); };
const out: Record<string, unknown> = { scene, renderer, importsMs: r(tImport - t0), firstFrameMs: r(tFrame) };
if (process.env.FIRST_FRAME === "1") {
  console.log(JSON.stringify(out));
  app.close();
  process.exit(0);
}
await sleep(3000);
await mark("idle-start");
let f0 = (await app.inspect()).frames;
await sleep(4000);
await mark("idle-end");
out.idleFrames = (await app.inspect()).frames - f0;
const cx = s.width / 2, cy = s.height / 2;
f0 = (await app.inspect()).frames;
await mark("busy-start");
// The phase percentiles below are the busy run's: the first frame and idle are not in them.
if (typeof app.stats === "function") await app.stats({ reset: true });
const busyTicks = scene.endsWith("-100k") ? 24 : 240;
for (let i = 0; i < busyTicks; i++) {
  app.debug({ type: "input", action: "wheel", delta: i % 80 < 40 ? 60 : -60 });
  app.debug({ type: "input", action: "move", x: cx + Math.sin(i / 7) * cx * 0.8, y: cy + Math.cos(i / 9) * cy * 0.6 });
  if (animated) { tick++; app.update(); }
  if (dataScene) dataStep(i);
  if (scene === "markdown") {
    markdownDoc += markdownChunk(600 + i);
    codeDoc += codeLine(2000 + i);
    app.update();
  }
  if (small) {
    markdownDoc += ` token${i}`;
    if (i % 12 === 11) codeDoc += codeLine(12 + i);
    app.update();
  }
  await sleep(16);
}
if (dataScene) {
  const percentiles = (values: number[]) => {
    const sorted = [...values].sort((a, b) => a - b);
    return [0.5, 0.95, 0.99].map(p => +sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))]!.toFixed(3));
  };
  for (const [kind, values] of Object.entries(updateKinds)) out[kind] = percentiles(values);
}
await mark("busy-end");
out.busyFrames = (await app.inspect()).frames - f0;
// Phase percentiles of the busy run (app.stats() is missing on builds older than it).
if (typeof app.stats === "function") {
  const { js, native } = await app.stats();
  const ms = (summary: { p50: number; p95: number; p99: number } | undefined) => summary && [summary.p50, summary.p95, summary.p99];
  Object.assign(out, {
    jsUpdateMs: ms(js.update), jsRenderMs: ms(js.render), jsDiffMs: ms(js.diff),
    applyMs: ms(native.phases?.apply), layoutMs: ms(native.phases?.layout), paintMs: ms(native.phases?.paint),
    presentMs: ms(native.phases?.present), frameMs: ms(native.phases?.frame), presents: native.phases?.present?.count,
    gpuMb: (native.memory?.current as { gpuMb?: number } | undefined)?.gpuMb,
    imageDecodedMb: native.images?.decodedMb, imageEncodedMb: native.images?.encodedMb,
    memoryStages: Object.fromEntries((native.memory?.stages ?? []).map(stage => [stage.label, stage.workingSetMb])),
  });
}
// Minimized: what an app left in the taskbar costs.
if (process.env.MINIMIZED !== "0") {
  // HIDE=1: hidden (tray) instead of minimized.
  if (process.env.HIDE === "1") app.hide(); else app.minimize();
  await sleep(3000);
  f0 = (await app.inspect()).frames;
  await mark("min-start");
  await sleep(4000);
  await mark("min-end");
  out.minFrames = (await app.inspect()).frames - f0;
  if (typeof app.stats === "function") out.minGpuMb = ((await app.stats()).native.memory?.current as { gpuMb?: number } | undefined)?.gpuMb;
}
console.log(JSON.stringify(out));
app.close();
process.exit(0);
