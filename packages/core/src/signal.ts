/**
 * Signals: values a view binds to a node's text or style without rendering again. Setting
 * `value` updates only the native nodes that show it, in one small command, the way BUI binds
 * an attribute to a signal or the DOM sets `element.style` (`<Text>{count}</Text>`,
 * `style={{ background: color }}`). Reading `value` inside a component makes no subscription:
 * pass the signal itself as the child or style value.
 *
 * `computed` and `effect` read signals and track what they read: a computed is a signal of its
 * own (bindable like one), an effect runs again when what it read changes.
 */
const SIGNAL = Symbol.for("tarve.signal");

type Listener = (signal: Signal<unknown>) => void;

let batchDepth = 0;
/** Signals a batch changed, each once (`queued`), in the order they first changed. */
let pending: Signal<unknown>[] = [];
/** The computed or effect running, which records each signal it reads. */
let tracking: Computation | undefined;
/** Bumped by every change: a computed read again after none needs no check of its sources. */
let changes = 0;

export class Signal<T> {
  /** On the prototype, not each signal: `mark` takes no more memory than it did. */
  declare readonly [SIGNAL]: true;
  #value: T;
  /** Most signals have one subscriber (the node they are bound to): no Set for them. */
  #listener: Listener | undefined;
  #listeners: Set<Listener> | undefined;
  /** In `pending` (changed during the running batch). */
  #queued = false;
  /** The stamp of the run (or source diff) that marked it last (`Computation.read`): private, so a frozen signal still takes it. */
  #mark: object | undefined = undefined;

  constructor(value: T) {
    this.#value = value;
  }

  /** @internal */
  static markOf(source: Signal<unknown>): object | undefined {
    return source.#mark;
  }

  /** @internal */
  static setMark(source: Signal<unknown>, stamp: object | undefined): void {
    source.#mark = stamp;
  }

  /** The value; read by a running `computed` or `effect`, a dependency of it. */
  get value(): T {
    return this.#value;
  }

