import { beforeEach, expect, test } from "bun:test";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { compileTree } from "./reconciler";
import { Window } from "./components";
import { resetHtmlState } from "./html-elements";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { signal } from "./signal";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  emit: (event: NativeEvent) => void = () => {};
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.emit = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
}

/** Node `id` as the app last sent it (a patch, a created subtree or a whole tree). */
function sentNode(commands: readonly NativeCommand[], id: string): NativeNode | undefined {
  let found: NativeNode | undefined;
  const visit = (node: NativeNode): void => {
    if (node.id === id) found = node;
    node.children.forEach(visit);
  };
  for (const command of commands) {
    if (command.type === "update") visit(command.root);
    else if (command.type === "patch") command.nodes.forEach(visit);
    else if (command.type === "mutate") for (const mutation of command.mutations) if (mutation.type === "create" || mutation.type === "patch") visit(mutation.node);
  }
  return found;
}

beforeEach(resetHtmlState);
const kinds = (tree: ReturnType<typeof compileTree>, id: string) => tree.nodes.get(id)!;
const click = (tree: ReturnType<typeof compileTree>, id: string) => tree.handlers.get(id)!.onClick!();

test("checkbox, radio, range and date inputs compile to native controls", () => {
  const tree = compileTree(<Window>
    <input id="agree" type="checkbox" label="Agree" defaultChecked />
    <input id="size-s" type="radio" name="size" value="s" label="Small" defaultChecked />
    <input id="volume" type="range" min={0} max={10} defaultValue="4" />
    <input id="when" type="date" defaultValue="2026-10-04" />
  </Window>);
  expect(kinds(tree, "agree").control).toMatchObject({ role: "checkbox", checked: true, label: "Agree" });
  expect(tree.nodes.get("volume")!.kind).toBe("slider");
  expect(tree.nodes.get("volume")!.control).toMatchObject({ value: 4, min: 0, max: 10 });
  expect([...tree.nodes.values()].some(node => node.control?.role === "radio" && node.control.checked)).toBe(true);
  expect(tree.nodes.has("when")).toBe(true);
});

test("userAgentStyles={false} drops heading sizes and paragraph margins (a CSS reset)", () => {
  const tree = compileTree(<Window>
    <h3 id="plain" {...{ userAgentStyles: false }}>Title</h3>
    <h3 id="ua">Title</h3>
    <p id="para" {...{ userAgentStyles: false }}>Text</p>
  </Window>);
  expect(tree.nodes.get("plain")!.style.margin).toEqual({ top: 0, bottom: 0, left: 0, right: 0 });
  expect(tree.nodes.get("plain")!.style.fontSize).not.toBe(20);
  expect(tree.nodes.get("ua")!.style.fontSize).toBe(20);
  expect(tree.nodes.get("para")!.style.margin).toEqual({ top: 0, bottom: 0, left: 0, right: 0 });
});

test("a range's accent-color fills it; appearance: none keeps only what its CSS paints", () => {
  const tree = compileTree(<Window>
    <input id="accent" type="range" style={{ accentColor: "#ff0000" } as never} />
    <input id="bare" type="range" style={{ appearance: "none", thumbColor: "transparent" } as never} />
    <input id="up" type="range" style={{ writingMode: "vertical-lr", textDirection: "rtl" } as never} />
  </Window>);
  expect(tree.nodes.get("accent")!.style.foreground).toBe("#ff0000");
  expect(tree.nodes.get("up")!.control!.orientation).toBe("vertical");
  expect(tree.nodes.get("bare")!.style).toMatchObject({ foreground: "#00000000", borderColor: "#00000000", thumbColor: "#00000000" });
});

test("a range sanitizes its bounds and value as a browser does", () => {
  const tree = compileTree(<Window>
    <input id="empty" type="range" min={0} max={0} value="0" />
    <input id="reversed" type="range" min="5" max="2" value="9" />
    <input id="loose" type="range" {...{ min: "x", max: "", step: "any" } as Record<string, string>} value="250" />
  </Window>);
  expect(tree.nodes.get("empty")!.control).toMatchObject({ value: 0, min: 0 });
  expect(tree.nodes.get("reversed")!.control).toMatchObject({ value: 5, min: 5 });
  expect(tree.nodes.get("loose")!.control).toMatchObject({ value: 100, min: 0, max: 100 });
});

test("uncontrolled checkbox keeps its state across renders", () => {
  const view = () => <Window><input id="c" type="checkbox" label="C" /></Window>;
  click(compileTree(view()), "c");
  expect(compileTree(view()).nodes.get("c")!.control!.checked).toBe(true);
});

