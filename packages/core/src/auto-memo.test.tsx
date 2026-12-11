import { describe, expect, test } from "bun:test";
import { Button, Column, Pressable, Row, Scroll, Text, View, Window, signal } from "./index";
import { compileTree } from "./reconciler";
import type { VNode } from "./jsx-runtime";

describe("automatic memo of list items", () => {
  const grid = (changed: number, label: string, extra?: (i: number) => unknown) => <Window title="grid">
    <View>{Array.from({ length: 100 }, (_, i) => <View key={i} style={{ width: 10, background: i === changed ? "#f00" : "#00f" }}>
      <Text>{i === changed ? label : String(i)}</Text>
      {extra?.(i) as never}
    </View>)}</View>
  </Window>;

  test("an unchanged item keeps its compiled nodes; a changed one compiles again", () => {
    const scope = {};
    compileTree(grid(0, "a"), false, "auto", [], scope);
    const first = compileTree(grid(0, "a"), false, "auto", [], scope);
    const second = compileTree(grid(0, "b"), false, "auto", [], scope);
    const id = (i: number) => `root/c/k:${i}`;
    expect(second.nodes.get(id(5))).toBe(first.nodes.get(id(5)));
    expect(second.nodes.get(id(0))).not.toBe(first.nodes.get(id(0)));
    const label = [...second.nodes.values()].find(node => node.kind === "text" && node.text === "b");
    expect(label).toBeDefined();
  });

  test("an item with a component that may read state is compiled every time", () => {
    const scope = {};
    let value = "x";
    const Reads = () => <Text>{value}</Text>;
    const view = () => grid(-1, "", i => i === 3 ? <Reads /> : null);
    compileTree(view(), false, "auto", [], scope);
    compileTree(view(), false, "auto", [], scope);
    value = "y";
    const next = compileTree(view(), false, "auto", [], scope);
    expect([...next.nodes.values()].some(node => node.kind === "text" && node.text === "y")).toBe(true);
  });

  test("a new handler is not hidden by a reused item", () => {
    const scope = {};
    const calls: string[] = [];
    const view = (tag: string) => <Window title="h"><View>{[0, 1].map(i => <div key={i} onClick={() => { calls.push(tag); }} />)}</View></Window>;
    compileTree(view("a"), false, "auto", [], scope);
    const next = compileTree(view("b"), false, "auto", [], scope);
    for (const handlers of next.handlers.values()) handlers.onClick?.();
    expect(calls).toEqual(["b", "b"]);
  });

  test("an unchanged item with a button is reused, and a changed label compiles again", () => {
    const scope = {};
    const onClick = () => {};
    const view = (label: string) => <Window title="b"><View>{[0, 1].map(i => <View key={i}><Button size="sm" onClick={onClick}>{i === 0 ? label : "Open"}</Button></View>)}</View></Window>;
    compileTree(view("a"), false, "auto", [], scope);
    const first = compileTree(view("a"), false, "auto", [], scope);
    const next = compileTree(view("b"), false, "auto", [], scope);
    const id = (i: number) => `root/c/k:${i}`;
    expect(next.nodes.get(id(1))).toBe(first.nodes.get(id(1)));
    expect(next.nodes.get(id(0))).not.toBe(first.nodes.get(id(0)));
    expect([...next.nodes.values()].some(node => node.kind === "button" && node.text === "b")).toBe(true);
  });
});

