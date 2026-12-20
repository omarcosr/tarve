import { HEADLESS_FRAME_MS, RealTurns } from "@tarve/headless";

/** The runtime's own timers and clocks, kept to put back and to yield real turns of the event loop. */
const real = {
  setTimeout: globalThis.setTimeout,
  clearTimeout: globalThis.clearTimeout,
  setInterval: globalThis.setInterval,
  clearInterval: globalThis.clearInterval,
  clearImmediate: globalThis.clearImmediate,
  Date: globalThis.Date,
  now: performance.now.bind(performance),
};

/** Fake timer ids start far above the runtime's own numeric ones, so a stray id never names a real timer. */
const FIRST_ID = 0x40000000;
/** Timers `advance`, `runAll` and `runToFrame` fire at most before they give up: an interval or a timer that re-arms itself never ends. */
const DEFAULT_LIMIT = 10_000;

interface Timer {
  id: number;
  callback: (...args: unknown[]) => unknown;
  args: unknown[];
  due: number;
  /** Set for an interval: it fires again this long after it was due. */
  interval?: number;
  /** Insertion order: timers due at the same time fire in it. */
  order: number;
  handle: TimerHandle;
}

/** What `setTimeout` and `setInterval` return while the clock is installed: Node.js's `Timeout` methods, and the id as a number. */
export interface TimerHandle {
  ref(): TimerHandle;
  unref(): TimerHandle;
  hasRef(): boolean;
  refresh(): TimerHandle;
  [Symbol.toPrimitive](): number;
}

export interface ClockOptions {
  /** What `Date.now()` and `new Date()` read when the clock is installed. Default: the real date then. */
  date?: Date | number | string;
}

export interface RunOptions {
  /** Timers fired at most before it throws. Default 10000. */
  limit?: number;
}

/**
 * Time under a test's control. While installed, `setTimeout`, `setInterval`, `setImmediate` (with
 * their `clear`), `Date` and `performance.now()` follow it and nothing moves until `advance`, `runAll` or
 * `runToFrame` does: timers fire in time order (those due together in the order they were set),
 * each followed by every microtask it queued, as in a real event loop. As in Node.js and Bun, a
 * delay under 1 ms waits 1 ms, and an immediate is due at once: it runs after the timers due with
 * the one that set it, before those due later. Headless renders made while
 * it is installed run on it: their transitions, springs and keyframe animations, caret,
 * `requestAnimationFrame` frames and animated images step as it advances.
 */
export interface FakeClock {
  /** Milliseconds advanced since the clock was installed. */
  readonly elapsed: number;
  /** Timers waiting to fire. */
  readonly pending: number;
  /**
   * Moves time `milliseconds` on (whole milliseconds, rounded up), firing every timer due by then
   * in order, and the animation frames on the way; then waits for the renders to settle.
   */
  advance(milliseconds: number, options?: RunOptions): Promise<void>;
  /** Fires timers until none is left (time moves to each), including those they set; throws past `limit`. */
  runAll(options?: RunOptions): Promise<void>;
  /** Moves time to the next animation frame (every 16 ms of the clock), firing what is due on the way. */
  runToFrame(): Promise<void>;
  /** Puts the real timers and clocks back; pending fake timers are dropped, but open renders' frames and motion go on with the real ones. `cleanup()` does it. */
  uninstall(): void;
}

let installed: Clock | undefined;
/** Waits for every open render to settle (set by index.ts, which knows them). */
let settleRenders: () => Promise<void> = async () => {};

/** Hands every open render to the real timers, `performance.now()` having jumped by `shift` ms (set by index.ts). */
let retimeRenders: (shift: number) => void = () => {};

/** @internal How the clock waits for renders once it moved. */
export function setRenderSettler(settle: () => Promise<void>): void {
  settleRenders = settle;
}

/** @internal How the clock hands the renders' pending frame and motion timers to the real timers as it is uninstalled. */
export function setRenderRetimer(retime: (shift: number) => void): void {
  retimeRenders = retime;
}

/** The installed fake clock, if any. */
export function currentClock(): FakeClock | undefined {
  return installed;
}

