/**
 * Ctrl+C and SIGTERM quit the running apps as `app.close()` does instead of killing the process;
 * on Windows the console's Ctrl+C, Ctrl+Break and close do (libuv's SIGINT, SIGBREAK and SIGHUP:
 * Windows never delivers SIGTERM). Once every app closed and ran its cleanup, the process exits
 * with 128 + the signal's number, as Node.js does after a fatal signal; a second signal exits at once.
 * An app that listens to the signal itself decides when the process exits, as in Node.js.
 */
interface SignalProcess {
  platform?: string;
  on?(event: string, listener: () => void): unknown;
  off?(event: string, listener: () => void): unknown;
  listenerCount?(event: string): number;
  exit?(code: number): never;
}

const SIGNAL_NUMBERS: Record<string, number> = { SIGHUP: 1, SIGINT: 2, SIGTERM: 15, SIGBREAK: 21 };

/**
 * A stop sent to the whole process group and also passed on by a process in it (npm, `tarve run`)
 * arrives more than once, the copies within milliseconds; a person cannot press Ctrl+C twice within
 * 100 ms (finger tapping peaks near 7 a second). A signal this soon after the first is a copy of it.
 */
export const SIGNAL_COPY_MS = 100;

/** The running apps, each with what settles once it closed and its cleanup ran. */
const running = new Map<{ close(): void }, Promise<void>>();
let listeners: [string, () => void][] | undefined;
let stoppedAt: number | undefined;

function stop(events: SignalProcess, signal: string): void {
  const code = 128 + SIGNAL_NUMBERS[signal]!;
  const exits = events.listenerCount!(signal) === 1;
  if (stoppedAt !== undefined) {
    if (exits && performance.now() - stoppedAt >= SIGNAL_COPY_MS) events.exit!(code);
    return;
  }
  stoppedAt = performance.now();
  const finished = [...running.values()];
  for (const app of running.keys()) {
    try { app.close(); } catch { /* close() reported it */ }
  }
  if (exits) void Promise.all(finished).then(() => events.exit!(code));
}

/** Whether a stop signal closed the apps: then the process exits as this module says, not when they closed. */
export function stoppedBySignal(): boolean {
  return stoppedAt !== undefined;
}

/** Quits `app` on a stop signal; `finished` settles once it closed and its cleanup ran. */
export function quitOnSignal(app: { close(): void }, finished: Promise<void>): void {
  const events = (globalThis as { process?: SignalProcess }).process;
  if (typeof events?.on !== "function" || typeof events.off !== "function" || typeof events.listenerCount !== "function" || typeof events.exit !== "function") return;
  if (!listeners) {
    const names = events.platform === "win32" ? ["SIGINT", "SIGBREAK", "SIGHUP"] : ["SIGINT", "SIGTERM"];
    listeners = names.map(name => [name, () => stop(events, name)]);
    for (const [name, listener] of listeners) events.on(name, listener);
  }
  running.set(app, finished);
  void finished.then(() => {
    running.delete(app);
    // With no app left, the signals end the process the default way again.
    if (running.size || stoppedAt !== undefined || !listeners) return;
    for (const [name, listener] of listeners) events.off!(name, listener);
    listeners = undefined;
  });
}
