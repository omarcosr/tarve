// The boundary between the plugin's logic (index.ts) and a push service: commands go down as
// objects, answers and deliveries come back as events. The native library (native/src) speaks
// the same shapes as JSON on the plugin event channel "push"; the fake transport (fake.ts)
// produces them directly.
import type { PluginContext } from "@tarve/core";

export type PushService = "fcm" | "wns";

/** Whether this device and build can receive push messages, and through which service. */
export type PushSupport =
  | { supported: true; service: PushService }
  | { supported: false; reason: string };

/** A message as the service delivered it. */
export interface WireMessage {
  id: string;
  data?: Record<string, string>;
  notification?: { title?: string; body?: string };
  from?: string;
  sentAt?: number;
}

/** A Firebase project's client for the app, as `register` sends it down (firebase.ts). */
export interface FirebaseWire {
  projectId: string;
  senderId: string;
  /** One per Android app of the project; the device picks the one of its package name. */
  clients: { packageName?: string; appId: string; apiKey: string }[];
}

export type TransportCommand =
  | { op: "register"; seq: number; firebase?: FirebaseWire }
  | { op: "unregister"; seq: number }
  /** Asks for the message of a notification the platform showed while the app was not running. */
  | { op: "opened"; id: string };

export type TransportEvent =
  | { type: "registered"; seq: number; token: string }
  | { type: "unregistered"; seq: number }
  | { type: "error"; seq?: number; message: string }
  /** The service replaced the token (FCM's onNewToken, a new WNS channel URI). */
  | { type: "token"; token: string }
  /** `queued`: it arrived while the app was not running and was kept for this run. */
  | { type: "message"; message: WireMessage; queued?: boolean }
  | { type: "opened"; id: string; message?: WireMessage };

export interface PushTransport {
  support(): PushSupport;
  /** Starts delivering events (queued messages first); called once, when `support()` is supported. */
  start(emit: (event: TransportEvent) => void): void;
  send(command: TransportCommand): void;
  stop(): void;
}

/** A transport for a platform without push: every call answers why. */
export function unsupportedTransport(reason: string): PushTransport {
  const refuse = () => { throw new Error(`push: unsupported: ${reason}`); };
  return { support: () => ({ supported: false, reason }), start: refuse, send: refuse, stop() {} };
}

/** C ABI of native/src/lib.rs. */
export const PUSH_SYMBOLS = {
  push_abi_version: { args: [], returns: "u32" },
  push_support: { args: ["buffer", "u32"], returns: "i32" },
  push_start: { args: ["ptr"], returns: "i32" },
  push_command: { args: ["buffer"], returns: "i32" },
  push_stop: { args: [], returns: "void" },
} as const;

export const PUSH_ABI_VERSION = 1;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** Parses one event of the native library, refusing anything not shaped like a TransportEvent. */
export function parseEvent(bytes: Uint8Array): TransportEvent {
  const event = JSON.parse(decoder.decode(bytes)) as TransportEvent;
  if (!event || typeof event !== "object" || typeof event.type !== "string") throw new TypeError("push: malformed native event");
  return event;
}

/** The service's own library, through the runtime's FFI (bun:ffi, node:ffi, tjs:ffi). */
export function nativeTransport(ctx: PluginContext): PushTransport {
  const library = ctx.loadLibrary(PUSH_SYMBOLS);
  const abi = library.symbols.push_abi_version();
  if (abi !== PUSH_ABI_VERSION) throw new Error(`@tarve/plugin-push: native ABI ${abi}, expected ${PUSH_ABI_VERSION}`);
  let off: (() => void) | undefined;
  return {
    support() {
      for (let size = 512; ; ) {
        const out = new Uint8Array(size);
        const length = library.symbols.push_support(out, size);
        if (length < 0) { size = -length; continue; }
        return JSON.parse(decoder.decode(out.subarray(0, length))) as PushSupport;
      }
    },
    start(emit) {
      off = ctx.events("push").on(data => emit(parseEvent(data)));
      if (library.symbols.push_start(ctx.emitAddress()) !== 0) throw new Error("@tarve/plugin-push: push_start failed");
    },
    send(command) {
      if (library.symbols.push_command(encoder.encode(`${JSON.stringify(command)}\0`)) !== 0) throw new Error(`@tarve/plugin-push: the native library refused ${command.op}`);
    },
    stop() {
      off?.();
      library.symbols.push_stop();
    },
  };
}
