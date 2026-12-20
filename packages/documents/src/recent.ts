// The recent documents, newest first, kept in <directory>/recent.json. Loaded (and pruned of files
// that are gone) on first use; every change is written atomically.
import { join } from "node:path";
import { absolute, ensureDirectory, isMissing, mayBeFile, pathKey, readBytes, writeOwnFile } from "./files";

export class RecentStore {
  readonly file: string;
  #paths: string[] = [];
  #loaded: Promise<void> | undefined;
  #queue: Promise<unknown> = Promise.resolve();

  constructor(readonly directory: string, readonly max: number, private readonly changed: () => void) {
    this.file = join(directory, "recent.json");
  }

  get paths(): readonly string[] {
    return this.#paths;
  }

  /** Reads the list once, dropping files that are gone (one out of reach stays); later calls wait for that read. */
  load(): Promise<void> {
    return this.#loaded ??= this.#serial(async () => {
      let stored: unknown;
      try {
        stored = JSON.parse(new TextDecoder().decode(await readBytes(this.file)));
      } catch (error) {
        if (isMissing(error) || error instanceof SyntaxError) stored = undefined;
        else throw error;
      }
      const paths = (stored as { paths?: unknown } | undefined)?.paths;
      const listed = Array.isArray(paths) ? paths.filter((path): path is string => typeof path === "string") : [];
      const merged = merge(listed, [], this.max);
      const present = await Promise.all(merged.map(mayBeFile));
      const kept = merged.filter((_, index) => present[index]);
      if (kept.length !== listed.length) await this.#write(kept);
      this.#paths = kept;
      this.changed();
    }).catch(error => {
      // A read that failed is tried again by the next call.
      this.#loaded = undefined;
      throw error;
    });
  }

  /** Puts `path` first. */
  add(path: string): Promise<void> {
    return this.#update(paths => [absolute(path), ...paths]);
  }

  remove(paths: readonly string[]): Promise<void> {
    const gone = new Set(paths.map(pathKey));
    return this.#update(list => list.filter(path => !gone.has(pathKey(path))));
  }

  clear(): Promise<void> {
    return this.#update(() => []);
  }

  /** The list changes once it is on disk. */
  async #update(change: (paths: readonly string[]) => string[]): Promise<void> {
    await this.load();
    return this.#serial(async () => {
      const paths = merge(change(this.#paths), [], this.max);
      if (paths.length === this.#paths.length && paths.every((path, index) => path === this.#paths[index])) return;
      await this.#write(paths);
      this.#paths = paths;
      this.changed();
    });
  }

  #serial(task: () => Promise<void>): Promise<void> {
    const run = this.#queue.then(task, task);
    this.#queue = run.catch(() => {});
    return run;
  }

  async #write(paths: readonly string[]): Promise<void> {
    await ensureDirectory(this.directory);
    await writeOwnFile(this.file, `${JSON.stringify({ version: 1, paths }, null, 2)}\n`);
  }
}

/** `first` then `then`, each file once, at most `max`. */
function merge(first: readonly string[], then: readonly string[], max: number): string[] {
  const seen = new Set<string>();
  const paths: string[] = [];
  for (const path of [...first, ...then]) {
    const key = pathKey(path);
    if (seen.has(key)) continue;
    seen.add(key);
    paths.push(path);
    if (paths.length === max) break;
  }
  return paths;
}
