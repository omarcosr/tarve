import { describe, expect, test } from "bun:test";
import type { LayoutBox, LayoutDetail, NativeCommand, NativeEvent, NativeNode, SceneDocument, Snapshot } from "../protocol";
import type { NativeBridge } from "../bridge";
import { createApp, type AppHandle } from "../app";
import { compileTree } from "../reconciler";
import { Button, Column, Row, Text, View, Window } from "../components";
import { lightTheme } from "../theme";
import { memo } from "../memo";
import { ComponentTracer, componentName } from "./trace";
import { ancestorKeys, buildInspectorTree, describeValue, expandToDepth, flattenTree, hitTest, indexTree, stepSelection, type InspectorNode, type Rect } from "./tree";
import { INSPECTOR_CAPTURE_ID, INSPECTOR_HIGHLIGHT_ID, INSPECTOR_SELECTION_ID, INSPECTOR_SLOT, INSPECTOR_WINDOW_ID, type Inspector } from "./inspector";
import { applyStyleEdits, parseStyleValue, styleCode, styleEditError } from "./style-edit";
import { flexLines, overlayNodes, type OverlaySubject } from "./overlay";
import { INSPECTOR_PICK_ID } from "./view";

function Label(props: { text: string }) {
  return <Text id={`label-${props.text}`}>{props.text}</Text>;
}
const MemoLabel = memo(Label);
function Pair() {
  return <><Text id="left">L</Text><Text id="right">R</Text></>;
}
function Panel(props: { count: number; pinned: string }) {
  return (
    <Column id="panel">
      <Label text={`count ${props.count}`} />
      <MemoLabel text={props.pinned} />
      <Pair />
    </Column>
  );
}

/** The window size trees compile for in the style edit tests. */
const size = { width: 1000, height: 600 };

const names = (node: InspectorNode, depth = 0): string[] =>
  [`${"  ".repeat(depth)}${node.kind === "component" ? `<${node.name}>` : node.name}`, ...node.children.flatMap(child => names(child, depth + 1))];

describe("devtools component trace", () => {
  test("joins components and native nodes into one tree, fragments wrapped once", () => {
    const tracer = new ComponentTracer();
    const tree = tracer.trace(() => compileTree(<Window><Panel count={0} pinned="pin" /></Window>, false, "auto", [], {}));
    const root = buildInspectorTree(tree.document.root, tracer.frames);
    expect(names(root)).toEqual([
      "<Window>", "  window", "    <Panel>", "      <Column>", "        column",
      "          <Label>", "            <Text>", "              text",
      // memo() renders its function inline: the memo component wraps what Label returned.
      "          <memo(Label)>", "            <Text>", "              text",
      "          <Pair>", "            <Text>", "              text", "            <Text>", "              text",
    ]);
    const pair = indexTree(root).get(`c:${tracer.frames[0]!.children[0]!.children[0]!.children[2]!.key}`);
    expect(pair?.node.name).toBe("Pair");
    expect(pair?.node.frame?.roots).toEqual(["left", "right"]);
  });

  test("counts renders per component; a reused memo subtree does not count", () => {
    const tracer = new ComponentTracer();
    const scope = {};
    const view = (count: number, pinned: string) => compileTree(<Window><Panel count={count} pinned={pinned} /></Window>, false, "auto", [], scope);
    for (let count = 0; count < 3; count++) tracer.trace(() => view(count, "same"));
    const byName = (name: string) => [...tracer.renders].filter(([key]) => key.endsWith(`|${name}`)).map(([, n]) => n);
    expect(byName("Panel")).toEqual([3]);
    expect(byName("memo(Label)")).toEqual([1]);
    expect(byName("Label")).toEqual([3]);
    const memoFrame = tracer.frames[0]!.children[0]!.children[0]!.children[1]!;
    expect(memoFrame.rendered).toBe(false);
    // The reused subtree keeps the components recorded inside it.
    expect(memoFrame.children.map(child => child.name)).toEqual(["Text"]);
    expect(byName("Text").sort()).toEqual([1, 3, 3, 3]);
    tracer.trace(() => view(3, "changed"));
    expect(byName("memo(Label)")).toEqual([2]);
    // A quiet render (the inspector's own highlight move) records the tree without counting.
    tracer.trace(() => view(4, "changed"), false);
    expect(byName("Panel")).toEqual([4]);
  });

  test("drops counts of unmounted components and names anonymous ones", () => {
    const tracer = new ComponentTracer();
    tracer.trace(() => compileTree(<Window><Panel count={0} pinned="a" /></Window>, false, "auto", [], {}));
    expect([...tracer.renders.keys()].some(key => key.endsWith("|Panel"))).toBe(true);
    tracer.trace(() => compileTree(<Window><Text>gone</Text></Window>, false, "auto", [], {}));
    expect([...tracer.renders.keys()].some(key => key.endsWith("|Panel"))).toBe(false);
    expect(componentName((() => <Text />) as never)).toBe("Anonymous");
    const named = Object.assign(() => <Text />, { displayName: "Fancy" });
    expect(componentName(named)).toBe("Fancy");
  });
});

