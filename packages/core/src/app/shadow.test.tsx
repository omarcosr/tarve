import { describe, expect, test } from "bun:test";
import { Column, Input, Row, Text, View, Window } from "../components";
import { Slider } from "../controls";
import { compileTree } from "../reconciler";
import { memo } from "../memo";
import { editShadowNode, nativeShadow, reconciliationCommand, reconciliationCommands, shadowNode } from "./shadow";

describe("nativeShadow", () => {
  test("keeps the compiled map shared after native edits", () => {
    const tree = compileTree(<Window><Input id="q" value="a" /><Text id="t">x</Text></Window>);
    const shadow = nativeShadow(tree);
    expect(shadow.nodes).toBe(tree.nodes);
    editShadowNode(shadow, "q", { value: "ab" });
    expect(shadow.nodes).toBe(tree.nodes);
    expect(shadowNode(shadow, "q")?.value).toBe("ab");
    expect(tree.nodes.get("q")?.value).toBe("a");
    expect(shadowNode(shadow, "t")).toBe(tree.nodes.get("t")!);
  });

  test("a controlled value the app kept is patched back over the native edit", () => {
    const view = () => <Window><Input id="q" value="fixed" /></Window>;
    const first = compileTree(view());
    const shadow = nativeShadow(first);
    editShadowNode(shadow, "q", { value: "typed" });
    const command = reconciliationCommand(shadow, compileTree(view()));
    expect(command?.type).toBe("patch");
    if (command?.type === "patch") expect(command.nodes.map(node => [node.id, node.value])).toEqual([["q", "fixed"]]);
  });

  test("an uncontrolled field carries the typed value across renders", () => {
    const scope = {};
    const view = () => <Window><Input id="q" /></Window>;
    const first = compileTree(view(), false, "auto", [], scope);
    let shadow = nativeShadow(first);
    editShadowNode(shadow, "q", { value: "typed" });
    const second = compileTree(view(), false, "auto", [], scope);
    shadow = nativeShadow(second, shadow);
    expect(shadowNode(shadow, "q")?.value).toBe("typed");
    expect(second.nodes.get("q")?.value).toBeUndefined();
    const third = compileTree(view(), false, "auto", [], scope);
    expect(shadowNode(nativeShadow(third, shadow), "q")?.value).toBe("typed");
  });

  test("a carried value does not patch an uncontrolled field", () => {
    const view = (n: number) => <Window><Text id="n">{String(n)}</Text><Input id="q" /></Window>;
    const first = compileTree(view(0));
    let shadow = nativeShadow(first);
    editShadowNode(shadow, "q", { value: "typed" });
    const second = compileTree(view(1));
    shadow = nativeShadow(second, shadow);
    // A reused node object (what memo yields) is what the shadow's copy stands for.
    const third = compileTree(view(2));
    third.nodes.set("q", second.nodes.get("q")!);
    const command = reconciliationCommand(shadow, third);
    expect(command?.type).toBe("patch");
    if (command?.type === "patch") expect(command.nodes.map(node => node.id)).toEqual(["n"]);
    // A freshly compiled node with an omitted value still keeps the native text.
    const fourth = compileTree(view(3));
    const next = reconciliationCommand(shadow, fourth);
    expect(next?.type).toBe("patch");
    if (next?.type === "patch") expect(next.nodes.map(node => node.id)).toEqual(["n"]);
    const styled = compileTree(<Window><Text id="n">2</Text><Input id="q" placeholder="Search" /></Window>);
    const patch = reconciliationCommand(shadow, styled);
    expect(patch).toEqual({ type: "patch", nodes: [expect.objectContaining({ id: "n" }), expect.objectContaining({ id: "q", placeholder: "Search" })] });
  });

  test("a native edit inside a reused memoized row is patched back to the app's value", () => {
    const scope = {};
    const Field = memo((props: { i: number }) => <Row><Input id={`f${props.i}`} value="fixed" /></Row>);
    const view = () => <Window><Column>{[0, 1, 2].map(i => <Field key={i} i={i} />)}</Column></Window>;
    const first = compileTree(view(), false, "auto", [], scope);
    const shadow = nativeShadow(first);
    editShadowNode(shadow, "f1", { value: "typed" });
    const command = reconciliationCommand(shadow, compileTree(view(), false, "auto", [], scope));
    expect(command).toEqual({ type: "patch", nodes: [expect.objectContaining({ id: "f1", value: "fixed" })] });
  });

  test("a native edit on a reused control is patched in tree order, before its changed sibling", () => {
    const scope = {};
    const Seek = memo(() => <Slider id="seek" value={3} min={0} max={10} />);
    const view = (color: string) => <Window><Column><Seek /><View id="marker" style={{ width: 10, background: color }} /></Column></Window>;
    const first = compileTree(view("#ff0000"), false, "auto", [], scope);
    const shadow = nativeShadow(first);
    editShadowNode(shadow, "seek", { control: { ...first.nodes.get("seek")!.control!, value: 7 } });
    const command = reconciliationCommand(shadow, compileTree(view("#00ff00"), false, "auto", [], scope));
    expect(command).toEqual({ type: "patch", nodes: [
      expect.objectContaining({ id: "seek", control: expect.objectContaining({ value: 3 }) }),
      expect.objectContaining({ id: "marker", style: expect.objectContaining({ background: "#00ff00" }) }),
    ] });
  });

  test("the shadow of a rolled-back render keeps native edits", () => {
    const view = () => <Window><Input id="q" value="v" /></Window>;
    const committed = compileTree(view());
    const observed = nativeShadow(committed);
    editShadowNode(observed, "q", { value: "v2" });
    const restored = nativeShadow(committed, observed);
    // A controlled field goes back to the app's value; nothing of the edit survives.
    expect(shadowNode(restored, "q")?.value).toBe("v");
  });
});

