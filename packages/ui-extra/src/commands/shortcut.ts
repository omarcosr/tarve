import { normalizeHotkey } from "@tarve/core";
import { hostPlatform, type ShortcutPlatform } from "./state";

/** What a `keyboard` event (`createApp(view, { keyboardEvents: true })`) says about a key press, as a DOM `KeyboardEvent`. */
export interface KeyPress {
  /** The key the active layout types (`"k"`, `"К"`, `"!"`) or a named key (`"ArrowLeft"`, `" "`, `"Control"`). */
  key: string;
  /** The key's place, by its US name (`"KeyK"`, `"Digit1"`, `"Space"`). */
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
  /**
   * The name app hotkeys match the press as (`"Ctrl+/"` for a Russian layout's `.` on the US
   * slash key); absent for a key no hotkey names (a modifier, a media key).
   */
  shortcut?: string;
  /** The US key's name hotkeys match next, for a letter of another script (`"Ctrl+C"` for `Ctrl+С`). */
  shortcutFallback?: string;
}

/**
 * A recorded shortcut in `normalizeHotkey`'s form, both ways an app hotkey matches its press:
 * `logical`, the key as hotkeys name it (matched first), and `physical`, the US key at the same
 * place, which hotkeys match next for a letter of another script (`app.registerHotkey`).
 */
export interface RecordedShortcut {
  logical: string;
  /** Only for a letter of another script. */
  physical?: string;
}

export type ChordReading =
  /** Only modifiers held so far: their names, in `normalizeHotkey`'s order. */
  | { kind: "modifiers"; modifiers: string[] }
  | { kind: "shortcut"; shortcut: RecordedShortcut; modifiers: string[]; key: string }
  /** A key no hotkey can name (a media key, `+`). */
  | { kind: "unsupported"; key: string };

const MODIFIER_KEYS = new Set(["Control", "Shift", "Alt", "AltGraph", "Meta", "Super", "Hyper", "Fn", "FnLock", "Symbol", "SymbolLock"]);
const IGNORED_KEYS = new Set(["CapsLock", "NumLock", "ScrollLock", "Dead", "Unidentified", "Process", "Compose"]);

const FUNCTION_KEY = /^F(?:[1-9]|1\d|2[0-4])$/;

function modifiersOf(press: KeyPress): string[] {
  const modifiers: string[] = [];
  if (press.ctrlKey) modifiers.push("Ctrl");
  if (press.altKey) modifiers.push("Alt");
  if (press.shiftKey) modifiers.push("Shift");
  if (press.metaKey) modifiers.push("Meta");
  return modifiers;
}

/** A shortcut string, or undefined when `normalizeHotkey` cannot take it (`Ctrl++`). */
function hotkey(parts: string[]): string | undefined {
  try {
    return normalizeHotkey(parts.join("+"));
  } catch {
    return undefined;
  }
}

const lastKey = (keys: string) => keys.slice(keys.lastIndexOf("+") + 1);

/**
 * What a key press records: its shortcut, both ways app hotkeys match it (the event's `shortcut`
 * and `shortcutFallback`, see `RecordedShortcut`), or the modifiers held so far.
 */
export function readChord(press: KeyPress): ChordReading | undefined {
  const modifiers = modifiersOf(press);
  if (MODIFIER_KEYS.has(press.key)) return { kind: "modifiers", modifiers };
  if (IGNORED_KEYS.has(press.key)) return undefined;
  const logical = press.shortcut === undefined ? undefined : hotkey([press.shortcut]);
  if (logical === undefined) return { kind: "unsupported", key: press.key };
  const physical = press.shortcutFallback === undefined ? undefined : hotkey([press.shortcutFallback]);
  return { kind: "shortcut", shortcut: physical === undefined ? { logical } : { logical, physical }, modifiers, key: lastKey(logical) };
}

/** Whether a shortcut needs no command modifier: an F-key, or a key alone (or with Shift) when bare keys are allowed. */
export function isBareShortcut(modifiers: readonly string[]): boolean {
  return !modifiers.some(modifier => modifier !== "Shift");
}

export function isFunctionKey(key: string): boolean {
  return FUNCTION_KEY.test(key);
}

/**
 * The shortcut a recorder keeps: `logical`, or with `"physical"` the US key at the press's place
 * where app hotkeys match it by place (a letter of another script), so it reads the same on every
 * layout. Elsewhere hotkeys match the key as `logical` names it, and the US key there might never fire.
 */
export function chosenShortcut(recorded: RecordedShortcut, keys: "logical" | "physical"): string {
  return keys === "physical" ? recorded.physical ?? recorded.logical : recorded.logical;
}

export interface ShortcutEntry {
  id: string;
  /** Its name, for the conflict message ("Save"). */
  label: string;
  /** Its shortcut, as `app.registerHotkey` takes it. */
  keys: string;
}

