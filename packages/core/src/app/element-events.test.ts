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
  test("onContextMenu gets the position and keeps the built-in menu shut only when it calls preventDefault", () => {
    const seen: unknown[] = [];
    let prevent = false;
    const { dispatch, calls } = harness({ box: { onContextMenu: event => {
      seen.push([event.x, event.y, event.defaultPrevented]);
      if (prevent) event.preventDefault();
      seen.push(event.defaultPrevented);
    } } });
    expect(dispatch({ type: "context", id: "box", x: 3, y: 4, seq: 1 })).toEqual({ handled: true, succeeded: true, consumed: false });
    prevent = true;
    expect(dispatch({ type: "context", id: "box", x: 5, y: 6, seq: 2 })).toEqual({ handled: true, succeeded: true, consumed: true });
    expect(seen).toEqual([[3, 4, false], false, [5, 6, false], true]);
    expect(calls).toEqual(["context@box", "context@box"]);
    expect(dispatch({ type: "context", id: "other", x: 0, y: 0 })).toEqual({ handled: false, succeeded: true });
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

  test("imageLoad runs onLoad with the source and its natural size", () => {
    const seen: unknown[] = [];
    const { dispatch, calls } = harness({ img: { onLoad: event => { seen.push(event); } } });
    expect(dispatch({ type: "imageLoad", id: "img", src: "https://example.com/7/3/2.png", width: 256, height: 256 })).toEqual({ handled: true, succeeded: true });
    expect(calls).toEqual(["imageLoad@img"]);
    expect(seen).toEqual([{ src: "https://example.com/7/3/2.png", width: 256, height: 256 }]);
  });

  test("pointer events give their handlers the pointer's details, with clickCount as detail", () => {
    const seen: unknown[] = [];
    const detail = {
      x: 4, y: 5, windowX: 104, windowY: 205, button: 2, clickCount: 2, pointerType: "pen" as const,
      pressure: 0.25, tiltX: 10, tiltY: -5, twist: 90, ctrlKey: true, altKey: false, shiftKey: true, metaKey: false,
    };
    const { dispatch, calls } = harness({ pad: {
      onPointerDown: event => { seen.push(["down", event]); },
      onPointerUp: event => { seen.push(["up", event.button]); },
      onPointerCancel: event => { seen.push(["cancel", event.pointerType]); },
      onDoubleClick: event => { seen.push(["double", event.clickCount]); },
      onClick: event => { seen.push(["click", event?.detail]); },
    } });
    expect(dispatch({ type: "pointerDown", id: "pad", ...detail })).toEqual({ handled: true, succeeded: true });
    dispatch({ type: "pointerUp", id: "pad", ...detail });
    dispatch({ type: "click", id: "pad", ...detail });
    dispatch({ type: "doubleClick", id: "pad", ...detail });
    dispatch({ type: "pointerCancel", id: "pad", ...detail });
    expect(seen).toEqual([["down", { ...detail, detail: 2 }], ["up", 2], ["click", 2], ["double", 2], ["cancel", "pen"]]);
    expect(calls).toEqual(["pointerDown@pad", "pointerUp@pad", "click@pad", "doubleClick@pad", "pointerCancel@pad"]);
  });

  test("a click without pointer details (keyboard, assistive technology) has clickCount 0 and no pointer type", () => {
    const seen: unknown[] = [];
    const { dispatch } = harness({ ok: { onClick: event => { seen.push([event?.clickCount, event?.detail, event?.pointerType, event?.button]); } } });
    dispatch({ type: "click", id: "ok" });
    expect(seen).toEqual([[0, 0, "", 0]]);
  });

  test("a hit instance's click still gives its index", () => {
    const seen: unknown[] = [];
    const { dispatch } = harness({ grid: { onClick: (index: unknown) => { seen.push(index); } } as Handlers });
    dispatch({ type: "click", id: "grid", index: 7, clickCount: 1 });
    expect(seen).toEqual([7]);
  });

  test("onWheel gets the deltas and consumes the turn only when it calls preventDefault", () => {
    const seen: unknown[] = [];
    let prevent = false;
    const { dispatch } = harness({ canvas: { onWheel: event => {
      seen.push([event.deltaX, event.deltaY, event.x, event.pointerType, event.defaultPrevented]);
      if (prevent) event.preventDefault();
      seen.push(event.defaultPrevented);
    } } });
    const wheel = {
      type: "wheel" as const, id: "canvas", seq: 1, deltaX: 0, deltaY: 48, x: 3, y: 4, windowX: 3, windowY: 4, button: 0, clickCount: 0,
      pointerType: "mouse" as const, pressure: 0, tiltX: 0, tiltY: 0, twist: 0, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false,
    };
    expect(dispatch(wheel)).toEqual({ handled: true, succeeded: true, consumed: false });
    prevent = true;
    expect(dispatch({ ...wheel, seq: 2, deltaX: -12 })).toEqual({ handled: true, succeeded: true, consumed: true });
    expect(seen).toEqual([[0, 48, 3, "mouse", false], false, [-12, 48, 3, "mouse", false], true]);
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
