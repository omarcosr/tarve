import type { ChildProcess } from "node:child_process";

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