describe("automatic memo of keyed rows of plain function components", () => {
  let suffix = "";
  type Item = { id: number; label: string };
  // Not marked pure: it reads module state.
  function ItemRow(props: { item: Item }) {
    return <Row style={{ height: 20 }}><Text>{props.item.label + suffix}</Text><View style={{ width: props.item.id }} /></Row>;
  }
  const items = Array.from({ length: 30 }, (_, i) => ({ id: i, label: `item ${i}` }));
  const list = (order: Item[]) => <Window title="l"><Column id="list">{order.map(item => <ItemRow key={item.id} item={item} />)}</Column></Window>;

  test("reordered rows keep their compiled nodes", () => {
    suffix = "";
    const scope = {};
    const first = compileTree(list(items), false, "auto", [], scope);
    const reversed = compileTree(list([...items].reverse()), false, "auto", [], scope);
    const row = (tree: typeof first, i: number) => tree.nodes.get("list/k:" + i)!;
    expect(row(reversed, 7)).toBe(row(first, 7));
    expect(reversed.nodes.get("list")!.children.map(node => node.id)).toEqual(first.nodes.get("list")!.children.map(node => node.id).reverse());
  });

  test("rows compile what a fresh compile does when the state they read changes", () => {
    const scope = {};
    const views = [
      () => { suffix = ""; return list(items); },
      () => { suffix = ""; return list([...items].reverse()); },
      () => { suffix = "!"; return list([...items].reverse()); },
      () => { suffix = "!"; return list(items.filter(item => item.id % 3 !== 0)); },
      () => { suffix = "?"; return list(items); },
    ];
    for (const view of views) {
      const memoized = compileTree(view(), false, "auto", [], scope);
      const fresh = compileTree(view(), false, "auto", []);
      expect(memoized.document).toEqual(fresh.document);
    }
  });
});

describe("automatic memo against entries", () => {
  test("a reused row shows a shared object changed in place, then is reused again", () => {
    const scope = {};
    const shared = { background: "#ffffff" };
    function Item(props: { i: number }) {
      return <Row style={shared}><Text>{String(props.i)}</Text></Row>;
    }
    const view = () => <Window title="s"><Column id="list">{[0, 1, 2].map(i => <Item key={i} i={i} />)}</Column></Window>;
    for (let render = 0; render < 3; render++) compileTree(view(), false, "auto", [], scope);
    shared.background = "#000000";
    const changed = compileTree(view(), false, "auto", [], scope);
    expect(changed.nodes.get("list/k:1")!.style.background).toBe("#000000");
    const again = compileTree(view(), false, "auto", [], scope);
    expect(again.nodes.get("list/k:1")).toBe(changed.nodes.get("list/k:1"));
  });

  test("a row never reads an object it passes to an app component, getters included", () => {
    const scope = {};
    let reads = 0;
    const host = { get app(): unknown { reads++; throw new Error("app not ready"); } };
    function Widget(props: { host: typeof host; i: number }) {
      return <Text>{String(props.i)}</Text>;
    }
    const view = () => <Window title="g"><Column id="list">{[0, 1, 2].map(i => <Row key={i}><Widget host={host} i={i} /></Row>)}</Column></Window>;
    for (let render = 0; render < 3; render++) {
      const tree = compileTree(view(), false, "auto", [], scope);
      expect(tree.nodes.get("list/k:1")).toBeDefined();
    }
    expect(reads).toBe(0);
  });

  test("a row holding data it cannot copy (a getter that throws, a cycle) renders and follows changes", () => {
    const scope = {};
    const host = { get app(): unknown { throw new Error("app not ready"); } };
    const cyclic: Record<string, unknown> = { flex: 1 };
    cyclic.self = cyclic;
    const styles = [{ host }, cyclic];
    let label = "a";
    const view = () => <Window title="u"><Column id="list">{styles.map((style, i) => <Row key={i} style={style as never}><Text>{label}</Text></Row>)}</Column></Window>;
    for (const next of ["a", "a", "b", "c"]) {
      label = next;
      const tree = compileTree(view(), false, "auto", [], scope);
      expect([...tree.nodes.values()].filter(node => node.kind === "text" && node.text === next)).toHaveLength(2);
    }
  });

  test("rows with inline handlers are reused, and a click calls the latest closure", () => {
    const scope = {};
    const calls: string[] = [];
    let tag = "a";
    function Item(props: { i: number }) {
      const now = tag;
      return <Row><Pressable onClick={() => { calls.push(now + props.i); }}><Text>{String(props.i)}</Text></Pressable></Row>;
    }
    const view = () => <Window title="h"><Column id="list">{[0, 1, 2].map(i => <Item key={i} i={i} />)}</Column></Window>;
    compileTree(view(), false, "auto", [], scope);
    tag = "b";
    const first = compileTree(view(), false, "auto", [], scope);
    tag = "c";
    const next = compileTree(view(), false, "auto", [], scope);
    expect(next.nodes.get("list/k:1")).toBe(first.nodes.get("list/k:1"));
    next.handlers.get("list/k:1/c")!.onClick!();
    expect(calls).toEqual(["c1"]);
  });

  test("a handler the node holds only through a wrapper is the latest one too", () => {
    const scope = {};
    const calls: string[] = [];
    const view = (tag: string) => <Window title="w"><View id="list">{[0, 1].map(i => <div key={i} onMouseEnter={() => { calls.push(tag); }} />)}</View></Window>;
    compileTree(view("a"), false, "auto", [], scope);
    compileTree(view("b"), false, "auto", [], scope);
    const next = compileTree(view("c"), false, "auto", [], scope);
    next.handlers.get("list/k:0")!.onHover!(true);
    expect(calls).toEqual(["c"]);
  });

  test("a closure passed as a direct handler and through a wrapper is the latest in both", () => {
    const scope = {};
    const calls: string[] = [];
    let selected = 0;
    function Item(props: { i: number }) {
      const now = selected;
      const show = () => { calls.push(`${props.i}:${now}`); };
      return <div onClick={show} onMouseLeave={show}><Text>{String(props.i)}</Text></div>;
    }
    const view = () => <Window title="t"><View id="list">{[0, 1].map(i => <Item key={i} i={i} />)}</View></Window>;
    let tree = compileTree(view(), false, "auto", [], scope);
    for (selected = 1; selected <= 3; selected++) tree = compileTree(view(), false, "auto", [], scope);
    tree.handlers.get("list/k:0")!.onHover!(false);
    tree.handlers.get("list/k:0")!.onClick!();
    expect(calls).toEqual(["0:3", "0:3"]);
  });

  test("a list whose rows change every render does not stop another list's reuse", () => {
    const scope = {};
    let tick = 0;
    function Busy(props: { i: number }) {
      return <Row style={{ width: tick + props.i }}><Text>busy</Text></Row>;
    }
    const view = () => <Window title="b"><Column>
      <Column id="busy">{Array.from({ length: 80 }, (_, i) => <Busy key={i} i={i} />)}</Column>
      <Column id="still">{Array.from({ length: 20 }, (_, i) => <Row key={i}><Text>{`still ${i}`}</Text></Row>)}</Column>
    </Column></Window>;
    let previous = compileTree(view(), false, "auto", [], scope);
    for (let render = 0; render < 4; render++) {
      tick++;
      const next = compileTree(view(), false, "auto", [], scope);
      if (render > 0) expect(next.nodes.get("still/k:5")).toBe(previous.nodes.get("still/k:5"));
      previous = next;
    }
  });
});

