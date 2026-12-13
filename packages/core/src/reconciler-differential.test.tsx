import { describe, expect, test } from "bun:test";
import { Column, Pressable, Row, Text, View, Window, memo, signal } from "./index";
import { compileTree, diffTreeMutations, type CompiledTree } from "./reconciler";
import type { NativeNode, TreeMutation } from "./protocol";

/** Plain data with its keys sorted and undefined values left out: two equal trees print the same. */
function canonical(value: unknown): string {
  return JSON.stringify(value, (_key, item) => {
    if (typeof item !== "object" || item === null || Array.isArray(item)) return item;
    const sorted: Record<string, unknown> = {};
    for (const key of Object.keys(item).sort()) if (item[key] !== undefined) sorted[key] = item[key];
    return sorted;
  });
}

/** What native holds: the first tree, then every mutation batch applied, checked as native checks it. */
class NativeMirror {
  private nodes = new Map<string, NativeNode>();
  private children = new Map<string, string[]>();
  private root = "";

  reset(root: NativeNode): void {
    this.nodes.clear();
    this.children.clear();
    this.root = root.id;
    const add = (node: NativeNode) => {
      this.nodes.set(node.id, { ...node, children: [] });
      this.children.set(node.id, node.children.map(child => child.id));
      node.children.forEach(add);
    };
    add(root);
  }

  /**
   * As native's `Tree::mutate`: a create carries its children (all new, and no children list for
   * a node it carries), and a remove takes all below it but the nodes a children list of the batch moves.
   */
  apply(mutations: TreeMutation[]): void {
    const created = new Map<string, NativeNode>(), carried = new Set<string>(), touched = new Set<string>();
    const lists = new Map<string, string[]>(), removed = new Set<string>();
    const create = (node: NativeNode, nested: boolean) => {
      if (this.nodes.has(node.id) || created.has(node.id)) throw new Error(`create of an existing node ${node.id}`);
      created.set(node.id, node);
      if (nested || node.children.length > 0) carried.add(node.id);
      for (const child of node.children) create(child, true);
    };
    for (const mutation of mutations) {
      if (mutation.type === "create") create(mutation.node, false);
      else if (mutation.type === "patch") {
        if (!this.nodes.has(mutation.node.id) || touched.has(`patch ${mutation.node.id}`)) throw new Error(`bad patch of ${mutation.node.id}`);
        touched.add(`patch ${mutation.node.id}`);
      } else if (mutation.type === "children") {
        if (lists.has(mutation.id) || carried.has(mutation.id)) throw new Error(`a second children list for ${mutation.id}`);
        lists.set(mutation.id, mutation.children);
      } else {
        if (!this.nodes.has(mutation.id) || removed.has(mutation.id)) throw new Error(`bad remove of ${mutation.id}`);
        removed.add(mutation.id);
      }
    }
    for (const id of lists.keys()) if (!this.nodes.has(id) && !created.has(id)) throw new Error(`children of a missing node ${id}`);
    const listed = new Set([...lists.values()].flat());
    const pending = [...removed];
    while (pending.length) {
      for (const child of this.children.get(pending.pop()!)!) {
        if (removed.has(child) || listed.has(child)) continue;
        removed.add(child);
        pending.push(child);
      }
    }
    for (const id of removed) if (lists.has(id) || touched.has(`patch ${id}`)) throw new Error(`removed node ${id} also has another mutation`);
    for (const node of created.values()) {
      this.nodes.set(node.id, { ...node, children: [] });
      this.children.set(node.id, node.children.map(child => child.id));
    }
    for (const mutation of mutations) if (mutation.type === "patch") this.nodes.set(mutation.node.id, { ...mutation.node, children: [] });
    for (const [id, list] of lists) this.children.set(id, [...list]);
    for (const id of removed) {
      this.nodes.delete(id);
      this.children.delete(id);
    }
  }

  setTexts(ids: string[], texts: string[]): void {
    ids.forEach((id, index) => { this.nodes.set(id, { ...this.nodes.get(id)!, text: texts[index] }); });
  }

  /** The nested tree; every node native holds must be in it. */
  tree(): NativeNode {
    let reached = 0;
    const build = (id: string): NativeNode => {
      const node = this.nodes.get(id);
      if (!node) throw new Error(`a child that native does not hold: ${id}`);
      reached++;
      return { ...node, children: this.children.get(id)!.map(build) };
    };
    const root = build(this.root);
    if (reached !== this.nodes.size) throw new Error(`native holds ${this.nodes.size - reached} nodes outside the tree`);
    return root;
  }
}

