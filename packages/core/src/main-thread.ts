/**
 * macOS: AppKit runs only on the process main thread, so a Tarve window runs there
 * (native/src/bridge/main_loop.rs) and the app runs in a Worker. `tarve run` and `tarve dev`
 * preload main-thread-boot.ts and a built app's bundle runs it first: on the main thread it claims
 * the native loop, starts the process's entry again in a Worker and runs the loop until the app is
 * done, then exits as the app did, so the entry runs once, in the Worker; there it ties the loop
 * to the Worker's life, has the app use the process's stdio itself and hands it the stop signals
 * native forwards. Elsewhere it does nothing.
 */
import { createConnection } from "node:net";
import { nativePath } from "#tarve/runtime";
import { assertNativeAbiVersion } from "./bridge/binding";
import { runtimeHost } from "./host";
import type { HostThreads } from "./host/types";
import { anyAppStarted, appsDone, whenAppsFinished } from "./app/shutdown";

/** tarve_main_claim's flag: SIGINT and SIGTERM reach the app's Worker (tarve_main_signals). */
const FORWARD_SIGNALS = 1;
const SIGNAL_NAMES: Record<number, string> = { 2: "SIGINT", 15: "SIGTERM" };

interface MainThreadSymbols {
  tarve_abi_version(): number;
  tarve_main_claim(flags: number): number;
  tarve_main_loop(): number;
  tarve_main_quit(code: number): number;
  tarve_main_attach(): number;
  tarve_main_signals(out: Uint8Array, capacity: number): number;
  tarve_main_signal_default(signal: number): number;
  tarve_last_error(out: Uint8Array, capacity: number): number;
}

const ENDED_WITHOUT_APP = "[tarve] The process ended because its entry module finished before an app started. On macOS a txiki.js app does not wait for work its entry leaves pending: if createApp runs in an async function, await that function at the entry's top level.";

/** What `entryFinished` runs: a Worker that never ends on its own ends once no app holds it. */
let finishEntry: (() => void) | undefined;

/**
 * The app's entry module finished (txiki.js's bundle calls this after it, txiki-build.ts): with no
 * app left holding the process, a Worker that never ends on its own ends, as a process whose
 * entry is done does.
 */
export function entryFinished(): void {
  finishEntry?.();
}

/**
 * The stop signals native forwards to this Worker reach the process's listeners, as a main
 * thread's do; one with no listener ends the process as the signal's own action does. No runtime's
 * Worker hears them itself: Bun's and Node.js's signal watchers run on the main thread, and
 * txiki.js gives a Worker no tjs.addSignalListener. The socket keeps no Worker alive that has
 * nothing else to run; one that ends by close() (txiki.js's) ends with it open.
 */
function hearForwardedSignals(symbols: MainThreadSymbols, checked: (code: number) => number, threads: HostThreads): void {
  let buffer = new Uint8Array(256);
  let length = symbols.tarve_main_signals(buffer, buffer.length);
  if (length < -1) {
    buffer = new Uint8Array(-length);
    length = symbols.tarve_main_signals(buffer, buffer.length);
  }
  const path = new TextDecoder().decode(buffer.subarray(0, checked(length)));
  const socket = createConnection(path);
  if (!threads.close) socket.unref();
  socket.on("error", error => console.error("[tarve] stop signals cannot reach the app:", error));
  socket.on("data", (signals: Uint8Array) => {
    for (const signal of signals) {
      const name = SIGNAL_NAMES[signal];
      if (!name) continue;
      if (process.listenerCount(name) > 0) process.emit(name as NodeJS.Signals, name as NodeJS.Signals);
      else checked(symbols.tarve_main_signal_default(signal));
    }
  });
}

function lastError(symbols: MainThreadSymbols): Error {
  const bytes = new Uint8Array(4096);
  const length = symbols.tarve_last_error(bytes, bytes.length);
  return new Error(new TextDecoder().decode(bytes.subarray(0, Math.max(0, length))));
}

/** On macOS, before the app's own modules: see the module comment. */
export async function runOnMainThread(platform: string = process.platform): Promise<void> {
  if (platform !== "darwin") return;
  const host = runtimeHost();
  const threads = host.threads;
  if (!threads) throw new Error(`${host.label} has no Worker to run a Tarve app in on macOS.`);
  const symbols = host.ffi.open(nativePath(), {
    tarve_abi_version: { args: [], returns: "u32" },
    tarve_main_claim: { args: ["u32"], returns: "i32" },
    tarve_main_loop: { args: [], returns: "i32" },
    tarve_main_quit: { args: ["i32"], returns: "i32" },
    tarve_main_attach: { args: [], returns: "i32" },
    tarve_main_signals: { args: ["buffer", "u32"], returns: "i32" },
    tarve_main_signal_default: { args: ["i32"], returns: "i32" },
    tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
  }).symbols as unknown as MainThreadSymbols;
  assertNativeAbiVersion(symbols.tarve_abi_version());
  const checked = (code: number) => {
    if (code < 0) throw lastError(symbols);
    return code;
  };
  if (!threads.isMain) {
    checked(symbols.tarve_main_attach());
    threads.ownStdio();
    process.on("exit", code => symbols.tarve_main_quit(Number(code ?? 0) & 0xff));
    hearForwardedSignals(symbols, checked, threads);
    if (threads.close) {
      const close = threads.close;
      let entryDone = false;
      const end = () => {
        symbols.tarve_main_quit(0);
        close();
      };
      whenAppsFinished(() => { if (entryDone) end(); });
      finishEntry = () => {
        entryDone = true;
        if (!appsDone()) return;
        // What the entry left pending is cut short with no other sign of it.
        if (!anyAppStarted()) console.error(ENDED_WITHOUT_APP);
        end();
      };
    }
    return;
  }
  checked(symbols.tarve_main_claim(FORWARD_SIGNALS));
  // `tarve dev`'s (supervise.ts restartOnChange): made when the app ends by an error it threw.
  // Neither the app nor what it starts sees it.
  const failure = process.env.TARVE_DEV_FAILURE;
  if (failure !== undefined) delete process.env.TARVE_DEV_FAILURE;
  const worker = threads.start();
  const code = await worker.exitCode(checked(symbols.tarve_main_loop()));
  if (failure && worker.threw?.()) (process.getBuiltinModule("node:fs") as typeof import("node:fs")).writeFileSync(failure, "");
  process.exit(code);
}
