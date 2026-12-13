import { describe, expect, test } from "bun:test";
import type { NativeBridge } from "./bridge";
import { Link, Text, Window } from "./components";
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

describe("Link signal text", () => {
  test("a signal in a link's text, plain or in a Text, renders and renames the link without a render", async () => {
    const bridge = new InspectBridge();
    const count = signal(1);
    let renders = 0;
    const renderer = await createTestRenderer(() => {
      renders++;
      return <Window>
        <Link id="plain" href="https://example.com">Open {count}</Link>
        <Link id="nested" href="https://example.com"><Text id="label">{count}</Text></Link>
      </Window>;
    }, { bridge });
    try {
      const root = bridge.document!.root;
      expect(byId(root, "plain")?.control).toEqual({ role: "link", label: "Open 1" });
      expect(byId(root, "nested")?.control).toEqual({ role: "link", label: "1" });
      // The plain text is the link's single child: anonymous text `<id>/c`.
      expect(byId(root, "plain/c")).toMatchObject({ kind: "text", text: "Open 1" });
      expect(byId(root, "label")?.text).toBe("1");
      bridge.commands.length = 0;
      count.value = 2;
      await new Promise(resolve => setTimeout(resolve, 0));
      expect(renders).toBe(1);
      expect(bridge.commands.find(command => command.type === "setNodes")).toEqual({ type: "setNodes", nodes: [{ id: "plain/c", text: "Open 2" }, { id: "label", text: "2" }] });
      expect((await renderer.getByRole("link", { name: "Open 2" }).node()).id).toBe("plain");
      expect((await renderer.getByRole("link", { name: "2" }).node()).id).toBe("nested");
      expect(await renderer.getByRole("link", { name: /1/ }).count()).toBe(0);
    } finally {
      renderer.close();
    }
  });

  test("the caller's label wins over the signal's", () => {
    const tree = compileTree(<Window><Link id="l" href="https://example.com" label="Docs">{signal(1)}</Link></Window>);
    expect(tree.nodes.get("l")?.control?.label).toBe("Docs");
  });
});