/** A seeded generator (mulberry32): a failing seed replays. */
function random(seed: number): (n: number) => number {
  let state = seed >>> 0;
  return n => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * n);
  };
}

type Item = { id: number; label: string; tone: number; count: number; tags: number[] };

/** An app that keeps its state in plain variables and objects, changed in place or replaced, as apps do. */
function makeApp(seed: number) {
  const rand = random(seed);
  let nextId = 0;
  const makeItem = (): Item => ({ id: nextId++, label: `item ${rand(50)}`, tone: rand(4), count: rand(12), tags: Array.from({ length: rand(4) }, () => rand(9) + 1) });
  let items = Array.from({ length: 24 }, makeItem);
  let shown = [true, true, true, true];
  let query = "";
  let order = 0;
  let page = 0;
  let selected = -1;
  let version = 0;
  let accent = "#ff0000";
  const rowStyle = { height: 24, background: "#ffffff", padding: { left: 4, right: 4 } };
  const toneStyles = [{ foreground: "#111111" }, { foreground: "#222222" }, { foreground: "#333333" }, { foreground: "#444444" }];
  const log: string[] = [];

  const Badge = memo((props: { n: number }) => <Text style={{ fontSize: 10 }}>{"#" + props.n}</Text>);
  function Tag(props: { n: number }) {
    return <View style={{ width: props.n, height: 2 }} />;
  }
  // Its output is made of pure elements only: an unchanged row is reused.
  function ItemRow(props: { item: Item }) {
    const item = props.item;
    // Fixed when the row renders: a handler kept from an earlier render reports old values.
    const stamp = `${item.id}:${version}:${accent}`;
    return <Row style={rowStyle}>
      <Text style={toneStyles[item.tone]}>{item.label}</Text>
      <Text>{String(item.count)}</Text>
      {selected === item.id ? <Text id={`a-selected-${item.id}`}>selected</Text> : null}
      <Pressable id={`a-press-${item.id}`} autoFocus={item.count % 4 === 0} onClick={() => { log.push(stamp); }} style={{ width: 10, height: 10, background: accent }} />
      <Row>{item.tags.map((tag, index) => <View key={index} style={{ width: tag, height: 2 }} />)}</Row>
    </Row>;
  }
  // A plain component and a memo inside: compiled every time, its memo kept.
  function AltRow(props: { item: Item }) {
    const item = props.item;
    const stamp = `${item.id}:${version}:${accent}`;
    return <Row style={rowStyle}>
      <Text style={toneStyles[item.tone]}>{item.label}</Text>
      {selected === item.id ? <Text id={`b-selected-${item.id}`}>selected</Text> : null}
      <Pressable id={`b-press-${item.id}`} onClick={() => { log.push(stamp); }} style={{ width: 10, height: 10, background: accent }} />
      <Row>{item.tags.map((tag, index) => <Tag key={index} n={tag} />)}</Row>
      {item.count % 3 === 0 ? <Badge n={item.count} /> : null}
    </Row>;
  }
  const visible = () => {
    const passing = items.filter(item => shown[item.tone] && item.label.includes(query));
    if (order === 1) passing.sort((a, b) => a.count - b.count || a.id - b.id);
    if (order === 2) passing.reverse();
    return passing;
  };
  // A node that moves between parents: into a parent created with it, and out of one removed.
  const roamer = () => <Text id="roamer">{`roamer ${version}`}</Text>;
  const view = () => <Window title="differential">
    <Column id="main">
      <Text>{`page ${page} version ${version}`}</Text>
      {version % 3 === 0 ? roamer() : null}
      {version % 3 === 1 ? <Column id={`wrap-${version}`}><Row><Text>wrapped</Text>{roamer()}</Row></Column> : null}
      <Column id="dock">{version % 3 === 2 ? roamer() : null}<Text>dock</Text></Column>
      {page === 0 ? <Column id="rows">{visible().map(item => <ItemRow key={item.id} item={item} />)}</Column>
        : page === 1 ? <Column id="plain">{visible().map(item => <View key={item.id} style={{ height: 10 + item.count, background: toneStyles[item.tone].foreground }}><Text>{item.label}</Text></View>)}</Column>
        : page === 2 ? <Text>nothing</Text>
        : <Column id="alt">
            {visible().reverse().map(item => <AltRow key={item.id} item={item} />)}
            <Row>{items.slice(0, 6).map(item => <View key={item.id} style={{ width: item.count }} />)}</Row>
          </Column>}
    </Column>
  </Window>;

  const changes: (() => void)[] = [
    () => { const tone = rand(4); shown = shown.map((value, index) => index === tone ? !value : value); },
    () => { query = ["", "", "1", "2", "item", "z"][rand(6)]!; },
    () => { order = rand(3); },
    () => { page = rand(4); },
    () => { selected = items.length ? items[rand(items.length)]!.id : -1; },
    () => { if (items.length) items[rand(items.length)]!.label = `item ${rand(50)}`; },
    () => { if (items.length) { const at = rand(items.length); items = items.map((item, index) => index === at ? { ...item, count: rand(12) } : item); } },
    () => { items = [...items, makeItem()]; },
    () => { if (items.length) { const at = rand(items.length); items = items.filter((_, index) => index !== at); } },
    () => { rowStyle.background = ["#ffffff", "#eeeeee", "#dddddd"][rand(3)]!; },
    () => { rowStyle.padding.left = rand(8); },
    () => { toneStyles[rand(4)]!.foreground = `#${String(rand(10)).repeat(6)}`; },
    () => { accent = ["#ff0000", "#00ff00", "#0000ff"][rand(3)]!; },
    () => { version++; },
    () => { if (items.length) items[rand(items.length)]!.tags.reverse(); },
    () => { if (items.length) items[rand(items.length)]!.tags.push(rand(9) + 1); },
    () => {},
  ];
  const step = () => { for (let count = rand(3) + 1; count > 0; count--) changes[rand(changes.length)]!(); };
  return { view, step, log };
}