describe("devtools tree selection", () => {
  const tracer = new ComponentTracer();
  const compiled = tracer.trace(() => compileTree(<Window><Panel count={1} pinned="p" /></Window>, false, "auto", [], {}));
  const root = buildInspectorTree(compiled.document.root, tracer.frames);
  const index = indexTree(root);

  test("flattens expanded nodes, labels hosts and truncates", () => {
    const collapsed = flattenTree(root, new Set());
    expect(collapsed.rows.map(row => row.label)).toEqual(["Window"]);
    const all = flattenTree(root, expandToDepth(root, Infinity));
    expect(all.rows.length).toBe(index.size);
    expect(all.rows.find(row => row.kind === "host" && row.id === "left")?.label).toBe('text #left "L"');
    expect(all.rows.find(row => row.kind === "host" && row.label.startsWith("window"))?.label).toBe("window");
    const capped = flattenTree(root, expandToDepth(root, Infinity), 5);
    expect(capped.rows.length).toBe(5);
    expect(capped.truncated).toBe(index.size - 5);
  });

  test("reveals a node's ancestors and steps through visible rows", () => {
    const ancestors = ancestorKeys(index, "h:right")!;
    expect(ancestors[0]).toBe(root.key);
    expect(ancestors.at(-1)?.endsWith("|Text")).toBe(true);
    expect(ancestorKeys(index, "h:missing")).toBeUndefined();
    const { rows } = flattenTree(root, new Set(ancestors));
    expect(rows.at(-1)?.key).toBe("h:right");
    expect(stepSelection(rows, undefined, 1)).toBe(rows[0]!.key);
    expect(stepSelection(rows, rows[1]!.key, -1)).toBe(rows[0]!.key);
    expect(stepSelection(rows, rows.at(-1)!.key, 5)).toBe(rows.at(-1)!.key);
  });

  test("hit testing finds the innermost node and respects clipping and order", () => {
    const node = (id: string, children: NativeNode[] = [], style: NativeNode["style"] = {}, kind: NativeNode["kind"] = "view"): NativeNode => ({ id, kind, style, children });
    const tree = node("root", [
      node("scroll", [node("row", [], {}, "row")], {}, "scroll"),
      node("under", []),
      node("over", []),
    ], {}, "window");
    const boxes = new Map<string, Rect>([
      ["root", { x: 0, y: 0, width: 400, height: 300 }],
      ["scroll", { x: 0, y: 0, width: 200, height: 100 }],
      ["row", { x: 0, y: 50, width: 200, height: 200 }],
      ["under", { x: 250, y: 0, width: 100, height: 100 }],
      ["over", { x: 250, y: 0, width: 100, height: 100 }],
    ]);
    expect(hitTest(tree, boxes, 10, 60)).toBe("row");
    // The row overflows its scroll container below 100: clipped.
    expect(hitTest(tree, boxes, 10, 150)).toBe("root");
    expect(hitTest(tree, boxes, 260, 10)).toBe("over");
    expect(hitTest(tree, boxes, 260, 10, id => id === "over")).toBe("under");
    expect(hitTest(tree, boxes, 500, 500)).toBeUndefined();
  });

  test("describes props without dumping functions, nodes or cycles", () => {
    const cycle: Record<string, unknown> = { a: 1 };
    cycle.self = cycle;
    expect(describeValue(function onClick() {})).toBe("ƒ onClick()");
    expect(describeValue(<Text>x</Text>)).toBe("<Text />");
    expect(describeValue(cycle)).toBe("{ a: 1, self: [circular] }");
    expect(describeValue({ deep: { deeper: { deepest: 1 } } })).toBe("{ deep: { deeper: {…} } }");
    expect(describeValue(Array.from({ length: 10 }, (_, i) => i))).toBe("[0, 1, 2, 3, 4, 5, 6, 7, …2 more]");
  });
});

class InspectBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  inspectorDocument?: SceneDocument;
  boxes: Snapshot["nodes"] = [];
  /** What a `layout` request with `detail` answers for each node. */
  details: Record<string, LayoutDetail> = {};
  private listener?: (event: NativeEvent) => void;
  private waiters: { check: () => boolean; resolve: () => void }[] = [];
  /** The app window's nodes as native holds them after each command: flat nodes and children ids. */
  private scene = new Map<string, { node: NativeNode; children: string[] }>();
  private sceneRoot = "";
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.listener = onEvent;
    this.sceneRoot = document.root.id;
    this.hold(document.root);
    onEvent({ type: "ready" });
  }
  private hold(node: NativeNode): void {
    this.scene.set(node.id, { node: { ...node, children: [] }, children: node.children.map(child => child.id) });
    node.children.forEach(child => this.hold(child));
  }
  private apply(command: NativeCommand): void {
    const patch = (node: NativeNode) => { const entry = this.scene.get(node.id); if (entry) entry.node = { ...node, children: [] }; };
    if (command.type === "update") { this.scene.clear(); this.sceneRoot = command.root.id; this.hold(command.root); }
    if (command.type === "patch") command.nodes.forEach(patch);
    if (command.type !== "mutate") return;
    for (const mutation of command.mutations) {
      if (mutation.type === "create") this.hold(mutation.node);
      else if (mutation.type === "patch") patch(mutation.node);
      else if (mutation.type === "children") { const entry = this.scene.get(mutation.id); if (entry) entry.children = mutation.children; }
      else this.scene.delete(mutation.id);
    }
  }
  /** Ids of the app window's nodes now, from its root. */
  shownIds(): string[] {
    const out: string[] = [];
    const walk = (id: string) => { const entry = this.scene.get(id); if (!entry) return; out.push(id); entry.children.forEach(walk); };
    walk(this.sceneRoot);
    return out;
  }
  /** The app window's node `id` now (flat), when it is in the tree. */
  shown(id: string): NativeNode | undefined {
    return this.shownIds().includes(id) ? this.scene.get(id)!.node : undefined;
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    this.apply(command);
    if (command.type === "openWindow") {
      this.inspectorDocument = command.document;
      queueMicrotask(() => this.emit({ type: "ready", window: command.window } as NativeEvent));
    }
    if (command.type === "inspect") {
      const snapshot = { frames: 1, nodes: this.boxes, hovered: null, focused: null, width: 400, height: 300, scale: 1 } as unknown as Snapshot;
      queueMicrotask(() => this.emit({ type: "inspect", requestId: command.requestId, snapshot }));
    }
    if (command.type === "layout") {
      const boxes: Record<string, LayoutBox> = {};
      for (const id of command.ids) {
        const box = this.boxes.find(node => node.id === id);
        if (!box) continue;
        boxes[id] = { x: box.x, y: box.y, width: box.width, height: box.height, borderWidth: box.width, borderHeight: box.height, ...(command.detail && this.details[id] ? { detail: this.details[id] } : {}) };
      }
      queueMicrotask(() => this.emit({ type: "layout", requestId: command.requestId, boxes }));
    }
    if (command.type === "clipboard") queueMicrotask(() => this.emit({ type: "clipboard", requestId: command.requestId, supported: true } as NativeEvent));
    this.waiters = this.waiters.filter(waiter => !(waiter.check() && (waiter.resolve(), true)));
  }
  /** Resolves once `check` holds, looked at again after each command sent. */
  until(check: () => boolean): Promise<void> {
    return check() ? Promise.resolve() : new Promise(resolve => { this.waiters.push({ check, resolve }); });
  }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  inWindow(event: Record<string, unknown>): void { this.emit({ ...event, window: INSPECTOR_WINDOW_ID } as unknown as NativeEvent); }
  /** Every text the inspector window holds (its first document plus later updates). */
  inspectorTexts(): string {
    const texts: string[] = [];
    const walk = (node: NativeNode) => { if (node.text) texts.push(node.text); node.children.forEach(walk); };
    for (const command of this.commands) {
      if (command.type === "openWindow") walk(command.document.root);
      if (command.type === "toWindow" && command.window === INSPECTOR_WINDOW_ID) {
        const inner = command.command;
        if (inner.type === "update") walk(inner.root);
        if (inner.type === "patch") inner.nodes.forEach(walk);
        if (inner.type === "mutate") for (const mutation of inner.mutations) if ("node" in mutation && mutation.node) walk(mutation.node as NativeNode);
      }
    }
    return texts.join("\n");
  }
  appNodeIds(): string[] {
    const last = [...this.commands].reverse().find(command => command.type === "update" || command.type === "mutate" || command.type === "patch");
    const ids: string[] = [];
    const walk = (node: NativeNode) => { ids.push(node.id); node.children.forEach(walk); };
    if (!last) walk(this.document!.root);
    else if (last.type === "update") walk(last.root);
    else if (last.type === "patch") last.nodes.forEach(walk);
    else for (const mutation of last.mutations) if ("node" in mutation && mutation.node) walk(mutation.node as NativeNode);
    return ids;
  }
}

