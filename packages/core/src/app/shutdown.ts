/**
 * Ctrl+C and SIGTERM ask the running apps to quit as `app.quit()` does (reason "signal") instead
 * of killing the process; on Windows the console's Ctrl+C, Ctrl+Break and close do (libuv's
 * SIGINT, SIGBREAK and SIGHUP: Windows never delivers SIGTERM). Once every app closed and ran its
 * cleanup, the process exits with 128 + the signal's number, as Node.js does after a fatal signal.
 * An app's `onQuitRequest` can keep it running; a second signal exits at once either way. An app
 * that listens to the signal itself decides when the process exits, as in Node.js.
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

/** Each running app's quit request (false: its handlers keep it), with what settles once it closed and its cleanup ran. */
const running = new Map<() => boolean, Promise<void>>();
let listeners: [string, () => void][] | undefined;
let stoppedAt: number | undefined;
/** The first stop quit every app: the process exits as this module says. */
let quitBySignal = false;
/** What the process exits with once nothing runs: the stop quit every app, and nothing else listens to it. */
let exitCode: number | undefined;

function asked(quit: () => boolean): boolean {
  try {
    return quit();
  } catch {
    // The app reported it.
    return false;
  }
}

function stop(events: SignalProcess, signal: string): void {
  const code = 128 + SIGNAL_NUMBERS[signal]!;
  const exits = events.listenerCount!(signal) === 1;
  if (stoppedAt !== undefined) {
    if (exits && performance.now() - stoppedAt >= SIGNAL_COPY_MS) events.exit!(code);
    return;
  }
  stoppedAt = performance.now();
  let kept = false;
  for (const quit of [...running.keys()]) if (!asked(quit)) kept = true;
  quitBySignal = !kept;
  if (exits && quitBySignal) {
    exitCode = code;
    if (!running.size) events.exit!(code);
  }
  runningApps().held = quitBySignal && !exits;
}

/**
 * How many apps run, whether any ever started, whether a stop that quit them left the exit to the
 * app's own listener, and what runs once neither holds the process (`whenAppsFinished`): one for
 * the process, as every copy of this module shares it (the npm package's main-thread-boot.js
 * bundles one beside index.js's).
 */
interface RunningApps { count: number; started: boolean; held: boolean; finished?: () => void }
const RUNNING_APPS = Symbol.for("tarve.runningApps");
function runningApps(): RunningApps {
  return ((globalThis as Record<symbol, RunningApps | undefined>)[RUNNING_APPS] ??= { count: 0, started: false, held: false });
}

/**
 * Runs `listener` each time the apps stop holding the process (`appsDone`): every app started
 * closed and ran its cleanup. For a txiki.js Worker on macOS (src/main-thread.ts), which lives
 * until closed.
 */
export function whenAppsFinished(listener: () => void): void {
  runningApps().finished = listener;
}

/**
 * Whether no app holds the process: none runs, and no stop that quit them left the exit to the
 * app's own listener (which then decides when the process exits).
 */
export function appsDone(): boolean {
  const apps = runningApps();
  return apps.count === 0 && !apps.held;
}

/** Whether an app started in this process, running still or not. */
export function anyAppStarted(): boolean {
  return runningApps().started;
}

/** Whether a stop signal quit the apps: then the process exits as this module says, not when they closed. */
export function stoppedBySignal(): boolean {
  return quitBySignal;
}

/**
 * Asks `quit` on a stop signal; `finished` settles once the app closed and its cleanup ran. After a
 * stop quit every app, `quit` is asked at once, and the process exits once `finished` settled too.
 */
export function quitOnSignal(quit: () => boolean, finished: Promise<void>): void {
  const events = (globalThis as { process?: SignalProcess }).process;
  if (typeof events?.on !== "function" || typeof events.off !== "function" || typeof events.listenerCount !== "function" || typeof events.exit !== "function") return;
  if (!listeners) {
    const names = events.platform === "win32" ? ["SIGINT", "SIGBREAK", "SIGHUP"] : ["SIGINT", "SIGTERM"];
    listeners = names.map(name => [name, () => stop(events, name)]);
    for (const [name, listener] of listeners) events.on(name, listener);
  }
  running.set(quit, finished);
  runningApps().count++;
  runningApps().started = true;
  if (quitBySignal) asked(quit);
  void finished.then(() => {
    running.delete(quit);
    runningApps().count--;
    if (exitCode !== undefined) {
      if (!running.size) events.exit!(exitCode);
      return;
    }
    if (appsDone()) runningApps().finished?.();
    // With no app left, the signals end the process the default way again.
    if (running.size || quitBySignal || !listeners) return;
    for (const [name, listener] of listeners) events.off!(name, listener);
    listeners = undefined;
    stoppedAt = undefined;
  });
}
