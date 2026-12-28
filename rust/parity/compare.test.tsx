// The comparator's self-test: documents that mean the same pass however Rust writes them, and each
// kind of difference is caught with its path.   bun test rust/parity/compare.test.ts
import { describe, expect, test } from "bun:test";
import { Button, Column, Input, Text, Window } from "@tarve/core";
import { compareRuns } from "./compare";
import { compareDocuments, isPathId } from "./lib/compare";
import { Headless } from "./lib/headless";

type Doc = { root: Node; window: Record<string, unknown> };
type Node = { id: string; kind: string; children: Node[]; style: Record<string, unknown>; text?: string; aria?: Record<string, unknown>; [key: string]: unknown };

function golden(): Doc {
  const view = () => (
    <Window title="compare" width={400} height={300}>
      <Column gap={4}>
        <Text style={{ fontSize: 13.3, lineHeight: 1.15 }}>first</Text>
        <Button id="save" aria-controls="panel">Save</Button>
        <Input placeholder="name" />
        <Column id="panel"><Text>a</Text><Text>b</Text></Column>
      </Column>
    </Window>
  );
  const doc = structuredClone(new Headless(view).document) as Doc;
  // A relation naming a node by its path id, as labels and generated controls write them.
  doc.root.children[0]!.children[0]!.aria = { describedBy: [doc.root.children[0]!.children[3]!.children[1]!.id] };
  return doc;
}

const nodes = (node: Node): Node[] => [node, ...node.children.flatMap(nodes)];
const at = (doc: Doc, ...path: number[]) => path.reduce((node, index) => node.children[index]!, doc.root);

/** The golden as a Rust runtime might write it: other ids, f32 numbers, defaults spelled out. */
function asRustWritesIt(doc: Doc): Doc {
  const copy = structuredClone(doc);
  const renamed = new Map<string, string>();
  for (const node of nodes(copy.root)) if (isPathId(node.id)) renamed.set(node.id, `n${renamed.size + 17}`);
  const rename = (value: unknown): unknown => {
    if (typeof value === "string") return renamed.get(value) ?? value;
    if (typeof value === "number") return Math.fround(value);
    if (Array.isArray(value)) return value.map(rename);
    if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, rename(v)]));
    return value;
  };
  const out = rename(copy) as Doc;
  for (const node of nodes(out.root)) {
    Object.assign(node, { disabled: node.disabled ?? false, focusable: node.focusable ?? true, wordDiff: true, scrollSpeed: 1, labelledBy: [], pointerHandlers: 0, rich: null });
    node.style ??= {};
    if (node.kind === "input") node.inputType = "text";
    if (node.text === undefined) node.text = "";
  }
  return out;
}

describe("documents that mean the same", () => {
  test("a document equals itself", () => {
    const doc = golden();
    expect(compareDocuments(doc, structuredClone(doc))).toBeUndefined();
  });
  test("other path ids, f32 numbers and written defaults pass", () => {
    const doc = golden();
    const rust = asRustWritesIt(doc);
    expect(at(rust, 0, 0).id).not.toBe(at(doc, 0, 0).id);
    expect(compareDocuments(doc, rust)).toBeUndefined();
  });
  test("a hex colour in a style is its RGBA value however it is written, in gradients and shadows too", () => {
    const doc = golden();
    Object.assign(at(doc, 0, 0).style, { background: "#ff0000ff", boxShadow: "0 1px 2px #000000ff", hover: { background: "linear-gradient(90deg, #FFFFFF 0%, #00ff0080 100%)" } });
    const rust = asRustWritesIt(doc);
    Object.assign(at(rust, 0, 0).style, { background: "#F00", boxShadow: "0 1px 2px #000", hover: { background: "linear-gradient(90deg, #fff 0%, #00FF0080 100%)" } });
    expect(compareDocuments(doc, rust)).toBeUndefined();
  });
});

