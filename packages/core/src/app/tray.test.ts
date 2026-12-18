import { describe, expect, test } from "bun:test";
import type { NativeCommand } from "../protocol";
import { createTrayController, type TrayMenuItem } from "./tray";

const PNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

function harness(appIcon: () => string | undefined = () => undefined) {
  const sent: Extract<NativeCommand, { type: "tray" }>[] = [];
  const trays = createTrayController(appIcon, command => { sent.push(command); });
  return { trays, sent };
}

describe("createTrayController", () => {
  test("converts the menu, sends the icon once and routes item handlers", () => {
    const { trays, sent } = harness();
    const picked: string[] = [];
    trays.tray({ icon: PNG, tooltip: "Player", menu: [
      { id: "play", label: "Play", onSelect: () => { picked.push("play"); } },
      { type: "separator" },
      { id: "more", label: "More", items: [{ id: "quit", label: "Quit", checked: true }] },
    ] });
    expect(sent).toHaveLength(1);
    const first = sent[0]!.tray!;
    expect(first.tooltip).toBe("Player");
    expect(JSON.parse(JSON.stringify(first)).iconData).toBe(PNG.slice(PNG.indexOf(",") + 1));
    expect(first.menu).toEqual([
      { id: "play", label: "Play" },
      { separator: true },
      { label: "More", items: [{ id: "quit", label: "Quit", checked: true }] },
    ]);
    trays.menuHandler("play")!();
    expect(picked).toEqual(["play"]);
    expect(trays.menuHandler("quit")).toBeUndefined();
    expect(trays.options()?.tooltip).toBe("Player");
  });

  test("update merges options and resends the icon only when it changes", () => {
    const { trays, sent } = harness();
    const handle = trays.tray({ icon: PNG, tooltip: "A" });
    handle.update({ tooltip: "B" });
    expect(sent[1]!.tray).toMatchObject({ tooltip: "B" });
    expect("iconData" in sent[1]!.tray!).toBe(false);
    handle.update({ icon: undefined });
    expect(sent[2]!.tray).not.toHaveProperty("iconData");
    expect(trays.options()).toMatchObject({ tooltip: "B" });
  });

  test("falls back to the app icon", () => {
    const { trays, sent } = harness(() => PNG);
    trays.tray({ tooltip: "x" });
    expect(JSON.parse(JSON.stringify(sent[0]!.tray)).iconData).toBe(PNG.slice(PNG.indexOf(",") + 1));
  });

  test("a replaced tray ignores the old handle; remove clears the shell icon", () => {
    const { trays, sent } = harness();
    const first = trays.tray({ tooltip: "first" });
    const second = trays.tray({ tooltip: "second" });
    first.update({ tooltip: "stale" });
    first.remove();
    expect(trays.options()?.tooltip).toBe("second");
    expect(sent).toHaveLength(2);
    second.remove();
    expect(sent[2]).toEqual({ type: "tray", tray: null });
    expect(trays.options()).toBeUndefined();
    expect(trays.menuHandler("anything")).toBeUndefined();
  });

  test("availability is a state: onAvailability on each change, kept for a replacing tray, cleared by remove", async () => {
    const { trays } = harness();
    const seen: unknown[] = [];
    const run = (_name: string, handler: (() => void) | undefined) => { handler?.(); return !!handler; };
    const first = trays.tray({ onAvailability: state => seen.push(state) });
    expect(first.availability()).toBeUndefined();
    const missing = { type: "trayAvailability", supported: true, available: false, reason: "no system tray host is running" } as const;
    expect(trays.dispatch(missing, run)).toBe(true);
    expect(trays.dispatch(missing, run)).toBe(false);
    expect(first.availability()).toEqual({ supported: true, available: false, reason: "no system tray host is running" });
    expect(trays.dispatch({ type: "trayAvailability", supported: true, available: true }, run)).toBe(true);
    expect(seen).toEqual([{ supported: true, available: false, reason: "no system tray host is running" }, { supported: true, available: true }]);
    const replaced: unknown[] = [];
    const second = trays.tray({ onAvailability: state => replaced.push(state) });
    await Promise.resolve();
    expect(replaced).toEqual([{ supported: true, available: true }]);
    expect(first.availability()).toBeUndefined();
    second.remove();
    expect(second.availability()).toBeUndefined();
    expect(trays.tray({}).availability()).toBeUndefined();
  });

  test("rejects menu items without an id or with a duplicate id", () => {
    const { trays } = harness();
    expect(() => trays.tray({ menu: [{ id: "", label: "x" }] })).toThrow(TypeError);
    expect(() => trays.tray({ menu: [{ id: "a", label: "x" }, { id: "a", label: "y" }] })).toThrow('duplicate tray menu id "a"');
    expect(() => trays.tray({ menu: [{ type: "radio", id: "r", label: "R", group: "" }] })).toThrow("needs a group");
    expect(() => trays.tray({ menu: [{ role: "print" as never }] })).toThrow('unknown tray menu item role "print"');
  });

  test("radio items, accelerators and Edit roles go to native as such", () => {
    const { trays, sent } = harness();
    trays.tray({ menu: [
      { type: "radio", id: "s", label: "Small", group: "size" },
      { type: "radio", id: "l", label: "Large", group: "size", checked: true },
      { id: "save", label: "Save", accelerator: "Ctrl+S" },
      { role: "edit" },
      { role: "copy", label: "Copy text" },
    ] });
    expect(sent[0]!.tray!.menu).toEqual([
      { id: "s", label: "Small", radio: "size" },
      { id: "l", label: "Large", radio: "size", checked: true },
      { id: "save", label: "Save", accelerator: "Ctrl+S" },
      { role: "edit" },
      { role: "copy", label: "Copy text" },
    ]);
  });

  test("icons of different ids show side by side and each gets its own events", () => {
    const { trays, sent } = harness();
    const seen: string[] = [];
    const run = (_name: string, handler: (() => void) | undefined) => { handler?.(); return !!handler; };
    const main = trays.tray({ tooltip: "main", onRightClick: event => seen.push(`right ${event.tray} ${event.x},${event.y}`), menu: [{ id: "quit", label: "Quit", onSelect: () => seen.push("quit") }] });
    const player = trays.tray({ id: "player", onClickAt: event => seen.push(`click ${event.tray} ${event.x ?? "-"}`), onMenu: id => seen.push(`menu ${id}`), menu: [{ id: "quit", label: "Quit player" }] });
    expect(main.id).toBe("tray");
    expect(player.id).toBe("player");
    expect(sent.map(command => command.id)).toEqual([undefined, "player"]);
    expect(trays.dispatch({ type: "tray", action: "rightClick", x: 5, y: 6 }, run)).toBe(true);
    expect(trays.dispatch({ type: "tray", action: "click", tray: "player" }, run)).toBe(true);
    expect(trays.dispatch({ type: "tray", action: "click" }, run)).toBe(false);
    expect(trays.dispatch({ type: "trayMenu", id: "quit" }, run)).toBe(true);
    expect(trays.dispatch({ type: "trayMenu", id: "quit", tray: "player" }, run)).toBe(true);
    expect(trays.dispatch({ type: "trayMenu", id: "quit", tray: "gone" }, run)).toBe(false);
    expect(seen).toEqual(["right tray 5,6", "click player -", "quit", "menu quit"]);
    trays.dispatch({ type: "trayAvailability", tray: "player", supported: true, available: true }, run);
    expect(player.availability()).toEqual({ supported: true, available: true });
    expect(main.availability()).toBeUndefined();
    player.remove();
    expect(sent.at(-1)).toEqual({ type: "tray", id: "player", tray: null });
    expect(trays.options()?.tooltip).toBe("main");
    expect(trays.options("player")).toBeUndefined();
  });

  test("onClick and onDoubleClick get no argument, as before; onClickAt and onDoubleClickAt get the point too", () => {
    const { trays } = harness();
    const run = (_name: string, handler: (() => void) | undefined) => { handler?.(); return !!handler; };
    const calls: unknown[][] = [];
    // A handler with an optional parameter of its own: the press must not fill it.
    const toggle = (show?: boolean) => { calls.push(["toggle", show]); };
    trays.tray({ onClick: toggle, onDoubleClick: toggle, onClickAt: event => calls.push(["at", event]), onDoubleClickAt: event => calls.push(["double at", event]) });
    expect(trays.dispatch({ type: "tray", action: "click", x: 3, y: 4 }, run)).toBe(true);
    expect(trays.dispatch({ type: "tray", action: "doubleClick" }, run)).toBe(true);
    expect(calls).toEqual([["toggle", undefined], ["at", { tray: "tray", x: 3, y: 4 }], ["toggle", undefined], ["double at", { tray: "tray" }]]);
  });

  test("a tray call that keeps the icon sends it only when it changed, and an empty id is the default icon", () => {
    const { trays, sent } = harness();
    const OTHER = "data:image/png;base64,AAAA";
    trays.tray({ icon: PNG, tooltip: "a" });
    trays.tray({ id: "", icon: PNG, tooltip: "b" });
    expect(sent[1]).not.toHaveProperty("id");
    expect(sent[1]!.tray).toEqual({ tooltip: "b", menu: [] });
    trays.tray({ icon: OTHER });
    expect(JSON.parse(JSON.stringify(sent[2]!.tray)).iconData).toBe("AAAA");
    trays.tray({}).remove();
    trays.tray({ icon: OTHER });
    expect(JSON.parse(JSON.stringify(sent.at(-1)!.tray)).iconData).toBe("AAAA");
  });

  test("an empty role label is the system's", () => {
    const { trays, sent } = harness();
    trays.tray({ menu: [{ role: "copy", label: "" }, { role: "edit", accelerator: "" }] });
    expect(sent[0]!.tray!.menu).toEqual([{ role: "copy" }, { role: "edit" }]);
  });

  test("code reading items as the first tray menus had them compiles", () => {
    // What tsc checks here: id, label, items, checked and onSelect read on any item but a separator.
    const walk = (items: readonly TrayMenuItem[], out: string[] = []): string[] => {
      for (const item of items) {
        if (item.type === "separator") continue;
        const id: string | undefined = item.id;
        out.push(`${id ?? "-"} ${item.label ?? "-"}${item.checked ? " checked" : ""}${item.onSelect ? " handled" : ""}`);
        if (item.items) walk(item.items, out);
        if ("role" in item) continue;
        const known: { id: string; label: string } = { id: item.id, label: item.label };
        out.push(known.id);
      }
      return out;
    };
    expect(walk([
      { id: "a", label: "A", checked: true, onSelect: () => {} },
      { type: "separator" },
      { id: "more", label: "More", items: [{ type: "radio", id: "r", label: "R", group: "g" }] },
      { role: "edit" },
    ])).toEqual(["a A checked handled", "a", "more More", "r R", "r", "more", "- -"]);
  });

  test("rect asks native for the icon's rectangle and says why when there is none", async () => {
    const asked: unknown[] = [];
    const trays = createTrayController(() => undefined, () => {}, async command => {
      asked.push(command);
      return command.id === "player"
        ? { type: "trayRect", requestId: command.requestId, tray: "player", supported: false, error: "StatusNotifierItem hosts do not tell" }
        : { type: "trayRect", requestId: command.requestId, tray: "tray", supported: true, x: 1800, y: 1040, width: 24, height: 40 };
    });
    expect(await trays.tray({}).rect()).toEqual({ supported: true, rect: { x: 1800, y: 1040, width: 24, height: 40 } });
    expect(await trays.tray({ id: "player" }).rect()).toEqual({ supported: false, rect: null, reason: "StatusNotifierItem hosts do not tell" });
    expect(asked).toMatchObject([{ type: "trayRect" }, { type: "trayRect", id: "player" }]);
    expect("id" in (asked[0] as object)).toBe(false);
  });
});
