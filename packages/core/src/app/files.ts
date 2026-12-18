// The file manager's services with one shape on Windows and Linux: show a file in its folder, move
// one to the trash, a file's or a file type's icon as pixels, and the user's standard directories.
// Where the platform has none (macOS, Android) the answer is `{ supported: false }`, never an
// exception; a failure is `error`.
import { isAbsolute, join, resolve } from "node:path";
import type { NativeCommand, NativeEvent, NativeStandardDirectories } from "../protocol";
import { eventBytes } from "../bridge/bytes";
import { appDirectoryName } from "../window-state";

/** `supported: false` where the platform has none (macOS, Android); `error` when it failed. */
export interface FileResult { supported: boolean; error?: string }

export interface FileIconOptions {
  /** A file or folder (relative paths resolve against the working directory): its own icon. */
  path?: string;
  /** A file type (`"pdf"` or `".pdf"`): the icon its files show. */
  extension?: string;
  /** Pixels a side, 1-256; default 32. */
  size?: number;
}
/** An icon's pixels, ready for `<Image src={icon}>`: premultiplied RGBA, `width` x `height` (the size asked for). */
export interface FileIcon { rgba: Uint8Array; width: number; height: number; premultiplied: true }
export interface FileIconResult { supported: boolean; icon?: FileIcon; error?: string }

/**
 * The user's directories: the system's (`NativeStandardDirectories`) and this app's own folder
 * under `config`, `data` and `cache` (`appConfig`, `appData`, `appCache`), named by `createApp`'s
 * `appIdentity.id`, else package.json `tarve.appId`, its name or the script's name (the Go host:
 * `AppIdentity.ID`, else the executable's name). Nothing is created.
 */
export interface StandardDirectories extends NativeStandardDirectories { appConfig: string; appData: string; appCache: string }
export interface StandardDirectoriesResult { supported: boolean; directories?: StandardDirectories; error?: string }

export interface FileRequests {
  showInFolder(path: string): Promise<FileResult>;
  moveToTrash(path: string): Promise<FileResult>;
  fileIcon(options: FileIconOptions): Promise<FileIconResult>;
  standardDirectories(): Promise<StandardDirectoriesResult>;
}

export interface FileRequestsOptions {
  request(command: NativeCommand & { requestId: string }, timeoutMs: number | null): Promise<NativeEvent>;
}

function answer<T extends NativeEvent["type"]>(event: NativeEvent, type: T): Extract<NativeEvent, { type: T }> {
  if (event.type !== type) throw new Error(`Unexpected native ${type} response`);
  return event as Extract<NativeEvent, { type: T }>;
}

function outcome(event: { supported: boolean; error?: string }): FileResult {
  return { supported: event.supported, ...event.error ? { error: event.error } : {} };
}

// Native spells an absolute path the system's way (`C:/a/../b`, `\\?\C:\b`) and refuses `/x` on
// Windows, which names no drive: only a relative path is resolved here.
function absolutePath(path: string, call: string): string {
  if (typeof path !== "string" || !path) throw new TypeError(`${call} needs a path`);
  return isAbsolute(path) ? path : resolve(path);
}

/** Recycling a large folder first measures all of it. */
const TRASH_TIMEOUT_MS = 120_000;

export function createFileRequests({ request }: FileRequestsOptions): FileRequests {
  return {
    async showInFolder(path) {
      const command = { type: "showInFolder", requestId: crypto.randomUUID(), path: absolutePath(path, "showInFolder") } as const;
      return outcome(answer(await request(command, 30_000), "showInFolder"));
    },

    async moveToTrash(path) {
      const command = { type: "moveToTrash", requestId: crypto.randomUUID(), path: absolutePath(path, "moveToTrash") } as const;
      return outcome(answer(await request(command, TRASH_TIMEOUT_MS), "moveToTrash"));
    },

    async fileIcon(options) {
      const { path, extension, size = 32 } = options ?? {};
      if ((path === undefined) === (extension === undefined)) throw new TypeError("fileIcon needs either a path or an extension");
      if (extension !== undefined && (typeof extension !== "string" || !extension.replace(/^\./, ""))) throw new TypeError("fileIcon extension must be a file extension");
      if (!Number.isInteger(size) || size < 1 || size > 256) throw new RangeError("fileIcon size must be a whole number of pixels from 1 to 256");
      const command = {
        type: "fileIcon", requestId: crypto.randomUUID(), size,
        ...path !== undefined ? { path: absolutePath(path, "fileIcon") } : { extension: extension! },
      } as const;
      const event = answer(await request(command, 30_000), "fileIcon");
      if (event.rgba === undefined || event.error) return outcome(event);
      return { supported: true, icon: { rgba: eventBytes(event.rgba), width: event.width!, height: event.height!, premultiplied: true } };
    },

    async standardDirectories() {
      const event = answer(await request({ type: "standardDirectories", requestId: crypto.randomUUID() }, 30_000), "standardDirectories");
      if (!event.directories || event.error) return outcome(event);
      const name = appDirectoryName();
      const directories: StandardDirectories = {
        ...event.directories,
        appConfig: join(event.directories.config, name),
        appData: join(event.directories.data, name),
        appCache: join(event.directories.cache, name),
      };
      return { supported: true, directories };
    },
  };
}
