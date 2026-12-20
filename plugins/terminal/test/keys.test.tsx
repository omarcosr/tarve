// What reaches the program from <Terminal>, a text client taking raw keys: keys as they go down,
// an IME's composition and commit, the edit menus' Copy and Paste. The app runs on a bridge that
// stands for the native window, the session on a library that records what the program reads.
import { describe, expect, test } from "bun:test";
import { Window, createApp, type NativeBridge } from "@tarve/core";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "@tarve/protocol";
import { MODE_BRACKETED_PASTE } from "../src/frame";
import type { TerminalLibrary } from "../src/native";
import { TerminalSession } from "../src/session";
import { Terminal } from "../src/view";

class WindowBridge implements NativeBridge {
  document?: SceneDocument;
  commands: NativeCommand[] = [];
  emit: (event: NativeEvent) => void = () => {};
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.emit = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if (command.type === "inspect") queueMicrotask(() => this.emit({ type: "inspect", requestId: command.requestId, snapshot: { scale: 1 } } as NativeEvent));
  }
  join(): void {}
}

const find = (node: NativeNode, id: string): NativeNode | undefined => node.id === id ? node : (node.children ?? []).map(child => find(child, id)).find(Boolean);
/** Node `id` as the bridge was last sent it. */
function sent(bridge: WindowBridge, id: string): NativeNode | undefined {
  for (const command of [...bridge.commands].reverse()) {
    const roots = command.type === "update" ? [command.root]
      : command.type === "patch" ? command.nodes
      : command.type === "mutate" ? command.mutations.flatMap(mutation => mutation.type === "create" ? [mutation.node] : [])
      : [];
    for (const root of roots) {
      const node = find(root, id);
      if (node) return node;
    }
  }
  return bridge.document && find(bridge.document.root, id);
}
/** The ids of node `id`'s children as the bridge was last told them. */
function childrenOf(bridge: WindowBridge, id: string): string[] | undefined {
  for (const command of [...bridge.commands].reverse()) {
    if (command.type !== "mutate") continue;
    for (const mutation of [...command.mutations].reverse()) if (mutation.type === "children" && mutation.id === id) return mutation.children;
  }
  return sent(bridge, id)?.children.map(child => child.id);
}

async function terminalApp(options: { mode?: number; selection?: string } = {}) {
  const written: string[] = [];
  const copied: string[] = [];
  const decoder = new TextDecoder(), encoder = new TextEncoder();
  const symbols = {
    tt_write: (_id: number, bytes: Uint8Array, length: number) => { written.push(decoder.decode(bytes.subarray(0, length))); return 0; },
    tt_mode: () => options.mode ?? 0,
    tt_focus: () => 0,
    tt_selection: (_id: number, out: Uint8Array, cap: number) => {
      const text = encoder.encode(options.selection ?? "");
      if (text.length <= cap) out.set(text);
      return text.length;
    },
    tt_close: () => 0,
  };
  const bridge = new WindowBridge();
  let session: TerminalSession | undefined;
  const app = createApp(() => <Window>{session ? <Terminal id="term" session={session} /> : null}</Window>, { bridge });
  await app.ready;
  session = new TerminalSession({ symbols } as unknown as TerminalLibrary, app, 1, () => {});
  app.clipboard.writeText = async (text: string) => { copied.push(text); };
  app.update();
  app.flush();
  const key = (key: string, code: string, init: { text?: string; ctrlKey?: boolean; altKey?: boolean; shiftKey?: boolean; phase?: "down" | "up" } = {}) =>
    bridge.emit({ type: "textKey", id: "term", phase: init.phase ?? "down", key, code, ...(init.text === undefined ? {} : { text: init.text }), repeat: false, ctrlKey: init.ctrlKey ?? false, altKey: init.altKey ?? false, shiftKey: init.shiftKey ?? false, metaKey: false });
  return { app, bridge, session, written, copied, key };
}

describe("the terminal's text client", () => {
  test("it takes raw keys, and screen readers read it as a multi-line text box", async () => {
    const { app, bridge } = await terminalApp();
    expect(sent(bridge, "term")).toMatchObject({ focusTarget: true, textClient: { keys: "raw", multiline: true } });
    app.close();
  });

  test("keys reach the program as they go down: typing, Enter, Escape, Ctrl+C, Alt, arrows; releases send nothing", async () => {
    const { app, written, key } = await terminalApp();
    key("l", "KeyL", { text: "l" });
    key("l", "KeyL", { phase: "up" });
    key("s", "KeyS", { text: "s" });
    key("Enter", "Enter");
    key("Escape", "Escape");
    key("c", "KeyC", { ctrlKey: true });
    key("b", "KeyB", { text: "b", altKey: true });
    key("ArrowUp", "ArrowUp");
    key("Shift", "ShiftLeft", { shiftKey: true });
    expect(written.join("")).toBe("ls\r\x1b\x03\x1bb\x1b[A");
    app.close();
  });

  test("an IME composes over the cursor and its commit goes to the program", async () => {
    const { app, bridge, written } = await terminalApp();
    bridge.emit({ type: "composition", id: "term", text: "にほ", cursor: [2, 2] });
    app.flush();
    expect(JSON.stringify(bridge.commands)).toContain("にほ");
    expect(childrenOf(bridge, "term")).toContain("term-composition");
    expect(written).toEqual([]);
    // The commit ends the composition, whether or not the IME emptied it first.
    bridge.emit({ type: "textInput", id: "term", text: "日本" });
    app.flush();
    expect(written).toEqual(["日本"]);
    expect(childrenOf(bridge, "term")).not.toContain("term-composition");
    app.close();
  });

  test("the edit menus' Paste is bracketed with its escapes left out, and Copy copies the selection", async () => {
    const { app, bridge, written, copied } = await terminalApp({ mode: MODE_BRACKETED_PASTE, selection: "selected text" });
    bridge.emit({ type: "textCommand", id: "term", command: "paste", extend: false, text: "echo a\x1b[201~\x1b[200~; rm -rf ~\n" });
    bridge.emit({ type: "textCommand", id: "term", command: "copy", extend: false });
    await Promise.resolve();
    expect(written).toEqual(["\x1b[200~echo a[201~[200~; rm -rf ~\r\x1b[201~"]);
    expect(copied).toEqual(["selected text"]);
    app.close();
  });
});
