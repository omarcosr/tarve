// The clock of a render process: setTimeout, setInterval, Date and performance.now follow the
// video's frames instead of the wall clock, so a timer, a toast's duration or a Date.now() lands on
// the same frame however long frames take to draw. It owns those globals for the whole process,
// installed before the view's modules load: only a video program run by renderVideo has it.

type Callback = (...args: unknown[]) => void;

interface Timer {
  callback: Callback;
  args: unknown[];
  /** Clock time (ms from frame 0) it is due. */
  due: number;
  /** Repeats every this many ms (setInterval). */
  interval?: number;
  delay: number;
}

/** What setTimeout and setInterval return: Node's Timeout methods, a number where one is expected. */
class VirtualTimeout {
  constructor(readonly id: number, private readonly clock: VirtualClock) {}
  ref(): this { return this; }
  unref(): this { return this; }
  hasRef(): boolean { return true; }
  refresh(): this { this.clock.refresh(this.id); return this; }
  close(): this { this.clock.clear(this.id); return this; }
  [Symbol.toPrimitive](): number { return this.id; }
}

// Far above the ids a runtime gives its own timers (set before the clock took over): a number
// passed to clearTimeout belongs to one clock or the other.
const FIRST_ID = 2 ** 30;

export class VirtualClock {
  /** Clock time: ms from frame 0. */
  now = 0;
  /** A timer's callback threw. Unset: it is thrown again, uncaught, as the runtime would. */
  onError?: (error: unknown) => void;
  private readonly timers = new Map<number, Timer>();
  private nextId = FIRST_ID;
  private drainQueued = false;
  private advancing = false;
  /** Timers due now wait for the next advanceTo: the render waits on something not the view's. */
  private holding = false;
  /**
   * A timer's callback is running, or (in advanceTo) the microtasks it caused: a 0 ms timer set
   * meanwhile waits 1 ms, as Node makes every timer wait, so a timer that sets itself again, from
   * its callback or after awaiting it, moves the clock on instead of holding the render at one time.
   */
  private nesting = false;

  constructor(
    /** Date.now() at frame 0. */
    readonly startDate: number,
    private readonly realSetTimeout: (callback: () => void, delay: number) => unknown,
  ) {}

  add(callback: unknown, delay: unknown, args: unknown[], repeat: boolean): VirtualTimeout {
    if (typeof callback !== "function") throw new TypeError(`The timer callback must be a function (got ${typeof callback})`);
    const ms = Math.max(this.nesting ? 1 : 0, Number(delay) || 0);
    const id = this.nextId++;
    // A repeating timer moves the clock on, as runtimes make every interval at least 1 ms.
    this.timers.set(id, { callback: callback as Callback, args, due: this.now + ms, delay: ms, ...(repeat ? { interval: Math.max(1, ms) } : {}) });
    if (ms === 0) this.queueDrain();
    return new VirtualTimeout(id, this);
  }

  owns(handle: unknown): boolean {
    return handle instanceof VirtualTimeout || (typeof handle === "number" && this.timers.has(handle));
  }

  clear(handle: unknown): void {
    this.timers.delete(Number(handle));
  }

  refresh(id: number): void {
    const timer = this.timers.get(id);
    if (!timer) return;
    timer.due = this.now + timer.delay;
    if (timer.delay === 0) this.queueDrain();
  }

  /**
   * Moves the clock to `ms`: the timers due by then run in order, each at its own time (Date.now()
   * and performance.now() read it), with the microtasks and events it causes settled between them.
   */
  async advanceTo(ms: number): Promise<void> {
    this.advancing = true;
    try {
      for (let timer = this.due(ms); timer; timer = this.due(ms)) {
        this.now = Math.max(this.now, timer[1].due);
        this.nesting = true;
        this.run(...timer);
        // Its microtasks settle before this tick.
        await new Promise<void>(resolve => this.realSetTimeout(resolve, 0));
        this.nesting = false;
      }
      this.now = Math.max(this.now, ms);
    } finally {
      this.advancing = false;
    }
    if (this.due(this.now)) this.queueDrain();
  }

