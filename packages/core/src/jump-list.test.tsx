import { describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp } from "./app";
import { launchCommand } from "./associations";
import type { NativeBridge } from "./bridge";
import { Text, Window } from "./components";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}

const PNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
const windows = process.platform === "win32";

async function app() {
  const bridge = new FakeBridge();
  const handle = createApp(() => <Window><Text>x</Text></Window>, { bridge });
  await handle.ready;
  bridge.commands.length = 0;
  return { app: handle, bridge };
}

describe("setJumpList", () => {
  test("sends the tasks, categories and known categories with the app's command line, and answers with the removed items", async () => {
    const { app: handle, bridge } = await app();
    const alpha = { title: "Alpha", args: ["--project", "alpha"], description: "Open Alpha" };
    const list = {
      tasks: [{ title: "New window", args: ["--new"] }, { separator: true as const }, { title: "Settings", icon: "C:\\icons.dll", iconIndex: 3 }],
      categories: [{ title: "Projects", items: [alpha, { title: "Beta", args: ["--project", "beta"] }] }],
      recent: true,
    };
    const result = handle.setJumpList(list);
    const command = bridge.commands.at(-1) as Extract<NativeCommand, { type: "jumpList" }>;
    expect(command).toEqual({
      type: "jumpList", requestId: command.requestId, launch: launchCommand(),
      tasks: [{ title: "New window", args: ["--new"] }, { separator: true }, { title: "Settings", args: [], icon: "C:\\icons.dll", iconIndex: 3 }],
      categories: [{ title: "Projects", items: [{ title: "Alpha", args: ["--project", "alpha"], description: "Open Alpha" }, { title: "Beta", args: ["--project", "beta"] }] }],
      known: ["recent"],
    });
    bridge.emit({ type: "jumpList", requestId: command.requestId, supported: true, removed: [{ title: "Alpha", args: ["--project", "alpha"] }] });
    expect(await result).toEqual({ supported: true, removed: [alpha] });
  });

  test("null removes the list; unsupported and failed answers", async () => {
    const { app: handle, bridge } = await app();
    const cleared = handle.setJumpList(null);
    const command = bridge.commands.at(-1) as Extract<NativeCommand, { type: "jumpList" }>;
    expect(command).toEqual({ type: "jumpList", requestId: command.requestId, launch: launchCommand(), tasks: [], categories: [], known: [] });
    bridge.emit({ type: "jumpList", requestId: command.requestId, supported: false });
    expect(await cleared).toEqual({ supported: false, removed: [] });
    const tasksOnly = handle.setJumpList({ tasks: [{ title: "New" }], categories: [{ title: "Projects", items: [{ title: "Alpha" }] }] });
    const tasksOnlyCommand = bridge.commands.at(-1) as Extract<NativeCommand, { type: "jumpList" }>;
    bridge.emit({ type: "jumpList", requestId: tasksOnlyCommand.requestId, supported: true, categoriesHidden: true });
    expect(await tasksOnly).toEqual({ supported: true, removed: [], categoriesHidden: true });
    const failing = handle.setJumpList({ tasks: [{ title: "New" }] });
    const failingCommand = bridge.commands.at(-1) as Extract<NativeCommand, { type: "jumpList" }>;
    bridge.emit({ type: "jumpList", requestId: failingCommand.requestId, supported: true, error: "jump list: access denied" });
    await expect(failing).rejects.toThrow("access denied");
    await expect(handle.setJumpList({ tasks: [{ title: "" }] })).rejects.toThrow(TypeError);
    await expect(handle.setJumpList({ categories: [{ title: "", items: [] }] })).rejects.toThrow(TypeError);
    await expect(handle.setJumpList({ tasks: [{ title: "x", args: [1 as never] }] })).rejects.toThrow(TypeError);
  });
});

describe("setThumbnailButtons", () => {
  test("sends the buttons with their icons on Windows; a click runs the button's onClick, then the listeners", async () => {
    const { app: handle, bridge } = await app();
    const clicks: string[] = [];
    const stop = handle.onThumbnailButton(id => clicks.push(`listener ${id}`));
    expect(handle.setThumbnailButtons([
      { id: "play", tooltip: "Play", icon: PNG, dismissOnClick: true, onClick: () => clicks.push("play") },
      { id: "next", disabled: true, hidden: true, noBackground: true },
    ])).toEqual({ supported: windows });
    if (windows) {
      const sent = JSON.parse(JSON.stringify(bridge.commands.at(-1))) as Extract<NativeCommand, { type: "thumbnailButtons" }>;
      expect(sent).toEqual({ type: "thumbnailButtons", buttons: [
        { id: "play", tooltip: "Play", iconData: PNG.slice(PNG.indexOf(",") + 1), dismissOnClick: true },
        { id: "next", disabled: true, hidden: true, noBackground: true },
      ] });
    } else {
      expect(bridge.commands).toEqual([]);
    }
    bridge.emit({ type: "thumbnailButton", id: "play" });
    bridge.emit({ type: "thumbnailButton", id: "next" });
    expect(clicks).toEqual(["play", "listener play", "listener next"]);
    stop();
    bridge.emit({ type: "thumbnailButton", id: "play" });
    expect(clicks.at(-1)).toBe("play");
    // Replaced buttons drop the old handlers.
    handle.setThumbnailButtons([]);
    bridge.emit({ type: "thumbnailButton", id: "play" });
    expect(clicks.filter(click => click === "play")).toHaveLength(2);
  });

  test("checks the buttons before sending", async () => {
    const { app: handle, bridge } = await app();
    expect(() => handle.setThumbnailButtons(Array.from({ length: 8 }, (_, index) => ({ id: `b${index}` })))).toThrow(RangeError);
    expect(() => handle.setThumbnailButtons([{ id: "a" }, { id: "a" }])).toThrow(TypeError);
    expect(() => handle.setThumbnailButtons([{ id: "" }])).toThrow(TypeError);
    expect(() => handle.setThumbnailButtons([{ id: "a", tooltip: "x".repeat(260) }])).toThrow(TypeError);
    expect(bridge.commands).toEqual([]);
  });
});
