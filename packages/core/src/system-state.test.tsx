import { describe, expect, test } from "bun:test";
import type { NativeCommand, NativeEvent, SceneDocument } from "./protocol";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { Window } from "./components";
import { launchCommand } from "./associations";
import { defaultLoginId, type BatteryStatus, type MemoryPressure, type PowerChange, type SystemLocale } from "./app/system-state";

/** Records commands; answers the requests the test lets it answer, as native would. */
class SystemBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  answer?: (command: NativeCommand) => NativeEvent | undefined;
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    const answer = this.answer?.(command);
    if (answer) queueMicrotask(() => this.emit(answer));
  }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  watches(): string[][] {
    return this.commands.flatMap(command => command.type === "systemWatch" ? [command.topics] : []);
  }
  last<T extends NativeCommand["type"]>(type: T): Extract<NativeCommand, { type: T }> {
    const command = this.commands.findLast(item => item.type === type);
    if (!command) throw new Error(`no ${type} command`);
    return command as Extract<NativeCommand, { type: T }>;
  }
}

const tick = () => new Promise(resolve => setTimeout(resolve, 0));

const locale = {
  type: "locale", supported: true, languages: ["pt-BR", "en-US"], formatLocale: "pt-BR", region: "BR",
  shortDate: "dd/MM/y", longDate: null, shortTime: "HH:mm", longTime: "HH:mm:ss", hour12: false, firstDayOfWeek: 7,
  decimalSeparator: ",", groupSeparator: ".", currency: "BRL", currencySymbol: "R$",
} as const satisfies NativeEvent;

