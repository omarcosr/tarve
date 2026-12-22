// A task's lock: one process at a time reads, checks and writes a task's registration (the app's
// process, and each run's that the OS scheduler starts). The lock is a file only one process can
// create (O_EXCL), its owner written in it and flushed to disk. It is stale once its owner has
// ended, or when it is still empty or unreadable UNWRITTEN_MS after it was written (its process
// ended before writing its owner). A process breaks a stale lock by renaming it to a name of its
// own, then deleting it, one process at a time (breakStale). Every attempt that fails waits
// RETRY_MS and gives up TIMEOUT_MS after the first; one goes on at once only after it removed a
// stale lock. Accepted limits: a live lock is removed only when its process stalls more than
// UNWRITTEN_MS between creating it and writing its owner, or a breaker stalls as long holding the
// break lock; then two processes can hold it. On Windows an owner is its pid and program file name
// (windows.ts): a later process of that program given an ended owner's pid keeps its lock alive,
// so others fail after TIMEOUT_MS.
import { lockFile, type FileLock } from "@tarve/core";
import { closeSync, fsyncSync, mkdirSync, openSync, readFileSync, renameSync, statSync, unlinkSync, writeSync } from "node:fs";
import { dirname } from "node:path";

/** A process: its pid, and what tells it from a later process of that pid. */
export interface Owner {
  pid: number;
  mark: string;
}

/** How the OS tells processes apart (linux.ts, windows.ts). */
export interface Owners {
  self(): Owner;
  /** `owner` is still running. */
  alive(owner: Owner): Promise<boolean>;
}

/** The wait before another attempt at a lock a running process holds: its holder makes a few scheduler calls. */
export const RETRY_MS = 50;
/** How long a lock may stay empty or unreadable before it is stale: its process writes its owner as it creates it. */
export const UNWRITTEN_MS = 10_000;
/** How long a process waits for a lock (or to release its own) before it fails. */
export const TIMEOUT_MS = 30_000;

/** How a process waits for a lock: the timer and the clock (milliseconds since the epoch, as file times are). */
export interface Wait {
  pause(ms: number): Promise<void>;
  now(): number;
}

const systemWait: Wait = { pause: ms => new Promise(resolve => setTimeout(resolve, ms)), now: () => Date.now() };

/** A lock file as a process read it: its text and when it was written. */
export interface Seen {
  text: string;
  mtimeMs: number;
}

const code = (error: unknown) => (error as NodeJS.ErrnoException).code;
/** Another process has made the file, or (Windows: EPERM) is deleting it, or (EBUSY) has it open without sharing deletion (txiki.js's C runtime). */
const busy = (error: unknown) => ["EEXIST", "EPERM", "EBUSY"].includes(code(error) ?? "");
const uncreatable = (path: string, reason: string) => `cannot be created in the folder ${dirname(path)} (${reason})`;

/** The file at `path`: undefined once it is gone, "busy" while it cannot be read for now (see `busy`). */
export function look(path: string): Seen | "busy" | undefined {
  let text = "";
  try {
    text = readFileSync(path, "utf8");
  } catch (error) {
    if (code(error) === "ENOENT") return undefined;
    if (busy(error)) return "busy";
    // Unreadable: its time alone tells whether it is stale.
  }
  try {
    return { text, mtimeMs: statSync(path).mtimeMs };
  } catch (error) {
    if (code(error) === "ENOENT") return undefined;
    if (busy(error)) return "busy";
    throw error;
  }
}

function ownerIn(text: string): Owner | undefined {
  try {
    const owner = JSON.parse(text) as Partial<Owner> | null;
    return Number.isSafeInteger(owner?.pid) && typeof owner?.mark === "string" ? owner as Owner : undefined;
  } catch {
    return undefined;
  }
}

/** Creates the lock with `text` in it: true, else the code of a failure that can pass (see `busy`). */
function create(path: string, text: string): true | string {
  let fd: number;
  try {
    fd = openSync(path, "wx");
  } catch (error) {
    if (busy(error)) return code(error)!;
    throw new Error(`Background tasks: the lock ${path} ${uncreatable(path, code(error) ?? String(error))}`, { cause: error });
  }
  let written = false;
  try {
    writeSync(fd, text);
    fsyncSync(fd);
    written = true;
  } finally {
    closeSync(fd);
    if (!written) unlinkSync(path);
  }
  return true;
}

const same = (a: Seen | "busy" | undefined, b: Seen) => typeof a === "object" && a.text === b.text && a.mtimeMs === b.mtimeMs;

let asides = 0;

