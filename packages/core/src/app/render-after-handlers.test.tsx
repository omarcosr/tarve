import { describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { createApp } from "../app";
import type { NativeBridge } from "../bridge";
import { Button, Input, Pressable, Text, Window } from "../components";
import { currentRenderScope, requestFocus } from "../render-scope";
import { Select } from "../select";
import { signal } from "../signal";
import { store } from "../store";
import type { AppOptions } from "./types";
import type { VNode } from "../jsx-runtime";

class RecordingBridge implements NativeBridge {
  readonly sent: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.sent.push(command); }
  join(): void {}
  emit(event: NativeEvent & { window?: string }): void { this.listener?.(event); }
}

const EMPTY_PATCH: NativeCommand = { type: "patch", nodes: [] };
/** Every microtask (renders, signal flushes, store batches) has run. */
const settled = () => new Promise<void>(resolve => setTimeout(resolve, 0));

/** An app whose view counts its runs, started and with its first commands cleared. */
async function counted(body: () => VNode, options: AppOptions = {}) {
  const bridge = new RecordingBridge();
  const counter = { renders: 0 };
  const app = createApp(() => { counter.renders++; return body(); }, { ...options, bridge });
  await app.ready;
  await settled();
  counter.renders = 0;
  bridge.sent.length = 0;
  return { app, bridge, counter };
}

