import {
  appConfigDirectory, Window,
  type AppHandle, type FileDialogFilter, type JumpList, type JumpListItem, type MenuBarItem, type MenuBarOptions,
  type OpenEvent, type OpenWindowOptions, type QuitRequest, type VNode, type WindowCloseRequestEvent,
} from "@tarve/core";
import { basename, dirname, join } from "node:path";
import { AutosaveTimers, systemClock, type Clock } from "./autosave";
import { absolute, fileKey, isMissing, pathKey, readBytes, sameStamp, stamp, writeAtomic, type FileStamp } from "./files";
import { RevisionHistory, type ChangeKind } from "./history";
import { buildFileMenu, defaultLabels, fileMenuAccelerators, type DocumentAction, type DocumentLabels } from "./menu";
import { RecentStore } from "./recent";
import { RecoveryStore, type RecoveryEntry } from "./recovery";

/** How a document's content is made, read from a file and written to one. */
export interface DocumentFormat<T> {
  /** The content of a new document. */
  create(): T;
  read(bytes: Uint8Array, path: string): T | PromiseLike<T>;
  write(content: T): string | Uint8Array | PromiseLike<string | Uint8Array>;
}

/**
 * `"recovery"` (default): unsaved changes go to a recovery file of their own, in the app's
 * folder; the document's file changes only on Save. `"in-place"`: a document with a file is
 * saved to it; an untitled one still goes to a recovery file.
 */
export type AutosaveMode = "recovery" | "in-place";

export interface AutosaveOptions {
  /** Ms after the last change. Default 1000. */
  delay?: number;
  /** Ms at most after the first of a run of changes, however long it goes on. Default 10000. */
  maxDelay?: number;
  mode?: AutosaveMode;
}

export type CloseAnswer = "save" | "discard" | "cancel";
/** Why a dirty document is asked about: it closes, or the app quits. */
export type CloseReason = "close" | "quit";
/** Saving a file another program changed: write over it, read it again (the unsaved changes go), or neither. */
export type FileChangedAnswer = "overwrite" | "reload" | "cancel";

/** The document's file changed on disk since it was opened or saved (another program wrote it), so it was not written. */
export class FileChangedError extends Error {
  override readonly name = "FileChangedError";
  constructor(readonly path: string) {
    super(`"${basename(path)}" changed on disk since it was opened or last saved`);
  }
}

/** The app handle parts the package uses: an `AppHandle` from `createApp` (or a window `openWindow` opened). */
export type DocumentsApp = Pick<AppHandle,
  | "update" | "menuBar" | "messageBox" | "openFileDialog" | "saveFileDialog" | "onQuitRequest" | "onSessionEnd"
  | "onOpenFiles" | "quit" | "setJumpList" | "openWindow" | "close" | "closed" | "activate" | "onFocusChange">;

export interface ErrorContext<T> {
  action: DocumentAction;
  document?: Document<T>;
}

export interface DocumentsOptions<T> extends DocumentFormat<T> {
  /** Filters of the Open and Save As dialogs; the first one's first extension names untitled files. */
  filters?: FileDialogFilter[];
  /** Where the recent list and recovery files live. Default `<appConfigDirectory()>/documents`. */
  directory?: string;
  /** Default on (`{}`); `false` writes nothing until Save, and so recovers nothing after a crash. */
  autosave?: false | AutosaveOptions;
  /** Default on, 10 files; `false` keeps no list. */
  recent?: false | { max?: number };
  /** Undo steps each document keeps. Default 100. */
  history?: { limit?: number };
  /**
   * Shows a document the package opened itself: File > New, Open…, Open Recent, a file the OS
   * asked the app to open, a restored one. Default: it becomes `active`. A window-per-document
   * app opens its window here (`doc => docs.openWindow(doc, view)`).
   */
  show?(doc: Document<T>): void;
  /** The title `openWindow` gives a document's window. Default `*name` while dirty, else `name`. */
  windowTitle?(doc: Document<T>): string;
  /** Asks whether to save a dirty document that closes. Default: a message box (Save, Don't Save, Cancel). */
  confirmClose?(doc: Document<T>, context: { reason: CloseReason; app: DocumentsApp | undefined }): CloseAnswer | PromiseLike<CloseAnswer>;
  /**
   * Asks what Save does with a file another program changed since the document read or wrote it.
   * Default: a message box (Overwrite, Reload, Cancel).
   */
  confirmFileChanged?(doc: Document<T>, context: { app: DocumentsApp | undefined }): FileChangedAnswer | PromiseLike<FileChangedAnswer>;
  /**
   * A failure of something the user asked for through the package (a menu item, a prompt, an
   * autosave). Default: logged, and shown in a message box (autosave failures are only logged).
   * An in-place autosave that could not write the file (a `FileChangedError` when another program
   * changed it) wrote the recovery file instead.
   */
  onError?(error: unknown, context: ErrorContext<T>): void;
  /** After each autosave reached the disk: the document's own file (`"in-place"`) or its recovery file. */
  onAutosave?(doc: Document<T>, saved: { mode: AutosaveMode; version: number }): void;
  labels?: Partial<DocumentLabels>;
  /** Autosave's timers. Default the system's. */
  clock?: Clock;
}

export interface EditOptions {
  /** Joins the previous edit as one undo step (typing), unless that one is the saved state. */
  merge?: boolean;
}

export interface CloseOptions {
  /** Ask about unsaved changes first (default); `false` discards them. */
  prompt?: boolean;
}

export interface Document<T> {
  readonly id: string;
  /** Its file; undefined until an untitled document is saved. */
  readonly path: string | undefined;
  /** The file's name, or "Untitled" (numbered among the untitled documents open). */
  readonly title: string;
  readonly content: T;
  /** It differs from its file (or, untitled, from empty): an undo back to the saved state makes it clean. */
  readonly dirty: boolean;
  /** Counts every change of the content. */
  readonly version: number;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** Restored after a crash: the content came from a recovery file, not from `path`. */
  readonly recovered: boolean;
  readonly closed: boolean;
  /** The window `openWindow` opened for it. */
  readonly window: AppHandle | undefined;
  /** A new undoable state. */
  edit(content: T, options?: EditOptions): void;
  undo(): boolean;
  redo(): boolean;
  /** Keeps the dirty state right for an editor with its own undo: its edit, undo or redo left `content`. */
  track(change: ChangeKind, content: T): void;
  /**
   * Writes the file (atomically); untitled, asks where first. A file another program changed
   * since is not written over without asking (`confirmFileChanged`). False when not saved.
   */
  save(): Promise<boolean>;
  /** Writes to `path`, or to a file the Save As dialog asks for. */
  saveAs(path?: string): Promise<boolean>;
  /** Reads the file again: the unsaved changes and the undo steps go. */
  revert(): Promise<void>;
  /** Closes it, asking about unsaved changes first unless `prompt: false`. False when kept open. */
  close(options?: CloseOptions): Promise<boolean>;
  /** Every change: content, dirty state, path, closing. */
  subscribe(listener: (doc: Document<T>) => void): () => void;
}

