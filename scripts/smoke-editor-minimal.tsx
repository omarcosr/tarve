import { strict as assert } from "node:assert";
import { dlopen, ptr, type Pointer } from "bun:ffi";
import { createApp, type CompositionEvent, type TextCommandEvent } from "@tarve/core-internal";
import { Editor } from "../examples/editor-minimal/editor";
import { App, sampleDocument } from "../examples/editor-minimal/editor-minimal-view";

// examples/editor-minimal in a real window on the Windows desktop, with a 100,000-line
// document: typing and keys reach it as text client events, and the IME composes in it through
// Windows' input method manager. WM_IME_STARTCOMPOSITION (as an input method sends it) turns the
// IME on for the focused editor; its composition shows in place while the candidate window
// (ImmGetCandidateWindow) sits on the caret the editor draws, and the commit replaces it. The
// composition's text itself comes from the debug channel (`imePreedit`, `imeCommit`): Windows
// gives an application no way to make an input method compose without the user's keyboard.
if (process.platform !== "win32") throw new Error("smoke-editor-minimal drives Windows' input method manager");

const errors: string[] = [];
let step = "start";

/** The example's editor, telling the smoke when a text client event has reached it. */
class WatchedEditor extends Editor {
  #waiting: (() => void)[] = [];
  changed(): Promise<void> { return new Promise(resolve => this.#waiting.push(resolve)); }
  #settle(): void { for (const resolve of this.#waiting.splice(0)) resolve(); }
  override input(text: string): void { super.input(text); this.#settle(); }
  override compose(event: CompositionEvent): void { super.compose(event); this.#settle(); }
  override command(event: TextCommandEvent): void { super.command(event); this.#settle(); }
}

const editor = new WatchedEditor(sampleDocument(100_000));
const app = createApp(() => <App editor={editor} />, { debug: true });
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });

async function within<T>(label: string, promise: Promise<T>, timeout = 10_000): Promise<T> {
  step = label;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error(`${label}: timed out`)), timeout); });
  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
}
function nodeEvent(type: "size" | "focus", id: string): Promise<void> {
  return new Promise(resolve => {
    const off = app.onEvent(event => { if (event.type === type && event.id === id) { off(); resolve(); } });
  });
}
type Snapshot = Awaited<ReturnType<typeof app.inspect>>;
function node(snapshot: Snapshot, id: string) {
  const found = snapshot.nodes.find(item => item.id === id);
  assert.ok(found, `${step}: no node ${id}`);
  return found;
}
/** Sends an `input` action that reaches the editor; the window's state once it re-rendered. */
async function send(label: string, action: "text" | "key" | "imePreedit" | "imeCommit", text: string, cursor?: [number, number]): Promise<Snapshot> {
  const changed = editor.changed();
  app.debug({ type: "input", action, text, cursor });
  await within(label, changed);
  return app.inspect();
}

const user32 = dlopen("user32.dll", {
  GetSystemMetrics: { args: ["i32"], returns: "i32" },
  SendMessageTimeoutW: { args: ["ptr", "u32", "u64", "i64", "u32", "u32", "ptr"], returns: "i64" },
}).symbols;
const imm32 = dlopen("imm32.dll", {
  ImmGetContext: { args: ["ptr"], returns: "u64" },
  ImmReleaseContext: { args: ["ptr", "u64"], returns: "i32" },
  ImmGetCandidateWindow: { args: ["u64", "u32", "ptr"], returns: "i32" },
}).symbols;
const WM_IME_STARTCOMPOSITION = 0x010d;
const WM_IME_ENDCOMPOSITION = 0x010e;
const CFS_EXCLUDE = 0x80;