describe("renderAfterHandlers: false", () => {
  test("a hover or click handler that changes nothing does not run the view again", async () => {
    let hovered = 0, clicked = 0;
    const { app, bridge, counter } = await counted(() => (
      <Window>
        <Pressable id="icon" onHover={() => { hovered++; }} onClick={() => { clicked++; }}><Text>icon</Text></Pressable>
      </Window>
    ), { renderAfterHandlers: false });
    bridge.emit({ type: "hover", id: "icon", entered: true });
    bridge.emit({ type: "hover", id: "icon", entered: false });
    bridge.emit({ type: "click", id: "icon" });
    await settled();
    expect([hovered, clicked]).toEqual([2, 1]);
    expect(counter.renders).toBe(0);
    expect(bridge.sent).toEqual([]);
    app.close();
  });

  test("by default the same handler renders the view again", async () => {
    const { app, bridge, counter } = await counted(() => (
      <Window>
        <Pressable id="icon" onHover={() => {}}><Text>icon</Text></Pressable>
      </Window>
    ));
    bridge.emit({ type: "hover", id: "icon", entered: true });
    await settled();
    expect(counter.renders).toBe(1);
    app.close();
  });

  test("a store write inside a handler renders once", async () => {
    const state = store({ count: 0 });
    const { app, bridge, counter } = await counted(() => (
      <Window>
        <Button id="add" onClick={() => { state.count++; state.count++; }}>{`count ${state.count}`}</Button>
      </Window>
    ), { renderAfterHandlers: false });
    bridge.emit({ type: "click", id: "add" });
    await settled();
    expect(counter.renders).toBe(1);
    expect(JSON.stringify(bridge.sent)).toContain("count 2");
    app.close();
  });

  test("a signal write inside a handler sets its node without running the view", async () => {
    const label = signal("idle");
    const { app, bridge, counter } = await counted(() => (
      <Window>
        <Pressable id="icon" onHover={(entered: boolean) => { label.value = entered ? "over" : "idle"; }}><Text id="label">{label}</Text></Pressable>
      </Window>
    ), { renderAfterHandlers: false });
    bridge.emit({ type: "hover", id: "icon", entered: true });
    await settled();
    expect(counter.renders).toBe(0);
    expect(bridge.sent.map(command => command.type)).toEqual(["setNodes"]);
    expect(JSON.stringify(bridge.sent)).toContain("over");
    app.close();
  });

  test("a controlled input shows the value its handler kept", async () => {
    let text = "a";
    const { app, bridge } = await counted(() => (
      <Window>
        <Input id="field" value={text} onChange={value => { text = value.toUpperCase(); }} />
      </Window>
    ), { renderAfterHandlers: false });
    bridge.emit({ type: "change", id: "field", value: "ab" });
    await settled();
    expect(text).toBe("AB");
    expect(JSON.stringify(bridge.sent)).toContain(`"AB"`);
    app.close();
  });

  test("an uncontrolled Select still opens on a click", async () => {
    const { app, bridge, counter } = await counted(() => (
      <Window>
        <Select id="fruit" options={[{ value: "apple", label: "Apple" }, { value: "pear", label: "Pear" }]} />
      </Window>
    ), { renderAfterHandlers: false });
    bridge.emit({ type: "click", id: "fruit-trigger" });
    await settled();
    expect(counter.renders).toBe(1);
    expect(JSON.stringify(bridge.sent)).toContain("Pear");
    app.close();
  });

  test("a focus a component asks for in a handler is applied", async () => {
    function Fields() {
      const scope = currentRenderScope();
      return (
        <Window>
          <Button id="first" onClick={() => requestFocus(scope, "second")}>first</Button>
          <Button id="second">second</Button>
        </Window>
      );
    }
    const { app, bridge } = await counted(Fields, { renderAfterHandlers: false });
    bridge.emit({ type: "click", id: "first" });
    await settled();
    expect(bridge.sent).toContainEqual({ type: "focus", id: "second" });
    app.close();
  });

  test("a held input whose handler changes nothing is answered with an empty patch", async () => {
    const { app, bridge, counter } = await counted(() => (
      <Window><Button id="noop" onClick={() => {}}>Same</Button></Window>
    ), { renderAfterHandlers: false });
    bridge.emit({ type: "click", id: "noop", held: true, heldAt: Date.now() });
    await settled();
    expect(counter.renders).toBe(0);
    expect(bridge.sent).toEqual([EMPTY_PATCH]);
    app.close();
  });

  test("a hotkey handler that changes nothing does not run the view again", async () => {
    let pressed = 0;
    const { app, bridge, counter } = await counted(() => <Window><Text>x</Text></Window>, { renderAfterHandlers: false });
    app.registerHotkey("Ctrl+K", () => { pressed++; });
    bridge.sent.length = 0;
    bridge.emit({ type: "shortcut", shortcut: "Ctrl+K" });
    await settled();
    expect(pressed).toBe(1);
    expect(counter.renders).toBe(0);
    app.close();
  });

  test("F10 closes the drawn menu bar's open menu, which a click then opens again", async () => {
    const { app, bridge } = await counted(() => <Window><Text>x</Text></Window>, { renderAfterHandlers: false });
    app.menuBar([{ label: "&File", items: [{ id: "open", label: "&Open" }] }]);
    await settled();
    const menu = "tarve-menubar-content-0";
    const removed = JSON.stringify({ type: "remove", id: menu });
    const sent = async () => { await settled(); return JSON.stringify(bridge.sent.splice(0)); };
    bridge.emit({ type: "click", id: "tarve-menubar-menu-0" });
    expect(await sent()).toContain(`"id":"${menu}"`);
    bridge.emit({ type: "shortcut", shortcut: "F10" });
    expect(await sent()).toContain(removed);
    bridge.emit({ type: "click", id: "tarve-menubar-menu-0" });
    const reopened = await sent();
    expect(reopened).toContain(`"id":"${menu}"`);
    expect(reopened).not.toContain(removed);
    app.close();
  });

  test("a window opened with openWindow takes the opener's", async () => {
    const { app, bridge } = await counted(() => <Window><Text>main</Text></Window>, { renderAfterHandlers: false });
    let renders = 0;
    const child = app.openWindow(() => { renders++; return <Window><Pressable id="tip" onHover={() => {}}><Text>tip</Text></Pressable></Window>; }, { id: "flyout" });
    bridge.emit({ type: "ready", window: "flyout" });
    await child.ready;
    await settled();
    renders = 0;
    bridge.emit({ type: "hover", id: "tip", entered: true, window: "flyout" });
    await settled();
    expect(renders).toBe(0);
    app.close();
  });
});
