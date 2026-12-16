import { describe, expect, test } from "bun:test";
import { Input, TextArea, Window, type TextSelectionRange } from "./components";
import { createApp } from "./app";
import { compileTree } from "./reconciler";
import { textField } from "./text-field";
import type { NativeBridge } from "./bridge";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";

class FieldBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  emit: (event: NativeEvent) => void = () => {};
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.emit = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  requestSync(command: NativeCommand & { requestId: string }): NativeEvent | undefined {
    if (command.type !== "selection") return undefined;
    return command.id === "field"
      ? { type: "selection", requestId: command.requestId, target: "field", anchor: 7, focus: 2, start: 2, end: 6, direction: "backward" }
      : { type: "selection", requestId: command.requestId, target: null, anchor: 0, focus: 0 };
  }
}

function node(document: SceneDocument, id: string): NativeNode {
  const find = (n: NativeNode): NativeNode | undefined => n.id === id ? n : n.children.map(find).find(Boolean);
  const found = find(document.root);
  if (!found) throw new Error(`no node ${id}`);
  return found;
}

describe("text field editing API", () => {
  test("keyboard hints reach the native field as booleans HTML spells as strings; a plain field carries none", () => {
    const { document } = compileTree(
      <Window>
        <Input id="pin" inputMode="numeric" enterKeyHint="done" autoCapitalize="off" autoCorrect="off" spellCheck="true" onSelectionChange={() => {}} />
        <TextArea id="note" enterKeyHint="send" autoCorrect spellCheck={false} />
        <input id="html" inputMode="email" autoCapitalize="none" />
        <Input id="plain" />
      </Window>,
    );
    expect(node(document, "pin")).toMatchObject({ inputMode: "numeric", enterKeyHint: "done", autoCapitalize: "off", autoCorrect: false, spellCheck: true, reportSelection: true });
    expect(node(document, "note")).toMatchObject({ enterKeyHint: "send", autoCorrect: true, spellCheck: false });
    expect(node(document, "note").reportSelection).toBeUndefined();
    expect(node(document, "html")).toMatchObject({ inputMode: "email", autoCapitalize: "none" });
    const plain = node(document, "plain");
    for (const key of ["inputMode", "enterKeyHint", "autoCapitalize", "autoCorrect", "spellCheck", "reportSelection"]) expect(key in plain).toBe(false);
  });

  test("textField reads the focused field's selection and sends selection and replacement commands", async () => {
    const bridge = new FieldBridge();
    const app = createApp(() => <Window><Input id="field" value="hello" /><Input id="other" /></Window>, { bridge });
    await app.ready;
    const field = app.textField("field");
    expect(field.selection()).toEqual({ start: 2, end: 6, direction: "backward" });
    expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([2, 6, "backward"]);
    expect(app.textField("other").selectionStart).toBeNull();
    bridge.commands.length = 0;
    field.setSelectionRange(1, 3);
    field.setSelectionRange(4, 1, "backward");
    field.select();
    field.setRangeText("X", 0, 2, "select");
    field.setRangeText("Y");
    field.insertText("Z");
    field.setSelectionRange(0, 2 ** 40);
    expect(bridge.commands).toEqual([
      { type: "setSelection", id: "field", start: 1, end: 3 },
      { type: "setSelection", id: "field", start: 4, end: 1, direction: "backward" },
      { type: "setSelection", id: "field", start: 0, end: 0x7fffffff },
      { type: "replaceText", id: "field", text: "X", start: 0, end: 2, selectMode: "select" },
      { type: "replaceText", id: "field", text: "Y" },
      { type: "replaceText", id: "field", text: "Z", selectMode: "end" },
      { type: "setSelection", id: "field", start: 0, end: 0x7fffffff },
    ]);
    expect(() => field.setRangeText("x", 3, 1)).toThrow(RangeError);
    expect(() => field.setRangeText("x", 1)).toThrow(TypeError);
    expect(() => field.setSelectionRange(-1, 2)).toThrow(RangeError);
    expect(() => field.setSelectionRange(1.5, 2)).toThrow(RangeError);
    app.close();
  });

  test("a selectionChange reaches onSelectionChange, and textField finds the app handling it", async () => {
    const bridge = new FieldBridge();
    const seen: TextSelectionRange[] = [];
    let read = null as TextSelectionRange | null;
    const app = createApp(() => (
      <Window>
        <Input id="field" onSelectionChange={selection => { seen.push(selection); read = textField("field").selection(); }} />
      </Window>
    ), { bridge });
    await app.ready;
    bridge.emit({ type: "selectionChange", id: "field", start: 1, end: 4, direction: "forward" });
    expect(seen).toEqual([{ start: 1, end: 4, direction: "forward" }]);
    expect(read).toEqual({ start: 2, end: 6, direction: "backward" });
    app.close();
  });
});
