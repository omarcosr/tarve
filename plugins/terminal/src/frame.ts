// Reads the frames `tt_frame` writes (native/src/frame.rs documents the layout): the rows whose
// drawing changed since the frame taken before, each as runs of cells sharing colours and flags.

export const FRAME_VERSION = 1;
const HEADER_BYTES = 12 * 4;

/** Run flags. */
export const RUN_BOLD = 1;
export const RUN_ITALIC = 2;
export const RUN_UNDERLINE = 4;
export const RUN_DOUBLE_UNDERLINE = 8;
export const RUN_UNDERCURL = 16;
export const RUN_DOTTED_UNDERLINE = 32;
export const RUN_DASHED_UNDERLINE = 64;
export const RUN_STRIKEOUT = 128;
/** The cells belong to an OSC 8 hyperlink. */
export const RUN_LINK = 256;
export const RUN_CURSOR_BEAM = 512;
export const RUN_CURSOR_UNDERLINE = 1024;
export const RUN_CURSOR_HOLLOW = 2048;
/** One glyph (wide, combined or outside Latin) centred in its cells. */
export const RUN_CELL = 4096;

/** Terminal modes a frame carries (alacritty_terminal's `TermMode` bits). */
export const MODE_SHOW_CURSOR = 1;
export const MODE_APP_CURSOR = 1 << 1;
export const MODE_APP_KEYPAD = 1 << 2;
export const MODE_MOUSE_REPORT_CLICK = 1 << 3;
export const MODE_BRACKETED_PASTE = 1 << 4;
export const MODE_SGR_MOUSE = 1 << 5;
export const MODE_MOUSE_MOTION = 1 << 6;
export const MODE_LINE_FEED_NEW_LINE = 1 << 8;
export const MODE_FOCUS_IN_OUT = 1 << 11;
export const MODE_ALT_SCREEN = 1 << 12;
export const MODE_MOUSE_DRAG = 1 << 13;
export const MODE_UTF8_MOUSE = 1 << 14;
export const MODE_ALTERNATE_SCROLL = 1 << 15;
export const MODE_MOUSE = MODE_MOUSE_REPORT_CLICK | MODE_MOUSE_MOTION | MODE_MOUSE_DRAG;

export type CursorShape = "block" | "underline" | "beam" | "hollow" | "hidden";
const SHAPES: CursorShape[] = ["block", "underline", "beam", "hollow", "hidden"];

export interface FrameRun {
  /** First column and width in cells. */
  col: number;
  width: number;
  /** RGBA words, R in the low byte; `deco` 0 when the run has no decoration colour of its own. */
  fg: number;
  bg: number;
  deco: number;
  flags: number;
  /** The run's text, trailing blanks cut. */
  text: string;
}

export interface FrameRow { row: number; runs: FrameRun[] }

export interface Frame {
  /** Every row follows, to draw over a cleared canvas. */
  full: boolean;
  cols: number;
  rows: number;
  /** Rows drawn so far move up by it (down when negative) before the rows below are drawn. */
  shift: number;
  mode: number;
  /** Lines scrolled back into the history, and the history's size. */
  displayOffset: number;
  history: number;
  cursorCol: number;
  /** -1 when the cursor is not in the view. */
  cursorRow: number;
  cursorShape: CursorShape;
  cursorBlinking: boolean;
  /** The colours cells take when the program sets none. */
  background: number;
  foreground: number;
  changed: FrameRow[];
}

const decoder = new TextDecoder();

/** Decodes `length` bytes of `bytes`; throws on a frame of another version or a cut one. */
export function decodeFrame(bytes: Uint8Array, length = bytes.length): Frame {
  if (length < HEADER_BYTES) throw new Error(`terminal frame: ${length} bytes, the header alone takes ${HEADER_BYTES}`);
  const view = new DataView(bytes.buffer, bytes.byteOffset, length);
  const word = (at: number) => view.getUint32(at, true);
  if (word(0) !== FRAME_VERSION) throw new Error(`terminal frame version ${word(0)}, expected ${FRAME_VERSION}`);
  const size = word(8), cursor = word(28), shape = word(32), count = word(36);
  const changed: FrameRow[] = [];
  let at = HEADER_BYTES;
  for (let index = 0; index < count; index++) {
    const head = word(at);
    at += 4;
    const runs: FrameRun[] = [];
    for (let run = head >>> 16; run > 0; run--) {
      const place = word(at), meta = word(at + 16), textLength = meta >>> 16;
      runs.push({
        col: place & 0xffff, width: place >>> 16,
        fg: word(at + 4), bg: word(at + 8), deco: word(at + 12),
        flags: meta & 0xffff,
        text: textLength ? decoder.decode(bytes.subarray(at + 20, at + 20 + textLength)) : "",
      });
      at += 20 + ((textLength + 3) & ~3);
    }
    changed.push({ row: head & 0xffff, runs });
  }
  if (at !== length) throw new Error(`terminal frame: its rows end at byte ${at} of ${length}`);
  const cursorRow = cursor >>> 16;
  return {
    full: (word(4) & 1) !== 0,
    cols: size & 0xffff, rows: size >>> 16,
    shift: view.getInt32(12, true),
    mode: word(16),
    displayOffset: word(20), history: word(24),
    cursorCol: cursor & 0xffff, cursorRow: cursorRow === 0xffff ? -1 : cursorRow,
    cursorShape: SHAPES[shape & 0xff] ?? "block",
    cursorBlinking: (shape & 0x100) !== 0,
    background: word(40),
    foreground: word(44),
    changed,
  };
}

/** A frame colour as CSS: `rgba` holds R in its low byte. */
export function cssColor(rgba: number): string {
  return `rgb(${rgba & 0xff} ${(rgba >>> 8) & 0xff} ${(rgba >>> 16) & 0xff})`;
}
