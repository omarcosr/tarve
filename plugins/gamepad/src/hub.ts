// The controllers an app sees: what the native library reports, polled on the app's animation
// frames once it said something changed (or every frame where the platform tells of no input
// change), turned into W3C Gamepad-like snapshots with deadzones, and handed to subscribers.

/** W3C "standard" mapping: the buttons, in order. */
export const STANDARD_BUTTONS = [
  "a", "b", "x", "y", "leftShoulder", "rightShoulder", "leftTrigger", "rightTrigger",
  "back", "start", "leftStick", "rightStick", "dpadUp", "dpadDown", "dpadLeft", "dpadRight", "guide",
] as const;
export type StandardButton = (typeof STANDARD_BUTTONS)[number];
/** W3C "standard" mapping: the axes, in order (down and right are positive). */
export const STANDARD_AXES = ["leftX", "leftY", "rightX", "rightY"] as const;

export type GamepadBackend = "windows.gaming.input" | "xinput" | "evdev" | "android";
export const BACKENDS: Record<number, GamepadBackend> = { 1: "windows.gaming.input", 2: "xinput", 3: "evdev", 4: "android" };

export interface GamepadButton {
  readonly pressed: boolean;
  /** As `pressed`: no controller here reports a touch apart from a press. */
  readonly touched: boolean;
  /** 0 to 1; analog triggers in between. */
  readonly value: number;
}

export interface Gamepad {
  /** The W3C id: the name, then the USB vendor and product ids when known. */
  readonly id: string;
  /** Its slot: the lowest free one when it connected, kept until it disconnects (W3C). */
  readonly index: number;
  readonly name: string;
  /** USB ids; 0 where the platform does not tell them (XInput). */
  readonly vendorId: number;
  readonly productId: number;
  readonly connected: boolean;
  /** `"standard"`: `buttons` and `axes` follow the W3C standard layout (`STANDARD_BUTTONS`, `STANDARD_AXES`); `""`: the device's own order. */
  readonly mapping: "standard" | "";
  /** `performance.now()` of the frame that last saw it change. */
  readonly timestamp: number;
  readonly buttons: readonly GamepadButton[];
  /** -1 to 1, after the deadzone. */
  readonly axes: readonly number[];
  /** It has motors `rumble` drives. */
  readonly vibration: boolean;
}

export type GamepadEvent =
  | { readonly type: "connected"; readonly gamepad: Gamepad }
  | { readonly type: "disconnected"; readonly gamepad: Gamepad }
  /** A frame in which its buttons or axes changed; `previous` is how it was the frame before. */
  | { readonly type: "input"; readonly gamepad: Gamepad; readonly previous: Gamepad };

export interface GamepadOptions {
  /**
   * Stick deadzone, 0 to 1 (default 0.1): a standard stick (both its axes together) closer to
   * its centre reads 0, and the rest of its travel is scaled to start from 0 there. Applied to
   * each axis of a controller without the standard layout. 0 turns it off.
   */
  deadzone?: number;
  /** A button counts as pressed above this value (default 0.12, as browsers take an analog trigger). */
  pressThreshold?: number;
}

export interface RumbleEffect {
  /** The low-frequency (left, strong) motor, 0 to 1. */
  strongMagnitude?: number;
  /** The high-frequency (right, weak) motor, 0 to 1. */
  weakMagnitude?: number;
  /** The trigger motors (Xbox One and Series controllers on Windows), 0 to 1. */
  leftTrigger?: number;
  rightTrigger?: number;
  /** Milliseconds (default 200, at most 65535); 0 stops the motors. */
  duration?: number;
}

export interface RumbleResult {
  /** The motors started (or stopped). */
  readonly supported: boolean;
  readonly error?: string;
}

/** The native library's calls (src/index.ts binds them; tests give a fake). */
export interface NativeGamepads {
  /** Starts watching; the backend number, or throws why it cannot. */
  watch(): number;
  unwatch(): void;
  /** Fills `out` with the poll record and returns its size (larger than `out`: nothing written). */
  poll(out: Uint8Array): number;
  name(id: number): string;
  /** 0 played, 1 no motors, 2 no such pad, 3 not watching. */
  rumble(id: number, strong: number, weak: number, leftTrigger: number, rightTrigger: number, durationMs: number): number;
  /**
   * While true, the D-pad keys of pad `id` (0: of every controller, those that connect later too)
   * reach only the library, not the app's keyboard input (Android).
   */
  takeDpadKeys(id: number, take: boolean): void;
}

/** The app's animation frames (`app.requestAnimationFrame`). */
export interface FrameClock {
  request(callback: (time: number) => void): number;
  cancel(handle: number): void;
}

