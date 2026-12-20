// The editor-minimal example's editor: a document of lines, a selection, the IME's composition
// and undo, drawn by editor-minimal-view.tsx. It is built only on @tarve/core's public text
// client (`textClient`, onTextInput/onComposition/onTextCommand) and text layout (`layoutText`)
// APIs. Lines do not wrap and share one height, so only the lines that show are laid out, each
// kept until its text changes: typing in a 100,000-line document lays out one line.
import { clipboard, layoutText, type CompositionEvent, type TextCommandEvent, type TextLayout, type TextLayoutStyle, type TextPosition, type TextRect } from "@tarve/core";

/** A place in the document: a line, and a UTF-16 offset in it. */
export interface Point { line: number; column: number; upstream?: boolean }
export interface Composition { text: string; cursor: { start: number; end: number } | null }
interface Edit { at: Point; removed: string; inserted: string; before: [Point, Point]; after: [Point, Point] }

export const STYLE: TextLayoutStyle = { fontSize: 14, lineHeight: 1.5, fontFamily: "monospace", whiteSpace: "pre" };
/** Lines around the caret's that assistive technology reads (`textClient.value`). */
const VALUE_LINES = 20;

const before = (a: Point, b: Point) => a.line < b.line || (a.line === b.line && a.column < b.column);
const same = (a: Point, b: Point) => a.line === b.line && a.column === b.column;
const WORD = /[\p{L}\p{N}_]/u;

/** What `textClient` tells assistive technology (`Editor.accessibleValue`). */
export interface AccessibleValue {
  value: string;
  /** Where `value` starts in the document, and the document's length (UTF-16). */
  valueOffset: number;
  documentLength: number;
  /** In the document's offsets. */
  selection: { anchor: number; focus: number };
  /** The document lines `value` holds. */
  first: number;
  last: number;
}

export class Editor {
  lines: string[];
  anchor: Point = { line: 0, column: 0 };
  focus: Point = { line: 0, column: 0 };
  composition: Composition | null = null;
  focused = false;
  scrollTop = 0;
  viewportHeight = 0;
  readonly lineHeight: number;
  /** Where the caret goes up and down from, kept while it does. */
  #goalX: number | null = null;
  #layouts = new Map<number, { text: string; layout: TextLayout }>();
  #undo: Edit[] = [];
  #redo: Edit[] = [];
  /** The document's length in UTF-16 units, kept as it is edited. */
  #length: number;
  /** A line and where it starts in the document: the next one asked for is counted from it. */
  #known = { line: 0, offset: 0 };

  constructor(text: string) {
    this.lines = text.split("\n");
    this.#length = text.length;
    const probe = layoutText(" ", { style: STYLE });
    this.lineHeight = probe.lines[0]!.bottom - probe.lines[0]!.top;
    probe.free();
  }

  get text(): string { return this.lines.join("\n"); }
  get collapsed(): boolean { return same(this.anchor, this.focus); }
  /** The selection's start and end, in document order. */
  get range(): [Point, Point] { return before(this.focus, this.anchor) ? [this.focus, this.anchor] : [this.anchor, this.focus]; }

  /** Line `line` as it shows: with the IME's composition at the caret. */
  shown(line: number): string {
    const text = this.lines[line]!;
    if (!this.composition || line !== this.focus.line) return text;
    return text.slice(0, this.focus.column) + this.composition.text + text.slice(this.focus.column);
  }
  /** The layout of line `line` as it shows, laid out again only when its text changed. */
  layout(line: number): TextLayout {
    const text = this.shown(line);
    const cached = this.#layouts.get(line);
    if (cached) {
      if (cached.text !== text) {
        cached.layout.setText(text);
        cached.text = text;
      }
      return cached.layout;
    }
    const layout = layoutText(text, { style: STYLE });
    this.#layouts.set(line, { text, layout });
    return layout;
  }
  /** The lines in the viewport, laid out; the layouts of the rest are let go. */
  visible(): { line: number; top: number; layout: TextLayout }[] {
    const first = Math.min(Math.floor(this.scrollTop / this.lineHeight), this.lines.length - 1);
    const last = Math.min(this.lines.length - 1, Math.ceil((this.scrollTop + this.viewportHeight) / this.lineHeight));
    for (const [line, { layout }] of this.#layouts) {
      if (line < first || line > last) {
        layout.free();
        this.#layouts.delete(line);
      }
    }
    const out = [];
    for (let line = first; line <= last; line++) out.push({ line, top: line * this.lineHeight - this.scrollTop, layout: this.layout(line) });
    return out;
  }

