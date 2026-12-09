import { describe, expect, test } from "bun:test";
import { Column, Pressable, Text, Window } from "../components";
import { jsx } from "../jsx-runtime";
import { memo } from "../memo";
import { compileTree, invalidateMemos, type Handlers } from "../reconciler";
import { createElementDispatcher, type ElementEvent, type InvokeHandler } from "./element-events";

function harness(table: Record<string, Handlers>) {
  const calls: string[] = [];
  const invoke: InvokeHandler = (event, targetId, handler, ...args) => {
    calls.push(`${event}@${targetId}`);
    try { handler(...args); return true; } catch { return false; }
  };
  const dispatch = createElementDispatcher(invoke, id => table[id], () => {});
  return { calls, dispatch: (event: ElementEvent) => dispatch(event, table[event.id]) };
}

describe("createElementDispatcher", () => {
  test("routes an event to the node's handler with its payload", () => {
    const seen: unknown[] = [];
    const { dispatch, calls } = harness({ box: { onContextMenu: position => { seen.push(position); } } });
    expect(dispatch({ type: "context", id: "box", x: 3, y: 4 })).toEqual({ handled: true, succeeded: true });
    expect(seen).toEqual([{ x: 3, y: 4 }]);
    expect(calls).toEqual(["context@box"]);
  });

  test("surface events run onSurface with the panel handle and pixel size", () => {
    const seen: unknown[] = [];
    const { dispatch, calls } = harness({ player: { onSurface: event => { seen.push(event); } } });
    dispatch({ type: "surface", id: "player", event: "ready", width: 640, height: 360, scale: 1.5, handle: "123456", handleType: "ISwapChainPanelNative" });
    dispatch({ type: "surface", id: "player", event: "resize", width: 800, height: 450, scale: 1.5 });
    expect(seen).toEqual([{ type: "ready", width: 640, height: 360, scale: 1.5, handle: "123456", handleType: "ISwapChainPanelNative" }, { type: "resize", width: 800, height: 450, scale: 1.5 }]);
    expect(calls).toEqual(["surface@player", "surface@player"]);
  });

  test("longPress runs onLongPress", () => {
    let held = 0;
    const { dispatch, calls } = harness({ mic: { onLongPress: () => { held++; } } });
    expect(dispatch({ type: "longPress", id: "mic" })).toEqual({ handled: true, succeeded: true });
    expect(held).toBe(1);
    expect(calls).toEqual(["longPress@mic"]);
  });


  test("pinch runs onPinch with its phase, scale and midpoint", () => {
    const seen: unknown[] = [];
    const { dispatch } = harness({ map: { onPinch: event => { seen.push(event); } } });
    expect(dispatch({ type: "pinch", id: "map", phase: "move", scale: 1.5, x: 10, y: 20 })).toEqual({ handled: true, succeeded: true });
    expect(seen).toEqual([{ phase: "move", scale: 1.5, x: 10, y: 20 }]);
  });

  test("imageError runs onError with the source and message", () => {
    const seen: unknown[] = [];
    const { dispatch, calls } = harness({ img: { onError: event => { seen.push(event); } } });
    expect(dispatch({ type: "imageError", id: "img", src: "a.png", message: "missing" })).toEqual({ handled: true, succeeded: true });
    expect(calls).toEqual(["imageError@img"]);
    expect(seen).toEqual([{ src: "a.png", message: "missing" }]);
  });

  test("an event without a handler is not handled", () => {
    const { dispatch } = harness({ box: {} });
    expect(dispatch({ type: "click", id: "box" })).toEqual({ handled: false, succeeded: true });
  });

  test("a throwing handler fails the dispatch", () => {
    const { dispatch } = harness({ box: { onClick: () => { throw new Error("boom"); } } });
    expect(dispatch({ type: "click", id: "box" })).toEqual({ handled: true, succeeded: false });
  });

  test("scroll feeds both onScroll and onScrollPosition", () => {
    const seen: unknown[] = [];
    const { dispatch } = harness({ list: {
      onScroll: (offset, max, info) => { seen.push(["scroll", offset, max, info.source]); },
      onScrollPosition: position => { seen.push(["position", position.y, position.maxY]); },
    } });
    dispatch({ type: "scroll", id: "list", offset: 10, max: 100 } as ElementEvent);
    expect(seen).toEqual([["scroll", 10, 100, "user"], ["position", 10, 100]]);
  });

  test("a drag enters and leaves drop targets as the pointer moves", () => {
    const log: string[] = [];
    const { dispatch } = harness({
      card: { onDragStart: () => { log.push("start"); }, onDragEnd: event => { log.push(`end:${event.target}:${event.cancelled}`); } },
      a: { onDragEnter: source => { log.push(`enter a from ${source}`); }, onDragLeave: () => { log.push("leave a"); } },
      b: { onDrop: event => { log.push(`drop b at ${event.x},${event.y}`); } },
    });
    dispatch({ type: "dragStart", id: "card", x: 0, y: 0 });
    dispatch({ type: "dragMove", id: "card", x: 1, y: 1, over: "a" });
    dispatch({ type: "dragMove", id: "card", x: 2, y: 2, over: "b" });
    dispatch({ type: "drop", id: "card", target: "b", x: 3, y: 3 });
    expect(log).toEqual(["start", "enter a from card", "leave a", "drop b at 3,3", "end:b:false"]);
  });

  test("a cancelled drag leaves the hovered target and ends cancelled", () => {
    const log: string[] = [];
    const { dispatch } = harness({
      card: { onDragEnd: event => { log.push(`end:${event.target}:${event.cancelled}`); } },
      a: { onDragLeave: () => { log.push("leave a"); } },
    });
    dispatch({ type: "dragStart", id: "card", x: 0, y: 0 });
    dispatch({ type: "dragMove", id: "card", x: 1, y: 1, over: "a" });
    dispatch({ type: "dragCancel", id: "card" } as ElementEvent);
    expect(log).toEqual(["leave a", "end:null:true"]);
  });

  test("a drag source removed or re-keyed mid-drag still gets its onDragEnd", () => {
    const log: string[] = [];
    const table: Record<string, Handlers> = {
      card: { onDragMove: event => { log.push(`move ${event.x}`); }, onDragEnd: event => { log.push(`end:${event.target}:${event.cancelled}`); } },
    };
    const { dispatch } = harness(table);
    dispatch({ type: "dragStart", id: "card", x: 0, y: 0 });
    // A render dropped the node: its id has no handlers any more.
    delete table.card;
    dispatch({ type: "dragMove", id: "card", x: 5, y: 5, over: null });
    dispatch({ type: "drop", id: "card", target: null, x: 6, y: 6 });
    expect(log).toEqual(["move 5", "end:null:false"]);
    log.length = 0;
    table.card = { onDragEnd: () => { log.push("end"); } };
    dispatch({ type: "dragStart", id: "card", x: 0, y: 0 });
    delete table.card;
    dispatch({ type: "dragCancel", id: "card" } as ElementEvent);
    expect(log).toEqual(["end"]);
  });

  test("drag enter and drop handlers inside a memoized subtree re-render it", () => {
    let state = "idle";
    const Slot = memo(() => jsx(Column, {
      id: "slot",
      onDragEnter: (source: string) => { state = `over ${source}`; },
      onDrop: ({ source }: { source: string }) => { state = `dropped ${source}`; },
      children: jsx(Text, { id: "label", children: state }),
    }));
    const scope = {};
    const view = () => jsx(Window, { title: "d", children: [jsx(Pressable, { id: "card", draggable: true }), jsx(Slot, {})] });
    let tree = compileTree(view(), false, "auto", [], scope);
    const dispatch = createElementDispatcher((_event, _target, handler, ...args) => { handler(...args); return true; }, id => tree.handlers.get(id), id => invalidateMemos(scope, id));
    dispatch({ type: "dragStart", id: "card", x: 0, y: 0 }, tree.handlers.get("card"));
    dispatch({ type: "dragMove", id: "card", x: 1, y: 1, over: "slot" }, tree.handlers.get("card"));
    tree = compileTree(view(), false, "auto", [], scope);
    expect(tree.nodes.get("label")!.text).toBe("over card");
    dispatch({ type: "drop", id: "card", target: "slot", x: 2, y: 2 }, tree.handlers.get("card"));
    tree = compileTree(view(), false, "auto", [], scope);
    expect(tree.nodes.get("label")!.text).toBe("dropped card");
  });

  test("onSize carries the content box and the border box", () => {
    const seen: unknown[] = [];
    const { dispatch } = harness({ box: { onSize: size => { seen.push(size); } } });
    dispatch({ type: "size", id: "box", width: 80, height: 20, x: 0, y: 0, borderWidth: 100, borderHeight: 40 });
    expect(seen).toEqual([{ width: 80, height: 20, borderBox: { width: 100, height: 40 } }]);
  });
});