  set value(next: T) {
    if (Object.is(next, this.#value)) return;
    this.#value = next;
    if (batchDepth > 0) {
      if (!this.#queued) {
        this.#queued = true;
        pending.push(this as Signal<unknown>);
      }
    } else this.notify();
  }

  /**
   * `value` once a computed or effect exists (`track`): reads tell the running one, changes are
   * counted and run the effects they queue. Until then signals cost what they did without them.
   */
  static readonly #trackedValue: PropertyDescriptor = {
    configurable: true,
    get(this: Signal<unknown>): unknown {
      if (tracking !== undefined) tracking.read(this, this.#value);
      return this.#value;
    },
    set(this: Signal<unknown>, next: unknown): void {
      if (Object.is(next, this.#value)) return;
      this.#value = next;
      changes++;
      if (batchDepth > 0) {
        if (!this.#queued) {
          this.#queued = true;
          pending.push(this);
        }
      } else {
        try {
          this.notify();
        } catch (error) {
          // As after a batch, the effects the listeners queued run first. Not `finally`: on V8 and
          // QuickJS that costs every write.
          if (effectQueue.length !== 0) flushEffects();
          throw error;
        }
        if (effectQueue.length !== 0) flushEffects();
      }
    },
  };

  /** @internal The first computed or effect is made: every signal's `value` tracks from now on. */
  static track(): void {
    Object.defineProperty(Signal.prototype, "value", Signal.#trackedValue);
  }

  /** The value, read without making it a dependency of the running `computed` or `effect`. */
  peek(): T {
    return this.#value;
  }

  /** @internal What a computation compares with what it read: the value (a computed's brought up to date, or its failure). */
  state(): unknown {
    return this.#value;
  }

  /** @internal A computed or effect depends on it: `listener` hears each change. */
  observe(listener: Listener): void {
    this.subscribe(listener);
  }

  /** @internal */
  unobserve(listener: Listener): void {
    this.unsubscribe(listener);
  }

  /** Calls `listener` after each change; returns the unsubscribe. */
  subscribe(listener: (signal: Signal<T>) => void): () => void {
    const added = listener as Listener;
    if (this.#listeners) this.#listeners.add(added);
    else if (this.#listener && this.#listener !== added) this.#listeners = new Set([this.#listener, added]);
    else this.#listener = added;
    return () => this.unsubscribe(listener);
  }

  /** Stops calling `listener` (what `subscribe`'s returned function does, without a closure per subscription). */
  unsubscribe(listener: (signal: Signal<T>) => void): void {
    if (this.#listeners) this.#listeners.delete(listener as Listener);
    else if (this.#listener === listener) this.#listener = undefined;
  }

  /** @internal Calls every listener, even past one that throws, then throws the first error. */
  notify(): void {
    this.#queued = false;
    if (this.#listeners) {
      let failed = false;
      let first: unknown;
      for (const listener of this.#listeners) {
        try {
          listener(this as Signal<unknown>);
        } catch (error) {
          if (!failed) { failed = true; first = error; }
        }
      }
      if (failed) throw first;
    } else this.#listener?.(this as Signal<unknown>);
  }

  /** @internal Notifies `changed` in order, each even past one that throws, then throws the first error. */
  static notifyAll(changed: Signal<unknown>[]): void {
    let index = 0;
    try {
      for (; index < changed.length; index++) changed[index]!.notify();
    } catch (error) {
      for (index++; index < changed.length; index++) {
        try {
          changed[index]!.notify();
        } catch {}
      }
      throw error;
    }
  }

  toString(): string {
    return String(this.#value);
  }
}
Object.defineProperty(Signal.prototype, SIGNAL, { value: true });

export function signal<T>(value: T): Signal<T> {
  return new Signal(value);
}

export function isSignal(value: unknown): value is Signal<unknown> {
  return typeof value === "object" && value !== null && (value as Record<symbol, unknown>)[SIGNAL] === true;
}

/** Runs `fn`, then notifies each signal it changed once; effects run again after that. */
export function batch<T>(fn: () => T): T {
  batchDepth++;
  try {
    return fn();
  } finally {
    if (--batchDepth === 0) {
      const changed = pending;
      pending = [];
      try {
        Signal.notifyAll(changed);
      } finally {
        if (effectQueue.length !== 0) flushEffects();
      }
    }
  }
}

/** A value that may be bound to a signal. */
export type Bindable<T> = T | Signal<T>;

/**
 * @internal What owns effects and cleanups: a component instance (lifecycle.ts), an effect, or an
 * app's root. Its cleanups run last first when it is disposed.
 */
export class Owner {
  parent: Owner | undefined;
  cleanups: (() => void)[] | undefined;

  constructor(parent: Owner | undefined) {
    this.parent = parent;
  }

  addCleanup(cleanup: () => void): void {
    (this.cleanups ??= []).push(cleanup);
  }

  /** An error of this owner or of one below it: true when it handled it, false to pass it up. */
  catch(_error: unknown): boolean {
    return false;
  }

  /** Runs the cleanups last first; one that throws goes to `failed` and the rest still run. */
  runCleanups(failed: (error: unknown) => void): void {
    const cleanups = this.cleanups;
    if (cleanups === undefined) return;
    this.cleanups = undefined;
    for (let index = cleanups.length - 1; index >= 0; index--) {
      try {
        cleanups[index]!();
      } catch (error) {
        failed(error);
      }
    }
  }
}

/** The owner effects, computeds' cleanups and `onCleanup` register with now. */
let currentOwner: Owner | undefined;

/** @internal */
export function getOwner(): Owner | undefined {
  return currentOwner;
}

/** @internal Runs `fn` with `owner` current and nothing tracking its reads. */
export function runWithOwner<T>(owner: Owner | undefined, fn: () => T): T {
  const outerOwner = currentOwner, outerTracking = tracking;
  currentOwner = owner;
  tracking = undefined;
  try {
    return fn();
  } finally {
    currentOwner = outerOwner;
    tracking = outerTracking;
  }
}

/** @internal Passes `error` to the nearest owner from `owner` up that handles it; throws it when none does. */
export function handleError(owner: Owner | undefined, error: unknown): void {
  for (let at = owner; at !== undefined; at = at.parent) if (at.catch(error)) return;
  throw error;
}

/** Reads signals inside `fn` without making them dependencies of the running computed or effect. */
export function untrack<T>(fn: () => T): T {
  const outer = tracking;
  tracking = undefined;
  try {
    return fn();
  } finally {
    tracking = outer;
  }
}

/**
 * Registers `cleanup` with the running effect (it runs before the effect runs again and when it
 * is disposed) or the component setting up (it runs when the component is removed).
 */
export function onCleanup(cleanup: () => void): void {
  if (currentOwner === undefined) throw new Error("onCleanup must be called while an effect runs or a component sets up");
  currentOwner.addCleanup(cleanup);
}

/** Signals turned tracking (`Signal.track`): a computed or effect was made. */
let tracked = false;
/** Up to this many sources a run's are told apart by searching them; past it, by marking them. */
const FEW_SOURCES = 16;
/** Runs, and source diffs, in progress that mark signals: one inside another overwrites its marks. */
let marking = 0;
/**
 * Signals whose mark was overwritten inside another run or diff that marks, each followed by the
 * mark it had: put back, last first, when the run that overwrote them ends.
 */
const overwritten: unknown[] = [];

/** Marks `source` with `stamp`, keeping the mark it had while more than `own` runs and diffs mark. */
function mark(source: Signal<unknown>, stamp: object, own: number): void {
  if (marking > own) overwritten.push(source, Signal.markOf(source));
  Signal.setMark(source, stamp);
}

/** Puts back the marks overwritten since `from`, last first. */
function restoreMarks(from: number): void {
  for (let index = overwritten.length - 2; index >= from; index -= 2) Signal.setMark(overwritten[index] as Signal<unknown>, overwritten[index + 1] as object | undefined);
  overwritten.length = from;
}

/**
 * The signals a computed or effect read last time, with the values it read, in order: it is
 * stale only when one of them now holds another value (a computed source is brought up to
 * date first), so a change that comes back, or a computed that recomputes to the same value,
 * runs nothing downstream. It owns what its run makes (effects, `onCleanup`), cleaned up
 * before it runs again.
 */
abstract class Computation extends Owner {
  sources: Signal<unknown>[] = [];
  values: unknown[] = [];
  /** What the run in progress reads (`read`), swapped in for `sources` when it ends. */
  next: Signal<unknown>[] | undefined;
  nextValues: unknown[] | undefined;
  /** What marks each signal `next` holds once it holds more than a few. */
  stamp: object | undefined;
  /** The sources hear about this computation (it is observed): it updates its subscriptions. */
  subscribed = false;
  /** Called by a source that changed or may have. */
  readonly changed: Listener = () => this.stale();

  constructor(parent: Owner | undefined) {
    super(parent);
    if (!tracked) {
      tracked = true;
      Signal.track();
    }
  }

  abstract stale(): void;

  read(source: Signal<unknown>, value: unknown): void {
    const next = this.next!;
    const stamp = this.stamp;
    // A source read twice keeps its first value: what the run saw first decides.
    if (stamp !== undefined) {
      if (Signal.markOf(source) === stamp) return;
      mark(source, stamp, 1);
    } else if (next.indexOf(source) >= 0) return;
    else if (next.length === FEW_SOURCES) {
      const stamp = this.stamp = {};
      marking++;
      for (const read of next) mark(read, stamp, 1);
      mark(source, stamp, 1);
    }
    next.push(source);
    this.nextValues!.push(value);
  }

  /** Whether a source now holds another value than the one read. */
  sourcesChanged(): boolean {
    const sources = this.sources, values = this.values;
    for (let index = 0; index < sources.length; index++) if (!Object.is(sources[index]!.state(), values[index])) return true;
    return false;
  }

  /** Runs `fn` recording what it reads, then subscribes to the new sources and drops the old. */
  track<R>(fn: () => R, owner: Owner | undefined): R {
    const outerTracking = tracking, outerOwner = currentOwner;
    const restore = overwritten.length;
    this.next = [];
    this.nextValues = [];
    tracking = this;
    currentOwner = owner;
    try {
      return fn();
    } finally {
      tracking = outerTracking;
      currentOwner = outerOwner;
      const previous = this.sources;
      const next = this.next!;
      const stamp = this.stamp;
      this.sources = next;
      this.values = this.nextValues!;
      this.next = this.nextValues = this.stamp = undefined;
      if (stamp !== undefined) marking--;
      try {
        if (this.subscribed) this.resubscribe(previous, next, stamp);
      } finally {
        // The runs this one ran inside find the marks they made.
        if (overwritten.length > restore) restoreMarks(restore);
      }
    }
  }

  /** Observes the sources `next` holds that `previous` did not, and drops the others; `stamp` marks `next`, if any. */
  resubscribe(previous: Signal<unknown>[], next: Signal<unknown>[], stamp: object | undefined): void {
    if (stamp === undefined && previous.length <= FEW_SOURCES) {
      for (const source of previous) if (next.indexOf(source) < 0) source.unobserve(this.changed);
      for (const source of next) if (previous.indexOf(source) < 0) source.observe(this.changed);
      return;
    }
    marking++;
    try {
      let kept = stamp;
      if (kept === undefined) {
        kept = {};
        for (const source of next) mark(source, kept, 1);
      }
      for (const source of previous) if (Signal.markOf(source) !== kept) source.unobserve(this.changed);
      const had = {};
      for (const source of previous) mark(source, had, 1);
      for (const source of next) if (Signal.markOf(source) !== had) source.observe(this.changed);
    } finally {
      marking--;
    }
  }

  subscribe(): void {
    if (this.subscribed) return;
    this.subscribed = true;
    for (const source of this.sources) source.observe(this.changed);
  }

  unsubscribe(): void {
    if (!this.subscribed) return;
    this.subscribed = false;
    for (const source of this.sources) source.unobserve(this.changed);
  }
}

const NEVER = Symbol("never computed");

class ComputedNode<T> extends Computation {
  value: T | typeof NEVER = NEVER;
  /** What the last computation threw: the same object until it computes again, so readers see no change. */
  failure: { error: unknown } | undefined;
  /** `changes` when the value was last known current. */
  checked = -1;
  running = false;
  /** Its observers were told it may have changed, and none read it since. */
  told = false;
  /** Its cleanups run when the owner it was made under is disposed too. */
  adopted = false;
  observers: Set<Listener> | undefined;

  constructor(readonly signal: Computed<T>, readonly compute: () => T, parent: Owner | undefined) {
    super(parent);
  }

  stale(): void {
    if (this.told) return;
    this.told = true;
    if (this.observers) for (const observer of this.observers) observer(this.signal as Signal<unknown>);
  }

  override addCleanup(cleanup: () => void): void {
    if (!this.adopted && this.parent !== undefined) {
      this.adopted = true;
      this.parent.addCleanup(() => cleanUp(this));
    }
    super.addCleanup(cleanup);
  }

  refresh(): void {
    if (this.running) throw new Error("A computed read itself while computing");
    this.told = false;
    if (this.checked === changes && this.value !== NEVER) return;
    if (this.value !== NEVER && !this.sourcesChanged()) {
      this.checked = changes;
      return;
    }
    this.checked = changes;
    this.running = true;
    try {
      // What the last computation made (effects, `onCleanup`) ends before the next.
      cleanUp(this);
      const value = this.track(this.compute, this);
      this.value = value;
      this.failure = undefined;
    } catch (error) {
      // Read again it throws again until a source changes.
      this.value = undefined as T;
      this.failure = { error };
    } finally {
      this.running = false;
    }
  }

  observe(listener: Listener): void {
    const observers = this.observers ??= new Set();
    const first = observers.size === 0;
    observers.add(listener);
    if (!first) return;
    this.refresh();
    this.subscribe();
  }

  unobserve(listener: Listener): void {
    const observers = this.observers;
    if (!observers?.delete(listener) || observers.size > 0) return;
    this.unsubscribe();
  }
}

/**
 * A value derived from signals: computed on first read and cached until a signal it read holds
 * another value; the dependencies are what the last computation read. It is a signal of its own:
 * bind it to a node (`<Text>{total}</Text>`), read it in an effect or another computed.
 */
export class Computed<T> extends Signal<T> {
  readonly #node: ComputedNode<T>;
  /** `subscribe`'s listeners: told only when the value has changed. */
  #listeners: Set<(signal: Signal<T>) => void> | undefined;
  #watcher: (() => void) | undefined;

  constructor(compute: () => T) {
    super(undefined as T);
    this.#node = new ComputedNode(this, compute, currentOwner);
  }

  override get value(): T {
    const node = this.#node;
    node.refresh();
    if (tracking !== undefined) tracking.read(this as Signal<unknown>, node.failure ?? node.value);
    if (node.failure !== undefined) throw node.failure.error;
    return node.value as T;
  }

  override set value(_next: T) {
    throw new TypeError("A computed value is read-only");
  }

  /** The value, brought up to date, without making it a dependency of the running computation. */
  override peek(): T {
    const node = this.#node;
    node.refresh();
    if (node.failure !== undefined) throw node.failure.error;
    return node.value as T;
  }

  /** @internal */
  override state(): unknown {
    const node = this.#node;
    node.refresh();
    return node.failure ?? node.value;
  }

  /** Calls `listener` after each change of the value. */
  override subscribe(listener: (signal: Signal<T>) => void): () => void {
    (this.#listeners ??= new Set()).add(listener);
    if (this.#watcher === undefined) {
      let last: unknown = NEVER;
      // Owned by nothing: it lives while something listens, wherever `subscribe` was called.
      this.#watcher = createEffect(() => {
        let now: unknown;
        try {
          now = this.value;
        } catch (error) {
          now = error;
        }
        const seen = last;
        last = now;
        if (seen !== NEVER && !Object.is(seen, now)) untrack(() => this.notify());
      }, undefined);
    }
    return () => this.unsubscribe(listener);
  }

  override unsubscribe(listener: (signal: Signal<T>) => void): void {
    const listeners = this.#listeners;
    if (!listeners?.delete(listener) || listeners.size > 0) return;
    this.#watcher?.();
    this.#watcher = undefined;
  }

  /** @internal */
  override notify(): void {
    if (this.#listeners) for (const listener of this.#listeners) listener(this);
  }

  /** @internal */
  override observe(listener: Listener): void {
    this.#node.observe(listener);
  }

  /** @internal */
  override unobserve(listener: Listener): void {
    this.#node.unobserve(listener);
  }

  override toString(): string {
    return String(this.peek());
  }
}

/** A value derived from signals, recomputed lazily once one it read changes (see {@link Computed}). */
export function computed<T>(compute: () => T): Computed<T> {
  return new Computed(compute);
}

/** Owns what its run registers: its returned cleanup, `onCleanup` calls and nested effects. */
class EffectNode extends Computation {
  ran = false;
  queued = false;
  disposed = false;
  running = false;

  constructor(readonly fn: () => void | (() => void), parent: Owner | undefined) {
    super(parent);
  }

  stale(): void {
    if (this.queued || this.disposed) return;
    this.queued = true;
    effectQueue.push(this);
  }

  /**
   * Runs it when a source changed, and again right after a run that changed what it read (its
   * own writes, or what it called wrote), the first run as every later one.
   */
  execute(): void {
    if (this.disposed || this.running || (this.ran && !this.sourcesChanged())) return;
    for (let run = 1; ; run++) {
      cleanUp(this);
      this.ran = true;
      this.running = true;
      let result: void | (() => void);
      try {
        result = this.track(this.fn, this);
      } catch (error) {
        this.running = false;
        if (this.disposed) cleanUp(this);
        throw error;
      }
      this.running = false;
      if (typeof result === "function") this.addCleanup(result);
      // Disposed while it ran: what the run registered after that ends now.
      if (this.disposed) {
        cleanUp(this);
        return;
      }
      this.subscribe();
      if (!this.sourcesChanged()) return;
      if (run === EFFECT_ROUNDS) {
        // Disposed, its own last write (which queued it again) runs nothing more.
        this.dispose();
        throw new Error(`An effect kept changing the signals it reads for ${EFFECT_ROUNDS} runs`);
      }
    }
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.unsubscribe();
    cleanUp(this);
  }
}

/** Runs `owner`'s cleanups; one that throws goes to the owners above, and to the caller once all ran when none handles it. */
function cleanUp(owner: Owner): void {
  let unhandled: unknown;
  let failed = false;
  owner.runCleanups(error => {
    try {
      handleError(owner.parent, error);
    } catch (passed) {
      if (!failed) { failed = true; unhandled = passed; }
    }
  });
  if (failed) throw unhandled;
}

/** Effects whose sources changed, run when the change (or the batch) ends. */
let effectQueue: EffectNode[] = [];
let flushing = false;
/**
 * Rounds of effects one change may cause (effects whose writes queue more effects): more means
 * effects that keep changing what they read, which would otherwise never end.
 */
const EFFECT_ROUNDS = 100;

function flushEffects(): void {
  if (flushing) return;
  flushing = true;
  let unhandled: unknown;
  let failed = false;
  try {
    for (let round = 0; effectQueue.length !== 0; round++) {
      const queue = effectQueue;
      effectQueue = [];
      if (round === EFFECT_ROUNDS) {
        for (const node of queue) node.queued = false;
        throw new Error(`Effects kept changing the signals they read for ${EFFECT_ROUNDS} rounds`);
      }
      for (const node of queue) {
        node.queued = false;
        try {
          node.execute();
        } catch (error) {
          try {
            handleError(node.parent, error);
          } catch (passed) {
            if (!failed) { failed = true; unhandled = passed; }
          }
        }
      }
    }
  } finally {
    flushing = false;
  }
  if (failed) throw unhandled;
}

/**
 * Runs `fn` now and again each time a signal it read holds another value (once per change or
 * batch, after computeds settle: it never sees a half-applied change). What it reads this run is
 * what it depends on next; a run that changes a signal it read (it writes it) runs it again right
 * after, until what it read holds still, at most 100 runs (as Preact and Solid), then it is
 * disposed and fails like a run that throws. A function it returns, and `onCleanup` inside it,
 * run before the next run and on dispose. Created while a component sets up, inside another
 * effect or while a computed computes, it is disposed with that (the computed's next
 * computation); the returned function disposes it sooner.
 *
 * An error thrown by a later run goes to the nearest `ErrorBoundary` around its component, else
 * to the app's `onError`; one thrown by the first run is thrown here (to the component's render).
 */
export function effect(fn: () => void | (() => void)): () => void {
  return createEffect(fn, currentOwner);
}

function createEffect(fn: () => void | (() => void), owner: Owner | undefined): () => void {
  const node = new EffectNode(fn, owner);
  const dispose = () => node.dispose();
  try {
    node.execute();
  } catch (error) {
    dispose();
    throw error;
  }
  owner?.addCleanup(dispose);
  return dispose;
}
