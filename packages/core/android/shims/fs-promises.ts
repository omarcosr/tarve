/** node:fs/promises on Android: the synchronous calls (files are local and small), as promises. */
import * as fs from "./fs";

const later = <T>(call: () => T): Promise<T> => new Promise((resolve, reject) => {
  try {
    resolve(call());
  } catch (error) {
    reject(error);
  }
});

export const readFile = (path: string, options?: Parameters<typeof fs.readFileSync>[1]) => later(() => fs.readFileSync(path, options));
export const writeFile = (path: string, data: string | Uint8Array, options?: Parameters<typeof fs.writeFileSync>[2]) => later(() => fs.writeFileSync(path, data, options));
export const appendFile = (path: string, data: string | Uint8Array) => later(() => fs.appendFileSync(path, data));
export const mkdir = (path: string, options?: { recursive?: boolean }) => later(() => fs.mkdirSync(path, options));
export const mkdtemp = (prefix: string) => later(() => fs.mkdtempSync(prefix));
export const rm = (path: string, options?: { force?: boolean; recursive?: boolean }) => later(() => fs.rmSync(path, options));
export const rmdir = (path: string, options?: { recursive?: boolean }) => later(() => fs.rmdirSync(path, options));
export const unlink = (path: string) => later(() => fs.unlinkSync(path));
export const rename = (from: string, to: string) => later(() => fs.renameSync(from, to));
export const copyFile = (from: string, to: string) => later(() => fs.copyFileSync(from, to));
export const stat = (path: string) => later(() => fs.statSync(path));
export const lstat = stat;
export const access = (path: string, mode?: number) => later(() => fs.accessSync(path, mode));
export const readdir = (path: string, options?: Parameters<typeof fs.readdirSync>[1]) => later(() => fs.readdirSync(path, options));
export const realpath = (path: string) => later(() => fs.realpathSync(path));
export const chmod = (path: string, mode: number | string) => later(() => fs.chmodSync(path, mode));
export const chown = (path: string, uid: number, gid: number) => later(() => fs.chownSync(path, uid, gid));

function abortError(reason: unknown): Error {
  return Object.assign(new Error("The operation was aborted"), { name: "AbortError", code: "ABORT_ERR", cause: reason });
}

export interface WatchOptions extends fs.WatchOptions {
  /** Changes held for a consumer that has not taken them (default 2048), as Node's. */
  maxQueue?: number;
  /** A change past `maxQueue`: `"ignore"` drops it with a warning (the default), `"error"` makes the next iteration throw ERR_FS_WATCH_QUEUE_OVERFLOW, as Node's code reads the option. */
  overflow?: "ignore" | "error";
}

/** node:fs/promises `watch`: the changes of `fs.watch` as `{ eventType, filename }`, until `signal` aborts (an AbortError) or the loop stops. */
export async function* watch(filename: string | URL, options: WatchOptions = {}): AsyncGenerator<{ eventType: "rename" | "change"; filename: fs.WatchFilename }> {
  const { signal, maxQueue = 2048, overflow = "ignore" } = options;
  if (typeof maxQueue !== "number") throw Object.assign(new TypeError(`The "options.maxQueue" property must be of type number. Received ${typeof maxQueue}`), { code: "ERR_INVALID_ARG_TYPE" });
  if (!Number.isInteger(maxQueue)) throw Object.assign(new RangeError(`The value of "options.maxQueue" is out of range. It must be an integer. Received ${maxQueue}`), { code: "ERR_OUT_OF_RANGE" });
  if (overflow !== "ignore" && overflow !== "error") {
    throw Object.assign(new TypeError(`The property 'options.overflow' must be one of: 'ignore', 'error'. Received ${String(overflow)}`), { code: "ERR_INVALID_ARG_VALUE" });
  }
  if (signal?.aborted) throw abortError(signal.reason);
  const queue: ({ eventType: "rename" | "change"; filename: fs.WatchFilename } | Error)[] = [];
  let wake: (() => void) | undefined;
  const watcher = fs.watch(filename, { persistent: options.persistent, recursive: options.recursive, encoding: options.encoding }, (eventType, name) => {
    if (queue.length < maxQueue) queue.push({ eventType, filename: name });
    else if (overflow === "error") {
      queue.length = 0;
      queue.push(Object.assign(new Error(`fs.watch() queued more than ${maxQueue} events`), { code: "ERR_FS_WATCH_QUEUE_OVERFLOW" }));
    } else {
      process.emitWarning("fs.watch maxQueue exceeded");
      return;
    }
    wake?.();
  });
  const onAbort = () => wake?.();
  signal?.addEventListener("abort", onAbort);
  try {
    for (;;) {
      while (queue.length) {
        const item = queue.shift()!;
        if (item instanceof Error) throw item;
        yield item;
      }
      if (signal?.aborted) throw abortError(signal.reason);
      await new Promise<void>(resolve => { wake = resolve; });
      wake = undefined;
    }
  } finally {
    signal?.removeEventListener("abort", onAbort);
    watcher.close();
  }
}

export default { access, appendFile, chmod, chown, copyFile, lstat, mkdir, mkdtemp, readFile, readdir, realpath, rename, rm, rmdir, stat, unlink, watch, writeFile };