test("forms submit named values on Enter and on a submit button, after required fields", () => {
  const submitted: unknown[] = [];
  const invalid: string[] = [];
  const view = (email = "") => <Window>
    <form onSubmit={values => submitted.push(values)} onInvalid={name => invalid.push(name)}>
      <input id="email" name="email" required value={email} />
      <input id="news" type="checkbox" name="news" label="News" />
      <button id="cancel" type="button">Cancel</button>
      <button id="send">Send</button>
    </form>
  </Window>;
  let tree = compileTree(view());
  click(tree, "send");
  expect(invalid).toEqual(["email"]);
  click(tree, "cancel");
  expect(submitted).toEqual([]);
  tree = compileTree(view("a@b.c"));
  click(tree, "news");
  tree.handlers.get("email")!.onSubmit!("a@b.c");
  expect(submitted).toEqual([{ email: "a@b.c", news: true }]);
});

test("a select shows its first option, keeps the choice and submits it with a textarea", () => {
  const submitted: unknown[] = [];
  const invalid: string[] = [];
  const view = () => <Window>
    <form onSubmit={values => submitted.push(values)} onInvalid={name => invalid.push(name)}>
      <select id="plan" name="plan"><option value="free" disabled>Free</option><option value="pro">Pro</option><option value="team">Team</option></select>
      <textarea id="note" name="note" required />
      <button id="send">Send</button>
    </form>
  </Window>;
  let tree = compileTree(view());
  // The first enabled option, as in HTML.
  expect(tree.nodes.get("plan-trigger")!.control).toMatchObject({ role: "select", label: "Pro" });
  click(tree, "send");
  expect(invalid).toEqual(["note"]);
  tree = compileTree(view());
  click(tree, "plan-trigger");
  tree = compileTree(view());
  click(tree, "plan-option-team");
  tree = compileTree(view());
  expect(tree.nodes.get("plan-trigger")!.control).toMatchObject({ label: "Team" });
  tree.handlers.get("note")!.onChange!("Hello");
  click(tree, "send");
  expect(submitted).toEqual([{ plan: "team", note: "Hello" }]);
});

test("an uncontrolled select in an app shows the option chosen", async () => {
  const bridge = new FakeBridge();
  const app = createApp(() => <Window>
    <select id="plan"><option value="pro">Pro</option><option value="team">Team</option></select>
  </Window>, { bridge });
  const settled = () => new Promise<void>(resolve => setTimeout(resolve, 0));
  try {
    await app.ready;
    bridge.emit({ type: "click", id: "plan-trigger" });
    await settled();
    bridge.emit({ type: "click", id: "plan-option-team" });
    await settled();
    expect(sentNode(bridge.commands, "plan-trigger")?.control).toMatchObject({ role: "select", label: "Team" });
  } finally {
    app.close();
  }
});

test("lists get markers and the user-agent 40px indent", () => {
  const tree = compileTree(<Window><ol id="steps" start={3}><li>a</li><li>b</li></ol><ul id="bullets"><li>x</li></ul></Window>);
  expect(tree.nodes.get("steps")!.style.padding).toEqual({ left: 40 });
  const texts = [...tree.nodes.values()].filter(node => node.kind === "text").map(node => node.text);
  expect(texts).toEqual(["3.", "a", "4.", "b", "•", "x"]);
});

test("phrasing elements in a list item flow into one line box", () => {
  const tree = compileTree(<Window><ul><li id="item">Inline text with <strong>runs</strong> and <code>code</code></li></ul></Window>);
  const texts = [...tree.nodes.values()].filter(node => node.kind === "text" && node.text?.includes("Inline"));
  expect(texts.length).toBe(1);
  expect(texts[0]!.text).toBe("Inline text with runs and code");
  expect(texts[0]!.runs?.length).toBeGreaterThan(1);
});

test("a div with overflow auto scrolls, and CSS style names map to native ones", () => {
  const tree = compileTree(<Window>
    <div id="pane" style={{ overflow: "auto", height: 100 }}><p>Tall</p></div>
    <div id="sideways" style={{ overflowX: "scroll" }}><p>Wide</p></div>
    <div id="clipped" style={{ overflowY: "hidden" }} />
    <div id="row" style={{ display: "flex", alignItems: "center", justifyContent: "space-between", borderRadius: 6 }} />
    <img id="photo" src="a.png" width={10} height={10} style={{ objectFit: "cover" }} />
    <label htmlFor="disk">Disk</label><meter id="disk" value={0.5} />
    <label htmlFor="upload">Upload</label><progress id="upload" value={5} max={10} />
  </Window>);
  expect(tree.nodes.get("pane")!.kind).toBe("scroll");
  expect(tree.nodes.get("pane")!.scrollOrientation).toBe("vertical");
  expect(tree.nodes.get("sideways")!.scrollOrientation).toBe("horizontal");
  expect(tree.nodes.get("clipped")!.kind).toBe("view");
  expect(tree.nodes.get("clipped")!.style.overflow).toBe("hidden");
  expect(tree.nodes.get("row")!.style).toMatchObject({ direction: "row", align: "center", justify: "between", radius: 6 });
  expect(JSON.stringify(tree.nodes.get("photo"))).toContain('"cover"');
});