/** An unsaved document a crash (or the session's end) left behind. */
export interface RecoveredDocument<T> {
  /** Its file when it had one. */
  readonly path: string | undefined;
  readonly title: string;
  readonly content: T;
  /** When the recovery copy was written. */
  readonly savedAt: Date;
  /** Opens it again, dirty, with its file's path; the copy keeps it safe until saved. */
  restore(): Promise<Document<T>>;
  /** Deletes the copy. */
  discard(): Promise<void>;
}

/** What the File menu runs, for toolbars and shortcuts too: failures go to `onError`. Each acts on `doc` or the active document. */
export interface DocumentCommands<T> {
  newDocument(): Document<T> | undefined;
  open(): Promise<Document<T> | undefined>;
  openRecent(path: string): Promise<Document<T> | undefined>;
  save(doc?: Document<T>): Promise<boolean>;
  saveAs(doc?: Document<T>): Promise<boolean>;
  /** Asks first when there are unsaved changes. */
  revert(doc?: Document<T>): Promise<boolean>;
  close(doc?: Document<T>): Promise<boolean>;
  /** Quits the attached app: dirty documents are asked about first. */
  quit(): void;
}

export interface FileMenuOptions<T> {
  /** The document Save, Revert and Close act on. Default the active one. */
  document?: Document<T>;
  /** An Exit (Quit) item at the end. Default true. */
  quit?: boolean;
}

/** A window's menu bar: `true` for the File menu alone, or the bar with the File menu among the app's menus. */
export type MenuBarLayout = boolean | ((file: MenuBarItem) => readonly MenuBarItem[]);

export interface AttachOptions {
  /** The app window's menu bar, kept up to date. Default none. */
  menu?: MenuBarLayout;
  menuOptions?: MenuBarOptions;
  /** Windows: the recent documents as a jump list category, after the app's `tasks`. Default on. */
  jumpList?: boolean | { title?: string; tasks?: readonly JumpListItem[] };
}

export interface DocumentWindowOptions extends OpenWindowOptions {
  /** The window's menu bar, for this document. Default none. */
  menu?: MenuBarLayout;
  menuOptions?: MenuBarOptions;
}

export interface Documents<T> {
  readonly documents: readonly Document<T>[];
  /** The document the File menu acts on: the last one opened, created or focused (its window). */
  active: Document<T> | undefined;
  /** Recent files, newest first; loaded by `attach` or `loadRecent`. */
  readonly recent: readonly string[];
  /** Some document is dirty. */
  readonly dirty: boolean;
  /** Where the recent list and recovery files live. */
  readonly directory: string;
  readonly commands: DocumentCommands<T>;
  /**
   * For the app's first window (`<Window onCloseRequest={docs.onCloseRequest}>`): closing it with
   * unsaved documents quits through the attached app, which asks about each first.
   */
  readonly onCloseRequest: (event: WindowCloseRequestEvent) => void;
  /** A new untitled document (clean until edited), now active. */
  create(content?: T): Document<T>;
  /** Opens `path` (or the file the Open dialog picks), or returns it when already open; now active. */
  open(path?: string): Promise<Document<T> | undefined>;
  get(path: string): Document<T> | undefined;
  /** Closes every document, asking about each dirty one; false when one stays open. */
  closeAll(options?: CloseOptions): Promise<boolean>;
  /** What earlier runs left unsaved: offer it at launch. */
  recoverable(): Promise<RecoveredDocument<T>[]>;
  /** Asks (a message box) whether to restore what earlier runs left unsaved; returns what was restored. */
  offerRecovery(): Promise<Document<T>[]>;
  /** Reads the recent list, dropping files that are gone. */
  loadRecent(): Promise<readonly string[]>;
  removeRecent(paths: readonly string[]): Promise<void>;
  clearRecent(): Promise<void>;
  /** The File menu for the state now: New, Open…, Open Recent, Save, Save As…, Revert, Close, Exit. */
  fileMenu(options?: FileMenuOptions<T>): MenuBarItem;
  /**
   * Ties the documents to the app: quitting asks about dirty documents (and stays when one is
   * cancelled), the session's end writes their recovery files, files the OS opens become
   * documents, the recent list loads (and fills the jump list), and `menu` keeps a File menu.
   * Returns what undoes it.
   */
  attach(app: DocumentsApp, options?: AttachOptions): () => void;
  /**
   * Opens `doc` in a window of its own (or brings its window forward): `view` renders a `<Window>`,
   * which gets the document's title and a close request that asks about unsaved changes. Focusing
   * it makes `doc` active; closing it closes `doc`.
   */
  openWindow(doc: Document<T>, view: (doc: Document<T>) => VNode, options?: DocumentWindowOptions): AppHandle;
  /** Writes every dirty document's autosave now. */
  flush(): Promise<void>;
  /** Documents opened, closed, activated, their dirty state, paths, the recent list. */
  subscribe(listener: () => void): () => void;
  dispose(): void;
}

interface DocumentInit<T> {
  path?: string;
  key?: string;
  disk?: FileStamp;
  content: T;
  saved: boolean;
  recovered?: boolean;
}

class DocumentImpl<T> implements Document<T> {
  readonly id: string;
  path: string | undefined;
  /** Its file's identity (fileKey): one file is one document, whatever path names it. */
  key: string | undefined;
  /** Its file as last read or written. */
  disk: FileStamp | undefined;
  /** Its number among the untitled documents (1 is "Untitled"); 0 once it has a file. */
  untitled = 0;
  content: T;
  version = 0;
  recovered: boolean;
  closed = false;
  window: AppHandle | undefined;
  readonly history: RevisionHistory<T>;
  /** dirty, path, title, undo state, closed: what the menus and windows show. */
  shown = "";
  #listeners = new Set<(doc: Document<T>) => void>();
  /** Its writes (saves, autosaves, recovery files) and reverts, one at a time, and how many are asked for. */
  #queue: Promise<unknown> = Promise.resolve();
  #queued = 0;
  /** Reverts asked for: an autosave that has not written yet when one is asked for is dropped. */
  reverts = 0;

  constructor(readonly owner: DocumentsManager<T>, id: string, init: DocumentInit<T>, limit: number) {
    this.id = id;
    this.path = init.path;
    this.key = init.key;
    this.disk = init.disk;
    this.content = init.content;
    this.recovered = init.recovered ?? false;
    this.history = new RevisionHistory(init.content, limit, init.saved);
  }

  get title(): string {
    return this.path ? basename(this.path) : this.owner.labels.untitled(this.untitled);
  }
  get dirty(): boolean { return this.history.dirty; }
  get canUndo(): boolean { return this.history.canUndo; }
  get canRedo(): boolean { return this.history.canRedo; }

  edit(content: T, options: EditOptions = {}): void {
    this.#open("edit");
    this.history.edit(content, options.merge);
    this.#set(content);
  }

