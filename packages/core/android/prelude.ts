/**
 * First module of a Tarve Android app (assets/tarve/app.js, run by native/src/android/qjs.rs
 * on QuickJS-ng). QuickJS has the language; globals.ts adds what Bun, Node.js and txiki.js
 * add around it, then this adds Buffer, Intl and the FFI library the bridge opens
 * (bridge/binding.ts), backed by direct calls into the runtime the activity already loaded.
 */
import "./globals";
import "./fetch";
import { installIntl } from "../txiki/intl";
import { Buffer } from "../txiki/shims/buffer";
import { host } from "./host";
import { WAKE_PIPE, wakeSockets } from "./shims/net";
import { androidFfi } from "./ffi";

const globals = globalThis as Record<string, any>;

globals.Buffer = Buffer;

// WebSocket, Blob and their events: websocket.ts runs the first time the app reads one, so an app
// that never does pays nothing at startup. Assigning one replaces it, as with any global.
type WebSocketModule = typeof import("./websocket");
let webSocketModule: WebSocketModule | undefined;
const webSocketGlobals: Record<string, (module: WebSocketModule) => unknown> = {
  WebSocket: module => module.WebSocket,
  Blob: module => module.TarveBlob,
  MessageEvent: module => module.MessageEvent,
  CloseEvent: module => module.CloseEvent,
  ErrorEvent: module => module.ErrorEvent,
};
for (const [name, pick] of Object.entries(webSocketGlobals)) {
  if (name in globals) continue;
  const settle = (value: unknown) => Object.defineProperty(globals, name, { value, writable: true, configurable: true, enumerable: false });
  Object.defineProperty(globals, name, {
    configurable: true,
    enumerable: false,
    get() {
      webSocketModule ??= require("./websocket") as WebSocketModule;
      const value = pick(webSocketModule);
      settle(value);
      return value;
    },
    set: settle,
  });
}
// txiki.js modules shared with this runtime (intl.ts) read the environment through tjs.
globals.tjs = { env: globals.process.env };
globals.__tarveDirname = host.filesDir;
globals.__tarveNativePath = "libtarve_native.so";
installIntl();

// The FFI library the bridge opens (bridge/binding.ts), over the runtime's C ABI.
const encoder = new globals.TextEncoder() as TextEncoder;
let pendingEvents: Uint8Array | undefined;
// pointerFunction's entry points (plugins/pointer.ts) are plain C calls: the runtime's own exports,
// bound once through the host's FFI.
type OwnFfi = {
  tarve_ffi_check(frame: Uint8Array): number; tarve_ffi_call(frame: Uint8Array, ...buffers: ArrayBufferView[]): number;
  tarve_system_appearance(buffer: Uint8Array, capacity: number): number;
  tarve_contrast(buffer: Uint8Array, capacity: number): number;
  tarve_lifecycle(): number;
};
let ownFfi: OwnFfi | undefined;
function own(): OwnFfi {
  ownFfi ??= host.dlopen(globals.__tarveNativePath, {
    tarve_ffi_check: { args: ["buffer"], returns: "i32" },
    tarve_ffi_call: { args: ["buffer", "buffer", "buffer", "buffer", "buffer"], returns: "i32" },
    tarve_system_appearance: { args: ["buffer", "u32"], returns: "i32" },
    tarve_contrast: { args: ["buffer", "u32"], returns: "i32" },
    tarve_lifecycle: { args: [], returns: "i32" },
  }).symbols as unknown as OwnFfi;
  return ownFfi;
}
function copyOut(bytes: Uint8Array, buffer: Uint8Array, capacity: number): number {
  if (bytes.length > capacity) return -bytes.length;
  buffer.set(bytes);
  return bytes.length;
}
const symbols = {
  tarve_abi_version: () => host.abi(),
  tarve_start: (buffer: Uint8Array, length: number) => host.start(buffer.subarray(0, length)),
  tarve_send: (buffer: Uint8Array, length: number) => host.send(buffer.subarray(0, length)),
  tarve_send_sets: host.sendSets,
  tarve_event_pipe_name: (buffer: Uint8Array, capacity: number) => copyOut(encoder.encode(WAKE_PIPE), buffer, capacity),
  // A batch the host took (tarve_poll_events) goes whole into the bridge's buffer, which grows for it.
  tarve_poll_events(buffer: Uint8Array, capacity: number): number {
    const events = pendingEvents ?? host.poll();
    if (!events) return 0;
    if (events.length > capacity) {
      pendingEvents = events;
      return -events.length;
    }
    pendingEvents = undefined;
    buffer.set(events);
    return events.length;
  },
  tarve_open_external: (buffer: Uint8Array, length: number) => host.openExternal(host.decode(buffer.subarray(0, length))),
  tarve_last_error(buffer: Uint8Array, capacity: number): number {
    const error = encoder.encode(host.lastError()).subarray(0, capacity);
    buffer.set(error);
    return error.length;
  },
  tarve_plugin_emit_address: () => BigInt(host.pluginEmitAddress()),
  tarve_allow_foreground: () => 0,
  tarve_ffi_check: (frame: Uint8Array) => own().tarve_ffi_check(frame),
  tarve_ffi_call: (frame: Uint8Array, ...buffers: ArrayBufferView[]) => own().tarve_ffi_call(frame, ...buffers),
  tarve_system_appearance: (buffer: Uint8Array, capacity: number) => own().tarve_system_appearance(buffer, capacity),
  tarve_contrast: (buffer: Uint8Array, capacity: number) => own().tarve_contrast(buffer, capacity),
  tarve_lifecycle: () => own().tarve_lifecycle(),
};
globals.__tarveTxikiFfi = androidFfi(host, globals.__tarveNativePath, symbols);
// The loop calls this when the runtime queues events: the bridge's wake socket fires.
globals.__tarveWake = () => {
  for (const socket of [...wakeSockets]) socket.wake();
};
