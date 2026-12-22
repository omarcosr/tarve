// @tarve/plugin-push: remote push notifications. Firebase Cloud Messaging on Android, the
// Windows Push Notification Service (WNS) for packaged Windows apps; Linux and macOS answer
// why they cannot.
//
//   import push from "@tarve/plugin-push";
//   const app = createApp(View, { plugins: [push] });
//   const client = push.client(app);
//   await client.requestPermission();
//   const registration = await client.register({ firebase: googleServices });
//   await client.onMessage(message => console.log(message.data));
//
// A message that arrives while the app's window is active goes to `onMessage` only. One that
// arrives while the app runs in the background also shows its title through `app.notify`; a
// tap on it reaches `onOpened`. On Android, messages that arrive while the app is not running
// are kept and reach `onMessage` (delivery "queued") at the next start; those with a title are
// also shown by the device, and a tap on one opens the app and reaches `onOpened`.
import { definePlugin, type PermissionState, type PluginContext } from "@tarve/core";
import { firebaseWire, type FirebaseConfig, type GoogleServicesJson } from "./firebase";
import { nativeTransport, unsupportedTransport, type PushService, type PushSupport, type PushTransport, type TransportEvent, type WireMessage } from "./transport";

export { createFakePushTransport, type FakePushOptions, type FakePushTransport } from "./fake";
export type { FirebaseConfig, GoogleServicesJson } from "./firebase";
export type { PushService, PushSupport, PushTransport, TransportCommand, TransportEvent, WireMessage } from "./transport";

export interface PushMessage {
  /** The service's message id (FCM's message id; WNS: one the device makes). */
  id: string;
  /** The message's key/value payload. */
  data: Record<string, string>;
  /** Its title and body, when it carries them (FCM's notification, `title`/`body` data keys; a WNS toast's texts). */
  notification?: { title: string; body?: string };
  /** FCM: the sender id or topic it came from. */
  from?: string;
  /** Epoch ms the service accepted it, when it says. */
  sentAt?: number;
  /**
   * `foreground`: the app's window was active. `background`: the app ran without an active
   * window. `queued`: it came while the app was not running and was kept for this run.
   */
  delivery: "foreground" | "background" | "queued";
}

export type PushRegistration =
  | { supported: true; service: PushService; token: string }
  | { supported: false; reason: string };

export type PushUnregistration = { supported: true } | { supported: false; reason: string };

export interface PushRegisterOptions {
  /** Android: the app's Firebase project, its google-services.json (parsed) or the values of its Android app. */
  firebase?: FirebaseConfig | GoogleServicesJson;
}

export interface PushPluginOptions {
  /** Show a message that carries a title with `app.notify` when it arrives without an active window (default true). */
  backgroundNotifications?: boolean;
  /** The push service; default the platform's (tests pass `createFakePushTransport()`). */
  transport?: PushTransport;
}

/** The prefix of the `app.notify` ids (and of `notificationClick`s) of push messages. */
export const PUSH_NOTIFICATION_PREFIX = "push:";

const LINUX = "Linux has no system push service; a UnifiedPush distributor (ntfy, NextPush) is the likely way to add one";
const MACOS = "macOS is not a target of @tarve/plugin-push (it would need APNs and a signed, provisioned app)";
/** How many messages and opens are kept for listeners that come later. */
const BACKLOG = 100;

function platformTransport(ctx: PluginContext): PushTransport {
  switch (process.platform as string) {
    case "win32":
    case "android":
      try {
        ctx.resolveLibrary();
      } catch (error) {
        return unsupportedTransport(`the plugin's native library is missing: ${(error as Error).message}`);
      }
      return nativeTransport(ctx);
    case "linux": return unsupportedTransport(LINUX);
    case "darwin": return unsupportedTransport(MACOS);
    default: return unsupportedTransport(`push notifications are not available on ${process.platform}`);
  }
}

/** The message as listeners get it: a title from the service's notification, else from `title`/`body` data keys. */
function pushMessage(wire: WireMessage, delivery: PushMessage["delivery"]): PushMessage {
  const data: Record<string, string> = {};
  for (const [key, value] of Object.entries(wire.data ?? {})) if (typeof value === "string") data[key] = value;
  const { title, body } = wire.notification?.title ? wire.notification : { title: data.title, body: data.body };
  return {
    id: String(wire.id),
    data,
    ...title ? { notification: { title, ...body ? { body } : {} } } : {},
    ...wire.from ? { from: wire.from } : {},
    ...typeof wire.sentAt === "number" && Number.isFinite(wire.sentAt) ? { sentAt: wire.sentAt } : {},
    delivery,
  };
}

