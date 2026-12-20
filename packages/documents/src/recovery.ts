// Recovery copies of unsaved documents: one folder per run under <directory>/recovery, there
// while it holds a copy, one file per document (a JSON header line, then the document's bytes),
// written atomically. Each run holds the lock of its folder (`<folder>.lock`, @tarve/core's
// lockFile, taken before the folder is made), which the OS releases when the run ends, however it
// ends: only the folders of runs that are gone are offered, and a run that offers one holds its
// lock meanwhile.
import { lockFile, type FileLock } from "@tarve/core";
import { basename, dirname, join } from "node:path";
import { ensureDirectory, isMissing, listDirectory, moveFile, randomId, readBytes, removeEmptyDirectory, removeFile, writeOwnFile, type FileStamp } from "./files";

const FORMAT = "tarve-documents-recovery";
const SUFFIX = ".recovery";
const LOCK = ".lock";

/**
 * The lock of a run's folder, when its run is gone. One that cannot be opened (Windows: being
 * deleted by the run that holds it; no access) proves nothing, so that run counts as alive; with
 * the recovery folder deleted meanwhile (ENOENT), there is nothing left to take.
 */
function takeLock(path: string): FileLock | undefined {
  try {
    return lockFile(path);
  } catch (error) {
    const code = (error as { code?: unknown } | null)?.code;
    if (code === "EPERM" || code === "EACCES" || code === "EBUSY" || code === "ENOENT") return undefined;
    throw error;
  }
}

export interface RecoveryHeader {
  /** The document's file; absent for an untitled document. */
  path?: string;
  title: string;
  /** When the copy was written (epoch ms). */
  savedAt: number;
  /** The file as the document last read or wrote it: a later change was another program's. */
  disk?: FileStamp;
}

export interface RecoveryEntry extends RecoveryHeader {
  file: string;
  bytes: Uint8Array;
}

function encode(header: RecoveryHeader, data: string | Uint8Array): Uint8Array {
  const head = new TextEncoder().encode(`${JSON.stringify({ format: FORMAT, version: 1, ...header })}\n`);
  const body = typeof data === "string" ? new TextEncoder().encode(data) : data;
  const bytes = new Uint8Array(head.length + body.length);
  bytes.set(head);
  bytes.set(body, head.length);
  return bytes;
}

function decode(file: string, bytes: Uint8Array): RecoveryEntry | undefined {
  const end = bytes.indexOf(0x0a);
  if (end < 0) return undefined;
  let header: Partial<RecoveryHeader> & { format?: unknown; version?: unknown };
  try {
    header = JSON.parse(new TextDecoder().decode(bytes.subarray(0, end)));
  } catch {
    return undefined;
  }
  if (header.format !== FORMAT || header.version !== 1 || typeof header.title !== "string" || typeof header.savedAt !== "number") return undefined;
  if (header.path !== undefined && typeof header.path !== "string") return undefined;
  const disk = header.disk;
  const stamped = typeof disk === "object" && disk !== null && typeof disk.size === "number" && typeof disk.mtimeMs === "number";
  return {
    file, title: header.title, savedAt: header.savedAt, ...header.path ? { path: header.path } : {},
    ...stamped ? { disk: { size: disk.size, mtimeMs: disk.mtimeMs } } : {}, bytes: bytes.subarray(end + 1),
  };
}

export class RecoveryStore {
  readonly root: string;
  /** This run's folder, made with its first copy. */
  readonly session: string;
  /** Changes to the folders, one at a time: pruning must not see a copy half written. */
  #queue: Promise<unknown> = Promise.resolve();
  /** This run's lock, taken with its first copy. */
  #lock: FileLock | undefined;
  /** The folders of runs that are gone, held while this run offers their copies. */
  #taken = new Map<string, FileLock>();

  constructor(directory: string) {
    this.root = join(directory, "recovery");
    this.session = join(this.root, `${Date.now().toString(36)}-${randomId()}`);
  }

  fileOf(id: string): string {
    return join(this.session, `${id}${SUFFIX}`);
  }

  /** Settles once the changes asked for so far are done. */
  idle(): Promise<void> {
    return this.#queue.then(() => {});
  }

