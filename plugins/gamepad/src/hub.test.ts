import { describe, expect, test } from "bun:test";
import type { FocusNavigation } from "@tarve/core";
import { GamepadHub, applyDeadzone, parseRecord, type GamepadEvent, type NativeGamepads } from "./hub";
import { direction, focusNavigation, type FocusNavigationOptions } from "./navigation";

interface FakePad { id: number; name: string; vendor: number; product: number; standard: boolean; vibration: boolean; buttons: number[]; axes: number[] }

/** The record native/src/lib.rs writes (pad::encode after a 4-byte header). */
function encode(pads: FakePad[], everyFrame: boolean): Uint8Array {
  const size = 8 + pads.reduce((sum, pad) => sum + 16 + 4 * (pad.buttons.length + pad.axes.length), 0);
  const view = new DataView(new ArrayBuffer(size));
  view.setUint8(0, 1);
  view.setUint8(1, everyFrame ? 1 : 0);
  view.setUint32(4, pads.length, true);
  let at = 8;
  for (const pad of pads) {
    view.setUint32(at, pad.id, true);
    view.setUint16(at + 4, pad.vendor, true);
    view.setUint16(at + 6, pad.product, true);
    view.setUint16(at + 8, pad.buttons.length, true);
    view.setUint16(at + 10, pad.axes.length, true);
    view.setUint8(at + 12, (pad.standard ? 1 : 0) | (pad.vibration ? 2 : 0));
    at += 16;
    for (const value of [...pad.buttons, ...pad.axes]) { view.setFloat32(at, value, true); at += 4; }
  }
  return new Uint8Array(view.buffer);
}

const standardPad = (id: number, name = `Pad ${id}`): FakePad => ({ id, name, vendor: 0x045e, product: 0x028e, standard: true, vibration: true, buttons: Array(17).fill(0), axes: [0, 0, 0, 0] });

class FakeNative implements NativeGamepads {
  opened = 0;
  watching = false;
  polls = 0;
  pads: FakePad[] = [];
  everyFrame = false;
  rumbles: number[][] = [];
  rumbleResult = 0;
  /** `takeDpadKeys` calls: pad id (0 every pad) and whether taken. */
  dpadKeys: [number, boolean][] = [];
  watch(): number { this.watching = true; return 3; }
  takeDpadKeys(id: number, take: boolean): void { this.dpadKeys.push([id, take]); }
  unwatch(): void { this.watching = false; }
  poll(out: Uint8Array): number {
    this.polls++;
    const record = encode(this.pads, this.everyFrame);
    if (record.length <= out.length) out.set(record);
    return record.length;
  }
  name(id: number): string { return this.pads.find(pad => pad.id === id)?.name ?? ""; }
  rumble(...args: number[]): number { this.rumbles.push(args); return this.rumbleResult; }
}

/** A controlled animation frame clock: frames run only when the test says so. */
class Frames {
  pending = new Map<number, (time: number) => void>();
  private next = 0;
  request(callback: (time: number) => void): number { this.pending.set(++this.next, callback); return this.next; }
  cancel(handle: number): void { this.pending.delete(handle); }
  run(time: number): void {
    const due = [...this.pending.values()];
    this.pending.clear();
    for (const callback of due) callback(time);
  }
}

function setup() {
  const native = new FakeNative();
  const frames = new Frames();
  const wakeListeners = new Set<() => void>();
  const errors: unknown[] = [];
  const hub = new GamepadHub(() => { native.opened++; return native; }, frames, listener => { wakeListeners.add(listener); return () => wakeListeners.delete(listener); }, error => errors.push(error));
  const wake = () => { for (const listener of wakeListeners) listener(); };
  return { native, frames, hub, wake, wakeListeners, errors };
}

describe("parseRecord", () => {
  test("reads pads, flags and values as native writes them", () => {
    const pad = { ...standardPad(7), buttons: [1, 0.5], axes: [-1], vibration: false };
    const { everyFrame, pads } = parseRecord(encode([pad], true), encode([pad], true).length);
    expect(everyFrame).toBe(true);
    expect(pads).toHaveLength(1);
    expect(pads[0]!.id).toBe(7);
    expect([pads[0]!.vendor, pads[0]!.product, pads[0]!.standard, pads[0]!.vibration]).toEqual([0x045e, 0x028e, true, false]);
    expect([...pads[0]!.buttons]).toEqual([1, 0.5]);
    expect([...pads[0]!.axes]).toEqual([-1]);
  });

  test("a device with more than 255 buttons leaves the next pad where its count says", () => {
    const many = { ...standardPad(1), standard: false, buttons: Array<number>(300).fill(1), axes: [0.25] };
    const record = encode([many, standardPad(2)], false);
    const { pads } = parseRecord(record, record.length);
    expect(pads.map(pad => [pad.id, pad.buttons.length, pad.axes.length, pad.standard])).toEqual([[1, 300, 1, false], [2, 17, 4, true]]);
  });

  test("refuses a record of another version", () => {
    const record = encode([], false);
    record[0] = 2;
    expect(() => parseRecord(record, record.length)).toThrow("unknown poll record");
  });
});

