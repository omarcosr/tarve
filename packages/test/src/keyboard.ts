import { normalizeHotkey } from "@tarve/core";
import { shortcutKey } from "@tarve/headless";

/** The modifiers a chord holds, as `normalizeHotkey` names them. */
export interface Modifiers { ctrl: boolean; alt: boolean; shift: boolean; meta: boolean }

export interface Chord {
  modifiers: Modifiers;
  /** The key the layout gives (`S`, `Enter`, `ArrowLeft`, `F5`): what DOM key events carry. */
  key: string;
  /** The key shortcuts match first: `key`, or the US key at its place where that means it (Hebrew's `/` at `KeyQ`: `Q`). */
  shortcut: string;
  /** The physical key, as a DOM `code` (`KeyS`, `Enter`, `Digit1`). */
  code: string;
  /** The US key at that place, which shortcuts match after `shortcut` (`Ctrl+С` at `KeyC`: `C`). */
  fallback?: string;
  /** What the key types without Ctrl or Meta held, or undefined for a key that types nothing. */
  text?: string;
}

export interface ChordOptions {
  /**
   * The physical key, as a DOM `code` (`KeyC`): when the chord's key is a letter of a non-Latin
   * script (`Ctrl+С` on a Russian layout at `KeyC`), shortcuts match the US key at that place too,
   * and Tarve's own commands (copy, select all, undo) read it, as on a desktop. Latin layouts
   * (AZERTY's `Ctrl+A` at `KeyQ`, QWERTZ, Dvorak) keep their own keys. Default: the US layout's
   * key for the chord's key.
   */
  code?: string;
  /**
   * Whether the layout types Latin letters, as Windows and macOS tell Tarve (the render's
   * `platform`): on one that does not, a key typing punctuation or a digit means the US key at its
   * place (Hebrew's `/` at `KeyQ` is Ctrl+Q). Other platforms do not tell, and there it keeps its
   * own. Default: not told.
   */
  latinLayout?: boolean;
  /**
   * What the key types with no modifier held: its script decides as the key's own would (Hebrew's
   * `Ctrl+Shift+>` at `Comma`, a key that types `ת`, matches `>`, then the US `<`). Default: the
   * chord's key.
   */
  unmodified?: string;
  /** AltGr is held: the character the key types is its own shortcut, with no US key (`€` at `KeyE`). Default false. */
  altGr?: boolean;
  /** What the key types (a layout's character). Default: a letter, lower case unless Shift is held; another character as it is; Space a space. */
  text?: string;
}

