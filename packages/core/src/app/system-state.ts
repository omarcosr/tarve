// The system's state an app follows (power, battery, network, memory pressure, the locale, the
// monitors) and what it asks of the system (start at login, keeping it awake). Native follows a
// topic only while a listener is subscribed (`systemWatch`): an app that listens to none has no
// OS watch, thread or timer running for it.
import { basename } from "node:path";
import type { NativeCommand, NativeEvent, SystemTopic } from "../protocol";
import { launchCommand } from "../associations";
import { runtimeAppMetadata, type RuntimeAppMetadata } from "../app-metadata";
import { setupAppId } from "../install-record";

export type { SystemTopic } from "../protocol";

/** Where the platform (or this system) has no such source: why. */
export interface SystemUnsupported { supported: false; error: string }

/** On battery (DC power) or on AC; `onBattery: null` where the system does not tell. */
export type PowerState = { supported: true; onBattery: boolean | null } | SystemUnsupported;
/** A power change: `event` when the system is about to suspend (`"suspend"`) or has resumed (`"resume"`). */
export type PowerChange = PowerState & { event?: "suspend" | "resume" };
/**
 * The battery, as the DOM Battery Status API has it: `level` 0–1, `charging` while on external power,
 * `chargingTime` seconds until full (0 when full), `dischargingTime` seconds until empty, null where the
 * system has no estimate. `present: false` without a battery (then `charging` is true on mains).
 */
export type BatteryStatus = {
  supported: true; present: boolean; level: number | null; charging: boolean;
  chargingTime: number | null; dischargingTime: number | null;
} | SystemUnsupported;
/** `online`: the system reports internet access; `metered`: the connection costs by use, null where the system does not tell. */
export type NetworkStatus = { supported: true; online: boolean; metered: boolean | null } | SystemUnsupported;
/** Memory is low (`low: true`, free what can be freed), or no longer is. */
export type MemoryPressure = { supported: true; low: boolean } | SystemUnsupported;
/**
 * The user's languages (preferred first) and regional formats, as BCP 47 tags: `formatLocale` is the
 * locale the formats follow, `region` the user's country (ISO 3166). The patterns are the system's,
 * with the user's own changes, in Unicode (CLDR) date pattern syntax (`dd/MM/y`, `HH:mm`); `longDate`
 * is null where the system has none (Linux). `firstDayOfWeek`: 1 Monday … 7 Sunday. `currency` is ISO 4217.
 */
export type SystemLocale = {
  supported: true; languages: string[]; formatLocale: string; region: string | null;
  shortDate: string; longDate: string | null; shortTime: string; longTime: string; hour12: boolean; firstDayOfWeek: number;
  decimalSeparator: string; groupSeparator: string; currency: string | null; currencySymbol: string;
} | SystemUnsupported;

export interface StartAtLoginOptions {
  /**
   * Names the entry: the Windows Run value (the one the setup writes), the Linux autostart file
   * `<id>.desktop` (the name the packages give the desktop entry, whose name and icon it keeps).
   * Default: package.json `tarve.appId`, else what the setup and the packages derive (on Windows
   * from the app name, else from the executable's or script's name; the executable's name on Linux).
   */
  id?: string;
  /** Arguments the app starts with at sign-in (`["--hidden"]`). */
  args?: readonly string[];
  /** What runs, in place of this executable (and its script under a runtime). */
  command?: readonly string[];
}
/** Whether the system starts the app at sign-in now; `error` when the change asked for could not be made. */
export interface StartAtLoginResult { supported: boolean; enabled: boolean; error?: string }

export interface KeepAwakeOptions {
  /** Keep the screen on too (a video, a presentation); otherwise only the system stays awake. */
  display?: boolean;
  /** Why, where the system lists what keeps it awake (Linux inhibitors). */
  reason?: string;
}
export interface KeepAwakeResult { supported: boolean; error?: string }
/** A hold on the system staying awake: every hold of the app counts until its `release()`. */
export interface KeepAwakeHold {
  readonly result: Promise<KeepAwakeResult>;
  release(): Promise<void>;
}

export interface SystemStateOptions {
  request(command: NativeCommand & { requestId: string }, timeoutMs: number | null): Promise<NativeEvent>;
  send(command: NativeCommand): void;
  report(error: unknown, event: string): void;
}

type Listener = (value: never) => void;
type Read = Exclude<SystemTopic, "memory" | "screens">;

const unsupported = (event: { error?: string }): SystemUnsupported => ({ supported: false, error: event.error ?? "not supported" });

