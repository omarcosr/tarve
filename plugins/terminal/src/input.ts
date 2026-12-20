// What the program reads for a key, a paste or the mouse, as xterm sends them, given the modes
// the program set (a frame's `mode`).
import { MODE_ALT_SCREEN, MODE_ALTERNATE_SCROLL, MODE_APP_CURSOR, MODE_BRACKETED_PASTE, MODE_LINE_FEED_NEW_LINE, MODE_MOUSE, MODE_MOUSE_DRAG, MODE_MOUSE_MOTION, MODE_SGR_MOUSE, MODE_UTF8_MOUSE } from "./frame";

/** A key press as a text client's `textKey` event reports it (DOM `key` and `code`). */
export interface KeyPress {
  key: string;
  code: string;
  /** What the press types (dead keys and AltGr applied). */
  text?: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

const ESC = "\x1b";
/** Keys sent as `CSI 1 ; m X` with modifiers, `CSI X` (or `SS3 X` in application cursor mode) without. */
const CURSOR: Record<string, string> = { ArrowUp: "A", ArrowDown: "B", ArrowRight: "C", ArrowLeft: "D", Home: "H", End: "F" };
/** Keys sent as `CSI n ~` (`CSI n ; m ~` with modifiers). */
const TILDE: Record<string, number> = { Insert: 2, Delete: 3, PageUp: 5, PageDown: 6, F5: 15, F6: 17, F7: 18, F8: 19, F9: 20, F10: 21, F11: 23, F12: 24 };
/** F1–F4: `SS3 X` (`CSI 1 ; m X` with modifiers). */
const SS3: Record<string, string> = { F1: "P", F2: "Q", F3: "R", F4: "S" };
/** Ctrl with a punctuation key: the control character xterm sends. */
const CTRL_PUNCTUATION: Record<string, string> = {
  "@": "\x00", " ": "\x00", "2": "\x00", "[": ESC, "3": ESC, "\\": "\x1c", "4": "\x1c", "]": "\x1d", "5": "\x1d",
  "^": "\x1e", "6": "\x1e", "_": "\x1f", "-": "\x1f", "/": "\x1f", "7": "\x1f", "8": "\x7f", "?": "\x7f",
};

/** xterm's modifier parameter: 1 + Shift 1, Alt 2, Ctrl 4, Meta 8. */
function modifiers(key: KeyPress): number {
  return 1 + (key.shiftKey ? 1 : 0) + (key.altKey ? 2 : 0) + (key.ctrlKey ? 4 : 0) + (key.metaKey ? 8 : 0);
}

/** The bytes a key press sends (as a string of UTF-16 code units), or undefined for none (a modifier alone). */
export function encodeKey(key: KeyPress, mode: number): string | undefined {
  const m = modifiers(key);
  const cursor = CURSOR[key.key];
  if (cursor) return m > 1 ? `${ESC}[1;${m}${cursor}` : `${ESC}${mode & MODE_APP_CURSOR ? "O" : "["}${cursor}`;
  const tilde = TILDE[key.key];
  if (tilde !== undefined) return m > 1 ? `${ESC}[${tilde};${m}~` : `${ESC}[${tilde}~`;
  const ss3 = SS3[key.key];
  if (ss3) return m > 1 ? `${ESC}[1;${m}${ss3}` : `${ESC}O${ss3}`;
  const alt = key.altKey && !key.ctrlKey ? ESC : "";
  switch (key.key) {
    case "Enter": return alt + (mode & MODE_LINE_FEED_NEW_LINE ? "\r\n" : "\r");
    case "Tab": return key.shiftKey ? `${ESC}[Z` : alt + "\t";
    case "Backspace": return alt + (key.ctrlKey ? "\x08" : "\x7f");
    case "Escape": return alt + ESC;
  }
  if (key.metaKey) return undefined;
  // Windows reports AltGr as Ctrl+Alt: a character it types is text.
  if (key.text !== undefined && (!key.ctrlKey || key.altKey)) return alt + key.text;
  if (key.ctrlKey) {
    // The letter at the key's place, so a non-Latin layout's Ctrl+С is Ctrl+C.
    const letter = /^Key([A-Z])$/.exec(key.code)?.[1];
    const control = letter ? String.fromCharCode(letter.charCodeAt(0) - 64) : CTRL_PUNCTUATION[key.key] ?? CTRL_PUNCTUATION[key.code.replace(/^Digit/, "")];
    if (control !== undefined) return (key.altKey ? ESC : "") + control;
    return undefined;
  }
  if (key.key === " " || key.key === "Space") return alt + " ";
  return undefined;
}

/**
 * Pasted text as the program reads it: line breaks as Enter sends them, and between
 * `CSI 200 ~` and `CSI 201 ~` in bracketed paste mode. There the text keeps no ESC and no other
 * C0 control but Tab and the line breaks, so no part of it can end the paste early.
 */
export function encodePaste(text: string, mode: number): string {
  const lines = text.replace(/\r\n?|\n/g, "\r");
  if (!(mode & MODE_BRACKETED_PASTE)) return lines;
  return `${ESC}[200~${lines.replace(/[\x00-\x08\x0b\x0c\x0e-\x1f]/g, "")}${ESC}[201~`;
}

export type MouseAction = "press" | "release" | "move" | "wheelUp" | "wheelDown";

export interface MouseReport {
  action: MouseAction;
  /** 0 left, 1 middle, 2 right; for `move`, the button held (-1 none). */
  button: number;
  col: number;
  row: number;
  shiftKey: boolean;
  altKey: boolean;
  ctrlKey: boolean;
}

const encoder = new TextEncoder();

/** What a mouse event reports to a program that asked for it (`CSI ? 1000/1002/1003 h`); undefined when it did not. */
export function encodeMouse(report: MouseReport, mode: number): Uint8Array | undefined {
  if (!(mode & MODE_MOUSE)) return undefined;
  let code: number;
  switch (report.action) {
    case "press": code = report.button; break;
    case "release": code = mode & MODE_SGR_MOUSE ? report.button : 3; break;
    case "wheelUp": code = 64; break;
    case "wheelDown": code = 65; break;
    case "move":
      if (report.button < 0 ? !(mode & MODE_MOUSE_MOTION) : !(mode & (MODE_MOUSE_DRAG | MODE_MOUSE_MOTION))) return undefined;
      code = 32 + (report.button < 0 ? 3 : report.button);
      break;
  }
  code += (report.shiftKey ? 4 : 0) + (report.altKey ? 8 : 0) + (report.ctrlKey ? 16 : 0);
  const col = report.col + 1, row = report.row + 1;
  if (mode & MODE_SGR_MOUSE) return encoder.encode(`${ESC}[<${code};${col};${row}${report.action === "release" ? "m" : "M"}`);
  // UTF-8 mode encodes each value as a character, up to column 2015; the default one sends each as
  // a byte, up to 223, past which nothing is sent.
  if (mode & MODE_UTF8_MOUSE) {
    return col > 2015 || row > 2015 ? undefined : encoder.encode(`${ESC}[M${String.fromCharCode(32 + code, 32 + col, 32 + row)}`);
  }
  return col > 223 || row > 223 ? undefined : Uint8Array.of(0x1b, 0x5b, 0x4d, 32 + code, 32 + col, 32 + row);
}

/**
 * The wheel over a full-screen program that did not ask for the mouse (`less`, `vim` without
 * `mouse`): arrow keys, as xterm's alternate scroll mode sends them. Undefined outside it.
 */
export function wheelKeys(lines: number, mode: number): string | undefined {
  if ((mode & (MODE_ALT_SCREEN | MODE_ALTERNATE_SCROLL)) !== (MODE_ALT_SCREEN | MODE_ALTERNATE_SCROLL) || mode & MODE_MOUSE || lines === 0) return undefined;
  const arrow = `${ESC}${mode & MODE_APP_CURSOR ? "O" : "["}${lines < 0 ? "A" : "B"}`;
  return arrow.repeat(Math.abs(lines));
}