test("a block element that scrolls is the scroll container: its id, ref, handlers, semantics, place and margins", () => {
  const ref = () => {};
  const onScroll = () => {};
  const tree = compileTree(<Window>
    <ul id="list" ref={ref} {...{ onScroll } as object} role="listbox" aria-label="Fruit" style={{ overflowY: "auto", height: 50, position: "absolute", zIndex: 2, margin: 4 }}><li>a</li></ul>
    <pre id="code" style={{ overflowX: "auto", fontSize: 20 }}>wide</pre>
    <p id="plain" style={{ overflowY: "visible" }}>text</p>
  </Window>);
  expect(tree.nodes.get("list")).toMatchObject({ kind: "scroll", scrollOrientation: "vertical", aria: { role: "listbox", label: "Fruit" },
    style: { height: 50, position: "absolute", zIndex: 2, margin: 4 } });
  expect(tree.handlers.get("list")).toMatchObject({ onScroll, ref });
  expect(tree.handlers.has("list-content")).toBe(false);
  // A `pre` keeps its user-agent margins, 1em of its font size above and below, outside what scrolls.
  expect(tree.nodes.get("code")).toMatchObject({ kind: "scroll", scrollOrientation: "horizontal", style: { margin: { top: 20, bottom: 20 } } });
  // `visible` neither scrolls nor clips: the paragraph stays one text.
  expect(tree.nodes.get("plain")!.kind).toBe("text");
  expect(tree.nodes.has("plain-content")).toBe(false);
});

test("a scrolling block's paint, states, motion, padding and border are its box's, its text and layout its content's", () => {
  const tree = compileTree(<Window>
    <ul id="menu" style={{ overflowY: "auto", width: 200, height: 50, padding: 10, boxSizing: "content-box", opacity: 0, transition: { opacity: { duration: 200 } }, color: "red", hover: { background: "#eee", color: "blue" } } as object}><li>a</li></ul>
  </Window>);
  const [menu, content] = [tree.nodes.get("menu")!.style, tree.nodes.get("menu-content")!.style];
  expect(menu).toMatchObject({ width: 200, height: 50, padding: 10, boxSizing: "content-box", opacity: 0, transition: { opacity: { duration: 200 } }, hover: { background: "#eeeeee", foreground: "#0000ff" } });
  expect(content.hover).toEqual({ foreground: "#0000ff" });
  expect([content.padding, content.foreground, content.opacity]).toEqual([0, "#ff0000", undefined]);
});

test("a div's CSS filter and backdrop-filter compile their colour functions in written order", () => {
  const tree = compileTree(<Window>
    <div id="photo" style={{ filter: "contrast(1.5) grayscale(100%) blur(2px)" }} />
    <div id="pane" style={{ backdropFilter: "blur(8px) invert(1) sepia(40%)" }} />
  </Window>);
  expect(tree.nodes.get("photo")!.style.filter).toEqual([{ contrast: 1.5 }, { grayscale: 1 }, { blur: 2 }]);
  expect(tree.nodes.get("pane")!.style.glass).toMatchObject({ blur: 8, filter: [{ invert: 1 }, { sepia: 0.4 }] });
});

test("CSS flex-wrap, grid-auto-flow, order, visibility and sticky style names reach native", () => {
  const tree = compileTree(<Window>
    <div id="lines" style={{ display: "flex", flexWrap: "wrap-reverse" }} />
    <div id="wrapped" style={{ display: "flex", flexWrap: "wrap" }} />
    <div id="cells" style={{ display: "grid", gridAutoFlow: "column dense" }}>
      <div id="late" style={{ order: 2, visibility: "hidden" }} />
    </div>
    <div id="pane" style={{ overflow: "auto", height: 100 }}>
      <div id="head" style={{ position: "sticky", top: 0 }} />
    </div>
  </Window>);
  expect(tree.nodes.get("lines")!.style).toMatchObject({ wrap: "reverse" });
  expect(tree.nodes.get("lines")!.style).not.toHaveProperty("flexWrap");
  expect(tree.nodes.get("wrapped")!.style).toMatchObject({ wrap: true });
  expect(tree.nodes.get("cells")!.style).toMatchObject({ autoFlow: "column dense" });
  expect(tree.nodes.get("late")!.style).toMatchObject({ order: 2, visibility: "hidden" });
  expect(tree.nodes.get("head")!.style).toMatchObject({ position: "sticky", top: 0 });
});

