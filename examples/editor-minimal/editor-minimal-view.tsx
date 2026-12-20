// The editor-minimal example's view: an editor the app draws (editor.ts holds the document),
// a View that is a text client, with only its visible lines as Text nodes, laid out with
// layoutText to place the caret, the selection and the IME's composition. editor-minimal.tsx
// runs it; its test and scripts/smoke-editor-minimal.tsx drive it.
import { Column, Text, View, Window } from "@tarve/core";
import { Editor, STYLE } from "./editor";

/** The text's inset from the editor's left edge. */
const INSET = 12;

/** A document of `count` lines: a few in other scripts, then generated code. */
export function sampleDocument(count: number): string {
  const lines = [
    "// An editor the app draws, on Tarve's text client and text layout APIs.",
    "Type, select with the mouse or Shift+arrows, Ctrl+Z undoes; an IME composes in place.",
    "Right to left: שלום עולם and مرحبا بالعالم move as they show.",
    "Emoji and marks: 😀 👍🏽 é",
    "",
  ].slice(0, count);
  for (let index = lines.length; index < count; index++) lines.push(`const value${index} = ${index} * 2; // line ${index + 1}`);
  return lines.join("\n");
}

let dragging = false;

export function EditorView({ editor, id = "editor" }: { editor: Editor; id?: string }) {
  const rows = editor.visible();
  const caret = editor.caret();
  const caretBox = { x: INSET + caret.x, y: caret.y - editor.scrollTop, width: 2, height: caret.height };
  const { value, valueOffset, documentLength, selection, first, last } = editor.accessibleValue();
  // Where assistive technology finds the characters of the lines that show (a magnifier follows the caret).
  const shown = new Map(rows.map(row => [row.line, row]));
  const lines = Array.from({ length: last - first + 1 }, (_, index) => {
    const row = shown.get(first + index);
    return row ? { layout: row.layout, x: INSET, y: row.top } : null;
  });
  const at = (point: { x: number; y: number }) => editor.pointAt(point.x - INSET, point.y + editor.scrollTop);
  return (
    <View
      id={id}
      aria-label="Document"
      textClient={{ caret: caretBox, tab: true, multiline: true, value, valueOffset, documentLength, selection, lines }}
      style={{ flex: 1, overflow: "hidden", background: "#16181d", cursor: "text", radius: 8 }}
      onSize={size => { editor.viewportHeight = size.height; }}
      onFocus={() => { editor.focused = true; }}
      onBlur={() => { editor.focused = false; }}
      onTextInput={event => editor.input(event.text)}
      onComposition={event => editor.compose(event)}
      onTextCommand={event => editor.command(event)}
      onPointerDown={event => {
        if (event.button !== 0) return;
        const point = at(event);
        if (event.clickCount === 2) editor.selectWord(point);
        else editor.select(point, event.shiftKey);
        dragging = true;
      }}
      onPointerMove={point => { if (dragging) editor.select(at(point), true); }}
      onPointerUp={() => { dragging = false; }}
      onWheel={event => { editor.scrollBy(event.deltaY); event.preventDefault(); }}
    >
      {rows.map(({ line, top, layout }) => {
        const marks = editor.marks(line);
        return [
          ...marks.selection.map((rect, index) => (
            <View key={`s${line}.${index}`} style={{ position: "absolute", left: INSET + rect.x, top: top + rect.y, width: rect.width, height: rect.height, background: "#264f78" }} />
          )),
          <Text key={`l${line}`} id={`${id}-line-${line}`} color="#d4d4d4" style={{ ...STYLE, position: "absolute", left: INSET, top }}>{layout.text}</Text>,
          ...marks.composition.map((rect, index) => (
            <View key={`c${line}.${index}`} style={{ position: "absolute", left: INSET + rect.x, top: top + rect.y + rect.height - 3, width: rect.width, height: 1, background: "#d4d4d4" }} />
          )),
        ];
      })}
      {editor.focused
        ? <View id={`${id}-caret`} style={{ position: "absolute", left: caretBox.x, top: caretBox.y, width: caretBox.width, height: caretBox.height, background: "#aeafad" }} />
        : null}
    </View>
  );
}

export function App({ editor }: { editor: Editor }) {
  const [start] = editor.range;
  return (
    <Window title="Editor" width={760} height={520} minWidth={360} minHeight={240}>
      <Column flex={1} gap={8} padding={12}>
        <EditorView editor={editor} />
        <Text id="status" size={12} color="#8b8f98">
          Ln {editor.focus.line + 1}, Col {editor.focus.column + 1} · {editor.collapsed ? "" : `from Ln ${start.line + 1}, Col ${start.column + 1} · `}{editor.lines.length.toLocaleString()} lines
        </Text>
      </Column>
    </Window>
  );
}