/**
 * Removes the file `seen` at `path`: renamed to a name of this process, then deleted there; what
 * was moved goes back unless it is `seen`. True once it is gone; false while it cannot be moved (see `busy`).
 */
function remove(path: string, seen: Seen): boolean {
  const aside = `${path}.${process.pid}.${asides++}.stale`;
  try {
    renameSync(path, aside);
  } catch (error) {
    if (code(error) === "ENOENT") return true;
    if (busy(error)) return false;
    throw error;
  }
  if (same(look(aside), seen)) {
    unlinkSync(aside);
    return true;
  }
  renameSync(aside, path);
  return false;
}

/** `lockFile(path)`, or undefined while another holds it or (see `busy`) is deleting it. */
function osLock(path: string): FileLock | undefined {
  try {
    return lockFile(path);
  } catch (error) {
    if (busy(error)) return undefined;
    throw error;
  }
}

/**
 * Removes the lock `seen` stale at `lock`, holding its break lock (`<lock>.break`, made as a lock
 * is), so no two processes break it at once: a stale lock stays as it is until the process holding
 * the break lock removes it, which another process found stale too then sees gone. True once it is
 * gone; false while another process breaks it or it cannot be removed, or when the lock there is
 * not the one seen stale.
 */
export async function breakStale(lock: string, seen: Seen, me: string, wait: Wait = systemWait): Promise<boolean> {
  // Breakers take turns through an OS lock: a break lock left by a process that ended can only be
  // removed by path, which moves whatever file is there by then, so two may not remove it at once.
  // The break lock stays for processes of earlier versions, which take no turn.
  const turn = osLock(`${lock}.turn`);
  if (!turn) return false;
  try {
    const breaking = `${lock}.break`;
    if (create(breaking, me) !== true) {
      // Breaking takes no time: a break lock this old is of a process that ended breaking.
      const breaker = look(breaking);
      if (typeof breaker === "object" && wait.now() - breaker.mtimeMs > UNWRITTEN_MS) remove(breaking, breaker);
      return false;
    }
    try {
      const current = look(lock);
      if (current === undefined) return true;
      if (!same(current, seen)) return false;
      return remove(lock, seen);
    } finally {
      await release(breaking, me, wait);
    }
  } finally {
    turn.remove();
  }
}

/** The holder a lock's text names, for an error. */
const holderIn = (text: string) => {
  const owner = ownerIn(text);
  return owner ? `process ${owner.pid}` : "a process that wrote no owner";
};

/** Runs `body` holding the lock at `lock`, once no running process holds it; fails after waiting TIMEOUT_MS. */
export async function withLock<T>(lock: string, owners: Owners, body: () => Promise<T>, wait: Wait = systemWait): Promise<T> {
  mkdirSync(dirname(lock), { recursive: true });
  const me = JSON.stringify(owners.self());
  const deadline = wait.now() + TIMEOUT_MS;
  for (;;) {
    const made = create(lock, me);
    if (made === true) break;
    const seen = look(lock);
    let stale = false;
    if (typeof seen === "object") {
      const owner = ownerIn(seen.text);
      stale = owner ? !(await owners.alive(owner)) : wait.now() - seen.mtimeMs > UNWRITTEN_MS;
      if (stale && await breakStale(lock, seen, me, wait)) continue;
    }
    if (wait.now() >= deadline) {
      const which = seen === undefined ? uncreatable(lock, made)
        : seen === "busy" ? "another process holds"
        : stale ? `${holderIn(seen.text)} left as it ended, and which cannot be removed`
        : `${holderIn(seen.text)} holds`;
      throw new Error(`Background tasks: waited ${TIMEOUT_MS / 1000} s for the lock ${lock}, which ${which}`);
    }
    await wait.pause(RETRY_MS);
  }
  try {
    return await body();
  } finally {
    await release(lock, me, wait);
  }
}

/** Removes this process's lock: never one another process made. */
async function release(lock: string, me: string, wait: Wait): Promise<void> {
  const deadline = wait.now() + TIMEOUT_MS;
  for (;;) {
    const seen = look(lock);
    if (seen === undefined || (seen !== "busy" && seen.text !== me)) return;
    if (seen !== "busy") {
      try {
        unlinkSync(lock);
        return;
      } catch (error) {
        if (code(error) === "ENOENT") return;
        if (!busy(error)) throw error;
      }
    }
    if (wait.now() >= deadline) throw new Error(`Background tasks: the lock ${lock} could not be removed for ${TIMEOUT_MS / 1000} s`);
    await wait.pause(RETRY_MS);
  }
}
