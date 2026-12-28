// A clock the event check moves on by hand, as the Rust runtime's `testing::Headless::advance`
// moves its own: while it is installed, `setTimeout` and `setInterval` (and their clear functions)
// schedule on it, and `advance(ms)` runs the timers due by then in time order, each at its time.
// Only the timer functions: `Date.now` and `performance.now` keep the real time.

interface Timer { id: number; at: number; every?: number; run: () => void }

/** What `setTimeout` gives back: a Node/Bun timer's methods, its id as a number. */
class Handle {
  constructor(readonly id: number, private readonly clock: VirtualClock) {}
  ref() { return this; }
  unref() { return this; }
  hasRef() { return true; }
  refresh() { this.clock.refresh(this.id); return this; }
  [Symbol.toPrimitive]() { return this.id; }
}

const NAMES = ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] as const;

export class VirtualClock {
  private now = 0;
  private next = 1;
  private readonly timers = new Map<number, Timer & { delay: number }>();
  private saved: Record<string, unknown> | undefined;

  /** Makes the global timer functions this clock's, until `uninstall`. */
  install(): void {
    if (this.saved) return;
    const globals = globalThis as unknown as Record<string, unknown>;
    this.saved = Object.fromEntries(NAMES.map(name => [name, globals[name]]));
    const schedule = (every: boolean) => (run: unknown, ms?: number, ...args: unknown[]) => {
      const id = this.next++, delay = Math.max(0, Number(ms) || 0);
      const call = typeof run === "function" ? () => (run as (...a: unknown[]) => void)(...args) : () => {};
      this.timers.set(id, { id, at: this.now + delay, delay, ...every ? { every: delay } : {}, run: call });
      return new Handle(id, this);
    };
    const clear = (handle: unknown) => { this.timers.delete(handle instanceof Handle ? handle.id : Number(handle)); };
    globals.setTimeout = schedule(false);
    globals.setInterval = schedule(true);
    globals.clearTimeout = clear;
    globals.clearInterval = clear;
  }

  uninstall(): void {
    if (!this.saved) return;
    Object.assign(globalThis, this.saved);
    this.saved = undefined;
  }

  refresh(id: number): void {
    const timer = this.timers.get(id);
    if (timer) timer.at = this.now + timer.delay;
  }

  /** Moves the clock on by `ms`, running each timer due by then at its time (an interval each time it is due). */
  advance(ms: number): void {
    const end = this.now + ms;
    for (;;) {
      let due: Timer | undefined;
      for (const timer of this.timers.values()) if (timer.at <= end && (!due || timer.at < due.at || (timer.at === due.at && timer.id < due.id))) due = timer;
      if (!due) break;
      this.now = due.at;
      if (due.every === undefined) this.timers.delete(due.id);
      else due.at += Math.max(1, due.every);
      due.run();
    }
    this.now = end;
  }
}
