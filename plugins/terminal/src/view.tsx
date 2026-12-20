// <Terminal session>: a terminal session drawn on a canvas, in a text client taking its keys as
// they come (`keys: "raw"`), what an IME or a soft keyboard commits and the edit menus' paste;
// screen readers read the screen as its value.
import { CanvasRenderingContext2D, Text, View, component, onMount, openExternal, signal, type ElementPointerEvent, type ElementWheelEvent, type SizeEvent, type TextCommandEvent, type TextKeyEvent, type ViewProps } from "@tarve/core";
import { MODE_ALT_SCREEN, MODE_MOUSE, cssColor, type Frame } from "./frame";
import { encodeKey, encodeMouse, wheelKeys, type KeyPress, type MouseAction } from "./input";
import { Painter, measureCell, type CellMetrics } from "./paint";
import type { TerminalAccess, TerminalSession } from "./session";

export interface TerminalProps {
  session: TerminalSession;
  /** Node id (default `terminal-<session id>`), the text client's; the canvas takes it with `-canvas`, an IME's composition with `-composition`. */
  id?: string;
  /** A monospace font (CSS family list); default `monospace`. */
  fontFamily?: string;
  /** Logical px; default 14. */
  fontSize?: number;
  /** Row height as a multiple of the font size; default 1.2. */
  lineHeight?: number;
  /** Blink a cursor the program asked to blink (`CSI 1 q`): a timer runs while it has focus. Default false: a steady cursor, no timer. */
  cursorBlink?: boolean;
  /** Copy the selection to the clipboard when the mouse button is released. */
  copyOnSelect?: boolean;
  /** Let the program write the clipboard (OSC 52). */
  allowClipboardWrite?: boolean;
  autoFocus?: boolean;
  /** The accessible name (default: the program's title, else "Terminal"). */
  ariaLabel?: string;
  /** Ctrl+click on an OSC 8 link, whatever its scheme (`file:` too). Default: http(s) and mailto links open with the system's handler, others do nothing. */
  onLink?: (uri: string) => void;
  style?: ViewProps["style"];
}

/** Quiet time after output before screen readers hear it and read the new screen. */
const SETTLE_MS = 300;
/** xterm's blink phase. */
const BLINK_MS = 530;

let measuring: CanvasRenderingContext2D | undefined;

/** OSC 52: text the program copies reaches the clipboard only when the app allowed it (`allowClipboardWrite`). */
export function programCopied(text: string, allowed: boolean | undefined, write: (text: string) => unknown): void {
  if (allowed === true) void write(text);
}

/** A Ctrl+clicked link: the app's `onLink` takes it; without one only web and mail links open (the program chose the link). */
export function followLink(uri: string, onLink: ((uri: string) => void) | undefined, open: (uri: string) => void = openExternal): void {
  if (onLink) onLink(uri);
  else if (/^(https?|mailto):/i.test(uri)) open(uri);
}

/**
 * The rows of the screen `after` that were not on the screen `before`, blank ones left out. Output
 * that scrolled the screen moved its rows: they are compared with the rows of `before` the scroll
 * that keeps most of them brought there (a frame's `shift` misses a scroll of a page or more).
 */
export function newLines(before: readonly string[], after: readonly string[]): string {
  let scrolled = 0, kept = -1;
  for (let distance = 0; distance < after.length; distance++) {
    for (const shift of distance ? [distance, -distance] : [0]) {
      let count = 0;
      for (let row = 0; row < after.length; row++) if (after[row]!.trim() && after[row] === before[row + shift]) count++;
      if (count > kept) { scrolled = shift; kept = count; }
    }
  }
  return after.filter((line, row) => line.trim() && line !== before[row + scrolled]).join("\n");
}

