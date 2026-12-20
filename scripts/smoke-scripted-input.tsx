// The desktop runtime's scripted input (`app.debug` input commands, as Go's App.Debug sends them):
// a touchpad scroll, a pinch, an IME composition and the Copy, Cut and Paste keys on the system
// clipboard. Each step waits for the event, answer or capture its input causes. winit makes one
// event loop per process, so these commands run here rather than under cargo test. The text the
// clipboard held before is put back.
import { Column, Input, Pressable, Scroll, Text, Window, createApp, readPngRgba, type Style } from "@tarve/core";
import { strict as assert } from "node:assert";
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";

const work = resolve("work/smoke-scripted-input");
mkdirSync(work, { recursive: true });

let step = "start";
/** Names the step under way, so a failure or a timeout says where it stopped. */
function at(name: string): void {
  step = name;
  console.log(`[smoke:scripted-input] ${name}`);
}
setTimeout(() => {
  console.error(`smoke:scripted-input timed out at ${step}`);
  process.exit(1);
}, 60_000).unref();

let offset = 0;
const pinches: string[] = [];
const changes: string[] = [];
const values: Record<string, string> = { first: "hello", second: "", ime: "" };
let waiting: { until: () => boolean; resolve: () => void } | undefined;
/** Resolves once `condition` holds, checked as each handler runs. */
function until(condition: () => boolean): Promise<void> {
  if (condition()) return Promise.resolve();
  return new Promise(resolve => { waiting = { until: condition, resolve }; });
}
function heard(): void {
  if (waiting?.until()) {
    const { resolve } = waiting;
    waiting = undefined;
    resolve();
  }
}
const field = (id: string, style: Style = {}) => (
  <Input id={id} value={values[id]} style={style} onChange={next => { values[id] = next; changes.push(`${id} ${next}`); heard(); }} />
);

const errors: string[] = [];
const app = createApp(() => (
  <Window title="Tarve scripted input smoke" width={360} height={400} style={{ background: "#ffffff" }}>
    <Column gap={10} padding={10}>
      <Scroll id="list" style={{ height: 100 }} onScroll={value => { offset = value; heard(); }}>
        {Array.from({ length: 40 }, (_, i) => <Text>Row {String(i)}</Text>)}
      </Scroll>
      <Pressable id="photo" style={{ width: 100, height: 60 }} onPinch={event => { pinches.push(`${event.phase} ${event.scale.toFixed(2)}`); heard(); }} />
      {field("first")}
      {field("second")}
      {field("ime", { height: 48, fontSize: 24, background: "#ffffff", foreground: "#000000", caretColor: "transparent" })}
    </Column>
  </Window>
), {
  headless: true,
  debug: true,
  renderer: "cpu",
  onError: event => {
    errors.push(event.error.message);
    console.error(`smoke:scripted-input failed at ${step} (${event.source}):`, event.error);
    if (event.source === "process") process.exit(1);
  },
});
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
await app.ready;

async function box(id: string) {
  const node = (await app.inspect()).nodes.find(node => node.id === id);
  assert.ok(node && node.width > 0, `${id} is laid out`);
  return node;
}
async function center(id: string): Promise<{ x: number; y: number }> {
  const node = await box(id);
  return { x: node.x + node.width / 2, y: node.y + node.height / 2 };
}

at("touchpad scroll");
app.debug({ type: "input", action: "move", ...(await center("list")) });
app.debug({ type: "input", action: "scroll", phase: "start", deltaY: 120 });
await until(() => offset === 120);
app.debug({ type: "input", action: "scroll", phase: "end", deltaY: 0 });
assert.equal((await box("list")).scroll, 120, "a touchpad's pixels scroll at once, by what they say");

at("pinch");
app.debug({ type: "input", action: "move", ...(await center("photo")) });
app.debug({ type: "input", action: "pinch", phase: "start", delta: 0 });
app.debug({ type: "input", action: "pinch", phase: "move", delta: 1 });
app.debug({ type: "input", action: "pinch", phase: "end", delta: 0 });
await until(() => pinches.length === 3);
assert.deepEqual(pinches, ["start 1.00", "move 2.00", "end 2.00"]);

/** Dark pixels inside the IME field's box (its edges left out), in a capture of the window now. */
async function ink(name: string): Promise<number> {
  const file = resolve(work, `${name}.png`);
  await app.capture(file);
  const png = await readPngRgba(file);
  const snapshot = await app.inspect();
  const node = snapshot.nodes.find(node => node.id === "ime")!;
  const scale = snapshot.scale;
  let dark = 0;
  for (let y = Math.ceil((node.y + 6) * scale); y < Math.floor((node.y + node.height - 6) * scale); y++) {
    for (let x = Math.ceil((node.x + 6) * scale); x < Math.floor((node.x + node.width - 6) * scale); x++) {
      const i = (y * png.width + x) * 4;
      if (png.rgba[i]! + png.rgba[i + 1]! + png.rgba[i + 2]! < 300) dark++;
    }
  }
  return dark;
}

at("IME composition and commit");
app.focus("ime");
const empty = await ink("empty");
app.debug({ type: "input", action: "imePreedit", text: "kan" });
const composing = await ink("composing");
assert.ok(composing > empty + 50, `the field shows the composition (${empty} -> ${composing} dark pixels)`);
assert.deepEqual(changes, [], "a composition is no change");
app.debug({ type: "input", action: "imeCommit", text: "KAN" });
await until(() => values.ime === "KAN");
assert.deepEqual(changes, ["ime KAN"]);

at("IME cancel");
const committed = await ink("committed");
app.debug({ type: "input", action: "imePreedit", text: "www" });
const again = await ink("composing-again");
assert.ok(again > committed + 50, `the field shows the second composition (${committed} -> ${again} dark pixels)`);
app.debug({ type: "input", action: "imeCancel" });
assert.equal(await ink("cancelled"), committed, "a cancelled composition leaves the field as it was");
assert.deepEqual(changes, ["ime KAN"], "and changes nothing");

at("Copy, Cut and Paste keys");
const clipboard = app.clipboard;
const before = await clipboard.readText();
try {
  await clipboard.writeText("held before");
  app.focus("first");
  app.debug({ type: "input", action: "key", text: "SelectAll" });
  app.debug({ type: "input", action: "key", text: "Copy" });
  await app.inspect();
  assert.equal(await clipboard.readText(), "hello", "Copy puts the selection on the clipboard");
  await clipboard.writeText("held before");
  app.debug({ type: "input", action: "key", text: "Cut" });
  await until(() => values.first === "");
  assert.equal(await clipboard.readText(), "hello", "Cut puts the selection on the clipboard");
  await clipboard.writeText("from the clipboard");
  app.focus("second");
  app.debug({ type: "input", action: "key", text: "Paste" });
  await until(() => values.second === "from the clipboard");
  assert.deepEqual(changes, ["ime KAN", "first ", "second from the clipboard"]);
} finally {
  if (before !== undefined) await clipboard.writeText(before);
}

assert.deepEqual(errors, []);
app.close();
await app.closed;
console.log("smoke:scripted-input passed");
process.exit(0);