  /** The caret's box in the document (y from the first line's top), inside the composition at the IME's caret. */
  caret(): TextRect {
    const { line, column, upstream } = this.focus;
    const at = column + (this.composition ? (this.composition.cursor?.end ?? this.composition.text.length) : 0);
    const rect = this.layout(line).caretRect(at, upstream ? "upstream" : "downstream");
    return { ...rect, y: rect.y + line * this.lineHeight };
  }
  /** The boxes the selection paints on line `line`, and its composition's underline there. */
  marks(line: number): { selection: TextRect[]; composition: TextRect[] } {
    const layout = this.layout(line);
    const [start, end] = this.range;
    let selection: TextRect[] = [];
    if (!this.collapsed && start.line <= line && line <= end.line) {
      const from = line === start.line ? start.column : 0;
      const to = line === end.line ? end.column : this.lines[line]!.length;
      selection = layout.selectionRects(from, to);
      // The line break a selection crosses shows as a space's width.
      if (line < end.line) selection.push({ x: layout.caretRect(to).x, y: 0, width: 6, height: this.lineHeight });
    }
    const composition = this.composition && line === this.focus.line
      ? layout.selectionRects(this.focus.column, this.focus.column + this.composition.text.length)
      : [];
    return { selection, composition };
  }
  /** The place nearest to a point of the document. */
  pointAt(x: number, y: number): Point {
    const line = Math.max(0, Math.min(this.lines.length - 1, Math.floor(y / this.lineHeight)));
    const hit = this.layout(line).hitTest(x, y - line * this.lineHeight);
    return { line, column: hit.offset, upstream: hit.affinity === "upstream" };
  }

  /** Puts the caret (or, with `extend`, the selection's end) at `point`. */
  select(point: Point, extend = false): void {
    this.focus = point;
    if (!extend) this.anchor = point;
    this.#goalX = null;
  }
  /** The word at `point` (as Unicode cuts words, from its line's layout), selected. */
  selectWord(point: Point): void {
    const { start, end } = this.layout(point.line).wordAt(point.column);
    this.anchor = { line: point.line, column: start };
    this.focus = { line: point.line, column: end };
  }
  /** Scrolls the least that shows the caret's line in a viewport of `viewportHeight`. */
  reveal(): void {
    const top = this.focus.line * this.lineHeight;
    if (top < this.scrollTop) this.scrollTop = top;
    else if (top + this.lineHeight > this.scrollTop + this.viewportHeight) this.scrollTop = Math.max(0, top + this.lineHeight - this.viewportHeight);
  }
  scrollBy(delta: number): void {
    this.scrollTop = Math.max(0, Math.min(this.scrollTop + delta, this.lines.length * this.lineHeight - this.viewportHeight));
  }

