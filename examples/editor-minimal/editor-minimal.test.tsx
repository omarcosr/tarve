// The editor-minimal example through the real native library (CPU renderer, hidden window):
// typing, the IME's composition and editing keys reach the editor as text client events, and a
// 100,000-line document lays out only the lines that show. One native app per process, so run
// this file on its own: bun test examples/editor-minimal
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { createApp, type AppHandle, type CompositionEvent, type TextCommandEvent } from "@tarve/core";
import { nativePath } from "@tarve/core/bridge/runtime";
import { Editor } from "./editor";
import { App, sampleDocument } from "./editor-minimal-view";

// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

type Snapshot = Awaited<ReturnType<AppHandle["inspect"]>>;

/** The example's editor, telling the test when a text client event has reached it. */
class WatchedEditor extends Editor {
  #waiting: (() => void)[] = [];
  changed(): Promise<void> { return new Promise(resolve => this.#waiting.push(resolve)); }
  #settle(): void { for (const resolve of this.#waiting.splice(0)) resolve(); }
  override input(text: string): void { super.input(text); this.#settle(); }
  override compose(event: CompositionEvent): void { super.compose(event); this.#settle(); }
  override command(event: TextCommandEvent): void { super.command(event); this.#settle(); }
}

let editor: WatchedEditor;
let app: AppHandle;

function node(snapshot: Snapshot, id: string) {
  const found = snapshot.nodes.find(item => item.id === id);
  if (!found) throw new Error(`no node ${id}`);
  return found;
}
const lineNodes = (snapshot: Snapshot) => snapshot.nodes.filter(item => item.id.startsWith("editor-line-"));
/** Sends an `input` action that reaches the editor, and the window's state once it re-rendered. */
async function send(action: "text" | "key" | "imePreedit" | "imeCommit", text: string, cursor?: [number, number]): Promise<Snapshot> {
  const changed = editor.changed();
  app.debug({ type: "input", action, text, cursor });
  await changed;
  return app.inspect();
}
/** Shows `next` in the window, focused. */
async function open(next: WatchedEditor): Promise<Snapshot> {
  // The editor's View keeps its size: the new editor takes the height the last one heard.
  next.viewportHeight = editor?.viewportHeight ?? 0;
  editor = next;
  app.update();
  const focused = new Promise<void>(resolve => {
    const off = app.onEvent(event => { if (event.type === "focus" && event.id === "editor") { off(); resolve(); } });
  });
  app.blur("editor");
  app.focus("editor");
  await focused;
  return app.inspect();
}

describe.skipIf(!hasNative)("editor-minimal", () => {
  beforeAll(async () => {
    editor = new WatchedEditor("hello\nworld");
    app = createApp(() => <App editor={editor} />, { debug: true, headless: true, renderer: "cpu" });
    const sized = new Promise<void>(resolve => {
      const off = app.onEvent(event => { if (event.type === "size" && event.id === "editor") { off(); resolve(); } });
    });
    await app.ready;
    await sized;
  });
  afterAll(async () => {
    app.close();
    await app.closed;
  });

  test("typing and the IME's composition edit the document in place, with the candidate window at the caret", async () => {
    await open(new WatchedEditor("hello\nworld"));
    let snapshot = await send("text", "Hi ");
    expect(editor.lines).toEqual(["Hi hello", "world"]);
    expect(node(snapshot, "editor-line-0").text).toBe("Hi hello");
    const typed = node(snapshot, "editor-caret");

    app.debug({ type: "input", action: "imeEnable" });
    // にほ is 6 UTF-8 bytes: the IME's caret at its end.
    snapshot = await send("imePreedit", "にほ", [6, 6]);
    expect(editor.composition).toEqual({ text: "にほ", cursor: { start: 2, end: 2 } });
    expect(editor.lines[0]).toBe("Hi hello");
    expect(node(snapshot, "editor-line-0").text).toBe("Hi にほhello");
    const caret = node(snapshot, "editor-caret");
    expect(caret.x).toBeGreaterThan(typed.x);
    expect(snapshot.ime).toMatchObject({ target: "editor", enabled: true });
    const area = snapshot.ime!.cursorArea!;
    expect(Math.abs(area.x - caret.x)).toBeLessThan(0.5);
    expect(Math.abs(area.y - caret.y)).toBeLessThan(0.5);
    expect(Math.abs(area.height - caret.height)).toBeLessThan(0.5);

    snapshot = await send("imeCommit", "日本");
    expect(editor.lines[0]).toBe("Hi 日本hello");
    expect(editor.composition).toBeNull();
    expect(node(snapshot, "editor-line-0").text).toBe("Hi 日本hello");
    app.debug({ type: "input", action: "imeDisable" });
  });

  test("editing keys are commands the editor runs: selection, deletion, undo, line breaks", async () => {
    await open(new WatchedEditor("Hi 日本hello\nworld"));
    for (let step = 0; step < 3; step++) await send("key", "ArrowRight");
    expect(editor.focus).toMatchObject({ line: 0, column: 3 });
    await send("key", "ShiftArrowRight");
    await send("key", "ShiftArrowRight");
    expect(editor.textBetween(...editor.range)).toBe("日本");
    await send("key", "Backspace");
    expect(editor.lines[0]).toBe("Hi hello");
    await send("key", "Undo");
    expect(editor.lines[0]).toBe("Hi 日本hello");
    await send("key", "End");
    let snapshot = await send("key", "Enter");
    expect(editor.lines).toEqual(["Hi 日本hello", "", "world"]);
    expect(lineNodes(snapshot).map(item => item.text)).toEqual(["Hi 日本hello", "", "world"]);
    snapshot = await send("key", "ModHome");
    expect(editor.focus).toMatchObject({ line: 0, column: 0 });
    expect(node(snapshot, "status").text).toBe("Ln 1, Col 1 · 3 lines");
  });

  test("a 100,000-line document lays out only the lines that show; typing at its end edits that line", async () => {
    let snapshot = await open(new WatchedEditor(sampleDocument(100_000)));
    const box = node(snapshot, "editor");
    // The lines the viewport cuts at its top and bottom included.
    const shown = Math.ceil(box.height / editor.lineHeight) + 2;
    expect(lineNodes(snapshot).length).toBeLessThanOrEqual(shown);
    snapshot = await send("key", "ModEnd");
    expect(editor.focus.line).toBe(99_999);
    expect(lineNodes(snapshot).length).toBeLessThanOrEqual(shown);
    const last = "const value99999 = 99999 * 2; // line 100000";
    expect(node(snapshot, "editor-line-99999").text).toBe(last);
    const caret = node(snapshot, "editor-caret");
    expect(caret.y).toBeGreaterThanOrEqual(box.y);
    expect(caret.y + caret.height).toBeLessThanOrEqual(box.y + box.height + 0.5);
    snapshot = await send("text", "!");
    expect(editor.lines[99_999]).toBe(`${last}!`);
    expect(editor.lines.length).toBe(100_000);
    expect(node(snapshot, "editor-line-99999").text).toBe(`${last}!`);
    // Assistive technology reads the lines around the caret at their place in the document.
    const access = editor.accessibleValue();
    expect(access.documentLength).toBe(editor.text.length);
    expect(editor.text.slice(access.valueOffset, access.valueOffset + access.value.length)).toBe(access.value);
    expect(access.selection.focus).toBe(editor.text.length);
  });

  test("a word is selected and a character deleted as the layout cuts them", async () => {
    await open(new WatchedEditor("say hello👍🏽 now"));
    editor.selectWord({ line: 0, column: 6 });
    expect(editor.textBetween(...editor.range)).toBe("hello");
    editor.select({ line: 0, column: 13 });
    // The thumb and its skin tone go together.
    await send("key", "Backspace");
    expect(editor.lines[0]).toBe("say hello now");
  });
});