describe("each kind of difference is caught", () => {
  const cases: [string, (rust: Doc) => void, RegExp, RegExp][] = [
    ["text", rust => { at(rust, 0, 0).text = "frist"; }, /strings differ/, /children\[0\]\(text#n\d+\)|children\[0\]\(text#root/],
    ["number past f32 rounding", rust => { at(rust, 0, 0).style.fontSize = 13.31; }, /numbers differ/, /\.style\.fontSize$/],
    // Not the relation naming it: the node is what is missing.
    ["a node missing", rust => { at(rust, 0, 3).children.pop(); }, /2 items in TypeScript, 1 in Rust/, /children\[1\]$/],
    ["a key only Rust writes", rust => { at(rust, 0, 1).draggable = true; }, /only in Rust/, /button#save\)\.draggable$/],
    ["a key only TypeScript writes", rust => { delete at(rust, 0, 2).placeholder; }, /only in TypeScript/, /\.placeholder$/],
    ["a default-valued key that is not the default", rust => { at(rust, 0, 3).focusable = false; }, /only in Rust/, /column#panel\)\.focusable$/],
    ["an id the markup gives", rust => { at(rust, 0, 1).id = "Save"; }, /markup's id differs/, /\.id$/],
    ["a relation to an id the markup gives", rust => { at(rust, 0, 1).aria = { controls: ["pane"] }; }, /strings differ/, /\.aria\.controls\[0\]$/],
    ["a relation naming another node", rust => { at(rust, 0, 0).aria = { describedBy: [at(rust, 0, 3, 0).id] }; }, /names another node/, /\.aria\.describedBy\[0\]$/],
    ["one Rust id for two TypeScript ids", rust => { at(rust, 0, 3, 1).id = at(rust, 0, 3, 0).id; }, /stands for TypeScript .* elsewhere/, /\.id$/],
    ["a value of another type", rust => { at(rust, 0, 0).style.lineHeight = "1.15"; }, /a number in TypeScript, a string in Rust/, /\.style\.lineHeight$/],
    ["the window", rust => { rust.window.title = "Compare"; }, /strings differ/, /^\.window\.title$/],
  ];
  for (const [name, change, why, path] of cases) {
    test(name, () => {
      const doc = golden();
      const rust = asRustWritesIt(doc);
      change(rust);
      const difference = compareDocuments(doc, rust);
      expect(difference).toBeDefined();
      expect(difference!.why).toMatch(why);
      expect(difference!.path).toMatch(path);
    });
  }
  test("a hex colour with another alpha", () => {
    const doc = golden();
    at(doc, 0, 0).style.background = "#ff0000";
    const rust = asRustWritesIt(doc);
    at(rust, 0, 0).style.background = "#ff000080";
    const difference = compareDocuments(doc, rust);
    expect(difference?.why).toMatch(/strings differ/);
    expect(difference?.path).toMatch(/\.style\.background$/);
  });
  test("hex colours outside a style are compared as written", () => {
    const doc = golden();
    at(doc, 0, 0).text = "#fff";
    const rust = asRustWritesIt(doc);
    at(rust, 0, 0).text = "#ffffff";
    expect(compareDocuments(doc, rust)?.why).toMatch(/strings differ/);
  });
});

describe("runs", () => {
  test("missing scenarios, failed renders and missing steps are reported", () => {
    const doc = golden();
    const report = compareRuns(
      [{ name: "a", documents: [doc] }, { name: "b", documents: [doc] }, { name: "c", documents: [doc, doc] }, { name: "d", documents: [doc] }],
      [{ name: "b", error: "no such component: Calendar" }, { name: "c", documents: [asRustWritesIt(doc)] }, { name: "d", documents: [asRustWritesIt(doc)] }, { name: "e", documents: [] }],
    );
    expect(report.failures).toEqual([
      "a: not rendered by Rust",
      "b: Rust failed: no such component: Calendar",
      "c#1: Rust gave 1 documents, TypeScript 2",
      "e: rendered by Rust, not in the golden",
    ]);
  });
  test("a sweep reports the first difference of each instance", () => {
    const sweep = () => structuredClone(new Headless(() => (
      <Window title="sweep" width={400} height={300}>
        <Text id="sweep-target">sweep target</Text>
        <Text>one</Text>
        <Column gap={2}><Text>two</Text><Text>2b</Text></Column>
        <Text>three</Text>
      </Window>
    )).document) as Doc;
    const doc = sweep();
    const rust = asRustWritesIt(doc);
    at(rust, 1).text = "uno";
    at(rust, 3).text = "tres";
    at(rust, 3).style.fontSize = 99;
    const report = compareRuns([{ name: "X/sweep", instances: ["a", "b", "c"], documents: [doc] }], [{ name: "X/sweep", documents: [rust] }]);
    expect(report.failures.map(failure => failure.split(": ")[0])).toEqual(["X/sweep[a]#0", "X/sweep[c]#0"]);
    expect(report.failures[1]).toMatch(/children\[3\].*\.style\.fontSize: numbers differ/);
    // An id conflict inside one instance is that instance's: the next ones are still paired.
    const clash = asRustWritesIt(doc);
    at(clash, 2, 1).id = at(clash, 2, 0).id;
    at(clash, 3).text = "tres";
    const clashed = compareRuns([{ name: "X/sweep", instances: ["a", "b", "c"], documents: [doc] }], [{ name: "X/sweep", documents: [clash] }]);
    expect(clashed.failures.map(failure => failure.split("\n")[0]!.replace(/^(\S+): .*: (\w[^:]*)$/, "$1: $2"))).toEqual([`X/sweep[b]#0: Rust id ${at(clash, 2, 0).id} stands for TypeScript root/2/0 elsewhere but root/2/1 here`, "X/sweep[c]#0: strings differ"]);
    // An instance that renders nothing: no node per instance, so the document's first difference.
    const fallback = compareRuns([{ name: "X/sweep", instances: ["a", "b", "c", "d"], documents: [doc] }], [{ name: "X/sweep", documents: [rust] }]);
    expect(fallback.failures.map(failure => failure.split(": ")[0])).toEqual(["X/sweep#0"]);
  });
  test("a matrix instance of an exempt label passes with its one allowed difference, and fails with any other", () => {
    const sweep = () => structuredClone(new Headless(() => (
      <Window title="matrix" width={400} height={300}>
        <Text id="sweep-target">sweep target</Text>
        <Text>writingMode</Text>
        <Text>inline</Text>
        <Text>odd</Text>
        <Text>plain</Text>
      </Window>
    )).document) as Doc;
    const labels = ["style.writingMode", "style.inline", "class odd:bg-red-500", "style.opacity"];
    const run = (ts: Doc, rust: Doc) => compareRuns([{ name: "X/matrix:style", instances: labels, documents: [ts] }], [{ name: "X/matrix:style", documents: [rust] }]);
    const doc = sweep();
    // Each node's own style: the document shares one object among equal styles.
    const set = (d: Doc, index: number, style: Record<string, unknown>) => { at(d, index).style = { ...at(d, index).style, ...style }; };
    set(doc, 1, { writingMode: "vertical-lr" });
    set(doc, 2, { inline: true });
    set(doc, 4, { opacity: 0.5 });
    const rust = asRustWritesIt(sweep());
    set(rust, 2, { alignSelf: "start" });
    set(rust, 3, { background: "#FB2C36" });
    set(rust, 4, { opacity: 0.5 });
    const allowed = run(doc, rust);
    expect(allowed.failures).toEqual([]);
    expect(allowed.exempted).toEqual(["X/matrix:style[style.writingMode]", "X/matrix:style[style.inline]", "X/matrix:style[class odd:bg-red-500]"]);
    // Another difference in an exempt instance fails, and so does the allowed one in another label's.
    const other = structuredClone(rust);
    set(other, 1, { fontSize: 99 });
    set(other, 2, { alignSelf: "center" });
    set(other, 3, { background: "#00ff00" });
    set(other, 4, { opacity: undefined, background: "#fb2c36" });
    const failed = run(doc, other);
    expect(failed.failures.map(failure => failure.split("\n")[0]!.replace(/^(.+?#0): .*\.style\.(\w+): .*$/, "$1 $2"))).toEqual([
      "X/matrix:style[style.writingMode]#0 fontSize", "X/matrix:style[style.inline]#0 alignSelf", "X/matrix:style[class odd:bg-red-500]#0 background", "X/matrix:style[style.opacity]#0 opacity",
    ]);
    expect(failed.exempted).toEqual([]);
  });
  test("an event scenario reports a node TSX keeps that Rust builds again, and the focused one apart", () => {
    const ts = golden(), rust = asRustWritesIt(ts);
    const input = at(ts, 0, 2).id, button = at(ts, 0, 1).id;
    const fire = (target: string, handler: string, ...args: unknown[]) => ({ fire: { target, position: [0, 0], handler, args } });
    const steps = [fire(input, "onFocus"), fire(input, "onChange", "a"), fire(button, "onClick")];
    const run = (documents: Doc[]) => compareRuns([{ name: "X/events:controlled", events: true, steps, documents: [ts, ts, ts, ts] }], [{ name: "X/events:controlled", documents }]).failures;
    expect(run([rust, rust, rust, rust])).toEqual([]);
    // The focused input built again after typing: focus lost (and not also a node lost).
    const typed = structuredClone(rust);
    at(typed, 0, 2).id = "n99";
    expect(run([rust, rust, typed, typed]).map(failure => failure.split(": ").slice(0, 3).join(": "))).toEqual([`X/events:controlled#2 (after step 2: onChange("a") at ${input}): focus lost`]);
    // A text built again after the press: a node lost, named with its kind and both Rust ids.
    const pressed = structuredClone(rust);
    at(pressed, 0, 0).id = "n98";
    const lost = run([rust, rust, rust, pressed]);
    expect(lost).toHaveLength(1);
    expect(lost[0]).toContain(`X/events:controlled#3 (after step 3: onClick() at ${button}): node lost: 1 node TSX keeps is new in Rust: `);
    expect(lost[0]).toContain(`${at(ts, 0, 0).id} (text) ${at(rust, 0, 0).id} -> n98`);
    // A node whose kind changes makes TSX send its whole tree again (reconciler/diff.ts KIND_CHANGED):
    // TSX keeps no node at that step, so neither another node new in Rust nor Rust's whole tree fails.
    const reshaped = structuredClone(ts);
    at(reshaped, 0, 0).kind = "view";
    const rustReshaped = asRustWritesIt(reshaped);
    at(rustReshaped, 0, 0).id = "n97";
    at(rustReshaped, 0, 2).id = "n96";
    const unchurned = { recreated: [], replaced: false };
    expect(compareRuns([{ name: "X/events:controlled", events: true, steps, documents: [ts, ts, ts, reshaped] }], [{ name: "X/events:controlled", documents: [rust, rust, rust, rustReshaped], churn: [unchurned, unchurned, { recreated: [], replaced: true }] }]).failures).toEqual([]);
    // Native's commands (`churn`): the focused input removed and created again with its id is a
    // focus lost, the text so a node lost, a whole new tree a root replaced.
    const churned = (churn: { recreated: string[]; replaced: boolean }[]) => compareRuns([{ name: "X/events:controlled", events: true, steps, documents: [ts, ts, ts, ts] }], [{ name: "X/events:controlled", documents: [rust, rust, rust, rust], churn }]).failures;
    const still = { recreated: [], replaced: false };
    expect(churned([still, still, still])).toEqual([]);
    expect(churned([still, { recreated: [at(rust, 0, 2).id], replaced: false }, still])).toEqual([`X/events:controlled#2 (after step 2: onChange("a") at ${input}): focus lost: TSX keeps the focused node ${input} (input); Rust's ${at(rust, 0, 2).id} was removed and created again`]);
    expect(churned([still, still, { recreated: [at(rust, 0, 0).id], replaced: true }])).toEqual([
      `X/events:controlled#3 (after step 3: onClick() at ${button}): node lost: 1 node TSX keeps is removed and created again by Rust with the same id: ${at(ts, 0, 0).id} (text) ${at(rust, 0, 0).id}`,
      `X/events:controlled#3 (after step 3: onClick() at ${button}): root replaced: Rust sent native a whole new tree (Command::Update) where TSX keeps its root ${ts.root.id}`,
    ]);
    // A node of the markup's own id (the same on both sides) removed and created again.
    expect(churned([still, still, { recreated: [button], replaced: false }])).toEqual([`X/events:controlled#3 (after step 3: onClick() at ${button}): node lost: 1 node TSX keeps is removed and created again by Rust with the same id: ${button} (${at(ts, 0, 1).kind}) ${button}`]);
    // A TSX that does not replay itself the same way is not compared.
    const unstable = compareRuns([{ name: "X/events:controlled", events: true, steps, documents: [ts], unstable: "document 0 differs" }], [{ name: "X/events:controlled", documents: [rust] }]);
    expect([unstable.failures, unstable.unstable]).toEqual([[], ["X/events:controlled: document 0 differs"]]);
  });
  test("a Window instance of a variant passes with the variant's window background, and fails with another", () => {
    const run = (name: string, rust: Doc) => compareRuns([{ name, documents: [golden()] }], [{ name, documents: [rust] }]);
    const variant = asRustWritesIt(golden());
    variant.window.background = "#123456";
    const allowed = run("Window/matrix:style.landscape", variant);
    expect(allowed.failures).toEqual([]);
    expect(allowed.exempted).toEqual(["Window/matrix:style.landscape"]);
    // Another background, another label's instance, or another difference besides it fails.
    const other = asRustWritesIt(golden());
    other.window.background = "#00ff00";
    expect(run("Window/matrix:style.landscape", other).failures).toHaveLength(1);
    expect(run("Window/matrix:style.opacity", variant).failures).toHaveLength(1);
    const more = structuredClone(variant);
    more.window.title = "other";
    expect(run("Window/matrix:class pointer-fine:bg-red-500", more).failures).toHaveLength(1);
  });
  test("an AppMenuBar menu surface passes with only TSX's menu shadow, in any scenario, and fails with any other difference", () => {
    const shadow = { x: 0, y: 6, blur: 18, color: "#0000002e" };
    const docs = (id: string, kind = "column") => {
      const ts = golden();
      Object.assign(at(ts, 0, 3), { id, kind });
      const rust = asRustWritesIt(ts);
      at(ts, 0, 3).style = { ...at(ts, 0, 3).style, shadow };
      return { ts, rust };
    };
    const run = (ts: Doc, rust: Doc, name = "AppMenuBar/events:uncontrolled") => compareRuns([{ name, documents: [ts] }], [{ name, documents: [rust] }]);
    for (const id of ["menubar-popup-0", "root/c-submenu-1-2"]) {
      const { ts, rust } = docs(id);
      expect(run(ts, rust).failures).toEqual([]);
      expect(run(ts, rust).exempted).toEqual(["AppMenuBar/events:uncontrolled (menu surface shadow)"]);
      expect(run(ts, rust, "Fixture/scenario").failures).toEqual([]);
    }
    // Another shadow, Rust's own shadow, another node or kind, or another difference besides it fails.
    const other = docs("menubar-popup-0");
    at(other.ts, 0, 3).style.shadow = { ...shadow, blur: 12 };
    expect(run(other.ts, other.rust).failures).toHaveLength(1);
    const both = docs("menubar-popup-0");
    at(both.rust, 0, 3).style = { ...at(both.rust, 0, 3).style, shadow: { ...shadow, blur: 12 } };
    expect(run(both.ts, both.rust).failures).toHaveLength(1);
    expect(run(docs("menubar-content-0").ts, docs("menubar-content-0").rust).failures).toHaveLength(1);
    expect(run(docs("menubar-popup-0", "view").ts, docs("menubar-popup-0", "view").rust).failures).toHaveLength(1);
    const more = docs("menubar-popup-0");
    at(more.ts, 0, 3).style.opacity = 0.5;
    expect(run(more.ts, more.rust).failures).toHaveLength(1);
  });
  test("canvas/paint and canvas/paint2 pass with only Rust's gradient textPaint op, and fail with any other difference", () => {
    type Op = { op: string; paint: { alpha: number; coords: number[]; kind: string; stops: [number, string][] } };
    const linear: Op = { op: "textPaint", paint: { alpha: 1, coords: [0, 0, 64, 0], kind: "linear", stops: [[0, "#00ff0080"], [1, "#ffffffff"]] } };
    const radial: Op = { op: "textPaint", paint: { alpha: 1, coords: [10, 10, 1, 12, 12, 8], kind: "radial", stops: [[0, "#ff0000ff"], [1, "#0000ffff"]] } };
    const opsOf = (doc: Doc) => (at(doc, 0, 3).canvas as { ops: Record<string, unknown>[] }).ops;
    const docs = (id: string, index: number, op: Op) => {
      const ts = golden();
      const ops = Array.from({ length: 16 }, (_, x) => ({ op: "fillRect", x, y: 0, width: 1, height: 1 }));
      Object.assign(at(ts, 0, 3), { id, kind: "canvas", canvas: { width: 128, height: 32, clears: [], opaque: false, images: [], ops } });
      const rust = asRustWritesIt(ts);
      opsOf(rust).splice(index, 0, structuredClone(op));
      return { ts, rust };
    };
    const run = ({ ts, rust }: { ts: Doc; rust: Doc }, name: string) => compareRuns([{ name, documents: [ts] }], [{ name, documents: [rust] }]);
    const cases: [string, string, number, Op][] = [["canvas/paint", "paint", 12, linear], ["canvas/paint2", "paint2", 7, radial]];
    for (const [name, id, index, op] of cases) {
      expect(run(docs(id, index, op), name).failures).toEqual([]);
      expect(run(docs(id, index, op), name).exempted).toEqual([`${name} (gradient text paint)`]);
      // Another colour, op or index, another canvas or scenario, or another difference besides it fails.
      const colour: Op = { ...op, paint: { ...op.paint, stops: [op.paint.stops[0]!, [1, "#fffffffe"]] } };
      expect(run(docs(id, index, colour), name).failures).toHaveLength(1);
      expect(run(docs(id, index, op === linear ? radial : linear), name).failures).toHaveLength(1);
      expect(run(docs(id, index + 1, op), name).failures).toHaveLength(1);
      expect(run(docs("chart", index, op), name).failures).toHaveLength(1);
      expect(run(docs(id, index, op), "canvas/other").failures).toHaveLength(1);
      const more = docs(id, index, op);
      opsOf(more.rust)[0]!.width = 2;
      expect(run(more, name).failures).toHaveLength(1);
    }
  });
  test("rows/ul li passes with its rows kept by key at the steps its exemption names, and fails with any other difference", () => {
    // rows/ul li's shape (lib/rows.ts): the list in a column; each `<li>` a row of its marker and a
    // view of its cells: an input, the Counter (a button) and the checkbox (a pressable).
    const SUFFIXES = ["", "/0", "/1", "/1/c", "/1/c/0", "/1/c/1", "/1/c/2"];
    const li = (id: (suffix: string) => string, item: number, count: number, ticked: boolean): Node => ({
      id: id(""), kind: "row", style: {}, children: [
        { id: id("/0"), kind: "view", style: {}, children: [] },
        { id: id("/1"), kind: "view", style: {}, children: [{ id: id("/1/c"), kind: "row", style: {}, children: [
          { id: id("/1/c/0"), kind: "input", style: {}, children: [], value: `todo ${item}` },
          { id: id("/1/c/1"), kind: "button", style: {}, children: [], text: `count ${count}` },
          { id: id("/1/c/2"), kind: "pressable", style: { background: ticked ? "#18181b" : "#ffffff" }, children: [], control: { role: "checkbox", checked: ticked } },
        ] }] },
      ],
    });
    type Row = [item: number, count: number, ticked: boolean];
    // TSX's ids are a row's place's, Rust's its item's (`ids`: whose item's ids each place has, if not its own).
    const doc = (rows: Row[], rust: boolean, ids?: number[]): Doc => ({ window: {}, root: { id: rust ? "0.1" : "root", kind: "view", style: {}, children: [{ id: rust ? "1.1" : "root/c", kind: "column", style: {}, children: [{ id: rust ? "2.1" : "root/c/0", kind: "view", style: {}, children: rows.map(([item, count, ticked], place) => {
      const own = ids?.[place] ?? item;
      return li(rust ? suffix => `${own * 10 + SUFFIXES.indexOf(suffix)}.1` : suffix => `root/c/0/${place}${suffix}`, item, count, ticked);
    }) }] }] } });
    const start: Row[] = [[1, 0, false], [2, 1, true], [3, 0, false]], reversed: Row[] = [[3, 0, false], [2, 1, true], [1, 0, false]];
    // Step 10 deletes the first item: TSX keeps the counts and ticks at their places, Rust with their items.
    const tsDocs = [...Array(8).fill(start), reversed, reversed, ...Array(3).fill([[2, 0, false], [1, 1, true]])].map((rows: Row[]) => doc(rows, false));
    const rustRows = [...Array(8).fill(start), reversed, reversed, ...Array(3).fill([[2, 1, true], [1, 0, false]])] as Row[][];
    const steps = [{ fire: { target: "root/c/0/1/1/c/0", position: [0, 0], handler: "onFocus", args: [] } }, ...Array.from({ length: 11 }, () => ({ advance: 0 }))];
    const run = (documents: Doc[], name = "rows/ul li") => compareRuns([{ name, events: true, steps, documents: tsDocs }], [{ name, documents }]);
    const rust = rustRows.map(rows => doc(rows, true));
    expect(run(rust).failures).toEqual([]);
    expect(run(rust).exempted).toEqual(["rows/ul li (step exemption)"]);
    // Another scenario, another difference in a traded document, Rust keeping the state by place, or
    // a row moving at a step not named fails.
    expect(run(rust, "rows/For in a Column").failures).toHaveLength(2);
    const other = structuredClone(rust);
    at(other[11]!, 0, 0, 1, 1, 0, 0).value = "other";
    expect(run(other).failures).toHaveLength(1);
    const byPlace = rustRows.map((rows, i) => doc(i >= 10 ? [[2, 0, false], [1, 1, true]] : rows, true));
    expect(run(byPlace).failures).toHaveLength(1);
    const late = structuredClone(rust);
    late[9] = doc(reversed, true, [1, 2, 3]);
    expect(run(late).failures[0]).toContain("rows/ul li#9 (after step 9: 0 ms pass): node lost: ");
  });
  test("a scene3d is compared as native reads TSX's, and fails with any other difference", () => {
    const written = { code: "c", workgroups: 2, uniforms: { time: 1 }, bindings: { field: { texture: "field" } }, dataType: "f32" };
    const read = { code: "c", workgroups: [2, 1, 1], uniforms: { time: [1] }, bindings: { field: { texture: "field", access: "sampled" } } };
    const ts = golden();
    Object.assign(at(ts, 0, 3), { kind: "compute", scene3d: written });
    Object.assign(at(ts, 0, 3, 0), { kind: "buffer", scene3d: {} });
    const rust = asRustWritesIt(ts);
    at(rust, 0, 3).scene3d = structuredClone(read);
    delete at(rust, 0, 3, 0).scene3d;
    const tsScene3d = [{ "/root/children/0/children/3/scene3d": read, "/root/children/0/children/3/children/0/scene3d": null }];
    const run = (doc: Doc, readings = tsScene3d) => compareRuns([{ name: "scene/world", documents: [ts] }], [{ name: "scene/world", documents: [doc], tsScene3d: readings }]);
    expect(run(rust).failures).toEqual([]);
    // Another value than native's reading, or no reading (what TSX wrote, as written), fails.
    const altered = structuredClone(rust);
    (at(altered, 0, 3).scene3d as typeof read).uniforms.time = [2];
    const failed = run(altered).failures;
    expect(failed).toHaveLength(1);
    expect(failed[0]).toContain(".scene3d.uniforms.time");
    expect(run(rust, []).failures).toHaveLength(1);
  });
  test("a scenario only Rust renders fails, the Window gradient instances included", () => {
    const rust = asRustWritesIt(golden());
    const run = (name: string) => compareRuns([], [{ name, documents: [rust] }]);
    for (const name of ["from", "via", "to", "bg"].map(family => `Window/matrix:class ${family}-red-500`)) {
      expect(run(name).failures).toEqual([`${name}: rendered by Rust, not in the golden`]);
      expect(run(name).exempted).toEqual([]);
    }
    // Rendered by both, it is compared.
    const name = "Window/matrix:class from-red-500";
    const other = structuredClone(rust);
    at(other, 0, 0).text = "other";
    expect(compareRuns([{ name, documents: [golden()] }], [{ name, documents: [other] }]).failures).toHaveLength(1);
  });
});