  /** Where line `line` starts in the document, counted from the line asked for last (near it while typing or scrolling). */
  #offsetOf(line: number): number {
    let { line: at, offset } = this.#known;
    for (; at < line; at++) offset += this.lines[at]!.length + 1;
    for (; at > line; at--) offset -= this.lines[at - 1]!.length + 1;
    this.#known = { line, offset };
    return offset;
  }
  /**
   * What `textClient` tells assistive technology: the lines around the caret's, where they start
   * in the document and its length, and the selection in the document's offsets (a selection end
   * outside them at their edge).
   */
  accessibleValue(): AccessibleValue {
    const first = Math.max(0, this.focus.line - VALUE_LINES);
    const last = Math.min(this.lines.length - 1, this.focus.line + VALUE_LINES);
    const value = this.lines.slice(first, last + 1).join("\n");
    const valueOffset = this.#offsetOf(first);
    const offset = (point: Point) => {
      if (point.line < first) return valueOffset;
      if (point.line > last) return valueOffset + value.length;
      let at = valueOffset + point.column;
      for (let line = first; line < point.line; line++) at += this.lines[line]!.length + 1;
      return at;
    };
    return { value, valueOffset, documentLength: this.#length, selection: { anchor: offset(this.anchor), focus: offset(this.focus) }, first, last };
  }
  /** The point at the document's UTF-16 offset `at`, inside `accessibleValue()`'s lines. */
  #fromDocument(at: number): Point {
    let line = Math.max(0, this.focus.line - VALUE_LINES);
    at = Math.max(0, at - this.#offsetOf(line));
    while (line < this.lines.length - 1 && at > this.lines[line]!.length) at -= this.lines[line++]!.length + 1;
    return { line, column: Math.min(at, this.lines[line]!.length) };
  }

  textBetween(start: Point, end: Point): string {
    if (start.line === end.line) return this.lines[start.line]!.slice(start.column, end.column);
    return [this.lines[start.line]!.slice(start.column), ...this.lines.slice(start.line + 1, end.line), this.lines[end.line]!.slice(0, end.column)].join("\n");
  }
  /** Replaces `start` to `end` with `text`; where the inserted text ends. */
  #splice(start: Point, end: Point, text: string): Point {
    this.#length += text.length - this.textBetween(start, end).length;
    // Where the lines after the edit start moved.
    if (start.line < this.#known.line) this.#known = { line: 0, offset: 0 };
    const parts = text.split("\n");
    const last = parts.length - 1;
    const column = parts[last]!.length + (last === 0 ? start.column : 0);
    parts[0] = this.lines[start.line]!.slice(0, start.column) + parts[0];
    parts[last] = parts[last] + this.lines[end.line]!.slice(end.column);
    const removed = end.line - start.line + 1;
    // A long paste goes in without spreading its lines as arguments.
    if (parts.length > 1000) this.lines = [...this.lines.slice(0, start.line), ...parts, ...this.lines.slice(end.line + 1)];
    else this.lines.splice(start.line, removed, ...parts);
    return { line: start.line + last, column };
  }
  /** Replaces the selection (or `start` to `end`) with `text`, undoably, and puts the caret after it. */
  replace(text: string, [start, end]: [Point, Point] = this.range): void {
    const removed = this.textBetween(start, end);
    if (!text && !removed) return;
    const selection: [Point, Point] = [this.anchor, this.focus];
    const after = this.#splice(start, end, text);
    const edit: Edit = { at: start, removed, inserted: text, before: selection, after: [after, after] };
    const previous = this.#undo.at(-1);
    // Typing runs undo together, as a word at a time.
    if (previous && !removed && !previous.removed && same(previous.after[1], start) && !/\s/.test(text) && !/\s$/.test(previous.inserted)) {
      previous.inserted += text;
      previous.after = edit.after;
    } else {
      this.#undo.push(edit);
    }
    this.#redo.length = 0;
    this.select(after);
  }
  #apply(edit: Edit, undo: boolean): void {
    const [text, gone] = undo ? [edit.removed, edit.inserted] : [edit.inserted, edit.removed];
    const parts = gone.split("\n");
    const end = { line: edit.at.line + parts.length - 1, column: (parts.length === 1 ? edit.at.column : 0) + parts.at(-1)!.length };
    this.#splice(edit.at, end, text);
    [this.anchor, this.focus] = undo ? edit.before : edit.after;
  }

  /** Typing, or the IME's commit: replaces the composition (which ends) or the selection. */
  input(text: string): void {
    this.composition = null;
    this.replace(text.replace(/\r\n?/g, "\n"));
    this.reveal();
  }
  /** The IME's composition changed (`text` empty: it ended). It replaces the selection as it starts. */
  compose(event: CompositionEvent): void {
    if (!event.text) {
      this.composition = null;
      return;
    }
    if (!this.composition && !this.collapsed) this.replace("");
    this.composition = { text: event.text, cursor: event.cursor };
    this.reveal();
  }

  /** The caret one step from the focus by `command`; null for no move command. */
  #moved(command: string): Point | null {
    const { line, column } = this.focus;
    const layout = this.layout(line);
    const vertical = (lines: number): Point => {
      this.#goalX ??= layout.caretRect(column, this.focus.upstream ? "upstream" : "downstream").x;
      const target = Math.max(0, Math.min(this.lines.length - 1, line + lines));
      if (target === line) return { line, column: lines < 0 ? 0 : this.lines[line]!.length };
      const hit = this.layout(target).hitTest(this.#goalX, this.lineHeight / 2);
      return { line: target, column: hit.offset, upstream: hit.affinity === "upstream" };
    };
    const across = (direction: "left" | "right", unit: "character" | "word"): Point => {
      const position: TextPosition = { offset: column, affinity: this.focus.upstream ? "upstream" : "downstream" };
      const next = layout.moveVisually(position, direction, unit);
      if (next.offset !== column) return { line, column: next.offset, upstream: next.affinity === "upstream" };
      // At the line's end on screen the caret goes on to the next line, or back to the one before.
      const forward = (direction === "right") !== layout.rtl;
      if (forward && line < this.lines.length - 1) return { line: line + 1, column: 0 };
      if (!forward && line > 0) return { line: line - 1, column: this.lines[line - 1]!.length };
      return { line, column };
    };
    const page = Math.max(1, Math.floor(this.viewportHeight / this.lineHeight) - 1);
    switch (command) {
      case "moveLeft": return across("left", "character");
      case "moveRight": return across("right", "character");
      case "moveWordLeft": return across("left", "word");
      case "moveWordRight": return across("right", "word");
      case "moveUp": return vertical(-1);
      case "moveDown": return vertical(1);
      case "movePageUp": return vertical(-page);
      case "movePageDown": return vertical(page);
      case "moveLineStart": return { line, column: 0 };
      case "moveLineEnd": return { line, column: this.lines[line]!.length };
      case "moveDocumentStart": return { line: 0, column: 0 };
      case "moveDocumentEnd": return { line: this.lines.length - 1, column: this.lines.at(-1)!.length };
      default: return null;
    }
  }
  /** Where a deletion by `command` from the caret ends (in document order, the other end is the caret). */
  #deletion(command: string): Point {
    const { line, column } = this.focus;
    const text = this.lines[line]!;
    const backward = command.endsWith("Backward");
    if (backward && column === 0) return line > 0 ? { line: line - 1, column: this.lines[line - 1]!.length } : this.focus;
    if (!backward && column === text.length) return line < this.lines.length - 1 ? { line: line + 1, column: 0 } : this.focus;
    let at = column;
    if (command.startsWith("deleteWord")) {
      const step = backward ? -1 : 1;
      const char = () => text[backward ? at - 1 : at]!;
      const inside = () => (backward ? at > 0 : at < text.length);
      while (inside() && /\s/.test(char())) at += step;
      if (inside() && WORD.test(char())) while (inside() && WORD.test(char())) at += step;
      else if (inside()) at += step;
    } else {
      // A character as it shows: a grapheme (an emoji with its modifier, a letter and its accents).
      const layout = this.layout(line);
      at = backward ? layout.previousGrapheme(at) : layout.nextGrapheme(at);
    }
    return { line, column: at };
  }

  /** An editing command (a key, the edit menu, assistive technology). */
  command(event: TextCommandEvent): void {
    const { command, extend } = event;
    const moved = this.#moved(command);
    if (moved) {
      const goal = this.#goalX;
      if (!extend && !this.collapsed && (command === "moveLeft" || command === "moveRight")) {
        // A selection collapses to its end on that side, as it shows.
        const [start, end] = this.range;
        const rtl = this.layout(this.focus.line).rtl;
        this.select((command === "moveRight") !== rtl ? end : start);
      } else {
        this.select(moved, extend);
      }
      if (command === "moveUp" || command === "moveDown" || command === "movePageUp" || command === "movePageDown") this.#goalX = goal;
      this.reveal();
      return;
    }
    switch (command) {
      case "deleteBackward": case "deleteForward": case "deleteWordBackward": case "deleteWordForward": {
        if (this.collapsed) {
          const end = this.#deletion(command);
          this.replace("", before(end, this.focus) ? [end, this.focus] : [this.focus, end]);
        } else {
          this.replace("");
        }
        break;
      }
      case "insertParagraph": case "insertLineBreak": this.replace("\n"); break;
      case "insertTab": this.replace("  "); break;
      case "insertBacktab": {
        const line = this.focus.line;
        const indent = /^ {1,2}/.exec(this.lines[line]!)?.[0].length ?? 0;
        if (indent) {
          const column = Math.max(0, this.focus.column - indent);
          this.replace("", [{ line, column: 0 }, { line, column: indent }]);
          this.select({ line, column });
        }
        break;
      }
      case "selectAll": {
        this.anchor = { line: 0, column: 0 };
        this.focus = { line: this.lines.length - 1, column: this.lines.at(-1)!.length };
        return;
      }
      case "undo": case "redo": {
        const edit = (command === "undo" ? this.#undo : this.#redo).pop();
        if (!edit) return;
        this.#apply(edit, command === "undo");
        (command === "undo" ? this.#redo : this.#undo).push(edit);
        break;
      }
      case "copy": case "cut": {
        if (this.collapsed) return;
        void clipboard.writeText(this.textBetween(...this.range));
        if (command === "cut") this.replace("");
        break;
      }
      case "paste": if (event.text) this.replace(event.text); break;
      case "setSelection": {
        if (!event.selection) return;
        const anchor = this.#fromDocument(event.selection.anchor);
        this.focus = this.#fromDocument(event.selection.focus);
        this.anchor = anchor;
        break;
      }
      default: return;
    }
    this.reveal();
  }
}