interface RawPad {
  id: number;
  vendor: number;
  product: number;
  standard: boolean;
  vibration: boolean;
  buttons: Float32Array;
  axes: Float32Array;
}

/** Parses `gamepad_poll`'s record (native/src/lib.rs, native/src/pad.rs). */
export function parseRecord(bytes: Uint8Array, size: number): { everyFrame: boolean; pads: RawPad[] } {
  const view = new DataView(bytes.buffer, bytes.byteOffset, size);
  if (size < 8 || view.getUint8(0) !== 1) throw new Error(`gamepad: unknown poll record (version ${size ? view.getUint8(0) : "none"})`);
  const everyFrame = (view.getUint8(1) & 1) !== 0;
  const count = view.getUint32(4, true);
  const pads: RawPad[] = [];
  let at = 8;
  for (let index = 0; index < count; index++) {
    const id = view.getUint32(at, true);
    const vendor = view.getUint16(at + 4, true);
    const product = view.getUint16(at + 6, true);
    const buttons = new Float32Array(view.getUint16(at + 8, true));
    const axes = new Float32Array(view.getUint16(at + 10, true));
    const flags = view.getUint8(at + 12);
    at += 16;
    for (let button = 0; button < buttons.length; button++, at += 4) buttons[button] = view.getFloat32(at, true);
    for (let axis = 0; axis < axes.length; axis++, at += 4) axes[axis] = view.getFloat32(at, true);
    pads.push({ id, vendor, product, standard: (flags & 1) !== 0, vibration: (flags & 2) !== 0, buttons, axes });
  }
  return { everyFrame, pads };
}

const hex = (value: number) => value.toString(16).padStart(4, "0");

/** Scaled deadzone: 0 inside `zone`, the rest of the travel stretched back to 0..1. */
function dead(magnitude: number, zone: number): number {
  return magnitude <= zone ? 0 : Math.min(1, (magnitude - zone) / (1 - zone));
}

export function applyDeadzone(axes: ArrayLike<number>, standard: boolean, zone: number): number[] {
  const out = Array.from(axes, value => Math.max(-1, Math.min(1, value)));
  if (zone <= 0) return out;
  if (!standard) return out.map(value => Math.sign(value) * dead(Math.abs(value), zone));
  for (const x of [0, 2]) {
    const y = x + 1;
    const magnitude = Math.hypot(out[x] ?? 0, out[y] ?? 0);
    const scale = magnitude === 0 ? 0 : dead(magnitude, zone) / magnitude;
    out[x] = (out[x] ?? 0) * scale;
    out[y] = (out[y] ?? 0) * scale;
  }
  return out;
}

function validOptions(options: GamepadOptions = {}): Required<GamepadOptions> {
  const deadzone = options.deadzone ?? 0.1;
  const pressThreshold = options.pressThreshold ?? 0.12;
  if (!(deadzone >= 0 && deadzone < 1)) throw new RangeError(`gamepad: deadzone must be in [0, 1), got ${deadzone}`);
  if (!(pressThreshold >= 0 && pressThreshold < 1)) throw new RangeError(`gamepad: pressThreshold must be in [0, 1), got ${pressThreshold}`);
  return { deadzone, pressThreshold };
}

interface Slot {
  raw: RawPad;
  index: number;
  name: string;
  timestamp: number;
  connected: boolean;
}

interface Subscriber {
  listener: (event: GamepadEvent) => void;
  options: Required<GamepadOptions>;
}

export class GamepadHub {
  private slots: Slot[] = [];
  private subscribers = new Set<Subscriber>();
  /** Called every frame while held (`hold`): repeats of a held direction. */
  private holders = new Set<(time: number) => void>();
  /** Per `takeDpadKeys` hold: the pad index it follows, undefined for every pad. */
  private dpadKeyTakers = new Set<{ index: number | undefined }>();
  /** What native takes the D-pad keys of: every controller's, or these pad ids'. */
  private dpadKeysOfEvery = false;
  private dpadKeysOf = new Set<number>();
  private watching = false;
  private backendKind = 0;
  private frame: number | undefined;
  private everyFrame = false;
  private buffer = new Uint8Array(1024);
  private offWake: (() => void) | undefined;

  constructor(
    private readonly native: () => NativeGamepads,
    private readonly frames: FrameClock,
    /** Subscribes to the library's `gamepad.wake` events. */
    private readonly wakes: (listener: () => void) => () => void,
    /** A listener or a poll threw: reported without stopping the others. */
    private readonly report: (error: unknown) => void,
  ) {}

  get backend(): GamepadBackend | null {
    return this.watching ? BACKENDS[this.backendKind] ?? null : null;
  }

