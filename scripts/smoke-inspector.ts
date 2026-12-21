import { strict as assert } from "node:assert";
import { mkdir } from "node:fs/promises";
import { resolve } from "node:path";
import { Button, Column, Text, View, Window, createApp, readPngRgba, type AppHandle, type RgbaImage } from "@tarve/core-internal";
import { jsx } from "@tarve/core-internal/jsx-runtime";
import { INSPECTOR_CAPTURE_ID, INSPECTOR_HIGHLIGHT_ID, INSPECTOR_SELECTION_ID, INSPECTOR_SLOT, type Inspector } from "@tarve/core-internal/devtools/inspector";

// Real-window smoke for the visual inspector (`tarve dev --inspect`): a second window
// of the app with the component tree, render counts and the event log, the picker
// overlay in the app window, a live style edit and the box model and grid overlays.
// Run alone or from smoke-devtools.ts (one native app per process).
const work = resolve(import.meta.dir, "..", "work");
await mkdir(work, { recursive: true });
const settle = () => Bun.sleep(150);
// What a screen reader reads is asked of UI Automation, which only Windows has.
const uiAutomation = process.platform === "win32";
if (!uiAutomation) console.log(`smoke:inspector reads what a screen reader reads through UI Automation; that check is skipped on ${process.platform}`);

async function click(app: AppHandle, id: string): Promise<void> {
  const item = (await app.inspect()).nodes.find(node => node.id === id);
  assert(item, `Missing node: ${id}`);
  app.debug({ type: "input", action: "move", x: item.x + item.width / 2, y: item.y + item.height / 2 });
  app.debug({ type: "input", action: "down" });
  app.debug({ type: "input", action: "up" });
  await settle();
}

/** Resolves as `window`'s next frame starts; fails when none starts within 5 s. */
function nextFrame(window: AppHandle): Promise<void> {
  return new Promise((done, fail) => {
    const timer = setTimeout(() => fail(new Error("no frame started within 5 s")), 5_000);
    window.requestAnimationFrame(() => { clearTimeout(timer); done(); });
  });
}

/** The first lines of the names UI Automation gives the elements of `window`: what a screen reader reads there. */
async function accessibleNames(window: AppHandle): Promise<string[]> {
  const script = `$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new(${Number(window.nativeHandle())}))
$all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
ConvertTo-Json -Compress -InputObject @($all | ForEach-Object { $_.Current.Name })`;
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")], { stdout: "pipe", stderr: "pipe" });
  const timer = setTimeout(() => child.kill(), 30_000);
  try {
    const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    assert.equal(code, 0, `UI Automation failed: ${err.trim() || out.trim()}`);
    return (JSON.parse(out) as (string | null)[]).map(name => (name ?? "").split("\n")[0]!);
  } finally {
    clearTimeout(timer);
  }
}

/** Fails when assistive technology reads any of the inspector's labels in the app window. */
async function assertUnread(app: AppHandle, labelPrefix: string): Promise<void> {
  const labels = (await app.inspect()).nodes.filter(node => node.id.startsWith(labelPrefix) && node.text).map(node => node.text!.split("\n")[0]!);
  assert(labels.length > 0, `the inspector draws labels (${labelPrefix})`);
  if (!uiAutomation) return;
  const read = await accessibleNames(app);
  assert(read.includes("Bump"), `UI Automation reads the app's button: ${JSON.stringify(read)}`);
  assert.deepEqual(labels.filter(label => read.includes(label)), [], "assistive technology reads none of the inspector's labels");
}

