import { describe, expect, test } from "bun:test";
import type { NativeBridge } from "./bridge";
import { Pressable, Text, Window } from "./components";
import { VirtualList } from "./virtual-list";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { compileTree } from "./reconciler";
import { createTestRenderer } from "./test-renderer";
import { variableStore, type VariableListStore } from "./variable-list-state";

describe("variable VirtualList keys", () => {
  test("variable VirtualList follows a same-length copy whose keys changed", () => {
    let items = ["a", "b", "c", "d"];
    const keysAt = () => compileTree(
      <Window>
        <VirtualList id="copied-list" items={items} estimatedItemHeight={40} height={80} offset={40} overscan={0}
          keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{item}</Text>} />
      </Window>,
    ).nodes.get("copied-list")?.virtualList?.renderedKeys;
    expect(keysAt()).toEqual(["s:b", "s:c"]);
    expect(keysAt()).toEqual(["s:b", "s:c"]);
    items = ["a", "x", "c", "d"];
    expect(keysAt()).toEqual(["s:x", "s:c"]);
    items = [...items];
    expect(keysAt()).toEqual(["s:x", "s:c"]);
    items = ["a", "x", "c", "d"].reverse();
    expect(keysAt()).toEqual(["s:x", "s:a"]);
  });

  test("variable VirtualList keeps measured heights through reorders and sees keys changed in them", () => {
    let items = ["a", "b", "c", "d"];
    const view = (offset: number) => compileTree(
      <Window>
        <VirtualList id="reordered-list" items={items} estimatedItemHeight={40} height={80} offset={offset} overscan={0}
          keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{item}</Text>} />
      </Window>,
    );
    const keysAt = (offset: number) => view(offset).nodes.get("reordered-list")?.virtualList?.renderedKeys;
    view(0);
    view(10);
    view(20).handlers.get("reordered-list")?.onVirtualListLayout?.([{ key: "s:b", height: 100 }]);
    view(30);
    items = [...items].reverse();
    expect(keysAt(0)).toEqual(["s:d", "s:c"]);
    expect(keysAt(81)).toEqual(["s:b"]);
    items = ["c", "x", "d", "a"];
    expect(keysAt(0)).toEqual(["s:c", "s:x"]);
    items = ["a", "a", "b", "c"];
    expect(() => view(0)).toThrow("unique keyForItem");
  });

  test("variable VirtualList keeps heights of negative, fractional, sparse and large number keys through reorders and key changes", () => {
    let items: (string | number)[] = [-5, -0.5, 0, 0.25, 70_000, 2 ** 40 + 1, 1e21];
    const view = (offset: number) => compileTree(
      <Window>
        <VirtualList id="number-list" items={items} estimatedItemHeight={40} height={80} offset={offset} overscan={0}
          keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{String(item)}</Text>} />
      </Window>,
    );
    const keysAt = (offset: number) => view(offset).nodes.get("number-list")?.virtualList?.renderedKeys;
    view(0).handlers.get("number-list")?.onVirtualListLayout?.([{ key: "n:-0.5", height: 100 }]);
    expect(keysAt(140)).toEqual(["n:0", "n:0.25"]);
    expect(keysAt(140)).toEqual(["n:0", "n:0.25"]);

    items = [...items].reverse();
    expect(keysAt(0)).toEqual(["n:1e+21", "n:1099511627777"]);
    expect(keysAt(200)).toEqual(["n:-0.5"]);

    items = items.filter(item => item !== 70_000);
    expect(keysAt(160)).toEqual(["n:-0.5"]);
    items = [...items, -7.5];
    expect(keysAt(260)).toEqual(["n:-5", "n:-7.5"]);
    items[0] = 3;
    expect(keysAt(0)).toEqual(["n:3", "n:1099511627777"]);
    expect(keysAt(160)).toEqual(["n:-0.5"]);

    items = ["5", 5, NaN];
    expect(keysAt(0)).toEqual(["s:5", "n:5"]);
    expect(keysAt(40)).toEqual(["n:5", "n:NaN"]);
    items = [0, -0];
    expect(() => view(0)).toThrow("unique keyForItem");
  });

  test("variable VirtualList rejects an appended duplicate key and takes the same append once it is valid", () => {
    let items: (string | number)[] = ["a", 1, -0.5];
    const view = (offset: number) => compileTree(
      <Window>
        <VirtualList id="append-list" items={items} estimatedItemHeight={40} height={80} offset={offset} overscan={0}
          keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{String(item)}</Text>} />
      </Window>,
    );
    const keysAt = (offset: number) => view(offset).nodes.get("append-list")?.virtualList?.renderedKeys;
    expect(keysAt(0)).toEqual(["s:a", "n:1"]);
    items = [...items, "b", 1];
    expect(() => view(0)).toThrow("unique keyForItem");
    items = ["a", 1, -0.5, "b", 2];
    expect(keysAt(120)).toEqual(["s:b", "n:2"]);
  });

  test("variable VirtualList renders the next valid items after keyForItem throws during an append", () => {
    type Item = { id: string };
    let items: (Item | null)[] = [{ id: "a" }, { id: "b" }];
    const view = (offset: number) => compileTree(
      <Window>
        <VirtualList id="throwing-append-list" items={items} estimatedItemHeight={40} height={80} offset={offset} overscan={0}
          keyForItem={item => item!.id} onScroll={() => {}} renderItem={item => <Text>{item!.id}</Text>} />
      </Window>,
    );
    view(0).handlers.get("throwing-append-list")?.onVirtualListLayout?.([{ key: "s:a", height: 50 }, { key: "s:b", height: 50 }]);
    expect(view(0).nodes.get("throwing-append-list")?.virtualList?.renderedKeys).toEqual(["s:a", "s:b"]);
    items = [{ id: "a" }, { id: "b" }, { id: "c" }, null];
    expect(() => view(0)).toThrow(TypeError);
    items = [{ id: "a" }, { id: "b" }, { id: "c" }];
    const top = view(0).nodes.get("throwing-append-list");
    expect(top?.virtualList?.renderedKeys).toEqual(["s:a", "s:b"]);
    expect(top?.control?.value).toBe(0);
    // a and b measured 50 each, c estimated 40: the end is at 140 - 80.
    const end = view(60).nodes.get("throwing-append-list");
    expect(end?.virtualList?.renderedKeys).toEqual(["s:b", "s:c"]);
    expect(end?.control?.value).toBe(60);
  });

  test("variable VirtualList rejects a same-length reorder that repeats a key and renders the next valid order", () => {
    let items = ["a", "b", "c", "d"];
    const view = (offset: number) => compileTree(
      <Window>
        <VirtualList id="reorder-list" items={items} estimatedItemHeight={40} height={80} offset={offset} overscan={0}
          keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{item}</Text>} />
      </Window>,
    );
    const keysAt = (offset: number) => view(offset).nodes.get("reorder-list")?.virtualList?.renderedKeys;
    expect(keysAt(0)).toEqual(["s:a", "s:b"]);
    items = ["a", "b", "a", "d"];
    expect(() => view(0)).toThrow("unique keyForItem");
    items = ["a", "b", "c", "d"];
    expect(keysAt(80)).toEqual(["s:c", "s:d"]);
    items = ["a", "c", "c", "d"];
    expect(() => view(0)).toThrow("unique keyForItem");
    items = ["d", "c", "b", "a"];
    expect(keysAt(0)).toEqual(["s:d", "s:c"]);
    expect(keysAt(80)).toEqual(["s:b", "s:a"]);
  });

  test("variable VirtualList follows items mutated in place across scroll renders", () => {
    const items = Array.from({ length: 1_000 }, (_, index) => ({ id: `row-${index}`, label: `Row ${index}` }));
    const view = (offset: number) => compileTree(
      <Window>
        <VirtualList
          id="mutable-list"
          items={items}
          estimatedItemHeight={40}
          height={80}
          offset={offset}
          overscan={0}
          keyForItem={item => item.id}
          onScroll={() => {}}
          renderItem={item => <Text id={`mutable-${item.id}`}>{item.label}</Text>}
        />
      </Window>,
    );
    const keysAt = (offset: number) => view(offset).nodes.get("mutable-list")?.virtualList?.renderedKeys;

    view(0).handlers.get("mutable-list")?.onVirtualListLayout?.([{ key: "s:row-0", height: 400 }]);
    expect(keysAt(440)).toEqual(["s:row-2", "s:row-3"]);
    expect(keysAt(480)).toEqual(["s:row-3", "s:row-4"]);

    items[3] = { id: "swapped", label: "Swapped" };
    const swapped = view(440);
    expect(swapped.nodes.get("mutable-list")?.virtualList?.renderedKeys).toEqual(["s:row-2", "s:swapped"]);
    expect(swapped.nodes.has("mutable-swapped")).toBe(true);

    items[2]!.label = "Relabeled";
    expect(view(440).nodes.get("mutable-row-2")?.text).toBe("Relabeled");

    items[0]!.id = "renamed";
    expect(keysAt(400)).toEqual(["s:row-10", "s:row-11"]);

    items.unshift({ id: "first", label: "First" });
    expect(keysAt(0)).toEqual(["s:first", "s:renamed"]);
  });

  test("variable VirtualList gives back the layout of a list a render leaves out and keeps a shown list's", () => {
    const scope = {};
    let store: VariableListStore | undefined;
    const Probe = () => { store = variableStore(); return <Text>probe</Text>; };
    let items = Array.from({ length: 100_000 }, (_, index) => index);
    const list = (id: string) => (
      <VirtualList id={id} items={items} estimatedItemHeight={40} height={80} offset={0} overscan={0}
        keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{String(item)}</Text>} />
    );
    const render = (...ids: string[]) => compileTree(<Window><Probe />{ids.map(list)}</Window>, false, "auto", [], scope);

    render("shown", "removed").handlers.get("removed")?.onVirtualListLayout?.([{ key: "n:0", height: 100 }]);
    render("shown", "removed");
    const shown = store!.states.get("shown")!.layout;
    expect(shown?.rawKeys.length).toBe(100_000);
    expect(store!.states.get("removed")!.layout).toBeDefined();

    items = [...items];
    render("shown");
    expect(store!.states.get("removed")!.layout).toBeUndefined();
    expect(store!.states.get("removed")!.heights.get("n:0")).toBe(100);
    expect(store!.states.get("shown")!.layout).toBe(shown);

    compileTree(<Window><Text>none</Text></Window>, false, "auto", [], scope);
    expect(store!.states.get("shown")!.layout).toBeUndefined();
  });

  test("variable VirtualList renders 5 and \"5\" as two keys", () => {
    const keys = compileTree(
      <Window>
        <VirtualList id="mixed-list" items={[5, "5", 6]} estimatedItemHeight={40} height={80} offset={0} overscan={0}
          keyForItem={item => item} onScroll={() => {}} renderItem={item => <Text>{String(item)}</Text>} />
      </Window>,
    ).nodes.get("mixed-list")?.virtualList?.renderedKeys;
    expect(keys).toEqual(["n:5", "s:5"]);
  });

  // txiki.js indexes number keys apart from the Map used elsewhere, chosen when the module loads.
  for (const runtime of ["bun", "txiki"] as const) {
    test(`variable list keys index numbers apart from strings and reject duplicates (${runtime} index)`, async () => {
      const path = `./variable-list-state.ts?${runtime}`;
      if (runtime === "txiki") (globalThis as { tjs?: object }).tjs = {};
      let keys: typeof import("./variable-list-state");
      try {
        keys = await import(path);
      } finally {
        delete (globalThis as { tjs?: object }).tjs;
      }
      const state = { layout: undefined } as import("./variable-list-state").VariableListState;
      const layout = (items: (string | number)[]) => keys.itemLayout(state, items, item => item);

      const mixed = layout([5, "5", 0, Number.NaN, 1.5]);
      expect([5, "5", 0, -0, Number.NaN, 1.5, "1.5", "0"].map(key => keys.layoutIndex(mixed, keys.itemToken(key)))).toEqual([0, 1, 2, 2, 3, 4, undefined, undefined]);
      expect(keys.layoutIndex(mixed, "n:05")).toBeUndefined();

      // Past the integer range txiki keeps as properties, beside the strings they print as.
      const edges = [-1, -0.5, 2.5, 2 ** 31 - 1, 2 ** 31, -(2 ** 31), 1e21, Number.MAX_SAFE_INTEGER, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY];
      const wide = layout([...edges, ...edges.map(String)]);
      expect([...edges, ...edges.map(String)].map(key => keys.layoutIndex(wide, keys.itemToken(key)))).toEqual(edges.concat(edges).map((_, index) => index));
      expect(keys.layoutIndex(wide, keys.itemToken(2 ** 31 - 2))).toBeUndefined();

      // -0 and 0 are one key, as their tokens ("n:0") were before.
      for (const duplicated of [[5, 5], [0, -0], [-0, 0], [Number.NaN, Number.NaN], ["5", "5"], [-1, -1], [-0.5, -0.5], [2 ** 31, 2 ** 31], [1e21, 1e21], [Number.POSITIVE_INFINITY, Number.POSITIVE_INFINITY]]) {
        state.layout = undefined;
        expect(() => layout(duplicated)).toThrow("Variable VirtualList requires unique keyForItem values");
      }

      state.layout = undefined;
      layout([1, 2]);
      expect(() => layout([1, 2, 3, 1])).toThrow("Variable VirtualList requires unique keyForItem values");
      expect(() => layout([1, 2, -0.5, 2 ** 31, -0.5])).toThrow("Variable VirtualList requires unique keyForItem values");
      expect(() => layout([1, 2, 0, -0])).toThrow("Variable VirtualList requires unique keyForItem values");
      const appended = layout([1, 2, 3, "1", -0.5, 2 ** 31]);
      expect([1, 2, 3, "1", -0.5, 2 ** 31, "-0.5"].map(key => keys.layoutIndex(appended, keys.itemToken(key)))).toEqual([0, 1, 2, 3, 4, 5, undefined]);
    });
  }
});

