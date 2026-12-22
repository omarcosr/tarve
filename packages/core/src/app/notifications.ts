// `app.notify` and `app.cancelNotification`: notifications shown now, at a time or at a place,
// and the onClick handlers their `notificationClick` events run.
import { isAbsolute } from "node:path";
import { launchCommand } from "../associations";
import type { NativeCommand, PermissionState } from "../protocol";
import type { NotificationClick, NotifyOptions, NotifyResult } from "./types";

export interface NotificationsOptions {
  /** Sends a command unless the app has ended. */
  send(command: NativeCommand): void;
  permissions(action: "request", names: readonly string[]): Promise<Record<string, PermissionState>>;
}

export interface Notifications {
  notify(options: NotifyOptions): NotifyResult;
  cancel(id: string): void;
  /** The handler a `notificationClick` runs (forgotten once taken). */
  click(id: string | undefined): (() => void) | undefined;
  /** Adds an `onNotificationClick` listener; returns its removal. */
  listen(listener: (click: NotificationClick) => void): () => void;
  /** The listeners a click runs. */
  listeners(): readonly ((click: NotificationClick) => void)[];
  /** Desktop timers die with the app; Android alarms and proximity alerts stay armed. */
  dispose(): void;
}

type NotifyCommand = Extract<NativeCommand, { type: "notify" }>;

/** An absolute path as native reads one: on Windows with a drive or a UNC share (`\a` is relative to the current drive). */
const absolutePath = (path: string): boolean => isAbsolute(path) && (process.platform !== "win32" || /^([A-Za-z]:[\\/]|[\\/]{2}[^\\/])/.test(path));

/** The `notify` command for `options`, validated as native and the Go host validate it. */
export function notifyCommand(id: string, { title, body = "", image, silent, tag, group, args }: NotifyOptions): NotifyCommand {
  if (image !== undefined && (typeof image !== "string" || !absolutePath(image))) throw new TypeError("notify image must be an absolute path");
  for (const [name, value] of [["tag", tag], ["group", group]] as const) {
    if (value !== undefined && (typeof value !== "string" || !value || value.length > 64)) throw new TypeError(`notify ${name} must be 1-64 characters`);
  }
  if (args !== undefined && typeof args !== "string") throw new TypeError("notify args must be a string");
  return {
    type: "notify", title, body, id,
    ...image !== undefined ? { image } : {},
    ...silent ? { silent: true } : {},
    ...tag !== undefined ? { tag } : {},
    ...group !== undefined ? { group } : {},
    ...args !== undefined ? { args } : {},
    // What Windows runs for a click once the app has exited.
    ...process.platform === "win32" ? { launch: launchCommand() } : {},
  };
}

export function createNotifications({ send, permissions }: NotificationsOptions): Notifications {
  /** onClick by notification id; the newest one answers a click without an id (the Windows tray balloon). */
  const clicks = new Map<string, () => void>();
  let lastClick: (() => void) | undefined;
  let count = 0;
  // Automatic ids also name the run: a click on a notification an ended run showed (Android keeps
  // them, Windows its toasts) starts a later run, whose count starts again, with that id.
  const run = crypto.randomUUID().slice(0, 8);
  const scheduled = new Map<string, ReturnType<typeof setTimeout>>();
  /** Android: the alarms and proximity alerts waiting for their permission prompt, by id. */
  const alarms = new Map<string, object>();
  let clickListeners: ((click: NotificationClick) => void)[] = [];

  return {
    notify(options) {
      const { title, body = "", onClick, id: name, at, place } = options;
      if (!title) throw new TypeError("notify requires a title");
      if (name !== undefined && (typeof name !== "string" || !name)) throw new TypeError("notify id must be a non-empty string");
      const when = at instanceof Date ? at.getTime() : at;
      if (when !== undefined && !Number.isFinite(when)) throw new RangeError("notify at must be a Date or epoch milliseconds");
      if (place && (!Number.isFinite(place.latitude) || !Number.isFinite(place.longitude) || Math.abs(place.latitude) > 90 || Math.abs(place.longitude) > 180)) throw new RangeError("notify place needs a latitude and longitude");
      const radius = place?.radius ?? 150;
      if (place && (!Number.isFinite(radius) || radius <= 0)) throw new RangeError("notify place radius must be a positive number of metres");
      const id = name ?? `n${++count}-${run}`;
      const command = notifyCommand(id, options);
      lastClick = onClick;
      if (onClick) {
        clicks.set(id, onClick);
        // Unclicked notifications are dismissed eventually: keep the newest 100 handlers.
        if (clicks.size > 100) clicks.delete(clicks.keys().next().value!);
      } else {
        clicks.delete(id);
      }
      clearTimeout(scheduled.get(id));
      scheduled.delete(id);
      alarms.delete(id);
      // An alarm outlives the run that armed it, and stays armed while a permission prompt is
      // open; automatic ids name their run, so only an id the app named can have one.
      if (process.platform === "android" && name !== undefined) send({ type: "scheduleNotification", action: "cancel", id });
      if (when === undefined && !place) {
        send(command);
        return { supported: true };
      }
      if (process.platform === "android") {
        const command: NativeCommand = { type: "scheduleNotification", action: "set", id, title, body, ...when !== undefined ? { at: when } : {}, ...place ? { place: { latitude: place.latitude, longitude: place.longitude, radius, leave: !!place.leave } } : {} };
        const names = place ? ["POST_NOTIFICATIONS", "ACCESS_FINE_LOCATION", "ACCESS_BACKGROUND_LOCATION"] : ["POST_NOTIFICATIONS"];
        const alarm = {};
        alarms.set(id, alarm);
        // Ask first; the alarm or proximity alert is armed either way and shows once allowed,
        // unless a later notify or cancel of the id came while the prompt was open.
        void permissions("request", names).catch(() => undefined).then(() => {
          if (alarms.get(id) !== alarm) return;
          alarms.delete(id);
          send(command);
        });
        return { supported: true };
      }
      if (place) return { supported: false };
      // Desktops: a timer while the app runs (setTimeout caps at ~24.8 days, so wait in steps).
      const arm = () => {
        const left = when! - Date.now();
        scheduled.set(id, setTimeout(() => {
          if (left > 2_000_000_000) return arm();
          scheduled.delete(id);
          send(command);
        }, Math.max(0, Math.min(left, 2_000_000_000))));
      };
      arm();
      return { supported: true };
    },

    cancel(id) {
      clearTimeout(scheduled.get(id));
      scheduled.delete(id);
      alarms.delete(id);
      clicks.delete(id);
      if (process.platform === "android") send({ type: "scheduleNotification", action: "cancel", id });
    },

    click(id) {
      if (id === undefined) return lastClick;
      const handler = clicks.get(id);
      clicks.delete(id);
      return handler;
    },

    listen(listener) {
      clickListeners = [...clickListeners, listener];
      return () => { clickListeners = clickListeners.filter(item => item !== listener); };
    },

    listeners: () => clickListeners,

    dispose() {
      for (const timer of scheduled.values()) clearTimeout(timer);
      scheduled.clear();
    },
  };
}
