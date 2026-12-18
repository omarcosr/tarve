import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join } from "node:path";
import { runtimeAppMetadata } from "./app-metadata";
import type { WindowOptions } from "./protocol";

/** A window's restored bounds (logical px: outer position, client size) and whether it was maximized. */
export interface SavedWindowState {
  x: number; y: number; width: number; height: number; maximized: boolean;
  /** `x`/`y` are physical screen px (states saved before this were logical). */
  physical?: boolean;
}

/**
 * Where the app keeps per-user settings, Tarve's own (window-state.json, secure-store/, logs/)
 * among them: %APPDATA%, ~/Library/Application Support or $XDG_CONFIG_HOME (if absolute, else
 * ~/.config), in a folder named by `createApp`'s `appIdentity.id`, else package.json
 * `tarve.appId`, its name or the script's. `app` names another: an app given an `appIdentity`
 * finds its earlier folder at `appConfigDirectory(<tarve.appId or name>)`.
 */
export function appConfigDirectory(app = appName()): string {
  const home = homedir();
  const xdg = process.env.XDG_CONFIG_HOME;
  const base = process.platform === "win32"
    ? process.env.APPDATA || join(home, "AppData", "Roaming")
    : process.platform === "darwin"
      ? join(home, "Library", "Application Support")
      : xdg && isAbsolute(xdg) ? xdg : join(home, ".config");
  return join(base, appDirectoryName(app));
}

/** The app's name as a folder name: `createApp`'s `appIdentity.id`, else package.json `tarve.appId`, its name or the script's. */
export function appDirectoryName(app = appName()): string {
  return app.replace(/[<>:"/\\|?*\x00-\x1f]/g, "_");
}

let identity: string | undefined;

function appName(): string {
  const metadata = runtimeAppMetadata();
  const script = basename(process.argv[1] ?? process.execPath).replace(/\.[^.]+$/, "");
  return identity ?? metadata.appId ?? metadata.name ?? script;
}

/** What Tarve keeps in the app's config folder. */
type TarveFile = "window-state.json" | "secure-store" | "logs";

/**
 * Tarve's files that move to the identity's folder, each only when its content is Tarve's: the
 * package's folder may be another program's, with files of the same names. Crash logs stay.
 */
const MOVING: [TarveFile, (path: string) => boolean][] = [
  ["window-state.json", path => {
    const raw: unknown = JSON.parse(readFileSync(path, "utf8"));
    return !!raw && typeof raw === "object" && !Array.isArray(raw) && Object.values(raw).every(valid);
  }],
  ["secure-store", path => statSync(path).isDirectory() && readdirSync(path).every(entry => entry.endsWith(".sealed"))],
];

/** Tarve's files that could not move to the identity's folder this launch, where they stay. */
const stayed = new Map<TarveFile, string>();

/** Where Tarve keeps `name`: in `appConfigDirectory()`, or where it stays until it can move there. */
export function tarveFile(name: TarveFile): string {
  return stayed.get(name) ?? join(appConfigDirectory(), name);
}

/**
 * Names the app's folders after `createApp`'s `appIdentity.id` (undefined: after the package).
 * Tarve kept its files (window-state.json, secure-store/, logs/) under the package's name
 * (`tarve.appId` or its name) before: its window state and secure store move to the new folder
 * while that one lacks them and their content is Tarve's (crash logs stay). The
 * package's folder itself, and anything else in it, stays: it may be another program's, and the
 * app moves its own files from `appConfigDirectory(<tarve.appId or name>)` itself. A file that
 * cannot move is used where it is and tried again next launch. A folder named after the script
 * is no app's own and nothing moves from it.
 */
export function useAppIdentity(id: string | undefined, metadata = runtimeAppMetadata()): void {
  identity = id || undefined;
  stayed.clear();
  const named = metadata.appId ?? metadata.name;
  if (!identity || !named) return;
  const before = appConfigDirectory(named);
  const after = appConfigDirectory(identity);
  if (before === after) return;
  for (const [name, isTarves] of MOVING) {
    const from = join(before, name);
    if (!existsSync(from) || existsSync(join(after, name))) continue;
    try {
      if (!isTarves(from)) continue;
    } catch {
      continue;
    }
    try {
      mkdirSync(after, { recursive: true });
      renameSync(from, join(after, name));
    } catch (error) {
      stayed.set(name, from);
      console.error(`[tarve] ${from} stays there until it can move to ${after}`, error);
    }
  }
}

function valid(state: unknown): state is SavedWindowState {
  const s = state as SavedWindowState;
  return !!s && [s.x, s.y, s.width, s.height].every(n => typeof n === "number" && Number.isFinite(n) && Math.abs(n) < 32_768)
    && s.width > 0 && s.height > 0 && typeof s.maximized === "boolean" && (s.physical === undefined || typeof s.physical === "boolean");
}

/** Saved states by window key, in `<config>/window-state.json`. */
export class WindowStateStore {
  private states: Record<string, SavedWindowState> | undefined;
  private timer: ReturnType<typeof setTimeout> | undefined;
  constructor(readonly path = tarveFile("window-state.json")) {}

  private load(): Record<string, SavedWindowState> {
    if (this.states) return this.states;
    this.states = {};
    try {
      if (existsSync(this.path)) {
        const raw = JSON.parse(readFileSync(this.path, "utf8")) as Record<string, unknown>;
        for (const [key, value] of Object.entries(raw)) if (valid(value)) this.states[key] = value;
      }
    } catch {}
    return this.states;
  }
  get(key: string): SavedWindowState | undefined {
    return this.load()[key];
  }
  /** Records a state; written after a short pause (or on `flush`), as moves come in bursts. */
  set(key: string, state: SavedWindowState): void {
    if (!valid(state)) return;
    this.load()[key] = state;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.flush(), 400);
    (this.timer as { unref?: () => void }).unref?.();
  }
  flush(): void {
    if (this.timer === undefined) return;
    clearTimeout(this.timer);
    this.timer = undefined;
    try {
      mkdirSync(dirname(this.path), { recursive: true });
      const temporary = `${this.path}.${process.pid}.tmp`;
      writeFileSync(temporary, JSON.stringify(this.states ?? {}, null, 2));
      renameSync(temporary, this.path);
    } catch (error) {
      console.error("[tarve] could not save the window state", error);
    }
  }
}

let shared: WindowStateStore | undefined;
export function windowStateStore(): WindowStateStore {
  return shared ??= new WindowStateStore();
}

/** The window options with a saved state applied: size (kept within the minimum), position and maximized. */
export function applySavedState(window: WindowOptions, saved: SavedWindowState | undefined): WindowOptions {
  const next: WindowOptions = { ...window, reportWindowState: true };
  if (!saved || window.desktopWidget) return next;
  return {
    ...next,
    width: Math.max(saved.width, window.minWidth),
    height: Math.max(saved.height, window.minHeight),
    position: { x: saved.x, y: saved.y, ...(saved.physical ? { physical: true } : {}) },
    ...(saved.maximized ? { maximized: true } : {}),
  };
}
