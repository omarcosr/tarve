// File access on Bun, Node.js and txiki.js alike: node:fs/promises for the data, node:fs only to
// flush (txiki.js's node:fs/promises has no file handles) and to check write access.
import { accessSync, closeSync, constants, fsyncSync, openSync, type Stats } from "node:fs";
import { chmod, chown, mkdir, readdir, readFile, realpath, rename, rm, stat, writeFile } from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import { replaceFile } from "./system";

const windows = process.platform === "win32";
/** How long a write waits for a program that has the file open; those that open each new file have it for some milliseconds. */
const BUSY_WAIT = 1_000;

export function randomId(): string {
  return crypto.randomUUID().replaceAll("-", "").slice(0, 12);
}

/** A Windows path without its `\\?\` (or `\\.\`) prefix, which names the same file. */
function plain(path: string): string {
  if (!windows) return path;
  if (/^[\\/]{2}[?.][\\/]UNC[\\/]/i.test(path)) return `\\\\${path.slice(8)}`;
  if (/^[\\/]{2}[?.][\\/][A-Za-z]:/.test(path)) return path.slice(4);
  return path;
}

/** The path as the app keeps it: absolute. */
export function absolute(path: string): string {
  return resolve(plain(path));
}

/** What two paths naming one file share, as written: Windows paths ignore case and the `\\?\` prefix. */
export function pathKey(path: string): string {
  const full = absolute(path);
  return windows ? full.toLowerCase() : full;
}

/** The key of the file `path` names, through symbolic links and junctions (a new file's, through its folder's). */
export async function fileKey(path: string): Promise<string> {
  const full = absolute(path);
  for (const [real, name] of [[full, ""], [dirname(full), basename(full)]] as const) {
    try {
      return pathKey(name ? join(await realpath(real), name) : await realpath(real));
    } catch {
      // Missing or out of reach: what the path itself says.
    }
  }
  return pathKey(full);
}

/** What tells that another program wrote a file. */
export interface FileStamp {
  size: number;
  mtimeMs: number;
}

/** The file's stamp; undefined when it is gone. */
export async function stamp(path: string): Promise<FileStamp | undefined> {
  try {
    const info = await stat(path);
    return { size: info.size, mtimeMs: info.mtimeMs };
  } catch (error) {
    if (isMissing(error)) return undefined;
    throw error;
  }
}

export function sameStamp(a: FileStamp, b: FileStamp): boolean {
  return a.size === b.size && a.mtimeMs === b.mtimeMs;
}

export async function readBytes(path: string): Promise<Uint8Array> {
  return await readFile(path);
}

/** False only when `path` is gone or is no file: one that cannot be checked now (offline, no access) may be back. */
export async function mayBeFile(path: string): Promise<boolean> {
  try {
    return (await stat(path)).isFile();
  } catch (error) {
    return !isMissing(error);
  }
}

export function isMissing(error: unknown): boolean {
  const code = (error as { code?: unknown } | null)?.code;
  return code === "ENOENT" || code === "ENOTDIR";
}

function isDenied(error: unknown): boolean {
  const code = (error as { code?: unknown } | null)?.code;
  return code === "EPERM" || code === "EACCES";
}

export async function removeFile(path: string): Promise<void> {
  await rm(path, { force: true });
}

/** An empty directory goes (its files must be removed first; txiki.js removes only empty ones). */
export async function removeEmptyDirectory(path: string): Promise<void> {
  await rm(path, { recursive: true, force: true });
}

export async function moveFile(from: string, to: string): Promise<void> {
  await rename(from, to);
}

export async function ensureDirectory(path: string): Promise<void> {
  await mkdir(path, { recursive: true });
}

export async function listDirectory(path: string): Promise<string[]> {
  try {
    return await readdir(path);
  } catch (error) {
    if (isMissing(error)) return [];
    throw error;
  }
}