/**
 * Whole milliseconds a timer waits: rounded up, so it never fires before its delay, and as in
 * Node.js and Bun 1 for a delay under 1 ms, not a number or past 2^31 - 1.
 */
function delayOf(value: unknown): number {
  const delay = Number(value);
  return delay >= 1 && delay <= 0x7fffffff ? Math.ceil(delay) : 1;
}

class Clock implements FakeClock {
  private time: number;
  private readonly start: number;
  private readonly dateStart: number;
  private readonly timers = new Map<number, Timer>();
  private nextId = FIRST_ID;
  private order = 0;
  private running = false;
  private readonly restore: (() => void)[] = [];

  constructor(options: ClockOptions) {
    // On the frame grid, and past the real clock: renders made before keep a clock that only moves on.
    this.start = Math.ceil(real.now() / HEADLESS_FRAME_MS) * HEADLESS_FRAME_MS;
    this.time = this.start;
    const date = options.date === undefined ? real.Date.now() : new real.Date(options.date).getTime();
    if (!Number.isFinite(date)) throw new RangeError(`installClock: invalid date ${String(options.date)}`);
    this.dateStart = date;
  }

  get elapsed(): number {
    return this.time - this.start;
  }

  get pending(): number {
    return this.timers.size;
  }

  install(): void {
    const globals = globalThis as unknown as Record<string, unknown>;
    const replace = (name: string, value: unknown) => {
      const had = name in globals;
      const previous = globals[name];
      globals[name] = value;
      this.restore.push(() => {
        if (had) globals[name] = previous;
        else delete globals[name];
      });
    };
    replace("setTimeout", (callback: unknown, delay?: unknown, ...args: unknown[]) => this.add(callback, delayOf(delay), args, false));
    replace("setInterval", (callback: unknown, delay?: unknown, ...args: unknown[]) => this.add(callback, delayOf(delay), args, true));
    replace("clearTimeout", (handle: unknown) => this.clear(handle, real.clearTimeout));
    replace("clearInterval", (handle: unknown) => this.clear(handle, real.clearInterval));
    replace("setImmediate", (callback: unknown, ...args: unknown[]) => this.add(callback, 0, args, false));
    // txiki.js has no clearImmediate: there an immediate set before the clock is a `setTimeout`.
    replace("clearImmediate", (handle: unknown) => this.clear(handle, real.clearImmediate ?? real.clearTimeout));
    replace("Date", this.fakeDate());
    // txiki.js's `performance.now` cannot be redefined, so the global `performance` is replaced.
    const own = Object.getOwnPropertyDescriptor(globalThis, "performance");
    Object.defineProperty(globalThis, "performance", { value: this.fakePerformance(), configurable: true, writable: true, enumerable: own?.enumerable ?? true });
    this.restore.push(() => {
      if (own) Object.defineProperty(globalThis, "performance", own);
      else delete (globalThis as { performance?: unknown }).performance;
    });
  }

  /** `performance` reading the clock's time; everything else is the runtime's own. */
  private fakePerformance(): Performance {
    const performance = globalThis.performance;
    const now = () => this.time;
    return new Proxy(Object.create(Object.getPrototypeOf(performance)) as Performance, {
      get(_target, key) {
        if (key === "now") return now;
        const value: unknown = Reflect.get(performance, key);
        return typeof value === "function" ? value.bind(performance) : value;
      },
      has: (_target, key) => key === "now" || Reflect.has(performance, key),
    });
  }

  private fakeDate(): DateConstructor {
    const RealDate = real.Date;
    const now = () => this.dateStart + this.elapsed;
    function FakeDate(this: unknown, ...args: unknown[]): unknown {
      if (!new.target) return new RealDate(now()).toString();
      return Reflect.construct(RealDate, args.length === 0 ? [now()] : args, new.target);
    }
    Object.setPrototypeOf(FakeDate, RealDate);
    FakeDate.prototype = RealDate.prototype;
    FakeDate.now = now;
    return FakeDate as unknown as DateConstructor;
  }

