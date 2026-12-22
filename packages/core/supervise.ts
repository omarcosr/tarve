import type { ChildProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { constants, tmpdir } from "node:os";
import { join } from "node:path";

interface Signals {
  on(signal: string, listener: () => void): unknown;
  off(signal: string, listener: () => void): unknown;
}

/**
 * Runs the app (`run`, given its environment) until it ends; one that relaunched itself runs
 * again, the same command in the same environment. The CLI starts it again instead of the app:
 * the app's temporary build (Node.js) and its place in the terminal (output, stop signals) are
 * this process's. TARVE_RELAUNCH names the file ("<nonce>:<file>"), which holds a nonce new each
 * run: the app takes it out as Tarve loads (src/app.ts), however many processes (a node shim) stand
 * between, and so the processes it starts find none. `app.relaunch()` empties the file as it
 * begins, writes "start" in it once its cleanup ran, then exits. A stop signal (`signals`) after
 * the relaunch began ends the CLI instead: the app heard it too and exited as it says, or had
 * marked the start before it came.
 */
export async function runRelaunched(run: (env: NodeJS.ProcessEnv) => Promise<number>, env: NodeJS.ProcessEnv, signals: Signals = process): Promise<number> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-relaunch-"));
  const marker = join(directory, "relaunch");
  let nonce = "";
  /** What the app marked: "" as its relaunch began, "start"; undefined before. */
  const marked = () => {
    const text = existsSync(marker) ? readFileSync(marker, "utf8") : nonce;
    return text === nonce ? undefined : text;
  };
  let stoppedBy: string | undefined;
  const listeners = [...SHARED, ...FORWARDED].map(signal => [signal, () => {
    if (marked() !== undefined) stoppedBy ??= signal;
  }] as const);
  for (const [signal, listener] of listeners) signals.on(signal, listener);
  try {
    for (;;) {
      nonce = randomUUID();
      writeFileSync(marker, nonce);
      const code = await run({ ...env, TARVE_RELAUNCH: `${nonce}:${marker}` });
      const started = marked() === "start";
      rmSync(marker, { force: true });
      if (!started) return code;
      if (stoppedBy) return 128 + constants.signals[stoppedBy as keyof typeof constants.signals];
    }
  } finally {
    for (const [signal, listener] of listeners) signals.off(signal, listener);
    rmSync(directory, { recursive: true, force: true });
  }
}

/**
 * `tarve dev` on macOS: the app runs in a Worker beside the native window (src/main-thread.ts),
 * which hot reloading cannot reach, so a change (`changes` calls what it is given) restarts it:
 * the app is asked to quit as by a stop signal (SIGTERM), then `start` runs again. `start` gets the
 * environment variables to add: TARVE_DEV_FAILURE names the file the app's process makes when the
 * app ended by an error it threw (src/main-thread.ts). Such a run waits for the next change, as
 * Bun's --hot and Node.js's reload stay up after an error, or for a stop signal, which ends it as
 * the signal says. Resolves with the exit code of a run that ended without a change or an error, or
 * that a stop signal reached.
 */
export async function restartOnChange(start: (env: NodeJS.ProcessEnv) => ChildProcess, changes: (changed: () => void) => () => void, signals: Signals = process): Promise<number> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-dev-"));
  const failure = join(directory, "failed");
  let child: ChildProcess | undefined;
  let changed = false;
  /** A stop signal reached the run; one the app outlived (onQuitRequest) no longer counts once a change restarts it. */
  let stopped = false;
  /** While a run that failed waits: what the next change runs. */
  let waiting: (() => void) | undefined;
  const stop = changes(() => {
    if (waiting) return waiting();
    if (changed || !child) return;
    changed = true;
    stopped = false;
    child.kill("SIGTERM");
  });
  try {
    for (;;) {
      changed = false;
      rmSync(failure, { force: true });
      const running = child = start({ TARVE_DEV_FAILURE: failure });
      const unsupervise = superviseStop(running, () => { stopped = true; });
      try {
        const code = await new Promise<number>((resolveCode, reject) => {
          running.once("error", reject);
          running.once("exit", (code, signal) => resolveCode(code ?? (signal ? 128 + constants.signals[signal] : 1)));
        });
        if (stopped || (!changed && !existsSync(failure))) return code;
      } finally {
        unsupervise();
      }
      if (!changed) {
        console.log("tarve dev: the app failed; it starts again once you save a change");
        const listeners: (readonly [string, () => void])[] = [];
        const stoppedBy = await new Promise<string | undefined>(resolveStop => {
          waiting = () => resolveStop(undefined);
          for (const signal of [...SHARED, ...FORWARDED]) listeners.push([signal, () => resolveStop(signal)]);
          for (const [signal, listener] of listeners) signals.on(signal, listener);
        });
        waiting = undefined;
        for (const [signal, listener] of listeners) signals.off(signal, listener);
        if (stoppedBy) return 128 + constants.signals[stoppedBy as keyof typeof constants.signals];
      }
      console.log("tarve dev: restarting");
    }
  } finally {
    stop();
    rmSync(directory, { recursive: true, force: true });
  }
}

/**
 * Ctrl+C reaches every process in the terminal's foreground group, and a Windows console's
 * Ctrl+C, Ctrl+Break and close reach every process attached to it: the app run in a child gets
 * the same signal and quits by itself (src/app/shutdown.ts), so the supervisor waits for it, as
 * `go run` does.
 */
const SHARED = process.platform === "win32" ? ["SIGINT", "SIGBREAK", "SIGHUP"] : ["SIGINT"];
/**
 * Passed on every time: sent to the supervisor alone, that is the app's only copy; sent to the whole
 * group, the app gets it twice and takes the second for a copy of the first (src/app/shutdown.ts).
 * Windows never delivers SIGTERM.
 */
const FORWARDED = process.platform === "win32" ? [] : ["SIGTERM"];

/**
 * Lets the stop signal reach the app in `child` as if it ran on its own, which then decides when
 * it exits (src/app/shutdown.ts): the supervisor never kills it, and a supervisor in `child` passes
 * the signal on in turn. `onStop` runs on each signal. Returns what removes the handlers, once the child exited.
 */
export function superviseStop(child: ChildProcess, onStop?: () => void): () => void {
  const listeners = [...SHARED, ...FORWARDED].map(signal => [signal, () => {
    onStop?.();
    if (FORWARDED.includes(signal)) child.kill(signal as NodeJS.Signals);
  }] as const);
  for (const [signal, listener] of listeners) process.on(signal, listener);
  return () => { for (const [signal, listener] of listeners) process.off(signal, listener); };
}
