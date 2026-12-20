import { describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import type { NativeBridge } from "./bridge";
import { nativePath } from "./bridge/runtime";
import { CanvasRenderingContext2D } from "./canvas";
import { Input, Window } from "./components";
import { DataGrid, TreeView, type DataGridColumn } from "./desktop-controls";
import type { ElementPointerEvent } from "./jsx-runtime";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";
import { compileTree } from "./reconciler";
import { createTestRenderer } from "./test-renderer";

/** Native as far as keys go: it sends a focused node's keys to its handlers and records the focus the app asks for. */
class KeyBridge implements NativeBridge {
  document?: SceneDocument;
  focused: string[] = [];
  sent: NativeCommand[] = [];
  private onEvent?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.onEvent = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.sent.push(command);
    if (command.type === "focus") this.focused.push(command.id);
  }
  key(id: string, key: string): void {
    this.onEvent?.({ type: "key", id, key });
  }
  emit(event: NativeEvent): void {
    this.onEvent?.(event);
  }
  join(): void {}
}

type Modifiers = { shiftKey?: boolean; ctrlKey?: boolean; metaKey?: boolean };

/** The id of the first node of `root` that takes type-ahead, as native finds the one holding the focus. */
function typeAheadHolder(root: NativeNode): string | undefined {
  return root.reportTypeAhead ? root.id : root.children.map(typeAheadHolder).find(Boolean);
}

/** What the app asked screen readers to say, in order. */
function said(bridge: KeyBridge): string[] {
  return bridge.sent.flatMap(command => command.type === "announce" ? [command.text] : []);
}

/** The nodes native holds now: the document it started with, as the commands since changed it. */
function mounted(bridge: KeyBridge): Map<string, NativeNode> {
  const nodes = new Map<string, NativeNode>();
  const children = new Map<string, string[]>();
  const add = (node: NativeNode) => {
    nodes.set(node.id, node);
    children.set(node.id, node.children.map(child => child.id));
    node.children.forEach(add);
  };
  let root = bridge.document!.root.id;
  add(bridge.document!.root);
  for (const command of bridge.sent) {
    if (command.type === "update") {
      root = command.root.id;
      add(command.root);
    } else if (command.type === "patch") {
      for (const node of command.nodes) nodes.set(node.id, node);
    } else if (command.type === "mutate") {
      for (const mutation of command.mutations) {
        if (mutation.type === "create") add(mutation.node);
        else if (mutation.type === "patch") nodes.set(mutation.node.id, mutation.node);
        else if (mutation.type === "children") children.set(mutation.id, mutation.children);
      }
    }
  }
  const shown = new Map<string, NativeNode>();
  const walk = (id: string) => {
    const node = nodes.get(id);
    if (!node) return;
    shown.set(id, node);
    for (const child of children.get(id) ?? []) walk(child);
  };
  walk(root);
  return shown;
}

