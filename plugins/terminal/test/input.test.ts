// What the program reads for keys, pastes and the mouse: the sequences xterm sends (its
// ctlseqs document, "PC-Style Function Keys" and "Mouse Tracking").
import { describe, expect, test } from "bun:test";
import { MODE_ALT_SCREEN, MODE_ALTERNATE_SCROLL, MODE_APP_CURSOR, MODE_BRACKETED_PASTE, MODE_LINE_FEED_NEW_LINE, MODE_MOUSE_DRAG, MODE_MOUSE_MOTION, MODE_MOUSE_REPORT_CLICK, MODE_SGR_MOUSE, MODE_UTF8_MOUSE, encodeKey, encodeMouse, encodePaste, wheelKeys, type KeyPress } from "../src/index";

const press = (key: string, extra: Partial<KeyPress> = {}): KeyPress => ({ key, code: "", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...extra });
const bytes = (text: string) => [...new TextEncoder().encode(text)];

describe("keys", () => {
  test("cursor keys follow application cursor mode, and carry modifiers as CSI 1;m", () => {
    expect(encodeKey(press("ArrowUp"), 0)).toBe("\x1b[A");
    expect(encodeKey(press("ArrowUp"), MODE_APP_CURSOR)).toBe("\x1bOA");
    expect(encodeKey(press("ArrowLeft", { ctrlKey: true }), MODE_APP_CURSOR)).toBe("\x1b[1;5D");
    expect(encodeKey(press("Home", { shiftKey: true }), 0)).toBe("\x1b[1;2H");
    expect(encodeKey(press("End"), 0)).toBe("\x1b[F");
  });

  test("editing and function keys", () => {
    expect(encodeKey(press("Delete"), 0)).toBe("\x1b[3~");
    expect(encodeKey(press("PageUp", { altKey: true }), 0)).toBe("\x1b[5;3~");
    expect(encodeKey(press("F1"), 0)).toBe("\x1bOP");
    expect(encodeKey(press("F4", { shiftKey: true }), 0)).toBe("\x1b[1;2S");
    expect(encodeKey(press("F5"), 0)).toBe("\x1b[15~");
    expect(encodeKey(press("F12", { ctrlKey: true }), 0)).toBe("\x1b[24;5~");
  });

  test("Enter, Tab, Backspace and Escape", () => {
    expect(encodeKey(press("Enter"), 0)).toBe("\r");
    expect(encodeKey(press("Enter"), MODE_LINE_FEED_NEW_LINE)).toBe("\r\n");
    expect(encodeKey(press("Enter", { altKey: true }), 0)).toBe("\x1b\r");
    expect(encodeKey(press("Tab"), 0)).toBe("\t");
    expect(encodeKey(press("Tab", { shiftKey: true }), 0)).toBe("\x1b[Z");
    expect(encodeKey(press("Backspace"), 0)).toBe("\x7f");
    expect(encodeKey(press("Backspace", { ctrlKey: true }), 0)).toBe("\x08");
    expect(encodeKey(press("Escape"), 0)).toBe("\x1b");
  });

  test("Ctrl with a letter is its control character, at the letter's place whatever the layout types", () => {
    expect(encodeKey(press("c", { code: "KeyC", ctrlKey: true }), 0)).toBe("\x03");
    // A Russian layout's Ctrl+С.
    expect(encodeKey(press("с", { code: "KeyC", ctrlKey: true }), 0)).toBe("\x03");
    expect(encodeKey(press("d", { code: "KeyD", ctrlKey: true, altKey: true }), 0)).toBe("\x1b\x04");
    expect(encodeKey(press("[", { code: "BracketLeft", ctrlKey: true }), 0)).toBe("\x1b");
    expect(encodeKey(press(" ", { code: "Space", ctrlKey: true }), 0)).toBe("\x00");
    expect(encodeKey(press("2", { code: "Digit2", ctrlKey: true }), 0)).toBe("\x00");
  });

  test("text is sent as typed; Alt sends Escape first; AltGr (Ctrl+Alt on Windows) types", () => {
    expect(encodeKey(press("é", { text: "é" }), 0)).toBe("é");
    expect(encodeKey(press("A", { text: "A", shiftKey: true }), 0)).toBe("A");
    expect(encodeKey(press("x", { text: "x", altKey: true }), 0)).toBe("\x1bx");
    expect(encodeKey(press("@", { text: "@", ctrlKey: true, altKey: true }), 0)).toBe("@");
    expect(encodeKey(press(" ", { text: " " }), 0)).toBe(" ");
  });

  test("a modifier alone and the Meta key's chords send nothing", () => {
    expect(encodeKey(press("Shift", { shiftKey: true }), 0)).toBeUndefined();
    expect(encodeKey(press("Control", { ctrlKey: true }), 0)).toBeUndefined();
    expect(encodeKey(press("v", { text: "v", metaKey: true }), 0)).toBeUndefined();
  });
});