  subscribe(listener: (event: GamepadEvent) => void, options?: GamepadOptions): () => void {
    if (typeof listener !== "function") throw new TypeError("gamepad: subscribe needs a listener function");
    const subscriber: Subscriber = { listener, options: validOptions(options) };
    this.start();
    this.subscribers.add(subscriber);
    // Pads already connected: a late subscriber hears of them as connected.
    for (const slot of this.slots) this.deliver(subscriber, { type: "connected", gamepad: this.snapshot(slot, subscriber.options) });
    return () => {
      if (this.subscribers.delete(subscriber)) this.stopWhenUnused();
    };
  }

  /**
   * While held, the D-pad keys of the controller at `index` (of every one when undefined) reach
   * only the plugin, not the app's keyboard input (Android hands them to the app as arrow keys
   * too); other controllers' still reach the app. Returns the release. Needs a subscription.
   */
  takeDpadKeys(index?: number): () => void {
    const taker = { index };
    this.dpadKeyTakers.add(taker);
    this.syncDpadKeys();
    return () => {
      if (this.dpadKeyTakers.delete(taker)) this.syncDpadKeys();
    };
  }

  /** Tells native whose D-pad keys the holds of `takeDpadKeys` take, as pads come and go. */
  private syncDpadKeys(): void {
    const takers = [...this.dpadKeyTakers];
    const every = takers.some(taker => taker.index === undefined);
    const ids = new Set(every ? [] : this.slots.filter(slot => takers.some(taker => taker.index === slot.index)).map(slot => slot.raw.id));
    if (every === this.dpadKeysOfEvery && ids.size === this.dpadKeysOf.size && [...ids].every(id => this.dpadKeysOf.has(id))) return;
    const native = this.native();
    if (every !== this.dpadKeysOfEvery) native.takeDpadKeys(0, every);
    for (const id of this.dpadKeysOf) if (!ids.has(id)) native.takeDpadKeys(id, false);
    for (const id of ids) if (!this.dpadKeysOf.has(id)) native.takeDpadKeys(id, true);
    this.dpadKeysOfEvery = every;
    this.dpadKeysOf = ids;
  }

  /** Keeps frames (and polls) coming while held, calling `tick` on each; returns the release. */
  hold(tick: (time: number) => void): () => void {
    this.holders.add(tick);
    this.schedule();
    return () => {
      this.holders.delete(tick);
    };
  }

  gamepads(options?: GamepadOptions): Gamepad[] {
    const valid = validOptions(options);
    return this.slots.filter(slot => slot.connected).map(slot => this.snapshot(slot, valid));
  }

  rumble(index: number, effect: RumbleEffect = {}): RumbleResult {
    if (!Number.isInteger(index) || index < 0) throw new TypeError(`gamepad: rumble needs a gamepad index, got ${index}`);
    const slot = this.slots.find(candidate => candidate.index === index);
    if (!this.watching || !slot) return { supported: false, error: `No gamepad at index ${index}${this.watching ? "" : " (subscribe first)"}` };
    const unit = (name: string, value: number | undefined) => {
      const number = value ?? 0;
      if (!(number >= 0 && number <= 1)) throw new RangeError(`gamepad: rumble ${name} must be in [0, 1], got ${value}`);
      return number;
    };
    const duration = effect.duration ?? 200;
    if (!Number.isInteger(duration) || duration < 0 || duration > 65_535) throw new RangeError(`gamepad: rumble duration must be 0 to 65535 ms, got ${effect.duration}`);
    const result = this.native().rumble(slot.raw.id, unit("strongMagnitude", effect.strongMagnitude), unit("weakMagnitude", effect.weakMagnitude), unit("leftTrigger", effect.leftTrigger), unit("rightTrigger", effect.rightTrigger), duration);
    if (result === 0) return { supported: true };
    if (result === 1) return { supported: false, error: `${slot.name} has no motors ${this.backend} can drive` };
    return { supported: false, error: `No gamepad at index ${index}` };
  }

  private start(): void {
    if (this.watching) return;
    const native = this.native();
    this.offWake = this.wakes(() => this.schedule());
    try {
      this.backendKind = native.watch();
    } catch (error) {
      this.offWake();
      this.offWake = undefined;
      throw error;
    }
    this.watching = true;
    // The first poll lists what is connected already.
    this.schedule();
  }

  private stopWhenUnused(): void {
    if (this.subscribers.size || !this.watching) return;
    this.watching = false;
    this.holders.clear();
    if (this.frame !== undefined) this.frames.cancel(this.frame);
    this.frame = undefined;
    this.offWake?.();
    this.offWake = undefined;
    this.slots = [];
    this.everyFrame = false;
    // Unwatching drops what native took.
    this.dpadKeysOfEvery = false;
    this.dpadKeysOf = new Set();
    this.native().unwatch();
  }