function flush(path: string, mode: "r" | "r+"): void {
  const fd = openSync(path, mode);
  try {
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

async function statOf(path: string): Promise<Stats | undefined> {
  try {
    return await stat(path);
  } catch (error) {
    if (isMissing(error)) return undefined;
    throw error;
  }
}

/**
 * Replaces the file at `path` (through a symbolic link: the file it points to) with `data`,
 * atomically: a temporary file beside it takes the data and then its place, so a crash leaves the
 * old content or the new, never a mix. `durable` flushes the data to disk first (and the folder
 * after, where it has a handle), so a power cut cannot leave the file empty.
 *
 * The file keeps what it had: on Windows its attributes (hidden…), ACLs, creation time and streams
 * (ReplaceFileW); elsewhere its permission bits and, where the user may set them, its owner and
 * group. A read-only file is not written (EACCES or EPERM), nor one with other hard links, which
 * would keep the old content (EMLINK): save it under another name.
 *
 * Windows replaces no file another program has open (an antivirus, an indexer): the write tries
 * again for up to a second, and fails when that program changed the file meanwhile.
 *
 * `keep` is asked right before each try to put the data in the file's place: false leaves the file as it is.
 * Returns whether the file was written.
 */
export async function writeAtomic(path: string, data: string | Uint8Array, durable: boolean, keep?: () => boolean): Promise<boolean> {
  const full = absolute(path);
  let target = full;
  try {
    target = await realpath(full);
  } catch (error) {
    if (!isMissing(error)) throw error;
  }
  const info = await statOf(target);
  if (info) {
    if (!info.isFile()) throw Object.assign(new Error(`EISDIR: not a file, '${target}'`), { code: "EISDIR", path: target });
    if (info.nlink > 1) {
      throw Object.assign(new Error(`EMLINK: '${target}' has ${info.nlink} hard links, which would keep the old content; save it under another name`), { code: "EMLINK", path: target });
    }
    accessSync(target, constants.W_OK);
  }
  const directory = dirname(target);
  const temporary = join(directory, `.${basename(target)}.${randomId()}.tmp`);
  try {
    await writeFile(temporary, data);
    if (info && !windows) await keepOwnership(temporary, info);
    if (durable) flush(temporary, "r+");
    const written = await whileHeld(async () => {
      if (keep && !keep()) return false;
      if (info && windows) await replaceWindowsFile(target, temporary);
      else await rename(temporary, target);
      return true;
    }, async () => {
      const now = await stamp(target);
      return !now || !!info && sameStamp(now, info);
    });
    if (!written) {
      await rm(temporary, { force: true });
      return false;
    }
  } catch (error) {
    await rm(temporary, { force: true });
    throw error;
  }
  if (durable && !windows) flush(directory, "r");
  return true;
}

/** Runs `replace`, on Windows again while another program has the file open and `retry` agrees. */
async function whileHeld<T>(replace: () => Promise<T>, retry?: () => Promise<boolean>): Promise<T> {
  const deadline = Date.now() + BUSY_WAIT;
  for (;;) {
    try {
      return await replace();
    } catch (error) {
      if (!isHeld(error) || Date.now() >= deadline) throw error;
      await new Promise(resolve => setTimeout(resolve, 1));
      if (retry && !await retry()) throw error;
    }
  }
}

/** Another program has the file open; ReplaceFileW's own "access denied" (5) lasts, unlike that. */
function isHeld(error: unknown): boolean {
  const { code, errno } = error as { code?: unknown; errno?: unknown };
  return windows && (code === "EBUSY" || code === "EPERM" && errno !== 5);
}

/** POSIX: the owner and group (as far as the user may give them), then the permission bits, of `info`. */
async function keepOwnership(file: string, info: { mode: number; uid: number; gid: number }): Promise<void> {
  const made = await stat(file);
  if (made.uid !== info.uid || made.gid !== info.gid) {
    try {
      await chown(file, info.uid, info.gid);
    } catch (error) {
      if (!isDenied(error)) throw error;
      // Not root: the group alone, when the user is in it.
      try {
        await chown(file, made.uid, info.gid);
      } catch (inner) {
        if (!isDenied(inner)) throw inner;
      }
    }
  }
  await chmod(file, info.mode & 0o7777);
}

async function replaceWindowsFile(target: string, temporary: string): Promise<void> {
  try {
    replaceFile(target, temporary);
  } catch (error) {
    // The target went (another program, or ReplaceFileW itself when it could not move the new file in): the rename finishes.
    if (await statOf(target)) throw error;
    await rename(temporary, target);
  }
}

/** The package's own files (recovery copies, the recent list): a temporary file renamed over the old one. */
export async function writeOwnFile(path: string, data: string | Uint8Array): Promise<void> {
  const temporary = join(dirname(path), `.${basename(path)}.${randomId()}.tmp`);
  try {
    await writeFile(temporary, data);
    await whileHeld(() => rename(temporary, path), async () => {
      // A folder or a read-only file refuses the rename with the same EPERM, for good.
      const info = await statOf(path);
      return !info || info.isFile() && (info.mode & 0o200) !== 0;
    });
  } catch (error) {
    await rm(temporary, { force: true });
    throw error;
  }
}
