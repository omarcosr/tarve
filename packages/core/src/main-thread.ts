/**
 * macOS: AppKit runs only on the process main thread, so a Tarve window runs there
 * (native/src/bridge/main_loop.rs) and the app runs in a Worker. `tarve run` and `tarve dev`
 * preload main-thread-boot.ts and a built app's bundle runs it first: on the main thread it claims
 * the native loop, starts the process's entry again in a Worker and runs the loop until the app is
 * done, then exits as the app did, so the entry runs once, in the Worker; there it ties the loop
 * to the Worker's life and has the app write its output itself. Elsewhere it does nothing.
 */
import { nativePath } from "#tarve/runtime";
import { assertNativeAbiVersion } from "./bridge/binding";
import { runtimeHost } from "./host";
import { whenAppsFinished } from "./app/shutdown";

/** tarve_main_claim's flag: SIGINT and SIGTERM reach the app as `signal` events (bridge/index.ts). */
const FORWARD_SIGNALS = 1;

interface MainThreadSymbols {
  tarve_abi_version(): number;
  tarve_main_claim(flags: number): number;
  tarve_main_loop(): number;
  tarve_main_quit(code: number): number;
  tarve_main_attach(): number;
  tarve_last_error(out: Uint8Array, capacity: number): number;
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
    tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
  }).symbols as unknown as MainThreadSymbols;
  assertNativeAbiVersion(symbols.tarve_abi_version());
  const checked = (code: number) => {
    if (code < 0) throw lastError(symbols);
    return code;
  };
  if (!threads.isMain) {
    checked(symbols.tarve_main_attach());
    threads.writeOwnOutput();
    process.on("exit", code => symbols.tarve_main_quit(Number(code ?? 0) & 0xff));
    // A Worker that never ends on its own ends once the app's last window closed and its cleanup ran.
    if (threads.close) {
      const close = threads.close;
      whenAppsFinished(() => {
        symbols.tarve_main_quit(0);
        close();
      });
    }
    return;
  }
  checked(symbols.tarve_main_claim(FORWARD_SIGNALS));
  const worker = threads.start();
  const code = checked(symbols.tarve_main_loop());
  process.exit(await worker.exitCode(code));
}