  undo(): boolean {
    this.#open("undo");
    const state = this.history.undo();
    if (!state) return false;
    this.#set(state.content);
    return true;
  }

  redo(): boolean {
    this.#open("redo");
    const state = this.history.redo();
    if (!state) return false;
    this.#set(state.content);
    return true;
  }

  track(change: ChangeKind, content: T): void {
    this.#open("track");
    if (change === "edit") this.history.edit(undefined);
    else if (change === "undo" || change === "redo") this.history.step(change === "undo" ? -1 : 1);
    else throw new TypeError(`track: unknown change "${String(change)}"`);
    this.#set(content);
  }

  save(): Promise<boolean> {
    return this.owner.save(this, undefined, false);
  }

  saveAs(path?: string): Promise<boolean> {
    return this.owner.save(this, path, true);
  }

  revert(): Promise<void> {
    return this.owner.revert(this);
  }

  close(options?: CloseOptions): Promise<boolean> {
    return this.owner.close(this, options);
  }

  subscribe(listener: (doc: Document<T>) => void): () => void {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  }

  /** Runs `task` after those asked for before it; at once when none is left, so it starts with the document as it is now. */
  serial<R>(task: () => Promise<R>): Promise<R> {
    const run = this.#queued++ ? this.#queue.then(task, task) : task();
    const settle = () => { this.#queued--; };
    this.#queue = run.then(settle, settle);
    return run;
  }

  /** The content of `revision` reached `path`. */
  saved(revision: number, path: string, key: string, disk: FileStamp | undefined): void {
    this.history.markSaved(revision);
    this.path = path;
    this.key = key;
    this.disk = disk;
    this.untitled = 0;
    this.recovered = false;
    this.notify(false);
  }

  reverted(content: T, disk: FileStamp | undefined): void {
    this.history.reset(content);
    this.disk = disk;
    this.recovered = false;
    this.#set(content);
  }

  notify(contentChanged: boolean): void {
    this.owner.changed(this, contentChanged);
    for (const listener of [...this.#listeners]) listener(this);
  }

  #set(content: T): void {
    this.content = content;
    this.version++;
    this.notify(true);
  }

  #open(action: string): void {
    if (this.closed) throw new Error(`${action}: "${this.title}" is closed`);
  }
}

const DEFAULT_DELAY = 1000;
const DEFAULT_MAX_DELAY = 10_000;
const DEFAULT_RECENT = 10;
const DEFAULT_HISTORY = 100;

class DocumentsManager<T> implements Documents<T> {
  readonly labels: DocumentLabels;
  readonly commands: DocumentCommands<T>;
  #clock: Clock;
  #directory: string | undefined;
  #docs: DocumentImpl<T>[] = [];
  #active: DocumentImpl<T> | undefined;
  #nextId = 0;
  #listeners = new Set<() => void>();
  #autosave: AutosaveTimers<DocumentImpl<T>> | undefined;
  #mode: AutosaveMode;
  #recovery: RecoveryStore | undefined;
  /** The version each document's recovery file holds. */
  #copied = new Map<DocumentImpl<T>, number>();
  /** The last autosave asked for of each document. */
  #autosaving = new Map<DocumentImpl<T>, { version: number; done: Promise<void> }>();
  /** The version each in-place autosave that failed was of: that version goes to the recovery file. */
  #tried = new Map<DocumentImpl<T>, number>();
  /** The questions open about each document (#asking), and those whose autosave came due meanwhile. */
  #prompts = new Map<DocumentImpl<T>, number>();
  #held = new Set<DocumentImpl<T>>();
  #recent: RecentStore | undefined;
  /** Documents the user chose not to save while quitting, at the version they had then. */
  #discarded = new Map<DocumentImpl<T>, number>();
  #app: DocumentsApp | undefined;
  #detach: (() => void) | undefined;
  #menus = new Set<{ target: DocumentsApp; build: () => readonly MenuBarItem[]; options?: MenuBarOptions; shown?: string }>();
  #jumpList: { title?: string; tasks?: readonly JumpListItem[] } | undefined;
  /** What the jump list was last set to: an unchanged one is not set again. */
  #jumpListSent: string | undefined;
  #jumpListWanted = false;
  #jumpListRunning = false;
  #reviewing = false;
  #quitApproved = false;
  #disposed = false;