/** A native topic event as its public value, or undefined for an event of no topic. */
function valueOf(event: NativeEvent): [SystemTopic, unknown] | undefined {
  switch (event.type) {
    case "power":
      return ["power", event.supported ? { supported: true, onBattery: event.onBattery ?? null } : unsupported(event)];
    case "battery":
      return ["battery", event.supported ? {
        supported: true, present: event.present ?? false, level: event.level ?? null, charging: event.charging ?? false,
        chargingTime: event.chargingTime ?? null, dischargingTime: event.dischargingTime ?? null,
      } : unsupported(event)];
    case "network":
      return ["network", event.supported ? { supported: true, online: event.online ?? false, metered: event.metered ?? null } : unsupported(event)];
    case "memoryPressure":
      return ["memory", event.supported ? { supported: true, low: event.low } : unsupported(event)];
    case "locale":
      return ["locale", event.supported ? {
        supported: true, languages: event.languages ?? [], formatLocale: event.formatLocale ?? "", region: event.region ?? null,
        shortDate: event.shortDate ?? "", longDate: event.longDate ?? null, shortTime: event.shortTime ?? "", longTime: event.longTime ?? "",
        hour12: event.hour12 ?? false, firstDayOfWeek: event.firstDayOfWeek ?? 1,
        decimalSeparator: event.decimalSeparator ?? "", groupSeparator: event.groupSeparator ?? "",
        currency: event.currency ?? null, currencySymbol: event.currencySymbol ?? "",
      } : unsupported(event)];
    default:
      return undefined;
  }
}

/** The entry's id the packages write (see `StartAtLoginOptions.id`) for an app of `metadata` launched by `command`. */
export function defaultLoginId(metadata: RuntimeAppMetadata, command: readonly string[], platform: NodeJS.Platform): string {
  if (metadata.appId) return metadata.appId;
  if (platform === "win32" && metadata.name) return setupAppId(metadata.name);
  const file = basename(command.at(-1) ?? "TarveApp");
  // A script under a runtime, or a Windows executable: its name without the extension.
  const name = command.length > 1 || platform === "win32" ? file.replace(/\.[^.]+$/, "") : file;
  // The setup names an app package.json does not name after its entry, by the same rule.
  return platform === "win32" ? setupAppId(name) : name;
}

const ID = /^[^\\/\0]{1,128}$/;