  private schedule(): void {
    if (this.frame !== undefined || !this.watching) return;
    this.frame = this.frames.request(time => {
      this.frame = undefined;
      try {
        this.tick(time);
      } catch (error) {
        this.report(error);
      }
      if (this.everyFrame || this.holders.size) this.schedule();
    });
  }

  private poll(): ReturnType<typeof parseRecord> {
    const native = this.native();
    let size = native.poll(this.buffer);
    if (size > this.buffer.length) {
      this.buffer = new Uint8Array(size * 2);
      size = native.poll(this.buffer);
    }
    return parseRecord(this.buffer, size);
  }

  private tick(time: number): void {
    if (!this.watching) return;
    const { everyFrame, pads } = this.poll();
    this.everyFrame = everyFrame;
    const events: { slot: Slot; type: "connected" | "disconnected" | "input"; previous?: RawPad }[] = [];
    // Those gone first: a controller arriving in the same frame takes the index one freed.
    const seen = new Set(pads.map(raw => raw.id));
    for (const slot of [...this.slots]) {
      if (seen.has(slot.raw.id)) continue;
      slot.connected = false;
      this.slots.splice(this.slots.indexOf(slot), 1);
      events.push({ slot, type: "disconnected" });
    }
    for (const raw of pads) {
      const slot = this.slots.find(candidate => candidate.raw.id === raw.id);
      if (!slot) {
        const used = new Set(this.slots.map(candidate => candidate.index));
        let index = 0;
        while (used.has(index)) index++;
        const added: Slot = { raw, index, name: this.native().name(raw.id), timestamp: time, connected: true };
        this.slots.push(added);
        events.push({ slot: added, type: "connected" });
        continue;
      }
      const changed = raw.buttons.length !== slot.raw.buttons.length || raw.axes.length !== slot.raw.axes.length || raw.standard !== slot.raw.standard
        || raw.buttons.some((value, button) => value !== slot.raw.buttons[button]) || raw.axes.some((value, axis) => value !== slot.raw.axes[axis]);
      if (changed) {
        const previous = slot.raw;
        slot.raw = raw;
        slot.timestamp = time;
        events.push({ slot, type: "input", previous });
      }
    }
    this.slots.sort((a, b) => a.index - b.index);
    if (events.some(event => event.type !== "input")) this.syncDpadKeys();
    // Those subscribing from a listener heard this frame's pads as they are now, from subscribe.
    let subscribers: Subscriber[] | undefined;
    for (const event of events) {
      for (const subscriber of subscribers ??= [...this.subscribers]) {
        if (!this.subscribers.has(subscriber)) continue;
        const gamepad = this.snapshot(event.slot, subscriber.options);
        if (event.type !== "input") {
          this.deliver(subscriber, { type: event.type, gamepad });
          continue;
        }
        const previous = this.snapshot({ ...event.slot, raw: event.previous! }, subscriber.options);
        // Deadzone and threshold may hide the change from this subscriber.
        const same = gamepad.axes.every((value, axis) => value === previous.axes[axis])
          && gamepad.buttons.every((button, index) => button.value === previous.buttons[index]!.value && button.pressed === previous.buttons[index]!.pressed);
        if (!same) this.deliver(subscriber, { type: "input", gamepad, previous });
      }
    }
    for (const holder of [...this.holders]) holder(time);
  }

  private deliver(subscriber: Subscriber, event: GamepadEvent): void {
    try {
      subscriber.listener(event);
    } catch (error) {
      this.report(error);
    }
  }

  private snapshot(slot: Slot, options: Required<GamepadOptions>): Gamepad {
    const { raw } = slot;
    const details = [raw.standard ? "STANDARD GAMEPAD" : "", raw.vendor || raw.product ? `Vendor: ${hex(raw.vendor)} Product: ${hex(raw.product)}` : ""].filter(Boolean).join(" ");
    return Object.freeze({
      id: details ? `${slot.name} (${details})` : slot.name,
      index: slot.index,
      name: slot.name,
      vendorId: raw.vendor,
      productId: raw.product,
      connected: slot.connected,
      mapping: raw.standard ? "standard" : "",
      timestamp: slot.timestamp,
      buttons: Object.freeze(Array.from(raw.buttons, value => {
        const pressed = value > options.pressThreshold;
        return Object.freeze({ pressed, touched: pressed, value: Math.max(0, Math.min(1, value)) });
      })),
      axes: Object.freeze(applyDeadzone(raw.axes, raw.standard, options.deadzone)),
      vibration: raw.vibration,
    });
  }
}