  constructor(private readonly options: DocumentsOptions<T>) {
    this.labels = { ...defaultLabels(), ...options.labels };
    this.#clock = options.clock ?? systemClock;
    this.#directory = options.directory;
    const autosave = options.autosave ?? {};
    this.#mode = autosave ? autosave.mode ?? "recovery" : "recovery";
    if (autosave) {
      const delay = autosave.delay ?? DEFAULT_DELAY;
      this.#autosave = new AutosaveTimers(this.#clock, delay, Math.max(delay, autosave.maxDelay ?? DEFAULT_MAX_DELAY), doc => {
        void this.#autosaveNow(doc).catch(error => this.#report(error, { action: "autosave", document: doc }));
      });
    }
    this.commands = {
      newDocument: () => this.#attempt("new", undefined, () => {
        const doc = this.create();
        this.#show(doc);
        return doc;
      }),
      open: async () => await this.#attemptAsync("open", undefined, async () => {
        const doc = await this.open();
        if (doc) this.#show(doc);
        return doc;
      }),
      openRecent: async path => await this.#attemptAsync("open", undefined, async () => {
        const doc = await this.open(path);
        if (doc) this.#show(doc);
        return doc;
      }),
      save: async doc => {
        const target = this.#target(doc);
        return !!target && (await this.#attemptAsync("save", target, () => this.save(target, undefined, false)) ?? false);
      },
      saveAs: async doc => {
        const target = this.#target(doc);
        return !!target && (await this.#attemptAsync("saveAs", target, () => this.save(target, undefined, true)) ?? false);
      },
      revert: async doc => {
        const target = this.#target(doc);
        if (!target?.path) return false;
        return await this.#attemptAsync("revert", target, async () => {
          if (target.dirty && !await this.#asking(target, () => this.#confirmRevert(target))) return false;
          await this.revert(target);
          return true;
        }) ?? false;
      },
      close: async doc => {
        const target = this.#target(doc);
        return !!target && (await this.#attemptAsync("close", target, () => this.close(target)) ?? false);
      },
      quit: () => { this.#app?.quit(); },
    };
  }

  get documents(): readonly Document<T>[] { return this.#docs; }
  get active(): Document<T> | undefined { return this.#active; }
  set active(doc: Document<T> | undefined) {
    const next = doc === undefined ? undefined : this.#own(doc);
    if (next?.closed) throw new Error(`"${next.title}" is closed`);
    if (next === this.#active) return;
    this.#active = next;
    this.#stateChanged();
  }
  get recent(): readonly string[] { return this.#recent?.paths ?? []; }
  get dirty(): boolean { return this.#docs.some(doc => doc.dirty); }
  get directory(): string {
    return this.#directory ??= join(appConfigDirectory(), "documents");
  }

  readonly onCloseRequest = (event: WindowCloseRequestEvent): void => {
    if (event.defaultPrevented || !this.#app || !this.#unresolved().length) return;
    event.preventDefault();
    this.#app.quit();
  };

  create(content: T = this.options.create()): Document<T> {
    return this.#add({ content, saved: true });
  }

  async open(path?: string): Promise<Document<T> | undefined> {
    if (path === undefined) {
      const app = this.#app;
      if (!app) throw new Error("open() without a path asks through the Open dialog: attach an app first");
      path = await app.openFileDialog({
        ...this.options.filters ? { filters: this.options.filters } : {},
        ...this.#active?.path ? { directory: dirname(this.#active.path) } : {},
      });
      if (!path) return undefined;
    }
    const full = absolute(path);
    const key = await fileKey(full);
    const open = this.#holding(full, key);
    if (open) {
      this.active = open;
      return open;
    }
    let disk: FileStamp | undefined;
    let bytes: Uint8Array;
    try {
      disk = await stamp(full);
      bytes = await readBytes(full);
    } catch (error) {
      if (isMissing(error) && this.#recent) await this.#recent.remove([full]).catch(failure => this.#report(failure, { action: "recent" }));
      throw error;
    }
    const content = await this.options.read(bytes, full);
    const again = this.#holding(full, key);
    if (again) {
      this.active = again;
      return again;
    }
    const doc = this.#add({ path: full, key, disk, content, saved: true });
    await this.#remember(full);
    return doc;
  }

  get(path: string): Document<T> | undefined {
    const key = pathKey(path);
    return this.#docs.find(doc => doc.path !== undefined && (doc.key === key || pathKey(doc.path) === key));
  }

  async closeAll(options?: CloseOptions): Promise<boolean> {
    for (const doc of [...this.#docs]) if (!await this.close(doc, options)) return false;
    return true;
  }

  async recoverable(): Promise<RecoveredDocument<T>[]> {
    const store = this.#store();
    if (!store) return [];
    const found: RecoveredDocument<T>[] = [];
    for (const entry of await store.list()) {
      let content: T;
      try {
        content = await this.options.read(entry.bytes, entry.path ?? entry.title);
      } catch (error) {
        this.#report(error, { action: "recover" });
        continue;
      }
      found.push(this.#recovered(store, entry, content));
    }
    return found;
  }

  async offerRecovery(): Promise<Document<T>[]> {
    const found = await this.recoverable();
    if (!found.length) return [];
    const app = this.#app;
    if (!app) throw new Error("offerRecovery() asks through a message box: attach an app first");
    const { labels } = this;
    const answer = await app.messageBox({
      message: labels.recoverPrompt(found.length),
      detail: found.map(item => item.path ?? item.title).join("\n"),
      buttons: [labels.restoreButton, labels.discardButton, labels.laterButton],
      defaultId: 0, cancelId: 2, kind: "question",
    });
    if (!answer.supported) {
      this.#report(new Error("no message box on this platform: offer recoverable() in the app's own view"), { action: "recover" });
      return [];
    }
    if (answer.button === 1) {
      for (const item of found) await item.discard();
      return [];
    }
    if (answer.button !== 0) return [];
    const restored: Document<T>[] = [];
    for (const item of found) {
      const doc = await item.restore();
      this.#show(doc);
      restored.push(doc);
    }
    return restored;
  }

  async loadRecent(): Promise<readonly string[]> {
    if (!this.#recentStore()) return [];
    await this.#recent!.load();
    return this.#recent!.paths;
  }

  async removeRecent(paths: readonly string[]): Promise<void> {
    await this.#recentStore()?.remove(paths);
  }

  async clearRecent(): Promise<void> {
    await this.#recentStore()?.clear();
  }

  fileMenu(options: FileMenuOptions<T> = {}): MenuBarItem {
    const fixed = options.document ? this.#own(options.document) : undefined;
    const doc = fixed ?? this.#active;
    // Without a document of its own the menu acts on the one active when an item is chosen.
    const target = () => fixed ?? this.#active;
    const run = <R>(task: () => R) => () => { void task(); };
    return buildFileMenu(this.labels, fileMenuAccelerators(), {
      document: doc && !doc.closed ? { dirty: doc.dirty, path: doc.path } : undefined,
      recent: this.#recentStore() ? this.#recent!.paths : undefined,
      quit: options.quit ?? true,
    }, {
      newDocument: run(() => this.commands.newDocument()),
      open: run(() => this.commands.open()),
      openRecent: path => { void this.commands.openRecent(path); },
      clearRecent: run(() => this.clearRecent().catch(error => this.#report(error, { action: "recent" }))),
      save: run(() => this.commands.save(target())),
      saveAs: run(() => this.commands.saveAs(target())),
      revert: run(() => this.commands.revert(target())),
      close: run(() => this.commands.close(target())),
      quit: run(() => this.commands.quit()),
    });
  }

  attach(app: DocumentsApp, options: AttachOptions = {}): () => void {
    if (this.#disposed) throw new Error("attach: these documents were disposed");
    if (this.#app) throw new Error("attach: an app is attached already");
    this.#app = app;
    const undo: (() => void)[] = [];
    undo.push(app.onQuitRequest(this.#onQuitRequest));
    // The session's end reaches apps on Windows and Linux; elsewhere registering reports an error.
    if (this.#store() && (process.platform === "win32" || process.platform === "linux")) undo.push(app.onSessionEnd(() => this.flush()));
    undo.push(app.onOpenFiles((files, event) => { void this.#openFromSystem(files, event); }));
    if (options.menu) undo.push(this.#bindMenu(app, options.menu, undefined, options.menuOptions));
    const jumpList = options.jumpList ?? true;
    this.#jumpList = jumpList === true ? {} : jumpList || undefined;
    let attached = true;
    void app.closed.then(() => { if (attached) void this.#shutdown(); });
    // A list loaded before attach fills the jump list too.
    if (this.#recentStore()) void this.#recent!.load().then(() => this.#syncJumpList(), error => this.#report(error, { action: "recent" }));
    const detach = () => {
      if (!attached) return;
      attached = false;
      for (const dispose of undo) dispose();
      this.#app = undefined;
      this.#jumpList = undefined;
      this.#jumpListSent = undefined;
      this.#detach = undefined;
    };
    this.#detach = detach;
    return detach;
  }

  openWindow(doc: Document<T>, view: (doc: Document<T>) => VNode, options: DocumentWindowOptions = {}): AppHandle {
    const target = this.#own(doc);
    if (target.closed) throw new Error(`openWindow: "${target.title}" is closed`);
    if (target.window) {
      target.window.activate();
      return target.window;
    }
    const app = this.#app;
    if (!app) throw new Error("openWindow: attach an app first");
    const { menu, menuOptions, ...windowOptions } = options;
    const onCloseRequest = (event: WindowCloseRequestEvent) => {
      if (event.defaultPrevented || !this.#needsAnswer(target)) return;
      event.preventDefault();
      void this.commands.close(target);
    };
    const handle = app.openWindow(() => documentWindow(view(target), this.#windowTitle(target), onCloseRequest), { id: `document-${target.id}`, ...windowOptions });
    target.window = handle;
    const undo = [handle.onFocusChange(focused => { if (focused && !target.closed) this.active = target; })];
    if (menu) undo.push(this.#bindMenu(handle, menu, target, menuOptions));
    void handle.closed.then(() => {
      for (const dispose of undo) dispose();
      if (target.window === handle) target.window = undefined;
      if (!target.closed) void this.#windowClosed(target);
    });
    return handle;
  }

  async flush(): Promise<void> {
    const store = this.#store();
    if (!store) return;
    await Promise.all(this.#unresolved().map(async doc => {
      this.#autosave?.cancel(doc);
      try {
        await this.#autosaveNow(doc);
      } catch (error) {
        this.#report(error, { action: "autosave", document: doc });
      }
    }));
    // The recovery files of documents saved or closed meanwhile are gone too.
    await store.idle();
  }

  subscribe(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => { this.#listeners.delete(listener); };
  }

  dispose(): void {
    this.#disposed = true;
    this.#detach?.();
    this.#autosave?.dispose();
    this.#menus.clear();
    this.#listeners.clear();
    void this.#recovery?.close().catch(error => this.#report(error, { action: "autosave" }));
  }

  // Called by documents.

  changed(doc: DocumentImpl<T>, contentChanged: boolean): void {
    const discarded = this.#discarded.get(doc);
    if (discarded !== undefined && discarded !== doc.version) this.#discarded.delete(doc);
    if (contentChanged && doc.dirty) this.#autosave?.changed(doc);
    if (!doc.dirty) this.#dropCopy(doc);
    const shown = `${doc.dirty}|${doc.path}|${doc.title}|${doc.canUndo}|${doc.canRedo}|${doc.closed}`;
    if (shown === doc.shown) return;
    doc.shown = shown;
    this.#stateChanged();
  }

  async save(doc: DocumentImpl<T>, path: string | undefined, ask: boolean): Promise<boolean> {
    if (doc.closed) throw new Error(`save: "${doc.title}" is closed`);
    let target = path ?? (ask ? undefined : doc.path);
    if (!target) {
      target = await this.#askSavePath(doc);
      if (!target) return false;
    }
    const full = absolute(target);
    const key = await fileKey(full);
    const other = this.#holding(full, key);
    if (other && other !== doc) throw new Error(`"${basename(full)}" is open as another document: close that one first, or save under another name`);
    const moved = doc.path === undefined || (doc.key ?? pathKey(doc.path)) !== key;
    // Save checks its own file; Save As (and saveAs(path)) wrote over the file it chose.
    let check = !moved && path === undefined && !ask;
    for (;;) {
      if (await doc.serial(() => this.#write(doc, full, key, check)) !== "changed") break;
      const answer = await this.#asking(doc, () => this.#confirmFileChanged(doc));
      if (answer === "reload") await this.revert(doc);
      else if (answer === "overwrite") {
        check = false;
        continue;
      } else if (answer !== "cancel") throw new TypeError(`confirmFileChanged answered "${String(answer)}"; expected "overwrite", "reload" or "cancel"`);
      return false;
    }
    if (moved) await this.#remember(full);
    return true;
  }

  async revert(doc: DocumentImpl<T>): Promise<void> {
    if (doc.closed) throw new Error(`revert: "${doc.title}" is closed`);
    const path = doc.path;
    if (!path) throw new Error(`revert: "${doc.title}" has no file`);
    // The autosaves asked for so far would write what it throws away: those that have not written yet are dropped, one writing ends first.
    this.#autosave?.cancel(doc);
    doc.reverts++;
    try {
      await doc.serial(async () => {
        const disk = await stamp(path);
        const content = await this.options.read(await readBytes(path), path);
        doc.reverted(content, disk);
      });
    } catch (error) {
      if (!doc.closed && this.#needsAnswer(doc)) this.#autosave?.changed(doc);
      throw error;
    }
  }

  async close(doc: DocumentImpl<T>, options: CloseOptions = {}): Promise<boolean> {
    if (doc.closed) return true;
    if ((options.prompt ?? true) && this.#needsAnswer(doc) && !await this.#resolve(doc, "close")) return false;
    await this.#finish(doc, true);
    return true;
  }

  // Internals.

  #own(doc: Document<T>): DocumentImpl<T> {
    if (!(doc instanceof DocumentImpl) || doc.owner !== this) throw new TypeError("not a document of these documents");
    return doc as DocumentImpl<T>;
  }

  #target(doc: Document<T> | undefined): DocumentImpl<T> | undefined {
    const target = doc ? this.#own(doc) : this.#active;
    return target && !target.closed ? target : undefined;
  }

  /** The open document of the file at `full`, whose fileKey is `key`. */
  #holding(full: string, key: string): DocumentImpl<T> | undefined {
    const written = pathKey(full);
    return this.#docs.find(doc => doc.path !== undefined && (doc.key === key || pathKey(doc.path) === written));
  }

  /**
   * In `doc`'s queue: writes what it holds as the write starts to `full`, and returns that
   * version. Writes nothing when `check` finds the file changed since it was last read or written
   * ("changed"), or when `keep`, asked until the file is replaced, says no ("dropped"). An edit
   * made meanwhile is autosaved next.
   */
  async #write(doc: DocumentImpl<T>, full: string, key: string, check: boolean, keep?: () => boolean): Promise<number | "changed" | "dropped"> {
    const revision = doc.history.revision;
    const version = doc.version;
    const content = doc.content;
    if (check && doc.disk) {
      const now = await stamp(full);
      if (now && !sameStamp(now, doc.disk)) return "changed";
    }
    const data = await this.options.write(content);
    if (keep && !keep()) return "dropped";
    if (!await writeAtomic(full, data, true, keep)) return "dropped";
    const disk = await stamp(full);
    if (doc.closed) return version;
    doc.saved(revision, full, key, disk);
    this.#wrote(doc, version);
    return version;
  }

  /** A write of `version` of `doc` ended: a change made meanwhile gets an autosave, unless one waits already. */
  #wrote(doc: DocumentImpl<T>, version: number): void {
    if (doc.closed || doc.version === version || !this.#needsAnswer(doc) || this.#autosave?.pending(doc) || this.#autosaving.get(doc)?.version === doc.version) return;
    this.#autosave?.changed(doc);
  }

  /** A question about `doc` is open (#asking), or quitting asks about every document. */
  #asked(doc: DocumentImpl<T>): boolean {
    return this.#reviewing || this.#prompts.has(doc);
  }

  /**
   * Asks `ask`, a question about `doc`. Until it is answered its file is not autosaved in place:
   * an autosave that comes due writes its recovery file, and its file waits for the answer, then
   * for `delay` again; Don't Save, Revert and closing drop it.
   */
  async #asking<R>(doc: DocumentImpl<T>, ask: () => Promise<R>): Promise<R> {
    this.#prompts.set(doc, (this.#prompts.get(doc) ?? 0) + 1);
    try {
      return await ask();
    } finally {
      const open = this.#prompts.get(doc)! - 1;
      if (open) this.#prompts.set(doc, open);
      else this.#prompts.delete(doc);
      this.#resume(doc);
    }
  }

  #resume(doc: DocumentImpl<T>): void {
    if (this.#asked(doc) || !this.#held.delete(doc) || doc.closed || !this.#needsAnswer(doc)) return;
    this.#autosave?.changed(doc);
  }

  #add(init: DocumentInit<T>): DocumentImpl<T> {
    if (this.#disposed) throw new Error("these documents were disposed");
    const doc = new DocumentImpl(this, `d${++this.#nextId}`, init, this.options.history?.limit ?? DEFAULT_HISTORY);
    if (!init.path) {
      const used = new Set(this.#docs.map(other => other.untitled));
      while (used.has(++doc.untitled));
    }
    this.#docs.push(doc);
    doc.shown = `${doc.dirty}|${doc.path}|${doc.title}|${doc.canUndo}|${doc.canRedo}|${doc.closed}`;
    this.#active = doc;
    this.#stateChanged();
    return doc;
  }

  #show(doc: Document<T>): void {
    if (this.options.show) this.options.show(doc);
    else this.active = doc;
  }

  #windowTitle(doc: DocumentImpl<T>): string {
    return this.options.windowTitle ? this.options.windowTitle(doc) : `${doc.dirty ? "*" : ""}${doc.title}`;
  }

  #store(): RecoveryStore | undefined {
    if (!this.#autosave) return undefined;
    return this.#recovery ??= new RecoveryStore(this.directory);
  }

  #recentStore(): RecentStore | undefined {
    if (this.options.recent === false) return undefined;
    return this.#recent ??= new RecentStore(this.directory, this.options.recent?.max ?? DEFAULT_RECENT, () => {
      this.#stateChanged();
      this.#syncJumpList();
    });
  }

  async #remember(path: string): Promise<void> {
    await this.#recentStore()?.add(path).catch(error => this.#report(error, { action: "recent" }));
  }

  #needsAnswer(doc: DocumentImpl<T>): boolean {
    return doc.dirty && this.#discarded.get(doc) !== doc.version;
  }

  #unresolved(): DocumentImpl<T>[] {
    return this.#docs.filter(doc => this.#needsAnswer(doc));
  }

  #stateChanged(): void {
    if (this.#disposed) return;
    for (const menu of this.#menus) {
      const items = menu.build();
      const shown = this.#menuSignature(items);
      if (shown === menu.shown) continue;
      menu.shown = shown;
      menu.target.menuBar(items, menu.options);
    }
    this.#app?.update();
    for (const doc of this.#docs) doc.window?.update();
    for (const listener of [...this.#listeners]) listener();
  }

  #bindMenu(target: DocumentsApp, layout: MenuBarLayout, doc: DocumentImpl<T> | undefined, options: MenuBarOptions | undefined): () => void {
    const build = () => {
      const file = this.fileMenu(doc ? { document: doc } : {});
      return layout === true ? [file] : (layout as (file: MenuBarItem) => readonly MenuBarItem[])(file);
    };
    const items = build();
    const menu = { target, build, ...options ? { options } : {}, shown: this.#menuSignature(items) };
    this.#menus.add(menu);
    target.menuBar(items, options);
    return () => { this.#menus.delete(menu); };
  }

  /** The menu as data, and the files its Open Recent items open: an unchanged one is not sent again. */
  #menuSignature(items: readonly MenuBarItem[]): string {
    return JSON.stringify([items, this.recent]);
  }

  #syncJumpList(): void {
    const app = this.#app;
    const list = this.#jumpList;
    if (!app || !list || !this.#recent) return;
    this.#jumpListWanted = true;
    if (this.#jumpListRunning) return;
    this.#jumpListRunning = true;
    void (async () => {
      try {
        while (this.#jumpListWanted && this.#jumpList) {
          this.#jumpListWanted = false;
          const paths = this.#recent!.paths;
          const jumpList: JumpList = {
            ...list.tasks ? { tasks: list.tasks } : {},
            categories: paths.length ? [{ title: list.title ?? this.labels.recentCategory, items: paths.map(path => ({ title: basename(path), args: [path], description: path })) }] : [],
          };
          const sent = JSON.stringify(jumpList);
          if (sent === this.#jumpListSent) continue;
          const result = await app.setJumpList(jumpList);
          // Where there is none (Linux, macOS), it stays unset.
          if (!result.supported) {
            this.#jumpList = undefined;
            break;
          }
          this.#jumpListSent = sent;
          const removed = result.removed.flatMap(item => item.args?.[0] ? [item.args[0]] : []);
          if (removed.length) await this.#recent!.remove(removed);
        }
      } catch (error) {
        this.#report(error, { action: "recent" });
      } finally {
        this.#jumpListRunning = false;
      }
    })();
  }

  #onQuitRequest = (request: QuitRequest): void => {
    if (this.#quitApproved || request.defaultPrevented || !this.#unresolved().length) return;
    request.preventDefault();
    void this.#review();
  };

  /**
   * Asks about each dirty document, then quits again. A Cancel (the user's, or another quit
   * handler's) keeps the app, and takes back this round's Don't Save answers.
   */
  async #review(): Promise<void> {
    if (this.#reviewing) return;
    // Until it ends, autosave writes only recovery files: no file changes before its answer.
    this.#reviewing = true;
    const discarded: DocumentImpl<T>[] = [];
    let quitting = false;
    try {
      void this.flush();
      for (const doc of this.#unresolved()) {
        if (doc.closed || !this.#needsAnswer(doc)) continue;
        doc.window?.activate();
        if (!await this.#resolve(doc, "quit")) return;
        if (!this.#needsAnswer(doc) && doc.dirty) discarded.push(doc);
      }
      const app = this.#app;
      if (!app) return;
      // Before the app goes: one that exits once `app.closed` settles never runs its cleanup.
      await this.#dropDiscarded();
      this.#quitApproved = true;
      quitting = app.quit();
      if (!quitting) this.#quitApproved = false;
    } catch (error) {
      this.#report(error, { action: "quit" });
    } finally {
      if (!quitting) await this.#keep(discarded);
      this.#reviewing = false;
      for (const doc of [...this.#held]) this.#resume(doc);
    }
  }

  /** A quit that did not happen: the documents it was told not to save are unsaved again, their recovery files written at once. */
  async #keep(docs: readonly DocumentImpl<T>[]): Promise<void> {
    await Promise.all(docs.map(async doc => {
      // An edit made since took the answer back already, but not the deletion of its copy.
      this.#discarded.delete(doc);
      if (doc.closed || !doc.dirty) return;
      // One under way may have let go of the copy as Don't Save asked: a new one, after it, writes it again.
      this.#autosaving.delete(doc);
      await this.#autosaveNow(doc).catch(error => this.#report(error, { action: "autosave", document: doc }));
    }));
  }

  /** Asks about a dirty document: true once it is saved or the user chose not to save it. */
  async #resolve(doc: DocumentImpl<T>, reason: CloseReason): Promise<boolean> {
    const answer = await this.#asking(doc, () => this.#confirm(doc, reason));
    if (answer === "cancel") return false;
    if (answer === "discard") {
      this.#discarded.set(doc, doc.version);
      return true;
    }
    if (answer !== "save") throw new TypeError(`confirmClose answered "${String(answer)}"; expected "save", "discard" or "cancel"`);
    try {
      return await this.save(doc, undefined, false);
    } catch (error) {
      this.#report(error, { action: "save", document: doc });
      return false;
    }
  }

  async #confirm(doc: DocumentImpl<T>, reason: CloseReason): Promise<CloseAnswer> {
    const app = doc.window ?? this.#app;
    if (this.options.confirmClose) return await this.options.confirmClose(doc, { reason, app });
    if (!app) throw new Error(`"${doc.title}" has unsaved changes and nothing to ask with: attach an app or pass confirmClose`);
    const { labels } = this;
    const result = await app.messageBox({
      message: labels.savePrompt(doc.title), detail: labels.savePromptDetail,
      buttons: [labels.saveButton, labels.dontSaveButton, labels.cancelButton],
      defaultId: 0, cancelId: 2, kind: "warning",
    });
    if (!result.supported) {
      this.#report(new Error("no message box on this platform: pass confirmClose to ask about unsaved changes"), { action: "close", document: doc });
      return "cancel";
    }
    return result.button === 0 ? "save" : result.button === 1 ? "discard" : "cancel";
  }

  async #confirmRevert(doc: DocumentImpl<T>): Promise<boolean> {
    const app = doc.window ?? this.#app;
    if (!app) throw new Error(`"${doc.title}" has unsaved changes and nothing to ask with: attach an app, or ask your own way and call revert()`);
    const { labels } = this;
    const result = await app.messageBox({
      message: labels.revertPrompt(doc.title), detail: labels.revertPromptDetail,
      buttons: [labels.revertButton, labels.cancelButton], defaultId: 1, cancelId: 1, kind: "warning",
    });
    if (!result.supported) throw new Error("no message box on this platform: ask in the app's own view, then call revert()");
    return result.button === 0;
  }

  async #confirmFileChanged(doc: DocumentImpl<T>): Promise<FileChangedAnswer> {
    const app = doc.window ?? this.#app;
    if (this.options.confirmFileChanged) return await this.options.confirmFileChanged(doc, { app });
    if (!app) throw new FileChangedError(doc.path!);
    const { labels } = this;
    const result = await app.messageBox({
      message: labels.changedPrompt(doc.title), detail: labels.changedPromptDetail,
      buttons: [labels.overwriteButton, labels.reloadButton, labels.cancelButton], defaultId: 2, cancelId: 2, kind: "warning",
    });
    if (!result.supported) throw new FileChangedError(doc.path!);
    return result.button === 0 ? "overwrite" : result.button === 1 ? "reload" : "cancel";
  }

  async #askSavePath(doc: DocumentImpl<T>): Promise<string | undefined> {
    const app = doc.window ?? this.#app;
    if (!app) throw new Error(`save: "${doc.title}" has no file; pass a path or attach an app for the Save As dialog`);
    const extension = this.options.filters?.[0]?.extensions.find(ext => ext !== "*");
    return await app.saveFileDialog({
      fileName: doc.path ? basename(doc.path) : `${doc.title}${extension ? `.${extension.replace(/^\./, "")}` : ""}`,
      ...doc.path ? { directory: dirname(doc.path) } : {},
      ...this.options.filters ? { filters: this.options.filters } : {},
    });
  }

  /**
   * Writes the autosave of a dirty document (its file in place, or its recovery file) in its
   * queue: each writes the content of its start, so the last one asked for holds the newest. One
   * asked for this version already is waited for; a revert asked for before it writes drops it.
   * `closing`: the document is closed meanwhile, and written all the same.
   */
  #autosaveNow(doc: DocumentImpl<T>, closing = false): Promise<void> {
    const asked = this.#autosaving.get(doc);
    if (asked?.version === doc.version) return asked.done;
    const forget = () => { if (this.#autosaving.get(doc)?.done === done) this.#autosaving.delete(doc); };
    const reverts = doc.reverts;
    const done: Promise<void> = doc.serial(async () => doc.reverts === reverts ? await this.#autosaveVersion(doc, closing) : undefined).then(saved => {
      forget();
      // Once it is no longer under way: what onAutosave's listener does next starts afresh.
      if (saved) this.options.onAutosave?.(doc, saved);
    }, error => {
      forget();
      throw error;
    });
    this.#autosaving.set(doc, { version: doc.version, done });
    return done;
  }

  /** In `doc`'s queue: what it wrote, if anything. */
  async #autosaveVersion(doc: DocumentImpl<T>, closing: boolean): Promise<{ mode: AutosaveMode; version: number } | undefined> {
    const store = this.#store();
    if (!store || (doc.closed && !closing) || !this.#needsAnswer(doc)) return undefined;
    const path = doc.path;
    // One closing without asking keeps its changes apart.
    const inPlace = this.#mode === "in-place" && path && !closing && this.#tried.get(doc) !== doc.version;
    // A question about it is open: the recovery file keeps the changes, its file waits for the answer (#resume).
    if (inPlace && this.#asked(doc)) this.#held.add(doc);
    else if (inPlace) {
      const version = doc.version;
      const reverts = doc.reverts;
      try {
        // A revert asked for meanwhile reads the file as it was, and a question opened meanwhile
        // (or answered Don't Save by now) leaves it as it was.
        const written = await this.#write(doc, path, doc.key ?? await fileKey(path), true, () => doc.reverts === reverts && !this.#asked(doc) && this.#needsAnswer(doc));
        if (written === "changed") throw new FileChangedError(path);
        if (written !== "dropped") return { mode: "in-place", version: written };
        if (doc.reverts !== reverts || !this.#needsAnswer(doc)) return undefined;
        // The recovery file keeps the changes, its file waits for the answer, which may have come by now.
        this.#held.add(doc);
        this.#resume(doc);
      } catch (error) {
        // Not written (read-only, changed by another program, out of reach): the recovery file keeps the changes.
        this.#tried.set(doc, version);
        this.#report(error, { action: "autosave", document: doc });
        if (!this.#needsAnswer(doc)) return undefined;
      }
    }
    if (this.#copied.get(doc) === doc.version) return undefined;
    const version = doc.version;
    const data = await this.options.write(doc.content);
    await store.write(doc.id, { ...doc.path ? { path: doc.path } : {}, title: doc.title, savedAt: this.#clock.now(), ...doc.disk ? { disk: doc.disk } : {} }, data);
    // Saved, or let go, while the copy was written: it is not needed.
    if (!this.#needsAnswer(doc)) {
      await store.remove(doc.id);
      return undefined;
    }
    this.#copied.set(doc, version);
    this.#wrote(doc, version);
    return { mode: "recovery", version };
  }

  /** A clean document needs no recovery file. */
  #dropCopy(doc: DocumentImpl<T>): void {
    this.#autosave?.cancel(doc);
    if (!this.#copied.delete(doc)) return;
    void this.#recovery?.remove(doc.id).catch(error => this.#report(error, { action: "autosave", document: doc }));
  }

  #recovered(store: RecoveryStore, entry: RecoveryEntry, content: T): RecoveredDocument<T> {
    let state: "offered" | "restored" | "discarded" = "offered";
    const settle = (next: typeof state) => {
      if (state !== "offered") throw new Error(`"${entry.title}" was ${state} already`);
      state = next;
    };
    return {
      path: entry.path,
      title: entry.title,
      content,
      savedAt: new Date(entry.savedAt),
      restore: async () => {
        settle("restored");
        const key = entry.path ? await fileKey(entry.path) : undefined;
        // Its file is open already: the recovered content is an edit of it, which Undo takes back.
        const open = entry.path ? this.#holding(absolute(entry.path), key!) : undefined;
        const doc = open ?? this.#add({ ...entry.path ? { path: absolute(entry.path), key } : {}, ...entry.disk ? { disk: entry.disk } : {}, content, saved: false, recovered: true });
        if (open) open.edit(content);
        // The copy becomes the document's own, so that a crash before its next autosave loses nothing.
        const version = doc.version;
        try {
          await doc.serial(async () => {
            await store.adopt(entry, doc.id);
            if (this.#needsAnswer(doc)) this.#copied.set(doc, version);
            else await store.remove(doc.id);
          });
        } catch (error) {
          this.#report(error, { action: "recover", document: doc });
          if (doc.dirty) this.#autosave?.changed(doc);
        }
        return doc;
      },
      discard: async () => {
        settle("discarded");
        await store.discard(entry);
      },
    };
  }

  async #openFromSystem(files: string[], event: OpenEvent): Promise<void> {
    for (const file of files) await this.commands.openRecent(file);
    if (!event.initial && !this.options.show) this.#app?.activate();
  }

  /** Its window closed without asking (the app ends): unsaved work stays in its recovery file. */
  async #windowClosed(doc: DocumentImpl<T>): Promise<void> {
    await this.#finish(doc, !this.#needsAnswer(doc));
  }

  /** Takes `doc` out; `dropCopy` deletes its recovery file, else it is brought up to date for the next run. */
  async #finish(doc: DocumentImpl<T>, dropCopy: boolean): Promise<void> {
    if (doc.closed) return;
    this.#autosave?.cancel(doc);
    // Asked for while the document is still open: it writes what the document holds now.
    const keeping = dropCopy ? undefined : this.#autosaveNow(doc, true);
    doc.closed = true;
    this.#docs = this.#docs.filter(other => other !== doc);
    if (this.#active === doc) this.#active = this.#docs.at(-1);
    // Let go: an autosave still under way leaves the file as it was.
    if (dropCopy) this.#discarded.set(doc, doc.version);
    this.#tried.delete(doc);
    this.#held.delete(doc);
    const window = doc.window;
    doc.window = undefined;
    window?.close();
    doc.notify(false);
    if (keeping) {
      await keeping.catch(error => this.#report(error, { action: "autosave", document: doc }));
      return;
    }
    // The writes under way finish first, then its copy goes.
    await doc.serial(async () => {
      if (this.#copied.delete(doc)) await this.#recovery!.remove(doc.id).catch(error => this.#report(error, { action: "close", document: doc }));
      this.#discarded.delete(doc);
    });
  }

  /** The app closed: unsaved documents keep their recovery files for the next run, the rest leave none. */
  async #shutdown(): Promise<void> {
    await this.flush();
    await this.#dropDiscarded();
    this.#autosave?.dispose();
    await this.#recovery?.close().catch(error => this.#report(error, { action: "autosave" }));
  }

  /** Deletes the recovery files of the dirty documents the user chose not to save. */
  async #dropDiscarded(): Promise<void> {
    const recovery = this.#recovery;
    if (!recovery) return;
    for (const doc of this.#docs) {
      if (!doc.dirty || this.#needsAnswer(doc)) continue;
      this.#autosave?.cancel(doc);
      this.#copied.delete(doc);
      await recovery.remove(doc.id).catch(error => this.#report(error, { action: "close", document: doc }));
    }
  }

  #attempt<R>(action: DocumentAction, doc: DocumentImpl<T> | undefined, task: () => R): R | undefined {
    try {
      return task();
    } catch (error) {
      this.#report(error, { action, ...doc ? { document: doc } : {} });
      return undefined;
    }
  }

  async #attemptAsync<R>(action: DocumentAction, doc: DocumentImpl<T> | undefined, task: () => Promise<R>): Promise<R | undefined> {
    try {
      return await task();
    } catch (error) {
      this.#report(error, { action, ...doc ? { document: doc } : {} });
      return undefined;
    }
  }

  #report(error: unknown, context: ErrorContext<T>): void {
    if (this.options.onError) {
      this.options.onError(error, context);
      return;
    }
    console.error(`[@tarve/documents] ${context.action}${context.document ? ` "${context.document.title}"` : ""}:`, error);
    const app = context.document?.window ?? this.#app;
    if (!app || context.action === "autosave") return;
    void app.messageBox({
      kind: "error", message: this.labels.failed(context.action, context.document?.title),
      detail: error instanceof Error ? error.message : String(error),
    }).catch(failure => console.error("[@tarve/documents] the error message box failed:", failure));
  }
}

/** `node` (a component rendering a `<Window>`, or the Window) with the document's title and close request. */
function documentWindow(node: VNode, title: string, onCloseRequest: (event: WindowCloseRequestEvent) => void): VNode {
  for (let depth = 0; typeof node.type === "function" && node.type !== Window && depth < 32; depth++) {
    const expanded = (node.type as (props: Record<string, unknown>) => unknown)(node.props);
    if (!expanded || typeof expanded !== "object" || Array.isArray(expanded)) break;
    node = expanded as VNode;
  }
  if (node.type !== Window) throw new TypeError("openWindow: the view must render a <Window>");
  const own = node.props.onCloseRequest as ((event: WindowCloseRequestEvent) => void) | undefined;
  return {
    ...node,
    props: {
      ...node.props,
      title: node.props.title ?? title,
      onCloseRequest: (event: WindowCloseRequestEvent) => {
        own?.(event);
        onCloseRequest(event);
      },
    },
  };
}

/** Documents of one kind: their files, autosave and recovery, the recent list and the File menu. */
export function createDocuments<T>(options: DocumentsOptions<T>): Documents<T> {
  return new DocumentsManager(options);
}
