// The C ABI of native/src/lib.rs, and the calls the plugin makes through it.
import type { PluginLibrary } from "@tarve/core";

export const ABI_VERSION = 1;

export const TERMINAL_SYMBOLS = {
  tt_abi_version: { args: [], returns: "u32" },
  tt_create: { args: ["ptr", "u32", "u32", "u32"], returns: "u32" },
  tt_spawn: { args: ["u32", "buffer", "u32", "buffer", "u32"], returns: "i32" },
  tt_feed: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tt_write: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tt_events: { args: ["u32"], returns: "i32" },
  tt_resize: { args: ["u32", "u32", "u32", "u32", "u32"], returns: "i32" },
  tt_frame: { args: ["u32", "buffer", "u32", "u32"], returns: "i32" },
  tt_scroll: { args: ["u32", "i32"], returns: "i32" },
  tt_select: { args: ["u32", "u32", "u32", "u32", "u32"], returns: "i32" },
  tt_selection: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tt_link: { args: ["u32", "u32", "u32", "buffer", "u32"], returns: "i32" },
  tt_text: { args: ["u32", "i32", "u32", "buffer", "u32"], returns: "i32" },
  tt_access: { args: ["u32", "i32", "u32", "buffer", "u32"], returns: "i32" },
  tt_title: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tt_replies: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tt_mode: { args: ["u32"], returns: "u32" },
  tt_focus: { args: ["u32", "u32"], returns: "i32" },
  tt_palette: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tt_exit_code: { args: ["u32"], returns: "i32" },
  tt_wait: { args: ["u32", "u32"], returns: "i32", async: true },
  tt_close: { args: ["u32"], returns: "i32" },
} as const;

export type TerminalLibrary = PluginLibrary<typeof TERMINAL_SYMBOLS>;

/** `tt_spawn`: the program did not start (the reason is in its error buffer). */
export const FAILED = -3;
/** `tt_write`: the program has `INPUT_CAP` bytes to read; nothing was queued: write again on `EVENT_ROOM`. */
export const FULL = -4;

/** Event kinds on the `terminal` channel (native/src/session.rs). */
export const EVENT_WAKE = 1;
export const EVENT_EXIT = 4;
export const EVENT_CLIPBOARD = 5;
export const EVENT_ROOM = 6;

/** `tt_events` flags, taken on `EVENT_WAKE`. */
export const TITLE_CHANGED = 1;
export const BELL_RANG = 2;

/** Frame request flags (lib.rs `tt_frame`). */
export const FRAME_FULL = 1;
export const FRAME_CURSOR_OFF = 2;
export const FRAME_FOCUSED = 4;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export function utf8(text: string | Uint8Array): Uint8Array {
  return typeof text === "string" ? encoder.encode(text) : text;
}

/** Bytes out of the C ABI: their length comes back, written only when they fit; asked again larger when they did not. */
export function bytesOut(call: (out: Uint8Array, cap: number) => number, first = 4096): Uint8Array | undefined {
  let out = new Uint8Array(first);
  for (;;) {
    const length = call(out, out.length);
    if (length < 0) return undefined;
    if (length <= out.length) return out.subarray(0, length);
    out = new Uint8Array(length);
  }
}

/** Text out of the C ABI (UTF-8), as `bytesOut`. */
export function textOut(call: (out: Uint8Array, cap: number) => number, first = 4096): string | undefined {
  const bytes = bytesOut(call, first);
  return bytes && decoder.decode(bytes);
}

/** A spawn request (`tt_spawn`): tagged NUL-ended items. */
export function spawnSpec(program: string, args: readonly string[], cwd: string | undefined, env: Readonly<Record<string, string>>): Uint8Array {
  const items = [`p${program}`, ...args.map(arg => `a${arg}`), ...(cwd ? [`d${cwd}`] : []), ...Object.entries(env).map(([name, value]) => `e${name}=${value}`)];
  for (const item of items) if (item.includes("\0")) throw new TypeError(`terminal: a NUL in ${JSON.stringify(item.slice(1))}`);
  return encoder.encode(items.map(item => `${item}\0`).join(""));
}
