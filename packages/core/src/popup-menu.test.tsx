import { describe, expect, test } from "bun:test";
import { Text, Window } from "./components";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";

/** A bridge that answers each request with `answer`, after the call returns as native does. */
class MenuBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  answers: ((command: NativeCommand & { requestId: string }) => NativeEvent)[] = [];
  private emit: (event: NativeEvent) => void = () => {};
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.emit = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if ("requestId" in command && command.requestId && (command.type === "popupMenu" || command.type === "trayRect")) {
      const answer = this.answers.shift()!(command as NativeCommand & { requestId: string });
      setTimeout(() => this.emit(answer), 0);
    }
  }
  join(): void {}
}

describe("app.popupMenu, app.editAction and tray rects", () => {
  test("popupMenu sends the menu where it opens and resolves with the item chosen after its onSelect", async () => {
    const bridge = new MenuBridge();
    const app = createApp(() => <Window><Text>menu</Text></Window>, { bridge });
    await app.ready;
    const ran: string[] = [];
    const items = [
      { id: "open", label: "Open", accelerator: "Ctrl+O", onSelect: () => ran.push("open") },
      { type: "separator" as const },
      { label: "More", items: [{ label: "Nameless", onSelect: () => ran.push("nameless") }, { type: "radio" as const, id: "big", label: "Big", group: "size", checked: true }] },
      { role: "edit" as const },
    ];
    bridge.answers.push(command => ({ type: "popupMenu", requestId: command.requestId, id: "open", supported: true }));
    expect(await app.popupMenu(items, { x: 10, y: 20 })).toBe("open");
    expect(ran).toEqual(["open"]);
    const sent = bridge.commands.find(command => command.type === "popupMenu");
    expect(sent).toMatchObject({ x: 10, y: 20, menu: [
      { id: "open", label: "Open", accelerator: "Ctrl+O" },
      { separator: true },
      { label: "More", items: [{ id: "menu-1", label: "Nameless" }, { id: "big", label: "Big", radio: "size", checked: true }] },
      { role: "edit" },
    ] });

    bridge.answers.push(command => ({ type: "popupMenu", requestId: command.requestId, id: "menu-1", supported: true }));
    expect(await app.popupMenu(items)).toBe("menu-1");
    expect(ran).toEqual(["open", "nameless"]);
    expect("x" in bridge.commands.filter(command => command.type === "popupMenu")[1]!).toBe(false);

    bridge.answers.push(command => ({ type: "popupMenu", requestId: command.requestId, id: null, supported: true }));
    expect(await app.popupMenu(items)).toBeNull();
    bridge.answers.push(command => ({ type: "popupMenu", requestId: command.requestId, id: null, supported: false, error: "popup menus are not supported on macos" }));
    await expect(app.popupMenu(items)).rejects.toThrow("popup menus are not supported on macos");
    await expect(app.popupMenu(items, { x: 1 })).rejects.toThrow("both x and y");
    await expect(app.popupMenu([{ role: "print" as never }])).rejects.toThrow('unknown menu item role "print"');
    await expect(app.popupMenu(items, { x: Number.NaN, y: 1 })).rejects.toThrow("finite");
    const opened = bridge.commands.length;
    await expect(app.popupMenu([{ id: "a", label: "A" }, { label: "More", items: [{ id: "a", label: "A again" }] }])).rejects.toThrow('duplicate menu id "a"');
    expect(bridge.commands.length).toBe(opened);
    app.close();
  });

  test("editAction sends the action for the focused field and refuses others", async () => {
    const bridge = new MenuBridge();
    const app = createApp(() => <Window><Text>edit</Text></Window>, { bridge });
    await app.ready;
    app.editAction("selectAll");
    expect(bridge.commands.at(-1)).toEqual({ type: "editAction", action: "selectAll" });
    expect(() => app.editAction("edit" as never)).toThrow("unknown edit action");
    expect(() => app.editAction("print" as never)).toThrow("unknown edit action");
    app.close();
  });

  test("a tray handle's rect asks for its own icon", async () => {
    const bridge = new MenuBridge();
    const app = createApp(() => <Window><Text>tray</Text></Window>, { bridge });
    await app.ready;
    bridge.answers.push(command => ({ type: "trayRect", requestId: command.requestId, tray: "player", supported: true, x: 1, y: 2, width: 16, height: 16 }));
    const player = app.tray({ id: "player", tooltip: "Player" });
    expect(await player.rect()).toEqual({ supported: true, rect: { x: 1, y: 2, width: 16, height: 16 } });
    expect(bridge.commands.find(command => command.type === "trayRect")).toMatchObject({ id: "player" });
    expect(bridge.commands.find(command => command.type === "tray")).toMatchObject({ id: "player", tray: { tooltip: "Player" } });
    app.close();
  });
});
