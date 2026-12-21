import { openLibrary, ownLibraryPath } from "./bridge/binding";
import { openPluginLibrary, type PluginLibrary } from "./plugins/ffi";
import { threadsafeCallback, type ThreadsafeCallback } from "./threadsafe";

/** Another app's media session (Windows Global System Media Transport Controls, an MPRIS player on Linux). */
export interface ExternalMediaSession {
  /**
   * The app's AppUserModelID on Windows (`Spotify.exe`, `Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic`);
   * on Linux its MPRIS bus name after `org.mpris.MediaPlayer2.` (`spotify`, `firefox.instance_1_42`).
   */
  appId: string;
  title: string;
  /** Linux: the track's artists, joined with ", ". */
  artist?: string;
  album?: string;
  /** The thumbnail the app published (PNG or JPEG bytes), base64. Linux: a `file://` art URL's file. */
  artwork?: string;
  playing: boolean;
  /** Seconds from the start of the track. */
  position?: number;
  /** Seconds. */
  duration?: number;
  /** The session Windows routes media keys to. MPRIS names none: always false on Linux. */
  current: boolean;
}

/** The platforms with other apps' media sessions. */
const hasSessions = (): boolean => process.platform === "win32" || process.platform === "linux";

export type SystemMediaSessionAction = "play" | "pause" | "toggle" | "next" | "previous";

/** The FFI's action codes (native/src/media_sessions.rs `MediaAction::from_code`). */
const ACTIONS: Record<SystemMediaSessionAction, number> = { play: 0, pause: 1, toggle: 2, next: 3, previous: 4 };

type Library = ReturnType<typeof openLibrary>;

let opened: Library | undefined;
/** Tarve's library, opened once and kept: every read goes through it, on Bun, Node.js and txiki.js alike. */
function withLibrary<T>(use: (library: Library) => T): T {
  opened ??= openLibrary(ownLibraryPath("systemMediaSessions"));
  return use(opened);
}

const WATCH_SYMBOLS = {
  tarve_media_sessions_watch: { args: ["u64"], returns: "i32" },
  tarve_media_sessions_unwatch: { args: [], returns: "i32" },
} as const;
let watchLibrary: PluginLibrary<typeof WATCH_SYMBOLS> | undefined;

const REQUEST_SYMBOLS = {
  tarve_media_sessions_request: { args: ["u32", "buffer", "u32", "u64"], returns: "i32" },
  tarve_media_sessions_answer: { args: ["u32", "buffer", "u32"], returns: "i32" },
} as const;
type RequestSymbols = PluginLibrary<typeof REQUEST_SYMBOLS>["symbols"];
/** `tarve_media_sessions_request`'s action that lists the sessions. */
const LIST = 255;
let requestLibrary: PluginLibrary<typeof REQUEST_SYMBOLS> | undefined;
/** Requests native runs, by id, and the one callback that says each is answered (open while any runs). */
const requests = new Map<number, () => void>();
let answered: ThreadsafeCallback | undefined;

/**
 * Runs `action` (`LIST`, or an action code for `appId`) on a native thread: another app that
 * does not answer (an MPRIS player holds a D-Bus call for 25 s) holds no frame here. The answer's
 * JSON text.
 */
async function request(action: number, appId: string, call: string): Promise<string> {
  requestLibrary ??= openPluginLibrary(ownLibraryPath(call), REQUEST_SYMBOLS, call);
  const callback = answered ??= threadsafeCallback((id: bigint) => {
    const done = requests.get(Number(id));
    requests.delete(Number(id));
    if (!requests.size) closeAnswered();
    done?.();
  }, { args: ["u64"] });
  const id = new TextEncoder().encode(appId);
  const handle = requestLibrary.symbols.tarve_media_sessions_request(action, id, id.length, callback.pointer);
  if (handle < 0) {
    if (!requests.size) closeAnswered();
    throw withLibrary(library => failure(library, call));
  }
  await new Promise<void>(resolve => requests.set(handle, resolve));
  return readAnswer(requestLibrary.symbols, handle, () => withLibrary(library => failure(library, call)));
}

function closeAnswered(): void {
  answered?.close();
  answered = undefined;
}

/** Request `id`'s answer through `symbols` (the native library, or a stand-in in tests). */
export function readAnswer(symbols: RequestSymbols, id: number, failed: () => Error): string {
  return readText((buffer, capacity) => symbols.tarve_media_sessions_answer(id, buffer, capacity), failed);
}

/** Text a native call writes into a buffer: below -1 it asks again with the capacity it says (it kept the text). */
function readText(read: (buffer: Uint8Array, capacity: number) => number, failed: () => Error): string {
  let buffer = new Uint8Array(256 * 1024);
  let length = read(buffer, buffer.length);
  if (length < -1) {
    buffer = new Uint8Array(-length);
    length = read(buffer, buffer.length);
  }
  if (length < 0) throw failed();
  return new TextDecoder().decode(buffer.subarray(0, length));
}

type SessionsListener = (sessions: ExternalMediaSession[]) => void;
const listeners = new Set<SessionsListener>();
/** The native watch, while anyone listens: its change callback and the last version delivered. */
let watching: { callback: ThreadsafeCallback; version: bigint } | undefined;