/** The ids with handlers and what calling each `onClick` logs, in id order. */
function clicks(tree: CompiledTree, log: string[]): string[] {
  const out: string[] = [];
  for (const id of [...tree.handlers.keys()].sort()) {
    const handlers = tree.handlers.get(id)!;
    log.length = 0;
    handlers.onClick?.();
    out.push(`${id} ${Object.keys(handlers).sort().join(",")} ${log.join(" ")}`);
  }
  return out;
}

describe("update against a full re-render", () => {
  for (const seed of [1, 2, 3, 4, 5, 6, 7, 8]) {
    test(`random updates, seed ${seed}: the same tree, handlers and native state as a full compile`, () => {
      const app = makeApp(seed);
      const scope = {};
      let previous = compileTree(app.view(), false, "auto", [], scope);
      const mirror = new NativeMirror();
      mirror.reset(previous.document.root);
      // Nodes of earlier trees: the run must reuse some and bring back some that left.
      const compiled = new WeakSet<NativeNode>(previous.nodes.values());
      let kept = 0, back = 0;
      // Creates carrying a subtree, flat creates of a parent a node moved into, removes of a parent a node left.
      let carriedCreates = 0, movedIn = 0, movedOut = 0;
      for (let index = 0; index < 250; index++) {
        app.step();
        const next = compileTree(app.view(), false, "auto", [], scope);
        for (const [id, node] of next.nodes) {
          if (previous.nodes.get(id) === node) kept++;
          else if (compiled.has(node)) back++;
          compiled.add(node);
        }
        const full = compileTree(app.view(), false, "auto", [], undefined);
        const where = `seed ${seed}, update ${index}`;
        // The diff walks children lists and skips a child object both trees hold there: the node
        // map must hold the very objects of the lists.
        const stray = [...next.nodes.values()].flatMap(node => node.children).find(child => next.nodes.get(child.id) !== child);
        expect(`${where} ${stray?.id}`).toBe(`${where} undefined`);
        expect(next.nodes.get(next.document.root.id)).toBe(next.document.root);
        expect(`${where} ${canonical(next.document.root)}`).toBe(`${where} ${canonical(full.document.root)}`);
        expect(next.fields).toEqual(full.fields!);
        expect(next.autoFocus).toEqual(full.autoFocus);
        expect(clicks(next, app.log)).toEqual(clicks(full, app.log));
        const texts = { ids: [] as string[], texts: [] as string[] };
        const mutations = diffTreeMutations(previous, next, undefined, texts);
        if (mutations === null) mirror.reset(next.document.root);
        else {
          for (const mutation of mutations) {
            if (mutation.type === "create" && mutation.node.children.length > 0) carriedCreates++;
            if (mutation.type === "create" && mutation.node.children.length === 0 && next.nodes.get(mutation.node.id)!.children.length > 0) movedIn++;
            if (mutation.type === "remove" && previous.nodes.get(mutation.id)!.children.some(function moved(child: NativeNode): boolean { return next.nodes.has(child.id) || child.children.some(moved); })) movedOut++;
          }
          mirror.setTexts(texts.ids, texts.texts);
          mirror.apply(mutations);
        }
        expect(`${where} ${canonical(mirror.tree())}`).toBe(`${where} ${canonical(full.document.root)}`);
        previous = next;
      }
      expect(kept).toBeGreaterThan(0);
      expect(back).toBeGreaterThan(0);
      expect(carriedCreates).toBeGreaterThan(0);
      expect(movedIn).toBeGreaterThan(0);
      expect(movedOut).toBeGreaterThan(0);
    });
  }
});

