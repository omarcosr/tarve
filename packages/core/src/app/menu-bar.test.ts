import { describe, expect, test } from "bun:test";
import { createMenuBarController, type MenuBarItem } from "./menu-bar";

function host() {
  const sent: unknown[] = [];
  const hotkeys = new Map<string, () => void>();
  const opened: (number | null)[] = [];
  const edits: string[] = [];
  let updates = 0;
  return {
    sent, hotkeys, opened, edits, updates: () => updates,
    host: {
      send: (command: unknown) => sent.push(command),
      registerHotkey: (shortcut: string, handler: () => void) => { hotkeys.set(shortcut, handler); return () => hotkeys.delete(shortcut); },
      editAction: (action: string) => edits.push(action),
      update: () => { updates++; },
      openMenu: (index: number | null) => opened.push(index),
    },
  };
}

describe("menu bar controller", () => {
  test("a drawn bar keeps handlers here and registers accelerators, F10 and access keys", () => {
    const h = host();
    const menus = createMenuBarController(h.host as never);
    const ran: string[] = [];
    menus.set([
      { label: "&File", items: [{ id: "save", label: "&Save", accelerator: "Ctrl+S", onSelect: () => ran.push("save") }, { type: "separator" }, { id: "off", label: "Off", disabled: true, accelerator: "Ctrl+O", onSelect: () => ran.push("off") }] },
      { label: "&Edit", items: [{ label: "Undo", onSelect: () => ran.push("undo") }] },
      { label: "Plain", onSelect: () => ran.push("plain") },
    ]);
    expect(h.sent).toEqual([]);
    expect(h.updates()).toBe(1);
    const drawn = menus.drawn()!;
    expect(JSON.stringify(drawn)).not.toContain("onSelect");
    expect((drawn[1] as { items: { id: string }[] }).items[0]!.id).toBe("menu-1");
    menus.handler("save")?.();
    menus.handler("menu-2")?.();
    h.hotkeys.get("Ctrl+S")?.();
    expect(ran).toEqual(["save", "plain", "save"]);
    expect(h.hotkeys.has("Ctrl+O")).toBe(false);
    h.hotkeys.get("F10")?.();
    h.hotkeys.get("Alt+E")?.();
    expect(h.opened).toEqual([null, 1]);
    menus.set(null);
    expect(menus.drawn()).toBeNull();
    expect(h.hotkeys.size).toBe(0);
    expect(() => menus.set([{ id: "a", label: "A" }, { id: "a", label: "B" }])).toThrow(/duplicate/);
  });

  test("native: true sends the Win32 menu and switching back removes it", () => {
    const h = host();
    const menus = createMenuBarController(h.host as never);
    menus.set([{ label: "&File", items: [{ id: "save", label: "&Save", accelerator: "Ctrl+S" }, { type: "separator" }] }], { native: true });
    expect(h.sent.at(-1)).toEqual({ type: "menuBar", menu: [{ label: "&File", items: [{ id: "save", label: "&Save", accelerator: "Ctrl+S" }, { separator: true }] }] });
    expect(menus.drawn()).toBeNull();
    expect(h.hotkeys.has("F10")).toBe(false);
    menus.set([{ id: "x", label: "X" }]);
    expect(h.sent.at(-1)).toEqual({ type: "menuBar", menu: null });
    expect(menus.drawn()).not.toBeNull();
  });

  test("a drawn bar's Edit role is an Edit menu whose items run on the focused field, without hotkeys of their own", () => {
    const h = host();
    const menus = createMenuBarController(h.host as never);
    menus.set([{ label: "&File", items: [{ id: "quit", label: "Quit", accelerator: "Ctrl+Q", onSelect: () => {} }] }, { role: "edit" }]);
    const edit = menus.drawn()![1] as { label: string; items: { type?: string; id?: string; label?: string; accelerator?: string }[] };
    expect(edit.label).toBe("&Edit");
    // Redo is Ctrl+Y on Windows and Ctrl+Shift+Z on Linux and macOS, as their text fields take it.
    expect(edit.items.map(item => item.type === "separator" ? "-" : `${item.label} ${item.accelerator}`)).toEqual([
      "Undo Ctrl+Z", process.platform === "win32" ? "Redo Ctrl+Y" : "Redo Ctrl+Shift+Z", "-", "Cut Ctrl+X", "Copy Ctrl+C", "Paste Ctrl+V", "Delete Del", "-", "Select All Ctrl+A",
    ]);
    menus.handler(edit.items[5]!.id!)!();
    expect(h.edits).toEqual(["paste"]);
    expect([...h.hotkeys.keys()].sort()).toEqual(["Alt+E", "Alt+F", "Ctrl+Q", "F10"]);
  });

  test("native: the Edit role and radio items go to the system menu as such", () => {
    const h = host();
    const menus = createMenuBarController(h.host as never);
    menus.set([
      { label: "&View", items: [{ type: "radio", id: "s", label: "Small", group: "size" }, { type: "radio", id: "l", label: "Large", group: "size", checked: true }] },
      { role: "edit", label: "&Edit" },
    ], { native: true });
    expect(h.sent.at(-1)).toEqual({ type: "menuBar", menu: [
      { label: "&View", items: [{ id: "s", label: "Small", radio: "size" }, { id: "l", label: "Large", radio: "size", checked: true }] },
      { role: "edit", label: "&Edit" },
    ] });
    expect(h.edits).toEqual([]);
    expect(() => menus.set([{ role: "print" as never }], { native: true })).toThrow('unknown menu item role "print"');
  });

  test("a duplicate id anywhere in the bar is refused, native or drawn", () => {
    const h = host();
    const menus = createMenuBarController(h.host as never);
    const bar = [{ label: "&File", items: [{ id: "a", label: "A" }] }, { label: "&View", items: [{ id: "a", label: "A again" }] }];
    expect(() => menus.set(bar, { native: true })).toThrow('duplicate menu id "a"');
    expect(() => menus.set(bar)).toThrow('duplicate menu id "a"');
    expect(h.sent).toEqual([]);
  });

  test("an empty role label or accelerator is the system's", () => {
    const h = host();
    const menus = createMenuBarController(h.host as never);
    menus.set([{ role: "edit", label: "" }, { role: "copy", label: "", accelerator: "" }]);
    const [edit, copy] = menus.drawn()! as { label: string; accelerator?: string }[];
    expect([edit!.label, `${copy!.label} ${copy!.accelerator}`]).toEqual(["&Edit", "Copy Ctrl+C"]);
    menus.set([{ role: "copy", label: "" }], { native: true });
    expect(h.sent.at(-1)).toEqual({ type: "menuBar", menu: [{ role: "copy" }] });
  });

  test("code reading items as the first menu bars had them compiles", () => {
    // What tsc checks here: id, label, items, checked and onSelect read on any item but a separator.
    const walk = (items: readonly MenuBarItem[], out: string[] = []): string[] => {
      for (const item of items) {
        if (item.type === "separator") continue;
        const id: string | undefined = item.id;
        out.push(`${id ?? "-"} ${item.label ?? "-"}${item.checked ? " checked" : ""}${item.onSelect ? " handled" : ""}`);
        if (item.items) walk(item.items, out);
        if ("role" in item) continue;
        const label: string = item.label;
        out.push(label);
      }
      return out;
    };
    expect(walk([
      { label: "&File", items: [{ id: "save", label: "Save", onSelect: () => {} }, { type: "radio", label: "R", group: "g", checked: true }] },
      { role: "edit" },
    ])).toEqual(["- &File", "save Save handled", "Save", "- R checked", "R", "&File", "- -"]);
  });
});
