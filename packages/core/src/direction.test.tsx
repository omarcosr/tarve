import { describe, expect, test } from "bun:test";
import { compile } from "@tailwindcss/node";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import type { NativeBridge } from "./bridge";
import { nativePath } from "./bridge/runtime";
import { NavigationMenu } from "./advanced-controls";
import { createApp } from "./app";
import { Icon, Row, Text, View, Window } from "./components";
import { Switch } from "./controls";
import { TreeView } from "./desktop-controls";
import { Breadcrumb, Calendar, HoverCard, Menubar } from "./extra-controls";
import { Direction } from "./form-controls";
import { AppMenuBar } from "./menu-bar";
import { component } from "./lifecycle";
import { Popover } from "./popups";
import { renderDirection } from "./render-scope";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { compileTree } from "./reconciler";
import { Select } from "./select";
import { createTestRenderer } from "./test-renderer";

/** Native as far as keys go: it sends a focused node's keys to its handlers and records the focus the app asks for. */
class KeyBridge implements NativeBridge {
  document?: SceneDocument;
  focused: string[] = [];
  commands: NativeCommand[] = [];
  private onEvent?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.onEvent = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if (command.type === "focus") this.focused.push(command.id);
  }
  key(id: string, key: string): void {
    this.onEvent?.({ type: "key", id, key });
  }
  /** The node `id` as native last received it: in the first document, or created since. */
  node(id: string): NativeNode | undefined {
    let found: NativeNode | undefined;
    const walk = (node: NativeNode) => { if (node.id === id) found = node; node.children.forEach(walk); };
    if (this.document) walk(this.document.root);
    for (const command of this.commands) {
      if (command.type === "mutate") for (const mutation of command.mutations) if (mutation.type === "create") walk(mutation.node);
      if (command.type === "update") walk(command.root);
    }
    return found;
  }
  join(): void {}
}

const rtl = { textDirection: "rtl" } as const;

const root = resolve(import.meta.dirname, "../../..");
// Unit-test jobs run before `build:native`; the tests through native need the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
/** An app file on its own; on macOS through tarve run, which gives its window the main thread (src/main-thread.ts). */
const appCommand = (file: string) => process.platform === "darwin" ? [process.execPath, resolve(import.meta.dirname, "../cli.ts"), "run", file] : [process.execPath, file];