describe("automatic memo: items whose texts alone changed are patched", () => {
  const row = (i: number, label: unknown, tick: number) => <Row key={i} style={{ height: 36 }} gap={12}>
    <Text style={{ flex: 1 }}>Record {i}: {label as never} {tick}</Text>
    <Button size="sm">Open</Button>
  </Row>;
  const list = (tick: number, label: (i: number) => unknown = () => "text", count = 20) =>
    <Window title="list"><Column><Scroll id="s"><Column>{Array.from({ length: count }, (_, i) => row(i, label(i), tick))}</Column></Scroll></Column></Window>;

  /** The scoped (memoized, patched) compile must equal a compile from scratch, render after render. */
  function expectSameAsFresh(views: (() => VNode)[]): void {
    const scope = {};
    for (const view of views) {
      const memoized = compileTree(view(), false, "auto", [], scope);
      const fresh = compileTree(view(), false, "auto", []);
      expect(memoized.document).toEqual(fresh.document);
      expect([...memoized.nodes.keys()].sort()).toEqual([...fresh.nodes.keys()].sort());
      for (const [id, node] of memoized.nodes) expect(node).toEqual(fresh.nodes.get(id)!);
    }
  }

  test("a changed text is patched and the rest of the item is reused", () => {
    const scope = {};
    compileTree(list(0), false, "auto", [], scope);
    const first = compileTree(list(1), false, "auto", [], scope);
    const next = compileTree(list(2), false, "auto", [], scope);
    const rowId = "s/c/k:3";
    const text = (tree: typeof next) => [...tree.nodes.values()].find(node => node.kind === "text" && node.id.startsWith(rowId + "/"))!;
    expect(text(next).text).toBe("Record 3: text 2");
    expect(text(next)).not.toBe(text(first));
    const button = (tree: typeof next) => [...tree.nodes.values()].find(node => node.kind === "button" && node.id.startsWith(rowId + "/"))!;
    expect(button(next)).toBe(button(first));
    expect(next.nodes.get(rowId)!.children).toContain(text(next));
  });

  test("patched renders compile exactly what a fresh compile does", () => {
    expectSameAsFresh([
      () => list(0), () => list(1), () => list(2), () => list(2),
      // Whitespace collapses, numbers, empty strings.
      () => list(3, i => i % 2 ? "two  spaces" : 7), () => list(3, i => i % 3 ? "" : "x"),
      // A text that becomes an element (not plain) and back.
      () => list(4, i => i === 2 ? <strong>bold</strong> : "t"), () => list(5), () => list(6),
      // Structure and style changes, fewer items, more items.
      () => list(7, () => "t", 10), () => list(8, () => "t", 25), () => list(9, () => "u", 25),
    ]);
  });

  test("a style change next to a text change compiles the item again", () => {
    const scope = {};
    const view = (tick: number, flex: number) => <Window title="w"><Column>{[0, 1].map(i => <Row key={i}><Text style={{ flex }}>{tick}</Text></Row>)}</Column></Window>;
    compileTree(view(0, 1), false, "auto", [], scope);
    compileTree(view(1, 1), false, "auto", [], scope);
    const next = compileTree(view(2, 2), false, "auto", [], scope);
    const texts = [...next.nodes.values()].filter(node => node.kind === "text");
    expect(texts.map(node => [node.text, node.style.flex])).toEqual([["2", 2], ["2", 2]]);
  });
});

