// Android: JobScheduler jobs, through the plugin's Java (android/java, compiled into the APK) that
// tarve_android_java_call reaches from JavaScript.
import { openPluginLibrary, type PluginLibrary } from "@tarve/core";
import type { StoredTask } from "./spec";
import { readStored } from "./spec";

const CLASS = "dev.tarve.backgroundtasks.BackgroundTasks";
const SYMBOLS = {
  tarve_android_java_call: { args: ["buffer", "buffer", "buffer", "u32"], returns: "u32" },
  tarve_bytes_take: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
} as const;

let library: PluginLibrary<typeof SYMBOLS> | undefined;
const encoder = new TextEncoder();
const decoder = new TextDecoder();
const text = (value: string) => encoder.encode(`${value}\0`);

/** Calls `BackgroundTasks.<method>(context, argument)`; its answer, or its exception as an Error. */
function call(method: string, argument: string): string {
  library ??= openPluginLibrary("libtarve_native.so", SYMBOLS, "@tarve/plugin-background-tasks");
  const { symbols } = library;
  const bytes = encoder.encode(argument);
  const handle = symbols.tarve_android_java_call(text(CLASS), text(method), bytes, bytes.length);
  if (!handle) {
    const buffer = new Uint8Array(4096);
    const length = symbols.tarve_last_error(buffer, buffer.length);
    throw new Error(`Background tasks (${method}): ${decoder.decode(buffer.subarray(0, Math.max(0, length)))}`);
  }
  let buffer = new Uint8Array(4096);
  let length = symbols.tarve_bytes_take(handle, buffer, buffer.length);
  if (length < -1) {
    buffer = new Uint8Array(-1 - length);
    length = symbols.tarve_bytes_take(handle, buffer, buffer.length);
  }
  if (length < 0) throw new Error(`Background tasks (${method}): the answer was lost`);
  return decoder.decode(buffer.subarray(0, length));
}

export function register(task: StoredTask, now: number): void {
  call("register", JSON.stringify({ task, delayMs: task.runAt === undefined ? 0 : Math.max(0, task.runAt - now) }));
}

export function unregister(id: string): boolean {
  return call("unregister", id) === "true";
}

export function list(): StoredTask[] {
  return (JSON.parse(call("list", "")) as string[])
    .map(readStored)
    .filter((task): task is StoredTask => task !== undefined)
    .sort((a, b) => a.id.localeCompare(b.id));
}