describe("subtrees that leave and come back", () => {
  let suffix = "";
  type Entry = { id: number; label: string };
  function EntryRow(props: { entry: Entry }) {
    return <Row style={{ height: 20 }}><Text>{props.entry.label + suffix}</Text></Row>;
  }
  const entries = Array.from({ length: 20 }, (_, id) => ({ id, label: `entry ${id}` }));
  const list = (shown: boolean) => <Window title="w"><Column id="list">{shown ? entries.map(entry => <EntryRow key={entry.id} entry={entry} />) : null}</Column></Window>;

  test("rows shown again unchanged keep their compiled nodes", () => {
    suffix = "";
    const scope = {};
    const first = compileTree(list(true), false, "auto", [], scope);
    compileTree(list(false), false, "auto", [], scope);
    const back = compileTree(list(true), false, "auto", [], scope);
    expect(back.nodes.get("list/k:3")).toBe(first.nodes.get("list/k:3")!);
  });

  test("rows shown again after the state they read changed show the new state", () => {
    suffix = "";
    const scope = {};
    compileTree(list(true), false, "auto", [], scope);
    compileTree(list(false), false, "auto", [], scope);
    suffix = "!";
    const back = compileTree(list(true), false, "auto", [], scope);
    expect([...back.nodes.values()].filter(node => node.kind === "text").map(node => node.text)).toEqual(entries.map(entry => entry.label + "!"));
  });

  test("a row bound to a signal that changed while it was gone shows the new value", () => {
    const value = signal("a");
    const view = (shown: boolean) => <Window title="s"><Column id="list">{shown ? [0, 1].map(id => <Row key={id}><Text>{value}</Text></Row>) : null}</Column></Window>;
    const scope = {};
    compileTree(view(true), false, "auto", [], scope);
    compileTree(view(true), false, "auto", [], scope);
    compileTree(view(false), false, "auto", [], scope);
    value.value = "b";
    const back = compileTree(view(true), false, "auto", [], scope);
    expect([...back.nodes.values()].filter(node => node.kind === "text").map(node => node.text)).toEqual(["b", "b"]);
  });

  test("an id two kept rows repeat is reported when both come back", () => {
    const view = (rows: number[]) => <Window title="d"><Column id="list">{rows.map(row => <Row key={row}><Text id="shared">{`row ${row}`}</Text></Row>)}</Column></Window>;
    const scope = {};
    compileTree(view([1]), false, "auto", [], scope);
    compileTree(view([1]), false, "auto", [], scope);
    compileTree(view([2]), false, "auto", [], scope);
    compileTree(view([2]), false, "auto", [], scope);
    expect(() => compileTree(view([1, 2]), false, "auto", [], scope)).toThrow("Duplicate node id: shared");
    expect(() => compileTree(view([1, 2]), false, "auto", [], scope)).toThrow("Duplicate node id: shared");
    expect(compileTree(view([2]), false, "auto", [], scope).nodes.get("shared")?.text).toBe("row 2");
  });

  test("the first repeated id in compile order is the one reported", () => {
    const row = (key: string, id: string) => <Row key={key}><Text id={id}>{key}</Text></Row>;
    const view = (rows: [string, string][]) => <Window title="d"><Column id="list">{rows.map(([key, id]) => row(key, id))}</Column></Window>;
    const scope = {};
    const kept: [string, string][] = [["k1", "first"], ["k2", "second"]];
    compileTree(view(kept), false, "auto", [], scope);
    compileTree(view(kept), false, "auto", [], scope);
    const clashing: [string, string][] = [["x", "second"], ...kept, ["y", "first"]];
    expect(() => compileTree(view(clashing), false, "auto", [], undefined)).toThrow("Duplicate node id: second");
    expect(() => compileTree(view(clashing), false, "auto", [], scope)).toThrow("Duplicate node id: second");
  });

  test("autoFocus controls in kept rows are still focused when they appear", () => {
    const view = (shown: boolean) => <Window title="f"><Column id="list">
      {shown ? [0, 1].map(id => <Row key={id}><Pressable id={`press-${id}`} autoFocus onClick={() => {}} /></Row>) : null}
    </Column></Window>;
    const scope = {};
    const steps = [true, true, true, false, true];
    for (const shown of steps) expect(compileTree(view(shown), false, "auto", [], scope).autoFocus).toEqual(compileTree(view(shown)).autoFocus);
    expect(compileTree(view(true), false, "auto", [], scope).autoFocus).toEqual(["press-0", "press-1"]);
  });
});