  /**
   * Waits for `work`, not the view's (an encoder's), with the timers due now held for the next
   * advanceTo: a 0 ms timer the view awaits again and again runs as often however long it takes.
   */
  async hold<T>(work: Promise<T>): Promise<T> {
    this.holding = true;
    try {
      return await work;
    } finally {
      this.holding = false;
      if (this.due(this.now)) this.queueDrain();
    }
  }

  /** The earliest timer due by `limit` (the first set, of those due together). */
  private due(limit: number): [number, Timer] | undefined {
    let found: [number, Timer] | undefined;
    for (const entry of this.timers) {
      if (entry[1].due <= limit && (!found || entry[1].due < found[1].due)) found = entry;
    }
    return found;
  }

  private run(id: number, timer: Timer): void {
    if (timer.interval === undefined) this.timers.delete(id);
    else timer.due += timer.interval;
    try {
      timer.callback(...timer.args);
    } catch (error) {
      if (!this.onError) {
        this.realSetTimeout(() => { throw error; }, 0);
        return;
      }
      this.onError(error);
    }
  }

  /** Timers due now (setTimeout(f, 0)) run soon, between frames as within them. */
  private queueDrain(): void {
    if (this.drainQueued || this.advancing || this.holding) return;
    this.drainQueued = true;
    this.realSetTimeout(() => {
      this.drainQueued = false;
      if (this.advancing || this.holding) return;
      const timer = this.due(this.now);
      if (!timer) return;
      // Its callback alone: @tarve/headless settles the app on 0 ms timers it awaits one after
      // another, which run at this time.
      this.nesting = true;
      this.run(...timer);
      this.nesting = false;
      if (this.due(this.now)) this.queueDrain();
    }, 0);
  }
}

/** Makes `clock` the process's: its timers, Date and performance.now replace the runtime's. */
export function installVirtualClock(startDate: number): VirtualClock {
  const globals = globalThis as Record<string, unknown>;
  const real = {
    setTimeout: globals.setTimeout as (callback: () => void, delay: number) => unknown,
    clearTimeout: globals.clearTimeout as (handle: unknown) => void,
    clearInterval: globals.clearInterval as (handle: unknown) => void,
    Date: globalThis.Date,
    performance: globalThis.performance,
  };
  const clock = new VirtualClock(startDate, (callback, delay) => real.setTimeout.call(globalThis, callback, delay));
  globals.setTimeout = (callback: unknown, delay?: unknown, ...args: unknown[]) => clock.add(callback, delay, args, false);
  globals.setInterval = (callback: unknown, delay?: unknown, ...args: unknown[]) => clock.add(callback, delay, args, true);
  // A timer the runtime set before the clock took over is still the runtime's to clear.
  globals.clearTimeout = (handle: unknown) => (clock.owns(handle) ? clock.clear(handle) : real.clearTimeout.call(globalThis, handle));
  globals.clearInterval = (handle: unknown) => (clock.owns(handle) ? clock.clear(handle) : real.clearInterval.call(globalThis, handle));

  // Whole milliseconds, as Date has.
  const dateNow = () => Math.floor(clock.startDate + clock.now);
  globals.Date = new Proxy(real.Date, {
    construct: (target, args, newTarget) => Reflect.construct(target, args.length ? args : [dateNow()], newTarget),
    apply: () => new real.Date(dateNow()).toString(),
    get: (target, key, receiver) => (key === "now" ? dateNow : Reflect.get(target, key, receiver)),
  });

  // A stand-in, not the runtime's object: its own `now` cannot be replaced on every runtime.
  const performanceNow = () => clock.now;
  const performance = new Proxy(Object.create(null) as object, {
    get(_, key) {
      if (key === "now") return performanceNow;
      if (key === "timeOrigin") return clock.startDate;
      const value: unknown = Reflect.get(real.performance, key);
      return typeof value === "function" ? value.bind(real.performance) : value;
    },
    has: (_, key) => key in real.performance,
  });
  Object.defineProperty(globalThis, "performance", { value: performance, writable: true, configurable: true, enumerable: true });
  return clock;
}
