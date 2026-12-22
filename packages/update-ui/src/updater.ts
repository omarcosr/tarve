import { rmSync } from "node:fs";
import { join } from "node:path";
import {
  appConfigDirectory, canInstallUpdate, checkForUpdate, confirmUpdate, downloadUpdate, installUpdate, runtimeAppMetadata,
  type AppHandle, type DownloadUpdateOptions, type InstallUpdateOptions, type OpenWindowOptions, type ThemeChoice, type Update,
} from "@tarve/core";
import { DAY, HOUR, changeSettings, readSettings, type PendingInstall, type StoredSettings } from "./settings";
import { updateWindow } from "./view";

/** The longest delay setTimeout takes; a later check is reached in steps. */
const MAX_TIMER = 2_147_483_647;

/** Where the updater is; `UpdateView` shows each phase. */
export type UpdaterState =
  | { phase: "idle" }
  | { phase: "checking"; userInitiated: boolean }
  | { phase: "upToDate"; version: string }
  /** `installable` is false where this copy cannot replace itself (canInstallUpdate). */
  | { phase: "available"; update: Update; installable: boolean }
  /** Bytes of what is downloaded: the delta, or the whole executable. */
  | { phase: "downloading"; update: Update; received: number; total: number }
  /** Downloaded and checked: installs on `relaunch()` or when the app quits. `error`: the last relaunch failed. */
  | { phase: "ready"; update: Update; file: string; error?: Error }
  | { phase: "installing"; update: Update }
  /** `offline`: the update server could not be reached (no network, or the server is down). */
  | { phase: "error"; stage: "check" | "download" | "install"; error: Error; offline: boolean; update?: Update }
  | { phase: "updated"; version: string; from: string; notes?: string }
  | { phase: "rolledBack"; version: string; failed: string };

/** What became of the update the previous run installed, as this launch finds it. */
export type LaunchOutcome =
  | { kind: "updated"; version: string; from: string; notes?: string }
  /** `failed` did not start or was not confirmed, and the previous `version` was put back (installUpdate's rollback). */
  | { kind: "rolledBack"; version: string; failed: string }
  /** installUpdate threw: `version` stayed in place. */
  | { kind: "installFailed"; version: string; failed: string; error: string };

export interface UpdaterSettings {
  automaticChecks: boolean;
  /** Milliseconds between automatic checks. */
  checkInterval: number;
  /** When the last check finished (ms since the epoch), undefined before the first. */
  lastCheck: number | undefined;
  /** "Skip This Version": automatic checks do not offer it. */
  skippedVersion: string | undefined;
}