test("tables lay out as a grid of auto columns with bold headers", () => {
  const tree = compileTree(<Window><table id="t"><thead><tr><th>Name</th><th>Age</th></tr></thead><tbody><tr><td>Ana</td><td>30</td></tr></tbody></table></Window>);
  expect(tree.nodes.get("t")!.style).toMatchObject({ display: "grid", columns: "repeat(2, auto)", gap: 2 });
  const cells = [...tree.nodes.values()].filter(node => node.kind === "text");
  expect(cells.map(node => [node.text, node.style.fontWeight])).toEqual([["Name", 700], ["Age", 700], ["Ana", 400], ["30", 400]]);
  expect(() => compileTree(<Window><tr /></Window>)).toThrow("must be inside a <table>");
});

test("a header cell holding a signal is bold and centred like one holding text", () => {
  const tree = compileTree(<Window><table id="t"><tr><th>{signal("Name")}</th><td>{signal("Ana")}</td></tr></table></Window>);
  const cells = [...tree.nodes.values()].filter(node => node.kind === "text");
  expect(cells.map(node => [node.text, node.style.fontWeight, node.style.textAlign])).toEqual([["Name", 700, "center"], ["Ana", 400, "start"]]);
});

test("a table without an id compiles in any position, keeping its node ids across renders", () => {
  const table = (text: string) => <table><caption>c</caption><tr><td>{text}</td></tr></table>;
  const views = [
    (text: string) => <Window>{table(text)}</Window>,
    (text: string) => <Window>{table(text)}{table(text)}<p>after</p></Window>,
    (text: string) => <Window><div><div>{table(text)}</div>{table(text)}<table id="t"><tr><td>{text}</td></tr></table></div></Window>,
    (text: string) => <Window>{["a", "b"].map(key => <div key={key}>{table(text)}</div>)}</Window>,
  ];
  for (const view of views) {
    const ids = (tree: ReturnType<typeof compileTree>) => [...tree.nodes.keys()];
    const before = compileTree(view("x"));
    const grids = [...before.nodes.values()].filter(node => node.control?.role === "grid");
    expect(grids.length).toBeGreaterThan(0);
    const scope = {};
    compileTree(view("x"), false, "auto", [], scope);
    const after = compileTree(view("y"), false, "auto", [], scope);
    expect(ids(after)).toEqual(ids(before));
    expect([...after.nodes.values()].filter(node => node.kind === "text" && node.text === "y").length).toBe(grids.length);
  }
});

test("colSpan and rowSpan place cells; pre, blockquote, meter and abbr follow user-agent styles", () => {
  const tree = compileTree(<Window>
    <table id="t"><tr><td id="wide" colSpan={2}>a</td></tr><tr><td id="tall" rowSpan={2}>b</td><td>c</td></tr><tr><td>d</td></tr></table>
    <pre id="code">{"a  b\n c"}</pre>
    <blockquote id="quote"><p>q</p></blockquote>
    <meter id="m" value={0.6} />
    <p id="p">An <abbr title="HyperText Markup Language">HTML</abbr> page</p>
  </Window>);
  expect(tree.nodes.get("t")!.style.columns).toBe("repeat(2, auto)");
  expect(tree.nodes.get("wide")!.style.gridColumn).toBe("span 2");
  expect(tree.nodes.get("tall")!.style.gridRow).toBe("span 2");
  expect(tree.nodes.get("code")!).toMatchObject({ text: "a  b\n c", style: { fontFamily: "monospace", whiteSpace: "pre" } });
  expect(tree.nodes.get("quote")!.style.margin).toEqual({ top: 14, bottom: 14, left: 40, right: 40 });
  expect(tree.nodes.get("m")!.control).toMatchObject({ role: "progress", value: 0.6, max: 1 });
  expect(tree.nodes.get("p")!.runs).toEqual([{ start: 3, end: 7, style: { textDecoration: "underline", textDecorationStyle: "dotted" } }]);
});

