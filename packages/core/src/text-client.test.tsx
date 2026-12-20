import { describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { View, Window } from "./components";
import { createApp } from "./app";
import { compileTree } from "./reconciler";
import { layoutText, textLayoutHandle } from "./text-layout";
import { nativePath } from "./bridge/runtime";
import type { CompositionEvent, TextCommandEvent, TextInputEvent, TextKeyEvent } from "./jsx-runtime";
import type { NativeBridge } from "./bridge";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";

// Unit-test jobs run before `build:native`; the layouts come from the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

class ClientBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  emit: (event: NativeEvent) => void = () => {};
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.emit = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
}

function node(document: SceneDocument, id: string): NativeNode {
  const find = (n: NativeNode): NativeNode | undefined => n.id === id ? n : n.children.map(find).find(Boolean);
  const found = find(document.root);
  if (!found) throw new Error(`no node ${id}`);
  return found;
}

describe("text clients", () => {
  test("textClient makes a View a focusable text client; a View without it carries nothing of it", () => {
    const { document } = compileTree(
      <Window>
        <View id="editor" textClient={{ caret: { x: 4, y: 2, width: 1, height: 18 }, tab: true, multiline: true, value: "ab", selection: { anchor: 0, focus: 2 } }} />
        <View id="plain" />
      </Window>,
    );
    expect(node(document, "editor")).toMatchObject({
      focusTarget: true,
      textClient: { caret: { x: 4, y: 2, width: 1, height: 18 }, tab: true, multiline: true, value: "ab", selection: { anchor: 0, focus: 2 } },
    });
    const plain = node(document, "plain");
    expect("textClient" in plain).toBe(false);
    expect("focusTarget" in plain).toBe(false);
  });

  test("a moved caret sends the new textClient, an unchanged one nothing", async () => {
    const bridge = new ClientBridge();
    let x = 4;
    const app = createApp(() => <Window><View id="editor" textClient={{ caret: { x, y: 0, width: 1, height: 16 } }} /></Window>, { bridge });
    await app.ready;
    bridge.commands.length = 0;
    app.update();
    app.flush();
    expect(JSON.stringify(bridge.commands)).not.toContain("textClient");
    x = 12;
    app.update();
    app.flush();
    expect(JSON.stringify(bridge.commands)).toContain('"x":12');
    app.close();
  });

  test("typing, the IME's composition and editing commands reach the client's handlers", async () => {
    const bridge = new ClientBridge();
    const seen: unknown[] = [];
    const app = createApp(() => (
      <Window>
        <View id="editor" textClient={{}}
          onTextInput={(event: TextInputEvent) => seen.push(["input", event])}
          onComposition={(event: CompositionEvent) => seen.push(["composition", event])}
          onTextCommand={(event: TextCommandEvent) => seen.push(["command", event])} />
      </Window>
    ), { bridge });
    await app.ready;
    bridge.emit({ type: "composition", id: "editor", text: "にほ", cursor: [1, 2] });
    bridge.emit({ type: "composition", id: "editor", text: "", cursor: null });
    bridge.emit({ type: "textInput", id: "editor", text: "日本" });
    bridge.emit({ type: "textCommand", id: "editor", command: "moveWordLeft", extend: true });
    bridge.emit({ type: "textCommand", id: "editor", command: "paste", extend: false, text: "x\ny" });
    bridge.emit({ type: "textCommand", id: "editor", command: "setSelection", extend: false, anchor: 1, focus: 3 });
    expect(seen).toEqual([
      ["composition", { text: "にほ", cursor: { start: 1, end: 2 } }],
      ["composition", { text: "", cursor: null }],
      ["input", { text: "日本" }],
      ["command", { command: "moveWordLeft", extend: true }],
      ["command", { command: "paste", extend: false, text: "x\ny" }],
      ["command", { command: "setSelection", extend: false, selection: { anchor: 1, focus: 3 } }],
    ]);
    app.close();
  });

  test("a text input or composition with a range says what it replaces, in document offsets", async () => {
    const bridge = new ClientBridge();
    const seen: unknown[] = [];
    const app = createApp(() => (
      <Window>
        <View id="editor" textClient={{}}
          onTextInput={(event: TextInputEvent) => seen.push(event)}
          onComposition={(event: CompositionEvent) => seen.push(event)} />
      </Window>
    ), { bridge });
    await app.ready;
    bridge.emit({ type: "composition", id: "editor", text: "the", cursor: [3, 3], range: [10, 13] });
    bridge.emit({ type: "textInput", id: "editor", text: "then", range: [10, 13] });
    expect(seen).toEqual([
      { text: "the", cursor: { start: 3, end: 3 }, range: { start: 10, end: 13 } },
      { text: "then", range: { start: 10, end: 13 } },
    ]);
    app.close();
  });

  test("a client taking raw keys hears each key going down and up as it came", async () => {
    const bridge = new ClientBridge();
    const seen: TextKeyEvent[] = [];
    const app = createApp(() => (
      <Window><View id="term" textClient={{ keys: "raw" }} onTextKey={(event: TextKeyEvent) => seen.push(event)} /></Window>
    ), { bridge });
    await app.ready;
    bridge.emit({ type: "textKey", id: "term", phase: "down", key: "a", code: "KeyA", text: "a", repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false });
    bridge.emit({ type: "textKey", id: "term", phase: "down", key: "F5", code: "F5", repeat: true, ctrlKey: true, altKey: false, shiftKey: true, metaKey: false });
    bridge.emit({ type: "textKey", id: "term", phase: "up", key: "a", code: "KeyA", repeat: false, ctrlKey: false, altKey: true, shiftKey: false, metaKey: true });
    expect(seen).toEqual([
      { phase: "down", key: "a", code: "KeyA", text: "a", repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false },
      { phase: "down", key: "F5", code: "F5", repeat: true, ctrlKey: true, altKey: false, shiftKey: true, metaKey: false },
      { phase: "up", key: "a", code: "KeyA", repeat: false, ctrlKey: false, altKey: true, shiftKey: false, metaKey: true },
    ]);
    app.close();
  });

  test("while a client takes raw keys the menu bar's F10 and Alt access keys open nothing, and hotkeys and accelerators still run", async () => {
    const bridge = new ClientBridge();
    const app = createApp(() => <Window><View id="term" textClient={{ keys: "raw" }} /></Window>, { bridge });
    await app.ready;
    const ran: string[] = [];
    app.registerHotkey("Ctrl+K", () => ran.push("hotkey"));
    app.menuBar([{ label: "&File", items: [{ id: "save", label: "&Save", accelerator: "Ctrl+S", onSelect: () => ran.push("save") }] }]);
    expect(bridge.commands.filter(command => command.type === "hotkey")).toEqual([
      { type: "hotkey", shortcut: "Ctrl+K", registered: true },
      { type: "hotkey", shortcut: "Ctrl+S", registered: true },
      { type: "hotkey", shortcut: "F10", registered: true, menuKey: true },
      { type: "hotkey", shortcut: "Alt+F", registered: true, menuKey: true },
    ]);
    const focused = async (): Promise<string[]> => {
      app.flush();
      await Promise.resolve();
      return bridge.commands.flatMap(command => command.type === "focus" ? [command.id] : []);
    };
    for (const shortcut of ["F10", "Alt+F", "Ctrl+S", "Ctrl+K"]) bridge.emit({ type: "shortcut", shortcut, rawKeys: true });
    expect(await focused()).toEqual([]);
    expect(ran).toEqual(["save", "hotkey"]);
    bridge.emit({ type: "shortcut", shortcut: "F10" });
    expect(await focused()).toEqual(["tarve-menubar-menu-0"]);
    app.close();
  });

  test("the app commits or cancels the IME's composition", async () => {
    const bridge = new ClientBridge();
    const app = createApp(() => <Window><View id="editor" textClient={{}} /></Window>, { bridge });
    await app.ready;
    bridge.commands.length = 0;
    app.commitComposition();
    app.cancelComposition();
    app.flush();
    expect(bridge.commands.filter(command => command.type === "endComposition")).toEqual([
      { type: "endComposition", commit: true },
      { type: "endComposition", commit: false },
    ]);
    app.close();
  });

  test.skipIf(!hasNative)("a client's lines name the native layouts they are drawn from, and its window its place in the document", () => {
    const first = layoutText("ab", { style: { whiteSpace: "pre" } });
    const second = layoutText("cd", { style: { whiteSpace: "pre" } });
    const { document } = compileTree(
      <Window>
        <View id="editor" textClient={{ value: "ab\ncd", valueOffset: 40, documentLength: 90, lines: [{ layout: first, x: 4, y: 2 }, { layout: second, x: 4, y: 20 }] }} />
      </Window>,
    );
    const handles = [textLayoutHandle(first), textLayoutHandle(second)];
    expect(handles[0]).toBeGreaterThan(0);
    expect(handles[1]).not.toBe(handles[0]);
    expect(node(document, "editor").textClient).toEqual({
      value: "ab\ncd", valueOffset: 40, documentLength: 90,
      lines: [{ layout: handles[0]!, x: 4, y: 2 }, { layout: handles[1]!, x: 4, y: 20 }],
    });
    first.free();
    second.free();
  });
});
