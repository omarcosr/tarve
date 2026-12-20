// The test videos import this first, before the plugin gives their render process the video's
// clock: the wall clock, to give frames real work.
const wallClock = globalThis.performance;

/** Keeps the thread busy for `ms` of wall time. */
export function busy(ms: number): void {
  const until = wallClock.now() + ms;
  while (wallClock.now() < until);
}