// Unit-test jobs run before `build:native`: fitting a column measures text with the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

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
    tree.handlers.get("grid-row-3")?.onClick?.({ ctrlKey: true } as ElementPointerEvent);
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

  test("TreeView selectionMode multiple selects as a desktop tree does, reporting each press or key once", async () => {
    let selected: string[] = [];
    const changes: string[][] = [];
    const activated: string[] = [];
    const nodes = [
      { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts", disabled: true }, { id: "c", label: "c.ts" }] },
      { id: "readme", label: "README" },
    ];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><TreeView id="t" selectionMode="multiple" selectedIds={selected} expandedIds={["src"]}
      nodes={nodes} onSelectionChange={ids => { changes.push(ids); selected = ids; }} onActivate={id => activated.push(id)} /></Window>, { bridge });
    try {
      const click = (node: string, modifiers: Modifiers = {}) => {
        bridge.emit({ type: "click", id: `t-node-${node}`, ...modifiers } as NativeEvent);
        renderer.app.flush();
      };
      const press = (node: string, key: string) => {
        bridge.key(`t-node-${node}`, key);
        renderer.app.flush();
      };
      click("a");
      click("readme", { shiftKey: true });
      click("c", { metaKey: true });
      // Shift+Down moved focus from c.ts to README, which gets the key.
      press("readme", "ShiftArrowDown");
      press("a", "ModSpace");
      press("a", "SelectAll");
      click("src");
      expect(changes).toEqual([
        ["a"],
        ["a", "c", "readme"],
        ["a", "readme"],
        ["c", "readme"],
        ["a", "c", "readme"],
        ["src", "a", "c", "readme"],
        ["src"],
      ]);
      expect(activated).toEqual(["a", "src"]);
    } finally {
      renderer.close();
    }
    const tree = compileTree(<Window><TreeView id="t" selectionMode="multiple" selectedIds={["a"]} expandedIds={["src"]} nodes={nodes} /></Window>);
    expect(tree.nodes.get("t")?.control?.multiselectable).toBe(true);
    expect(tree.nodes.get("t-node-a")?.control?.selected).toBe(true);
    expect(tree.nodes.get("t-node-c")?.control?.selected).toBe(false);
    expect(compileTree(<Window><TreeView id="t" nodes={nodes} /></Window>).nodes.get("t")?.control?.multiselectable).toBeUndefined();
  });

  test("TreeView type-ahead moves focus to the next visible node the text names, past disabled ones", async () => {
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><TreeView id="t" expandedIds={["src"]} nodes={[
      { id: "src", label: "src", children: [{ id: "a", label: "a.ts" }, { id: "b", label: "b.ts", disabled: true }, { id: "bin", label: "bin" }] },
      { id: "build", label: "Build" },
      { id: "closed", label: "closed", children: [{ id: "buried", label: "Buried" }] },
    ]} /></Window>, { bridge });
    try {
      const type = (query: string, target: string) => {
        bridge.emit({ type: "typeAhead", id: "t", query, target: `t-node-${target}` });
        renderer.app.flush();
      };
      type("b", "a");
      type("b", "bin");
      type("b", "build");
      type("bu", "bin");
      expect(bridge.focused).toEqual(["t-node-bin", "t-node-build", "t-node-bin", "t-node-build"]);
    } finally {
      renderer.close();
    }
  });

  test("DataGrid selectionMode multiple selects as a desktop list does, reporting each press or key once", async () => {
    let selected: (string | number)[] = [];
    const changes: (string | number)[][] = [];
    const rows = [1, 2, 3, 4].map(id => ({ id, name: `Row ${id}` }));
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={400} rowHeight={40}
      selectionMode="multiple" selectedKeys={selected} onSelectionChange={keys => { changes.push(keys); selected = keys; }}
      columns={[{ key: "name", header: "Name" }]} /></Window>, { bridge });
    try {
      const click = (row: number, modifiers: Modifiers = {}) => {
        bridge.emit({ type: "click", id: `g-row-${row}`, ...modifiers } as NativeEvent);
        renderer.app.flush();
      };
      const press = (row: number, key: string) => {
        bridge.key(`g-row-${row}`, key);
        renderer.app.flush();
      };
      click(2);
      click(4, { shiftKey: true });
      click(3, { ctrlKey: true });
      press(1, "ShiftHome");
      press(1, "ModSpace");
      press(1, "SelectAll");
      click(4);
      expect(changes).toEqual([[2], [2, 3, 4], [2, 4], [1, 2, 3], [2, 3], [1, 2, 3, 4], [4]]);
    } finally {
      renderer.close();
    }
    const grid = (selectionMode: "single" | "multiple") => compileTree(<Window><DataGrid id="g" rows={rows} rowKey={row => row.id}
      selectionMode={selectionMode} selectedKeys={[2]} columns={[{ key: "name", header: "Name" }]} /></Window>);
    expect(grid("multiple").nodes.get("g")?.control?.multiselectable).toBe(true);
    expect(grid("multiple").nodes.get("g-row-2")?.control?.selected).toBe(true);
    expect(grid("single").nodes.get("g")?.control?.multiselectable).toBeUndefined();
  });

  test("DataGrid type-ahead goes to the next row its first column names, scrolling one the list has not mounted into view", async () => {
    let offset = 0;
    const offsets: number[] = [];
    const rows = Array.from({ length: 100 }, (_, id) => ({ id, name: id === 80 ? "Émile" : `item ${id}` }));
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      offset={offset} onScroll={next => { offsets.push(next); offset = next; }}
      columns={[{ key: "name", header: "Name" }, { key: "id", header: "Id" }]} /></Window>, { bridge });
    try {
      const holder = typeAheadHolder(bridge.document!.root)!;
      expect(JSON.stringify(bridge.document!.root)).not.toContain('"id":"g-row-80"');
      bridge.emit({ type: "typeAhead", id: holder, query: "e", target: "g-row-0" });
      renderer.app.flush();
      expect(bridge.focused).toEqual(["g-row-80"]);
      expect(offsets).toHaveLength(1);
      expect(offsets[0]!).toBeLessThanOrEqual(80 * 40);
      expect(offsets[0]! + 200).toBeGreaterThanOrEqual(81 * 40);
      // The row is sent before the focus that goes to it.
      const focusAt = bridge.sent.findIndex(command => command.type === "focus");
      expect(bridge.sent.slice(0, focusAt).some(command => JSON.stringify(command).includes('"id":"g-row-80"'))).toBe(true);
    } finally {
      renderer.close();
    }
  });

  test("two DataGrids over one rows array each type ahead by their own first column's values", async () => {
    const rows = [{ id: 1, name: "alpha", code: "x1" }, { id: 2, name: "bravo", code: "y2" }];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window>
      <DataGrid id="a" rows={rows} rowKey={row => row.id} height={200} rowHeight={40} offset={0} onScroll={() => {}}
        columns={[{ key: "name", header: "Name" }]} />
      <DataGrid id="b" rows={rows} rowKey={row => row.id} height={200} rowHeight={40} offset={0} onScroll={() => {}}
        columns={[{ key: "name", header: "Code", value: row => row.code }]} />
    </Window>, { bridge });
    try {
      const find = (node: NativeNode, id: string): NativeNode | undefined =>
        node.id === id ? node : node.children.map(child => find(child, id)).find(Boolean);
      const holder = (grid: string) => typeAheadHolder(find(bridge.document!.root, grid)!)!;
      bridge.emit({ type: "typeAhead", id: holder("a"), query: "b", target: "a-row-1" });
      renderer.app.flush();
      bridge.emit({ type: "typeAhead", id: holder("b"), query: "y", target: "b-row-1" });
      renderer.app.flush();
      expect(bridge.focused).toEqual(["a-row-2", "b-row-2"]);
    } finally {
      renderer.close();
    }
  });

  test("DataGrid type-ahead reads each row's first column once while the rows stay, however many keys miss", async () => {
    const rows = Array.from({ length: 100_000 }, (_, id) => ({ id, name: `item ${id}` }));
    let values = 0;
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      columns={[{ key: "name", header: "Name", value: row => { values++; return row.name; } }]} /></Window>, { bridge });
    try {
      const holder = typeAheadHolder(bridge.document!.root)!;
      const rendered = values;
      for (const query of ["q", "qu", "qua"]) bridge.emit({ type: "typeAhead", id: holder, query, target: "g-row-0" });
      expect(values - rendered).toBe(rows.length);
    } finally {
      renderer.close();
    }
  });
});

