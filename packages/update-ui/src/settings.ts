import { closeSync, fsyncSync, mkdirSync, openSync, readFileSync, renameSync, rmSync, writeSync } from "node:fs";
import { dirname } from "node:path";

export const HOUR = 3_600_000;
export const DAY = 24 * HOUR;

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
export function writeSettings(path: string, settings: StoredSettings): void {
  const directory = dirname(path);
  mkdirSync(directory, { recursive: true });
  const temporary = `${path}.${process.pid}.tmp`;
  try {
    flush(temporary, `${JSON.stringify(settings, null, 2)}\n`);
    renameSync(temporary, path);
  } catch (error) {
    rmSync(temporary, { force: true });
    throw error;
  }
  // Windows has no handle for a folder here; NTFS journals the rename.
  if (process.platform !== "win32") flush(directory);
}