let count = 0;
function Counter(props: { value: number }) {
  return Text({ id: "count", children: `count ${props.value}` });
}
const app = createApp(() => Window({
  title: "Tarve Inspector Smoke", width: 520, height: 360,
  children: Column({ padding: 16, gap: 8, children: [
    jsx(Counter, { value: count }),
    Button({ id: "bump", onClick: () => { count++; }, children: "Bump" }),
    View({
      id: "grid",
      style: { display: "grid", columns: "60px 1fr", columnGap: 10, rowGap: 6, padding: 6, margin: { left: 4 }, height: 120, background: "#ffffff" },
      children: [
        View({ id: "cell-a", style: { height: 40, background: "#cccccc" } }),
        View({ id: "cell-b", style: { height: 40, background: "#cccccc", gridColumn: "span 2" } }),
      ],
    }),
  ] }),
}), { debug: true, dev: { inspector: true }, onError: () => {} });
const inspector = (app as unknown as Record<symbol, Inspector | undefined>)[INSPECTOR_SLOT];
try {
  await app.ready;
  assert(inspector, "dev.inspector creates an inspector");
  const deadline = Date.now() + 10_000;
  while (!inspector.window) { assert(Date.now() < deadline, "inspector window opens"); await settle(); }
  const panelWindow = inspector.window;
  await panelWindow.ready;
  await click(app, "bump");
  await click(app, "bump");
  await Bun.sleep(300);
  const panel = (await panelWindow.inspect()).nodes.map(node => node.text).join("\n");
  assert.match(panel, /<Counter>/, "the inspector window shows the component tree");
  // The first click can go to activating the window (the inspector opened on top): count what landed.
  assert(count >= 1, "a click reached the app");
  assert(panel.includes(`×${count + 1}`), `Counter rendered ${count + 1} times (mount + clicks): ${panel}`);
  assert.match(panel, /click #bump/, "the event log shows the clicks");

  inspector.setPicking(true);
  await inspector.refreshBoxes();
  await settle();
  const nodes = (await app.inspect()).nodes;
  assert(nodes.some(node => node.id === INSPECTOR_CAPTURE_ID), "picker mode adds the capture layer");
  const bump = nodes.find(node => node.id === "bump")!;
  app.debug({ type: "input", action: "move", x: bump.x + bump.width / 2, y: bump.y + bump.height / 2 });
  await settle();
  await inspector.refreshBoxes();
  await settle();
  const highlight = (await app.inspect()).nodes.find(node => node.id === INSPECTOR_HIGHLIGHT_ID);
  assert(highlight, "hovering a node while picking highlights it");
  assert(Math.abs(highlight.x - bump.x) < 1.5 && Math.abs(highlight.width - bump.width) < 1.5, `highlight covers the button: ${JSON.stringify({ highlight, bump })}`);
  await assertUnread(app, INSPECTOR_HIGHLIGHT_ID);
  await app.capture(resolve(work, "devtools-inspector-app.png"));
  const before = count;
  app.debug({ type: "input", action: "down" });
  app.debug({ type: "input", action: "up" });
  await Bun.sleep(400);
  assert.equal(count, before, "the picker click does not reach the app");
  assert.equal(inspector.state.selected, "h:bump", "the picker click selects the node");
  assert(inspector.state.layout, "the selected node has a layout box");
  assert(!(await app.inspect()).nodes.some(node => node.id === INSPECTOR_CAPTURE_ID), "picking ends after the click");
  const details = (await panelWindow.inspect()).nodes.map(node => node.text).join("\n");
  assert.match(details, /Computed style/, "the inspector shows the selected node's style");
  await panelWindow.capture(resolve(work, "devtools-inspector.png"));

  // A live style edit repaints the app; the overlays draw over the selected grid without moving it.
  // A capture is ordered after the renders queued before it.
  const scale = (await app.inspect()).scale;
  const pixel = (image: RgbaImage, x: number, y: number) => {
    const at = (Math.round(y * scale) * image.width + Math.round(x * scale)) * 4;
    return [image.rgba[at]!, image.rgba[at + 1]!, image.rgba[at + 2]!];
  };
  const near = (actual: number[], expected: number[]) => actual.every((value, index) => Math.abs(value - expected[index]!) <= 12);
  const shot = async (name: string) => {
    const path = resolve(work, `devtools-inspector-${name}.png`);
    await app.capture(path);
    return readPngRgba(path);
  };
  inspector.select(undefined);
  const gridBefore = (await app.inspect()).nodes.find(node => node.id === "grid")!;
  // In the grid's padding, outside its tracks and the overlay's labels.
  const padX = gridBefore.x + 3, padY = gridBefore.y + 3;
  const plain = pixel(await shot("plain"), padX, padY);
  assert(near(plain, [255, 255, 255]), `the grid paints white before the edit: ${plain}`);
  assert(inspector.editStyle("grid", "background", "#ff00ff"), "the inspector takes the edit");
  const edited = pixel(await shot("edited"), padX, padY);
  assert(near(edited, [255, 0, 255]), `the edit repaints the grid: ${edited}`);

  inspector.select("h:grid");
  await inspector.refreshBoxes();
  await inspector.refreshDetail();
  const detail = inspector.state.detail?.boxes.grid?.detail;
  assert.deepEqual(detail?.padding, { top: 6, right: 6, bottom: 6, left: 6 }, "native reports the grid's padding");
  assert.equal(detail?.margin.left, 4, "native reports the grid's margin");
  assert.equal(detail?.grid?.columns.length, 2, `native reports the grid's two columns: ${JSON.stringify(detail?.grid)}`);
  assert.deepEqual(detail?.grid?.items.map(item => item.id), ["cell-a", "cell-b"], "native reports the grid's items");
  const overlay = await shot("overlay");
  const overlaid = (await app.inspect()).nodes;
  const gridAfter = overlaid.find(node => node.id === "grid")!;
  assert.deepEqual([gridAfter.x, gridAfter.y, gridAfter.width, gridAfter.height], [gridBefore.x, gridBefore.y, gridBefore.width, gridBefore.height], "the overlays move nothing");
  for (const part of ["margin", "padding", "content", "grid-column", "grid-gap", "grid-area", "label"]) {
    assert(overlaid.some(node => node.id.startsWith(`${INSPECTOR_SELECTION_ID}-${part}-`)), `the ${part} overlay is drawn`);
  }
  // The padding layer (#93c47d, about half opaque) over the edited magenta.
  const padded = pixel(overlay, padX, padY);
  assert(padded[1]! > 60 && padded[0]! < 230, `the box model overlay paints the padding: ${padded}`);
  await assertUnread(app, INSPECTOR_SELECTION_ID);
  // The panel renders a moment after the selection (it batches its updates): read again as each of its frames starts.
  for (let frame = 0; !(await panelWindow.inspect()).nodes.some(node => node.text === "background *"); frame++) {
    assert(frame < 300, "the panel marks the edited property");
    await nextFrame(panelWindow);
  }
  await panelWindow.capture(resolve(work, "devtools-inspector-style.png"));

  inspector.select(undefined);
  inspector.revertAll();
  const reverted = pixel(await shot("reverted"), padX, padY);
  assert(near(reverted, [255, 255, 255]), `revert gives the grid its own background back: ${reverted}`);
} finally {
  app.close();
  await app.closed;
}
console.log("[tarve smoke:inspector] PASS");
