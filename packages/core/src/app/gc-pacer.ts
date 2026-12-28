/**
 * Garbage collection paced to a sustained signal animation. Each frame of thousands of
 * bound nodes leaves strings and lists behind; between the engine's own collections they
 * pile up in its allocator (Bun's grew to ~60 MB animating 6000 nodes, ~25 MB when still).
 * A full collection once a second while that lasts keeps it near the still size, for a
 * pause of a few milliseconds on the app's thread (native keeps drawing meanwhile).
 */
import { runtimeHost } from "../host";

const gc: ((sync: boolean) => void) | undefined = runtimeHost().pacedGc;
/** Values set since the last collection, and when it ran. */
let pending = 0;
let lastCollect = 0;
let scheduled = false;
const INTERVAL_MS = 1000;
/** Fewer values than this a second (a clock, a few counters) leave too little to matter. */
const MIN_VALUES = 20_000;

/** Notes `values` set by one flush; collects when a second's worth of them is pending. */
export function noteFlushedValues(values: number): void {
  if (!gc) return;
  pending += values;
  if (scheduled || pending < MIN_VALUES) return;
  const now = performance.now();
  if (now - lastCollect < INTERVAL_MS) return;
  scheduled = true;
  // After the flush that triggered it has been sent, outside its microtask.
  setTimeout(() => {
    scheduled = false;
    lastCollect = performance.now();
    pending = 0;
    gc(true);
  }, 0);
}

/**
 * The user started the app with Bun's idle GC timer off (`BUN_GC_TIMER_DISABLE`, read by Bun at
 * startup). That timer was what gave back the garbage of a burst of updates once allocation
 * stopped; here a collection follows updates instead (`noteUpdate`). Tarve does not set it itself:
 * Bun.spawn and Workers take Bun's startup environment whatever the app deletes, so the app's own
 * child processes would run without it.
 * The values that leave the timer on are Bun's (measured on 1.4.0 and 1.5.0); any other turns it off.
 */
const timerDisable = gc !== undefined && typeof process !== "undefined" ? process.env?.BUN_GC_TIMER_DISABLE : undefined;
const idleTimerOff = timerDisable !== undefined && !/^(0|false|no|off)?$/i.test(timerDisable);
/** At most this long after an update, a collection: Bun's own timer's period while busy. */
const ACTIVE_COLLECT_MS = 1000;
let activeTimer: ReturnType<typeof setTimeout> | undefined;

/** An update was rendered: with Bun's idle timer off, a collection follows within a second (one a second while updates go on). */
export function noteUpdate(): void {
  if (!idleTimerOff || activeTimer !== undefined) return;
  activeTimer = setTimeout(() => {
    activeTimer = undefined;
    lastCollect = performance.now();
    pending = 0;
    gc!(false);
  }, ACTIVE_COLLECT_MS);
  // A pending collection never keeps the process alive.
  (activeTimer as { unref?: () => void }).unref?.();
}

let backgroundScheduled = false;
/**
 * Nothing of the app can be seen any more (`background`): a full collection takes the
 * engine's heap down from its last peak, then `release` asks native to free those pages.
 * Several `background` events before it runs share one collection.
 */
export function collectInBackground(release: () => void): void {
  if (backgroundScheduled) return;
  const collect = runtimeHost().fullGc();
  if (!collect) return;
  backgroundScheduled = true;
  // After the events delivered with this one, outside their dispatch.
  setTimeout(() => {
    backgroundScheduled = false;
    lastCollect = performance.now();
    pending = 0;
    try { collect(); } catch {}
    release();
  }, 0);
}