/** The message a notification's `args` carry (this plugin's notifications put it there), if any. */
function argsMessage(args: string | undefined): WireMessage | undefined {
  if (!args) return undefined;
  try {
    const wire = JSON.parse(args) as WireMessage;
    return wire && typeof wire === "object" && typeof wire.id === "string" ? wire : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Runs every listener, then throws what they threw: to the transport's delivery (the native
 * library's `ctx.events`, which reports it to the app's `onError` as a plugin error) or to the
 * app's notification-click dispatch (reported as a listener error).
 */
function dispatch<T>(listeners: Iterable<(value: T) => void>, value: T): void {
  const errors: unknown[] = [];
  for (const listener of [...listeners]) {
    try { listener(value); } catch (error) { errors.push(error); }
  }
  if (errors.length) throw errors.length === 1 ? errors[0] : new AggregateError(errors, "push: listeners failed");
}

export function createPushPlugin(options: PushPluginOptions = {}) {
  return definePlugin({
    name: "@tarve/plugin-push",
    version: "0.17.3",
    namespace: "push",
    tarvePluginApi: 1,
    root: import.meta.dirname,
    setup(ctx) {
      const transport = options.transport ?? platformTransport(ctx);
      const support = transport.support();
      const { app } = ctx;
      let token: string | undefined;
      let seq = 0;
      let closed = false;
      const pending = new Map<number, { resolve(event: TransportEvent): void; reject(error: Error): void }>();
      const messageListeners = new Set<(message: PushMessage) => void>();
      const openedListeners = new Set<(message: PushMessage) => void>();
      const tokenListeners = new Set<(token: string) => void>();
      // A new token from the service that no onToken listener heard (one kept while the app was not running).
      let unheardToken: string | undefined;
      // Delivered before the app listened (messages kept while it was not running, a tap that started it).
      const backlog = { message: [] as PushMessage[], opened: [] as PushMessage[] };
      // What this run showed with app.notify, by notification id, for the tap.
      const shown = new Map<string, PushMessage>();

      const deliver = (kind: "message" | "opened", message: PushMessage) => {
        const listeners = kind === "message" ? messageListeners : openedListeners;
        if (listeners.size) dispatch(listeners, message);
        else if (backlog[kind].push(message) > BACKLOG) backlog[kind].shift();
      };
      const listen = (kind: "message" | "opened", listener: (message: PushMessage) => void): (() => void) => {
        if (typeof listener !== "function") throw new TypeError(`push.on${kind === "message" ? "Message" : "Opened"} needs a function`);
        const listeners = kind === "message" ? messageListeners : openedListeners;
        listeners.add(listener);
        // What waited for a listener: an error is the listener's, uncaught (the app's onError takes it).
        for (const message of backlog[kind].splice(0)) {
          try { listener(message); } catch (error) { queueMicrotask(() => { throw error; }); }
        }
        return () => { listeners.delete(listener); };
      };
      /** `refreshed`: the service replaced the token (a registration's token is `register`'s answer). */
      const setToken = (next: string, refreshed: boolean) => {
        if (next === token) return;
        token = next;
        unheardToken = refreshed && !tokenListeners.size ? next : undefined;
        if (tokenListeners.size) dispatch(tokenListeners, next);
      };

      const handle = (event: TransportEvent) => {
        if (closed) return;
        switch (event.type) {
          case "registered":
          case "unregistered":
          case "error": {
            const request = event.seq !== undefined ? pending.get(event.seq) : undefined;
            if (request) {
              pending.delete(event.seq!);
              if (event.type === "error") request.reject(new Error(`push: ${event.message}`));
              else request.resolve(event);
            } else if (event.type === "error") {
              // A failure nothing waits for (a token refresh in the background).
              throw new Error(`push: ${event.message}`);
            }
            if (event.type === "registered") setToken(event.token, false);
            // In the order of the answers: a register sent after an unregister can answer before unregister's caller resumes.
            else if (event.type === "unregistered") token = unheardToken = undefined;
            return;
          }
          case "token":
            setToken(event.token, true);
            return;
          case "message": {
            const delivery = event.queued ? "queued" : app.isFocused() ? "foreground" : "background";
            const message = pushMessage(event.message, delivery);
            if (delivery === "background" && message.notification && options.backgroundNotifications !== false) {
              const id = PUSH_NOTIFICATION_PREFIX + message.id;
              const wire: WireMessage = { ...event.message, id: message.id };
              app.notify({ id, title: message.notification.title, ...message.notification.body ? { body: message.notification.body } : {}, args: JSON.stringify(wire) });
              shown.set(id, message);
              if (shown.size > BACKLOG) shown.delete(shown.keys().next().value!);
            }
            deliver("message", message);
            return;
          }
          case "opened":
            if (event.message) deliver("opened", pushMessage(event.message, "queued"));
            return;
        }
      };

      if (support.supported) {
        transport.start(handle);
        // A tap on a notification of a push message: this run's (app.notify), an earlier run's
        // (Windows hands its args to the run the click started) or the device's while the app
        // was not running (Android keeps the message: asked for by id).
        const offClick = app.onNotificationClick(click => {
          if (!click.id?.startsWith(PUSH_NOTIFICATION_PREFIX)) return;
          const mine = shown.get(click.id);
          shown.delete(click.id);
          if (mine) return deliver("opened", mine);
          const carried = argsMessage(click.args);
          if (carried) return deliver("opened", pushMessage(carried, "background"));
          transport.send({ op: "opened", id: click.id.slice(PUSH_NOTIFICATION_PREFIX.length) });
        });
        ctx.onClosed(() => {
          closed = true;
          offClick();
          transport.stop();
          for (const request of pending.values()) request.reject(new Error("push: the app closed"));
          pending.clear();
        });
      }

      // One request at a time, each sent once the one before it answered: the services answer them
      // out of order (Android runs FCM's getToken and deleteToken at once).
      const waiting: (() => void)[] = [];
      let sending = false;
      const request = (command: { op: "register"; firebase?: ReturnType<typeof firebaseWire> } | { op: "unregister" }): Promise<TransportEvent> => {
        const answer = new Promise<TransportEvent>((resolve, reject) => {
          const send = () => {
            if (closed) return reject(new Error("push: the app closed"));
            const id = ++seq;
            pending.set(id, { resolve, reject });
            try {
              transport.send({ ...command, seq: id });
            } catch (error) {
              pending.delete(id);
              reject(error instanceof Error ? error : new Error(String(error)));
            }
          };
          if (sending) waiting.push(send);
          else {
            sending = true;
            send();
          }
        });
        const next = () => {
          const send = waiting.shift();
          if (send) send();
          else sending = false;
        };
        answer.then(next, next);
        return answer;
      };

      return {
        /** Whether push works here and through which service, or why not. */
        support: (): PushSupport => support,
        /** The notification permission (Android 13+ POST_NOTIFICATIONS; "granted" on desktops). */
        permission: async (): Promise<PermissionState> => (await app.checkPermissions(["POST_NOTIFICATIONS"])).POST_NOTIFICATIONS!,
        /** Asks for the notification permission where the system has a prompt (Android 13+). */
        requestPermission: async (): Promise<PermissionState> => (await app.requestPermissions(["POST_NOTIFICATIONS"])).POST_NOTIFICATIONS!,
        /**
         * Registers the device with the service and resolves with its token (FCM registration
         * token, WNS channel URI), which the app's server sends to. `{ supported: false }` with
         * the reason where push cannot work. Android needs `firebase`.
         */
        async register(registerOptions: PushRegisterOptions = {}): Promise<PushRegistration> {
          if (!support.supported) return { supported: false, reason: support.reason };
          if (support.service === "fcm" && !registerOptions.firebase) {
            throw new TypeError("@tarve/plugin-push: register needs options.firebase on Android: the app's google-services.json or { projectId, senderId, appId, apiKey }");
          }
          const firebase = support.service === "fcm" ? firebaseWire(registerOptions.firebase!) : undefined;
          const event = await request({ op: "register", ...firebase ? { firebase } : {} });
          if (event.type !== "registered") throw new Error(`push: unexpected ${event.type} answer to register`);
          return { supported: true, service: support.service, token: event.token };
        },
        /** Drops the device's token: the service stops delivering to it until `register` again. */
        async unregister(): Promise<PushUnregistration> {
          if (!support.supported) return { supported: false, reason: support.reason };
          await request({ op: "unregister" });
          return { supported: true };
        },
        /** The token of the last registration or refresh, if registered. */
        token: (): string | undefined => token,
        /** Every message, with how it was delivered; messages kept from before the first listener come first. */
        onMessage: (listener: (message: PushMessage) => void): (() => void) => listen("message", listener),
        /** A tap on a push message's notification. */
        onOpened: (listener: (message: PushMessage) => void): (() => void) => listen("opened", listener),
        /**
         * The token changed: the first registration, or the service replaced it. A replacement no
         * listener heard (a new token kept while the app was not running) reaches the first
         * listener added after it.
         */
        onToken(listener: (token: string) => void): () => void {
          if (typeof listener !== "function") throw new TypeError("push.onToken needs a function");
          tokenListeners.add(listener);
          const unheard = unheardToken;
          unheardToken = undefined;
          if (unheard !== undefined) {
            try { listener(unheard); } catch (error) { queueMicrotask(() => { throw error; }); }
          }
          return () => { tokenListeners.delete(listener); };
        },
      };
    },
  });
}

/** The platform's push service: FCM on Android, WNS on Windows (packaged apps). */
const push = createPushPlugin();
export default push;
