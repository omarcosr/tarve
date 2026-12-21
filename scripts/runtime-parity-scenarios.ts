/**
 * The entries scripts/smoke-runtime-parity.ts runs on Bun and in every executable variant.
 * PROLOGUE is shared: `settle` waits for the first frames, `stage` records the window's node
 * tree and a capture, `parity` writes the report ({ errors, stages, captures, result }) and
 * closes the app. viewEntry() is the generic pass over an example view (hover, clicks,
 * typing, Tab, a wheel scroll); SCENARIOS drive one feature each and also return a `result`
 * that must equal Bun's. `result.runtime`, when present, is what legitimately differs per runtime
 * (which FFI opened a library…) and is checked against `Scenario.runtime(variant)` instead.
 *
 * The entries are written under examples/ (they resolve @tarve/core like the examples) and
 * run with the report path as their last argument.
 */
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { tilePng } from "../examples/maps/demo-tiles";

export interface Scenario {
  /** Directory under examples/ the entry is written to. Default `_runtime-parity`. */
  dir?: string;
  /** Arguments the app is launched with, before the report path. */
  args?: string[];
  /** Extra environment of every run (reference and executables). */
  env?: Record<string, string>;
  /** Runs once before the first build (`root`: the repository). */
  prepare?: (root: string) => void;
  /** The entry, after PROLOGUE. */
  source: string;
  /** What `result.runtime` must be for a variant (`bun`: the reference run). */
  runtime?: (variant: string) => Record<string, unknown>;
}

export const PROLOGUE = String.raw`import { writeFileSync as writeReport } from "node:fs";
const out = process.argv[process.argv.length - 1]!;
const errors: string[] = [];
const stages: Record<string, unknown[][]> = {};
/** The stages that took a capture: a scenario's stage may record only the node tree. */
const captures: string[] = [];
const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const nodes = (snapshot: any) => snapshot.nodes.map((n: any) => [n.id, Math.round(n.x), Math.round(n.y), Math.round(n.width), Math.round(n.height), n.text ?? ""]);
const centre = (n: any) => ({ x: n.x + n.width / 2, y: n.y + n.height / 2 });
const visible = (snapshot: any, kinds: string[]) => snapshot.nodes.filter((n: any) => kinds.includes(n.kind) && n.width > 0 && n.height > 0 && n.y >= 0 && n.y + n.height <= snapshot.height);
/** The window's first frames, then time for fonts, images and entry animations (the
 * longest, the motion example's 650 ms enter, must have ended: a capture inside it races). */
async function settle(window: any) {
  await window.ready;
  let snapshot = await window.inspect();
  for (let i = 0; i < 100 && snapshot.frames === 0; i++) { await wait(20); snapshot = await window.inspect(); }
  await wait(1000);
  return window.inspect();
}
/** One stage of the report: the window's node tree and a capture. */
async function stage(window: any, name: string) {
  const snapshot = await window.inspect();
  stages[name] = nodes(snapshot);
  await window.capture(out + "-" + name + ".png");
  captures.push(name);
  return snapshot;
}
function click(app: any, node: any) {
  app.debug({ type: "input", action: "move", ...centre(node) });
  app.debug({ type: "input", action: "down" });
  app.debug({ type: "input", action: "up" });
}
/** The first laid-out node whose text is (or, with a RegExp, matches) the given text. */
async function byText(app: any, text: string | RegExp) {
  for (let i = 0; i < 50; i++) {
    const node = (await app.inspect()).nodes.find((n: any) => n.width > 0 && typeof n.text === "string" && (typeof text === "string" ? n.text === text : text.test(n.text)));
    if (node) return node;
    await wait(40);
  }
  throw new Error("No node shows " + String(text));
}
/** Runs a scenario against the app, writes the report and exits. */
async function parity(app: any, drive: () => Promise<unknown>) {
  app.onEvent((event: any) => { if (event.type === "error") errors.push(event.message); });
  let code = 0;
  try {
    const result = await drive();
    writeReport(out + ".json", JSON.stringify({ errors, stages, captures, result: result ?? null }));
  } catch (error) {
    code = 1;
    writeReport(out + ".json", JSON.stringify({ crash: String((error as Error)?.stack ?? error), errors }));
  }
  app.close();
  await app.closed;
  process.exit(code);
}
`;

/** The generic pass over `examples/<view>/<view>-view.tsx`. */
export const viewEntry = (view: string) => `import { createApp } from "@tarve/core";
import { lucideReactAdapter, phosphorReactAdapter, reactSvgAdapter } from "@tarve/react-icons";
import { App } from "../${view}/${view}-view";
const app = createApp(App as any, { renderer: "cpu", debug: true, componentAdapters: [reactSvgAdapter, lucideReactAdapter, phosphorReactAdapter] });
await parity(app, async () => {
  const snapshot = await settle(app);
  await stage(app, "initial");
  const buttons = visible(snapshot, ["button", "pressable"]).slice(0, 3);
  if (buttons[0]) { app.debug({ type: "input", action: "move", ...centre(buttons[0]) }); await wait(250); }
  await stage(app, "hover");
  for (const button of buttons) { click(app, button); await wait(150); }
  const input = visible(await app.inspect(), ["input", "textarea"])[0];
  if (input) {
    click(app, input);
    await wait(100);
    app.debug({ type: "input", action: "text", text: "tarve 123" });
    app.debug({ type: "input", action: "key", text: "Tab" });
    await wait(150);
  }
  app.debug({ type: "input", action: "move", x: snapshot.width / 2, y: snapshot.height / 2 });
  app.debug({ type: "input", action: "wheel", deltaX: 0, deltaY: 240 });
  await wait(300);
  app.debug({ type: "input", action: "move", x: -1, y: -1 });
  await wait(400);
  await stage(app, "after");
  return { buttons: buttons.length, input: !!input };
});
`;

const FFI: Record<string, string> = { bun: "bun", node: "node", txiki: "txiki" };