export const Terminal = component<TerminalProps>(initial => {
  let props = initial;
  const app = initial.session.app;
  const id = initial.id ?? `terminal-${initial.session.id}`;
  const canvasId = `${id}-canvas`;
  /** The cursor's cell where the last frame drew it (undefined while it is off the view). */
  let cursor: { col: number; row: number } | undefined;
  const cursorLeft = signal(0), cursorTop = signal(0);
  /** The IME's open composition, shown over the cells at the cursor. */
  let composition = "";
  let box = { width: 0, height: 0 };
  let scale = 0;
  let cell: CellMetrics | undefined, painter: Painter | undefined, font = "";
  let grid = { cols: 0, rows: 0 };
  let bitmap = { width: 0, height: 0 };
  let full = true, focused = false, mounted = false;
  let frameHandle = 0;
  let last: Pick<Frame, "mode" | "displayOffset" | "cursorBlinking" | "background" | "foreground"> = { mode: 0, displayOffset: 0, cursorBlinking: false, background: 0, foreground: 0 };
  let cursorOff = false, blink: ReturnType<typeof setInterval> | undefined;
  let settle: ReturnType<typeof setTimeout> | undefined;
  /** What screen readers read: the view's text, its cursor and selection. */
  let access: TerminalAccess = { text: "" };
  /** The program's screen as screen readers last heard it (not the history the view may show), and its grid. */
  let output: string[] = [], outputGrid = "";
  let pointer: { button: number; col: number; row: number; selecting: boolean; moved: boolean } | undefined;
  let wheel = 0;
  const session = () => props.session;

  const requestFrame = () => {
    if (!frameHandle && mounted) frameHandle = app.requestAnimationFrame(draw);
  };

  /** The cell size in bitmap pixels and the grid that fits the box. */
  const layout = () => {
    if (!scale || !box.width || !box.height) return;
    const family = props.fontFamily ?? "monospace", size = (props.fontSize ?? 14) * scale, lineHeight = props.lineHeight ?? 1.2;
    const key = `${family}|${size}|${lineHeight}`;
    if (key !== font) {
      font = key;
      cell = measureCell(measuring ??= new CanvasRenderingContext2D(1, 1), family, size, lineHeight);
      painter = new Painter(cell, family);
      full = true;
    }
    const width = Math.max(1, Math.round(box.width * scale)), height = Math.max(1, Math.round(box.height * scale));
    const cols = Math.max(2, Math.floor(width / cell!.width)), rows = Math.max(1, Math.floor(height / cell!.height));
    if (cols !== grid.cols || rows !== grid.rows) {
      grid = { cols, rows };
      session().resize(cols, rows, cell!.width, cell!.height);
    }
    if (width !== bitmap.width || height !== bitmap.height) {
      bitmap = { width, height };
      full = true;
      app.update();
    }
    requestFrame();
  };

  const measureScale = () => {
    void app.inspect().then(snapshot => {
      if (snapshot.scale === scale) return;
      scale = snapshot.scale;
      layout();
    });
  };

  function draw(): void {
    frameHandle = 0;
    if (!mounted || !painter || session().closed) return;
    const context = app.canvas(canvasId).getContext("2d");
    // The render giving the canvas its new size has not been committed yet.
    if (context.width !== bitmap.width || context.height !== bitmap.height) return requestFrame();
    const frame = session().takeFrame({ full, cursorOff, focused });
    full = false;
    painter.paint(context, frame, bitmap.width, bitmap.height);
    const coloursChanged = frame.background !== last.background || frame.foreground !== last.foreground;
    last = frame;
    if (coloursChanged) {
      // The margins past the last cell, and the IME's text, take the new colours.
      if (!frame.full) { full = true; requestFrame(); }
      app.update();
    }
    cursor = frame.cursorRow >= 0 ? { col: frame.cursorCol, row: frame.cursorRow } : undefined;
    if (cursor) {
      cursorLeft.value = cursor.col * cell!.width / scale;
      cursorTop.value = cursor.row * cell!.height / scale;
    }
    syncBlink();
    if (settle !== undefined) clearTimeout(settle);
    settle = setTimeout(settled, SETTLE_MS);
  }

  /** Output stopped: screen readers hear the new lines and the screen they read is the new one. */
  function settled(): void {
    settle = undefined;
    const s = session();
    if (s.closed) return;
    const shown = s.access(0, grid.rows);
    const live = (last.displayOffset ? s.text(last.displayOffset, grid.rows) : shown.text).split("\n");
    // A resize reflowed every row: none of them is new output.
    const added = `${grid.cols}x${grid.rows}` === outputGrid ? newLines(output, live) : "";
    output = live;
    outputGrid = `${grid.cols}x${grid.rows}`;
    if (focused && added) app.announce(added);
    if (shown.text === access.text && shown.cursor === access.cursor && shown.selection?.start === access.selection?.start && shown.selection?.end === access.selection?.end) return;
    access = shown;
    app.update();
  }

  function syncBlink(): void {
    const wanted = props.cursorBlink === true && focused && last.cursorBlinking;
    if (wanted && !blink) {
      blink = setInterval(() => { cursorOff = !cursorOff; requestFrame(); }, BLINK_MS);
    } else if (!wanted && blink) {
      clearInterval(blink);
      blink = undefined;
      if (cursorOff) { cursorOff = false; requestFrame(); }
    }
  }

  /** A key pressed in the terminal: clipboard and scrollback chords, else what the program reads. */
  function key(event: KeyPress): void {
    const s = session();
    const only = (ctrl: boolean, shift: boolean) => event.ctrlKey === ctrl && event.shiftKey === shift && !event.altKey && !event.metaKey;
    if ((only(true, true) && event.code === "KeyC") || (only(true, false) && event.key === "Insert")) return void copy();
    if ((only(true, true) && event.code === "KeyV") || (only(false, true) && event.key === "Insert")) return void paste();
    if (only(true, false) && event.code === "KeyC" && s.selection()) {
      void copy();
      return s.clearSelection();
    }
    if (only(false, true) && (event.key === "PageUp" || event.key === "PageDown") && !(last.mode & MODE_ALT_SCREEN)) {
      s.scroll((event.key === "PageUp" ? 1 : -1) * Math.max(1, grid.rows - 1));
      return;
    }
    const bytes = encodeKey(event, s.mode);
    if (bytes !== undefined) typed(bytes);
  }

  /** Keys go to the program as they go down; releases send nothing (xterm's keys). */
  function textKey(event: TextKeyEvent): void {
    if (event.phase === "down" && !session().closed) key(event);
  }

  /** The edit menus' Copy and Paste (the context menu, the menu bar's Edit role); nothing else reaches a raw client but from assistive technology. */
  function textCommand(event: TextCommandEvent): void {
    if (session().closed) return;
    if (event.command === "copy") void copy();
    else if (event.command === "paste" && event.text) void pasteText(event.text);
  }

  /** Input from the user: the view goes back to the screen, and the selection goes. */
  function typed(data: string): void {
    const s = session();
    if (last.displayOffset > 0) s.scrollTo("bottom");
    s.write(data);
  }

  async function copy(): Promise<void> {
    const text = session().selection();
    if (text) await app.clipboard.writeText(text);
  }

  async function paste(): Promise<void> {
    await pasteText(await app.clipboard.readText());
  }

  async function pasteText(text: string | null | undefined): Promise<void> {
    const s = session();
    if (!text || s.closed) return;
    if (last.displayOffset > 0) s.scrollTo("bottom");
    // Unread when the terminal closed, the paste is over; past the waiting limit it fails.
    await s.paste(text).catch((error: unknown) => { if (!s.closed) throw error; });
  }

  const cellAt = (x: number, y: number) => {
    const px = x * scale, py = y * scale;
    const col = Math.min(grid.cols - 1, Math.max(0, Math.floor(px / cell!.width)));
    const row = Math.min(grid.rows - 1, Math.max(0, Math.floor(py / cell!.height)));
    return { col, row, right: px - col * cell!.width > cell!.width / 2 };
  };

  const reportMouse = (action: MouseAction, button: number, col: number, row: number, keys: { shiftKey: boolean; altKey: boolean; ctrlKey: boolean }): boolean => {
    const bytes = encodeMouse({ action, button, col, row, ...keys }, session().mode);
    if (bytes) session().write(bytes);
    return bytes !== undefined;
  };

  function pointerDown(event: ElementPointerEvent): void {
    app.focus(id);
    if (!cell || session().closed) return;
    const { col, row, right } = cellAt(event.x, event.y);
    const s = session();
    // Shift keeps the mouse for selection while the program reports it, as in xterm.
    if (s.mode & MODE_MOUSE && !event.shiftKey) {
      if (reportMouse("press", event.button, col, row, event)) {
        pointer = { button: event.button, col, row, selecting: false, moved: false };
        app.capturePointer(id);
      }
      return;
    }
    if (event.button === 0) {
      if (event.ctrlKey) {
        const link = s.linkAt(col, row);
        if (link) return followLink(link, props.onLink);
      }
      const kind = event.clickCount >= 3 ? "line" : event.clickCount === 2 ? "word" : event.altKey ? "block" : "cell";
      s.select(kind, col, row, { right, extend: event.shiftKey && event.clickCount === 1 });
      pointer = { button: 0, col, row, selecting: true, moved: event.clickCount > 1 || event.shiftKey };
      app.capturePointer(id);
    } else if (event.button === 2) {
      // Windows Terminal's right click: copy the selection, or paste.
      if (s.selection()) {
        void copy();
        s.clearSelection();
      } else void paste();
    } else if (event.button === 1) void paste();
  }

  function pointerMove(point: { x: number; y: number }): void {
    if (!cell || session().closed) return;
    const { col, row, right } = cellAt(point.x, point.y);
    if (pointer?.selecting) {
      if (col === pointer.col && row === pointer.row && !pointer.moved) return;
      pointer.moved = true;
      session().select("cell", col, row, { right, extend: true });
    } else if (session().mode & MODE_MOUSE && (!pointer || col !== pointer.col || row !== pointer.row)) {
      if (pointer) { pointer.col = col; pointer.row = row; }
      reportMouse("move", pointer?.button ?? -1, col, row, { shiftKey: false, altKey: false, ctrlKey: false });
    }
  }

  function pointerUp(event: ElementPointerEvent): void {
    if (!pointer) return;
    const { col, row } = cellAt(event.x, event.y);
    if (pointer.selecting) {
      // A click without a drag selects nothing.
      if (!pointer.moved) session().clearSelection();
      else if (props.copyOnSelect) void copy();
    } else reportMouse("release", pointer.button, col, row, event);
    pointer = undefined;
    app.capturePointer(null);
  }

  function wheelTurn(event: ElementWheelEvent): void {
    if (!cell || session().closed) return;
    event.preventDefault();
    wheel += event.deltaY * scale / cell.height;
    const lines = Math.trunc(wheel);
    if (!lines) return;
    wheel -= lines;
    const s = session(), mode = s.mode;
    const { col, row } = cellAt(event.x, event.y);
    if (mode & MODE_MOUSE && !event.shiftKey) {
      for (let index = 0; index < Math.abs(lines); index++) reportMouse(lines < 0 ? "wheelUp" : "wheelDown", 0, col, row, event);
      return;
    }
    const keys = wheelKeys(lines, mode);
    if (keys) s.write(keys);
    else s.scroll(-lines);
  }

  onMount(() => {
    mounted = true;
    const offFrame = session().on("frame", requestFrame);
    const offClipboard = session().on("clipboard", text => programCopied(text, props.allowClipboardWrite, copied => app.clipboard.writeText(copied)));
    const offTitle = session().on("title", () => app.update());
    const offZoom = app.onZoomChange(measureScale);
    measureScale();
    requestFrame();
    return () => {
      mounted = false;
      offFrame(); offClipboard(); offTitle(); offZoom();
      if (frameHandle) app.cancelAnimationFrame(frameHandle);
      if (blink) clearInterval(blink);
      if (settle !== undefined) clearTimeout(settle);
    };
  });

  return next => {
    props = next;
    if (mounted && cell) layout();
    const label = props.ariaLabel ?? session().title ?? "Terminal";
    const cssWidth = bitmap.width / (scale || 1), cssHeight = bitmap.height / (scale || 1);
    const cellWidth = cell ? cell.width / scale : 0, cellHeight = cell ? cell.height / scale : 0;
    // Where the IME puts its candidates; a screen reader's caret is the cursor, or the selection.
    const caret = cursor && cell ? { x: cursor.col * cellWidth, y: cursor.row * cellHeight, width: cellWidth, height: cellHeight } : undefined;
    const selection = access.selection ? { anchor: access.selection.start, focus: access.selection.end }
      : access.cursor !== undefined ? { anchor: access.cursor, focus: access.cursor } : undefined;
    return (
      <View id={id} keepFocus autoFocus={props.autoFocus}
        textClient={{ keys: "raw", multiline: true, value: access.text, selection, caret }}
        onTextKey={textKey} onTextCommand={textCommand}
        onTextInput={event => {
          // A commit ends the open composition.
          if (composition) { composition = ""; app.update(); }
          if (event.text && !session().closed) typed(event.text);
        }}
        onComposition={event => { composition = event.text; app.update(); }}
        onFocus={() => { focused = true; if (!session().closed) session().focus(true); requestFrame(); }}
        onBlur={() => { focused = false; if (!session().closed) session().focus(false); syncBlink(); requestFrame(); }}
        style={{ position: "relative", overflow: "hidden", focus: { outlineWidth: 0 }, focusVisible: { outlineWidth: 0 }, ...props.style }}
        onSize={(size: SizeEvent) => {
          if (size.width === box.width && size.height === box.height) return;
          box = { width: size.width, height: size.height };
          if (scale) layout();
          measureScale();
        }}
        onPointerDown={pointerDown} onPointerMove={pointerMove} onPointerUp={pointerUp} onPointerCancel={pointerUp} onWheel={wheelTurn}
        aria={{ label }}>
        {bitmap.width > 0 ? <canvas id={canvasId} width={bitmap.width} height={bitmap.height} style={{ position: "absolute", left: 0, top: 0, width: cssWidth, height: cssHeight }} /> : null}
        {composition
          ? (
            <View id={`${id}-composition`} style={{ position: "absolute", left: cursorLeft, top: cursorTop, height: cellHeight, background: cssColor(last.background), pointerEvents: "none" }}>
              <Text style={{ fontFamily: props.fontFamily ?? "monospace", fontSize: props.fontSize ?? 14, lineHeight: `${cellHeight}px`, whiteSpace: "pre", textDecoration: "underline", foreground: last.foreground ? cssColor(last.foreground) : "#cccccc" }}>{composition}</Text>
            </View>
          )
          : null}
      </View>
    );
  };
});