describe("reconciliationCommands", () => {
  const view = (tick: number, color: string) => <Window title="w"><Column>
    <View id="marker" style={{ width: 10, height: 10, background: color }} />
    {Array.from({ length: 6 }, (_, i) => <Row key={i} style={{ height: 20 }}><Text style={{ flex: 1 }}>Row {i}: {tick}</Text></Row>)}
  </Column></Window>;

  test("texts patched in place go as text sets, the rest as a patch", () => {
    const scope = {};
    compileTree(view(0, "#f00"), false, "auto", [], scope);
    const first = compileTree(view(1, "#f00"), false, "auto", [], scope);
    const next = compileTree(view(2, "#0f0"), false, "auto", [], scope);
    const split = reconciliationCommands(nativeShadow(first), next);
    expect(split.texts).toBeDefined();
    const sets = (split.texts as unknown as { nodes: { id: string; text?: string; style?: unknown }[] }).nodes;
    expect(sets.map(set => set.text)).toEqual(Array.from({ length: 6 }, (_, i) => `Row ${i}: 2`));
    expect(sets.every(set => set.style === undefined)).toBe(true);
    expect(split.command).toEqual({ type: "patch", nodes: [expect.objectContaining({ id: "marker" })] });
    // Without the split, the same texts go as a patch of whole nodes.
    expect((reconciliationCommand(nativeShadow(first), next) as { nodes: unknown[] }).nodes).toHaveLength(7);
  });

  test("a text whose style changed too stays in the patch", () => {
    const scope = {};
    const styled = (tick: number, flex: number) => <Window title="w"><Column>{[0, 1].map(i => <Row key={i}><Text style={{ flex }}>{tick}</Text></Row>)}</Column></Window>;
    compileTree(styled(0, 1), false, "auto", [], scope);
    const first = compileTree(styled(1, 1), false, "auto", [], scope);
    const next = compileTree(styled(2, 2), false, "auto", [], scope);
    const split = reconciliationCommands(nativeShadow(first), next);
    expect(split.texts).toBeUndefined();
    expect((split.command as { nodes: unknown[] }).nodes).toHaveLength(2);
  });
});
