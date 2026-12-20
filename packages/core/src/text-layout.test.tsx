import { expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { join } from "node:path";
import { nativePath } from "./bridge/runtime";
import { textLayoutSymbols } from "./bridge/binding";
import { Text, Window } from "./components";
import { createApp } from "./app";
import { compileTree } from "./reconciler";
import { trackViewport } from "./viewport";
import { layoutText, textLayoutHandle, type TextPosition } from "./text-layout";
import type { NativeBridge } from "./bridge";
import type { NativeCommand, NativeEvent, NativeNode, SceneDocument } from "./protocol";

// Unit-test jobs run before `build:native`; the layouts come from the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const style = { fontSize: 16, lineHeight: 1.5, fontFamily: "sans-serif" } as const;
const pre = { ...style, whiteSpace: "pre" } as const;

function node(document: SceneDocument, id: string): NativeNode {
  const find = (n: NativeNode): NativeNode | undefined => n.id === id ? n : n.children.map(find).find(Boolean);
  const found = find(document.root);
  if (!found) throw new Error(`no node ${id}`);
  return found;
}

test.skipIf(!hasNative)("a layout of more lines than its first answer holds asks for its summary again", () => {
  // 1,000 lines are 9,004 values: past the 1,024 the first call has room for.
  const text = Array.from({ length: 1000 }, (_, index) => `line ${index}`).join("\n");
  const layout = layoutText(text, { style: pre });
  try {
    expect(layout.lines.length).toBe(1000);
    const last = layout.lines.at(-1)!;
    expect([last.start, last.end]).toEqual([text.lastIndexOf("\n") + 1, text.length]);
    expect(last.top).toBeGreaterThan(layout.lines[998]!.top);
  } finally {
    layout.free();
  }
});

test.skipIf(!hasNative)("a layout breaks at its width into lines with boxes and baselines, in UTF-16 offsets", () => {
  const text = "é😀 alpha beta gamma delta epsilon\nzeta";
  const layout = layoutText(text, { style: { ...style, whiteSpace: "pre-wrap" }, width: 90 });
  try {
    expect(layout.lines.length).toBeGreaterThan(2);
    expect(layout.lines[0]!.start).toBe(0);
    expect(layout.lines.at(-1)!.end).toBe(text.length);
    for (let index = 1; index < layout.lines.length; index++) {
      expect(layout.lines[index]!.start).toBe(layout.lines[index - 1]!.end);
      expect(layout.lines[index]!.top).toBe(layout.lines[index - 1]!.bottom);
    }
    for (const line of layout.lines) expect(line.top < line.baseline && line.baseline < line.bottom).toBe(true);
    expect(layout.height).toBe(Math.ceil(layout.lines.at(-1)!.bottom));
    expect(layout.width).toBeLessThanOrEqual(90);
    // After 😀 (UTF-16 3) the caret is right of é's (1); inside the pair it is at the pair's start.
    expect(layout.caretRect(3).x).toBeGreaterThan(layout.caretRect(1).x);
    expect(layout.caretRect(2)).toEqual(layout.caretRect(1));
    const caret = layout.caretRect(3);
    expect(layout.hitTest(caret.x + 0.2, caret.y + caret.height / 2)).toMatchObject({ offset: 3, line: 0 });
    // Unwrapped, the hard break is the only one.
    layout.setWidth();
    expect(layout.lines.map(line => [line.start, line.end])).toEqual([[0, text.indexOf("\n") + 1], [text.indexOf("\n") + 1, text.length]]);
  } finally {
    layout.free();
  }
});

test.skipIf(!hasNative)("a layout lays its text out as a <Text> of its style does: white space collapsed, text transformed", () => {
  const probe = "a  b\tc\nd ";
  const { document } = compileTree(
    <Window>
      <Text id="plain" style={{ fontSize: 16 }}>{probe}</Text>
      <Text id="lines" style={{ fontSize: 16, whiteSpace: "pre-line" }}>{"one   two \n  three"}</Text>
      <Text id="shout" style={{ fontSize: 16, textTransform: "uppercase" }}>one <span style={{ textTransform: "capitalize" }}>two three</span></Text>
    </Window>,
  );
  const layout = layoutText(probe, { style: { fontSize: 16 } });
  const shown = node(document, "plain").text!;
  expect(layout.text).toBe(shown);
  expect(layout.lines.length).toBe(1);
  // The same width as the collapsed text kept as it is.
  const kept = layoutText(shown, { style: { fontSize: 16, whiteSpace: "pre" } });
  expect(layout.width).toBe(kept.width);
  const lines = layoutText("one   two \n  three", { style: { fontSize: 16, whiteSpace: "pre-line" } });
  expect(lines.text).toBe(node(document, "lines").text!);
  expect(lines.lines.length).toBe(2);
  const shout = layoutText("one two three", { style: { fontSize: 16, textTransform: "uppercase" }, runs: [{ start: 4, end: 13, style: { textTransform: "capitalize" } }] });
  expect(shout.text).toBe(node(document, "shout").text!);
  for (const each of [layout, kept, lines, shout]) each.free();
});

test.skipIf(!hasNative)("a tab reaches the next tab stop from its line's start", () => {
  // Stops every 8 spaces (the default tabSize): further than "abc", nearer than "abcdefg".
  const xOf = (text: string) => {
    const layout = layoutText(text, { style: pre });
    const x = layout.caretRect(text.indexOf("X")).x;
    layout.free();
    return x;
  };
  const short = xOf("a\tX");
  expect(Math.abs(xOf("abc\tX") - short)).toBeLessThan(0.01);
  expect(xOf("abcdefg\tX")).toBeGreaterThan(short + 1);
});

test.skipIf(!hasNative)("a layout's width is its widest line's advance, unrounded", () => {
  const layout = layoutText("one\ntwo three\nfour", { style: pre });
  expect(layout.width).toBe(Math.max(...layout.lines.map(line => line.width)));
  layout.free();
});

test.skipIf(!hasNative)("graphemes and words come from the layout", () => {
  const text = "e\u0301👍🏽 hello, world";
  const layout = layoutText(text, { style: pre });
  expect(layout.nextGrapheme(0)).toBe(2);
  expect(layout.nextGrapheme(2)).toBe(6);
  expect(layout.previousGrapheme(6)).toBe(2);
  expect(layout.previousGrapheme(4)).toBe(2);
  expect(layout.previousGrapheme(0)).toBe(0);
  expect(layout.nextGrapheme(text.length)).toBe(text.length);
  const hello = text.indexOf("hello");
  expect(layout.wordAt(hello + 2)).toEqual({ start: hello, end: hello + 5 });
  expect(layout.wordAt(text.length)).toEqual({ start: text.indexOf("world"), end: text.length });
  layout.free();
});

test.skipIf(!hasNative)("a soft wrap has two caret places, and selection boxes cover each line part", () => {
  const layout = layoutText("alpha beta gamma delta", { style, width: 60 });
  try {
    const wrap = layout.lines[0]!.end;
    expect(layout.lines[1]!.start).toBe(wrap);
    expect(layout.caretRect(wrap, "upstream").y).toBeLessThan(layout.caretRect(wrap, "downstream").y);
    expect(layout.hitTest(1000, layout.lines[0]!.baseline)).toEqual({ offset: wrap, affinity: "upstream", line: 0 });
    const rects = layout.selectionRects(2, wrap + 2);
    expect(rects.length).toBe(2);
    expect(rects[1]!.y).toBe(layout.lines[1]!.top);
  } finally {
    layout.free();
  }
});

test.skipIf(!hasNative)("right-to-left text moves visually, styled runs change its shape, and a freed layout refuses calls", () => {
  const text = "abc אבג def";
  const layout = layoutText(text, { style });
  let position: TextPosition = { offset: 0, affinity: "downstream" };
  let wentBack = false;
  for (let step = 0; step < text.length * 2; step++) {
    const next = layout.moveVisually(position, "right");
    wentBack ||= next.offset < position.offset;
    position = next;
  }
  expect(wentBack).toBe(true);
  expect(position.offset).toBe(text.length);
  const rtl = layoutText("אבג def", { style });
  expect(rtl.rtl).toBe(true);
  expect(rtl.caretRect(0).x).toBeGreaterThan(rtl.caretRect(3).x);
  rtl.free();

  const plain = layout.lines[0]!.bottom;
  layout.setText("small BIG", [{ start: 6, end: 9, style: { fontSize: 40 } }]);
  expect(layout.text).toBe("small BIG");
  expect(layout.lines[0]!.bottom).toBeGreaterThan(plain * 2);
  expect(layout.selectionRects(6, 9)[0]!.width).toBeGreaterThan(layout.selectionRects(0, 5)[0]!.width);
  layout.setStyle({ ...style, fontSize: 8 });
  expect(layout.selectionRects(0, 5)[0]!.width).toBeLessThan(layout.selectionRects(6, 9)[0]!.width);
  layout.free();
  expect(() => layout.caretRect(0)).toThrow("freed");
});

test.skipIf(!hasNative)("a render that reads a layout's lines renders again when the system text size changes", () => {
  const layout = layoutText("abc", { style });
  expect(trackViewport({ width: 100, height: 100 }, () => layout.lines).readEnvironment).toBe(true);
  layout.free();
});

test.skipIf(!hasNative)("a layout collected without free() lets its native layout go", async () => {
  const alive = (handle: number) => textLayoutSymbols().tarve_text_layout(3, handle, new Uint8Array(0), 0, new Uint8Array(8), 1) >= 0;
  const collected: number[] = [];
  const watcher = new FinalizationRegistry<number>(handle => collected.push(handle));
  (() => {
    for (let index = 0; index < 50; index++) {
      const layout = layoutText(`dropped ${index}`, { style });
      watcher.register(layout, textLayoutHandle(layout));
    }
  })();
  const turn = () => new Promise(resolve => setImmediate(resolve));
  for (let round = 0; round < 50 && collected.length === 0; round++) {
    Bun.gc(true);
    await turn();
  }
  expect(collected.length).toBeGreaterThan(0);
  for (let round = 0; round < 20 && collected.some(alive); round++) await turn();
  expect(collected.filter(alive)).toEqual([]);
});

class FontBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void { onEvent({ type: "ready" }); }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
}

const inter = join(import.meta.dir, "../../headless/fonts/InterVariable.ttf");

test.skipIf(!hasNative || !existsSync(inter))("the app's fonts lay out its first view's layouts, and one made before follows them", async () => {
  const font = { ...pre, fontFamily: "Inter Variable" } as const;
  const before = layoutText("Wide words", { style: font });
  const fallback = before.width;
  let first = 0;
  const app = createApp(() => {
    if (!first) {
      const layout = layoutText("Wide words", { style: font });
      first = layout.width;
      layout.free();
    }
    return <Window />;
  }, { bridge: new FontBridge(), fontFaces: [inter] });
  await app.ready;
  expect(first).not.toBe(fallback);
  expect(before.width).toBe(first);
  before.free();
  app.close();
});
