import { describe, expect, test } from "bun:test";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Window, Text, Pressable } from "./components";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document!: SceneDocument;
  onEvent!: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void { this.document = document; this.onEvent = onEvent; onEvent({ type: "ready" }); }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent & { window?: string }): void { this.onEvent(event); }
}

describe("app.openWindow", () => {
  test("a second window opens with its own document, commands and events", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window title="Main"><Text>main</Text></Window>, { bridge });
    await app.ready;
    let clicks = 0;
    const child = app.openWindow(() => (
      <Window title="Settings" width={300} height={200}>
        <Pressable id="go" onClick={() => { clicks++; }}><Text>go</Text></Pressable>
      </Window>
    ), { id: "settings" });
    const open = bridge.commands.find(command => command.type === "openWindow");
    expect(open).toMatchObject({ type: "openWindow", window: "settings", document: { window: { title: "Settings", width: 300 } } });
    bridge.emit({ type: "ready", window: "settings" });
    await child.ready;
    // Its events reach its own handlers, not the main window's.
    const seen: string[] = [];
    app.onEvent(event => seen.push(event.type));
    bridge.emit({ type: "click", id: "go", window: "settings" });
    expect(clicks).toBe(1);
    expect(seen).toEqual([]);
    // Its commands go to it, a show that leaves the foreground alone too.
    child.show({ activate: false });
    expect(bridge.commands.at(-1)).toEqual({ type: "toWindow", window: "settings", command: { type: "window", action: "show", activate: false } });
    child.close();
    expect(bridge.commands.at(-1)).toEqual({ type: "toWindow", window: "settings", command: { type: "close" } });
    bridge.emit({ type: "closed", window: "settings" });
    await child.closed;
    // The main window is still running and can open the id again.
    const again = app.openWindow(() => <Window><Text>x</Text></Window>, { id: "settings" });
    expect(() => app.openWindow(() => <Window><Text>x</Text></Window>, { id: "settings" })).toThrow(/already open/);
    bridge.emit({ type: "ready", window: "settings" });
    await again.ready;
    // Closing the main window closes the others.
    bridge.emit({ type: "closed" });
    await app.closed;
    await again.closed;
  });

  test("a window native refuses fails its ready instead of waiting", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>main</Text></Window>, { bridge });
    await app.ready;
    const errors: string[] = [];
    const child = app.openWindow(() => <Window><Text>x</Text></Window>, { id: "raced", onError: event => errors.push(event.error.message) });
    bridge.emit({ type: "error", message: "window 'raced' is already open", window: "raced" });
    bridge.emit({ type: "closed", window: "raced" });
    await expect(child.ready).rejects.toThrow(/already open/);
    await child.closed;
    expect(errors.some(message => /already open/.test(message))).toBe(true);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("child, modal and popup windows name their owner and anchor to native", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>main</Text></Window>, { bridge });
    await app.ready;
    const opened = (id: string) => bridge.commands.find(command => command.type === "openWindow" && command.window === id);
    const panel = app.openWindow(() => <Window><Text>panel</Text></Window>, { id: "panel", child: true });
    expect(opened("panel")).toMatchObject({ document: { window: { owner: "main" } } });
    expect((opened("panel") as { document: SceneDocument }).document.window.modal).toBeUndefined();
    bridge.emit({ type: "ready", window: "panel" });
    await panel.ready;
    app.openWindow(() => <Window><Text>confirm</Text></Window>, { id: "confirm", modal: true });
    expect(opened("confirm")).toMatchObject({ document: { window: { owner: "main", modal: true } } });
    app.openWindow(() => <Window><Text>tray</Text></Window>, { id: "flyout", popup: { anchor: "tray" } });
    expect(opened("flyout")).toMatchObject({ document: { window: { popup: { anchor: "tray" } } } });
    expect((opened("flyout") as { document: SceneDocument }).document.window.owner).toBeUndefined();
    app.openWindow(() => <Window><Text>menu</Text></Window>, { id: "menu", popup: { anchor: { x: 10, y: 20, width: 0, height: 30 } } });
    const anchor = (opened("menu") as { document: SceneDocument }).document.window.popup?.anchor;
    if (typeof anchor !== "object") throw new Error(`expected a point anchor, got ${String(anchor)}`);
    expect([anchor.x, anchor.y, anchor.width ?? 0, anchor.height ?? 0, anchor.physical ?? false]).toEqual([10, 20, 0, 30, false]);
    // What native would refuse throws here, before any window opens.
    for (const bad of [{ x: Number.NaN, y: 0 }, { x: 1e7, y: 0 }, { x: 0, y: -1e7 }, { x: 0, y: 0, width: 2e7 }, { x: 0, y: 0, height: -1 }]) {
      expect(() => app.openWindow(() => <Window><Text>x</Text></Window>, { popup: { anchor: bad } })).toThrow(/popup anchor/);
    }
    expect(() => app.openWindow(() => <Window><Text>x</Text></Window>, { popup: { anchor: "screen" as "tray" } })).toThrow(/popup anchor/);
    expect(bridge.commands.filter(command => command.type === "openWindow")).toHaveLength(4);
    for (const window of ["confirm", "flyout", "menu"]) bridge.emit({ type: "ready", window });
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});