  #serial<R>(task: () => Promise<R>): Promise<R> {
    const run = this.#queue.then(task, task);
    this.#queue = run.catch(() => {});
    return run;
  }

  /** This run's folder, locked first. */
  async #own(): Promise<void> {
    if (!this.#lock) {
      await ensureDirectory(this.root);
      const path = `${this.session}${LOCK}`;
      const taken = lockFile(path);
      // The folder's name is this run's own: nothing else holds its lock.
      if (!taken) throw Object.assign(new Error(`EBUSY: '${path}' is locked by another holder`), { code: "EBUSY", path });
      this.#lock = taken;
    }
    await ensureDirectory(this.session);
  }

  write(id: string, header: RecoveryHeader, data: string | Uint8Array): Promise<void> {
    return this.#serial(async () => {
      await this.#own();
      await writeOwnFile(this.fileOf(id), encode(header, data));
    });
  }

  /** Deletes a copy, and this run's folder with its last one. */
  remove(id: string): Promise<void> {
    return this.#serial(async () => {
      await removeFile(this.fileOf(id));
      await this.#prune(this.session);
    });
  }

  /** The copies runs that are gone left, oldest first; files that are not recovery copies are skipped. */
  list(): Promise<RecoveryEntry[]> {
    return this.#serial(async () => {
      const entries: RecoveryEntry[] = [];
      const names = await listDirectory(this.root);
      for (const name of names) {
        const folder = join(this.root, name);
        if (folder === this.session || folder === `${this.session}${LOCK}`) continue;
        if (name.endsWith(LOCK)) {
          // The lock of a run that left no folder: gone once nobody holds it.
          if (names.includes(name.slice(0, -LOCK.length))) continue;
          takeLock(folder)?.remove();
          continue;
        }
        if (!this.#taken.has(folder)) {
          const taken = takeLock(`${folder}${LOCK}`);
          // Its run is still going.
          if (!taken) continue;
          this.#taken.set(folder, taken);
        }
        let found = 0;
        for (const file of await listDirectory(folder)) {
          if (!file.endsWith(SUFFIX)) continue;
          const path = join(folder, file);
          let bytes: Uint8Array;
          try {
            bytes = await readBytes(path);
          } catch (error) {
            if (isMissing(error)) continue;
            throw error;
          }
          found++;
          const entry = decode(path, bytes);
          if (entry) entries.push(entry);
        }
        if (!found) await this.#prune(folder);
      }
      return entries.sort((a, b) => a.savedAt - b.savedAt || (a.file < b.file ? -1 : a.file > b.file ? 1 : 0));
    });
  }

  /** Moves the copy a run that is gone left into this run's folder, as the copy of document `id`. */
  adopt(entry: RecoveryEntry, id: string): Promise<void> {
    return this.#serial(async () => {
      await this.#own();
      await moveFile(entry.file, this.fileOf(id));
      await this.#prune(dirname(entry.file));
    });
  }

  discard(entry: RecoveryEntry): Promise<void> {
    return this.#serial(async () => {
      await removeFile(entry.file);
      await this.#prune(dirname(entry.file));
    });
  }

  /**
   * Releases this run's locks at once (what it leaves, a later run may offer, also one in this
   * process); settles once a lock file without its folder is deleted. A later copy locks again.
   */
  close(): Promise<void> {
    const own = this.#lock;
    this.#lock = undefined;
    own?.release();
    for (const taken of this.#taken.values()) taken.release();
    this.#taken.clear();
    if (!own) return this.idle();
    return this.#serial(async () => {
      // Nothing left to offer: its lock file goes too (a later copy of this run makes it again).
      const names = await listDirectory(this.root);
      const name = basename(this.session);
      if (this.#lock || names.includes(name) || !names.includes(`${name}${LOCK}`)) return;
      takeLock(`${this.session}${LOCK}`)?.remove();
    });
  }

  /** A folder without recovery copies goes, with what an interrupted write left in it; a gone run's lock goes with it. */
  async #prune(folder: string): Promise<void> {
    const names = await listDirectory(folder);
    if (names.some(name => name.endsWith(SUFFIX))) return;
    for (const name of names) await removeFile(join(folder, name));
    await removeEmptyDirectory(folder);
    const taken = this.#taken.get(folder);
    if (!taken) return;
    this.#taken.delete(folder);
    taken.remove();
  }
}