const NAMED = new Set(["Escape", "Enter", "Space", "Backspace", "Delete", "Tab", "Home", "End", "PageUp", "PageDown", "Insert", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);
const PUNCTUATION: Record<string, string> = {
  Minus: "-", Equal: "=", BracketLeft: "[", BracketRight: "]", Backslash: "\\", Semicolon: ";", Quote: "'",
  Comma: ",", Period: ".", Slash: "/", Backquote: "`",
};

/** The DOM `code` of the US layout's key `key`. */
function usCode(key: string): string {
  if (/^[A-Z]$/.test(key)) return `Key${key}`;
  if (/^\d$/.test(key)) return `Digit${key}`;
  if (NAMED.has(key) || /^F\d+$/.test(key)) return key;
  return Object.entries(PUNCTUATION).find(([, char]) => char === key)?.[0] ?? "Unidentified";
}

/** Parses `Ctrl+Shift+S` (any `normalizeHotkey` spelling). */
export function parseChord(chord: string, options: ChordOptions = {}): Chord {
  const parts = normalizeHotkey(chord).split("+");
  const key = parts.pop()!;
  const has = (name: string) => parts.includes(name);
  const modifiers = { ctrl: has("Ctrl"), alt: has("Alt"), shift: has("Shift"), meta: has("Meta") };
  const code = options.code ?? usCode(key);
  // As native decides it, on the platform the render runs as.
  const { unmodified, altGr, latinLayout } = options;
  const { key: shortcut, fallback } = shortcutKey({ key, code, unmodified, shift: modifiers.shift, altGr, platform: process.platform, latinLayout });
  const text = options.text ?? (key === "Space" ? " " : [...key].length === 1 ? (modifiers.shift ? key : key.toLowerCase()) : undefined);
  return { modifiers, key, shortcut, code, ...(fallback ? { fallback } : {}), ...(text !== undefined ? { text } : {}) };
}

/** The `shortcut` name of `key` held with `modifiers`, as hotkeys and accelerators are matched (`Ctrl+Alt+Shift+Meta+Key`). */
export function shortcutName(key: string, modifiers: Modifiers): string {
  return [modifiers.ctrl && "Ctrl", modifiers.alt && "Alt", modifiers.shift && "Shift", modifiers.meta && "Meta", key].filter(Boolean).join("+");
}

/** The DOM `KeyboardEvent.key` of a chord's key. */
export function domKey(chord: Chord): string {
  if (chord.key === "Space") return " ";
  return chord.text ?? chord.key;
}

/** Keys a focused, editable text field types, edits and moves the caret with, alone or with Shift: no hotkey takes them. */
function fieldConsumes(key: string, modifiers: Modifiers): boolean {
  if (modifiers.ctrl || modifiers.alt || modifiers.meta) return false;
  return [...key].length === 1 || ["Space", "Enter", "Backspace", "Delete", "Tab", "Home", "End", "PageUp", "PageDown", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(key);
}

/** Editing chords a focused text field handles itself: clipboard, select all, undo, word moves. */
function editingShortcut(key: string, modifiers: Modifiers): boolean {
  if (!(modifiers.ctrl || modifiers.meta) || modifiers.alt) return false;
  if ([...key].length === 1) return ["A", "C", "V", "X", "Z", "Y"].includes(key.toUpperCase());
  return ["Backspace", "Delete", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "Insert"].includes(key);
}

/** Whether a focused editable text field keeps the key from app shortcuts. */
export function fieldKeepsKey(key: string, modifiers: Modifiers): boolean {
  return fieldConsumes(key, modifiers) || editingShortcut(key, modifiers);
}

/**
 * The name the native tree takes for a key and its modifiers (`ShiftArrowLeft`, `WordLeft`,
 * `SelectAll`, `Undo`…), or undefined for a key it has none for: what a desktop window sends it.
 * `mac`: the word modifier is Alt (Ctrl elsewhere), and Meta+A selects all.
 */
export function treeKeyName(key: string, modifiers: Modifiers, mac: boolean): string | undefined {
  const { shift, alt } = modifiers;
  const command = modifiers.ctrl || modifiers.meta;
  const word = mac ? alt : modifiers.ctrl;
  switch (key) {
    case "Tab": return shift ? "ShiftTab" : "Tab";
    case "Enter": return command ? "ModEnter" : shift ? "ShiftEnter" : "Enter";
    case "Space": return command ? "ModSpace" : shift ? "ShiftSpace" : "Space";
    case "Backspace": return word ? "WordBackspace" : "Backspace";
    case "Delete": return word ? "WordDelete" : "Delete";
    case "ArrowLeft":
    case "ArrowRight": {
      const side = key.slice("Arrow".length);
      if (word) return shift ? `ShiftWord${side}` : `Word${side}`;
      return shift ? `Shift${key}` : key;
    }
    case "Home":
    case "End":
      if (command) return shift ? `ShiftMod${key}` : `Mod${key}`;
      return shift ? `Shift${key}` : key;
    case "ArrowUp":
    case "ArrowDown":
    case "PageUp":
    case "PageDown":
      return shift ? `Shift${key}` : key;
    case "F10": return shift && !command && !alt ? "ContextMenu" : undefined;
  }
  const upper = key.toUpperCase();
  if ((modifiers.ctrl || (mac && modifiers.meta)) && upper === "A") return "SelectAll";
  if (modifiers.ctrl && upper === "Z") return shift ? "Redo" : "Undo";
  if (modifiers.ctrl && upper === "Y") return "Redo";
  return undefined;
}

/** Ctrl+C, Ctrl+X and Ctrl+V: the clipboard key the native tree runs (`Copy`, `Cut`, `Paste`). */
export function clipboardKey(key: string, modifiers: Modifiers): "Copy" | "Cut" | "Paste" | undefined {
  if (!modifiers.ctrl) return undefined;
  switch (key.toUpperCase()) {
    case "C": return "Copy";
    case "X": return "Cut";
    case "V": return "Paste";
    default: return undefined;
  }
}