export function createSystemState({ request, send, report }: SystemStateOptions) {
  const listeners = new Map<SystemTopic, Set<Listener>>();
  /** The last state of each topic native follows: a new listener of one gets it at once. */
  const last = new Map<SystemTopic, unknown>();
  /** The topics native follows, as last sent. */
  let watched: SystemTopic[] = [];
  let syncQueued = false;
  let disposed = false;
  const holds = new Map<object, Required<KeepAwakeOptions>>();

  /** `onScreensChange` has listeners (app.ts keeps them). */
  let screens = false;

  function topics(): SystemTopic[] {
    const followed = [...listeners].filter(([, set]) => set.size > 0).map(([topic]) => topic);
    return (screens ? [...followed, "screens" as const] : followed).sort();
  }

  // Coalesced, and after the bridge started: a listener added during the first render is followed too.
  function syncWatch(): void {
    if (syncQueued) return;
    syncQueued = true;
    queueMicrotask(() => {
      syncQueued = false;
      if (disposed) return;
      const now = topics();
      if (now.join() === watched.join()) return;
      watched = now;
      // A topic native stops following reports afresh once followed again.
      for (const topic of last.keys()) if (!now.includes(topic)) last.delete(topic);
      try { send({ type: "systemWatch", topics: now }); } catch (error) { report(error, "systemWatch"); }
    });
  }

  function subscribe<T>(topic: SystemTopic, listener: (value: T) => void, name: string): () => void {
    if (typeof listener !== "function") throw new TypeError(`${name}: listener must be a function`);
    const entry = (value: T) => listener(value);
    let set = listeners.get(topic);
    if (!set) listeners.set(topic, set = new Set());
    set.add(entry as Listener);
    if (last.has(topic)) {
      const value = last.get(topic) as T;
      queueMicrotask(() => {
        if (!set.has(entry as Listener)) return;
        try { entry(value); } catch (error) { report(error, name); }
      });
    }
    syncWatch();
    return () => {
      if (!set.delete(entry as Listener)) return;
      syncWatch();
    };
  }

  async function read<T>(topic: Read): Promise<T> {
    const event = await request({ type: "systemState", requestId: crypto.randomUUID(), topic }, 15_000);
    const value = valueOf(event);
    if (!value || value[0] !== topic) throw new Error(`Unexpected native ${topic} response`);
    return value[1] as T;
  }

  async function login(enabled: boolean | undefined, options: StartAtLoginOptions = {}): Promise<StartAtLoginResult> {
    const id = options.id ?? defaultLoginId(runtimeAppMetadata(), launchCommand(), process.platform);
    if (typeof id !== "string" || !ID.test(id)) throw new TypeError("startAtLogin id must be 1-128 characters without slashes");
    for (const name of ["args", "command"] as const) {
      const list = options[name];
      if (list !== undefined && (!Array.isArray(list) || list.some(part => typeof part !== "string"))) throw new TypeError(`startAtLogin ${name} must be an array of strings`);
    }
    if (options.command !== undefined && !options.command.length) throw new TypeError("startAtLogin command must name what runs");
    const command = [...(options.command ?? launchCommand()), ...(options.args ?? [])];
    const event = await request({
      type: "startAtLogin", requestId: crypto.randomUUID(), id, name: runtimeAppMetadata().name ?? id,
      ...(enabled === undefined ? {} : { enabled, command }),
    }, 30_000);
    if (event.type !== "startAtLogin") throw new Error("Unexpected native startAtLogin response");
    return { supported: event.supported, enabled: event.enabled, ...(event.error ? { error: event.error } : {}) };
  }

  async function syncAwake(): Promise<KeepAwakeResult> {
    const all = [...holds.values()];
    const display = all.some(hold => hold.display);
    const reason = all.findLast(hold => hold.reason)?.reason ?? "";
    const event = await request({
      type: "keepAwake", requestId: crypto.randomUUID(), system: all.length > 0, display,
      name: runtimeAppMetadata().name ?? "", reason,
    }, 15_000);
    if (event.type !== "keepAwake") throw new Error("Unexpected native keepAwake response");
    return { supported: event.supported, ...(event.error ? { error: event.error } : {}) };
  }

  return {
    startAtLogin: (options?: StartAtLoginOptions) => login(undefined, options),
    setStartAtLogin(enabled: boolean, options?: StartAtLoginOptions): Promise<StartAtLoginResult> {
      if (typeof enabled !== "boolean") return Promise.reject(new TypeError("setStartAtLogin needs true or false"));
      return login(enabled, options);
    },
    keepAwake(options: KeepAwakeOptions = {}): KeepAwakeHold {
      if (options.reason !== undefined && typeof options.reason !== "string") throw new TypeError("keepAwake reason must be a string");
      const hold = {};
      holds.set(hold, { display: options.display === true, reason: options.reason ?? "" });
      let released = false;
      return {
        result: syncAwake(),
        async release() {
          if (released) return;
          released = true;
          holds.delete(hold);
          // Closing the app released every hold already.
          if (disposed) return;
          await syncAwake().catch((error: unknown) => { if (!disposed) report(error, "keepAwake"); });
        },
      };
    },
    power: () => read<PowerState>("power"),
    battery: () => read<BatteryStatus>("battery"),
    network: () => read<NetworkStatus>("network"),
    locale: () => read<SystemLocale>("locale"),
    onPowerChange: (listener: (state: PowerChange) => void) => subscribe("power", listener, "onPowerChange"),
    onBatteryChange: (listener: (state: BatteryStatus) => void) => subscribe("battery", listener, "onBatteryChange"),
    onNetworkChange: (listener: (state: NetworkStatus) => void) => subscribe("network", listener, "onNetworkChange"),
    onMemoryPressure: (listener: (state: MemoryPressure) => void) => subscribe("memory", listener, "onMemoryPressure"),
    onLocaleChange: (listener: (locale: SystemLocale) => void) => subscribe("locale", listener, "onLocaleChange"),
    /** Whether `onScreensChange` has listeners: Linux follows the monitors only then. */
    followScreens(follow: boolean): void {
      screens = follow;
      syncWatch();
    },
    /** Delivers a followed topic's event to its listeners (answers to reads carry a `requestId` and are the reads'). */
    dispatch(event: NativeEvent): void {
      if ("requestId" in event && event.requestId !== undefined) return;
      const value = valueOf(event);
      if (!value) return;
      const [topic, state] = value;
      const set = listeners.get(topic);
      if (!set?.size && !watched.includes(topic)) return;
      // Kept while native follows the topic, with or without listeners: native reports a state
      // only when it changes, so a listener added back before native stops gets it from here.
      last.set(topic, state);
      if (!set?.size) return;
      const delivered = event.type === "power" && event.event ? { ...state as object, event: event.event } : state;
      for (const listener of [...set]) {
        try { (listener as (value: unknown) => void)(delivered); } catch (error) { report(error, `${topic}Change`); }
      }
    },
    /** The app closed: native dropped its watches and holds with the window. */
    dispose(): void {
      disposed = true;
      listeners.clear();
      holds.clear();
    },
  };
}

export type SystemState = ReturnType<typeof createSystemState>;
