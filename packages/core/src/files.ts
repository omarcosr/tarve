/**
 * The file manager's services as plain functions, acting through the running app like
 * `app.showInFolder(...)` and the others on `AppHandle`: Windows and Linux; macOS and Android
 * answer `{ supported: false }`.
 */
import { activeApp } from "./device";
import type { FileIconOptions, FileIconResult, FileResult, StandardDirectoriesResult } from "./app/files";

export type { FileIcon, FileIconOptions, FileIconResult, FileResult, StandardDirectories, StandardDirectoriesResult } from "./app/files";

/** Opens the file manager on the folder holding `path`, `path` selected. */
export async function showInFolder(path: string): Promise<FileResult> {
  return activeApp().showInFolder(path);
}

/** Moves `path` to the trash (the Recycle Bin on Windows), where the user can restore it; never deletes for good. */
export async function moveToTrash(path: string): Promise<FileResult> {
  return activeApp().moveToTrash(path);
}

/** A file's (`{ path }`) or file type's (`{ extension }`) icon as RGBA for `<Image src={icon}>`. */
export async function fileIcon(options: FileIconOptions): Promise<FileIconResult> {
  return activeApp().fileIcon(options);
}

/** The user's documents, downloads, desktop, pictures, music and videos folders, and the app's own. */
export async function standardDirectories(): Promise<StandardDirectoriesResult> {
  return activeApp().standardDirectories();
}