describe("window features", () => {
  test("Window limits, features and zoom open the window and follow its props", async () => {
    const bridge = new FakeBridge();
    let props: Record<string, unknown> = { width: 640, height: 360, maxWidth: 1280, maxHeight: 720, aspectRatio: 16 / 9, clickThrough: true, zoom: 1.5 };
    const app = createApp(() => <Window {...props}><Text>x</Text></Window>, { bridge });
    await app.ready;
    expect(bridge.document.window).toMatchObject({ maxWidth: 1280, maxHeight: 720, aspectRatio: 16 / 9, clickThrough: true, zoom: 1.5 });
    expect(bridge.document.window.contentProtection).toBeUndefined();
    expect(app.zoom()).toBe(1.5);
    props = { width: 640, height: 360, maxWidth: 1280, contentProtection: true, allWorkspaces: true, zoomShortcuts: true, zoom: 1.5 };
    app.update();
    app.flush();
    expect(bridge.commands.filter(command => command.type.startsWith("window"))).toEqual([
      { type: "windowLimits", maxWidth: 1280 },
      { type: "windowFeatures", clickThrough: false, contentProtection: true, allWorkspaces: true, zoomShortcuts: true },
    ]);
    bridge.commands.length = 0;
    props = { ...props, zoom: undefined };
    app.update();
    app.flush();
    expect(bridge.commands.filter(command => command.type.startsWith("window"))).toEqual([{ type: "windowZoom", zoom: 1 }]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("Window limits out of range throw", async () => {
    for (const props of [{ maxWidth: 0 }, { maxHeight: Number.NaN }, { aspectRatio: 200 }, { zoom: 0.1 }, { minWidth: 500, maxWidth: 400 }]) {
      const app = createApp(() => <Window {...props}><Text>x</Text></Window>, { bridge: new FakeBridge(), onError: () => {} });
      await expect(app.ready).rejects.toThrow(/^Window (maxWidth|maxHeight|aspectRatio|zoom) must/);
    }
  });

  test("onWindowChange hears the window's changes, and native sends them only while someone listens", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>x</Text></Window>, { bridge });
    await app.ready;
    const changes: unknown[] = [];
    const first = app.onWindowChange(change => changes.push(change));
    const second = app.onWindowChange(() => {});
    expect(bridge.commands.filter(command => command.type === "windowEvents")).toEqual([{ type: "windowEvents", enabled: true }]);
    bridge.emit({ type: "windowChange", change: "move", x: -8, y: 30 });
    bridge.emit({ type: "windowChange", change: "minimize" });
    expect(changes).toEqual([{ change: "move", x: -8, y: 30 }, { change: "minimize" }]);
    first();
    second();
    expect(bridge.commands.filter(command => command.type === "windowEvents")).toEqual([
      { type: "windowEvents", enabled: true }, { type: "windowEvents", enabled: false },
    ]);
    bridge.emit({ type: "windowChange", change: "restore" });
    expect(changes).toHaveLength(2);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("setZoom asks native, and zoom events update zoom() and onZoomChange", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>x</Text></Window>, { bridge });
    await app.ready;
    expect(app.zoom()).toBe(1);
    app.setZoom(2);
    expect(bridge.commands.at(-1)).toEqual({ type: "windowZoom", zoom: 2 });
    expect(() => app.setZoom(6)).toThrow(RangeError);
    const zooms: number[] = [];
    app.onZoomChange(zoom => zooms.push(zoom));
    bridge.emit({ type: "zoom", zoom: 2 });
    bridge.emit({ type: "zoom", zoom: 2 });
    expect(zooms).toEqual([2]);
    expect(app.zoom()).toBe(2);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("setIcon sends the icon's bytes", async () => {
    const png = "data:image/png;base64,iVBORw0KGgo=";
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>x</Text></Window>, { bridge });
    await app.ready;
    app.setIcon(png);
    const command = bridge.commands.at(-1);
    expect(command?.type).toBe("windowIcon");
    expect(JSON.parse(JSON.stringify(command)).icon).toBe("iVBORw0KGgo=");
    // Nothing to show is refused at once, as native would only fail to decode it later.
    const empty = join(mkdtempSync(join(tmpdir(), "tarve-icon-")), "empty.png");
    writeFileSync(empty, "");
    for (const icon of ["", "data:image/png;base64,", empty]) {
      expect(() => app.setIcon(icon)).toThrow(TypeError);
    }
    expect(bridge.commands.filter(command => command.type === "windowIcon")).toHaveLength(1);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("openWindow({ icon }) opens the window with that icon", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><Text>main</Text></Window>, { bridge });
    await app.ready;
    app.openWindow(() => <Window><Text>tool</Text></Window>, { id: "tool", icon: "data:image/png;base64,iVBORw0KGgo=" });
    const open = bridge.commands.find(command => command.type === "openWindow" && command.window === "tool");
    expect(JSON.parse(JSON.stringify(open)).document.windowIcon).toBe("iVBORw0KGgo=");
    bridge.emit({ type: "ready", window: "tool" });
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});