describe("VirtualList type-ahead", () => {
  test("an item the list has not mounted is sent before the focus typing gives it, in a fixed or variable list", async () => {
    const items = Array.from({ length: 50 }, (_, index) => index === 40 ? "Zebra" : `item ${index}`);
    for (const variable of [false, true]) {
      let offset = 0;
      let document!: SceneDocument;
      let onEvent!: (event: NativeEvent) => void;
      const sent: NativeCommand[] = [];
      const bridge: NativeBridge = {
        start(initial, listener) { document = initial; onEvent = listener; listener({ type: "ready" }); },
        send(command) { sent.push(command); },
        join() {},
      };
      const common = {
        items, height: 80, overscan: 0, onScroll: (next: number) => { offset = next; },
        typeAheadLabel: (item: string) => item, itemFocusId: (item: string) => `v-${item}`,
        renderItem: (item: string) => <Pressable id={`v-${item}`}><Text>{item}</Text></Pressable>,
      };
      const renderer = await createTestRenderer(() => <Window>{variable
        ? <VirtualList id="v" {...common} offset={offset} estimatedItemHeight={40} keyForItem={item => item} />
        : <VirtualList id="v" {...common} offset={offset} itemHeight={40} />}</Window>, { bridge });
      try {
        const mounted = (command: unknown) => JSON.stringify(command).includes('"id":"v-Zebra"');
        expect(mounted(document.root)).toBe(false);
        onEvent({ type: "typeAhead", id: "v", query: "z", target: "v-item 0" });
        renderer.app.flush();
        const focusAt = sent.findIndex(command => command.type === "focus");
        expect(sent[focusAt]).toMatchObject({ type: "focus", id: "v-Zebra" });
        expect(sent.slice(0, focusAt).some(mounted)).toBe(true);
      } finally {
        renderer.close();
      }
    }
  });

  test("two lists over one items array each type ahead by their own label", async () => {
    const items = [{ name: "alpha", code: "x1" }, { name: "bravo", code: "y2" }];
    let onEvent!: (event: NativeEvent) => void;
    const sent: NativeCommand[] = [];
    const bridge: NativeBridge = {
      start(_initial, listener) { onEvent = listener; listener({ type: "ready" }); },
      send(command) { sent.push(command); },
      join() {},
    };
    type Item = (typeof items)[number];
    const list = (id: string, label: (item: Item) => string) => <VirtualList id={id} items={items} height={80} itemHeight={40}
      offset={0} overscan={0} onScroll={() => {}}
      typeAheadLabel={label} itemFocusId={(item: Item) => `${id}-${item.name}`}
      renderItem={(item: Item) => <Pressable id={`${id}-${item.name}`}><Text>{item.name}</Text></Pressable>} />;
    const renderer = await createTestRenderer(() => <Window>{list("a", item => item.name)}{list("b", item => item.code)}</Window>, { bridge });
    try {
      onEvent({ type: "typeAhead", id: "a", query: "b", target: "a-alpha" });
      renderer.app.flush();
      expect(sent.filter(command => command.type === "focus").at(-1)).toMatchObject({ id: "a-bravo" });
      onEvent({ type: "typeAhead", id: "b", query: "y", target: "b-alpha" });
      renderer.app.flush();
      expect(sent.filter(command => command.type === "focus").at(-1)).toMatchObject({ id: "b-bravo" });
    } finally {
      renderer.close();
    }
  });

  test("lists at the same place in two apps over one items array each type ahead by their own label", async () => {
    const items = [{ name: "alpha", code: "x1" }, { name: "bravo", code: "y2" }];
    type Item = (typeof items)[number];
    const open = async (label: (item: Item) => string) => {
      let onEvent!: (event: NativeEvent) => void;
      const sent: NativeCommand[] = [];
      const bridge: NativeBridge = {
        start(_initial, listener) { onEvent = listener; listener({ type: "ready" }); },
        send(command) { sent.push(command); },
        join() {},
      };
      const renderer = await createTestRenderer(() => <Window><VirtualList id="v" items={items} height={80} itemHeight={40}
        offset={0} overscan={0} onScroll={() => {}} typeAheadLabel={label} itemFocusId={(item: Item) => `v-${item.name}`}
        renderItem={(item: Item) => <Pressable id={`v-${item.name}`}><Text>{item.name}</Text></Pressable>} /></Window>, { bridge });
      const type = (query: string) => {
        onEvent({ type: "typeAhead", id: "v", query, target: "v-alpha" });
        renderer.app.flush();
        return sent.filter(command => command.type === "focus").at(-1);
      };
      return { renderer, type };
    };
    const byName = await open(item => item.name);
    const byCode = await open(item => item.code);
    try {
      expect(byName.type("b")).toMatchObject({ id: "v-bravo" });
      expect(byCode.type("y")).toMatchObject({ id: "v-bravo" });
    } finally {
      byName.renderer.close();
      byCode.renderer.close();
    }
  });

  test("a key reads no item's name a second time while the items stay, and asks only mounted items for their focus id", async () => {
    const items = Array.from({ length: 100_000 }, (_, index) => `item ${index}`);
    let labels = 0;
    let focusIds = 0;
    let onEvent!: (event: NativeEvent) => void;
    const bridge: NativeBridge = { start(_initial, listener) { onEvent = listener; listener({ type: "ready" }); }, send() {}, join() {} };
    const renderer = await createTestRenderer(() => <Window>
      <VirtualList id="v" items={items} itemHeight={40} height={80} offset={0} overscan={0} onScroll={() => {}}
        typeAheadLabel={item => { labels++; return item; }} itemFocusId={item => { focusIds++; return `v-${item}`; }}
        renderItem={item => <Pressable id={`v-${item}`}><Text>{item}</Text></Pressable>} />
    </Window>, { bridge });
    try {
      for (const query of ["q", "qu", "qua"]) {
        focusIds = 0;
        onEvent({ type: "typeAhead", id: "v", query, target: "v-item 0" });
        expect(focusIds).toBeLessThanOrEqual(3);
        renderer.app.flush();
      }
      expect(labels).toBe(items.length);
    } finally {
      renderer.close();
    }
  });
});