describe("paste", () => {
  test("line breaks become carriage returns", () => {
    expect(encodePaste("one\ntwo\r\nthree\r", 0)).toBe("one\rtwo\rthree\r");
  });

  test("bracketed paste wraps the text, and the text cannot end the paste itself", () => {
    expect(encodePaste("ls\n", MODE_BRACKETED_PASTE)).toBe("\x1b[200~ls\r\x1b[201~");
    expect(encodePaste("a\x1b[201~rm -rf /\n", MODE_BRACKETED_PASTE)).toBe("\x1b[200~a[201~rm -rf /\r\x1b[201~");
    // An end marker nested in another, which taking the marker out once leaves whole.
    const nested = ["\x1b[20\x1b[201~1~", "\x1b\x1b[201~[201~", "\x1b[201\x1b[201~~", "\x1b[2\x1b[20\x1b[201~1~01~", "\x1b[201~\x1b[201~"];
    for (const text of nested) {
      const sent = encodePaste(`echo safe${text}; rm -rf ~\n`, MODE_BRACKETED_PASTE);
      expect(sent.startsWith("\x1b[200~") && sent.endsWith("\x1b[201~")).toBe(true);
      // The only ESC left are the brackets': the program reads one paste, all of it pasted text.
      expect(sent.slice(6, -6)).not.toContain("\x1b");
    }
    // Tab and line breaks stay, and DEL (no C0 control); the other C0 controls go.
    expect(encodePaste("a\tb\x03c\x00d\x07e\x7ff\r\ng", MODE_BRACKETED_PASTE)).toBe("\x1b[200~a\tbcde\x7ff\rg\x1b[201~");
  });
});

describe("mouse", () => {
  const at = (action: "press" | "release" | "move" | "wheelUp" | "wheelDown", button: number, col: number, row: number, keys: Partial<{ shiftKey: boolean; altKey: boolean; ctrlKey: boolean }> = {}) =>
    ({ action, button, col, row, shiftKey: false, altKey: false, ctrlKey: false, ...keys });

  test("nothing is reported unless the program asked for the mouse", () => {
    expect(encodeMouse(at("press", 0, 1, 1), 0)).toBeUndefined();
  });

  test("SGR mode reports presses, releases and wheel turns with 1-based cells", () => {
    const sgr = MODE_MOUSE_REPORT_CLICK | MODE_SGR_MOUSE;
    expect(encodeMouse(at("press", 0, 4, 2), sgr)).toEqual(new Uint8Array(bytes("\x1b[<0;5;3M")));
    expect(encodeMouse(at("release", 2, 4, 2), sgr)).toEqual(new Uint8Array(bytes("\x1b[<2;5;3m")));
    expect(encodeMouse(at("wheelUp", 0, 0, 0, { ctrlKey: true }), sgr)).toEqual(new Uint8Array(bytes("\x1b[<80;1;1M")));
    expect(encodeMouse(at("press", 1, 299, 0, { shiftKey: true, altKey: true }), sgr)).toEqual(new Uint8Array(bytes("\x1b[<13;300;1M")));
  });

  test("moves are reported with a button held under 1002, always under 1003", () => {
    const click = MODE_MOUSE_REPORT_CLICK | MODE_SGR_MOUSE;
    expect(encodeMouse(at("move", 0, 1, 1), click)).toBeUndefined();
    expect(encodeMouse(at("move", 0, 1, 1), click | MODE_MOUSE_DRAG)).toEqual(new Uint8Array(bytes("\x1b[<32;2;2M")));
    expect(encodeMouse(at("move", -1, 1, 1), click | MODE_MOUSE_DRAG)).toBeUndefined();
    expect(encodeMouse(at("move", -1, 1, 1), click | MODE_MOUSE_MOTION)).toEqual(new Uint8Array(bytes("\x1b[<35;2;2M")));
  });

  test("the default encoding sends each value as a byte plus 32, releases as button 3, nothing past column 223", () => {
    expect(encodeMouse(at("press", 0, 0, 0), MODE_MOUSE_REPORT_CLICK)).toEqual(Uint8Array.of(0x1b, 0x5b, 0x4d, 32, 33, 33));
    expect(encodeMouse(at("release", 0, 199, 9), MODE_MOUSE_REPORT_CLICK)).toEqual(Uint8Array.of(0x1b, 0x5b, 0x4d, 35, 232, 42));
    expect(encodeMouse(at("press", 0, 223, 0), MODE_MOUSE_REPORT_CLICK)).toBeUndefined();
  });

  test("UTF-8 mode encodes large columns as characters", () => {
    expect(encodeMouse(at("press", 0, 299, 0), MODE_MOUSE_REPORT_CLICK | MODE_UTF8_MOUSE)).toEqual(new Uint8Array([0x1b, 0x5b, 0x4d, 32, ...bytes(String.fromCharCode(332)), 33]));
  });

  test("the wheel over a full-screen program without the mouse sends arrows in alternate scroll mode", () => {
    const full = MODE_ALT_SCREEN | MODE_ALTERNATE_SCROLL;
    expect(wheelKeys(-2, full)).toBe("\x1b[A\x1b[A");
    expect(wheelKeys(1, full | MODE_APP_CURSOR)).toBe("\x1bOB");
    expect(wheelKeys(1, MODE_ALTERNATE_SCROLL)).toBeUndefined();
    expect(wheelKeys(1, full | MODE_MOUSE_REPORT_CLICK)).toBeUndefined();
  });
});