/** Runs `body` (which sets `result` and `renderer`) on the real native library in a child process, one native app per process, and answers `result`. */
async function natively(name: string, body: string): Promise<unknown> {
  const core = import.meta.dirname.replaceAll("\\", "/");
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, `${name}-`));
  try {
    const file = join(directory, `${name}.ts`);
    writeFileSync(file, `import { createTestRenderer, Row, Scroll, signal, View, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
${body}
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await renderer.app.closed;
process.exit(0);
`);
    const child = Bun.spawn(appCommand(file), { cwd: root, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => child.kill(), 30_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    return JSON.parse(line!.slice(7));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

describe("right to left", () => {
  test("textDirection is inherited by every descendant until one says ltr; left-to-right nodes carry nothing", () => {
    const tree = compileTree(<Window>
      <View id="rtl" style={rtl}>
        <Row id="row"><Text id="text">a</Text></Row>
        <View id="ltr" style={{ textDirection: "ltr" }}><Text id="inner">b</Text></View>
      </View>
      <View id="plain"><Text id="outside">c</Text></View>
    </Window>);
    const direction = (id: string) => tree.nodes.get(id)!.style.textDirection;
    expect(["rtl", "row", "text", "ltr", "inner", "plain", "outside"].map(direction)).toEqual(["rtl", "rtl", "rtl", "ltr", undefined, undefined, undefined]);
    const plain = compileTree(<Window><View><Row><Text>a</Text></Row></View></Window>);
    expect([...plain.nodes.values()].some(node => "textDirection" in node.style)).toBe(false);
  });

  test("logical properties land on the side the direction maps them to; rtl/ltr variants apply by it", () => {
    const style = { padding: 4, paddingInlineStart: 10, marginInlineEnd: 6, insetInlineStart: 3, borderInlineStartWidth: 2,
      borderStartEndRadius: 5, marginBlockStart: 7, rtl: { foreground: "#ff0000" }, ltr: { foreground: "#00ff00" } };
    const tree = compileTree(<Window>
      <View style={rtl}><View id="r" style={style} /></View>
      <View id="l" style={style} />
      <View id="own" style={{ ...style, textDirection: "rtl" }} />
    </Window>);
    const r = tree.nodes.get("r")!.style, l = tree.nodes.get("l")!.style;
    expect(r).toMatchObject({ padding: { top: 4, right: 10, bottom: 4, left: 4 }, margin: { left: 6, top: 7 }, right: 3, borderWidth: { right: 2 },
      radius: { topLeft: 5 }, foreground: "#ff0000" });
    expect(l).toMatchObject({ padding: { top: 4, right: 4, bottom: 4, left: 10 }, margin: { right: 6, top: 7 }, left: 3, borderWidth: { left: 2 },
      radius: { topRight: 5 }, foreground: "#00ff00" });
    expect(tree.nodes.get("own")!.style).toMatchObject({ right: 3, foreground: "#ff0000" });
    for (const key of ["paddingInlineStart", "insetInlineStart", "rtl", "ltr"]) expect(key in r || key in l).toBe(false);
  });

  test("Tailwind's logical utilities and rtl:/ltr: variants follow the direction", () => {
    const tree = compileTree(<Window>
      <View style={rtl}><View id="r" className="ms-2 pe-4 start-1 border-e-2 rounded-s-[6px] rtl:opacity-50 ltr:opacity-25" /></View>
      <View id="l" className="ms-2 pe-4 start-1 border-e-2 rounded-s-[6px] rtl:opacity-50 ltr:opacity-25" />
    </Window>);
    expect(tree.nodes.get("r")!.style).toMatchObject({ margin: { right: 8 }, padding: { left: 16 }, right: 4, borderWidth: { left: 2 },
      radius: { topRight: 6, bottomRight: 6 }, opacity: 0.5 });
    expect(tree.nodes.get("l")!.style).toMatchObject({ margin: { left: 8 }, padding: { right: 16 }, left: 4, borderWidth: { right: 2 },
      radius: { topLeft: 6, bottomLeft: 6 }, opacity: 0.25 });
  });

  test("HTML dir is the element's direction; match-parent and the user-agent list indent follow it", () => {
    const tree = compileTree(<Window>
      <div id="box" dir="rtl" style={{ textAlign: "start" }}>
        <p id="para" style={{ textAlign: "match-parent" }}>a</p>
        <ul id="list"><li>b</li></ul>
      </div>
      <div id="own" dir="rtl" style={{ textDirection: "ltr" }} />
    </Window>);
    expect(tree.nodes.get("box")!.style.textDirection).toBe("rtl");
    expect(tree.nodes.get("para")!.style).toMatchObject({ textDirection: "rtl", textAlign: "right" });
    expect(tree.nodes.get("list")!.style.padding).toEqual({ right: 40 });
    expect(tree.nodes.get("own")!.style.textDirection).toBe("ltr");
  });

  test("a switch's thumb, a select's caret side and a popup's start edge mirror", () => {
    const view = (style: { textDirection?: "rtl" }) => compileTree(<Window><View style={style}>
      <Switch id="switch" checked label="Wi-Fi" />
      <Select id="select" value="a" options={[{ value: "a", label: "A" }]} />
      <Popover id="pop" open trigger="Open">Body</Popover>
    </View></Window>);
    const right = view(rtl), left = view({});
    const thumb = (tree: ReturnType<typeof view>) => tree.nodes.get("switch")!.children[0]!.children[0]!.style;
    expect(thumb(right)).toMatchObject({ right: 18 });
    expect(thumb(right).left).toBeUndefined();
    expect(thumb(left)).toMatchObject({ left: 18 });
    expect(right.nodes.get("select-trigger")!.style.padding).toEqual({ left: 10, right: 12 });
    expect(left.nodes.get("select-trigger")!.style.padding).toEqual({ left: 12, right: 10 });
    expect(right.nodes.get("pop-content")!.style).toMatchObject({ right: 0 });
    expect(right.nodes.get("pop-content")!.style.left).toBeUndefined();
    expect(left.nodes.get("pop-content")!.style).toMatchObject({ left: 0 });
  });

  test("a component instance renders in the direction around it, on every render", () => {
    const Says = component<{ id: string }>(() => ({ id }) => <Text id={id}>{renderDirection()}</Text>);
    const view = () => <Window><View style={rtl}><Says id="a" /></View><Says id="b" /><View style={rtl}><Says id="c" /></View></Window>;
    const tree = compileTree(view());
    expect(["a", "b", "c"].map(id => tree.nodes.get(id)!.text)).toEqual(["rtl", "ltr", "rtl"]);
  });

  test("TreeView indents from the right and swaps Left and Right", async () => {
    const nodes = [{ id: "src", label: "src", children: [{ id: "lib", label: "lib", children: [{ id: "a", label: "a.ts" }] }] }];
    const tree = compileTree(<Window><View style={rtl}><TreeView id="tree" expandedIds={["src", "lib"]} nodes={nodes} /></View></Window>);
    expect(tree.nodes.get("tree-node-a")!.style.padding).toEqual({ right: 42, left: 8 });
    let expanded = ["src", "lib"];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><View style={rtl}><TreeView id="tree" expandedIds={expanded} nodes={nodes}
      onExpandedChange={ids => { expanded = ids; }} /></View></Window>, { bridge });
    try {
      bridge.key("tree-node-a", "ArrowRight");
      renderer.app.flush();
      bridge.key("tree-node-src", "ArrowLeft");
      renderer.app.flush();
      expect(bridge.focused).toEqual(["tree-node-lib", "tree-node-lib"]);
      bridge.key("tree-node-lib", "ArrowRight");
      expect(expanded).toEqual(["src"]);
    } finally {
      renderer.close();
    }
  });

  test("a calendar's Left is the next day", async () => {
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><View style={rtl}><Calendar id="cal" month="2026-03" value="2026-03-10" /></View></Window>, { bridge });
    try {
      bridge.key("cal-day-2026-03-10", "ArrowLeft");
      renderer.app.flush();
      bridge.key("cal-day-2026-03-10", "ArrowRight");
      renderer.app.flush();
      expect(bridge.focused).toEqual(["cal-day-2026-03-11", "cal-day-2026-03-09"]);
    } finally {
      renderer.close();
    }
  });

  test("a menu bar hangs menus from the right, opens submenus to the left and swaps Left and Right", async () => {
    const bridge = new KeyBridge();
    const app = createApp(() => <Window><View style={rtl}><AppMenuBar id="bar" items={[
      { label: "File", items: [{ label: "Recent", items: [{ id: "a", label: "a.txt" }] }] },
      { label: "Edit", items: [{ id: "undo", label: "Undo" }] },
    ]} /></View></Window>, { bridge });
    await app.ready;
    try {
      bridge.key("bar-menu-0", "ArrowDown");
      await Promise.resolve();
      expect(bridge.node("bar-content-0")?.style).toMatchObject({ right: 0 });
      expect(bridge.node("bar-content-0")?.style.left).toBeUndefined();
      bridge.key("bar-item-0-0", "ArrowLeft");
      await Promise.resolve();
      expect(bridge.node("bar-submenu-0-0")?.style).toMatchObject({ right: "100%" });
      bridge.key("bar-menu-0", "ArrowLeft");
      await Promise.resolve();
      expect(bridge.node("bar-content-1")).toBeDefined();
    } finally {
      app.close();
    }
  });

  test.skipIf(!hasNative)("a signal-bound logical padding moves the content on its side when the signal changes", async () => {
    expect(await natively("rtl-bound-padding", `const pad = signal(10);
const row = (dir: "ltr" | "rtl") => jsx(View, { style: { textDirection: dir }, children: jsx(Row, { id: "row-" + dir,
  style: { width: 300, height: 20, paddingInlineStart: pad }, children: jsx(View, { id: "child-" + dir, style: { width: 10, height: 10 } }) }) });
const renderer = await createTestRenderer(() => jsx(Window, { width: 400, height: 100, children: [row("ltr"), row("rtl")] }), { headless: true, renderer: "cpu" });
// The gap between each row's inline-start edge and its child: its left left to right, its right right to left.
const gaps = (snapshot: any) => {
  const box = (id: string) => snapshot.nodes.find((node: any) => node.id === id);
  return { ltr: box("child-ltr").x - box("row-ltr").x, rtl: box("row-rtl").x + box("row-rtl").width - box("child-rtl").x - box("child-rtl").width };
};
const result: Record<string, unknown> = { before: gaps(await renderer.waitForIdle({ timeout: 10_000 })) };
pad.value = 30;
result.after = await renderer.waitFor(snapshot => { const now = gaps(snapshot); return now.ltr === 30 && now.rtl === 30 && now; }, { timeout: 5000 })
  .catch(async () => gaps(await renderer.inspect()));`)).toEqual({ before: { ltr: 10, rtl: 10 }, after: { ltr: 30, rtl: 30 } });
  }, 60_000);

  test("logical keys in hover, focus and other state styles land on their side, left to right too", () => {
    const tree = compileTree(<Window>
      <View id="l" className="hover:rounded-ee-3xl hover:border-s-[#ff0000] focus:ps-4" />
      <View style={rtl}><View id="r" className="hover:rounded-ee-3xl hover:border-s-[#ff0000] focus:ps-4" /></View>
      <View id="own" style={{ hover: { marginInlineEnd: 3 } } as never} />
    </Window>);
    const l = tree.nodes.get("l")!.style, r = tree.nodes.get("r")!.style;
    expect(l.hover).toMatchObject({ radius: { bottomRight: 24 }, borderColors: { left: "#ff0000" } });
    expect(l.focus).toMatchObject({ padding: { left: 16 } });
    expect(r.hover).toMatchObject({ radius: { bottomLeft: 24 }, borderColors: { right: "#ff0000" } });
    expect(r.focus).toMatchObject({ padding: { right: 16 } });
    expect(tree.nodes.get("own")!.style.hover).toMatchObject({ margin: { right: 3 } });
    // A breakpoint comes later in the cascade: its physical side wins over a base logical one where they meet.
    const later = { marginInlineStart: 4, md: { margin: { left: 1 } } };
    const wide = compileTree(<Window width={1120}><View id="l" style={later} /><View style={rtl}><View id="r" style={later} /></View></Window>);
    expect(wide.nodes.get("l")!.style.margin).toEqual({ left: 1 });
    expect(wide.nodes.get("r")!.style.margin).toEqual({ left: 1, right: 4 });
  });

  test("a component's setup reads the direction it inherits", () => {
    const Probe = component<{ id: string }>(() => {
      const atSetup = renderDirection();
      return ({ id }) => <Text id={id}>{atSetup}</Text>;
    });
    const tree = compileTree(<Window><View style={rtl}><Probe id="inside" /></View><Probe id="outside" /></Window>);
    expect(["inside", "outside"].map(id => tree.nodes.get(id)!.text)).toEqual(["rtl", "ltr"]);
  });

  test("Direction without dir keeps the direction it inherits and adds nothing left to right", () => {
    const tree = compileTree(<Window>
      <View style={rtl}><Direction id="inside"><View id="child" /></Direction></View>
      <Direction id="plain"><View id="plain-child" /></Direction>
      <Direction id="own" dir="rtl"><View id="own-child" /></Direction>
    </Window>);
    const direction = (id: string) => tree.nodes.get(id)!.style.textDirection;
    expect(["inside", "child", "own", "own-child"].map(direction)).toEqual(["rtl", "rtl", "rtl", "rtl"]);
    expect("textDirection" in tree.nodes.get("plain")!.style || "textDirection" in tree.nodes.get("plain-child")!.style).toBe(false);
  });

  test("a span in right-to-left text takes its rtl: variant and its logical padding on the right", () => {
    const tree = compileTree(<Window><View style={rtl}>
      <Text id="text">a <span style={{ rtl: { fontWeight: 700 }, ltr: { fontStyle: "italic" }, paddingInlineStart: 6 }}>b</span></Text>
    </View></Window>);
    const run = tree.nodes.get("text")!.runs![0]!.style;
    expect(run).toMatchObject({ fontWeight: 700, padding: { right: 6 } });
    expect(run.fontStyle).toBeUndefined();
  });

  test("a physical class after a logical one wins on the side they share, in the order Tailwind's CSS has them", async () => {
    const pairs = [["ps-4", "pl-2"], ["ms-4", "ml-2"], ["start-1", "left-2"], ["border-s-2", "border-l-4"], ["rounded-s-lg", "rounded-l-sm"]];
    const compiler = await compile(`@import "tailwindcss/theme.css" layer(theme);\n@import "tailwindcss/utilities.css" layer(utilities);`, { base: process.cwd(), onDependency() {} });
    const css = compiler.build(pairs.flat());
    // Tailwind writes each logical rule before the physical one, so the physical one wins where both apply.
    for (const [logical, physical] of pairs) expect(css.indexOf(`.${logical} {`)).toBeLessThan(css.indexOf(`.${physical} {`));
    const style = (className: string, direction: "rtl" | "ltr") => {
      const tree = compileTree(<Window><View style={{ textDirection: direction }}><View id="box" className={className} /></View></Window>);
      return tree.nodes.get("box")!.style;
    };
    // Tailwind's scale: spacing 4px a step, rounded-lg 0.5rem, rounded-sm 0.25rem.
    expect(style("ps-4 pl-2", "ltr").padding).toEqual({ left: 8 });
    expect(style("ps-4 pl-2", "rtl").padding).toEqual({ left: 8, right: 16 });
    expect(style("ms-4 ml-2", "ltr").margin).toEqual({ left: 8 });
    expect(style("ms-4 ml-2", "rtl").margin).toEqual({ left: 8, right: 16 });
    expect(style("start-1 left-2", "ltr")).toMatchObject({ left: 8 });
    expect(style("start-1 left-2", "rtl")).toMatchObject({ left: 8, right: 4 });
    expect(style("border-s-2 border-l-4", "ltr").borderWidth).toEqual({ left: 4 });
    expect(style("border-s-2 border-l-4", "rtl").borderWidth).toEqual({ left: 4, right: 2 });
    expect(style("rounded-s-lg rounded-l-sm", "ltr").radius).toEqual({ topLeft: 4, topRight: 0, bottomRight: 0, bottomLeft: 4 });
    expect(style("rounded-s-lg rounded-l-sm", "rtl").radius).toEqual({ topLeft: 4, topRight: 8, bottomRight: 8, bottomLeft: 4 });
    // A shorthand after a logical class covers its side both ways; a logical class after a physical one wins.
    expect(style("ps-4 p-2", "rtl").padding).toBe(8);
    expect(style("pl-2 ps-4", "ltr").padding).toEqual({ left: 16 });
    // The same in a state style.
    expect(style("hover:ps-4 hover:pl-2", "ltr").hover).toMatchObject({ padding: { left: 8 } });
    expect(style("hover:ps-4 hover:pl-2", "rtl").hover).toMatchObject({ padding: { left: 8, right: 16 } });
  });

  test.skipIf(!hasNative)("scrollTo's x and onScrollPosition's x are CSS scrollLeft right to left: 0 at the right end, negative leftwards", async () => {
    expect(await natively("rtl-scroll-to", `const positions: any[] = [];
const renderer = await createTestRenderer(() => jsx(Window, { width: 400, height: 300, children: jsx(View, { style: { textDirection: "rtl", padding: 10 },
  children: jsx(Scroll, { id: "area", orientation: "horizontal", onScrollPosition: (position: any) => positions.push(position), style: { width: 200, height: 100, shrink: 0 },
    children: jsx(View, { id: "wide", style: { width: 500, height: 80, shrink: 0 } }) }) }) }), { headless: true, renderer: "cpu" });
// How far left of the area's left edge the content starts.
const content = (snapshot: any) => {
  const box = (id: string) => snapshot.nodes.find((node: any) => node.id === id);
  return box("wide").x - box("area").x;
};
// Scrolls to \`target\` and answers the x the area then reports and where its content shows.
const to = (target: number | "start" | "end", x: number) => {
  renderer.app.scrollTo("area", { x: target });
  return renderer.waitFor(snapshot => positions.at(-1)?.x === x && { x, content: content(snapshot) }, { timeout: 5000 })
    .catch(async () => ({ x: positions.at(-1)?.x, content: content(await renderer.inspect()) }));
};
const result: Record<string, unknown> = { initial: content(await renderer.waitForIdle({ timeout: 10_000 })) };
result.end = await to("end", -300);
result.offset = await to(-100, -100);
result.start = await to("start", 0);
result.maxX = positions.at(-1)?.maxX;`)).toEqual({
      initial: -300, end: { x: -300, content: 0 }, offset: { x: -100, content: -200 }, start: { x: 0, content: -300 }, maxX: 300,
    });
  }, 60_000);

  test("a glass select's options, a navigation menu, a menubar and a hover card open from the inline start", () => {
    const view = (style: { textDirection?: "rtl" }) => compileTree(<Window><View style={style}>
      <Select id="glass" glass open value="a" options={[{ value: "a", label: "Alpha" }]} />
      <NavigationMenu id="nav" openValue="docs" items={[{ value: "docs", label: "Docs", links: [{ value: "l", label: "Link" }] }]} />
      <Menubar id="bar" openMenu="file" menus={[{ value: "file", label: "File", items: [{ value: "open", label: "Open" }] }]} />
      <HoverCard id="card" open trigger="Hover">Card</HoverCard>
    </View></Window>);
    const right = view(rtl), left = view({});
    expect(right.nodes.get("glass-option-a")!.style.padding).toEqual({ left: 12, right: 8 });
    expect(left.nodes.get("glass-option-a")!.style.padding).toEqual({ left: 8, right: 12 });
    for (const id of ["nav-content-docs", "bar-content-file", "card-content"]) {
      expect(right.nodes.get(id)!.style).toMatchObject({ right: 0 });
      expect(right.nodes.get(id)!.style.left).toBeUndefined();
      expect(left.nodes.get(id)!.style).toMatchObject({ left: 0 });
      expect(left.nodes.get(id)!.style.right).toBeUndefined();
    }
  });

  test("a breadcrumb's icon separator turns to point along a right-to-left trail; text separators stay as written", () => {
    const view = (style: { textDirection?: "rtl" }) => compileTree(<Window><View style={style}>
      <Breadcrumb id="icon" items={[{ label: "Home" }, { label: "Page" }]} separator={<Icon name="chevron-right" size={12} />} />
      <Breadcrumb id="slash" items={[{ label: "Home" }, { label: "Page" }]} />
    </View></Window>);
    expect(view(rtl).nodes.get("icon-separator-1")!.style.transform).toEqual({ scaleX: -1 });
    expect(view({}).nodes.get("icon-separator-1")).toBeUndefined();
    expect(view(rtl).nodes.get("slash-separator-1")!.text).toBe("/");
  });
});