export const SCENARIOS: Record<string, Scenario> = {
  // A single-line Input's textAlign (left, center, right, a right-to-left start, a centred
  // placeholder) and the sideways scroll of a focused line wider than its field.
  "input-align": {
    source: String.raw`import { Input, View, Window, createApp } from "@tarve/core";
const LONG = "The quick brown fox jumps over the lazy dog 0123456789";
const rows = [
  ["left", 10, "MMMM", "left", undefined], ["center", 52, "MMMM", "center", undefined], ["right", 94, "MMMM", "right", undefined],
  ["rtl", 136, "שלום עולם", "start", undefined], ["placeholder", 178, "", "center", "Search"], ["overflow", 220, LONG, "center", undefined],
] as const;
function View_() {
  return (
    <Window title="Input align parity" width={320} height={266} resizable={false} style={{ background: "#d4d4d8" }}>
      <View style={{ position: "relative", flex: 1 }}>
        {rows.map(([id, top, value, textAlign, placeholder]) => (
          <Input id={id} value={value} placeholder={placeholder}
            style={{ position: "absolute", left: 20, top, width: 240, height: 36, padding: { left: 8, right: 8 }, borderWidth: 0,
              radius: 0, background: "#ffffff", foreground: "#000000", placeholderColor: "#0000ff", caretColor: "#ffffff",
              outlineWidth: 0, fontSize: 18, textAlign }} />
        ))}
      </View>
    </Window>
  );
}
const app = createApp(View_, { renderer: "cpu", debug: true });
await parity(app, async () => {
  await settle(app);
  await stage(app, "initial");
  app.debug({ type: "input", action: "move", x: 140, y: 238 });
  app.debug({ type: "input", action: "down" });
  app.debug({ type: "input", action: "up" });
  app.debug({ type: "input", action: "key", text: "End" });
  await wait(300);
  await stage(app, "scrolled");
  const focused = (await app.inspect()).nodes.find((n: any) => n.id === "overflow");
  return { overflow: !!focused };
});
`,
  },

  // examples/editor-minimal: typing, the IME's composition and editing keys reach an editor the
  // app draws as text client events; it lays its lines out with layoutText, through the
  // runtime's FFI.
  "editor-minimal": {
    source: String.raw`import { createApp, layoutText, type CompositionEvent, type TextCommandEvent } from "@tarve/core";
import { Editor } from "../editor-minimal/editor";
import { App, sampleDocument } from "../editor-minimal/editor-minimal-view";
class Watched extends Editor {
  waiting: (() => void)[] = [];
  changed() { return new Promise<void>(resolve => this.waiting.push(resolve)); }
  settle() { for (const resolve of this.waiting.splice(0)) resolve(); }
  override input(text: string) { super.input(text); this.settle(); }
  override compose(event: CompositionEvent) { super.compose(event); this.settle(); }
  override command(event: TextCommandEvent) { super.command(event); this.settle(); }
}
const editor = new Watched(sampleDocument(10_000));
const app = createApp(() => <App editor={editor} />, { renderer: "cpu", debug: true });
async function send(action: string, text: string, cursor?: [number, number]) {
  const changed = editor.changed();
  app.debug({ type: "input", action, text, cursor } as any);
  await changed;
}
await parity(app, async () => {
  await settle(app);
  const focused = new Promise<void>(resolve => {
    const off = app.onEvent((event: any) => { if (event.type === "focus" && event.id === "editor") { off(); resolve(); } });
  });
  app.focus("editor");
  await focused;
  await send("text", "Typed ");
  app.debug({ type: "input", action: "imeEnable" });
  await send("imePreedit", "にほん", [9, 9]);
  await stage(app, "composing");
  const composing = { line: editor.shown(0), caret: editor.caret() };
  await send("imeCommit", "日本");
  await send("key", "ShiftArrowLeft");
  await send("key", "ShiftArrowLeft");
  const selected = editor.textBetween(...editor.range);
  await send("key", "Backspace");
  await send("key", "ModEnd");
  await send("text", "!");
  await stage(app, "edited");
  const sample = layoutText("abc אבג def 😀 ghi", { style: { fontSize: 16 }, width: 60 });
  const layout = {
    lines: sample.lines.map(line => [line.start, line.end, line.width, line.baseline]),
    hit: sample.hitTest(20, 5), caret: sample.caretRect(5), rects: sample.selectionRects(2, 9),
    moved: sample.moveVisually({ offset: 3, affinity: "downstream" }, "right"),
    graphemes: [sample.nextGrapheme(12), sample.previousGrapheme(14)], word: sample.wordAt(9),
  };
  sample.free();
  return { composing, selected, first: editor.lines[0], last: editor.lines.at(-1), focus: editor.focus, layout };
});
`,
  },

  // Right to left: a row and text from the right, logical padding (one bound to a signal) and
  // Tailwind's logical classes, a radio group's ArrowLeft to the next radio, and a sideways
  // scroll area that starts at its right end and reports CSS scrollLeft.
  rtl: {
    source: String.raw`import { Column, RadioGroup, Row, Scroll, Text, View, Window, createApp, signal } from "@tarve/core";
const pad = signal(4);
let selected = "a";
const positions: number[] = [];
function View_() {
  return (
    <Window title="RTL parity" width={360} height={240} resizable={false} style={{ background: "#ffffff" }}>
      <Column style={{ textDirection: "rtl", padding: 10, gap: 8 }}>
        <Row style={{ gap: 6, paddingInlineStart: pad }}>
          <View style={{ width: 40, height: 20, background: "#ef4444" }} />
          <View className="ps-4 pl-2 border-s-4 border-blue-500" style={{ width: 60, height: 20, background: "#22c55e" }} />
        </Row>
        <Text style={{ fontSize: 16, foreground: "#000000" }}>שלום עולם, hello</Text>
        <RadioGroup id="choices" orientation="horizontal" value={selected} onValueChange={value => { selected = value; app.update(); }}
          options={[{ value: "a", label: "A", id: "ra" }, { value: "b", label: "B", id: "rb" }, { value: "c", label: "C", id: "rc" }]} />
        <Scroll id="area" orientation="horizontal" onScrollPosition={position => positions.push(position.x)} style={{ width: 200, height: 40, shrink: 0 }}>
          <Row style={{ gap: 4 }}>{Array.from({ length: 12 }, (_, i) => <View key={i} style={{ width: 36, height: 30, shrink: 0, background: i % 2 ? "#a1a1aa" : "#3f3f46" }} />)}</Row>
        </Scroll>
      </Column>
    </Window>
  );
}
const app = createApp(View_, { renderer: "cpu", debug: true });
await parity(app, async () => {
  const snapshot = await settle(app);
  await stage(app, "initial");
  pad.value = 24;
  click(app, snapshot.nodes.find((n: any) => n.id === "ra"));
  await wait(100);
  app.debug({ type: "input", action: "key", text: "ArrowLeft" });
  app.scrollTo("area", { x: "end" });
  await wait(400);
  await stage(app, "after");
  return { selected, positions };
});
`,
  },

  // DataGrid's opt-in columns: a header's Ctrl+Right resize and Shift+Right move, a double click
  // on its edge fitting its widest text, cell edits (F2, a value validate refuses, Escape, Enter,
  // typing, Tab) and a sideways scroll under the columns frozen at each side.
  "data-grid": {
    source: String.raw`import { DataGrid, Window, createApp, type DataGridColumn } from "@tarve/core";
type Person = { id: number; name: string; city: string; age: number; note: string };
const rows: Person[] = Array.from({ length: 60 }, (_, i) => ({ id: i + 1, name: "Person " + (i + 1), city: i === 1 ? "Llanfairpwllgwyngyll" : "Rio", age: 20 + i, note: "Note " + (i + 1) }));
const all: Record<string, DataGridColumn<Person>> = {
  name: { key: "name", header: "Name", width: 100, frozen: "start" },
  city: { key: "city", header: "City", width: 90, resizable: true, reorderable: true },
  age: { key: "age", header: "Age", width: 70, reorderable: true, editable: true, editValue: row => String(row.age),
    validate: value => /^\d+$/.test(String(value)) ? undefined : "Age must be a whole number" },
  note: { key: "note", header: "Note", width: 260 },
  id: { key: "id", header: "Id", width: 50, frozen: "end" },
};
let order = ["name", "city", "age", "note", "id"];
const widths: Record<string, number> = {};
const log: unknown[] = [];
const seen: any[] = [];
const waiters = new Set<() => boolean>();
const record = (entry: any) => { seen.push(entry); for (const done of [...waiters]) if (done()) waiters.delete(done); };
/** Resolves with what found finds among what happens from now on; fails after 5 s. */
function after(label: string, found: (entry: any) => unknown): Promise<any> {
  const from = seen.length;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(label + ": timed out")), 5000);
    waiters.add(() => {
      for (const entry of seen.slice(from)) {
        const value = found(entry);
        if (value !== undefined) { clearTimeout(timer); resolve(value); return true; }
      }
      return false;
    });
  });
}
const app = createApp(() => (
  <Window title="DataGrid parity" width={420} height={300} resizable={false} style={{ background: "#ffffff" }}>
    <DataGrid id="g" rows={rows} rowKey={row => row.id} height={280} rowHeight={30}
      onColumnResize={(column, width) => { widths[column] = width; log.push(["resize", column, width]); record({ type: "resize", column, width }); }}
      onColumnReorder={next => { order = next; log.push(["reorder", next]); record({ type: "reorder" }); }}
      onCommit={({ row, key, column, value }) => { if (column === "age") row.age = Number(value); log.push(["commit", key, column, value]); record({ type: "commit" }); }}
      columns={order.map(key => widths[key] === undefined ? all[key]! : { ...all[key]!, width: widths[key] })} />
  </Window>
), { renderer: "cpu", debug: true });
app.onEvent((event: any) => record(event));
const key = (text: string) => app.debug({ type: "input", action: "key", text });
const type = (text: string) => app.debug({ type: "input", action: "text", text });
const focusOf = (id: string) => (entry: any) => entry.type === "focus" && entry.id === id ? true : undefined;
const happened = (type: string) => (entry: any) => entry.type === type ? true : undefined;
/** The node once the window shows it as wanted, looked at again after each frame. */
async function shown(id: string, wanted: (node: any, nodes: any[]) => boolean) {
  for (;;) {
    const painted = after("a frame showing " + id, happened("frame"));
    const nodes = (await app.inspect()).nodes;
    const node = nodes.find((n: any) => n.id === id);
    if (node && wanted(node, nodes)) { painted.catch(() => {}); return node; }
    await painted;
  }
}
await parity(app, async () => {
  await settle(app);
  await stage(app, "initial");
  let focused = after("the City header", focusOf("g-head-city"));
  app.focus("g-head-city");
  await focused;
  let changed = after("Ctrl+Right", happened("resize"));
  key("WordRight");
  await changed;
  changed = after("Shift+Right", happened("reorder"));
  key("ShiftArrowRight");
  await changed;
  const edge = await shown("g-resize-city", (node, nodes) => node.x > nodes.find((n: any) => n.id === "g-head-age").x);
  changed = after("the fit", entry => entry.type === "resize" && entry.width !== 100 ? true : undefined);
  app.debug({ type: "input", action: "move", ...centre(edge) });
  for (const action of ["down", "up", "down", "up"]) app.debug({ type: "input", action });
  await changed;
  focused = after("the Age cell", focusOf("g-cell-3-age"));
  app.focus("g-cell-3-age");
  await focused;
  focused = after("the editor from F2", focusOf("g-editor"));
  key("F2");
  await focused;
  key("SelectAll");
  type("x");
  key("Enter");
  focused = after("the cell after Escape", focusOf("g-cell-3-age"));
  key("Escape");
  await focused;
  focused = after("the editor from F2 again", focusOf("g-editor"));
  key("F2");
  await focused;
  changed = after("Enter's commit", happened("commit"));
  focused = after("the cell below", focusOf("g-cell-4-age"));
  key("SelectAll");
  type("42");
  key("Enter");
  await changed;
  await focused;
  focused = after("the editor from typing", focusOf("g-editor"));
  type("7");
  await focused;
  changed = after("Tab's commit", happened("commit"));
  focused = after("the next cell", focusOf("g-cell-4-city"));
  key("Tab");
  await changed;
  await focused;
  const body = await shown("g-body", () => true);
  app.debug({ type: "input", action: "move", ...centre(body) });
  app.debug({ type: "input", action: "wheel", deltaX: 120, deltaY: 0 });
  const name = await shown("g-head-name", () => true);
  await shown("g-head-age", node => node.x < name.x + name.width);
  await stage(app, "after");
  return { log, order, widths };
});
`,
  },

  // @tarve/router: <Link> pushes, a button pushes, Escape goes back, a button pops to the root,
  // a tab switch keeps each stack (screens kept alive), a relative link inside the Settings layout,
  // router.back() and forward() from code, and a guard redirecting a link.
  router: {
    source: String.raw`import { createApp } from "@tarve/core";
import { App, tabs } from "../router/router-view";
const app = createApp(App, { renderer: "cpu", debug: true, pointerEvents: true });
tabs.attach(app);
const steps: unknown[] = [];
const step = async (name: string) => {
  await wait(800);
  steps.push([name, tabs.active, tabs.route.path, tabs.canGoBack()]);
  await stage(app, name);
};
await parity(app, async () => {
  await settle(app);
  await step("people");
  click(app, await byText(app, "Ada Lovelace"));
  await step("person");
  click(app, await byText(app, /^Next: ?(Alan Turing)?$/));
  await step("next");
  app.debug({ type: "input", action: "key", text: "Escape" });
  await step("escape");
  click(app, await byText(app, "All people"));
  await step("root");
  click(app, await byText(app, "Settings"));
  await step("settings");
  click(app, await byText(app, "About this example"));
  await step("about");
  tabs.back();
  await step("back");
  tabs.forward();
  await step("forward");
  click(app, await byText(app, "Admin"));
  await step("redirected");
  return { steps };
});
`,
  },

  // @tarve/ui-extra's gallery: the toolbar roves and its menu button opens and chooses, the find
  // bar counts and steps through matches, the grid view of 100,000 tiles moves, selects and jumps
  // to its end with keys; and the shortcut helpers (a Russian layout's key, Unicode regular
  // expressions, macOS's symbols) give the same answers on every runtime.
  "ui-extra": {
    source: String.raw`import { createApp } from "@tarve/core";
import { attachShortcutRecorders, findMatches, formatShortcut, readChord, shortcutConflicts } from "@tarve/ui-extra";
import { App, state } from "../ui-extra/ui-extra-view";
const app = createApp(App, { renderer: "cpu", debug: true, keyboardEvents: true });
attachShortcutRecorders(app);
const steps: unknown[] = [];
const key = (text: string) => app.debug({ type: "input", action: "key", text });
async function until(what: string, test: (snapshot: any) => boolean) {
  for (let i = 0; i < 250; i++) {
    const snapshot = await app.inspect();
    if (test(snapshot)) return snapshot;
    await wait(20);
  }
  throw new Error("Timed out waiting for " + what);
}
const text = (snapshot: any, id: string) => snapshot.nodes.find((n: any) => n.id === id)?.text ?? null;
const step = async (name: string, focused: string | null) => {
  const snapshot = await until(name + " (focus on " + focused + ")", s => s.focused === focused);
  steps.push([name, snapshot.focused, state.log, state.selection.length, text(snapshot, "find-status")]);
  await stage(app, name);
};
await parity(app, async () => {
  await settle(app);
  await step("initial", null);
  app.focus("toolbar-bold");
  await until("the toolbar's focus", s => s.focused === "toolbar-bold");
  key("ArrowRight");
  key("ArrowRight");
  await step("roved", "toolbar-undo");
  key("End");
  await until("the toolbar's end", s => s.focused === "toolbar-settings");
  key("Home");
  key("ArrowRight");
  key("ArrowRight");
  key("ArrowRight");
  key("ArrowRight");
  key("ArrowDown");
  await step("menu", "toolbar-insert-menu-image");
  key("ArrowDown");
  key("Enter");
  await step("chosen", "toolbar-insert");
  app.focus("find-query");
  await until("the find field's focus", s => s.focused === "find-query");
  app.debug({ type: "input", action: "text", text: "photos" });
  await until("the match count", s => text(s, "find-status") === "1 of 2");
  key("Enter");
  await until("the next match", s => text(s, "find-status") === "2 of 2");
  app.blur();
  await step("found", null);
  app.focus("tiles");
  await until("the grid's focus", s => s.focused === "tiles");
  key("ArrowRight");
  key("Space");
  key("ShiftArrowRight");
  key("ShiftArrowDown");
  await until("the selection", () => state.selection.length > 1);
  await step("selected", "tiles");
  key("ModEnd");
  key("Space");
  await until("the last tile", s => s.nodes.some((n: any) => n.id === "tiles-item-99999"));
  await step("end", "tiles");
  return {
    steps,
    chord: readChord({ key: "с", code: "KeyC", ctrlKey: true, altKey: false, shiftKey: true, metaKey: false, shortcut: "Ctrl+Shift+С", shortcutFallback: "Ctrl+Shift+C" }),
    punctuation: readChord({ key: ".", code: "Slash", ctrlKey: true, altKey: false, shiftKey: false, metaKey: false, shortcut: "Ctrl+/" }),
    conflicts: shortcutConflicts({ logical: "Ctrl+С", physical: "Ctrl+C" }, [{ id: "copy", label: "Copy", keys: "Ctrl+C" }]).map(entry => entry.id),
    mac: formatShortcut("Ctrl+Alt+Shift+Meta+ArrowLeft", "mac"),
    unicode: findMatches("Ünïcode ÜNÏ ünï", { text: "\\p{Lu}{3}", caseSensitive: true, wholeWord: true, regex: true }).matches,
    folded: findMatches("Straße STRASSE straße", { text: "STRASSE", caseSensitive: false, wholeWord: false, regex: false }).matches.length,
  };
});
`,
  },

  // @tarve/plugin-maps: tiles from a local server (the harness's, the same for every run) load
  // through the runtime, then the keyboard pans (an arrow), typing + zooms and the wheel zooms at
  // the pointer, each awaited by the view it settles on; those views must match Bun's. The
  // stages leave out the tiles and their layers, which come and go as fast as each runtime loads,
  // and take no capture.
  maps: {
    prepare: () => {
      const server = Bun.serve({
        port: 0,
        hostname: "127.0.0.1",
        fetch(request) {
          const match = new URL(request.url).pathname.match(/^\/(\d+)\/(\d+)\/(\d+)\.png$/);
          if (!match) return new Response("", { status: 404 });
          return new Response(tilePng(Number(match[1]), Number(match[2]), Number(match[3])), { headers: { "content-type": "image/png", "cache-control": "no-store" } });
        },
      });
      server.unref();
      process.env.TARVE_PARITY_TILES = `http://127.0.0.1:${server.port}/{z}/{x}/{y}.png`;
    },
    source: String.raw`import { Window, createApp, createRef } from "@tarve/core";
import maps, { MapView, type MapController, type MapViewState } from "@tarve/plugin-maps";
const map = createRef<MapController>();
const views: string[] = [];
let loads = 0;
const view = (state: MapViewState) => [state.zoom.toFixed(6), state.center.lat.toFixed(6), state.center.lng.toFixed(6)].join(" ");
/** Checks run on each tile load and each view the map settles on. */
const waiting = new Set<() => void>();
const heard = () => { for (const check of [...waiting]) check(); };
function until(what: string, done: () => boolean): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { waiting.delete(check); reject(new Error("no " + what + " within 20 s (" + loads + " tiles, views " + views.join("; ") + ")")); }, 20_000);
    const check = () => { if (!done()) return; clearTimeout(timer); waiting.delete(check); resolve(); };
    waiting.add(check);
    check();
  });
}
const app = createApp(() => (
  <Window title="Maps parity" width={512} height={384} resizable={false}>
    <MapView id="map" ref={map} tiles={{ url: process.env.TARVE_PARITY_TILES!, attribution: "Parity tiles" }} center={[38.7223, -9.1393]} zoom={5}
      onTileLoad={() => { loads++; heard(); }} onViewChange={state => { views.push(view(state)); heard(); }} />
  </Window>
), { renderer: "cpu", debug: true, plugins: [maps] });
async function mapStage(name: string) {
  stages[name] = nodes(await app.inspect()).filter((node: unknown[]) => !/^map-(tile|level)-/.test(String(node[0])));
}
/** Sends one input and waits for the view the map settles on after it. */
async function moved(what: string, send: () => void) {
  const before = views.length;
  send();
  await until("view after " + what, () => views.length > before);
}
await parity(app, async () => {
  await app.ready;
  // A 512x384 view at zoom 5 shows at least 2x2 tiles.
  await until("first view and tiles", () => views.length > 0 && loads >= 4);
  await mapStage("initial");
  app.focus("map");
  await moved("ArrowRight", () => app.debug({ type: "input", action: "key", text: "ArrowRight" }));
  await moved("+", () => app.debug({ type: "input", action: "text", text: "+" }));
  await moved("the wheel", () => {
    app.debug({ type: "input", action: "move", x: 128, y: 96 });
    app.debug({ type: "input", action: "wheel", deltaX: 0, deltaY: -240 });
  });
  await mapStage("after");
  return { views, final: view(map.current!.view) };
});
`,
  },

  // @tarve/transitions: a row's photo flies into its page and Escape sends it back (a shared
  // element across a router stack), then the stepper's pages slide forward and back.
  transitions: {
    source: String.raw`import { createApp } from "@tarve/core";
import { App, gallery } from "../transitions/transitions-view";
const app = createApp(App, { renderer: "cpu", debug: true, pointerEvents: true });
gallery.attach(app);
const steps: unknown[] = [];
const step = async (name: string) => {
  await wait(800);
  steps.push([name, gallery.route.path, gallery.canGoBack()]);
  await stage(app, name);
};
await parity(app, async () => {
  await settle(app);
  await step("list");
  click(app, await byText(app, "Photo 3"));
  await step("photo");
  app.debug({ type: "input", action: "key", text: "Escape" });
  await step("escape");
  click(app, await byText(app, "Next"));
  await step("next");
  click(app, await byText(app, "Previous"));
  await step("previous");
  return { steps };
});
`,
  },

  // Deep links and file associations: the launch's own link and file reach onOpenUrl and
  // onOpenFiles, then a second launch hands its link and file to this (single) instance.
  // Windows: registerProtocol/registerFileType write HKCU (a throwaway scheme and type,
  // removed again), read back with reg.exe. Linux: the same into a throwaway XDG data and
  // config home (desktop entries, shared-mime-info through update-mime-database, xdg-mime
  // defaults), read back with xdg-mime: every runtime runs those tools with spawnSync.
  "deep-link": {
    args: ["tarvedemo://hello/world?x=1", "note.tarvedemo"],
    source: String.raw`import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, relative } from "node:path";
import { Column, Text, Window, createApp, registerFileType, registerProtocol, requestSingleInstance, unregisterFileType, unregisterProtocol } from "@tarve/core";
const instance = await requestSingleInstance({ id: "dev.tarve.runtime-parity.deep-link", schemes: ["tarvedemo"] });
if (!instance.primary) process.exit(0);
const opened: string[] = [];
const forwarded: unknown[] = [];
function View() {
  return (
    <Window title="Deep links" width={560} height={320}>
      <Column padding={20} gap={8}>
        {opened.length ? opened.map(line => <Text size={13}>{line}</Text>) : <Text size={13}>Nothing yet.</Text>}
      </Column>
    </Window>
  );
}
const app = createApp(View, { renderer: "cpu", debug: true, protocols: ["tarvedemo"], fileTypes: [{ ext: "tarvedemo", name: "Parity" }] });
instance.onSecondInstance(launch => { forwarded.push(launch.urls); });
app.onOpenUrl((url, event) => { opened.push((event.initial ? "launch" : "forwarded") + " link " + url); app.update(); });
app.onOpenFiles((files, event) => {
  for (const file of files) opened.push((event.initial ? "launch" : "forwarded") + " file " + relative(event.cwd, file));
  app.update();
});
await parity(app, async () => {
  await settle(app);
  await stage(app, "launch");
  // The same app again: a runtime runs its script, an executable is the app.
  const script = /^(bun|node|tjs|txiki)(\.exe)?$/i.test(basename(process.execPath)) ? [process.argv[1]!] : [];
  const second = spawn(process.execPath, [...script, "tarvedemo://second/launch?y=2", "second.tarvedemo"], { stdio: "ignore" });
  const secondExit = await new Promise(resolve => { second.on("exit", code => resolve(code)); second.on("error", error => resolve(String(error))); });
  for (let i = 0; i < 100 && opened.length < 4; i++) await wait(50);
  await wait(300);
  await stage(app, "forwarded");
  let registry: unknown = process.platform;
  if (process.platform === "win32") {
    const query = (key: string) => {
      const answer = spawnSync("reg.exe", ["query", "HKCU\\Software\\Classes\\" + key, "/ve"], { encoding: "utf8", windowsHide: true });
      return answer.status === 0 ? String(answer.stdout).trim().split(/\r?\n/).pop()!.trim().replace(/\s+/g, " ") : "absent";
    };
    const command = ["C:\\Tarve Parity\\parity.exe", "--from-shell"];
    const type = { ext: "tarveparity", name: "Tarve parity file" };
    registerProtocol("tarveparity", { name: "Tarve parity", command });
    registerFileType(type, { progId: "Tarve.Parity.tarveparity", command });
    const registered = [query("tarveparity"), query("tarveparity\\shell\\open\\command"), query(".tarveparity"), query("Tarve.Parity.tarveparity\\shell\\open\\command")];
    unregisterProtocol("tarveparity");
    unregisterFileType(type, { progId: "Tarve.Parity.tarveparity" });
    registry = { registered, removed: [query("tarveparity"), query("Tarve.Parity.tarveparity")] };
  } else if (process.platform === "linux") {
    const home = mkdtempSync(join(tmpdir(), "tarve-parity-xdg-"));
    process.env.XDG_DATA_HOME = join(home, "data");
    process.env.XDG_CONFIG_HOME = join(home, "config");
    mkdirSync(process.env.XDG_CONFIG_HOME, { recursive: true });
    const applications = join(home, "data", "applications");
    const globs = () => existsSync(join(home, "data", "mime", "globs2")) && readFileSync(join(home, "data", "mime", "globs2"), "utf8").includes("*.tarveparity");
    const query = (mime: string) => {
      const answer = spawnSync("xdg-mime", ["query", "default", mime], { encoding: "utf8" });
      return answer.status === 0 ? String(answer.stdout).trim() || "none" : "exit " + answer.status;
    };
    const command = ["/opt/Tarve Parity/parity", "--from-shell"];
    const type = { ext: "tarveparity", name: "Tarve parity file" };
    try {
      registerProtocol("tarveparity", { name: "Tarve parity", command });
      registerFileType(type, { command });
      const entries = readdirSync(applications).sort();
      const line = (file: string, key: string) => readFileSync(join(applications, file), "utf8").split("\n").find(text => text.startsWith(key + "="));
      const mime = line("tarve-file-tarveparity-handler.desktop", "MimeType")!.slice(9, -1);
      const registered = { entries, exec: entries.map(file => line(file, "Exec")), mime, scheme: query("x-scheme-handler/tarveparity"), file: query(mime), globs: globs() };
      unregisterProtocol("tarveparity");
      unregisterFileType(type);
      registry = { registered, removed: { entries: readdirSync(applications), scheme: query("x-scheme-handler/tarveparity"), file: query(mime), globs: globs() } };
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }
  return { args: instance.launch.args.slice(0, -1), urls: instance.launch.urls, opened, forwarded, secondExit, registry };
});
`,
  },

  // share / getCurrentPosition / watchPosition / authenticate: argument checks, then every
  // request through the native fake provider (TARVE_DEVICE=fake, native/src/device/fake.rs):
  // no share UI, location source or Hello prompt, so the whole answers are compared. The real
  // services: scripts/smoke-device-real.tsx (manual, not in verify).
  device: {
    env: { TARVE_DEVICE: "fake" },
    source: String.raw`import { Column, Text, Window, authenticate, createApp, getCurrentPosition, share, watchPosition } from "@tarve/core";
const lines: string[] = [];
function View() {
  return (
    <Window title="Device APIs" width={640} height={360}>
      <Column padding={16} gap={6}>
        <Text size={15}>Device APIs</Text>
        {lines.map(line => <Text size={12}>{line}</Text>)}
      </Column>
    </Window>
  );
}
const app = createApp(View, { renderer: "cpu", debug: true });
const rejected = (error: Error) => "rejects " + error.name + ": " + error.message;
/** The answer, or "pending" when the fake provider did not answer within 5 s. */
const answer = (promise: Promise<unknown>) => Promise.race([promise.then(value => value, rejected), wait(5000).then(() => "pending")]);
/** The first count answers of a watch, then 300 ms more (nothing may follow its stop). */
const watch = (count: number, highAccuracy: boolean) => new Promise(resolve => {
  const answers: unknown[] = [];
  let stop = () => {};
  const timer = setTimeout(() => { stop(); resolve({ pending: answers }); }, 5000);
  stop = watchPosition(answer => {
    answers.push(answer);
    if (answers.length === count) { clearTimeout(timer); stop(); setTimeout(() => resolve(answers), 300); }
  }, { highAccuracy });
});
await parity(app, async () => {
  await settle(app);
  await stage(app, "initial");
  const result: Record<string, any> = {};
  // First a request that opens nothing on any OS: without the fake provider, stop here.
  result.timeout = await answer(getCurrentPosition({ timeoutMs: 0 }));
  if (result.timeout?.error !== "no fix within 0 ms") throw new Error("TARVE_DEVICE=fake did not reach the native library: " + JSON.stringify(result.timeout));
  result.shareInvalid = await share({} as any).then(value => value, rejected);
  result.authenticateInvalid = await authenticate({ reason: " " }).then(value => value, rejected);
  result.positionInvalid = await getCurrentPosition({ timeoutMs: -1 }).then(value => value, rejected);
  result.share = await answer(share({ title: "Tarve parity", text: "Tarve runtime parity", files: [out + "-initial.png"] }));
  const missing = out + "-missing.txt";
  const shareMissing: any = await answer(share({ files: [missing] }));
  result.shareMissing = { ...shareMissing, error: shareMissing.error?.replace(missing, "<missing>") };
  result.position = await answer(getCurrentPosition({ highAccuracy: true, timeoutMs: 3000 }));
  result.positionLow = await answer(getCurrentPosition());
  result.watch = await watch(3, true);
  result.watchStopped = await watch(1, false);
  result.authenticate = await answer(authenticate({ reason: "Tarve runtime parity" }));
  result.authenticateCanceled = await answer(authenticate({ reason: "Tarve runtime parity [fake:canceled]" }));
  result.authenticateUnsupported = await answer(authenticate({ reason: "[fake:unsupported]" }));
  for (const [name, value] of Object.entries(result)) lines.push(name + ": " + JSON.stringify(value).slice(0, 90));
  app.update();
  await wait(300);
  await stage(app, "results");
  return result;
});
`,
  },

  // examples/plugin-hello: the Rust cdylib's hello_add through the runtime's FFI. Executables
  // must carry the library (`tarve build` embeds it for every runtime).
  "plugin-hello": {
    dir: "plugin-hello/_runtime-parity",
    prepare: root => {
      execFileSync("cargo", ["build", "--release", "--manifest-path", join(root, "examples/plugin-hello/native/Cargo.toml")], { stdio: "inherit" });
    },
    source: String.raw`import { basename } from "node:path";
import { Column, Text, Window, createApp } from "@tarve/core";
import hello from "../plugin";
let shown = "Calling hello_add";
function View() {
  return (
    <Window title="Plugin hello" width={420} height={200}>
      <Column padding={24} gap={10}><Text size={18}>{shown}</Text></Column>
    </Window>
  );
}
const app = createApp(View, { renderer: "cpu", debug: true, plugins: [hello] });
await parity(app, async () => {
  await settle(app);
  await stage(app, "initial");
  const sum = await hello.client(app).add(40, 2);
  const wrapped = await hello.client(app).add(2147483647, 1);
  const info = await hello.client(app).info();
  shown = "40 + 2 = " + sum + ", i32 max + 1 = " + wrapped;
  app.update();
  await wait(300);
  await stage(app, "called");
  const embedded = (globalThis as any)[Symbol.for("tarve.pluginNatives")]?.["tarve-plugin-hello"];
  return { sum, wrapped, target: info.target, ready: info.ready, library: basename(info.library), runtime: { ffi: info.ffi, embedded: !!embedded } };
});
`,
    runtime: variant => ({ ffi: FFI[variant.split("-")[0]!], embedded: variant !== "bun" }),
  },

  // plugins/terminal: output fed to a terminal drawn on its canvas (title, colours, wide cells), a
  // program on the pseudo terminal and its exit code: the library's calls and its events
  // (tarve_plugin_emit from its own threads) through each runtime's FFI.
  "plugin-terminal": {
    dir: "../plugins/terminal/_runtime-parity",
    prepare: root => {
      execFileSync("cargo", ["build", "--release", "--manifest-path", join(root, "plugins/terminal/native/Cargo.toml"), "--target-dir", join(root, "plugins/terminal/native/target")], { stdio: "inherit" });
    },
    source: String.raw`import { Window, createApp } from "@tarve/core";
import terminal, { Terminal, type TerminalSession } from "../src/index";
let session: TerminalSession | undefined;
const app = createApp(() => (
  <Window title="Plugin terminal" width={480} height={200}>
    {session ? <Terminal id="term" session={session} style={{ flex: 1 }} /> : null}
  </Window>
), { renderer: "cpu", debug: true, plugins: [terminal] });
await parity(app, async () => {
  await settle(app);
  session = await terminal.client(app).create({ cols: 40, rows: 6 });
  session.feed("\x1b]0;parity title\x07\x1b[1;32mgreen\x1b[0m text\r\n\x1b[38;2;255;128;0mtrue colour\x1b[0m \u6f22\u5b57");
  app.update();
  for (let i = 0; i < 100 && !(await app.inspect()).nodes.some((n: any) => n.id === "term-canvas" && n.width > 0); i++) await wait(20);
  await wait(400);
  await stage(app, "fed");
  const windows = process.platform === "win32";
  const program = await terminal.client(app).open(windows ? { program: "cmd.exe", args: ["/d", "/c", "echo parity-pty&& exit 4"] } : { program: "/bin/sh", args: ["-c", "echo parity-pty; exit 4"] });
  const code = await program.exited;
  const ran = program.text(0, 24).includes("parity-pty");
  program.close();
  const embedded = (globalThis as any)[Symbol.for("tarve.pluginNatives")]?.["@tarve/plugin-terminal"];
  return { text: session.text(0, 2), title: session.title ?? null, code, ran, runtime: { embedded: !!embedded } };
});
`,
    runtime: variant => ({ embedded: variant !== "bun" }),
  },

  // plugins/purchases: on Windows the plugin's library answers through each runtime's FFI and
  // tarve_plugin_emit, from a thread of its own, that an unpackaged app has no Store; on Linux
  // the plugin answers unsupported without a library. Executables must carry the Windows library.
  "plugin-purchases": {
    dir: "../plugins/purchases/_runtime-parity",
    prepare: root => {
      if (process.platform === "win32") execFileSync("bun", [join(root, "plugins/purchases/scripts/build-native.ts")], { stdio: "inherit" });
    },
    source: String.raw`import { Column, Text, Window, createApp } from "@tarve/core";
import { purchasesPlugin, type PurchaseUpdate } from "../src/index";
const purchases = purchasesPlugin({ products: [{ id: "remove_ads", type: "non-consumable" }] });
let shown = "Asking the store";
function View() {
  return (
    <Window title="Plugin purchases" width={520} height={260}>
      <Column padding={24} gap={10}><Text size={14}>{shown}</Text></Column>
    </Window>
  );
}
const app = createApp(View, { renderer: "cpu", debug: true, plugins: [purchases] });
await parity(app, async () => {
  await settle(app);
  await stage(app, "initial");
  const client = purchases.client(app);
  const update = await new Promise<PurchaseUpdate>(resolve => { void client.onUpdate(resolve); });
  const availability = await client.availability();
  const products = await client.products().then(list => list.length, (error: any) => error.code + ": " + error.message);
  shown = availability.supported ? "Store connected" : "Unavailable: " + availability.reason;
  app.update();
  await wait(300);
  await stage(app, "answered");
  const embedded = (globalThis as any)[Symbol.for("tarve.pluginNatives")]?.["@tarve/plugin-purchases"];
  return { availability, products, update: update.status === "failed" ? [update.status, update.error.code] : update.status, runtime: { embedded: !!embedded } };
});
`,
    runtime: variant => ({ embedded: process.platform === "win32" && variant !== "bun" }),
  },

  // plugins/push: on Windows its library answers through the runtime's FFI (push_support's
  // buffer) why WNS cannot work in an unpackaged process; on Linux the plugin says why itself.
  "plugin-push": {
    dir: "../plugins/push/_runtime-parity",
    prepare: root => {
      if (process.platform === "win32") {
        const native = join(root, "plugins/push/native");
        execFileSync("cargo", ["build", "--release", "--manifest-path", join(native, "Cargo.toml"), "--target-dir", join(native, "target")], { stdio: "inherit" });
      }
    },
    source: String.raw`import { Column, Text, Window, createApp } from "@tarve/core";
import push from "../src/index.ts";
let shown = "Asking";
function View() {
  return (
    <Window title="Plugin push" width={520} height={200}>
      <Column padding={24}><Text size={14}>{shown}</Text></Column>
    </Window>
  );
}
const app = createApp(View, { renderer: "cpu", debug: true, plugins: [push] });
await parity(app, async () => {
  await settle(app);
  const client = push.client(app);
  const support = await client.support();
  const register = await client.register();
  shown = support.supported ? "supported" : support.reason;
  app.update();
  await wait(300);
  await stage(app, "answered");
  return { support, register };
});
`,
  },

  // TARVE_INSPECTOR=1 (what `tarve dev --inspect` sets): the inspector window opens beside the
  // app with its component tree, render counts and the selected node's details.
  inspector: {
    env: { TARVE_INSPECTOR: "1" },
    source: String.raw`import { Button, Column, Text, Window, createApp } from "@tarve/core";
let count = 0;
function Counter(props: { value: number }) {
  return <Text id="count">{"count " + props.value}</Text>;
}
function View() {
  return (
    <Window title="Inspector parity" width={480} height={300}>
      <Column padding={16} gap={8}>
        <Counter value={count} />
        <Button id="bump" onClick={() => { count++; }}>Bump</Button>
      </Column>
    </Window>
  );
}
const app = createApp(View, { renderer: "cpu", debug: true });
await parity(app, async () => {
  await settle(app);
  const inspector = (app as any)[Symbol.for("tarve.inspector")];
  if (!inspector) throw new Error("TARVE_INSPECTOR=1 created no inspector");
  for (let i = 0; i < 250 && !inspector.window; i++) await wait(40);
  const panel = inspector.window;
  if (!panel) throw new Error("The inspector window did not open");
  await settle(panel);
  count++;
  app.update();
  await wait(300);
  inspector.select("h:bump");
  await inspector.refreshBoxes();
  await inspector.refreshDetail();
  // A live style edit, and the box model overlay over the selected button.
  const edited = inspector.editStyle("bump", "padding", "12");
  // A refused edit says why in the checker's words, never a JavaScript engine's.
  const refused = inspector.editStyle("bump", "boxShadow", "{ y: 2 }") ? "accepted" : inspector.state.editError;
  await inspector.refreshBoxes();
  await inspector.refreshDetail();
  // The event log shows wall-clock times: compare its count, not its rows.
  const events = inspector.state.eventsTotal;
  inspector.state.events = [];
  panel.update();
  await wait(500);
  const overlays = (await stage(app, "app")).nodes.filter((n: any) => n.id.startsWith("__tarve-inspector-selection-")).map((n: any) => n.id.replace(/-\d+$/, "")).sort();
  await stage(panel, "inspector");
  const texts = (await panel.inspect()).nodes.map((n: any) => n.text).filter(Boolean).join("\n");
  return {
    tree: /<Counter>/.test(texts), renders: /×2/.test(texts), style: /Computed style/.test(texts),
    selected: inspector.state.selected, layout: !!inspector.state.layout, events,
    edited, refused, marked: /padding \*/.test(texts), padding: inspector.state.detail?.boxes.bump?.detail?.padding, overlays: [...new Set(overlays)],
  };
});
`,
  },
};