describe("compiled styles", () => {
  test("equal styles under the same inherited font are one object; a signal-bound one is its own", () => {
    const color = signal("#ff0000");
    const tree = compileTree(<Window title="s"><Column>
      <Text id="a" style={{ flex: 1 }}>one</Text>
      <Text id="b" style={{ flex: 1 }}>two</Text>
      <Column style={{ fontSize: 20 }}><Text id="c" style={{ flex: 1 }}>three</Text></Column>
      <Text id="d" style={{ flex: 1, foreground: color }}>four</Text>
      <Text id="e" style={{ flex: 1, foreground: color }}>five</Text>
    </Column></Window>);
    const style = (id: string) => tree.nodes.get(id)!.style;
    expect(style("a")).toBe(style("b"));
    // Another inherited font: another style.
    expect(style("c")).not.toBe(style("a"));
    expect(style("c").fontSize).toBe(20);
    expect(style("d")).not.toBe(style("e"));
    expect(style("d")).toEqual(style("e"));
  });
});

describe("automatic memo inside a memoized item", () => {
  test("a memoized item's many children keep entries of their own; a few do not need them", () => {
    const scope = {};
    const grid = (changed: number, tag: string) => <Window title="g"><Column>{[0, 1].map(row => <Row key={row}>
      {Array.from({ length: 10 }, (_, i) => <View key={i} style={{ width: row === 0 && i === changed ? 20 : 10 }}><Text>{tag}</Text></View>)}
    </Row>)}</Column></Window>;
    compileTree(grid(3, "a"), false, "auto", [], scope);
    const first = compileTree(grid(3, "a"), false, "auto", [], scope);
    const next = compileTree(grid(4, "a"), false, "auto", [], scope);
    const cell = (tree: typeof next, i: number) => [...tree.nodes.values()].find(node => node.id.endsWith(`k:0/k:${i}`))!;
    // Row 0 compiled again, but its unchanged cells (ten of them: more than a few) were reused.
    expect(cell(next, 7)).toBe(cell(first, 7));
    expect(cell(next, 4)).not.toBe(cell(first, 4));
    expect(cell(next, 4).style.width).toBe(20);
    expect(cell(next, 3).style.width).toBe(10);
  });
});
