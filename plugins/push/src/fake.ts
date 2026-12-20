// A push service in memory: what the plugin's own tests, and an app's, drive instead of FCM or
// WNS. It answers commands and delivers events the way the native library does: later, in
// order, holding what comes before `start` (as the device keeps messages that arrive while the
// app is not running).
import type { PushService, PushSupport, PushTransport, TransportCommand, TransportEvent, WireMessage } from "./transport";

export interface FakePushOptions {
  /** Default "fcm". */
  service?: PushService;
  /** `support()` answers unsupported with this reason. */
  unsupported?: string;
  /** The token the first `register` gets (default "fake-token-1"); each later one counts up. */
  token?: string;
}

export interface FakePushTransport extends PushTransport {
  /** Every command the plugin sent, in order. */
  readonly commands: readonly TransportCommand[];
  readonly started: boolean;
  /** What the plugin threw handling an event (its listeners'): the native transport's `ctx.events` reports these to the app's onError. */
  readonly errors: readonly unknown[];
  /** The token the service holds for the device, if registered. */
  readonly token: string | undefined;
  /** The next `register` fails with this message. */
  failNextRegister(message: string): void;
  /** A message from the service; `queued`: it came while the app was not running (delivered at start). */
  deliver(message: Partial<WireMessage>, options?: { queued?: boolean }): WireMessage;
  /** The service replaced the device's token (FCM's onNewToken). */
  refreshToken(token: string): void;
  /**
   * What the device does with a message that carries a title while the app is not running: shows
   * it, keeps it for the tap and for `onMessage` at the next start (delivery "queued"). Returns
   * the shown notification's id, which a tap reports (`notificationClick`).
   */
  showWhileClosed(message: Partial<WireMessage>): string;
}

let sequence = 0;

export function createFakePushTransport(options: FakePushOptions = {}): FakePushTransport {
  const service = options.service ?? "fcm";
  const commands: TransportCommand[] = [];
  const errors: unknown[] = [];
  const held: TransportEvent[] = [];
  const shown = new Map<string, WireMessage>();
  let emit: ((event: TransportEvent) => void) | undefined;
  let token: string | undefined;
  let issued = 0;
  let failure: string | undefined;
  let stopped = false;
  const send = (event: TransportEvent) => {
    if (!emit) { held.push(event); return; }
    const target = emit;
    queueMicrotask(() => {
      if (stopped) return;
      try { target(event); } catch (error) { errors.push(error); }
    });
  };
  const message = (partial: Partial<WireMessage>): WireMessage => ({ id: partial.id ?? `fake-${++sequence}`, data: partial.data ?? {}, ...partial });
  const nextToken = () => (issued++ === 0 && options.token) || `fake-token-${issued}`;

  return {
    commands,
    errors,
    get started() { return !!emit && !stopped; },
    get token() { return token; },
    support: (): PushSupport => options.unsupported !== undefined ? { supported: false, reason: options.unsupported } : { supported: true, service },
    start(listener) {
      if (options.unsupported !== undefined) throw new Error(`push: unsupported: ${options.unsupported}`);
      if (emit) throw new Error("fake push transport: started twice");
      emit = listener;
      for (const event of held.splice(0)) send(event);
    },
    send(command) {
      if (!emit || stopped) throw new Error(`fake push transport: ${command.op} before start or after stop`);
      commands.push(command);
      if (command.op === "register") {
        if (failure !== undefined) { send({ type: "error", seq: command.seq, message: failure }); failure = undefined; return; }
        token ??= nextToken();
        send({ type: "registered", seq: command.seq, token });
      } else if (command.op === "unregister") {
        token = undefined;
        send({ type: "unregistered", seq: command.seq });
      } else {
        const kept = shown.get(command.id);
        shown.delete(command.id);
        send({ type: "opened", id: command.id, ...kept ? { message: kept } : {} });
      }
    },
    stop() { stopped = true; },
    failNextRegister(message) { failure = message; },
    deliver(partial, deliverOptions = {}) {
      const delivered = message(partial);
      send({ type: "message", message: delivered, ...deliverOptions.queued ? { queued: true } : {} });
      return delivered;
    },
    refreshToken(next) {
      token = next;
      send({ type: "token", token: next });
    },
    showWhileClosed(partial) {
      const kept = message(partial);
      shown.set(kept.id, kept);
      send({ type: "message", message: kept, queued: true });
      return `push:${kept.id}`;
    },
  };
}