test("color and time inputs normalize their values like HTML", () => {
  const values: string[] = [];
  const view = () => <Window>
    <form id="f" onSubmit={v => values.push(JSON.stringify(v))}>
      <input id="c" type="color" name="color" defaultValue="#FF0000" />
      <input id="t" type="time" name="at" />
      <button id="go">Go</button>
    </form>
  </Window>;
  let tree = compileTree(view());
  expect(tree.nodes.get("c-hex")!.value).toBe("#ff0000");
  tree.handlers.get("t")!.onChange!("0930");
  tree = compileTree(view());
  expect(tree.nodes.get("t")!.value).toBe("09:30");
  click(tree, "c-swatch");
  tree = compileTree(view());
  click(tree, "c-3b82f6");
  tree = compileTree(view());
  click(tree, "go");
  expect(values.at(-1)).toBe(JSON.stringify({ color: "#3b82f6", at: "09:30" }));
  tree.handlers.get("t")!.onChange!("25:99");
  tree = compileTree(view());
  click(tree, "go");
  expect(JSON.parse(values.at(-1)!).at).toBe("");
});

test("details toggles its content and fieldset groups with a legend label", () => {
  const view = () => <Window><details id="d"><summary>More</summary><p id="hidden">body</p></details><fieldset><legend>Account</legend><p>x</p></fieldset></Window>;
  let tree = compileTree(view());
  expect(tree.nodes.has("hidden")).toBe(false);
  click(tree, "d-summary");
  tree = compileTree(view());
  expect(tree.nodes.has("hidden")).toBe(true);
  expect([...tree.nodes.values()].some(node => node.control?.role === "group" && node.control.label === "Account")).toBe(true);
});

test("inert on a list item, legend, row group, row, cell, caption or summary reaches the node built for it", () => {
  const tree = compileTree(<Window>
    <ul><li id="item" inert>a</li><li id="free">b</li></ul>
    <fieldset><legend id="legend" inert>Account</legend><input id="field" /></fieldset>
    <table>
      <caption inert>Totals</caption>
      <tbody inert><tr><td id="grouped">1</td></tr></tbody>
      <tr inert><th id="row-cell">2</th></tr>
      <tr><td id="cell" inert>3</td><td id="open">4</td></tr>
    </table>
    <details id="d" open><summary inert>More</summary>body</details>
  </Window>);
  const inert = (id: string) => tree.nodes.get(id)!.inert;
  for (const id of ["legend", "grouped", "row-cell", "cell", "d-summary"]) expect([id, inert(id)]).toEqual([id, true]);
  for (const id of ["free", "field", "open"]) expect([id, inert(id)]).toEqual([id, undefined]);
  const itemOf = (id: string) => [...tree.nodes.values()].find(node => node.children.some(child => child.id === id))!;
  const holds = (node: NativeNode, text: string): boolean => node.text === text || node.children.some(child => holds(child, text));
  expect([itemOf("item").inert, holds(itemOf("item"), "•")]).toEqual([true, true]);
  expect(itemOf("free").inert).toBeUndefined();
  expect([...tree.nodes.values()].find(node => node.text === "Totals")!.inert).toBe(true);
});

test("a legend, caption or summary holding a signal names its control and renames it without a render", async () => {
  const bridge = new FakeBridge();
  const step = signal(1);
  let renders = 0;
  const app = createApp(() => {
    renders++;
    return <Window>
      <fieldset><legend>Step {step}</legend><p>x</p></fieldset>
      <table id="t"><caption>{step}</caption><tr><td>x</td></tr></table>
      <details id="d"><summary>Step {step}</summary></details>
    </Window>;
  }, { bridge });
  try {
    await app.ready;
    const named = (root: NativeNode): [string, string | undefined][] => {
      const out: [string, string | undefined][] = [];
      const visit = (node: NativeNode): void => {
        if (node.control?.role === "group" || node.control?.role === "grid" || node.control?.role === "button") out.push([node.control.role, node.control.label]);
        node.children.forEach(visit);
      };
      visit(root);
      return out;
    };
    // Neither the "Table"/"Details" fallbacks nor the text before the signal: the whole text, now.
    expect(named(bridge.document!.root)).toEqual([["group", "Step 1"], ["grid", "1"], ["button", "Step 1"]]);
    bridge.commands.length = 0;
    step.value = 2;
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(renders).toBe(1);
    const patches = bridge.commands.filter(command => command.type === "patch");
    expect(patches.flatMap(command => command.nodes.map(node => [node.control?.role, node.control?.label]))).toEqual([["group", "Step 2"], ["grid", "2"], ["button", "Step 2"]]);
  } finally {
    app.close();
  }
});
