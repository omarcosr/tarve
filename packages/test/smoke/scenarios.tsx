/**
 * The @tarve/test scenarios every runtime runs: Bun (`bun test`), Node.js (`node --test`) and
 * txiki.js (an executable), from scenarios.test.ts and txiki.ts. They use only the package API
 * and plain thrown errors, so no runner's `expect` is needed (txiki.js has none).
 */
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  Button, Checkbox, Column, DataGrid, ErrorBoundary, Field, Image, Input, Pressable, Row, Scroll, Svg, Switch, Text, TreeView, View, Window, component, computed, createRef, darkTheme, effect,
  onCleanup, onMount, signal, systemAppearance, viewport, type Child, type RgbaImage,
} from "@tarve/core";
import { renderToRgba } from "@tarve/headless";
import counterSnapshot from "../__snapshots__/counter.png" with { type: "file" };
import { cleanup, clipboard, fireEvent, installClock, render, toMatchImageSnapshot, waitFor, type RenderResult } from "../src/index";

export interface Scenario {
  name: string;
  run(): Promise<void>;
}

function equal(actual: unknown, expected: unknown, what: string): void {
  if (!Object.is(actual, expected)) throw new Error(`${what}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

function throws(callback: () => unknown, pattern: RegExp, what: string): void {
  try {
    callback();
  } catch (error) {
    if (pattern.test(error instanceof Error ? error.message : String(error))) return;
    throw new Error(`${what}: threw ${String(error)}, expected ${pattern}`);
  }
  throw new Error(`${what}: did not throw`);
}

async function rejects(promise: Promise<unknown>, pattern: RegExp, what: string): Promise<void> {
  try {
    await promise;
  } catch (error) {
    if (pattern.test(error instanceof Error ? error.message : String(error))) return;
    throw new Error(`${what}: rejected with ${String(error)}, expected ${pattern}`);
  }
  throw new Error(`${what}: did not reject`);
}

export function Counter(props: { state: { count: number } }) {
  const { state } = props;
  return (
    <Column gap={8} padding={16}>
      <Text id="count">Count: {String(state.count)}</Text>
      <Row gap={8}>
        <Button id="dec" onClick={() => state.count--}>Decrement</Button>
        <Button id="inc" onClick={() => state.count++}>Increment</Button>
      </Row>
    </Column>
  );
}

/** The frame stored in __snapshots__/counter.png: the counter at 3 in a 320×160 dark Window. */
export function renderCounterFrame(state = { count: 3 }): Promise<RenderResult> {
  return render(() => (
    <Window width={320} height={160} theme={darkTheme}>
      <Counter state={state} />
    </Window>
  ));
}

function ink(image: RgbaImage): number {
  let painted = 0;
  for (let i = 0; i < image.rgba.length; i += 4) {
    if (Math.abs(image.rgba[i]! - image.rgba[0]!) + Math.abs(image.rgba[i + 1]! - image.rgba[1]!) + Math.abs(image.rgba[i + 2]! - image.rgba[2]!) > 48) painted++;
  }
  return painted;
}

export const scenarios: Scenario[] = [
  {
    name: "renders a view to pixels at the requested size and scale",
    async run() {
      const image = await renderToRgba(<Button>Save</Button>, { width: 200, height: 100, scale: 2 });
      equal(image.width, 400, "width");
      equal(image.height, 200, "height");
      if (ink(image) < 200) throw new Error(`only ${ink(image)} painted pixels`);
    },
  },
  {
    name: "counter: clicks through native hit testing update the text",
    async run() {
      const state = { count: 0 };
      const view = await render(<Counter state={state} />, { width: 320, height: 160 });
      equal(view.getByText("Count: 0").id, "count", "getByText id");
      await fireEvent.click(view.getByRole("button", { name: "Increment" }));
      await view.fireEvent.click(view.getByText("Increment"));
      equal(state.count, 2, "count after two clicks");
      equal(view.getByTestId("count").text, "Count: 2", "rendered text");
      equal(view.queryByText("Count: 0"), null, "old text");
      await view.fireEvent.click("dec", { via: "event" });
      equal(view.getByTestId("count").text, "Count: 1", "text after a click event");
    },
  },
  {
    name: "typing into an input: label queries, onChange and {Enter} submit",
    async run() {
      let name = "";
      let submitted = "";
      const view = await render(() => (
        <Column gap={8} padding={16}>
          <Field label="Your name">
            <Input id="name" value={name} placeholder="Ada Lovelace" onChange={(next) => (name = next)} onSubmit={(value) => (submitted = value)} />
          </Field>
          <Text>Hello {name || "stranger"}</Text>
        </Column>
      ));
      const field = view.getByLabel("Your name");
      equal(field.id, "name", "labelled field");
      equal(view.getByRole("textbox", { name: "Your name" }), field, "textbox by name");
      await fireEvent.type(field, "Grace");
      equal(name, "Grace", "onChange value");
      equal(field.value, "Grace", "field value");
      equal(view.getByDisplayValue("Grace"), field, "by display value");
      view.getByText("Hello Grace");
      await fireEvent.type(field, " Hopper{Enter}");
      equal(submitted, "Grace Hopper", "submitted value");
      await fireEvent.clear(field);
      equal(name, "", "cleared value");
      await view.findByText("Hello stranger");
    },
  },
  {
    name: "a text field's editing API: setSelectionRange, selectionChange and setRangeText undone in one step",
    async run() {
      let value = "hello world";
      const changes: string[] = [];
      const selections: string[] = [];
      const view = await render(() => (
        <Input id="field" value={value} onChange={(next) => { value = next; changes.push(next); }}
          onSelectionChange={({ start, end, direction }) => selections.push(`${start}-${end} ${direction}`)} />
      ));
      const field = view.app.textField("field");
      equal(field.selection(), null, "no selection without focus");
      field.setSelectionRange(6, 11, "backward");
      await waitFor(() => equal(selections.at(-1), "6-11 backward", "selectionChange"));
      equal((await view.app.inspect()).focused, "field", "focused by setSelectionRange");
      const selected = field.selection();
      equal(`${selected?.start}-${selected?.end} ${selected?.direction}`, "6-11 backward", "selection()");
      field.setRangeText("👋", 0, 5, "select");
      await waitFor(() => equal(view.getByTestId("field").value, "👋 world", "replaced value"));
      equal(changes.join("|"), "👋 world", "onChange as typing");
      await waitFor(() => equal(selections.at(-1), "0-2 forward", "the replacement selected, in UTF-16 units"));
      await view.fireEvent.key("Undo", "field");
      await waitFor(() => equal(view.getByTestId("field").value, "hello world", "one undo step"));
      equal(changes.join("|"), "👋 world|hello world", "onChange after undo");
    },
  },
  {
    name: "role queries: implicit and declared roles, names and states",
    async run() {
      let agree = false;
      let dark = true;
      const view = await render(() => (
        <Column gap={8} padding={16}>
          <Button>Save</Button>
          <Button variant="outline" disabled>Cancel</Button>
          <Checkbox label="I agree" checked={agree} onCheckedChange={(next) => (agree = next)} />
          <Switch label="Dark mode" checked={dark} onCheckedChange={(next) => (dark = next)} />
          <Input placeholder="Search" type="search" />
        </Column>
      ));
      equal(view.getAllByRole("button").map((button) => button.name).join(","), "Save,Cancel", "button names");
      equal(view.getByRole("button", { name: "Cancel" }).disabled, true, "disabled button");
      equal(view.getByRole("searchbox").placeholder, "Search", "searchbox");
      equal(view.queryByRole("slider"), null, "no slider");
      throws(() => view.getByRole("button"), /Found 2 elements by role "button"/, "ambiguous getByRole");
      throws(() => view.getByRole("link"), /Unable to find an element by role "link"/, "missing getByRole");
      const checkbox = view.getByRole("checkbox", { name: "I agree" });
      await fireEvent.click(checkbox);
      equal(agree, true, "checkbox handler");
      equal(view.getByRole("checkbox", { checked: true }), checkbox, "checked state");
      await fireEvent.click(view.getByRole("switch", { name: "Dark mode" }));
      equal(dark, false, "switch handler");
    },
  },
  {
    name: "ARIA: declared roles and states, a canvas's virtual nodes taking actions, and announcements",
    async run() {
      const actions: string[] = [];
      const view = await render(
        <Column>
          <View role="navigation" aria-label="Main"><Button id="bold" aria-pressed="mixed">B</Button></View>
          <canvas id="chart" width={100} height={100} role="figure" aria-label="Sales" onAccessibleAction={(event) => actions.push(`${event.node} ${event.action} ${event.value ?? ""}`.trim())}
            aria={{ nodes: [
              { id: "bar-1", role: "button", label: "January", x: 0, y: 0, width: 20, height: 80, actions: ["click"] },
              { id: "zoom", role: "slider", label: "Zoom", valueNow: 2, x: 0, y: 80, width: 100, height: 10, actions: ["setValue"] },
            ] }} />
        </Column>,
      );
      equal(view.getByRole("navigation", { name: "Main" }).role, "navigation", "landmark role");
      equal(view.getByRole("button", { pressed: "mixed" }).id, "bold", "mixed pressed state");
      const chart = view.getByRole("figure", { name: "Sales" });
      equal(chart.accessibleNodes.map((node) => node.label).join(","), "January,Zoom", "virtual node labels");
      await fireEvent.accessibleAction(chart, "bar-1", "click");
      await fireEvent.accessibleAction(chart, "zoom", "setValue", 5);
      equal(actions.join("|"), "bar-1 click|zoom setValue 5", "routed actions");
      await rejects(fireEvent.accessibleAction(chart, "bar-1", "increment"), /does not take increment/, "an action the node does not take");
      view.app.announce("Saved", { politeness: "assertive" });
      await view.settle();
      equal(view.announcements().map((item) => `${item.politeness} ${item.text}`).join("|"), "assertive Saved", "announcements");
    },
  },
  {
    name: "edit menu: a secondary click or the Menu key opens it, and its items edit the field",
    async run() {
      let value = "hello world";
      const view = await render(() => (
        <Column gap={8} padding={16}>
          <Input id="field" style={{ width: 300 }} value={value} onChange={(next) => (value = next)} />
          <Input id="own" style={{ width: 300 }} value="own" onContextMenu={(event) => event.preventDefault()} />
        </Column>
      ));
      const enabled = async () => (await view.editMenu())?.items.filter((item) => item.enabled).map((item) => item.action).join(",");
      await fireEvent.contextMenu("field");
      equal((await view.editMenu())?.target, "field", "menu target after a secondary click");
      equal(await enabled(), "selectAll", "enabled items with no selection");
      await fireEvent.chooseMenuItem("selectAll");
      equal(await view.editMenu(), null, "menu after choosing an item");
      await fireEvent.contextMenu("field", { via: "keyboard" });
      equal(await enabled(), "cut,copy,delete,selectAll", "enabled items over a selection");
      await fireEvent.chooseMenuItem("delete");
      equal(value, "", "value after Delete");
      await fireEvent.contextMenu("field", { via: "keyboard" });
      await fireEvent.chooseMenuItem("undo");
      equal(value, "hello world", "value after Undo");
      await fireEvent.contextMenu("own");
      equal(await view.editMenu(), null, "menu after onContextMenu's preventDefault");
    },
  },
  {
    name: "a drag from another app drops its data and auto-scrolls a list on the clock",
    async run() {
      let dropped = "";
      let image = "";
      let offset = 0;
      const view = await render(() => (
        <Column>
          <View id="zone" style={{ width: 200, height: 60 }}
            onDataDrop={(event) => { dropped = event.text ?? ""; image = event.image ? `${event.image.width}x${event.image.height}:${[...event.image.rgba].join(",")}` : ""; }} />
          <Scroll id="list" style={{ height: 100 }} onScroll={(value) => (offset = value)}>
            {Array.from({ length: 30 }, (_, i) => <Text>Row {String(i)}</Text>)}
          </Scroll>
        </Column>
      ));
      await fireEvent.drop("zone", { text: "hello", image: { width: 1, height: 1, rgba: new Uint8Array([10, 20, 30, 255]) } });
      equal(dropped, "hello", "dropped text");
      equal(image, "1x1:10,20,30,255", "dropped image pixels");
      const list = await view.box("list");
      await fireEvent.dragOver("list", { text: "x" }, { offset: { x: 20, y: list!.height - 4 } });
      await view.advance(200);
      if (!(offset > 0)) throw new Error(`the list did not scroll at its edge (offset ${offset})`);
      await fireEvent.dragLeave("list");
      const stopped = offset;
      await view.advance(200);
      equal(offset, stopped, "offset after the drag left");
    },
  },
  {
    name: "collections: type-ahead moves focus, a multiselectable tree extends and selects all",
    async run() {
      let selected: string[] = [];
      const changes: string[] = [];
      const view = await render(() => (
        <TreeView id="t" selectionMode="multiple" selectedIds={selected} expandedIds={["src"]}
          onSelectionChange={(ids) => { changes.push(ids.join(",")); selected = ids; }}
          nodes={[
            { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts", disabled: true }, { id: "c", label: "c.ts" }] },
            { id: "readme", label: "README" },
          ]} />
      ));
      const focused = async () => (await view.app.inspect()).focused;
      await fireEvent.click("t-node-a");
      await fireEvent.type("t-node-a", "re");
      equal(await focused(), "t-node-readme", "focus after typing re");
      await fireEvent.key("ShiftArrowUp");
      equal(await focused(), "t-node-c", "focus after Shift+Up");
      await fireEvent.key("SelectAll");
      equal(changes.join(" | "), "a | a,c | src,a,c,readme", "selection changes");
      equal(view.getByTestId("t").node.control?.multiselectable, true, "multiselectable");
      equal(view.getByTestId("t-node-readme").selected, true, "README selected");

      const rows = Array.from({ length: 100 }, (_, id) => ({ id, name: id === 80 ? "Émile" : `item ${id}` }));
      let offset = 0;
      const grid = await render(() => (
        <DataGrid id="g" rows={rows} rowKey={(row) => row.id} height={200} rowHeight={40} offset={offset}
          onScroll={(next) => (offset = next)} columns={[{ key: "name", header: "Name" }]} />
      ));
      equal(grid.element("g-row-80"), undefined, "row 80 mounted before typing");
      await grid.fireEvent.type("g-row-0", "e");
      equal((await grid.app.inspect()).focused, "g-row-80", "focus after typing e in the grid");
    },
  },
  {
    name: "an animated GIF plays its frames on the motion clock and holds one while paused",
    async run() {
      // 1x1, red then green for 100 ms each, looping: one LZW code per frame.
      const ascii = (text: string) => [...text].map((char) => char.charCodeAt(0));
      const frame = (code: number) => [0x21, 0xf9, 4, 0, 10, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0];
      const gif = Uint8Array.from([
        ...ascii("GIF89a"), 1, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 255, 0,
        0x21, 0xff, 11, ...ascii("NETSCAPE2.0"), 3, 1, 0, 0, 0,
        ...frame(0x44), ...frame(0x4c), 0x3b,
      ]);
      let paused = false;
      const view = await render(() => <Image src={gif} paused={paused} width={40} height={40} />, { width: 40, height: 40 });
      const shown = () => {
        const { rgba, width, height } = view.pixels();
        const at = ((height >> 1) * width + (width >> 1)) * 4;
        return `${rgba[at]},${rgba[at + 1]},${rgba[at + 2]}`;
      };
      equal(shown(), "255,0,0", "first frame");
      await view.advance(100);
      equal(shown(), "0,255,0", "second frame after 100 ms");
      paused = true;
      await view.rerender();
      await view.advance(500);
      equal(shown(), "0,255,0", "paused frame");
      paused = false;
      await view.rerender();
      await view.advance(100);
      equal(shown(), "255,0,0", "frame after playing again");
    },
  },
  {
    name: "touch: a long press selects a word with handles and a toolbar; a tap leaves a caret handle",
    async run() {
      let value = "hello world";
      const view = await render(() => (
        <Column gap={8} padding={16}>
          <Input id="field" style={{ width: 300 }} value={value} onChange={(next) => (value = next)} />
        </Column>
      ));
      const field = await view.box("field");
      if (!field) throw new Error("no box for field");
      const hello = { x: field.x + 14, y: field.y + field.height / 2 };
      await fireEvent.longPress(hello);
      const touch = await view.touchSelection();
      equal(touch?.target, "field", "touch selection target");
      equal(touch?.handles.map((handle) => handle.handle).join(","), "start,end", "handles after a long press");
      equal(touch?.toolbar?.items.map((item) => item.action).join(","), "cut,copy,selectAll", "toolbar items");
      const all = touch!.toolbar!.items.find((item) => item.action === "selectAll")!;
      await fireEvent.tap({ x: all.x + all.width / 2, y: all.y + all.height / 2 });
      equal((await view.touchSelection())?.toolbar?.items.map((item) => item.action).join(","), "cut,copy", "toolbar items over everything");
      await fireEvent.type("field", "!");
      equal(value, "!", "value typed over Select All");
      equal(await view.touchSelection(), null, "touch selection after typing");
      await fireEvent.tap(hello);
      equal((await view.touchSelection())?.handles.map((handle) => handle.handle).join(","), "caret", "handle after a tap");
    },
  },
  {
    name: "SVG text draws in the bundled fonts, and SVG takes the window's scheme and the node's colour",
    async run() {
      const schemed = new TextEncoder().encode(`<svg xmlns="http://www.w3.org/2000/svg" width="60" height="20"><style>
        rect { fill: #ff0000 } @media (prefers-color-scheme: dark) { rect { fill: #0000ff } }
      </style><rect width="20" height="20"/><circle cx="50" cy="10" r="8" fill="currentColor"/></svg>`);
      const image = await renderToRgba(
        <Window width={200} height={80} theme={darkTheme} style={{ background: "#ffffff" }}>
          <Column padding={10} gap={10}>
            <Svg width={120} height={30} viewBox="0 0 120 30" fill="#000000" stroke="none">
              <text x={0} y={22} fontFamily="monospace" fontSize={20}>iiii</text>
            </Svg>
            <View style={{ foreground: "#00c800" }}>
              <Image src={{ bytes: schemed, mediaType: "image/svg+xml" }} width={60} height={20} />
            </View>
          </Column>
        </Window>,
      );
      const at = (x: number, y: number) => [...image.rgba.subarray((y * image.width + x) * 4, (y * image.width + x) * 4 + 3)].join(",");
      let right = -1;
      for (let y = 10; y < 40; y++) for (let x = 0; x < image.width; x++) if (image.rgba[(y * image.width + x) * 4]! < 128) right = Math.max(right, x);
      // Four of JetBrains Mono's 0.6em-wide "i" at 20px end past x = 50.
      if (right <= 50) throw new Error(`the monospace text's ink ends at x = ${right}`);
      equal(at(20, 60), "0,0,255", "the dark scheme's fill");
      equal(at(60, 60), "0,200,0", "currentColor");
    },
  },
  {
    name: "components: refs, lifecycle order, computed and effect, and an error boundary",
    async run() {
      const log: string[] = [];
      const field = createRef();
      const row = createRef();
      const count = signal(1);
      const doubled = computed(() => count.value * 2);
      let showPanel = true;
      let broken = false;
      let reset: (() => void) | undefined;
      const Panel = component((props: { name: string; children?: Child }) => {
        log.push(`setup ${props.name}`);
        onMount(() => {
          log.push(`mount ${props.name}`);
          return () => log.push(`unmount ${props.name}`);
        });
        onCleanup(() => log.push(`cleanup ${props.name}`));
        return current => <Column>{current.children}</Column>;
      });
      const Counter = component(() => {
        effect(() => {
          const seen = doubled.value;
          log.push(`effect ${seen}`);
          return () => log.push(`effect cleanup ${seen}`);
        });
        return () => <Text id="doubled">{doubled}</Text>;
      });
      function Bomb() {
        if (broken) throw new Error("boom");
        return <Text id="armed">armed</Text>;
      }
      const rows = Array.from({ length: 10 }, (_, index) => (
        <Text key={index} id={`row-${index}`} ref={index === 5 ? row : undefined} style={{ height: 20 }}>Row {index}</Text>
      ));
      const view = await render(() => (
        <Column gap={8} padding={16}>
          <Input id="field" ref={field} />
          {showPanel ? <Panel name="outer"><Panel name="inner"><Counter /></Panel></Panel> : <Counter />}
          <ErrorBoundary fallback={(error, retry) => { reset = retry; return <Text id="fallback">Failed: {(error as Error).message}</Text>; }}>
            <Bomb />
          </ErrorBoundary>
          <Text id="after">still here</Text>
          <Scroll id="list" style={{ height: 60 }}><Column>{rows}</Column></Scroll>
        </Column>
      ), { width: 320, height: 400 });
      equal(log.join(","), "setup outer,setup inner,effect 2,mount inner,mount outer", "setup and mount order");
      equal(field.current?.id, "field", "object ref");
      if (!((field.current?.measure()?.width ?? 0) > 0)) throw new Error("a ref's measure() has no laid-out width");

      log.length = 0;
      count.value = 3;
      await view.settle();
      equal(view.getByTestId("doubled").text, "6", "bound computed");
      equal(log.join(","), "effect cleanup 2,effect 6", "effect rerun");

      const listTop = (await view.box("list"))!.y;
      const rowTop = (await view.box("row-5"))!.y;
      row.current!.scrollIntoView();
      await view.settle();
      equal((await view.box("list"))?.scroll, rowTop - listTop, "scrollIntoView offset");

      broken = true;
      await view.rerender();
      equal(view.getByTestId("fallback").text, "Failed: boom", "boundary fallback");
      equal(view.queryByText("armed"), null, "the failed subtree");
      equal(view.getByTestId("after").text, "still here", "the rest of the app");
      broken = false;
      reset!();
      await view.rerender();
      equal(view.getByTestId("armed").text, "armed", "children after reset");
      equal(view.queryByText("Failed: boom"), null, "fallback after reset");

      log.length = 0;
      showPanel = false;
      await view.rerender();
      // The new instance sets up while the view renders; the replaced ones clean up, children first, once it is on screen.
      equal(log.join(","), "effect 6,effect cleanup 6,unmount inner,cleanup inner,unmount outer,cleanup outer", "replace cleans up children first");
      const handle = field.current;
      await view.rerender();
      equal(field.current, handle, "a ref keeps its handle across renders");

      log.length = 0;
      view.unmount();
      await view.app.closed;
      equal(field.current, null, "ref cleared on close");
      equal(log.join(","), "effect cleanup 6", "cleanups on close");
    },
  },
  {
    name: "snapshot: PNG bytes, and the frame matches the stored image",
    async run() {
      const state = { count: 3 };
      const view = await renderCounterFrame(state);
      equal([...view.snapshot().slice(0, 8)].join(","), "137,80,78,71,13,10,26,10", "PNG signature");
      await toMatchImageSnapshot(view, counterSnapshot, { update: false });
      // A changed frame fails at zero tolerance (its .actual.png goes to a temporary directory).
      const directory = mkdtempSync(join(tmpdir(), "tarve-test-smoke-"));
      try {
        const file = join(directory, "counter.png");
        await toMatchImageSnapshot(view, file, { update: true });
        await fireEvent.click(view.getByRole("button", { name: "Increment" }));
        await rejects(toMatchImageSnapshot(view, file, { update: false }), /differs/, "a changed frame");
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    },
  },
  {
    name: "fake clock: a transition steps only as it advances; timers, immediates and Date in order",
    async run() {
      const clock = installClock({ date: "2030-01-02T03:04:05.000Z" });
      let items = ["b"];
      const view = await render(() => (
        <Column gap={10}>
          {items.map((id) => <Pressable key={id} id={id} layout style={{ width: 100, height: 40, transition: { layout: { duration: 100, easing: "linear" } } }} />)}
        </Column>
      ), { width: 320, height: 240 });
      const before = (await view.box("b"))!;
      items = ["a", "b"];
      await view.rerender();
      await clock.advance(50);
      equal((await view.box("b"))!.animatedBox?.y, before.y + 25, "halfway through the transition");
      await clock.advance(50);
      equal((await view.box("b"))!.animatedBox, undefined, "the ended transition");

      const log: string[] = [];
      const start = clock.elapsed;
      setTimeout(() => {
        log.push("t5");
        queueMicrotask(() => log.push("m5"));
      }, 5);
      setImmediate(() => log.push("immediate"));
      const interval = setInterval(() => log.push(`i${clock.elapsed - start}`), 4);
      await clock.advance(8);
      clearInterval(interval);
      equal(log.join(","), "immediate,i4,t5,m5,i8", "timer order");
      equal(new Date().toISOString(), "2030-01-02T03:04:05.108Z", "Date on the clock");
    },
  },
  {
    name: "input: drag threshold, precision scroll, chords, the clipboard, IME and Shift+Tab",
    async run() {
      const log: string[] = [];
      let offset = 0;
      let first = "hello";
      let second = "";
      let composed = "";
      const view = await render(() => (
        <Column gap={10} padding={10}>
          <Pressable id="card" draggable style={{ width: 80, height: 40 }} onClick={() => log.push("click")} onDragStart={() => log.push("drag")} />
          <Scroll id="list" style={{ height: 100 }} onScroll={(value) => (offset = value)}>
            {Array.from({ length: 40 }, (_, i) => <Text>Row {String(i)}</Text>)}
          </Scroll>
          <Input id="first" value={first} onChange={(next) => (first = next)} />
          <Input id="second" value={second} onChange={(next) => (second = next)} />
          <Input id="ime" value={composed} onChange={(next) => (composed = next)} />
        </Column>
      ));
      const card = (await view.box("card"))!;
      const from = { x: card.x + 40, y: card.y + 20 };
      await fireEvent.drag(from, { x: from.x + 3, y: from.y });
      await fireEvent.drag(from, { x: from.x + 30, y: from.y });
      equal(log.join(","), "click,drag", "within, then past the drag threshold");
      await fireEvent.scrollGesture(view.getByTestId("list"), { deltaY: 120 });
      equal(offset, 120, "precision scroll offset");
      view.app.registerHotkey("Ctrl+S", () => log.push("save"));
      await view.settle();
      await fireEvent.press("Ctrl+S");
      equal(log.at(-1), "save", "a chord's hotkey");
      await fireEvent.press("Ctrl+A", view.getByTestId("first"));
      await fireEvent.press("Ctrl+C");
      equal(clipboard.read().text, "hello", "copied text");
      await fireEvent.paste(view.getByTestId("second"));
      equal(second, "hello", "pasted text");
      await fireEvent.compose(view.getByTestId("ime"), ["かん"], { commit: "漢" });
      equal(composed, "漢", "the IME's commit");
      await fireEvent.tab({ shift: true });
      equal((await view.focused())?.id, "second", "Shift+Tab");
    },
  },
  {
    name: "environment: dark mode, reduced motion, right to left, window size and platform, put back by cleanup",
    async run() {
      const own = process.platform;
      const other = own === "darwin" ? "linux" : "darwin";
      const view = await render(() => {
        const look = systemAppearance();
        const port = viewport();
        return (
          <Row>
            <View id="first" style={{ width: 50, height: 20 }} />
            <Text id="env">{`${look.colorScheme} ${port.reducedMotion ? "reduce" : "animate"} ${port.width}x${port.height} ${process.platform}`}</Text>
          </Row>
        );
      }, { width: 300, height: 100, environment: { colorScheme: "dark", reducedMotion: true, direction: "rtl", platform: other } });
      equal(view.getByTestId("env").text, `dark reduce 300x100 ${other}`, "the environment asked for");
      equal((await view.box("first"))!.x, 250, "right to left");
      await view.setEnvironment({ colorScheme: "light", reducedMotion: false, width: 400, height: 100 });
      equal(view.getByTestId("env").text, `light animate 400x100 ${other}`, "the changed environment");
      cleanup();
      equal(process.platform, own, "platform after cleanup");
    },
  },
  {
    name: "accessibility: roles, names, states and live regions as screen readers get them",
    async run() {
      let status = "Idle";
      const view = await render(() => (
        <Column>
          <Checkbox label="Newsletter" checked />
          <Button disabled>Delete</Button>
          <View id="status" aria-live="polite"><Text>{status}</Text></View>
        </Column>
      ));
      equal(view.accessibility.getByRole("checkbox", { name: "Newsletter", checked: true }).role, "checkbox", "the checked checkbox");
      const outline = await view.accessibility.print();
      if (!outline.includes('button "Delete" [disabled]')) throw new Error(`no disabled button in:\n${outline}`);
      status = "Saving…";
      await view.rerender();
      const said = view.announcements().map((item) => `${item.politeness} ${item.id} ${item.text}`);
      equal(said.join("|"), "polite status Saving…", "the live region's announcement");
    },
  },
];