describe("deadzone", () => {
  test("a standard stick is radial and rescaled; other axes each on their own", () => {
    expect(applyDeadzone([0.05, 0.05, 0, 0], true, 0.1)).toEqual([0, 0, 0, 0]);
    const [x, y] = applyDeadzone([0.6, 0.8, 0, 0], true, 0.5);
    // Magnitude 1 stays 1 and keeps its direction.
    expect(x).toBeCloseTo(0.6);
    expect(y).toBeCloseTo(0.8);
    const [half] = applyDeadzone([0.75, 0, 0, 0], true, 0.5);
    expect(half).toBeCloseTo(0.5);
    expect(applyDeadzone([-0.75, 0.05], false, 0.5)).toEqual([-0.5, 0]);
    expect(applyDeadzone([0.05, 2], true, 0)).toEqual([0.05, 1]);
  });
});

describe("GamepadHub", () => {
  test("loads and polls nothing until something subscribes", () => {
    const { native, frames, hub } = setup();
    expect(hub.gamepads()).toEqual([]);
    expect(hub.backend).toBeNull();
    expect(native.opened).toBe(0);
    expect(frames.pending.size).toBe(0);
  });

  test("polls on the frame after a wake, not before and not again while idle", () => {
    const { native, frames, hub, wake } = setup();
    native.pads = [standardPad(1, "Xbox Controller")];
    const events: GamepadEvent[] = [];
    hub.subscribe(event => events.push(event));
    expect(native.watching).toBe(true);
    expect(hub.backend).toBe("evdev");
    expect(native.polls).toBe(0);
    frames.run(10);
    expect(native.polls).toBe(1);
    expect(events.map(event => event.type)).toEqual(["connected"]);
    const pad = events[0]!.gamepad;
    expect(pad).toMatchObject({ index: 0, name: "Xbox Controller", id: "Xbox Controller (STANDARD GAMEPAD Vendor: 045e Product: 028e)", mapping: "standard", connected: true, vibration: true, timestamp: 10, vendorId: 0x045e, productId: 0x028e });
    expect(pad.buttons).toHaveLength(17);
    expect(frames.pending.size).toBe(0);
    // Nothing changed and nothing woke: no frame is asked for.
    frames.run(20);
    expect(native.polls).toBe(1);
    native.pads[0]!.buttons[0] = 1;
    wake();
    wake();
    expect(frames.pending.size).toBe(1);
    frames.run(30);
    expect(native.polls).toBe(2);
    const input = events[1] as Extract<GamepadEvent, { type: "input" }>;
    expect(input.type).toBe("input");
    expect(input.gamepad.buttons[0]).toEqual({ pressed: true, touched: true, value: 1 });
    expect(input.previous.buttons[0]!.pressed).toBe(false);
    expect(input.gamepad.timestamp).toBe(30);
  });

  test("a stick moving inside the deadzone reaches no one; a trigger under the threshold is no press", () => {
    const { native, frames, hub, wake } = setup();
    native.pads = [standardPad(1)];
    const events: GamepadEvent[] = [];
    hub.subscribe(event => events.push(event), { deadzone: 0.2 });
    frames.run(1);
    native.pads[0]!.axes[0] = 0.1;
    wake();
    frames.run(2);
    expect(events.map(event => event.type)).toEqual(["connected"]);
    native.pads[0]!.axes[0] = 1;
    native.pads[0]!.buttons[6] = 0.1;
    wake();
    frames.run(3);
    expect(events.map(event => event.type)).toEqual(["connected", "input"]);
    expect(events[1]!.gamepad.axes[0]).toBe(1);
    expect(events[1]!.gamepad.buttons[6]!.pressed).toBe(false);
    expect(events[1]!.gamepad.buttons[6]!.value).toBeCloseTo(0.1);
  });

  test("polls every frame while the platform reports no input changes and a pad is there", () => {
    const { native, frames, hub } = setup();
    native.everyFrame = true;
    native.pads = [standardPad(1)];
    hub.subscribe(() => {});
    frames.run(1);
    frames.run(2);
    frames.run(3);
    expect(native.polls).toBe(3);
    native.everyFrame = false;
    frames.run(4);
    expect(frames.pending.size).toBe(0);
  });

  test("disconnects free their index for the next controller, others keep theirs", () => {
    const { native, frames, hub, wake } = setup();
    native.pads = [standardPad(1, "first"), standardPad(2, "second")];
    const events: GamepadEvent[] = [];
    hub.subscribe(event => events.push(event));
    frames.run(1);
    native.pads = [native.pads[1]!];
    wake();
    frames.run(2);
    native.pads = [standardPad(3, "third"), native.pads[0]!];
    wake();
    frames.run(3);
    expect(events.map(event => `${event.type} ${event.gamepad.name}@${event.gamepad.index}`)).toEqual([
      "connected first@0", "connected second@1", "disconnected first@0", "connected third@0",
    ]);
    expect(events[2]!.gamepad.connected).toBe(false);
    expect(hub.gamepads().map(pad => pad.name)).toEqual(["third", "second"]);
  });

  test("a controller leaving as another arrives in one frame: disconnected first, its index reused", () => {
    const { native, frames, hub, wake } = setup();
    native.pads = [standardPad(1, "P1")];
    const events: GamepadEvent[] = [];
    hub.subscribe(event => events.push(event));
    frames.run(1);
    native.pads = [standardPad(2, "P2")];
    wake();
    frames.run(2);
    expect(events.map(event => `${event.type} ${event.gamepad.name}@${event.gamepad.index}`)).toEqual([
      "connected P1@0", "disconnected P1@0", "connected P2@0",
    ]);
    expect(hub.gamepads().map(pad => `${pad.name}@${pad.index}`)).toEqual(["P2@0"]);
  });

  test("a late subscriber hears of the connected pads; the last one leaving stops native", () => {
    const { native, frames, hub, wake, wakeListeners } = setup();
    native.pads = [standardPad(1)];
    const stopFirst = hub.subscribe(() => {});
    frames.run(1);
    const late: GamepadEvent[] = [];
    const stopLate = hub.subscribe(event => late.push(event));
    expect(late.map(event => event.type)).toEqual(["connected"]);
    stopFirst();
    expect(native.watching).toBe(true);
    wake();
    stopLate();
    expect(native.watching).toBe(false);
    expect(frames.pending.size).toBe(0);
    expect(wakeListeners.size).toBe(0);
    expect(hub.gamepads()).toEqual([]);
  });

  test("a listener subscribed while a frame tells of new pads hears each one connect once", () => {
    const { native, frames, hub } = setup();
    native.pads = [standardPad(1), standardPad(2)];
    const late: string[] = [];
    let subscribed = false;
    hub.subscribe(() => {
      if (subscribed) return;
      subscribed = true;
      hub.subscribe(event => late.push(`${event.type} ${event.gamepad.index}`));
    });
    frames.run(1);
    expect(late).toEqual(["connected 0", "connected 1"]);
  });

  test("a throwing listener is reported and the others still hear the event", () => {
    const { native, frames, hub, errors } = setup();
    native.pads = [standardPad(1)];
    const heard: string[] = [];
    hub.subscribe(() => { throw new Error("listener failed"); });
    hub.subscribe(event => heard.push(event.type));
    frames.run(1);
    expect(heard).toEqual(["connected"]);
    expect((errors[0] as Error).message).toBe("listener failed");
  });

  test("rumble passes the magnitudes and says when it cannot", () => {
    const { native, frames, hub } = setup();
    expect(hub.rumble(0)).toEqual({ supported: false, error: "No gamepad at index 0 (subscribe first)" });
    native.pads = [standardPad(5, "Pad")];
    hub.subscribe(() => {});
    frames.run(1);
    expect(hub.rumble(0, { strongMagnitude: 1, weakMagnitude: 0.25, duration: 300 })).toEqual({ supported: true });
    expect(native.rumbles).toEqual([[5, 1, 0.25, 0, 0, 300]]);
    native.rumbleResult = 1;
    expect(hub.rumble(0)).toEqual({ supported: false, error: "Pad has no motors evdev can drive" });
    expect(hub.rumble(1)).toEqual({ supported: false, error: "No gamepad at index 1" });
    expect(() => hub.rumble(0, { strongMagnitude: 2 })).toThrow("strongMagnitude must be in [0, 1]");
    expect(() => hub.rumble(0, { duration: 70_000 })).toThrow("duration must be 0 to 65535 ms");
  });

  test("an unusable native library fails the subscribe and leaves nothing running", () => {
    const frames = new Frames();
    const listeners = new Set<() => void>();
    const hub = new GamepadHub(() => { throw new Error("no library"); }, frames, listener => { listeners.add(listener); return () => listeners.delete(listener); }, () => {});
    expect(() => hub.subscribe(() => {})).toThrow("no library");
    expect(listeners.size).toBe(0);
    expect(frames.pending.size).toBe(0);
  });
});

