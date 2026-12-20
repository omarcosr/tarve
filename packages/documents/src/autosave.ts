/** Timers autosave runs on: the system's by default, a controlled one in tests. */
export interface Clock {
  now(): number;
  setTimeout(callback: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

export const systemClock: Clock = {
  now: () => Date.now(),
  setTimeout: (callback, ms) => setTimeout(callback, ms),
  clearTimeout: handle => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/**
 * Debounced saves: a change waits `delay` ms for the next one, and a run of changes waits at
 * most `maxDelay` ms from its first. A timer exists only while a change waits.
 */
export class AutosaveTimers<K> {
  #pending = new Map<K, { timer: unknown; since: number }>();

  constructor(
    private readonly clock: Clock,
    readonly delay: number,
    readonly maxDelay: number,
    private readonly run: (key: K) => void,
  ) {}

  changed(key: K): void {
    const now = this.clock.now();
    const pending = this.#pending.get(key);
    if (pending) this.clock.clearTimeout(pending.timer);
    const since = pending?.since ?? now;
    const wait = Math.max(0, Math.min(this.delay, since + this.maxDelay - now));
    this.#pending.set(key, { since, timer: this.clock.setTimeout(() => this.#fire(key), wait) });
  }

  cancel(key: K): void {
    const pending = this.#pending.get(key);
    if (!pending) return;
    this.clock.clearTimeout(pending.timer);
    this.#pending.delete(key);
  }

  pending(key: K): boolean {
    return this.#pending.has(key);
  }

  dispose(): void {
    for (const key of [...this.#pending.keys()]) this.cancel(key);
  }

  #fire(key: K): void {
    this.#pending.delete(key);
    this.run(key);
  }
}