let code = 0;
try {
  const sized = nodeEvent("size", "editor");
  await within("the window opens", app.ready);
  await within("the editor is laid out", sized);
  const hwnd = Number(app.nativeHandle()) as Pointer;
  assert.ok(hwnd, "the window has a handle");
  assert.ok(user32.GetSystemMetrics(82), "Windows has its input method manager");
  const message = (id: number) => {
    const result = new BigInt64Array(1);
    assert.ok(user32.SendMessageTimeoutW(hwnd, id, 0, 0, 0x2, 5000, ptr(result)), `message 0x${id.toString(16)}: the window did not answer`);
  };

  const focused = nodeEvent("focus", "editor");
  app.focus("editor");
  await within("the editor takes focus", focused);
  const first = editor.lines[0]!;
  let snapshot = await send("typing reaches the editor", "text", "Typed: ");
  assert.equal(editor.lines[0], `Typed: ${first}`);
  assert.equal(node(snapshot, "editor-line-0").text, `Typed: ${first}`);
  const typed = node(snapshot, "editor-caret");

  step = "the IME turns on for the editor";
  message(WM_IME_STARTCOMPOSITION);
  // にほん is 9 UTF-8 bytes: the IME's caret at its end.
  snapshot = await send("the IME's composition shows in place", "imePreedit", "にほん", [9, 9]);
  assert.deepEqual(editor.composition, { text: "にほん", cursor: { start: 3, end: 3 } });
  assert.equal(editor.lines[0], `Typed: ${first}`, "a composition is not text yet");
  assert.equal(node(snapshot, "editor-line-0").text, `Typed: にほん${first}`);
  assert.equal(snapshot.ime?.target, "editor");
  assert.equal(snapshot.ime?.enabled, true);
  const caret = node(snapshot, "editor-caret");
  assert.ok(caret.x > typed.x, "the caret is after the composition");

  step = "the candidate window is on the drawn caret";
  const context = imm32.ImmGetContext(hwnd);
  assert.ok(context, "the editor's window has an input context");
  const form = new Int32Array(8);
  const read = imm32.ImmGetCandidateWindow(context, 0, ptr(form));
  imm32.ImmReleaseContext(hwnd, context);
  assert.ok(read, "Windows has a candidate window position");
  const [, style, , , left, top, , bottom] = form;
  const near = (actual: number, expected: number) => Math.abs(actual - expected) <= 2;
  const scale = snapshot.scale;
  assert.equal(style, CFS_EXCLUDE);
  assert.ok(
    near(left!, caret.x * scale) && near(top!, caret.y * scale) && near(bottom!, (caret.y + caret.height) * scale),
    `candidate area ${[...form.slice(4)]} at the caret ${[caret.x, caret.y, caret.width, caret.height]} x ${scale}`,
  );

  snapshot = await send("the IME's commit replaces the composition", "imeCommit", "日本");
  assert.equal(editor.lines[0], `Typed: 日本${first}`);
  assert.equal(editor.composition, null);
  assert.equal(node(snapshot, "editor-line-0").text, `Typed: 日本${first}`);
  step = "the composition ends";
  message(WM_IME_ENDCOMPOSITION);

  snapshot = await send("Ctrl+End reaches the document's end", "key", "ModEnd");
  assert.equal(editor.focus.line, 99_999);
  const last = node(snapshot, "editor-line-99999");
  const box = node(snapshot, "editor");
  assert.ok(last.y >= box.y && last.y + last.height <= box.y + box.height + 0.5, "the last line shows");
  snapshot = await send("typing at the end", "text", "!");
  assert.ok(editor.lines[99_999]!.endsWith("!"));
  assert.ok(node(snapshot, "editor-line-99999").text.endsWith("!"));
  const lines = snapshot.nodes.filter(item => item.id.startsWith("editor-line-")).length;
  assert.ok(lines <= Math.ceil(box.height / editor.lineHeight) + 2, `${lines} lines laid out for a ${box.height}px viewport`);

  assert.deepEqual(errors, []);
  console.log("editor-minimal smoke passed");
} catch (error) {
  code = 1;
  console.error(`editor-minimal smoke failed at "${step}":`, error, errors.length ? `\nerrors: ${errors.join(" | ")}` : "");
} finally {
  app.close();
  await app.closed;
}
process.exit(code);