describe("focus navigation", () => {
  function navigation(options: FocusNavigationOptions = {}) {
    const context = setup();
    const actions: FocusNavigation[] = [];
    context.native.pads = [standardPad(1)];
    const stop = focusNavigation(context.hub, action => actions.push(action), { repeatDelay: 400, repeatInterval: 100, ...options });
    context.frames.run(0);
    const set = (time: number, change: (pad: FakePad) => void) => {
      change(context.native.pads[0]!);
      context.wake();
      context.frames.run(time);
    };
    return { ...context, actions, stop, set };
  }

  test("the D-pad moves focus at once, then repeats while held on the frame clock", () => {
    const { actions, frames, set } = navigation();
    set(1000, pad => { pad.buttons[13] = 1; });
    expect(actions).toEqual(["down"]);
    // Held: frames keep coming without wakes, repeating after the delay, then every interval.
    for (const time of [1100, 1399, 1400, 1450, 1500, 1600]) frames.run(time);
    expect(actions).toEqual(["down", "down", "down", "down"]);
    set(1650, pad => { pad.buttons[13] = 0; });
    expect(frames.pending.size).toBe(0);
    frames.run(2000);
    expect(actions).toEqual(["down", "down", "down", "down"]);
  });

  test("the left stick past the threshold moves along its larger axis", () => {
    const { actions, set } = navigation();
    set(10, pad => { pad.axes = [-0.9, 0.3, 0, 0]; });
    set(20, pad => { pad.axes = [0, 0, 0, 0]; });
    set(30, pad => { pad.axes = [0.2, -0.3, 0, 0]; });
    expect(actions).toEqual(["left"]);
  });

  test("A activates and B cancels on the press, not while held", () => {
    const { actions, set } = navigation();
    set(10, pad => { pad.buttons[0] = 1; });
    set(20, pad => { pad.buttons[2] = 1; });
    set(30, pad => { pad.buttons[1] = 1; });
    expect(actions).toEqual(["activate", "cancel"]);
  });

  test("LB and RB go to the previous and next control of the Tab order on the press; other buttons when set", () => {
    const { actions, set } = navigation();
    set(10, pad => { pad.buttons[5] = 1; });
    set(20, pad => { pad.buttons[5] = 0; });
    set(30, pad => { pad.buttons[4] = 1; });
    set(40, pad => { pad.buttons[4] = 1; pad.buttons[3] = 1; });
    expect(actions).toEqual(["next", "previous"]);
    const swapped = navigation({ previousButton: 6, nextButton: null });
    swapped.set(10, pad => { pad.buttons[5] = 1; });
    swapped.set(20, pad => { pad.buttons[6] = 1; });
    expect(swapped.actions).toEqual(["previous"]);
  });

  test("while on, the followed controllers' D-pad keys are the plugin's alone, so the D-pad moves focus once", () => {
    const { native, stop, hub, frames } = navigation();
    expect(native.dpadKeys).toEqual([[0, true]]);
    const stopSecond = focusNavigation(hub, () => {});
    frames.run(1);
    stop();
    expect(native.dpadKeys).toEqual([[0, true]]);
    stopSecond();
    stopSecond();
    expect(native.dpadKeys).toEqual([[0, true], [0, false]]);
  });

  test("following one controller takes only its D-pad keys: another's still reach the app as arrows", () => {
    const { native, hub, frames, wake } = setup();
    native.pads = [standardPad(11, "first"), standardPad(12, "second")];
    const stop = focusNavigation(hub, () => {}, { gamepad: 1 });
    frames.run(1);
    expect(native.dpadKeys).toEqual([[12, true]]);
    // Its pad goes and another takes index 1: that one's keys are taken instead.
    native.pads = [standardPad(11, "first")];
    wake();
    frames.run(2);
    native.pads = [standardPad(11, "first"), standardPad(13, "third")];
    wake();
    frames.run(3);
    expect(native.dpadKeys).toEqual([[12, true], [12, false], [13, true]]);
    stop();
    expect(native.dpadKeys.at(-1)).toEqual([13, false]);
    expect(native.dpadKeys.some(([id]) => id === 11 || id === 0)).toBe(false);
  });

  test("stopping it unsubscribes, which stops native when nothing else listens", () => {
    const { native, stop, frames, set } = navigation();
    set(10, pad => { pad.buttons[12] = 1; });
    stop();
    expect(native.watching).toBe(false);
    expect(frames.pending.size).toBe(0);
  });

  test("direction reads nothing from a pad without the standard layout", () => {
    const pad = { mapping: "", buttons: [], axes: [-1, 0] } as never;
    expect(direction(pad, 0.5)).toBeUndefined();
  });
});
