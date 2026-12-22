import { describe, expect, test } from "bun:test";
import { Window, Text, View } from "./components";
import { createApp } from "./app";
import { compileTree, diffTreeMutations } from "./reconciler";
import { signal } from "./signal";
import { store } from "./store";
import type { NativeBridge } from "./bridge";
import type { LayoutBox, NativeCommand, NativeEvent, SceneDocument } from "./protocol";

class SyncBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void { onEvent({ type: "ready" }); }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    this.send(command);
    if (command.type === "layout") return { type: "layout", requestId: command.requestId, boxes: { label: { width: 50, height: 20, x: 1, y: 2, borderWidth: 50, borderHeight: 20 } } };
    if (command.type === "selection") return { type: "selection", requestId: command.requestId, target: "field", anchor: 1, focus: 3 };
    return undefined;
  }
}

/** Native as the app sees it: applies what it is sent in order and measures nodes by the widths that reached it. */
class MeasuringBridge implements NativeBridge {
  private readonly widths = new Map<string, number>();
  private listener?: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    this.apply(document.root);
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    if (command.type !== "layout") { this.apply(JSON.parse(JSON.stringify(command))); return; }
    const answer = this.measure(command.requestId, command.ids);
    queueMicrotask(() => this.listener?.(answer));
  }
  join(): void {}
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    return command.type === "layout" ? this.measure(command.requestId, command.ids) : undefined;
  }
  private measure(requestId: string, ids: string[]): NativeEvent {
    const boxes: Record<string, LayoutBox> = {};
    for (const id of ids) {
      const width = this.widths.get(id) ?? 0;
      boxes[id] = { x: 0, y: 0, width, height: 10, borderWidth: width, borderHeight: 10 };
    }
    return { type: "layout", requestId, boxes };
  }
  private apply(value: unknown): void {
    if (Array.isArray(value)) { for (const item of value) this.apply(item); return; }
    if (!value || typeof value !== "object") return;
    const node = value as { id?: unknown; style?: { width?: unknown } };
    if (typeof node.id === "string" && typeof node.style?.width === "number") this.widths.set(node.id, node.style.width);
    for (const item of Object.values(value)) this.apply(item);
  }
}

describe("synchronous native requests", () => {
  // A store write queues its update only when the store notifies, and signals set their nodes
  // in a microtask: the layout went out before either and measured the box as it was.
  test("layout and layoutAsync measure a signal or store change made just before them", async () => {
    const bridge = new MeasuringBridge();
    const width = signal(100);
    const state = store({ width: 100 });
    const app = createApp(() => (
      <Window>
        <View id="bound" style={{ width, height: 10 }} />
        <View id="stored" style={{ width: state.width, height: 10 }} />
      </Window>
    ), { bridge });
    await app.ready;
    width.value = 200;
    expect(app.layout(["bound"])?.bound?.width).toBe(200);
    state.width = 200;
    expect(app.layout(["stored"])?.stored?.width).toBe(200);
    width.value = 300;
    state.width = 300;
    const boxes = await app.layoutAsync(["bound", "stored"]);
    expect([boxes?.bound?.width, boxes?.stored?.width]).toEqual([300, 300]);
    app.close();
  });

  // With a store write pending, layout rendered that write inside the render asking it: the view ran inside itself.
  test("layout called while the view renders does not render inside it", async () => {
    const bridge = new MeasuringBridge();
    const state = store({ width: 10 });
    let measure = false, depth = 0, deepest = 0;
    const app = createApp(() => {
      deepest = Math.max(deepest, ++depth);
      try {
        if (measure) { measure = false; app.layout(["box"]); }
        return <Window><View id="box" style={{ width: state.width, height: 10 }} /></Window>;
      } finally {
        depth--;
      }
    }, { bridge });
    await app.ready;
    measure = true;
    app.update();
    state.width = 20;
    await new Promise(resolve => setTimeout(resolve, 0));
    expect(deepest).toBe(1);
    expect(app.layout(["box"])?.box?.width).toBe(20);
    app.close();
  });

  test("layout renders a queued update first, then asks native", async () => {
    const bridge = new SyncBridge();
    let text = "a";
    const app = createApp(() => <Window><Text id="label">{text}</Text></Window>, { bridge });
    await app.ready;
    text = "b";
    app.update();
    const boxes = app.layout(["label"]);
    expect(boxes?.label?.width).toBe(50);
    const types = bridge.commands.map(command => command.type);
    expect(types.indexOf("layout")).toBeGreaterThan(types.findIndex(type => type === "patch" || type === "mutate"));
    // The update was rendered once: the queued microtask finds nothing left.
    const before = bridge.commands.length;
    await Promise.resolve();
    expect(bridge.commands.length).toBe(before);
    expect(app.textSelection()).toEqual({ id: "field", anchor: 1, focus: 3 });
    app.close();
  });

  test("bridges without requestSync answer undefined without rendering early", async () => {
    const bridge = new SyncBridge();
    (bridge as { requestSync?: unknown }).requestSync = undefined;
    const app = createApp(() => <Window><Text id="label">x</Text></Window>, { bridge });
    await app.ready;
    app.update();
    expect(app.layout(["label"])).toBeUndefined();
    expect(bridge.commands.length).toBe(0);
    app.close();
  });

  test("a change of runs alone (same text) is sent to native", () => {
    const view = (bold: boolean) => compileTree(<Window><Text id="t">plain {bold ? <strong>word</strong> : "word"}</Text></Window>);
    const mutations = diffTreeMutations(view(false), view(true));
    expect(JSON.stringify(mutations)).toContain("fontWeight");
  });
});
