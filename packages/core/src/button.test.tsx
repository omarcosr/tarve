import { describe, expect, test } from "bun:test";
import type { NativeBridge } from "./bridge";
import { Button, Text, Window } from "./components";
import { jsx } from "./jsx-runtime";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument, Snapshot } from "./protocol";
import { compileTree } from "./reconciler";
import { signal } from "./signal";
import { createTestRenderer } from "./test-renderer";

/** Keeps the nodes as native would (the document, then patches and node sets) and answers `inspect` with them. */
class InspectBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  readonly nodes = new Map<string, NativeNode>();
  private emit?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.emit = onEvent;
    this.keep(document.root);
    onEvent({ type: "ready" });
  }
  private keep(node: NativeNode): void {
    this.nodes.set(node.id, { ...node });
    node.children.forEach(child => this.keep(child));
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    const plain = JSON.parse(JSON.stringify(command)) as NativeCommand;
    if (plain.type === "patch") plain.nodes.forEach(node => this.keep(node));
    else if (plain.type === "setNodes") {
      for (const set of plain.nodes) if (set.text !== undefined) this.nodes.get(set.id)!.text = set.text;
    } else if (plain.type === "inspect") {
      const nodes = [...this.nodes.values()].map(node => ({ id: node.id, kind: node.kind, text: node.text ?? "", control: node.control, x: 0, y: 0, width: 1, height: 1, scroll: 0, scrollMax: 0 }));
      this.emit?.({ type: "inspect", requestId: plain.requestId, snapshot: { frames: 1, nodes } as unknown as Snapshot });
    }
  }
  join(): void {}
}

const byId = (node: NativeNode, id: string): NativeNode | undefined =>
  node.id === id ? node : node.children.map(child => byId(child, id)).find(Boolean);

describe("Button signal label", () => {
  test("a signal label, bare, in a Text or beside an element, renders and renames the button without a render", async () => {
    const bridge = new InspectBridge();
    const count = signal(1);
    let renders = 0;
    const renderer = await createTestRenderer(() => {
      renders++;
      return <Window>
        <Button id="bare">{count}</Button>
        <Button id="nested"><Text id="label">{count}</Text></Button>
        <Button id="mixed"><span>Clicks</span>{count}</Button>
      </Window>;
    }, { bridge });
    try {
      const root = bridge.document!.root;
      // A native button is named by its own text; a composed one by a label bound to the signal.
      expect(byId(root, "bare")).toMatchObject({ kind: "button", text: "1" });
      expect(byId(root, "bare")?.control?.label).toBeUndefined();
      expect(byId(root, "nested")?.control).toEqual({ role: "button", label: "1" });
      expect(byId(root, "label")?.text).toBe("1");
      expect(byId(root, "mixed")?.control).toEqual({ role: "button", label: "Clicks 1" });
      // The signal is the second item of the button's list: anonymous text `<id>/<index>`.
      expect(byId(root, "mixed/1")).toMatchObject({ kind: "text", text: "1" });
      bridge.commands.length = 0;
      count.value = 2;
      await new Promise(resolve => setTimeout(resolve, 0));
      expect(renders).toBe(1);
      expect(bridge.commands.find(command => command.type === "setNodes")).toEqual({ type: "setNodes", nodes: [
        { id: "bare", text: "2" }, { id: "label", text: "2" }, { id: "mixed/1", text: "2" },
      ] });
      expect((await renderer.getByRole("button", { name: "Clicks 2" }).node()).id).toBe("mixed");
      expect((await renderer.getByRole("button", { name: "2" }).all()).map(node => node.id)).toEqual(["bare", "nested"]);
      expect(await renderer.getByRole("button", { name: /1/ }).count()).toBe(0);
    } finally {
      renderer.close();
    }
  });

  test("the caller's control label wins over the signal's", () => {
    const tree = compileTree(<Window><Button id="b" control={{ role: "button", label: "Count" }}><Text>{signal(1)}</Text></Button></Window>);
    expect(tree.nodes.get("b")?.control?.label).toBe("Count");
  });
});

describe("Button composed content", () => {
  test("span and intrinsic text children inherit the button foreground", () => {
    const tree = compileTree(<Window><Button id="b">
      <span id="span-child">Save</span>
      {jsx("text", { id: "text-child", style: { fontSize: 20 }, children: "Now" })}
    </Button></Window>);
    const foreground = tree.nodes.get("span-child")?.style.foreground;
    expect(foreground).toBeString();
    expect(tree.nodes.get("text-child")?.style).toMatchObject({ fontSize: 20, fontWeight: 500, foreground });
  });

  test("an explicit child colour wins over the button foreground", () => {
    const tree = compileTree(<Window><Button id="b"><span id="s" style={{ color: "#ff0000" }}>Hi</span></Button></Window>);
    expect(tree.nodes.get("s")?.style.foreground).toBe("#ff0000");
  });

  test("bare strings nested in layout children become themed Text", () => {
    const tree = compileTree(<Window><Button id="b"><div id="row">Hi{3}</div></Button></Window>);
    const texts = tree.nodes.get("row")?.children ?? [];
    expect(texts.map(node => [node.kind, node.text])).toEqual([["text", "Hi"], ["text", "3"]]);
    expect(texts[0]?.style).toMatchObject({ fontSize: 14, fontWeight: 500 });
    expect(texts[0]?.style.foreground).toBeString();
  });

  test("labels take the button's own font size and weight", () => {
    const tree = compileTree(<Window><Button id="b" style={{ fontSize: 13, fontWeight: 700 }}><span id="l">Season 1</span></Button></Window>);
    expect(tree.nodes.get("l")!.style).toMatchObject({ fontSize: 13, fontWeight: 700 });
  });

  test("a nested element's own colour and font reach the text inside it", () => {
    const tree = compileTree(<Window><Button id="b">
      <div id="card">
        <h3 id="title" style={{ color: "#ffffff", fontSize: 17 }}>The Box</h3>
        <div id="sized" style={{ fontSize: 12 }}>Small</div>
      </div>
    </Button></Window>);
    const title = tree.nodes.get("title")!;
    expect(title.style).toMatchObject({ foreground: "#ffffff", fontSize: 17 });
    expect(title.runs).toBeUndefined();
    const small = tree.nodes.get("sized")?.children?.[0];
    expect(small?.style.fontSize).not.toBe(14);
    expect(small?.style.foreground).toBeString();
  });
});
