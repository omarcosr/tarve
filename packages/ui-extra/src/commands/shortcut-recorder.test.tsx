import { afterEach, describe, expect, test } from "bun:test";
import { Button, Column } from "@tarve/core";
import { cleanup, render, type RenderResult } from "@tarve/test";
import {
  ShortcutRecorder, ariaKeyShortcuts, attachShortcutRecorders, chosenShortcut, formatShortcut, readChord, shortcutConflicts,
  type KeyPress, type ShortcutChange, type ShortcutEntry,
} from "../index";

afterEach(cleanup);

type Modifiers = Partial<Pick<KeyPress, "ctrlKey" | "altKey" | "shiftKey" | "metaKey">>;
/** A press as a native `keyboard` event tells it: `shortcut` and `shortcutFallback` are native's names for it. */
const press = (key: string, code: string, modifiers: Modifiers = {}, shortcut?: string, shortcutFallback?: string): KeyPress => ({
  key, code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...modifiers,
  ...(shortcut === undefined ? {} : { shortcut }), ...(shortcutFallback === undefined ? {} : { shortcutFallback }),
});

describe("shortcut keys", () => {
  test("a press reads as app hotkeys match it: native's name, then the US key's for a letter of another script", () => {
    expect(readChord(press("k", "KeyK", { ctrlKey: true }, "Ctrl+K"))).toEqual({ kind: "shortcut", shortcut: { logical: "Ctrl+K" }, modifiers: ["Ctrl"], key: "K" });
    // A Russian layout: С sits where C is.
    expect(readChord(press("с", "KeyC", { ctrlKey: true, shiftKey: true }, "Ctrl+Shift+С", "Ctrl+Shift+C")))
      .toMatchObject({ shortcut: { logical: "Ctrl+Shift+С", physical: "Ctrl+Shift+C" } });
    // The Russian layout's full stop on the US slash key is Ctrl+/ to hotkeys, and Greek Shift+Q's `:` is Ctrl+Shift+Q.
    expect(readChord(press(".", "Slash", { ctrlKey: true }, "Ctrl+/"))).toEqual({ kind: "shortcut", shortcut: { logical: "Ctrl+/" }, modifiers: ["Ctrl"], key: "/" });
    expect(readChord(press(":", "KeyQ", { ctrlKey: true, shiftKey: true }, "Ctrl+Shift+Q"))).toMatchObject({ shortcut: { logical: "Ctrl+Shift+Q" }, key: "Q" });
    expect(readChord(press("!", "Digit1", { ctrlKey: true, shiftKey: true }, "Ctrl+Shift+!"))).toMatchObject({ shortcut: { logical: "Ctrl+Shift+!" } });
    expect(readChord(press(" ", "Space", { altKey: true }, "Alt+Space"))).toMatchObject({ shortcut: { logical: "Alt+Space" }, key: "Space" });
    expect(readChord(press("F5", "F5", {}, "F5"))).toMatchObject({ shortcut: { logical: "F5" }, key: "F5" });
    expect(readChord(press("Control", "ControlLeft", { ctrlKey: true }))).toEqual({ kind: "modifiers", modifiers: ["Ctrl"] });
    expect(readChord(press("MediaPlayPause", "MediaPlayPause"))).toEqual({ kind: "unsupported", key: "MediaPlayPause" });
    // A hotkey cannot name `+`.
    expect(readChord(press("+", "Equal", { ctrlKey: true, shiftKey: true }, "Ctrl+Shift++"))).toEqual({ kind: "unsupported", key: "+" });
    expect(readChord(press("CapsLock", "CapsLock"))).toBeUndefined();
  });

  test("conflicts are what app hotkeys would also run: the same keys, or the US keys for a letter of another script", () => {
    const entries: ShortcutEntry[] = [{ id: "copy", label: "Copy", keys: "ctrl+c" }, { id: "save", label: "Save", keys: "Control+S" }, { id: "own", label: "Own", keys: "Ctrl+С" }];
    expect(shortcutConflicts("Ctrl+S", entries).map(entry => entry.id)).toEqual(["save"]);
    expect(shortcutConflicts("Ctrl+S", entries, "save")).toEqual([]);
    expect(shortcutConflicts({ logical: "Ctrl+С", physical: "Ctrl+C" }, entries).map(entry => entry.id)).toEqual(["copy", "own"]);
    const comment = [{ id: "comment", label: "Comment", keys: "Ctrl+/" }];
    const fullStop = readChord(press(".", "Slash", { ctrlKey: true }, "Ctrl+/"));
    expect(fullStop?.kind === "shortcut" && shortcutConflicts(fullStop.shortcut, comment).map(entry => entry.id)).toEqual(["comment"]);
    expect(fullStop?.kind === "shortcut" && chosenShortcut(fullStop.shortcut, "physical")).toBe("Ctrl+/");
    expect(chosenShortcut({ logical: "Ctrl+С", physical: "Ctrl+C" }, "physical")).toBe("Ctrl+C");
    // AZERTY's A sits where Q is, but Latin layouts keep their own keys: native gives no fallback.
    expect(chosenShortcut({ logical: "Ctrl+A" }, "physical")).toBe("Ctrl+A");
    expect(chosenShortcut({ logical: "Ctrl+С", physical: "Ctrl+C" }, "logical")).toBe("Ctrl+С");
  });

  test("each platform writes shortcuts its own way", () => {
    expect(formatShortcut("ctrl+shift+k", "windows")).toBe("Ctrl+Shift+K");
    expect(formatShortcut("Meta+ArrowLeft", "windows")).toBe("Win+Left");
    expect(formatShortcut("Meta+Delete", "linux")).toBe("Super+Del");
    expect(formatShortcut("Ctrl+Alt+Shift+Meta+K", "mac")).toBe("⌃⌥⇧⌘K");
    expect(formatShortcut("Meta+Enter", "mac")).toBe("⌘↩");
    expect(ariaKeyShortcuts("ctrl+shift+k")).toBe("Control+Shift+K");
  });
});