function deliver(to: Iterable<SessionsListener>): void {
  let sessions: ExternalMediaSession[];
  try {
    sessions = withLibrary(readMediaSessions);
  } catch (error) {
    console.error("[tarve] onSystemMediaSessionsChange", error);
    return;
  }
  for (const listener of [...to]) {
    if (!listeners.has(listener)) continue;
    try { listener(sessions); } catch (error) { console.error("[tarve] onSystemMediaSessionsChange", error); }
  }
}

function startWatching(): void {
  const callback = threadsafeCallback((version: bigint) => {
    // Several changes queued while JavaScript was busy: the list read now already has the last one.
    if (!watching || version <= watching.version) return;
    watching.version = version;
    deliver(listeners);
  }, { args: ["u64"] });
  watchLibrary ??= openPluginLibrary(ownLibraryPath("onSystemMediaSessionsChange"), WATCH_SYMBOLS, "onSystemMediaSessionsChange");
  watching = { callback, version: 0n };
  if (watchLibrary.symbols.tarve_media_sessions_watch(callback.pointer) < 0) {
    watching = undefined;
    callback.close();
    throw withLibrary(library => failure(library, "onSystemMediaSessionsChange"));
  }
}

function stopWatching(): void {
  if (!watching) return;
  const { callback } = watching;
  watching = undefined;
  watchLibrary?.symbols.tarve_media_sessions_unwatch();
  callback.close();
}

function failure(library: Library, call: string): Error {
  const buffer = new Uint8Array(4096);
  const length = library.symbols.tarve_last_error(buffer, buffer.length);
  return new Error(`${call}: ${new TextDecoder().decode(buffer.subarray(0, Math.max(0, length))) || "native call failed"}`);
}

/** The list a watch keeps, read through `library` (the native library, or a stand-in in tests). */
export function readMediaSessions(library: Library): ExternalMediaSession[] {
  const list = library.symbols.tarve_media_sessions;
  if (!list) throw new Error("tarve_media_sessions is missing from the native library");
  return JSON.parse(readText(list, () => failure(library, "systemMediaSessions"))) as ExternalMediaSession[];
}

function checkAction(appId: string, action: SystemMediaSessionAction): void {
  if (!Object.hasOwn(ACTIONS, action)) throw new TypeError(`controlSystemMediaSession: unknown action ${String(action)}`);
  if (typeof appId !== "string" || appId.length === 0) throw new TypeError("controlSystemMediaSession: appId must be a non-empty string");
}

/**
 * The media sessions of every app on the system (what each one plays, whether it is playing),
 * the one media keys reach marked `current`: Windows' sessions, the MPRIS players of Linux's
 * session bus (none without a bus). Resolves `[]` on macOS and Android.
 */
export async function systemMediaSessions(): Promise<ExternalMediaSession[]> {
  if (!hasSessions()) return [];
  // While onSystemMediaSessionsChange listens, this reads the list it keeps: no call into the system.
  if (watching && watching.version > 0n) return withLibrary(readMediaSessions);
  return JSON.parse(await request(LIST, "", "systemMediaSessions")) as ExternalMediaSession[];
}

/**
 * Asks another app's media session (by `appId`, as `systemMediaSessions()` lists it) to play,
 * pause, toggle, or skip to the next or previous track. Resolves whether the app accepted:
 * false when it refused, says it cannot (an MPRIS player's `CanGoNext`…) or no session has that
 * id, and always false on macOS and Android.
 */
export async function controlSystemMediaSession(appId: string, action: SystemMediaSessionAction): Promise<boolean> {
  checkAction(appId, action);
  if (!hasSessions()) return false;
  return await request(ACTIONS[action], appId, "controlSystemMediaSession") === "true";
}

/**
 * Calls `listener` with every app's media sessions now and whenever they change: an app starts or
 * stops playing, the current session, the track, the play state or the timeline (a seek, a new
 * position the app published). System events, not polling (Windows' session events; on Linux
 * MPRIS players coming and going, their property changes and seeks): one native thread follows
 * them, and a burst of events gives one call. While anyone listens, `systemMediaSessions()`
 * answers from the same list without asking the system. Returns the unsubscribe function; the
 * watch stops with the last listener. On macOS and Android the listener gets `[]` once.
 *
 * `position` is where the track was when the app last published its timeline (apps do so on
 * seeks and every few seconds, not continuously): advance it while `playing`.
 */
export function onSystemMediaSessionsChange(listener: (sessions: ExternalMediaSession[]) => void): () => void {
  if (typeof listener !== "function") throw new TypeError("onSystemMediaSessionsChange: listener must be a function");
  if (!hasSessions()) {
    let active = true;
    queueMicrotask(() => { if (active) listener([]); });
    return () => { active = false; };
  }
  const subscriber: SessionsListener = sessions => listener(sessions);
  listeners.add(subscriber);
  if (!watching) {
    try {
      startWatching();
    } catch (error) {
      listeners.delete(subscriber);
      throw error;
    }
  }
  // Its first list: the kept one once the watch published one; else the watch's first publish
  // reaches every listener.
  if (watching && watching.version > 0n) queueMicrotask(() => deliver([subscriber]));
  return () => {
    if (!listeners.delete(subscriber)) return;
    if (!listeners.size) stopWatching();
  };
}

