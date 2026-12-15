import { describe, expect, test } from "bun:test";
import type { NativeBridge } from "./bridge";
import { Window } from "./components";
import { DataGrid, TreeView } from "./desktop-controls";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { compileTree } from "./reconciler";
import { createTestRenderer } from "./test-renderer";

/** Native as far as keys go: it sends a focused node's keys to its handlers and records the focus the app asks for. */
class KeyBridge implements NativeBridge {
  document?: SceneDocument;
  focused: string[] = [];
  private onEvent?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.onEvent = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    if (command.type === "focus") this.focused.push(command.id);
  }
  key(id: string, key: string): void {
    this.onEvent?.({ type: "key", id, key });
  }
  join(): void {}
}

describe("desktop controls", () => {
  test("TreeView flattens expanded nodes, validates ids and wires selection/expansion", () => {
    const expanded: string[][] = [];
    const selected: string[] = [];
    const tree = compileTree(<Window><TreeView id="tree" expandedIds={["src"]} selectedId="a" nodes={[
      { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts" }] },
      { id: "readme", label: "README" },
    ]} onExpandedChange={ids => expanded.push(ids)} onSelectedChange={id => selected.push(id)} /></Window>);
    expect(tree.nodes.has("tree-node-a")).toBe(true);
    expect(tree.nodes.get("tree-node-a")?.control?.selected).toBe(true);
    expect(tree.nodes.get("tree-node-src")?.control?.expanded).toBe(true);
    expect(tree.nodes.get("tree")?.control?.role).toBe("tree");
    expect(tree.nodes.get("tree-node-a")?.control?.group).toBe("tree");
    tree.handlers.get("tree-node-src-toggle")?.onClick?.();
    expect(expanded).toEqual([[]]);
    tree.handlers.get("tree-node-b")?.onClick?.();
    expect(selected).toEqual(["b"]);
    expect(() => compileTree(<Window><TreeView nodes={[{ id: "x", label: "x" }, { id: "x", label: "x2" }]} /></Window>)).toThrow(TypeError);
  });

  test("TreeView Left goes from a child to its parent and Right from an open node to its first child, with or without an id", async () => {
    let expanded = ["src", "lib"];
    const changes: string[][] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><TreeView expandedIds={expanded} nodes={[
      { id: "src", label: "src", children: [{ id: "lib", label: "lib", children: [{ id: "a", label: "a.ts" }] }, { id: "b", label: "b.ts" }] },
      { id: "readme", label: "README" },
    ]} onExpandedChange={ids => { changes.push(ids); expanded = ids; }} /></Window>, { bridge });
    try {
      const row = (label: string): string => {
        const find = (node: NativeNode): string | undefined => node.control?.role === "treeitem" && node.control.label === label
          ? node.id : node.children.map(find).find(Boolean);
        return find(bridge.document!.root)!;
      };
      const press = (label: string, key: string) => {
        bridge.key(row(label), key);
        renderer.app.flush();
      };
      press("a.ts", "ArrowLeft");
      press("b.ts", "ArrowLeft");
      press("src", "ArrowRight");
      expect(bridge.focused).toEqual([row("lib"), row("src"), row("lib")]);
      // A root has no parent; an open node closes first, keeping focus.
      press("README", "ArrowLeft");
      press("lib", "ArrowLeft");
      expect(bridge.focused).toHaveLength(3);
      expect(changes).toEqual([["src"]]);
    } finally {
      renderer.close();
    }

    const named = new KeyBridge();
    const withId = await createTestRenderer(() => <Window><TreeView id="tree" expandedIds={["src"]} nodes={[
      { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }] },
    ]} /></Window>, { bridge: named });
    try {
      named.key("tree-node-a", "ArrowLeft");
      withId.app.flush();
      expect(named.focused).toEqual(["tree-node-src"]);
    } finally {
      withId.close();
    }
  });

  test("DataGrid filters/sorts locally, virtualizes and keeps selection controlled", () => {
    const selections: (string | number)[][] = [];
    const sorts: unknown[] = [];
    const rows = [
      { id: 1, name: "Zulu", score: 2 },
      { id: 2, name: "Alpha", score: 3 },
      { id: 3, name: "Beta", score: 1 },
    ];
    const tree = compileTree(<Window><DataGrid id="grid" rows={rows} rowKey={row => row.id} height={158} rowHeight={40}
      filter="a" sort={{ column: "name", direction: "asc" }} selectionMode="multiple" selectedKeys={[3]}
      onSelectionChange={keys => selections.push(keys)} onSortChange={sort => sorts.push(sort)} columns={[
        { key: "name", header: "Name", sortable: true },
        { key: "score", header: "Score", sortable: true },
      ]} /></Window>);
    expect(tree.nodes.get("grid")?.control?.role).toBe("grid");
    expect(tree.nodes.get("grid")?.style.background).toBeDefined();
    expect(tree.nodes.get("grid-header")?.style.background).toBe("#00000000");
    expect(tree.nodes.has("grid-row-2")).toBe(true);
    expect(tree.nodes.has("grid-row-3")).toBe(true);
    expect(tree.nodes.get("grid-row-3")?.control?.role).toBe("option");
    expect(tree.nodes.get("grid-row-3")?.rovingGroup).toBe("grid");
    expect(tree.nodes.get("grid-row-3")?.control?.group).toBe("grid");
    expect(tree.nodes.get("grid-row-3")?.control?.selected).toBe(true);
    expect(tree.nodes.get("grid-sort-name")?.control?.sortDirection).toBe("ascending");
    expect(tree.nodes.get("grid-sort-name")?.style.focus).toMatchObject({ outlineWidth: 0, outlineStyle: "none" });
    expect(tree.nodes.get("grid-sort-name")?.style.focusVisible).toMatchObject({ outlineWidth: 0, outlineStyle: "none" });
    tree.handlers.get("grid-row-3")?.onClick?.();
    expect(selections).toEqual([[]]);
    tree.handlers.get("grid-sort-name")?.onClick?.();
    expect(sorts).toEqual([{ column: "name", direction: "desc" }]);
    expect(() => compileTree(<Window><DataGrid rows={rows} rowKey={row => row.id} sort={{ column: "score", direction: "asc" }} columns={[
      { key: "score", header: "Score" },
    ]} /></Window>)).toThrow(RangeError);
    const inert = compileTree(<Window><DataGrid id="inert-grid" rows={rows} rowKey={row => row.id} columns={[
      { key: "name", header: "Name" },
    ]} /></Window>);
    expect(inert.nodes.get("inert-grid-row-1")?.control).toEqual({ role: "row", label: "Row 1", group: "inert-grid" });
    expect(inert.nodes.get("inert-grid-row-1")?.rovingGroup).toBe("inert-grid");
  });

  test("DataGrid orders rows mutated in place as a sort of the rows in source order, for any comparator", () => {
    type Item = { id: number; score?: number };
    const comparators: [string, (a: Item, b: Item) => number][] = [
      ["difference", (a, b) => a.score! - b.score!],
      ["sign only", (a, b) => a.score! > b.score! ? 1 : -1],
      ["boolean", (a, b) => Number(a.score! > b.score!)],
    ];
    for (const [, compare] of comparators) {
      for (const direction of ["asc", "desc"] as const) {
        const rows: Item[] = [2, 1, 1].map((score, id) => ({ id, score }));
        const order = (offset: number) => {
          const tree = compileTree(<Window><DataGrid id="grid" rows={rows} rowKey={row => row.id} height={400} rowHeight={40}
            offset={offset} sort={{ column: "score", direction }} columns={[{ key: "score", header: "Score", sortable: true, compare }]} /></Window>);
          return [...tree.nodes.keys()].filter(id => /^grid-row-\d+$/.test(id)).map(id => Number(id.slice("grid-row-".length)));
        };
        const sign = direction === "asc" ? 1 : -1;
        const expected = () => [...rows].sort((a, b) => sign * compare(a, b)).map(row => row.id);
        expect(order(0)).toEqual(expected());
        expect(order(10)).toEqual(expected());
        rows[1]!.score = undefined;
        expect(order(10)).toEqual(expected());
        rows[2]!.score = 0;
        expect(order(0)).toEqual(expected());
      }
    }
  });

  test("DataGrid sorts text in txiki.js's localeCompare order, not its Intl.Collator's", async () => {
    const localeCompare = String.prototype.localeCompare;
    const globals = globalThis as { TARVE_TXIKI_PLATFORM?: string };
    // QuickJS-ng's localeCompare ignores locales and options.
    String.prototype.localeCompare = function (this: string, that: string) {
      const self = String(this);
      return self < that ? -1 : self > that ? 1 : 0;
    };
    globals.TARVE_TXIKI_PLATFORM = "linux";
    try {
      const specifier = "./desktop-controls?txiki";
      const txiki: typeof import("./desktop-controls") = await import(specifier);
      const rows = ["item10", "Item2", "item1"].map((name, id) => ({ id, name }));
      const tree = compileTree(<Window><txiki.DataGrid id="grid" rows={rows} rowKey={row => row.id} height={400} rowHeight={40}
        sort={{ column: "name", direction: "asc" }} columns={[{ key: "name", header: "Name", sortable: true }]} /></Window>);
      expect([...tree.nodes.keys()].filter(id => /^grid-row-\d+$/.test(id)).map(id => Number(id.slice("grid-row-".length))))
        .toEqual([...rows].sort((a, b) => a.name.localeCompare(b.name)).map(row => row.id));
    } finally {
      String.prototype.localeCompare = localeCompare;
      delete globals.TARVE_TXIKI_PLATFORM;
    }
  });

  test("DataGrid shows rows mutated in place in sort and filter order", () => {
    type Item = { id: number; name: string };
    const rows: Item[] = ["item10", "Item2", "beta", "item1", "Alpha"].map((name, id) => ({ id, name }));
    const order = (filter: string, byValue: boolean) => {
      const tree = compileTree(<Window><DataGrid id="grid" rows={rows} rowKey={row => row.id} height={400} rowHeight={40}
        filter={filter} sort={{ column: "name", direction: "asc" }} columns={[
          byValue
            ? { key: "name", header: "Name", sortable: true, value: (row: Item) => row.name }
            : { key: "name", header: "Name", sortable: true, compare: (a: Item, b: Item) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" }) },
        ]} /></Window>);
      return [...tree.nodes.keys()].filter(id => /^grid-row-\d+$/.test(id))
        .map(id => rows.find(row => row.id === Number(id.slice("grid-row-".length)))!.name);
    };
    for (const byValue of [true, false]) {
      rows.splice(0, rows.length, ...["item10", "Item2", "beta", "item1", "Alpha"].map((name, id) => ({ id, name })));
      for (let pass = 0; pass < 3; pass++) expect(order("", byValue)).toEqual(["Alpha", "beta", "item1", "Item2", "item10"]);
      rows[2]!.name = "zeta";
      expect(order("", byValue)).toEqual(["Alpha", "item1", "Item2", "item10", "zeta"]);
      rows[0] = { id: 7, name: "aardvark" };
      expect(order("", byValue)).toEqual(["aardvark", "Alpha", "item1", "Item2", "zeta"]);
      rows[1]!.id = 8;
      expect(order("", byValue)).toEqual(["aardvark", "Alpha", "item1", "Item2", "zeta"]);
      expect(order("item", byValue)).toEqual(["item1", "Item2"]);
      rows[4]!.name = "item0";
      expect(order("item", byValue)).toEqual(["item0", "item1", "Item2"]);
    }
  });
});
