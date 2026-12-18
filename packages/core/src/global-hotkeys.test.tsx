import { describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { Text, Window } from "./components";

/** Records commands; events come from the test. */
class HotkeyBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void { this.commands.push(command); }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  hotkeyCommands(): Extract<NativeCommand, { type: "globalHotkey" }>[] {
    return this.commands.filter(command => command.type === "globalHotkey") as Extract<NativeCommand, { type: "globalHotkey" }>[];
  }
  /** Answers the last `globalHotkey` command. */
  answer(answer: Omit<Extract<NativeEvent, { type: "globalHotkey" }>, "type" | "requestId">): void {
    this.emit({ type: "globalHotkey", requestId: this.hotkeyCommands().at(-1)!.requestId, ...answer });
  }
}

const tick = () => new Promise(resolve => setTimeout(resolve, 0));

async function start(view = () => <Window />) {
  const bridge = new HotkeyBridge();
  const errors: string[] = [];
  const app = createApp(view, { bridge, onError: event => { errors.push(`${event.source}:${event.error instanceof Error ? event.error.message : String(event.error)}`); } });
  await app.ready;
  return { app, bridge, errors };
}

describe("global hotkeys", () => {
  test("register sends the canonical accelerator and runs the handler on each press, then renders", async () => {
    let presses = 0;
    const { app, bridge } = await start(() => <Window><Text>{`pressed ${presses}`}</Text></Window>);
    const registered = app.registerGlobalHotkey("alt+ctrl+k", () => { presses++; }, { description: "Show the palette" });
    await tick();
    const command = bridge.hotkeyCommands().at(-1)!;
    expect(command).toEqual({ type: "globalHotkey", requestId: command.requestId, action: "register", accelerator: "Ctrl+Alt+K", description: "Show the palette" });
    bridge.answer({ supported: true, registered: true, trigger: "Ctrl+Alt+K" });
    expect(await registered).toEqual({ accelerator: "Ctrl+Alt+K", supported: true, registered: true, trigger: "Ctrl+Alt+K" });
    const before = bridge.commands.length;
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+K" });
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+L" });
    expect(presses).toBe(1);
    await tick();
    expect(JSON.stringify(bridge.commands.slice(before))).toContain("pressed 1");
    app.close();
  });

  test("an empty description is none: native names the hotkey by its accelerator", async () => {
    const { app, bridge } = await start();
    const registered = app.registerGlobalHotkey("Ctrl+Alt+K", () => {}, { description: "" });
    await tick();
    const command = bridge.hotkeyCommands().at(-1)!;
    expect(command).toEqual({ type: "globalHotkey", requestId: command.requestId, action: "register", accelerator: "Ctrl+Alt+K" });
    bridge.answer({ supported: true, registered: true });
    await registered;
    app.close();
  });

  test("keys another app holds come back as a conflict, and their presses run nothing", async () => {
    let presses = 0;
    const { app, bridge } = await start();
    const refused = app.registerGlobalHotkey("Ctrl+Shift+F12", () => { presses++; });
    await tick();
    bridge.answer({ supported: true, registered: false, code: "conflict", error: "Ctrl+Shift+F12 is already registered by another app" });
    expect(await refused).toEqual({ accelerator: "Ctrl+Shift+F12", supported: true, registered: false, code: "conflict", error: "Ctrl+Shift+F12 is already registered by another app" });
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Shift+F12" });
    expect(presses).toBe(0);
    app.close();
  });

  test("where there are none, register says unsupported and unregistering resolves", async () => {
    const { app, bridge } = await start();
    const result = app.registerGlobalHotkey("Ctrl+K", () => {});
    await tick();
    bridge.answer({ supported: false, registered: false, code: "unsupported", error: "global hotkeys are not supported on macOS" });
    expect(await result).toMatchObject({ supported: false, registered: false, code: "unsupported" });
    const all = app.unregisterAllGlobalHotkeys();
    await tick();
    bridge.answer({ supported: false, registered: false, code: "unsupported", error: "global hotkeys are not supported on macOS" });
    await all;
    app.close();
  });

  test("unregister stops the handler at once and tells native; unregisterAll lets every hotkey go", async () => {
    const ran: string[] = [];
    const { app, bridge } = await start();
    for (const accelerator of ["Ctrl+Alt+K", "Ctrl+Alt+L"]) {
      const registered = app.registerGlobalHotkey(accelerator, () => { ran.push(accelerator); });
      await tick();
      bridge.answer({ supported: true, registered: true });
      await registered;
    }
    const unregistered = app.unregisterGlobalHotkey("ctrl+alt+k");
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+K" });
    await tick();
    const command = bridge.hotkeyCommands().at(-1)!;
    expect(command).toEqual({ type: "globalHotkey", requestId: command.requestId, action: "unregister", accelerator: "Ctrl+Alt+K" });
    bridge.answer({ supported: true, registered: false });
    await unregistered;
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+L" });
    const all = app.unregisterAllGlobalHotkeys();
    await tick();
    expect(bridge.hotkeyCommands().at(-1)).toMatchObject({ action: "unregisterAll" });
    bridge.answer({ supported: true, registered: false });
    await all;
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+L" });
    expect(ran).toEqual(["Ctrl+Alt+L"]);
    app.close();
  });

  test("a hotkey unregistered before its registration is answered keeps no handler", async () => {
    let presses = 0;
    const { app, bridge } = await start();
    const registered = app.registerGlobalHotkey("Ctrl+Alt+K", () => { presses++; });
    await tick();
    const register = bridge.hotkeyCommands().at(-1)!;
    const unregistered = app.unregisterGlobalHotkey("Ctrl+Alt+K");
    await tick();
    const unregister = bridge.hotkeyCommands().at(-1)!;
    // Native runs them in order: the registration, then the unregistration.
    bridge.emit({ type: "globalHotkey", requestId: register.requestId, supported: true, registered: true });
    bridge.emit({ type: "globalHotkey", requestId: unregister.requestId, supported: true, registered: false });
    expect((await registered).registered).toBe(true);
    await unregistered;
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+K" });
    expect(presses).toBe(0);
    // Registering the same accelerator twice keeps the first handler: native answers the second with a conflict.
    const first = app.registerGlobalHotkey("Ctrl+Alt+K", () => { presses++; });
    const second = app.registerGlobalHotkey("Ctrl+Alt+K", () => { presses += 10; });
    await tick();
    const [one, two] = bridge.hotkeyCommands().slice(-2);
    bridge.emit({ type: "globalHotkey", requestId: one!.requestId, supported: true, registered: true });
    bridge.emit({ type: "globalHotkey", requestId: two!.requestId, supported: true, registered: false, code: "conflict", error: "Ctrl+Alt+K is already registered by this app" });
    expect((await first).registered).toBe(true);
    expect((await second).code).toBe("conflict");
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+K" });
    expect(presses).toBe(1);
    app.close();
  });

  test("an accelerator that is not one is refused before native hears of it", async () => {
    const { app, bridge } = await start();
    await expect(app.registerGlobalHotkey("Ctrl", () => {})).rejects.toThrow(TypeError);
    await expect(app.registerGlobalHotkey("Ctrl+K", undefined as never)).rejects.toThrow(TypeError);
    await expect(app.unregisterGlobalHotkey("Ctrl+Alt")).rejects.toThrow(TypeError);
    expect(bridge.hotkeyCommands()).toEqual([]);
    app.close();
  });

  test("a handler that throws is reported as a hotkey error and the next press still runs", async () => {
    let presses = 0;
    const { app, bridge, errors } = await start();
    const registered = app.registerGlobalHotkey("Ctrl+Alt+K", () => { presses++; if (presses === 1) throw new Error("bad global hotkey"); });
    await tick();
    bridge.answer({ supported: true, registered: true });
    await registered;
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+K" });
    bridge.emit({ type: "globalHotkeyPress", accelerator: "Ctrl+Alt+K" });
    expect(presses).toBe(2);
    expect(errors).toEqual(["hotkey:bad global hotkey"]);
    app.close();
  });
});