/** Time for the updater's schedule; tests pass a controlled one. */
export interface UpdaterClock {
  now(): number;
  setTimeout(callback: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

export interface UpdateWindowOptions extends OpenWindowOptions {
  /** Default "Software Update". */
  title?: string;
  width?: number;
  height?: number;
  theme?: ThemeChoice;
}

export interface UpdaterOptions {
  /** URL of the signed manifest (`latest.json`), as checkForUpdate takes it. */
  url: string;
  /** Ed25519 public key from `tarve keygen`. */
  publicKey: string;
  /** Defaults to the version `tarve build` baked in (runtimeAppMetadata().version). */
  currentVersion?: string;
  /** Shown in the window; defaults to the app's name (runtimeAppMetadata().name). */
  appName?: string;
  /** Whether automatic checks run until the user chooses (default true). */
  automaticChecks?: boolean;
  /** Time between automatic checks until the user chooses (default 24 h). */
  checkInterval?: number;
  /** After the first frame, how long the updater waits before it reads its settings and runs an overdue check (default 3 s). */
  startupDelay?: number;
  /** "Remind Me Later" keeps automatic checks from offering that version for this long (default 24 h). */
  remindLaterDelay?: number;
  /** installUpdate's rollback for "Relaunch Now"; default true on Windows and Linux, where the core supports it. */
  rollback?: InstallUpdateOptions["rollback"];
  /** Calls confirmUpdate() once the first frame is on screen (default true); false when the app confirms itself. */
  confirmUpdate?: boolean;
  /** Opens the window with the launch outcome ("updated to X", "rolled back to Y"); default true. */
  showLaunchOutcome?: boolean;
  onLaunchOutcome?: (outcome: LaunchOutcome) => void;
  /** Where the settings are kept; default `<appConfigDirectory()>/update-ui.json`. */
  settingsFile?: string;
  /** The update window: its `<Window>` title, size and theme, and `app.openWindow` options. */
  window?: UpdateWindowOptions;
  /** Passed to checkForUpdate: the release name, the platform. */
  name?: string;
  platform?: string;
  allowInsecure?: boolean;
  /** The installed executable (default `process.execPath`), for checkForUpdate, downloadUpdate, canInstallUpdate and installUpdate. */
  executable?: string;
  download?: Pick<DownloadUpdateOptions, "path" | "delta">;
  fetch?: typeof fetch;
  clock?: UpdaterClock;
}

/** What the updater needs of `createApp(...)`'s handle. */
export type UpdaterApp = Pick<AppHandle, "ready" | "closed" | "openWindow" | "relaunch" | "onQuitRequest" | "reportError">;

/** "Check for Updates…" for `app.menuBar`, `<AppMenuBar>`, a tray or popup menu. */
export interface UpdateMenuItem {
  id: string;
  label: string;
  accelerator?: string;
  onSelect: () => void;
}

export interface Updater {
  readonly state: UpdaterState;
  readonly settings: UpdaterSettings;
  readonly currentVersion: string | undefined;
  readonly appName: string;
  readonly launchOutcome: LaunchOutcome | undefined;
  /** The update window while it is open. */
  readonly window: AppHandle | undefined;
  /** Schedules automatic checks after the app's first frame and installs a downloaded update when it quits; returns what detaches it. */
  attach(app: UpdaterApp): () => void;
  /** The "Check for Updates…" action: shows the window and the result. */
  checkForUpdates(): Promise<void>;
  /** Downloads the offered update (with progress), then it is ready to install. */
  install(): Promise<void>;
  /** Stops a check or a download. */
  cancel(): void;
  skipVersion(): void;
  remindLater(): void;
  /** Quits the app (asking `onQuitRequest`), installs the downloaded update and starts the new version; false when the app stays. */
  relaunch(): boolean;
  /** Closes the window: the downloaded update installs when the app quits or relaunches. */
  installOnQuit(): void;
  /** Tries a failed check or download again. */
  retry(): Promise<void>;
  /** Closes the window, as its close button does. */
  dismiss(): void;
  showWindow(): void;
  setAutomaticChecks(enabled: boolean): void;
  setCheckInterval(ms: number): void;
  menuItem(options?: { id?: string; label?: string; accelerator?: string }): UpdateMenuItem;
  subscribe(listener: (state: UpdaterState) => void): () => void;
}

/** The update server did not answer: no network, or the server is down or unreachable. */
export class UpdateServerUnreachableError extends Error {
  constructor(readonly url: string, cause: unknown) {
    super(`Could not reach the update server (${hostOf(url)}): ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
    this.name = "UpdateServerUnreachableError";
  }
}

function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

const toError = (error: unknown): Error => error instanceof Error ? error : new Error(String(error));
const IDLE: UpdaterState = { phase: "idle" };

const SYSTEM_CLOCK: UpdaterClock = {
  now: () => Date.now(),
  setTimeout: (callback, ms) => setTimeout(callback, ms),
  clearTimeout: handle => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

function positive(value: number | undefined, name: string, zero = false): void {
  if (value !== undefined && (typeof value !== "number" || !Number.isFinite(value) || value < 0 || (!zero && value === 0))) {
    throw new RangeError(`${name} must be a ${zero ? "nonnegative" : "positive"} number of milliseconds`);
  }
}

/** A Sparkle-style updater over `@tarve/core`'s update API. Nothing runs until `attach(app)`'s first frame, plus `startupDelay`. */
export function createUpdater(options: UpdaterOptions): Updater {
  return new UpdateController(options);
}

class UpdateController implements Updater {
  readonly #options: UpdaterOptions;
  readonly #clock: UpdaterClock;
  readonly #fetch: typeof fetch;
  #state: UpdaterState = IDLE;
  readonly #listeners = new Set<(state: UpdaterState) => void>();
  #app: UpdaterApp | undefined;
  #window: AppHandle | undefined;
  #settingsPath: string | undefined;
  #stored: StoredSettings | undefined;
  #timer: unknown;
  #due = 0;
  /** Set after an offline failure: the next automatic check comes sooner than the interval. */
  #retryAt: number | undefined;
  /** The startup step ran: automatic checks are scheduled. */
  #started = false;
  /** The app closed. */
  #ended = false;
  #checkController: AbortController | undefined;
  /** The user asked for the running check and kept its window: its result shows, whatever the window showed meanwhile. */
  #checkByUser = false;
  #checking: Promise<void> | undefined;
  #downloadController: AbortController | undefined;
  /** Settles once the last download ended: every download of a version writes one file, which a cancelled one removes as it ends. */
  #downloadEnded: Promise<void> = Promise.resolve();
  #relaunching = false;
  /** Removes the quit handler, held only while an update is ready. */
  #unquit: (() => void) | undefined;
  #launchOutcome: LaunchOutcome | undefined;

  constructor(options: UpdaterOptions) {
    if (typeof options?.url !== "string" || !options.url) throw new TypeError("createUpdater needs the update url");
    if (typeof options.publicKey !== "string" || !options.publicKey) throw new TypeError("createUpdater needs the update publicKey");
    positive(options.checkInterval, "checkInterval");
    positive(options.remindLaterDelay, "remindLaterDelay");
    positive(options.startupDelay, "startupDelay", true);
    this.#options = options;
    this.#clock = options.clock ?? SYSTEM_CLOCK;
    const base = options.fetch;
    // Only a request that got no response is "unreachable"; HTTP errors and bad manifests are errors of their own.
    this.#fetch = (async (input: string | URL | Request, init?: RequestInit) => {
      try {
        return await (base ?? fetch)(input, init);
      } catch (error) {
        if (init?.signal?.aborted) throw error;
        throw new UpdateServerUnreachableError(typeof input === "object" && "url" in input ? input.url : String(input), error);
      }
    }) as typeof fetch;
  }

  get state(): UpdaterState {
    return this.#state;
  }

  get currentVersion(): string | undefined {
    return this.#options.currentVersion ?? runtimeAppMetadata().version;
  }

  get appName(): string {
    return this.#options.appName ?? runtimeAppMetadata().name ?? "This app";
  }

  get launchOutcome(): LaunchOutcome | undefined {
    return this.#launchOutcome;
  }

  get window(): AppHandle | undefined {
    return this.#window;
  }

  get settings(): UpdaterSettings {
    const stored = this.#load();
    return {
      automaticChecks: stored.automaticChecks ?? this.#options.automaticChecks ?? true,
      checkInterval: stored.checkInterval ?? this.#options.checkInterval ?? DAY,
      lastCheck: stored.lastCheck,
      skippedVersion: stored.skippedVersion,
    };
  }

  attach(app: UpdaterApp): () => void {
    if (this.#app) throw new Error("This updater is attached to an app already");
    this.#app = app;
    this.#ended = false;
    void app.ready.then(() => {
      if (this.#app === app) this.#firstFrame();
    }, () => {});
    void app.closed.then(() => {
      if (this.#app === app) this.#appClosed();
    });
    return () => {
      if (this.#app !== app) return;
      this.#clearTimer();
      this.#closeWindow();
      this.#unquit?.();
      this.#unquit = undefined;
      this.#app = undefined;
      this.#started = false;
    };
  }

  subscribe(listener: (state: UpdaterState) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  menuItem(options: { id?: string; label?: string; accelerator?: string } = {}): UpdateMenuItem {
    return {
      id: options.id ?? "check-for-updates",
      label: options.label ?? "Check for Updates…",
      ...(options.accelerator ? { accelerator: options.accelerator } : {}),
      onSelect: () => { void this.checkForUpdates(); },
    };
  }

  checkForUpdates(): Promise<void> {
    const state = this.#state;
    switch (state.phase) {
      case "checking":
        this.#checkByUser = true;
        if (!state.userInitiated) this.#set({ phase: "checking", userInitiated: true });
        this.#openWindow();
        return this.#checking ?? Promise.resolve();
      case "available":
      case "downloading":
      case "ready":
      case "installing":
        this.#openWindow();
        return Promise.resolve();
    }
    const checking = this.#startCheck(true);
    this.#openWindow();
    return checking;
  }

  async install(): Promise<void> {
    const state = this.#state;
    const update = state.phase === "available" ? state.installable ? state.update : undefined
      : state.phase === "error" && state.stage === "download" ? state.update : undefined;
    if (!update) return;
    const controller = new AbortController();
    this.#downloadController = controller;
    this.#set({ phase: "downloading", update, received: 0, total: update.size });
    const download = this.#downloadEnded.then(() => this.#download(update, controller));
    this.#downloadEnded = download.catch(() => {});
    return download;
  }

  async #download(update: Update, controller: AbortController): Promise<void> {
    if (this.#downloadController !== controller) return;
    let percent = 0;
    let file: string;
    try {
      file = await downloadUpdate(update, {
        ...this.#options.download,
        executable: this.#options.executable,
        allowInsecure: this.#options.allowInsecure,
        fetch: this.#fetch,
        signal: controller.signal,
        // A render per whole percent, not per chunk.
        onProgress: (received, total) => {
          const next = total > 0 ? Math.floor(received / total * 100) : 0;
          if (this.#downloadController !== controller || next === percent) return;
          percent = next;
          this.#set({ phase: "downloading", update, received, total });
        },
      });
    } catch (error) {
      if (this.#downloadController !== controller) return;
      this.#downloadController = undefined;
      this.#set({ phase: "error", stage: "download", error: toError(error), offline: error instanceof UpdateServerUnreachableError, update });
      this.#openWindow();
      return;
    }
    if (this.#downloadController !== controller) {
      rmSync(file, { force: true });
      return;
    }
    this.#downloadController = undefined;
    this.#set({ phase: "ready", update, file });
    this.#openWindow();
  }

  cancel(): void {
    const state = this.#state;
    if (state.phase === "checking") {
      this.#abortCheck();
      // A cancelled check counts: the next automatic one is an interval away.
      this.#checked();
      this.#set(IDLE);
      this.#closeWindow();
      this.#schedule();
    } else if (state.phase === "downloading") {
      const download = this.#downloadController;
      this.#downloadController = undefined;
      download?.abort();
      this.#set({ phase: "available", update: state.update, installable: true });
    }
  }

  skipVersion(): void {
    const state = this.#state;
    if (state.phase !== "available") return;
    this.#save(({ remind: _, ...rest }) => ({ ...rest, skippedVersion: state.update.version }));
    this.#set(IDLE);
    this.#closeWindow();
  }

  remindLater(): void {
    const state = this.#state;
    if (state.phase !== "available") return;
    const at = this.#clock.now() + (this.#options.remindLaterDelay ?? DAY);
    this.#save(stored => ({ ...stored, remind: { version: state.update.version, at } }));
    this.#set(IDLE);
    this.#closeWindow();
  }

  relaunch(): boolean {
    const state = this.#state;
    const app = this.#app;
    if (state.phase !== "ready" || !app || this.#relaunching) return false;
    this.#relaunching = true;
    let started: boolean;
    try {
      // After the app closed and its plugins cleaned up: installUpdate with rollback hands the start to
      // its watchdog and exits; without, it swaps the executable and the relaunch starts the new one.
      started = app.relaunch({ cleanup: () => this.#installNow(state.update, state.file, true) });
    } catch (error) {
      this.#relaunching = false;
      this.#set({ phase: "ready", update: state.update, file: state.file, error: toError(error) });
      return false;
    }
    if (!started) {
      this.#relaunching = false;
      return false;
    }
    this.#set({ phase: "installing", update: state.update });
    return true;
  }

  installOnQuit(): void {
    if (this.#state.phase === "ready") this.#closeWindow();
  }

  retry(): Promise<void> {
    const state = this.#state;
    if (state.phase !== "error") return Promise.resolve();
    return state.stage === "download" ? this.install() : this.checkForUpdates();
  }

  dismiss(): void {
    this.#closeWindow();
    this.#windowClosed();
  }

  showWindow(): void {
    this.#openWindow();
  }

  setAutomaticChecks(enabled: boolean): void {
    if (typeof enabled !== "boolean") throw new TypeError("setAutomaticChecks takes a boolean");
    this.#save(stored => ({ ...stored, automaticChecks: enabled }));
    this.#set(this.#state);
    this.#schedule();
  }

  setCheckInterval(ms: number): void {
    positive(ms, "The check interval");
    this.#save(stored => ({ ...stored, checkInterval: ms }));
    this.#set(this.#state);
    this.#schedule();
  }

  #set(state: UpdaterState): void {
    this.#state = state;
    if (state.phase === "ready" && !this.#unquit && this.#app) {
      // Once every handler had its say: a quit or relaunch nobody kept installs the update first, so a relaunch starts the new version.
      this.#unquit = this.#app.onQuitRequest(request => {
        queueMicrotask(() => {
          if (!request.defaultPrevented && !this.#relaunching) this.#installOnExit();
        });
      });
    } else if (state.phase !== "ready" && this.#unquit) {
      this.#unquit();
      this.#unquit = undefined;
    }
    this.#window?.update();
    for (const listener of [...this.#listeners]) {
      try {
        listener(state);
      } catch (error) {
        this.#report(error, "update-ui:subscribe", "listener");
      }
    }
  }

  /** To the app's `onError` (`app.reportError`); before `attach` and after its detach, logged as the app logs one. */
  #report(error: unknown, event: string, source: "app" | "listener" = "app"): void {
    if (this.#app) this.#app.reportError(error, { source, event });
    else console.error(`[tarve] ${source}:${event}`, error);
  }

  #load(): StoredSettings {
    return this.#stored ?? this.#read();
  }

  #path(): string {
    return this.#settingsPath ??= this.#options.settingsFile ?? join(appConfigDirectory(), "update-ui.json");
  }

  /** The settings file as it is now: another running instance of the app may have changed it. */
  #read(): StoredSettings {
    return this.#stored = readSettings(this.#path());
  }

  /** Changes the settings as the file has them now, so what another instance wrote stays. */
  #save(change: (stored: StoredSettings) => StoredSettings): void {
    let changed = false;
    try {
      changeSettings(this.#path(), stored => {
        changed = true;
        return this.#stored = change(stored);
      });
    } catch (error) {
      // Not written, the change holds in memory.
      if (!changed) this.#stored = change(this.#read());
      this.#report(error, "update-ui:saveSettings");
    }
  }

  #firstFrame(): void {
    if (this.#ended) return;
    if (this.#options.confirmUpdate !== false) {
      try {
        confirmUpdate();
      } catch (error) {
        this.#report(error, "update-ui:confirmUpdate");
      }
    }
    this.#timer = this.#clock.setTimeout(() => {
      this.#timer = undefined;
      if (this.#ended) return;
      this.#started = true;
      this.#announceLaunch();
      this.#schedule();
    }, this.#options.startupDelay ?? 3_000);
  }

  /** What became of the update the last run installed: the version running now says. */
  #announceLaunch(): void {
    const { pending } = this.#read();
    if (!pending) return;
    const current = this.currentVersion;
    let outcome: LaunchOutcome | undefined;
    const forget = ({ pending: _, ...rest }: StoredSettings) => rest;
    if (current === pending.to && !pending.error) {
      if (!pending.announced) {
        outcome = { kind: "updated", version: current, from: pending.from, ...(pending.notes ? { notes: pending.notes } : {}) };
        // Kept until the next launch of this version: should it still be rolled back, the previous one says so.
        this.#save(stored => ({ ...stored, pending: { ...pending, announced: true } }));
      } else {
        this.#save(forget);
      }
    } else {
      if (current === pending.from) {
        outcome = pending.error
          ? { kind: "installFailed", version: current, failed: pending.to, error: pending.error }
          : { kind: "rolledBack", version: current, failed: pending.to };
      }
      this.#save(forget);
    }
    if (!outcome) return;
    this.#launchOutcome = outcome;
    try {
      this.#options.onLaunchOutcome?.(outcome);
    } catch (error) {
      this.#report(error, "update-ui:onLaunchOutcome", "listener");
    }
    if (this.#options.showLaunchOutcome === false) return;
    this.#set(outcome.kind === "updated" ? { phase: "updated", version: outcome.version, from: outcome.from, ...(outcome.notes ? { notes: outcome.notes } : {}) }
      : outcome.kind === "rolledBack" ? { phase: "rolledBack", version: outcome.version, failed: outcome.failed }
        : { phase: "error", stage: "install", error: new Error(outcome.error), offline: false });
    this.#openWindow();
  }

  #clearTimer(): void {
    if (this.#timer === undefined) return;
    this.#clock.clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  #schedule(): void {
    this.#clearTimer();
    if (!this.#started || this.#ended || !this.#app) return;
    const settings = this.settings;
    if (!settings.automaticChecks) return;
    const now = this.#clock.now();
    // A last check in the future (the clock was set back) counts as now.
    const last = settings.lastCheck === undefined ? undefined : Math.min(settings.lastCheck, now);
    this.#due = this.#retryAt ?? (last === undefined ? now : last + settings.checkInterval);
    this.#arm();
  }

  #arm(): void {
    const delay = Math.max(0, this.#due - this.#clock.now());
    this.#timer = this.#clock.setTimeout(() => this.#tick(), Math.min(delay, MAX_TIMER));
  }

  #tick(): void {
    this.#timer = undefined;
    if (this.#ended) return;
    if (this.#clock.now() < this.#due) {
      this.#arm();
      return;
    }
    // Another running instance of the app may have turned automatic checks off since this one was scheduled.
    this.#read();
    if (!this.settings.automaticChecks) return;
    if (this.#state.phase !== "idle") {
      // The window shows something else: look again later.
      this.#retryAt = this.#clock.now() + Math.min(this.settings.checkInterval, HOUR);
      this.#schedule();
      return;
    }
    void this.#startCheck(false);
  }

  #startCheck(userInitiated: boolean): Promise<void> {
    this.#abortCheck();
    const controller = new AbortController();
    this.#checkController = controller;
    this.#checkByUser = userInitiated;
    this.#set({ phase: "checking", userInitiated });
    return this.#checking = this.#runCheck(controller);
  }

  async #runCheck(controller: AbortController): Promise<void> {
    const options = this.#options;
    let update: Update | null;
    try {
      update = await checkForUpdate({
        url: options.url, publicKey: options.publicKey, currentVersion: options.currentVersion, name: options.name, platform: options.platform,
        allowInsecure: options.allowInsecure, executable: options.executable, fetch: this.#fetch, signal: controller.signal,
      });
    } catch (error) {
      if (this.#checkController !== controller) return;
      this.#checkController = undefined;
      const offline = error instanceof UpdateServerUnreachableError;
      if (offline) this.#retryAt = this.#clock.now() + Math.min(this.settings.checkInterval, HOUR);
      else this.#checked();
      this.#set(this.#checkByUser ? { phase: "error", stage: "check", error: toError(error), offline } : IDLE);
      this.#schedule();
      return;
    }
    if (this.#checkController !== controller) return;
    this.#checkController = undefined;
    // Re-reads the settings file: an automatic check honours what another instance changed while it ran.
    this.#checked();
    const user = this.#checkByUser;
    if (!update) {
      this.#set(user ? { phase: "upToDate", version: this.currentVersion ?? "" } : IDLE);
    } else if (!user && (!this.settings.automaticChecks || this.#postponed(update.version))) {
      this.#set(IDLE);
    } else {
      this.#set({ phase: "available", update, installable: this.#installable(update) });
      this.#openWindow();
    }
    this.#schedule();
  }

  /** A check finished (offline ones do not count): the next automatic one is an interval away. */
  #checked(): void {
    this.#retryAt = undefined;
    const now = this.#clock.now();
    this.#save(stored => ({ ...stored, lastCheck: now }));
  }

  #postponed(version: string): boolean {
    const { skippedVersion, remind } = this.#load();
    return skippedVersion === version || (remind?.version === version && this.#clock.now() < remind.at);
  }

  #installable(update: Update): boolean {
    const executable = this.#options.executable;
    return update.kind === "executable" && executable !== undefined ? canInstallUpdate(executable) : canInstallUpdate(update);
  }

  #abortCheck(): void {
    const controller = this.#checkController;
    this.#checkController = undefined;
    controller?.abort();
  }

  /** Records the install for the next launch (`#announceLaunch`), then installs: on its own, or as `relaunch` asks. */
  #installNow(update: Update, file: string, relaunch: boolean): void {
    const pending: PendingInstall = { from: update.currentVersion, to: update.version, ...(update.notes ? { notes: update.notes } : {}) };
    this.#save(stored => ({ ...stored, pending }));
    const rollback = relaunch ? this.#options.rollback ?? (process.platform === "win32" || process.platform === "linux") : false;
    try {
      if (rollback) installUpdate(file, { executable: this.#options.executable, rollback });
      else installUpdate(file, { executable: this.#options.executable, restart: false });
    } catch (error) {
      this.#save(stored => ({ ...stored, pending: { ...pending, error: toError(error).message } }));
      throw error;
    }
  }

  #appClosed(): void {
    if (this.#ended) return;
    this.#ended = true;
    this.#clearTimer();
    this.#abortCheck();
    const download = this.#downloadController;
    this.#downloadController = undefined;
    download?.abort();
    // Relaunch Now installs in its cleanup.
    if (!this.#relaunching) this.#installOnExit();
  }

  /** The app quits with an update ready: it replaces the executable, for the next start. */
  #installOnExit(): void {
    const state = this.#state;
    if (state.phase !== "ready") return;
    this.#set({ phase: "installing", update: state.update });
    try {
      this.#installNow(state.update, state.file, false);
    } catch (error) {
      this.#report(error, "update-ui:installOnQuit");
    }
  }

  #openWindow(): void {
    const app = this.#app;
    if (!app || this.#ended) return;
    if (this.#window) {
      this.#window.activate();
      return;
    }
    const { title, width, height, theme, ...options } = this.#options.window ?? {};
    let handle: AppHandle;
    try {
      handle = app.openWindow(updateWindow(this, { title, width, height, theme }), options);
    } catch (error) {
      this.#report(error, "update-ui:openWindow");
      return;
    }
    this.#window = handle;
    void handle.closed.then(() => {
      if (this.#window !== handle) return;
      this.#window = undefined;
      this.#windowClosed();
    });
  }

  #closeWindow(): void {
    const handle = this.#window;
    this.#window = undefined;
    handle?.close();
  }

  /** The window went away: as Sparkle, a closed offer is "remind me later"; a check, download or install goes on. */
  #windowClosed(): void {
    const state = this.#state;
    this.#checkByUser = false;
    switch (state.phase) {
      case "available":
        this.remindLater();
        break;
      case "checking":
        if (state.userInitiated) this.#set({ phase: "checking", userInitiated: false });
        break;
      case "upToDate":
      case "error":
      case "updated":
      case "rolledBack":
        this.#set(IDLE);
        break;
    }
  }
}
