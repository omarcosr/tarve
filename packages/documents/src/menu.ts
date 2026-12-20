import type { MenuBarItem } from "@tarve/core";
import { basename } from "node:path";

/** What the package does, as errors name it. */
export type DocumentAction = "new" | "open" | "save" | "saveAs" | "revert" | "close" | "autosave" | "recover" | "recent" | "quit";

/** Every text the package shows: the File menu (`&` marks an access key) and its prompts. */
export interface DocumentLabels {
  file: string;
  new: string;
  open: string;
  openRecent: string;
  clearRecent: string;
  save: string;
  saveAs: string;
  revert: string;
  close: string;
  quit: string;
  /** The jump list category of recent documents. */
  recentCategory: string;
  /** The title of the `index`th untitled document open (1, 2…). */
  untitled(index: number): string;
  savePrompt(title: string): string;
  savePromptDetail: string;
  saveButton: string;
  dontSaveButton: string;
  cancelButton: string;
  revertPrompt(title: string): string;
  revertPromptDetail: string;
  revertButton: string;
  /** Saving a file another program changed. */
  changedPrompt(title: string): string;
  changedPromptDetail: string;
  overwriteButton: string;
  reloadButton: string;
  recoverPrompt(count: number): string;
  restoreButton: string;
  discardButton: string;
  laterButton: string;
  failed(action: DocumentAction, title: string | undefined): string;
}

const VERBS: Record<DocumentAction, string> = {
  new: "create", open: "open", save: "save", saveAs: "save", revert: "revert", close: "close",
  autosave: "autosave", recover: "recover", recent: "update the recent documents for", quit: "quit with",
};

export function defaultLabels(platform: string = process.platform): DocumentLabels {
  return {
    file: "&File",
    new: "&New",
    open: "&Open…",
    openRecent: "Open &Recent",
    clearRecent: "&Clear Recent",
    save: "&Save",
    saveAs: "Save &As…",
    revert: "Re&vert",
    close: "&Close",
    quit: platform === "win32" ? "E&xit" : "&Quit",
    recentCategory: "Recent",
    untitled: index => index === 1 ? "Untitled" : `Untitled ${index}`,
    savePrompt: title => `Do you want to save the changes to "${title}"?`,
    savePromptDetail: "Your changes will be lost if you don't save them.",
    saveButton: "Save",
    dontSaveButton: "Don't Save",
    cancelButton: "Cancel",
    revertPrompt: title => `Revert "${title}" to the saved version?`,
    revertPromptDetail: "Your unsaved changes will be lost.",
    revertButton: "Revert",
    changedPrompt: title => `"${title}" was changed by another program. Do you want to overwrite it?`,
    changedPromptDetail: "Overwrite replaces the other program's changes; Reload opens them and drops yours.",
    overwriteButton: "Overwrite",
    reloadButton: "Reload",
    recoverPrompt: count => count === 1 ? "A document was not saved when the app last closed." : `${count} documents were not saved when the app last closed.`,
    restoreButton: "Restore",
    discardButton: "Discard",
    laterButton: "Later",
    failed: (action, title) => `Could not ${VERBS[action]} ${title ? `"${title}"` : "the document"}.`,
  };
}

/** The File menu's keys on this platform: Ctrl on Windows and Linux, Cmd on macOS. Exit has none on Windows (Alt+F4 closes the window). */
export interface FileMenuAccelerators { new: string; open: string; save: string; saveAs: string; close: string; quit?: string }

export function fileMenuAccelerators(platform: string = process.platform): FileMenuAccelerators {
  const mod = platform === "darwin" ? "Cmd" : "Ctrl";
  return {
    new: `${mod}+N`, open: `${mod}+O`, save: `${mod}+S`, saveAs: `${mod}+Shift+S`, close: `${mod}+W`,
    ...platform === "win32" ? {} : { quit: `${mod}+Q` },
  };
}

/** What the File menu shows: the document it acts on and the recent files. */
export interface FileMenuState {
  document: { dirty: boolean; path: string | undefined } | undefined;
  /** Undefined when the app keeps no recent list. */
  recent: readonly string[] | undefined;
  quit: boolean;
}

export interface FileMenuHandlers {
  newDocument(): void;
  open(): void;
  openRecent(path: string): void;
  clearRecent(): void;
  save(): void;
  saveAs(): void;
  revert(): void;
  close(): void;
  quit(): void;
}

const escape = (text: string) => text.replaceAll("&", "&&");

/** The recent files as menu labels: the file name, or the whole path where two share a name; 1-9 are access keys. */
function recentLabels(paths: readonly string[]): string[] {
  const names = paths.map(path => basename(path));
  return paths.map((path, index) => {
    const name = names.filter(other => other === names[index]).length > 1 ? path : names[index]!;
    return index < 9 ? `&${index + 1} ${escape(name)}` : escape(name);
  });
}

export function buildFileMenu(labels: DocumentLabels, keys: FileMenuAccelerators, state: FileMenuState, run: FileMenuHandlers): MenuBarItem {
  const document = state.document;
  const items: MenuBarItem[] = [
    { id: "documents-new", label: labels.new, accelerator: keys.new, onSelect: run.newDocument },
    { id: "documents-open", label: labels.open, accelerator: keys.open, onSelect: run.open },
  ];
  if (state.recent) {
    const recent = state.recent;
    items.push(recent.length
      ? {
        label: labels.openRecent,
        items: [
          ...recentLabels(recent).map((label, index): MenuBarItem => ({ id: `documents-recent-${index}`, label, onSelect: () => run.openRecent(recent[index]!) })),
          { type: "separator" },
          { id: "documents-clear-recent", label: labels.clearRecent, onSelect: run.clearRecent },
        ],
      }
      : { id: "documents-recent", label: labels.openRecent, disabled: true });
  }
  items.push(
    { type: "separator" },
    { id: "documents-save", label: labels.save, accelerator: keys.save, disabled: !document, onSelect: run.save },
    { id: "documents-save-as", label: labels.saveAs, accelerator: keys.saveAs, disabled: !document, onSelect: run.saveAs },
    { id: "documents-revert", label: labels.revert, disabled: !document?.path || !document.dirty, onSelect: run.revert },
    { type: "separator" },
    { id: "documents-close", label: labels.close, accelerator: keys.close, disabled: !document, onSelect: run.close },
  );
  if (state.quit) items.push({ type: "separator" }, { id: "documents-quit", label: labels.quit, ...keys.quit ? { accelerator: keys.quit } : {}, onSelect: run.quit });
  return { label: labels.file, items };
}
