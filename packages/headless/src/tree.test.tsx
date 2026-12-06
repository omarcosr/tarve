import { describe, expect, test } from "bun:test";
import { SceneTreeMirror, type SceneNode } from "./tree";

describe("SceneTreeMirror", () => {
  test("setNodes sets texts and style values over the nodes' own", () => {
    const mirror = new SceneTreeMirror();
    mirror.reset({ id: "root", kind: "window", style: {}, children: [
      { id: "a", kind: "text", style: { flex: 1, foreground: "#000" }, children: [], text: "Count: 0" },
    ] } as SceneNode);
    const before = mirror.version;
    mirror.apply({ type: "setNodes", nodes: [{ id: "a", text: "Count: 1" }, { id: "a", style: { foreground: "#f00" } }, { id: "gone", text: "x" }] } as never);
    const node = mirror.root()!.children[0]!;
    expect(node.text).toBe("Count: 1");
    expect(node.style).toEqual({ flex: 1, foreground: "#f00" });
    expect(mirror.version).toBe(before + 1);
  });

  test("a remove takes the whole subtree but the nodes a children list of the batch moves", () => {
    const mirror = new SceneTreeMirror();
    mirror.reset({ id: "root", kind: "window", style: {}, children: [
      { id: "left", kind: "column", style: {}, children: [
        { id: "box", kind: "column", style: {}, children: [
          { id: "field", kind: "input", style: {}, children: [] },
          { id: "moved", kind: "text", style: {}, children: [], text: "I" },
        ] },
      ] },
    ] } as unknown as SceneNode);
    mirror.apply({ type: "mutate", mutations: [
      { type: "create", node: { id: "right", kind: "column", style: {}, children: [] } },
      { type: "children", id: "root", children: ["right"] },
      { type: "children", id: "right", children: ["moved"] },
      { type: "remove", id: "left" },
    ] } as never);
    expect(mirror.root()!.children.map(node => [node.id, node.children.map(child => child.id)])).toEqual([["right", ["moved"]]]);
    // The removed field is gone: an edit reported for it changes nothing.
    const before = mirror.version;
    mirror.observe({ type: "change", id: "field", value: "typed" } as never);
    expect(mirror.version).toBe(before);
  });
});