describe("devtools inspector window", () => {
  test("opens a window with the component tree, render counts and the event log", async () => {
    const bridge = new InspectBridge();
    let count = 0;
    const app = createApp(() => (
      <Window title="Inspected">
        <Panel count={count} pinned="pin" />
        <Button id="bump" onClick={() => { count++; }}>Bump</Button>
      </Window>
    ), { bridge, dev: { inspector: true } });
    await app.ready;
    await Bun.sleep(10);
    const open = bridge.commands.find(command => command.type === "openWindow");
    expect(open?.type === "openWindow" && open.window).toBe(INSPECTOR_WINDOW_ID);
    expect(bridge.inspectorTexts()).toContain("<Panel>");
    expect(bridge.inspectorTexts()).toContain("<memo(Label)>");

    // Each click renders once (two in one task would batch into one render).
    bridge.emit({ type: "click", id: "bump" });
    await Bun.sleep(5);
    bridge.emit({ type: "click", id: "bump" });
    await Bun.sleep(80);
    const texts = bridge.inspectorTexts();
    expect(texts).toContain("×3");
    expect(texts).toMatch(/click #bump/);
    app.close();
  });

  test("picker mode overlays the app window, highlights the hovered node and selects it on click", async () => {
    const bridge = new InspectBridge();
    bridge.boxes = [
      { id: "root", kind: "window", x: 0, y: 0, width: 400, height: 300 },
      { id: "panel", kind: "column", x: 0, y: 0, width: 400, height: 100 },
      { id: "left", kind: "text", x: 10, y: 60, width: 30, height: 20 },
      { id: INSPECTOR_CAPTURE_ID, kind: "pressable", x: 0, y: 0, width: 400, height: 300 },
    ] as Snapshot["nodes"];
    const app = createApp(() => <Window><Panel count={0} pinned="p" /></Window>, { bridge, dev: { inspector: true } });
    await app.ready;
    await Bun.sleep(10);

    bridge.inWindow({ type: "click", id: INSPECTOR_PICK_ID });
    await Bun.sleep(20);
    expect(bridge.appNodeIds()).toContain(INSPECTOR_CAPTURE_ID);

    bridge.emit({ type: "pointerMove", id: INSPECTOR_CAPTURE_ID, x: 15, y: 65 });
    await Bun.sleep(20);
    expect(bridge.appNodeIds()).toContain(INSPECTOR_HIGHLIGHT_ID);
    // The inspector's own pointer tracking is not an app event.
    await Bun.sleep(60);
    expect(bridge.inspectorTexts()).not.toMatch(/pointerMove/);

    bridge.emit({ type: "click", id: INSPECTOR_CAPTURE_ID });
    await Bun.sleep(80);
    expect(bridge.appNodeIds()).not.toContain(INSPECTOR_CAPTURE_ID);
    const texts = bridge.inspectorTexts();
    expect(texts).toContain("Computed style");
    expect(texts).toContain("left");
    app.close();
  });

  test("tree rows never collide with anonymous ids (keys contain `/`)", async () => {
    const bridge = new InspectBridge();
    const errors: string[] = [];
    const app = createApp(() => <Window><Column><Column><Label text="deep" /></Column></Column></Window>, {
      bridge, dev: { inspector: true }, onError: event => errors.push(event.error.message),
    });
    await app.ready;
    await Bun.sleep(80);
    expect(errors).toEqual([]);
    expect(bridge.inspectorTexts()).toContain("<Label>");
    app.close();
  });

  test("child windows and dev: false never open an inspector", async () => {
    const bridge = new InspectBridge();
    const app = createApp(() => <Window><Row /></Window>, { bridge, dev: false });
    await app.ready;
    app.openWindow(() => <Window><Row /></Window>, { id: "other", dev: { inspector: true } });
    await Bun.sleep(20);
    expect(bridge.commands.filter(command => command.type === "openWindow").map(command => command.type === "openWindow" && command.window)).toEqual(["other"]);
    app.close();
  });
});

describe("devtools style edits", () => {
  const view = (style: Record<string, unknown>) =>
    compileTree(<Window><Column><View id="first" /><View id="target" style={style as never} /></Column></Window>, false, "auto", [], {}, true, size);
  /** The target's style in the app with `edits` over `authored`, and compiled from the code copied for them. */
  const shownAndCopied = (authored: Record<string, unknown>, edits: Record<string, unknown>) => {
    const tree = view(authored);
    applyStyleEdits(tree, new Map([["target", edits]]), lightTheme, size);
    const code = styleCode(authored, edits);
    const copied = new Function(`return (${code.slice("style={".length, -1)});`)() as Record<string, unknown>;
    return [tree.nodes.get("target")!.style as Record<string, unknown>, view(copied).nodes.get("target")!.style as Record<string, unknown>, tree] as const;
  };

  test("reads typed values as JSON, object literals or text", () => {
    expect(parseStyleValue("12")).toBe(12);
    expect(parseStyleValue("true")).toBe(true);
    expect(parseStyleValue("#fff")).toBe("#fff");
    expect(parseStyleValue("1px 2px 4px #0006")).toBe("1px 2px 4px #0006");
    expect(parseStyleValue("'quoted'")).toBe("quoted");
    expect(parseStyleValue("{ top: 4, left: 'auto', }")).toEqual({ top: 4, left: "auto" });
    expect(parseStyleValue("[1, 2]")).toEqual([1, 2]);
    expect(parseStyleValue("  ")).toBeUndefined();
  });

  test("refuses what native would refuse: unknown keys, folded variants, values outside an enum", () => {
    expect(styleEditError("background", "#f00")).toBeUndefined();
    expect(styleEditError("display", "grid")).toBeUndefined();
    expect(styleEditError("display", undefined)).toBeUndefined();
    expect(styleEditError("colour", "#f00")).toContain("Unknown style property");
    expect(styleEditError("display", "table")).toContain('"grid"');
    expect(styleEditError("dark", { background: "#000" })).toContain("folded");
    expect(styleEditError("marginInlineStart", 4)).toContain("folded");
  });

  test("refuses a value of the wrong type for its property, as the style compiler reads it", () => {
    for (const [key, text] of [["opacity", "high"], ["width", "abc"], ["background", "12"], ["padding", "lots"], ["gap", "{ x: 1 }"]] as const) {
      expect([key, styleEditError(key, parseStyleValue(text))]).toEqual([key, expect.stringContaining(key)]);
    }
    for (const [key, text] of [["opacity", "0.5"], ["width", "50%"], ["width", "auto"], ["background", "rgb(0 0 255)"], ["padding", "{ top: 4 }"], ["margin", "{ left: 'auto' }"], ["transform", "translateX(4px) scale(2)"], ["boxShadow", "0 1px 2px #000"]] as const) {
      expect([key, styleEditError(key, parseStyleValue(text))]).toEqual([key, undefined]);
    }
  });

  test("copies the edited node and its ancestors, never the compiled nodes a memoized subtree shares", () => {
    const tree = compileTree(<Window><Column id="outer"><Text id="t" color="#123456">x</Text><Text id="u">y</Text></Column></Window>, false, "auto", [], {});
    const edited = tree.nodes.get("t")!, sibling = tree.nodes.get("u")!, outer = tree.nodes.get("outer")!;
    applyStyleEdits(tree, new Map([["t", { opacity: 0.5, foreground: undefined }]]), lightTheme, size);
    expect(edited.style.opacity).toBeUndefined();
    expect(edited.style.foreground).toBe("#123456");
    const after = tree.nodes.get("t")!;
    expect(after.style.opacity).toBe(0.5);
    expect("foreground" in after.style).toBe(false);
    expect(tree.nodes.get("u")).toBe(sibling);
    expect(tree.nodes.get("outer")).not.toBe(outer);
    expect(tree.nodes.get("outer")!.children).toEqual([after, sibling]);
    expect(tree.document.root).toBe(tree.nodes.get(tree.document.root.id)!);
  });

  test("copy as code writes the authored style with the edits", () => {
    expect(styleCode({ padding: 8, background: "#111", gap: 4 }, { background: "#f00", margin: { top: 4 }, gap: undefined }))
      .toBe('style={{ padding: 8, background: "#f00", margin: { top: 4 } }}');
    expect(styleCode(undefined, { "2xl": { width: 10 } })).toBe('style={{ "2xl": { width: 10 } }}');
  });

  test("copied code compiles to what the app shows, over a variant or a logical key of the edited property", () => {
    const [shown, copied] = shownAndCopied({ background: "#ff0000", last: { background: "#000000" } }, { background: "#0000ff" });
    expect(shown.background).toBe("#0000ff");
    expect(copied).toEqual(shown);
    const [padded, copiedPadding] = shownAndCopied({ padding: { left: 4 }, paddingInlineStart: 8 }, { padding: { left: 20 } });
    expect(padded.padding).toEqual({ left: 20 });
    expect(copiedPadding).toEqual(padded);
  });

  test("an edit replaces all the style compiler paints from what else writes its property, in the app as in the copied code", () => {
    const [plain, copiedPlain] = shownAndCopied({ background: "linear-gradient(#ff0000, #0000ff), linear-gradient(#00ff00, #ffff00)" }, { background: "#0000ff" });
    expect([plain.background, plain.backgroundLayers]).toEqual(["#0000ff", undefined]);
    expect(copiedPlain).toEqual(plain);
    const [over, copiedOver] = shownAndCopied({ backgroundLayers: ["linear-gradient(#ff0000, #0000ff)"], background: "#00ff00" }, { background: "#0000ff" });
    expect([over.background, over.backgroundLayers]).toEqual(["#0000ff", undefined]);
    expect(copiedOver).toEqual(over);
    const [layered, copiedLayered] = shownAndCopied({ background: "linear-gradient(#ff0000, #0000ff), #00ff00" }, { backgroundLayers: ["#ffff0080"] });
    expect([layered.background, layered.backgroundLayers]).toEqual(["#00ff00", ["#ffff0080"]]);
    expect(copiedLayered).toEqual(layered);
    const [glass, copiedGlass] = shownAndCopied({ backdropBlur: 12, glass: { blur: 4, refraction: 10 } }, { glass: { refraction: 5 } });
    expect(glass.glass).toEqual({ refraction: 5 });
    expect(copiedGlass).toEqual(glass);
    const [unfiltered, copiedUnfiltered] = shownAndCopied({ filter: "blur(2px)" }, { filter: "none" });
    expect(unfiltered.filter).toBeUndefined();
    expect(copiedUnfiltered).toEqual(unfiltered);
  });

  test("an edit in viewport units or percentages shows what the same value in the source would", () => {
    const [shown, copied, tree] = shownAndCopied({ width: 10 }, { width: "50vh", padding: { left: "5%" } });
    expect([shown.width, shown.padding]).toEqual([size.height / 2, { left: "5%" }]);
    expect(copied).toEqual(shown);
    // The app renders again when the window's size changes.
    expect(tree.usesViewport).toBe(true);
  });

  test("accepts what the compilers turn into a value native reads: moved and dropped keys, viewport units, percentage padding", () => {
    for (const [key, text] of [
      ["backdropFilter", "blur(10px)"], ["backdropBlur", "12"], ["filter", "none"], ["maskImage", "none"], ["textShadow", "none"],
      ["width", "50vh"], ["margin", "5vh"], ["padding", "10%"], ["padding", "{ left: '5%', top: '2vh' }"],
    ] as const) {
      expect([key, styleEditError(key, parseStyleValue(text))]).toEqual([key, undefined]);
    }
    expect(styleEditError("backdropBlur", "thick")).toBe("backdropBlur takes a number");
    expect(styleEditError("maskImage", "red")).toBe('maskImage takes a gradient or "none"');
    expect(styleEditError("padding", "auto")).toStartWith("padding takes");
  });

  test("refuses what native would ignore: a state style that is no object or sets what native skips there, unknown theme tokens, mistyped members, forms a key does not take", () => {
    expect(styleEditError("hover", "red")).toBe("hover takes a style object");
    expect(styleEditError("hover", { width: 10 })).toBe("hover cannot set width");
    expect(styleEditError("hover", { paddingInlineStart: 4 })).toBe("hover cannot set paddingInlineStart");
    expect(styleEditError("hover", { opacity: "high" })).toBe("hover: opacity takes a number");
    expect(styleEditError("hover", { background: "var(--nope)" })).toBe("hover: background: the theme has no colour var(--nope)");
    expect(styleEditError("background", "var(--nope)")).toBe("background: the theme has no colour var(--nope)");
    expect(styleEditError("borderColor", "var(--nope)/50")).toBe("borderColor: the theme has no colour var(--nope)/50");
    expect(styleEditError("boxShadow", "0 1px 2px var(--nope)")).toBe("boxShadow: the theme has no colour var(--nope)");
    expect(styleEditError("transform", { rotate: "45deg" })).toStartWith("transform takes");
    expect(styleEditError("lineHeight", "tall")).toStartWith("lineHeight takes");
    expect(styleEditError("wrap", "yes")).toStartWith("wrap takes");
    for (const [key, value] of [
      ["hover", { background: "var(--primary)", borderInlineStartColor: "red", borderStyle: "dashed" }], ["background", "var(--primary)/50"],
      ["transform", { rotate: 45 }], ["lineHeight", "20px"], ["lineHeight", 1.5], ["wrap", "reverse"],
    ] as const) {
      expect([key, styleEditError(key, value)]).toEqual([key, undefined]);
    }
  });

  test("says what is wrong in its own words, the same on every engine", () => {
    expect(styleEditError("boxShadow", { y: 2 })).toBe("boxShadow: a shadow needs a colour");
    expect(styleEditError("boxShadow", [{ y: 2, color: "#000" }, { x: 1 }])).toBe("boxShadow: a shadow needs a colour");
    expect(styleEditError("textShadow", { x: 1 })).toBe("textShadow: a shadow needs a colour");
    expect(styleEditError("background", { type: "linear" })).toBe("background takes a colour or a gradient");
    expect(styleEditError("hover", { boxShadow: { y: 2 } })).toBe("hover: boxShadow: a shadow needs a colour");
  });
});

const sides = (top: number, right = top, bottom = top, left = right): { top: number; right: number; bottom: number; left: number } => ({ top, right, bottom, left });
const flat = (id: string, style: NativeNode["style"] = {}, kind: NativeNode["kind"] = "view"): NativeNode => ({ id, kind, style, children: [] });

describe("devtools overlays", () => {
  test("finds a wrapping row's lines and the space between its items", () => {
    const item = (id: string, x: number, y: number) => ({ node: flat(id), box: { x, y, width: 40, height: 20 }, margin: sides(0) });
    const subject: OverlaySubject = {
      id: "row", label: "row", rtl: false, node: flat("row", { wrap: true }, "row"),
      box: { x: 0, y: 0, width: 100, height: 50 }, detail: { margin: sides(0), border: sides(0), padding: sides(0) },
      children: [item("a", 0, 0), item("b", 50, 0), item("c", 0, 30), { ...item("abs", 0, 0), node: flat("abs", { position: "absolute" }) }],
    };
    const lines = flexLines(subject);
    expect(lines.map(line => line.items)).toEqual([["a", "b"], ["c"]]);
    expect(lines[0]!.box).toEqual({ x: 0, y: 0, width: 100, height: 20 });
    expect(lines[0]!.gaps).toEqual([{ size: 10, box: { x: 40, y: 0, width: 10, height: 20 } }]);
    expect(lines[1]!.box.y).toBe(30);
    // Right to left, a row runs from the right: the same items on one line.
    const rtl = flexLines({ ...subject, rtl: true, node: flat("row", {}, "row"), children: [item("a", 60, 0), item("b", 10, 0)] });
    expect(rtl.map(line => line.items)).toEqual([["a", "b"]]);
    expect(rtl[0]!.gaps.map(gap => gap.size)).toEqual([10]);
  });

  test("draws a grid's tracks, gaps, line numbers and items' areas from native's tracks", () => {
    const subject: OverlaySubject = {
      id: "grid", label: "view #grid", rtl: false, node: flat("grid", { display: "grid" }),
      box: { x: 100, y: 50, width: 200, height: 100 },
      detail: {
        margin: sides(0), border: sides(1), padding: { top: 2, right: 0, bottom: 0, left: 3 },
        grid: {
          columns: [[4, 44], [54, 199]], rows: [[3, 33], [37, 57]],
          items: [{ id: "a", x: 4, y: 3, width: 40, height: 30 }, { id: "b", x: 4, y: 37, width: 195, height: 20 }],
        },
      },
      children: [],
    };
    const nodes = overlayNodes("p", subject, { boxModel: false, flex: false, grid: true }, { x: 0, y: 0 });
    const texts = nodes.flatMap(node => [node, ...node.children]).map(node => node.text).filter(Boolean);
    expect(texts).toEqual(expect.arrayContaining(["40px", "145px", "20px", "#a row 1/2 · col 1/2", "#b row 2/3 · col 1/3"]));
    const gaps = nodes.filter(node => node.id.startsWith("p-grid-gap"));
    expect(gaps.map(node => [node.style.left, node.style.top, node.style.width, node.style.height])).toEqual([[144, 53, 10, 54], [104, 83, 195, 4]]);
    const columnLines = nodes.filter(node => node.id.startsWith("p-grid-line")).slice(0, 3);
    expect(columnLines.map(node => [node.text, node.style.left])).toEqual([["1", 104], ["2", 154], ["3", 299]]);
    expect(nodes.flatMap(node => [node, ...node.children]).every(node => node.style.position === "absolute" && node.style.pointerEvents === "none")).toBe(true);
  });
});

describe("devtools inspector style editing and overlays", () => {
  function Card(props: { tone: string }) {
    return <Column id="card" style={{ padding: 8, background: props.tone, gap: 4 }}><Text id="a">A</Text><Text id="b">B</Text></Column>;
  }
  async function inspected(): Promise<{ bridge: InspectBridge; app: AppHandle; inspector: Inspector; setTone(tone: string): void }> {
    const bridge = new InspectBridge();
    bridge.boxes = [
      { id: "root", kind: "window", x: 0, y: 0, width: 400, height: 300 },
      { id: "card", kind: "column", x: 10, y: 20, width: 200, height: 100 },
      { id: "a", kind: "text", x: 19, y: 29, width: 50, height: 20 },
      { id: "b", kind: "text", x: 19, y: 53, width: 50, height: 20 },
    ] as Snapshot["nodes"];
    bridge.details = {
      card: { margin: sides(5, 0, 0, 10), border: sides(1), padding: sides(8) },
      a: { margin: sides(0), border: sides(0), padding: sides(0) },
      b: { margin: sides(0), border: sides(0), padding: sides(0) },
    };
    let tone = "#111111";
    const app = createApp(() => <Window><Card tone={tone} /></Window>, { bridge, dev: { inspector: true } });
    const inspector = (app as unknown as Record<symbol, Inspector>)[INSPECTOR_SLOT]!;
    await app.ready;
    await bridge.until(() => bridge.inspectorDocument !== undefined);
    return { bridge, app, inspector, setTone(next) { tone = next; app.update(); } };
  }

  test("an edit shows in the app window at once, stays over the app's renders and reverts to the app's own style", async () => {
    const { bridge, app, inspector, setTone } = await inspected();
    inspector.select("h:card");
    expect(inspector.editStyle("card", "background", '"#ff0000"')).toBe(true);
    await bridge.until(() => bridge.shown("card")?.style.background === "#ff0000");
    expect(bridge.shown("card")?.style.padding).toBe(8);
    // The tree shows what the app rendered, and marks the edit.
    expect(inspector.state.index.get("h:card")?.node.node?.style.background).toBe("#111111");
    await bridge.until(() => bridge.inspectorTexts().includes("background *"));

    setTone("#222222");
    await bridge.until(() => inspector.state.index.get("h:card")?.node.node?.style.background === "#222222");
    expect(bridge.shown("card")?.style.background).toBe("#ff0000");

    // The panel's field edits too, and an empty value removes the property.
    bridge.inWindow({ type: "submit", id: "inspector-style-padding", value: "" });
    await bridge.until(() => bridge.shown("card") !== undefined && !("padding" in bridge.shown("card")!.style));

    expect(inspector.editStyle("card", "display", "table")).toBe(false);
    expect(inspector.state.editError).toContain('"grid"');
    expect(inspector.state.edits.get("card")).toEqual({ background: "#ff0000", padding: undefined });

    inspector.revertStyle("card", "background");
    await bridge.until(() => bridge.shown("card")?.style.background === "#222222");
    expect("padding" in bridge.shown("card")!.style).toBe(false);
    bridge.inWindow({ type: "click", id: "inspector-revert-all" });
    await bridge.until(() => bridge.shown("card")?.style.padding === 8);
    expect(inspector.state.edits.size).toBe(0);
    app.close();
  });

  test("an edit native cannot read is refused; one the style compiler converts reaches native as from the source", async () => {
    const { bridge, app, inspector } = await inspected();
    expect(inspector.editStyle("card", "opacity", "high")).toBe(false);
    expect(inspector.state.editError).toContain("opacity takes a number");
    expect(inspector.state.edits.size).toBe(0);
    const source = compileTree(<Window><Column id="c" style={{ background: "rgb(0 0 255)", transform: "translateX(4px) scale(2)" }} /></Window>, false, "auto", [], {}).nodes.get("c")!.style;
    expect(inspector.editStyle("card", "background", "rgb(0 0 255)")).toBe(true);
    expect(inspector.editStyle("card", "transform", "translateX(4px) scale(2)")).toBe(true);
    await bridge.until(() => bridge.shown("card")?.style.background === source.background);
    expect(bridge.shown("card")?.style.transform).toEqual(source.transform);
    app.close();
  });

  test("an edit in viewport units follows the window's size, as the same value in the source would", async () => {
    const { bridge, app, inspector } = await inspected();
    const root = bridge.document!.root.id;
    bridge.emit({ type: "size", id: root, width: 400, height: 300 } as NativeEvent);
    expect(inspector.editStyle("card", "width", "50vw")).toBe(true);
    await bridge.until(() => bridge.shown("card")?.style.width === 200);
    bridge.emit({ type: "size", id: root, width: 600, height: 300 } as NativeEvent);
    // The render a resize asks for runs in the microtask queued before this one.
    await Promise.resolve();
    expect(bridge.shown("card")?.style.width).toBe(300);
    app.close();
  });

  test("copy as code puts the authored style with the edits on the clipboard; nothing else is written", async () => {
    const { bridge, app, inspector } = await inspected();
    inspector.select("h:card");
    inspector.editStyle("card", "background", "#ff0000");
    inspector.editStyle("card", "margin", "{ top: 4 }");
    await bridge.until(() => bridge.inspectorTexts().includes("margin *"));
    bridge.inWindow({ type: "click", id: "inspector-copy-style" });
    const code = 'style={{ padding: 8, background: "#ff0000", gap: 4, margin: { top: 4 } }}';
    await bridge.until(() => bridge.commands.some(command => command.type === "clipboard" && command.action === "write" && command.text === code));
    await bridge.until(() => bridge.inspectorTexts().includes(`Copied: ${code}`));
    expect(bridge.commands.filter(command => command.type === "clipboard")).toHaveLength(1);
    app.close();
  });

  test("the selected node gets its box model and flex lines over the app, from native's layout detail", async () => {
    const { bridge, app, inspector } = await inspected();
    const overlays = () => bridge.shownIds().filter(id => id.startsWith(INSPECTOR_SELECTION_ID));
    expect(bridge.commands.some(command => command.type === "layout" && command.detail)).toBe(false);
    inspector.select("h:card");
    await bridge.until(() => overlays().length > 0);
    const asked = bridge.commands.find(command => command.type === "layout" && command.detail);
    expect(asked?.type === "layout" && asked.ids).toEqual(["card", "a", "b"]);
    const at = (name: string) => bridge.shown(overlays().find(id => id.startsWith(`${INSPECTOR_SELECTION_ID}-${name}-`))!)!.style;
    expect([at("margin").left, at("margin").top, at("margin").width, at("margin").height, at("margin").borderWidth]).toEqual([0, 15, 210, 105, sides(5, 0, 0, 10)]);
    expect([at("border").left, at("border").top, at("border").width, at("border").height]).toEqual([10, 20, 200, 100]);
    expect([at("padding").left, at("padding").top, at("padding").borderWidth]).toEqual([11, 21, sides(8)]);
    expect([at("content").left, at("content").top, at("content").width, at("content").height]).toEqual([19, 29, 182, 82]);
    expect([at("flex-gap").left, at("flex-gap").top, at("flex-gap").width, at("flex-gap").height]).toEqual([19, 49, 50, 4]);
    // The layer over the app takes no space and no pointer.
    const layer = bridge.shown("__tarve-inspector-overlay")!.style;
    expect([layer.position, layer.pointerEvents]).toEqual(["absolute", "none"]);
    await bridge.until(() => bridge.inspectorTexts().includes("182 × 82"));

    bridge.inWindow({ type: "click", id: "inspector-overlay-boxModel" });
    await bridge.until(() => !overlays().some(id => id.includes("-margin-")));
    expect(overlays().some(id => id.includes("-flex-line-"))).toBe(true);
    inspector.setOverlay("flex", false);
    await bridge.until(() => overlays().length === 0);
    // Without the box model, the selection highlight shows the node.
    expect(bridge.shownIds()).toContain(INSPECTOR_HIGHLIGHT_ID);
    app.close();
  });

  test("a node selected after a deselection still gets its layout detail", async () => {
    const { app, inspector } = await inspected();
    inspector.select(undefined);
    inspector.select("h:card");
    await inspector.refreshDetail();
    expect(inspector.state.detail?.id).toBe("card");
    expect(inspector.state.detail?.boxes.card?.detail?.padding).toEqual(sides(8));
    app.close();
  });
});
