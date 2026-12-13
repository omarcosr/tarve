import { describe, expect, test } from "bun:test";
import { Window, Column, Text, Pressable, Input, View } from "./components";
import { compileTree, diffTreeMutations, invalidateMemos } from "./reconciler";
import { memo } from "./memo";

describe("memo", () => {
  test("a reused subtree with bare text children registers each id once", () => {
    const Label = memo(() => <Column id="label">{"plain"}{" text"}</Column>);
    const scope = {};
    const view = () => compileTree(<Window><Label /></Window>, false, "auto", [], scope);
    view();
    expect(() => view()).not.toThrow();
    expect(view().nodes.get("label/0")?.text).toBe("plain text");
  });
  test("a memoized subtree with breakpoint styles recompiles across breakpoints and keeps the root reporting size", () => {
    let renders = 0;
    const Panel = memo(() => { renders++; return <Column id="panel" style={{ padding: 4, md: { padding: 24 } }} />; });
    const scope = {};
    const view = (width: number) => compileTree(<Window><Panel /></Window>, false, "auto", [], scope, true, { width, height: 600 });
    const narrow = view(500);
    expect(narrow.nodes.get("panel")!.style.padding).toBe(4);
    expect(narrow.document.root.reportSize).toBe(true);
    // Same breakpoint: reused, and the root still reports resizes.
    const narrower = view(520);
    expect(renders).toBe(1);
    expect(narrower.document.root.reportSize).toBe(true);
    // Crossing md (768): recompiled with the wide style.
    const wide = view(900);
    expect(renders).toBe(2);
    expect(wide.nodes.get("panel")!.style.padding).toBe(24);
    expect(wide.document.root.reportSize).toBe(true);
  });
  test("reuses a subtree while its props are equal and recompiles it when they change", () => {
    let renders = 0;
    const clicks: string[] = [];
    const Row = memo(({ label }: { label: string }) => {
      renders++;
      return <Pressable id={`row-${label}`} onClick={() => clicks.push(label)}><Text id={`text-${label}`}>{label}</Text></Pressable>;
    });
    const scope = {};
    const view = (time: number, label: string) => (
      <Window title="memo">
        <Column id="list"><Row label={label} /></Column>
        <Text id="time">{String(time)}</Text>
      </Window>
    );
    const first = compileTree(view(0, "a"), false, "auto", [], scope);
    const second = compileTree(view(1, "a"), false, "auto", [], scope);
    expect(renders).toBe(1);
    expect(second.nodes.get("row-a")).toBe(first.nodes.get("row-a")!);
    // The reused subtree still registers its nodes and handlers in the new tree.
    expect(second.nodes.has("text-a")).toBe(true);
    second.handlers.get("row-a")!.onClick!();
    expect(clicks).toEqual(["a"]);
    // Only the text outside the memoized row changed.
    expect(diffTreeMutations(first, second)!.map(m => m.type === "patch" ? m.node.id : m.type)).toEqual(["time"]);
    const third = compileTree(view(1, "b"), false, "auto", [], scope);
    expect(renders).toBe(2);
    expect(third.nodes.has("row-b") && !third.nodes.has("row-a")).toBe(true);
  });

  test("keeps nested memoized components cached when their parent is reused", () => {
    let inner = 0;
    const Inner = memo(({ n }: { n: number }) => { inner++; return <Text id={`inner-${n}`}>{String(n)}</Text>; });
    const Outer = memo(({ n }: { n: number }) => <Column id="outer"><Inner n={n} /></Column>);
    const scope = {};
    const view = (n: number, t: number) => <Window title="nested"><Outer n={n} /><Text id="t">{String(t)}</Text></Window>;
    compileTree(view(1, 0), false, "auto", [], scope);
    compileTree(view(1, 1), false, "auto", [], scope);
    compileTree(view(1, 2), false, "auto", [], scope);
    expect(inner).toBe(1);
  });

  test("a subtree tied to a label elsewhere is recompiled every time", () => {
    let renders = 0;
    const Field = memo(({ value }: { value: string }) => { renders++; return <Input id="field" value={value} />; });
    const scope = {};
    const view = () => <Window title="labels"><label htmlFor="field">Name</label><Field value="x" /></Window>;
    const first = compileTree(view(), false, "auto", [], scope);
    const second = compileTree(view(), false, "auto", [], scope);
    expect(renders).toBe(2);
    expect(second.nodes.get("field")!.labelledBy).toEqual(first.nodes.get("field")!.labelledBy);
  });

  test("a subtree holding an unlabelled checkbox is reused; once a label names it, the label toggles it and it compiles again", () => {
    let renders = 0;
    const changes: boolean[] = [];
    const Agree = memo(() => { renders++; return <div><input id="agree" type="checkbox" onCheckedChange={next => changes.push(next)} /></div>; });
    const scope = {};
    const view = (labelled: boolean, tick: number) => compileTree(<Window title="labels">
      {labelled ? <label id="agree-label" htmlFor="agree">Agree</label> : null}
      <Agree />
      <Text id="tick">{String(tick)}</Text>
    </Window>, false, "auto", [], scope);
    view(false, 0);
    view(false, 1);
    expect(renders).toBe(1);
    // The label appears while the subtree is reused: its click toggles the checkbox all the same.
    let tree = view(true, 2);
    expect(renders).toBe(1);
    tree.handlers.get("agree-label")!.onClick!();
    expect(changes).toEqual([true]);
    tree = view(true, 3);
    expect(renders).toBe(2);
    expect(tree.nodes.get("agree")!.labelledBy).toEqual(["agree-label"]);
  });

  test("duplicate ids are still reported for a reused subtree", () => {
    const Same = memo(() => <Text id="dup">x</Text>);
    const scope = {};
    compileTree(<Window title="d"><Same /></Window>, false, "auto", [], scope);
    expect(() => compileTree(<Window title="d"><Same /><Text id="dup">y</Text></Window>, false, "auto", [], scope)).toThrow("Duplicate node id: dup");
  });

  test("a subtree whose inline run repeats a reused memo's node id is reused as it compiled", () => {
    const Inner = memo(() => <View id="s" />);
    const Outer = memo(({ link }: { link: boolean }) => <Column id="o"><Inner /><Text id="t">a{link ? <span id="s" onClick={() => {}}>b</span> : null}</Text></Column>);
    const scope = {};
    const view = (link: boolean) => compileTree(<Window title="d"><Outer link={link} /></Window>, false, "auto", [], scope);
    view(false);
    const compiled = view(true);
    for (let render = 0; render < 2; render++) {
      const reused = view(true);
      expect(reused.document).toEqual(compiled.document);
      expect([...reused.handlers.keys()]).toEqual([...compiled.handlers.keys()]);
    }
  });

  test("a handler inside a memoized subtree recompiles it on the next render", () => {
    let count = 0;
    let renders = 0;
    const Counter = memo(() => { renders++; return <Pressable id="inc" onClick={() => { count++; }}><Text id="count">{String(count)}</Text></Pressable>; });
    const scope = {};
    const view = () => <Window title="c"><Column id="outer"><Counter /></Column></Window>;
    compileTree(view(), false, "auto", [], scope);
    compileTree(view(), false, "auto", [], scope);
    expect(renders).toBe(1);
    count++;
    invalidateMemos(scope, "inc");
    const tree = compileTree(view(), false, "auto", [], scope);
    expect(renders).toBe(2);
    expect(tree.nodes.get("count")!.text).toBe("1");
  });

  test("without a render scope a memo component is a plain component", () => {
    let renders = 0;
    const Plain = memo(() => { renders++; return <Text id="p">x</Text>; });
    compileTree(<Window title="p"><Plain /></Window>);
    compileTree(<Window title="p"><Plain /></Window>);
    expect(renders).toBe(2);
  });
});