describe("DataGrid column features", () => {
  type Person = { id: number; name: string; age: number };
  const people = (): Person[] => [{ id: 1, name: "Ann", age: 30 }, { id: 2, name: "Bob", age: 40 }, { id: 3, name: "Cy", age: 50 }];

  test("a resizable column's header resizes it 10 px at a time with Ctrl+Left/Right, within its min and max, mirrored right to left", async () => {
    for (const [direction, wider, narrower] of [["ltr", "WordRight", "WordLeft"], ["rtl", "WordLeft", "WordRight"]] as const) {
      let width = 100;
      const resizes: [string, number][] = [];
      const bridge = new KeyBridge();
      const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={people()} rowKey={row => row.id} style={{ textDirection: direction }}
        onColumnResize={(column, next) => { resizes.push([column, next]); width = next; }}
        columns={[{ key: "name", header: "Name", width, resizable: true, minWidth: 85, maxWidth: 115 }, { key: "age", header: "Age" }]} /></Window>, { bridge });
      try {
        for (const key of [wider, wider, wider, narrower, narrower, narrower, narrower]) {
          bridge.key("g-head-name", key);
          renderer.app.flush();
        }
        expect(resizes).toEqual([110, 115, 105, 95, 85].map(px => ["name", px]));
        expect(said(bridge)).toEqual([110, 115, 115, 105, 95, 85, 85].map(px => `Name column, ${px} pixels wide`));
      } finally {
        renderer.close();
      }
    }
  });

  test("dragging a resizable column's edge resizes it from where the drag began; Escape puts it back and a drop says its width", async () => {
    for (const [direction, widths] of [["ltr", [130, 48, 100, 120]], ["rtl", [70, 200, 100, 80]]] as const) {
      let width = 100;
      const resizes: number[] = [];
      const bridge = new KeyBridge();
      const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={people()} rowKey={row => row.id} style={{ textDirection: direction }}
        onColumnResize={(_, next) => { resizes.push(next); width = next; }}
        columns={[{ key: "name", header: "Name", width, resizable: true }, { key: "age", header: "Age" }]} /></Window>, { bridge });
      try {
        const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
        const id = "g-resize-name";
        send({ type: "dragStart", id, x: 300, y: 10 });
        send({ type: "dragMove", id, x: 330, y: 10, over: null });
        // Past the column's 48 px minimum one way.
        send({ type: "dragMove", id, x: 200, y: 10, over: null });
        send({ type: "dragCancel", id });
        send({ type: "dragStart", id, x: 300, y: 10 });
        send({ type: "dragMove", id, x: 320, y: 10, over: null });
        send({ type: "drop", id, target: null, x: 320, y: 10 });
        expect(resizes).toEqual([...widths]);
        expect(said(bridge)).toEqual([`Name column, 100 pixels wide`, `Name column, ${widths[3]} pixels wide`]);
      } finally {
        renderer.close();
      }
    }
  });

  test.skipIf(!hasNative)("double-clicking a resizable column's edge fits the widest text of its header and the rows in view", async () => {
    const context = new CanvasRenderingContext2D(1, 1);
    const advance = (font: string, text: string) => { context.font = font; return context.measureText(text).width; };
    const rows = Array.from({ length: 100 }, (_, id) => ({ id, name: id === 2 ? "Wolfeschlegelsteinhausen" : id === 99 ? "W".repeat(80) : "Al", code: "x" }));
    const resizes: [string, number][] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      onColumnResize={(column, width) => resizes.push([column, width])}
      columns={[{ key: "name", header: "Name", width: 60, resizable: true }, { key: "code", header: "A header wider than its values", width: 60, resizable: true }]} /></Window>, { bridge });
    try {
      for (const id of ["g-resize-name", "g-resize-code"]) {
        bridge.emit({ type: "doubleClick", id, clickCount: 2 } as NativeEvent);
        renderer.app.flush();
      }
      // Cells pad their text 10 px on each side; the row 99 holds is out of view.
      expect(resizes).toEqual([
        ["name", Math.ceil(advance("13px system-ui", "Wolfeschlegelsteinhausen")) + 20],
        ["code", Math.ceil(advance("600 12px system-ui", "A header wider than its values")) + 20],
      ]);
    } finally {
      renderer.close();
    }
  });

  test("reorderable columns move with Shift+Left/Right on their header, mirrored right to left, or a drag onto another header, among the columns frozen as they are", async () => {
    for (const [direction, right, left] of [["ltr", "ShiftArrowRight", "ShiftArrowLeft"], ["rtl", "ShiftArrowLeft", "ShiftArrowRight"]] as const) {
      const all: Record<string, DataGridColumn<Person>> = {
        start: { key: "start", header: "Start", width: 60, frozen: "start", value: row => row.id },
        end: { key: "end", header: "End", width: 60, frozen: "end", value: row => row.id },
        b: { key: "b", header: "B", reorderable: true, value: row => row.name },
        c: { key: "c", header: "C", reorderable: true, value: row => row.age },
        d: { key: "d", header: "D", reorderable: true, value: row => row.id },
      };
      // Frozen columns show first and last, whatever their place in `columns`.
      let order = ["end", "b", "start", "c", "d"];
      const changes: string[][] = [];
      const bridge = new KeyBridge();
      const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={people()} rowKey={row => row.id} style={{ textDirection: direction }}
        onColumnReorder={next => { changes.push(next); order = next; }} columns={order.map(key => all[key]!)} /></Window>, { bridge });
      try {
        const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
        send({ type: "key", id: "g-head-b", key: right });
        send({ type: "key", id: "g-head-b", key: right });
        // Into a frozen column's place: no move.
        send({ type: "key", id: "g-head-b", key: right });
        send({ type: "key", id: "g-head-c", key: left });
        send({ type: "dragStart", id: "g-head-d", x: 10, y: 10 });
        send({ type: "dragMove", id: "g-head-d", x: 5, y: 10, over: "g-head-c" });
        send({ type: "drop", id: "g-head-d", target: "g-head-c", x: 5, y: 10 });
        send({ type: "dragStart", id: "g-head-d", x: 10, y: 10 });
        send({ type: "drop", id: "g-head-d", target: "g-head-end", x: 5, y: 10 });
        send({ type: "dragStart", id: "g-head-b", x: 10, y: 10 });
        send({ type: "dragMove", id: "g-head-b", x: 5, y: 10, over: "g-head-d" });
        send({ type: "dragCancel", id: "g-head-b" });
        expect(changes).toEqual([
          ["start", "c", "b", "d", "end"],
          ["start", "c", "d", "b", "end"],
          ["start", "d", "c", "b", "end"],
        ]);
        expect(said(bridge)).toEqual(["B column moved to position 3 of 5", "B column moved to position 4 of 5", "D column moved to position 2 of 5"]);
      } finally {
        renderer.close();
      }
    }
  });

  test("an editable cell edits from F2, Enter, a double click or typing; Enter and Tab commit what validate takes and move on, Escape cancels", async () => {
    const rows = people();
    const commits: [unknown, string, unknown][] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id}
      onCommit={commit => {
        commits.push([commit.key, commit.column, commit.value]);
        (commit.row as Record<string, unknown>)[commit.column] = commit.value;
      }}
      columns={[
        { key: "name", header: "Name", editable: true },
        { key: "age", header: "Age", editable: true, editValue: row => String(row.age),
          validate: value => /^\d+$/.test(String(value)) ? undefined : "Age must be a whole number" },
        { key: "id", header: "Id" },
      ]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      const key = (id: string, pressed: string) => send({ type: "key", id, key: pressed });
      key("g-cell-1-name", "F2");
      send({ type: "change", id: "g-editor", value: "Annie" });
      key("g-editor", "Enter");
      // Enter on a cell is a click from the keyboard (no click count).
      send({ type: "click", id: "g-cell-2-name" });
      send({ type: "change", id: "g-editor", value: "Robert" });
      send({ type: "escape", target: "g-editor" });
      send({ type: "typeAhead", id: typeAheadHolder(bridge.document!.root)!, query: "x", target: "g-cell-3-age" });
      key("g-editor", "Enter");
      send({ type: "change", id: "g-editor", value: "51" });
      key("g-editor", "Tab");
      send({ type: "doubleClick", id: "g-cell-2-age", clickCount: 2 } as NativeEvent);
      key("g-editor", "ShiftTab");
      key("g-cell-1-id", "F2");
      expect(commits).toEqual([[1, "name", "Annie"], [3, "age", "51"], [2, "age", "40"]]);
      expect(rows.map(row => row.name)).toEqual(["Annie", "Bob", "Cy"]);
      expect(bridge.focused).toEqual(["g-editor", "g-cell-2-name", "g-editor", "g-cell-2-name", "g-editor", "g-editor", "g-cell-3-id", "g-editor", "g-cell-2-name"]);
      expect(said(bridge)).toEqual(["Name changed to Annie", "Edit cancelled", "Age must be a whole number", "Age changed to 51", "Age changed to 40"]);
    } finally {
      renderer.close();
    }
  });

  test("a column's editor renders the edit, and its commit and cancel end it as the default field's do", async () => {
    const commits: unknown[] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={people()} rowKey={row => row.id}
      onCommit={commit => commits.push(commit.value)}
      columns={[{ key: "age", header: "Age", editable: (row: Person) => row.id !== 2, editor: edit => <Input id={edit.id} aria-label={edit.label} value={String(edit.value)}
        onChange={value => edit.onChange(Number(value))} onKeyDown={key => key === "Enter" ? edit.commit("down") : key === "Delete" ? edit.cancel() : undefined} /> }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      send({ type: "key", id: "g-cell-1-age", key: "F2" });
      send({ type: "change", id: "g-editor", value: "31" });
      send({ type: "key", id: "g-editor", key: "Enter" });
      // Not editable for this row.
      send({ type: "key", id: "g-cell-2-age", key: "F2" });
      send({ type: "key", id: "g-cell-3-age", key: "F2" });
      send({ type: "key", id: "g-editor", key: "Delete" });
      expect(commits).toEqual([31]);
      expect(bridge.focused).toEqual(["g-editor", "g-cell-2-age", "g-editor", "g-cell-3-age"]);
    } finally {
      renderer.close();
    }
  });

  test("an editable grid's cells move focus with the arrows, Home/End and the page keys, mirrored right to left, and Shift extends the selection", async () => {
    for (const [direction, forward] of [["ltr", "ArrowRight"], ["rtl", "ArrowLeft"]] as const) {
      const rows = Array.from({ length: 10 }, (_, index) => ({ id: index + 1, name: `P${index + 1}`, age: index }));
      let selected: (string | number)[] = [];
      const changes: (string | number)[][] = [];
      const bridge = new KeyBridge();
      const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
        style={{ textDirection: direction }} selectionMode="multiple" selectedKeys={selected}
        onSelectionChange={keys => { changes.push(keys); selected = keys; }}
        columns={[{ key: "name", header: "Name", editable: true }, { key: "age", header: "Age" }, { key: "id", header: "Id" }]} /></Window>, { bridge });
      try {
        const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
        const key = (id: string, pressed: string) => send({ type: "key", id, key: pressed });
        key("g-cell-1-age", forward);
        key("g-cell-1-age", "ArrowDown");
        key("g-cell-1-age", "ArrowUp");
        key("g-head-age", "ArrowDown");
        key("g-cell-1-age", "End");
        key("g-cell-1-age", "Home");
        // The 162 px of rows under the header hold four whole ones: a page.
        key("g-cell-1-name", "PageDown");
        send({ type: "click", id: "g-cell-2-name", clickCount: 1 } as NativeEvent);
        key("g-cell-2-name", "ShiftArrowDown");
        key("g-cell-3-name", "ModSpace");
        expect(bridge.focused).toEqual(["g-cell-1-id", "g-cell-2-age", "g-head-age", "g-cell-1-age", "g-cell-1-id", "g-cell-1-name", "g-cell-5-name", "g-cell-3-name"]);
        expect(changes).toEqual([[2], [2, 3], [2]]);
      } finally {
        renderer.close();
      }
    }
  });

  test("an editable grid tells screen readers its size, its header row, each cell's row and column, and which cells are read-only", () => {
    const editing = compileTree(<Window><DataGrid id="g" rows={people()} rowKey={row => row.id}
      columns={[{ key: "name", header: "Name", editable: true }, { key: "age", header: "Age" }]} /></Window>);
    expect(editing.nodes.get("g")?.aria).toMatchObject({ rowCount: 4, colCount: 2 });
    expect(editing.nodes.get("g-header")?.control?.role).toBe("row");
    expect(editing.nodes.get("g-header")?.aria).toMatchObject({ rowIndex: 1 });
    expect(editing.nodes.get("g-head-age")?.control).toMatchObject({ role: "columnheader", label: "Age" });
    expect(editing.nodes.get("g-row-2")?.aria).toMatchObject({ rowIndex: 3 });
    expect(editing.nodes.get("g-cell-2-age")?.control?.role).toBe("gridcell");
    expect(editing.nodes.get("g-cell-2-age")?.aria).toMatchObject({ colIndex: 2, readOnly: true });
    expect(editing.nodes.get("g-cell-2-name")?.aria?.readOnly).toBeUndefined();
  });

  test("an edit started by typing takes what that key typed alone, however quickly the next key comes", async () => {
    const rows = [{ id: 1, name: "Ann", age: 30 }, { id: 2, name: "Bob", age: 40 }, { id: 3, name: "Cy", age: 50 }];
    const commits: [unknown, string, unknown][] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id}
      onCommit={commit => commits.push([commit.key, commit.column, commit.value])}
      columns={[{ key: "name", header: "Name", editable: row => row.name === "Bob" }, { key: "age", header: "Age", editable: true }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      const holder = typeAheadHolder(bridge.document!.root)!;
      const typed = (query: string, target: string) => send({ type: "typeAhead", id: holder, query, target });
      // "5⏎6⏎7⏎" typed fast: the type-ahead string runs on from one cell to the next.
      typed("5", "g-cell-1-age");
      send({ type: "key", id: "g-editor", key: "Enter" });
      typed("56", "g-cell-2-age");
      send({ type: "key", id: "g-editor", key: "Enter" });
      typed("567", "g-cell-3-age");
      // A key before the editor took the focus adds to the edit.
      typed("5678", "g-cell-3-age");
      send({ type: "key", id: "g-editor", key: "Enter" });
      // "b" goes to Bob's row, whose name edits: the "o" typed there starts its edit.
      typed("b", "g-cell-1-name");
      typed("bo", "g-cell-2-name");
      send({ type: "key", id: "g-editor", key: "Enter" });
      expect(commits).toEqual([[1, "age", "5"], [2, "age", "6"], [3, "age", "78"], [2, "name", "o"]]);
      expect(bridge.focused.slice(-2)).toEqual(["g-editor", "g-cell-3-name"]);
    } finally {
      renderer.close();
    }
  });

  test("the row being edited stays mounted as the grid scrolls it out of view and back, its draft kept, and an edit whose row goes ends cancelled", async () => {
    let rows = Array.from({ length: 80 }, (_, index) => ({ id: index + 1, name: `P${index + 1}`, age: 20 + index }));
    let offset = 0;
    const commits: unknown[] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      offset={offset} onScroll={next => { offset = next; }} onCommit={commit => commits.push([commit.key, commit.value])}
      columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true, editValue: row => String(row.age) }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      const holds = (node: NativeNode): boolean => node.id === "g-editor" || node.children.some(holds);
      const editorCreated = () => bridge.sent.filter(command => command.type === "update" ? holds(command.root)
        : command.type === "mutate" && command.mutations.some(mutation => mutation.type === "create" && holds(mutation.node))).length;
      send({ type: "key", id: "g-cell-1-age", key: "F2" });
      send({ type: "change", id: "g-editor", value: "209" });
      send({ type: "scroll", id: "g-body", offset: 1500, max: 3038, source: "user" });
      expect(mounted(bridge).has("g-cell-2-name")).toBe(false);
      expect(mounted(bridge).has("g-editor")).toBe(true);
      send({ type: "scroll", id: "g-body", offset: 0, max: 3038, source: "user" });
      expect(mounted(bridge).has("g-editor")).toBe(true);
      // The same field all along: what native holds in it (the draft, the focus) stays.
      expect(editorCreated()).toBe(1);
      send({ type: "key", id: "g-editor", key: "Enter" });
      expect(commits).toEqual([[1, "209"]]);
      send({ type: "key", id: "g-cell-2-age", key: "F2" });
      rows = rows.filter(row => row.id !== 2);
      renderer.app.update();
      renderer.app.flush();
      expect(mounted(bridge).has("g-editor")).toBe(false);
      expect(said(bridge).at(-1)).toBe("Edit cancelled");
      expect(commits).toEqual([[1, "209"]]);
    } finally {
      renderer.close();
    }
  });

  test("Escape on an edit scrolled out of view scrolls its row back and focuses its cell", async () => {
    const rows = Array.from({ length: 80 }, (_, index) => ({ id: index + 1, name: `P${index + 1}`, age: 20 + index }));
    let offset = 0;
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      offset={offset} onScroll={next => { offset = next; }}
      columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      send({ type: "key", id: "g-cell-3-age", key: "F2" });
      send({ type: "scroll", id: "g-body", offset: 1500, max: 3038, source: "user" });
      send({ type: "escape", target: "g-editor" });
      // Row 3, the third, shows at the top of the 162 px under the header.
      expect(offset).toBe(80);
      expect(bridge.focused).toEqual(["g-editor", "g-cell-3-age"]);
      expect(mounted(bridge).has("g-cell-3-age")).toBe(true);
    } finally {
      renderer.close();
    }
  });

  test("the edited row going takes the focus to the same column's cell in the nearest row left, scrolled to, or its header without rows", async () => {
    let rows = Array.from({ length: 80 }, (_, index) => ({ id: index + 1, name: `P${index + 1}`, age: 20 + index }));
    let offset = 0;
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      offset={offset} onScroll={next => { offset = next; }}
      columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      const remove = (keep: (row: { id: number }) => boolean) => { rows = rows.filter(keep); renderer.app.update(); renderer.app.flush(); };
      // In view: the next row takes its place.
      send({ type: "key", id: "g-cell-2-age", key: "F2" });
      remove(row => row.id !== 2);
      expect(bridge.focused.at(-1)).toBe("g-cell-3-age");
      // The two after it go too (a filter): the one before it is nearer.
      send({ type: "key", id: "g-cell-4-age", key: "F2" });
      remove(row => row.id < 4 || row.id > 6);
      expect(bridge.focused.at(-1)).toBe("g-cell-3-age");
      // Scrolled out of view: the grid scrolls back to it, the third row, which the render that
      // focuses it shows in place (native scrolls to a focused cell only there).
      send({ type: "key", id: "g-cell-7-age", key: "F2" });
      send({ type: "scroll", id: "g-body", offset: 1500, max: 2878, source: "user" });
      remove(row => row.id !== 7);
      expect(bridge.focused.at(-1)).toBe("g-cell-8-age");
      expect(offset).toBe(80);
      expect(mounted(bridge).get("g-body")?.control?.value).toBe(80);
      expect(mounted(bridge).has("g-cell-8-age")).toBe(true);
      // The last row: the one before it.
      send({ type: "scroll", id: "g-body", offset: 2838, max: 2838, source: "user" });
      send({ type: "key", id: "g-cell-80-age", key: "F2" });
      remove(row => row.id !== 80);
      expect(bridge.focused.at(-1)).toBe("g-cell-79-age");
      send({ type: "key", id: "g-cell-79-age", key: "F2" });
      remove(() => false);
      expect(bridge.focused.at(-1)).toBe("g-head-age");
      expect(said(bridge).filter(text => text === "Edit cancelled")).toHaveLength(5);
    } finally {
      renderer.close();
    }
  });

  test.skipIf(!hasNative)("double-clicking a column's edge fits its text as the system's text size lays it out", async () => {
    const context = new CanvasRenderingContext2D(1, 1);
    context.font = "19.5px system-ui";
    const resizes: number[] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={[{ id: 1, name: "Wolfeschlegelsteinhausen" }]} rowKey={row => row.id}
      onColumnResize={(_, width) => resizes.push(width)} columns={[{ key: "name", header: "Name", width: 60, resizable: true }]} /></Window>, { bridge });
    const environment = (fontScale: number) => { bridge.emit({ type: "environment", fontScale, reducedMotion: false, pointer: "fine" }); renderer.app.flush(); };
    try {
      environment(1.5);
      bridge.emit({ type: "doubleClick", id: "g-resize-name", clickCount: 2 } as NativeEvent);
      renderer.app.flush();
      expect(resizes).toEqual([Math.ceil(context.measureText("Wolfeschlegelsteinhausen").width) + 20]);
    } finally {
      environment(1);
      renderer.close();
    }
  });

  test("validate's empty string takes the value", async () => {
    const commits: unknown[] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={people()} rowKey={row => row.id}
      onCommit={commit => commits.push(commit.value)} columns={[{ key: "name", header: "Name", editable: true, validate: () => "" }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      send({ type: "key", id: "g-cell-1-name", key: "F2" });
      send({ type: "change", id: "g-editor", value: "Annie" });
      send({ type: "key", id: "g-editor", key: "Enter" });
      expect(commits).toEqual(["Annie"]);
      expect(bridge.focused.at(-1)).toBe("g-cell-2-name");
    } finally {
      renderer.close();
    }
  });

  test("a refused value shows its message by the editor; refused as focus leaves the field, the edit ends cancelled and says why", async () => {
    const commits: unknown[] = [];
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={people()} rowKey={row => row.id}
      onCommit={commit => commits.push(commit.value)}
      columns={[{ key: "name", header: "Name" }, { key: "age", header: "Age", editable: true,
        validate: value => /^\d+$/.test(String(value)) ? undefined : "Age must be a whole number" }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      const shownText = () => [...mounted(bridge).values()].some(node => node.text === "Age must be a whole number");
      send({ type: "key", id: "g-cell-1-age", key: "F2" });
      send({ type: "change", id: "g-editor", value: "x" });
      expect(shownText()).toBe(false);
      send({ type: "key", id: "g-editor", key: "Enter" });
      expect(shownText()).toBe(true);
      expect(mounted(bridge).has("g-editor")).toBe(true);
      send({ type: "blur", id: "g-editor" });
      expect(mounted(bridge).has("g-editor")).toBe(false);
      expect(shownText()).toBe(false);
      expect(said(bridge)).toEqual(["Age must be a whole number", "Age must be a whole number. Edit cancelled"]);
      expect(commits).toEqual([]);
    } finally {
      renderer.close();
    }
  });

  test("Ctrl+Home and Ctrl+End on a cell go to the grid's first and last cell", async () => {
    const rows = Array.from({ length: 20 }, (_, index) => ({ id: index + 1, name: `P${index + 1}`, age: index }));
    let offset = 0;
    const bridge = new KeyBridge();
    const renderer = await createTestRenderer(() => <Window><DataGrid id="g" rows={rows} rowKey={row => row.id} height={200} rowHeight={40}
      offset={offset} onScroll={next => { offset = next; }}
      columns={[{ key: "name", header: "Name", editable: true }, { key: "age", header: "Age" }, { key: "id", header: "Id" }]} /></Window>, { bridge });
    try {
      const send = (event: NativeEvent) => { bridge.emit(event); renderer.app.flush(); };
      send({ type: "key", id: "g-cell-5-age", key: "ModEnd" });
      send({ type: "key", id: "g-cell-20-id", key: "ModHome" });
      expect(bridge.focused).toEqual(["g-cell-20-id", "g-cell-1-name"]);
    } finally {
      renderer.close();
    }
  });
});