describe("shared objects changed in place", () => {
  // `flex` comes before `style` and differs between compiles, so a comparison stops before it reaches `shared`.
  const shared = { width: 5, height: 5, background: "#aaaaaa" };
  const view = (flex: number, shown = true) => <Window title="s"><Column id="list">
    {shown ? [1].map(id => <Row key={id}><View flex={flex} style={shared} id="shared" /></Row>) : null}
  </Column></Window>;
  const background = (tree: CompiledTree) => tree.nodes.get("shared")?.style.background;

  test("a kept row compiled while the object held another value shows its value now", () => {
    shared.background = "#aaaaaa";
    const scope = {};
    for (let index = 0; index < 3; index++) compileTree(view(1), false, "auto", [], scope);
    shared.background = "#bbbbbb";
    expect(background(compileTree(view(2), false, "auto", [], scope))).toBe("#bbbbbb");
    shared.background = "#aaaaaa";
    expect(background(compileTree(view(2), false, "auto", [], scope))).toBe("#aaaaaa");
  });

  test("a row reused with another object equal by value shows a later change of that object", () => {
    const first = { foreground: "#bbbbbb" }, second = { foreground: "#aaaaaa" };
    const view = (key: number, style: object) => <Window title="s"><Column id="list">{[key].map(row => <Row key={row}><Text style={style}>{`row ${row}`}</Text></Row>)}</Column></Window>;
    const foregrounds = (tree: CompiledTree) => [...tree.nodes.values()].filter(node => node.kind === "text").map(node => node.style.foreground);
    const scope = {};
    // A row of its own sees `second` shared first (its copy is taken).
    compileTree(view(9, second), false, "auto", [], scope);
    compileTree(view(9, second), false, "auto", [], scope);
    compileTree(view(1, first), false, "auto", [], scope);
    second.foreground = "#bbbbbb";
    expect(foregrounds(compileTree(view(1, second), false, "auto", [], scope))).toEqual(["#bbbbbb"]);
    second.foreground = "#aaaaaa";
    expect(foregrounds(compileTree(view(1, second), false, "auto", [], scope))).toEqual(["#aaaaaa"]);
  });

  // The entry's own object was compared by its value now, not by what it held when the row compiled.
  test("a row given a new object equal to its old one changed in place shows the new value", () => {
    const view = (style: object, shown = true) => <Window title="s"><Column id="list">
      {shown ? [1].map(row => <Row key={row}><Text style={style}>{`row ${row}`}</Text></Row>) : null}
    </Column></Window>;
    const foregrounds = (tree: CompiledTree) => [...tree.nodes.values()].filter(node => node.kind === "text").map(node => node.style.foreground);
    for (const hidden of [false, true]) {
      const old = { foreground: "#aaaaaa" };
      const scope = {};
      compileTree(view(old), false, "auto", [], scope);
      if (hidden) compileTree(view(old, false), false, "auto", [], scope);
      old.foreground = "#bbbbbb";
      expect(foregrounds(compileTree(view({ foreground: "#bbbbbb" }), false, "auto", [], scope))).toEqual(["#bbbbbb"]);
    }
  });

  test("a row that comes back after the object changed back shows its value now", () => {
    shared.background = "#aaaaaa";
    const scope = {};
    for (let index = 0; index < 3; index++) compileTree(view(1), false, "auto", [], scope);
    shared.background = "#bbbbbb";
    compileTree(view(2), false, "auto", [], scope);
    shared.background = "#aaaaaa";
    compileTree(view(2, false), false, "auto", [], scope);
    expect(background(compileTree(view(2), false, "auto", [], scope))).toBe("#aaaaaa");
  });
});
