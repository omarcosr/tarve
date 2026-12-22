import { closeSync, fsyncSync, mkdirSync, openSync, readFileSync, renameSync, rmSync, writeSync } from "node:fs";
import { dirname } from "node:path";
import { lockFile, type FileLock } from "@tarve/core";

export const HOUR = 3_600_000;
export const DAY = 24 * HOUR;

/**
 * How long a change waits for another running copy of the app, which holds the file only to read
 * and write it once, or on Windows for a program that has it open. One busy for longer is stalled
 * (suspended), and waiting more would freeze the window.
 */
const BUSY_WAIT = 1_000;

let pauseCell: Int32Array | null | undefined;

/** Sleeps a millisecond; spins where Atomics.wait is unavailable (txiki.js cannot block its main thread). */
function pause(): void {
  if (pauseCell === null) return;
  try {
    Atomics.wait(pauseCell ??= new Int32Array(new SharedArrayBuffer(4)), 0, 0, 1);
  } catch {
    pauseCell = null;
  }
}

/** The update installed by the last run: the next launch tells whether it took. */
export interface PendingInstall {
  from: string;
  to: string;
  notes?: string;
  /** The launch that runs `to` showed it already. */
  announced?: boolean;
  /** installUpdate threw: the update never replaced `from`. */
  error?: string;
}

/** What the updater keeps in its settings file. */
export interface StoredSettings {
  automaticChecks?: boolean;
  checkInterval?: number;
  lastCheck?: number;
  skippedVersion?: string;
  remind?: { version: string; at: number };
  pending?: PendingInstall;
}

const isTime = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0;
const isText = (value: unknown): value is string => typeof value === "string" && value.length > 0;

function pendingOf(value: unknown): PendingInstall | undefined {
  const pending = value as Record<string, unknown> | null;
  if (!pending || typeof pending !== "object" || !isText(pending.from) || !isText(pending.to)) return undefined;
  return {
    from: pending.from, to: pending.to,
    ...(typeof pending.notes === "string" ? { notes: pending.notes } : {}),
    ...(pending.announced === true ? { announced: true } : {}),
    ...(isText(pending.error) ? { error: pending.error } : {}),
  };
}

/** The settings in `path`; a missing or unreadable file, or a field of the wrong type, reads as unset. */
export function readSettings(path: string): StoredSettings {
  let raw: Record<string, unknown>;
  try {
    raw = JSON.parse(readFileSync(path, "utf8")) as Record<string, unknown>;
  } catch {
    return {};
  }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const settings: StoredSettings = {};
  if (typeof raw.automaticChecks === "boolean") settings.automaticChecks = raw.automaticChecks;
  if (isTime(raw.checkInterval) && raw.checkInterval > 0) settings.checkInterval = raw.checkInterval;
  if (isTime(raw.lastCheck)) settings.lastCheck = raw.lastCheck;
  if (isText(raw.skippedVersion)) settings.skippedVersion = raw.skippedVersion;
  const remind = raw.remind as Record<string, unknown> | null;
  if (remind && typeof remind === "object" && isText(remind.version) && isTime(remind.at)) settings.remind = { version: remind.version, at: remind.at };
  const pending = pendingOf(raw.pending);
  if (pending) settings.pending = pending;
  return settings;
}

/** Writes and flushes `path` (a file, or on Linux and macOS a folder, whose entries a rename changed). */
function flush(path: string, text?: string): void {
  const fd = openSync(path, text === undefined ? "r" : "w");
  try {
    if (text !== undefined) writeSync(fd, text);
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

/** Writes `settings` to `path` through a flushed temporary file and a rename, so a crash or power loss leaves the old file or the new one. */
export function writeSettings(path: string, settings: StoredSettings, deadline = Date.now() + BUSY_WAIT): void {
  const directory = dirname(path);
  const temporary = `${path}.${process.pid}.tmp`;
  try {
    flush(temporary, `${JSON.stringify(settings, null, 2)}\n`);
    for (;;) {
      try {
        renameSync(temporary, path);
        break;
      } catch (error) {
        // Windows does not replace a file another program has open, as another running copy reading it does for a moment.
        if (process.platform !== "win32" || (error as { code?: unknown }).code !== "EPERM" || Date.now() >= deadline) throw error;
        pause();
      }
    }
  } catch (error) {
    rmSync(temporary, { force: true });
    throw error;
  }
  // Windows has no handle for a folder here; NTFS journals the rename.
  if (process.platform !== "win32") flush(directory);
}

/**
 * Changes the settings in `path` as the file has them now and writes them, holding `<path>.lock`
 * (lockFile) meanwhile, so no other running copy of the app writes in between and loses this
 * change or its own. `change` runs at most once; it has not run when the wait for the lock failed.
 */
export function changeSettings(path: string, change: (stored: StoredSettings) => StoredSettings): void {
  mkdirSync(dirname(path), { recursive: true });
  const deadline = Date.now() + BUSY_WAIT;
  const lockPath = `${path}.lock`;
  let lock: FileLock | undefined;
  for (;;) {
    try {
      lock = lockFile(lockPath);
    } catch {
      // The lock file cannot be opened (read-only, a folder, root's after a sudo run) or Bun on Android has no lockFile: unlocked, as before locking, beats never saving.
      break;
    }
    if (lock) break;
    if (Date.now() >= deadline) throw Object.assign(new Error(`EBUSY: another running copy of the app holds '${lockPath}'`), { code: "EBUSY", path: lockPath });
    pause();
  }
  try {
    writeSettings(path, change(readSettings(path)), deadline);
  } finally {
    lock?.release();
  }
}