/**
 * The entries a recorded press would also run, as app hotkeys match it: an entry with its keys,
 * or with the US keys at the same places when the key is a letter of another script
 * (`Ctrl+С` on a Russian layout also runs a `Ctrl+C` hotkey when none is `Ctrl+С`).
 */
export function shortcutConflicts(shortcut: RecordedShortcut | string, entries: readonly ShortcutEntry[], except?: string): ShortcutEntry[] {
  const recorded: RecordedShortcut = typeof shortcut === "string" ? { logical: normalizeHotkey(shortcut) } : shortcut;
  const names = new Set([recorded.logical]);
  if (recorded.physical) names.add(recorded.physical);
  return entries.filter(entry => {
    if (entry.id === except) return false;
    const keys = hotkey([entry.keys]);
    return keys !== undefined && names.has(keys);
  });
}

const MAC_MODIFIERS: Record<string, string> = { Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Meta: "⌘" };
const MAC_KEYS: Record<string, string> = {
  ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", Enter: "↩", Escape: "⎋", Backspace: "⌫",
  Delete: "⌦", Tab: "⇥", PageUp: "⇞", PageDown: "⇟", Home: "↖", End: "↘", Space: "Space",
};
const PC_KEYS: Record<string, string> = {
  ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right", Escape: "Esc", Delete: "Del",
  Insert: "Ins", PageUp: "PgUp", PageDown: "PgDn",
};

function partsOf(keys: string): { modifiers: string[]; key: string } {
  const canonical = normalizeHotkey(keys);
  const parts = canonical.split("+");
  return { modifiers: parts.slice(0, -1), key: parts[parts.length - 1]! };
}

/** Modifier names (`Ctrl`, `Alt`, `Shift`, `Meta`) as the platform writes them. */
export function modifierNames(modifiers: readonly string[], platform: ShortcutPlatform = hostPlatform()): string[] {
  if (platform === "mac") return modifiers.map(modifier => MAC_MODIFIERS[modifier] ?? modifier);
  const meta = platform === "windows" ? "Win" : "Super";
  return modifiers.map(modifier => modifier === "Meta" ? meta : modifier);
}

/** The parts `formatShortcut` shows as key caps, in order. */
export function shortcutKeys(keys: string, platform: ShortcutPlatform = hostPlatform()): string[] {
  const { modifiers, key } = partsOf(keys);
  return [...modifierNames(modifiers, platform), (platform === "mac" ? MAC_KEYS : PC_KEYS)[key] ?? key];
}

/**
 * A shortcut as the platform writes it: `⌃⇧K` on macOS (Control, Option, Shift, Command), else
 * `Ctrl+Shift+K` with the Meta key as `Win` (Windows) or `Super` (Linux).
 */
export function formatShortcut(keys: string, platform: ShortcutPlatform = hostPlatform()): string {
  return shortcutKeys(keys, platform).join(platform === "mac" ? "" : "+");
}

/** The shortcut as WAI-ARIA's `aria-keyshortcuts` writes it (`Control+Shift+K`). */
export function ariaKeyShortcuts(keys: string): string {
  const { modifiers, key } = partsOf(keys);
  return [...modifiers.map(modifier => modifier === "Ctrl" ? "Control" : modifier), key].join("+");
}

/** The fields of a native `keyboard` event the recorders read. */
interface KeyboardEventLike extends KeyPress {
  type: string;
  phase: "down" | "up";
  id: string | null;
  repeat: boolean;
}

/** What a recorder needs from `createApp(...)`'s handle; `AppHandle` satisfies it. */
export interface ShortcutRecorderApp {
  onEvent(listener: (event: { type: string }) => void): () => void;
  /** Settles once the app closed: it detaches then. */
  readonly closed?: Promise<unknown>;
}

const recorders = new Map<string, (press: KeyboardEventLike) => void>();
let attached = 0;

/** Routes key presses to the recorder whose capture node has focus (its id). */
export function listenForShortcut(id: string, listener: ((press: KeyboardEventLike) => void) | undefined): void {
  if (listener) recorders.set(id, listener);
  else recorders.delete(id);
}

export function shortcutRecordersAttached(): boolean {
  return attached > 0;
}

/**
 * Lets `ShortcutRecorder`s of `app` hear the keys pressed while they record: needs
 * `createApp(view, { keyboardEvents: true })`, the only way modifiers with letters reach an app.
 * Returns the detach; closing the app detaches too.
 */
export function attachShortcutRecorders(app: ShortcutRecorderApp): () => void {
  attached++;
  const stop = app.onEvent(event => {
    if (event.type !== "keyboard") return;
    const press = event as KeyboardEventLike;
    if (press.id !== null) recorders.get(press.id)?.(press);
  });
  let done = false;
  const detach = () => {
    if (done) return;
    done = true;
    attached--;
    stop();
  };
  void app.closed?.then(detach, detach);
  return detach;
}