  private add(callback: unknown, wait: number, args: unknown[], repeat: boolean): TimerHandle {
    if (typeof callback !== "function") throw new TypeError(`The "callback" argument must be a function. Received ${typeof callback}`);
    const id = this.nextId++;
    const clock = this;
    const handle: TimerHandle = {
      ref: () => handle,
      unref: () => handle,
      hasRef: () => true,
      refresh() {
        const timer = clock.timers.get(id);
        if (timer) { timer.due = clock.time + wait; timer.order = clock.order++; }
        return handle;
      },
      [Symbol.toPrimitive]: () => id,
    };
    this.timers.set(id, { id, callback: callback as Timer["callback"], args, due: this.time + wait, ...(repeat ? { interval: wait } : {}), order: this.order++, handle });
    return handle;
  }

  private clear(handle: unknown, realClear: (handle: never) => void): void {
    const id = typeof handle === "object" && handle !== null && Symbol.toPrimitive in handle ? Number(handle as TimerHandle) : typeof handle === "number" ? handle : undefined;
    const timer = id === undefined ? undefined : this.timers.get(id);
    // A timer set before the clock was installed is the runtime's own.
    if (timer && (typeof handle === "number" || timer.handle === handle)) this.timers.delete(timer.id);
    else if (handle !== undefined && handle !== null) realClear(handle as never);
  }

  private next(): Timer | undefined {
    let first: Timer | undefined;
    for (const timer of this.timers.values()) {
      if (!first || timer.due < first.due || (timer.due === first.due && timer.order < first.order)) first = timer;
    }
    return first;
  }

  /** Fires the timers due by `target` (all of them when undefined) in order, then settles the renders. */
  private async run(target: number | undefined, options: RunOptions): Promise<void> {
    if (this.running) throw new Error("The fake clock is already moving: advance, runAll and runToFrame cannot run from a timer");
    if (installed !== this) throw new Error("The fake clock was uninstalled");
    const limit = options.limit ?? DEFAULT_LIMIT;
    const due = () => {
      const timer = this.next();
      return timer && (target === undefined || timer.due <= target) ? timer : undefined;
    };
    this.running = true;
    const turns = new RealTurns();
    try {
      let fired = 0;
      // What the renders do as they settle (an event handler's `setImmediate`) may be due too.
      do {
        for (let timer = due(); timer; timer = due()) {
          if (++fired > limit) {
            throw new Error(`The fake clock fired ${limit} timers and more are due: an interval, an animation that never ends or a timer that sets itself again`);
          }
          this.time = Math.max(this.time, timer.due);
          if (timer.interval === undefined) this.timers.delete(timer.id);
          else {
            timer.due += timer.interval;
            timer.order = this.order++;
          }
          timer.callback(...timer.args);
          await turns.next();
          if (installed !== this) return;
        }
        if (target !== undefined) this.time = Math.max(this.time, target);
        await settleRenders();
      } while (installed === this && due());
    } finally {
      turns.close();
      this.running = false;
    }
  }

  advance(milliseconds: number, options: RunOptions = {}): Promise<void> {
    if (!Number.isFinite(milliseconds) || milliseconds < 0) return Promise.reject(new RangeError("advance takes a finite number of milliseconds, 0 or more"));
    return this.run(this.time + Math.ceil(milliseconds), options);
  }

  runAll(options: RunOptions = {}): Promise<void> {
    return this.run(undefined, options);
  }

  runToFrame(): Promise<void> {
    return this.run(this.time - (this.time % HEADLESS_FRAME_MS) + HEADLESS_FRAME_MS, {});
  }

  uninstall(): void {
    if (installed !== this) return;
    installed = undefined;
    this.timers.clear();
    for (const undo of this.restore.splice(0).reverse()) undo();
    retimeRenders(real.now() - this.time);
  }
}

/**
 * Installs a fake clock (see `FakeClock`) until `uninstall()` or `cleanup()`. Install it before
 * `render`: a render made with it installed runs on it. Throws when one is installed already.
 */
export function installClock(options: ClockOptions = {}): FakeClock {
  if (installed) throw new Error("A fake clock is installed already: uninstall it (or call cleanup) first");
  const clock = new Clock(options);
  clock.install();
  installed = clock;
  return clock;
}