describe("ShortcutRecorder", () => {
  async function setup(props: Partial<Parameters<typeof ShortcutRecorder>[0]> = {}) {
    const changes: [string | null, ShortcutChange][] = [];
    const recording: boolean[] = [];
    const view = await render(
      <Column gap={8}>
        <ShortcutRecorder id="rec" label="Save" platform="windows" onValueChange={(value, change) => changes.push([value, change])}
          onRecordingChange={value => recording.push(value)} {...props} />
        <Button id="other">Other</Button>
      </Column>,
    );
    attachShortcutRecorders(view.app);
    return { view, changes, recording };
  }
  const keyboard = (view: RenderResult, key: string, code: string, modifiers: Modifiers = {}, names: { shortcut?: string; fallback?: string; phase?: "down" | "up" } = {}) =>
    view.fireEvent.native({ type: "keyboard", phase: names.phase ?? "down", id: "rec-capture", repeat: false, ...press(key, code, modifiers, names.shortcut, names.fallback) });

  test("records the next chord with a modifier, shows it and gives focus back", async () => {
    const { view, changes, recording } = await setup();
    const button = view.getByRole("button", { name: "Save: Not set" });
    expect(button.node.aria?.description).toBe("Press Enter to record a new shortcut");
    await view.fireEvent.key("Enter", button);
    expect(recording).toEqual([true]);
    expect((await view.app.inspect()).focused).toBe("rec-capture");
    expect(view.getByRole("button", { name: "Save: press the new shortcut" })).toBeDefined();
    await keyboard(view, "Control", "ControlLeft", { ctrlKey: true });
    await keyboard(view, "Shift", "ShiftLeft", { ctrlKey: true, shiftKey: true });
    expect(view.getByText("Ctrl+Shift+…")).toBeDefined();
    await keyboard(view, "Shift", "ShiftLeft", { ctrlKey: true }, { phase: "up" });
    expect(view.getByText("Ctrl+…")).toBeDefined();
    await keyboard(view, "Shift", "ShiftLeft", { ctrlKey: true, shiftKey: true });
    await keyboard(view, "K", "KeyK", { ctrlKey: true, shiftKey: true }, { shortcut: "Ctrl+Shift+K" });
    expect(changes.map(([value]) => value)).toEqual(["Ctrl+Shift+K"]);
    expect(recording).toEqual([true, false]);
    expect(view.getByRole("button", { name: "Save: Ctrl+Shift+K" })).toBeDefined();
    expect(view.getByRole("status").name).toBe("Recorded Ctrl+Shift+K");
    expect((await view.app.inspect()).focused).toBe("rec");
  });

  test("refuses a shortcut another entry takes, a key alone, and keys no shortcut can name", async () => {
    const { view, changes } = await setup({ shortcuts: [{ id: "copy", label: "Copy", keys: "Ctrl+C" }] });
    await view.fireEvent.click("rec");
    await keyboard(view, "c", "KeyC", { ctrlKey: true }, { shortcut: "Ctrl+C" });
    expect(view.getByRole("alert").name).toBe("Ctrl+C is already used by Copy");
    await keyboard(view, "q", "KeyQ", {}, { shortcut: "Q" });
    expect(view.getByRole("alert").name).toBe("Hold Ctrl, Alt or Win with the key");
    await keyboard(view, "MediaPlayPause", "MediaPlayPause");
    expect(view.getByRole("alert").name).toBe("MediaPlayPause cannot be part of a shortcut");
    expect(changes).toEqual([]);
    // Still recording: the next chord is kept. An F-key needs no modifier.
    await keyboard(view, "F6", "F6", {}, { shortcut: "F6" });
    expect(changes.map(([value]) => value)).toEqual(["F6"]);
  });

  test("a letter of another script conflicts with the US key at its place, and records it with keys=physical", async () => {
    const { view, changes } = await setup({ keys: "physical", allowConflicts: true, shortcuts: [{ id: "copy", label: "Copy", keys: "Ctrl+C" }] });
    await view.fireEvent.click("rec");
    await keyboard(view, "с", "KeyC", { ctrlKey: true }, { shortcut: "Ctrl+С", fallback: "Ctrl+C" });
    expect(changes[0]![0]).toBe("Ctrl+C");
    expect(changes[0]![1]).toEqual({ recorded: { logical: "Ctrl+С", physical: "Ctrl+C" }, conflicts: [{ id: "copy", label: "Copy", keys: "Ctrl+C" }] });
    expect(view.getByRole("status").name).toBe("Also used by Copy");
  });

  test("punctuation and Shift's level on a non-Latin layout record what hotkeys match: the US keys", async () => {
    const { view, changes } = await setup({ shortcuts: [{ id: "comment", label: "Comment", keys: "Ctrl+/" }] });
    await view.fireEvent.click("rec");
    // The Russian layout's full stop sits on the US slash key.
    await keyboard(view, ".", "Slash", { ctrlKey: true }, { shortcut: "Ctrl+/" });
    expect(view.getByRole("alert").name).toBe("Ctrl+/ is already used by Comment");
    // Greek Shift+Q types `:`.
    await keyboard(view, ":", "KeyQ", { ctrlKey: true, shiftKey: true }, { shortcut: "Ctrl+Shift+Q" });
    expect(changes.map(([value]) => value)).toEqual(["Ctrl+Shift+Q"]);
  });

  test("Escape and leaving cancel; Backspace and the clear button clear", async () => {
    const { view, changes, recording } = await setup({ defaultValue: "Ctrl+S" });
    expect(view.getByRole("button", { name: "Save: Ctrl+S" })).toBeDefined();
    await view.fireEvent.click("rec");
    await view.fireEvent.key("Escape");
    expect((await view.app.inspect()).focused).toBe("rec");
    await view.fireEvent.click("rec");
    await view.fireEvent.click("other");
    expect(recording).toEqual([true, false, true, false]);
    expect(changes).toEqual([]);
    await view.fireEvent.click("rec");
    await keyboard(view, "Backspace", "Backspace", {}, { shortcut: "Backspace" });
    expect(changes.map(([value]) => value)).toEqual([null]);
    expect(view.getByRole("button", { name: "Save: Not set" })).toBeDefined();

    const second = await setup({ value: "Ctrl+P", platform: "mac" });
    expect(second.view.getByRole("button", { name: "Save: ⌃P" })).toBeDefined();
    await second.view.fireEvent.click(second.view.getByRole("button", { name: "Clear Save" }));
    expect(second.changes.map(([value]) => value)).toEqual([null]);
    // Controlled: the owner kept its value.
    expect(second.view.getByRole("button", { name: "Save: ⌃P" })).toBeDefined();
  });

  test("needs attachShortcutRecorders to hear keys", async () => {
    const errors: string[] = [];
    const view = await render(<ShortcutRecorder id="lonely" label="Find" />, { onError: event => errors.push(String((event.error as Error).message)) });
    await view.fireEvent.click("lonely");
    expect(errors[0]).toContain("attachShortcutRecorders(app)");
  });
});