describe("system state", () => {
  test("only topics with listeners are followed, once per burst of changes", async () => {
    const bridge = new SystemBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    await tick();
    expect(bridge.watches()).toEqual([]);
    const stopPower = app.onPowerChange(() => {});
    const stopMemory = app.onMemoryPressure(() => {});
    const stopScreens = app.onScreensChange(() => {});
    await tick();
    expect(bridge.watches()).toEqual([["memory", "power", "screens"]]);
    // A second listener of a followed topic changes nothing native follows.
    const again = app.onPowerChange(() => {});
    stopMemory();
    stopScreens();
    await tick();
    expect(bridge.watches()).toEqual([["memory", "power", "screens"], ["power"]]);
    stopPower();
    again();
    await tick();
    expect(bridge.watches().at(-1)).toEqual([]);
    // Subscribed and unsubscribed in one go: native hears nothing.
    app.onBatteryChange(() => {})();
    await tick();
    expect(bridge.watches()).toHaveLength(3);
    app.close();
  });

  test("followed topics reach their listeners; answers to reads and other topics do not", async () => {
    const bridge = new SystemBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const powers: PowerChange[] = [];
    const batteries: BatteryStatus[] = [];
    const memory: MemoryPressure[] = [];
    const locales: SystemLocale[] = [];
    app.onPowerChange(state => powers.push(state));
    app.onBatteryChange(state => batteries.push(state));
    app.onMemoryPressure(state => memory.push(state));
    app.onLocaleChange(state => locales.push(state));
    await tick();
    bridge.emit({ type: "power", supported: true, onBattery: false });
    bridge.emit({ type: "power", supported: true, onBattery: true, event: "suspend" });
    bridge.emit({ type: "power", requestId: "a read", supported: true, onBattery: true });
    bridge.emit({ type: "battery", supported: true, present: true, level: 0.42, charging: false, chargingTime: null, dischargingTime: 5400 });
    bridge.emit({ type: "memoryPressure", supported: true, low: true });
    bridge.emit({ type: "network", supported: true, online: false, metered: null });
    bridge.emit(locale);
    expect(powers).toEqual([{ supported: true, onBattery: false }, { supported: true, onBattery: true, event: "suspend" }]);
    expect(batteries).toEqual([{ supported: true, present: true, level: 0.42, charging: false, chargingTime: null, dischargingTime: 5400 }]);
    expect(memory).toEqual([{ supported: true, low: true }]);
    expect(locales).toEqual([{
      supported: true, languages: ["pt-BR", "en-US"], formatLocale: "pt-BR", region: "BR", shortDate: "dd/MM/y", longDate: null,
      shortTime: "HH:mm", longTime: "HH:mm:ss", hour12: false, firstDayOfWeek: 7, decimalSeparator: ",", groupSeparator: ".",
      currency: "BRL", currencySymbol: "R$",
    }]);
    // A listener added later hears the last state at once (the suspend was an event, not a state).
    const late: PowerChange[] = [];
    app.onPowerChange(state => late.push(state));
    await tick();
    expect(late).toEqual([{ supported: true, onBattery: true }]);
    app.close();
  });

  test("a listener that replaces the last one in the same turn gets the state at once", async () => {
    const bridge = new SystemBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const first: SystemLocale[] = [];
    const stop = app.onLocaleChange(state => first.push(state));
    await tick();
    bridge.emit(locale);
    expect(first).toHaveLength(1);
    // Native keeps following (the topics did not change) and reports again only on a change.
    stop();
    const second: SystemLocale[] = [];
    const stopSecond = app.onLocaleChange(state => second.push(state));
    await tick();
    expect(second).toEqual(first);
    expect(bridge.watches()).toEqual([["locale"]]);
    // Once native stopped following, a new listener waits for its fresh report instead of an old state.
    stopSecond();
    await tick();
    const third: SystemLocale[] = [];
    app.onLocaleChange(state => third.push(state));
    await tick();
    expect(third).toEqual([]);
    expect(bridge.watches()).toEqual([["locale"], [], ["locale"]]);
    app.close();
  });

  test("an unsupported source says so instead of a made-up state", async () => {
    const bridge = new SystemBridge();
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const batteries: BatteryStatus[] = [];
    app.onBatteryChange(state => batteries.push(state));
    await tick();
    bridge.emit({ type: "battery", supported: false, error: "not supported on macos" });
    expect(batteries).toEqual([{ supported: false, error: "not supported on macos" }]);
    app.close();
  });

  test("reads ask for one topic and resolve with its answer", async () => {
    const bridge = new SystemBridge();
    bridge.answer = command => {
      if (command.type !== "systemState") return undefined;
      if (command.topic === "network") return { type: "network", requestId: command.requestId, supported: true, online: true, metered: true };
      if (command.topic === "locale") return { ...locale, requestId: command.requestId };
      return { type: "power", requestId: command.requestId, supported: true, onBattery: null };
    };
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    expect(await app.network()).toEqual({ supported: true, online: true, metered: true });
    expect(await app.powerState()).toEqual({ supported: true, onBattery: null });
    const read = await app.locale();
    expect(read.supported && read.firstDayOfWeek).toBe(7);
    expect(bridge.commands.filter(command => command.type === "systemState").map(command => (command as { topic: string }).topic)).toEqual(["network", "power", "locale"]);
    // Reads follow nothing.
    expect(bridge.watches()).toEqual([]);
    app.close();
  });

  test("start at login reads, then sets the entry with this executable and its arguments", async () => {
    const bridge = new SystemBridge();
    let enabled = false;
    bridge.answer = command => {
      if (command.type !== "startAtLogin") return undefined;
      if (command.enabled !== undefined) enabled = command.enabled;
      return { type: "startAtLogin", requestId: command.requestId, supported: true, enabled };
    };
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    expect(await app.startAtLogin({ id: "dev.acme.Notes" })).toEqual({ supported: true, enabled: false });
    expect(bridge.last("startAtLogin")).toEqual({ type: "startAtLogin", requestId: bridge.last("startAtLogin").requestId, id: "dev.acme.Notes", name: "dev.acme.Notes" });
    expect(await app.setStartAtLogin(true, { id: "dev.acme.Notes", args: ["--hidden"] })).toEqual({ supported: true, enabled: true });
    const set = bridge.last("startAtLogin");
    expect(set.enabled).toBe(true);
    expect(set.command).toEqual([...launchCommand(), "--hidden"]);
    expect(await app.setStartAtLogin(false, { id: "dev.acme.Notes" })).toEqual({ supported: true, enabled: false });
    // Without an id: the one the packages write (here the script's or executable's name).
    await app.startAtLogin();
    expect(bridge.last("startAtLogin").id.length).toBeGreaterThan(0);
    await expect(app.setStartAtLogin(true, { id: "a\\b" })).rejects.toThrow(TypeError);
    await expect(app.setStartAtLogin(true, { command: [] })).rejects.toThrow(TypeError);
    await expect(app.setStartAtLogin("yes" as never)).rejects.toThrow(TypeError);
    app.close();
  });

  test("without an id or app name, Windows names the entry as the setup names the executable's Run value", () => {
    // The setup's Run value is appId ?? setupAppId(name), the name defaulting to the entry's file
    // name without its extension (setup-build.ts, package-metadata.ts).
    expect(defaultLoginId({}, ["C:/Program Files/Acme Notes/acme-notes.exe"], "win32")).toBe("acmenotes");
    expect(defaultLoginId({}, ["C:/bun.exe", "C:/apps/my-tool.ts"], "win32")).toBe("mytool");
    expect(defaultLoginId({ name: "Acme Notes" }, ["C:/apps/acme-notes.exe"], "win32")).toBe("AcmeNotes");
    expect(defaultLoginId({ appId: "dev.acme.Notes", name: "Acme Notes" }, ["C:/apps/acme-notes.exe"], "win32")).toBe("dev.acme.Notes");
    expect(defaultLoginId({}, ["/opt/acme-notes/acme-notes"], "linux")).toBe("acme-notes");
  });

  test("keep-awake holds add up and the last release lets the system sleep", async () => {
    const bridge = new SystemBridge();
    bridge.answer = command => command.type === "keepAwake" ? { type: "keepAwake", requestId: command.requestId, supported: true } : undefined;
    const app = createApp(() => <Window />, { bridge });
    await app.ready;
    const download = app.keepAwake({ reason: "Downloading" });
    expect(await download.result).toEqual({ supported: true });
    const video = app.keepAwake({ display: true, reason: "Playing" });
    await video.result;
    await video.release();
    await video.release();
    await download.release();
    const sent = bridge.commands.flatMap(command => command.type === "keepAwake" ? [{ system: command.system, display: command.display, reason: command.reason }] : []);
    expect(sent).toEqual([
      { system: true, display: false, reason: "Downloading" },
      { system: true, display: true, reason: "Playing" },
      { system: true, display: false, reason: "Downloading" },
      { system: false, display: false, reason: "" },
    ]);
    app.close();
  });

  test("a hold released after the app closed does nothing (closing released it)", async () => {
    const bridge = new SystemBridge();
    bridge.answer = command => command.type === "keepAwake" ? { type: "keepAwake", requestId: command.requestId, supported: true } : undefined;
    const errors: string[] = [];
    const app = createApp(() => <Window />, { bridge, onError: event => errors.push(event.error.message) });
    await app.ready;
    const hold = app.keepAwake();
    await hold.result;
    app.close();
    bridge.emit({ type: "closed" });
    await app.closed;
    await hold.release();
    expect(bridge.commands.filter(command => command.type === "keepAwake")).toHaveLength(1);
    expect(errors).toEqual([]);
  });
});
