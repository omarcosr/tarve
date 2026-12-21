// Stand-ins for the parts of an AppHandle the package uses (quit asks its handlers the way the
// core's lifecycle does), a controlled clock, a text format and temporary folders.
import type { AppHandle, JumpList, JumpListResult, MenuBarItem, MessageBoxOptions, MessageBoxResult, OpenEvent, QuitRequest, SessionEndEvent, VNode, WindowCloseRequestEvent } from "@tarve/core";
import { existsSync, mkdtempSync, readdirSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { nativePath } from "../../core/src/bridge/runtime";
import type { Clock, DocumentFormat } from "../src/index";

/**
 * Recovery copies are locked through Tarve's native library (@tarve/core's lockFile): the tests
 * that write or offer them skip until it is built (bun run build:native).
 */
export const nativeBuilt = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

export const text: DocumentFormat<string> = {
  create: () => "",
  read: bytes => new TextDecoder().decode(bytes),
  write: content => content,
};

export function tempDirectory(): { path: string; remove(): void } {
  const path = mkdtempSync(join(tmpdir(), "tarve-documents-"));
  return { path, remove: () => rmSync(path, { recursive: true, force: true }) };
}

/** Every file in the runs' folders under `<state>/recovery` (not the runs' lock files beside them). */
export function recoveryFiles(state: string): string[] {
  const root = join(state, "recovery");
  if (!existsSync(root)) return [];
  return readdirSync(root).map(name => join(root, name)).filter(path => statSync(path).isDirectory())
    .flatMap(folder => readdirSync(folder).map(name => join(folder, name)));
}

export class FakeClock implements Clock {
  time = 0;
  #timers = new Map<number, { at: number; callback: () => void }>();
  #next = 1;
  now(): number { return this.time; }
  setTimeout(callback: () => void, ms: number): number {
    const id = this.#next++;
    this.#timers.set(id, { at: this.time + ms, callback });
    return id;
  }
  clearTimeout(handle: unknown): void { this.#timers.delete(handle as number); }
  get pending(): number { return this.#timers.size; }
  /** Moves time on, running each timer due on the way at its own time. */
  advance(ms: number): void {
    const end = this.time + ms;
    for (;;) {
      const due = [...this.#timers].filter(([, timer]) => timer.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
      if (!due) break;
      this.#timers.delete(due[0]);
      this.time = due[1].at;
      due[1].callback();
    }
    this.time = end;
  }
}

export interface CloseRequest extends WindowCloseRequestEvent { readonly defaultPrevented: boolean }

export function closeRequest(): CloseRequest {
  let prevented = false;
  return { get defaultPrevented() { return prevented; }, preventDefault() { prevented = true; } };
}

type Answer<T> = T | (() => T | Promise<T>);

export interface FakeApp {
  handle: AppHandle;
  /** Message boxes asked, with the button each answered. */
  boxes: MessageBoxOptions[];
  menus: (readonly MenuBarItem[] | null)[];
  jumpLists: (JumpList | null)[];
  updates: number;
  activations: number;
  quitRequests: QuitRequest[];
  closed: boolean;
  /** The windows openWindow opened. */
  windows: FakeWindow[];
  /** Answers, in order: a message box's button, the Save As and Open dialogs' paths. */
  answers: { messageBox: Answer<number>[]; saveFileDialog: Answer<string | undefined>[]; openFileDialog: Answer<string | undefined>[] };
  jumpListResult: JumpListResult;
  /** Delivers files the OS asked the app to open. */
  openFiles(files: string[], initial?: boolean): void;
  /** The OS ends the session: settles once every handler did. */
  endSession(): Promise<void>;
  /** The file menu's item with this id, from the last menu set on `target`. */
  menuItem(id: string, target?: { menus: (readonly MenuBarItem[] | null)[] }): Extract<MenuBarItem, { onSelect?: unknown }> | undefined;
  /** Settles once `done` holds, checked after each call the package makes on the app or its windows. */
  until(done: () => boolean): Promise<void>;
}

export interface FakeWindow {
  handle: AppHandle;
  view: () => VNode;
  options: Record<string, unknown>;
  menus: (readonly MenuBarItem[] | null)[];
  updates: number;
  activations: number;
  closed: boolean;
  /** Its close button: the Window's onCloseRequest, then closing unless it was prevented. */
  requestClose(): CloseRequest;
  focus(): void;
}

function find(items: readonly MenuBarItem[] | null | undefined, id: string): Extract<MenuBarItem, { onSelect?: unknown }> | undefined {
  for (const item of items ?? []) {
    if (item.type === "separator" || "role" in item) continue;
    if (item.id === id) return item as Extract<MenuBarItem, { onSelect?: unknown }>;
    const inner = item.type !== "radio" ? find(item.items, id) : undefined;
    if (inner) return inner;
  }
  return undefined;
}

export function fakeApp(): FakeApp {
  const waiters = new Set<{ done: () => boolean; resolve: () => void }>();
  const poke = () => queueMicrotask(() => {
    for (const waiter of [...waiters]) if (waiter.done()) { waiters.delete(waiter); waiter.resolve(); }
  });
  const quitHandlers = new Set<(request: QuitRequest) => void>();
  const sessionHandlers = new Set<(event: SessionEndEvent) => void | PromiseLike<void>>();
  const openListeners = new Set<(files: string[], event: OpenEvent) => void>();
  let resolveClosed!: () => void;
  const closed = new Promise<void>(resolve => { resolveClosed = resolve; });
  const answer = async <T,>(list: Answer<T>[], what: string): Promise<T> => {
    if (!list.length) throw new Error(`the test gave no answer for ${what}`);
    const next = list.shift()!;
    return typeof next === "function" ? await (next as () => T | Promise<T>)() : next;
  };
  const close = () => {
    if (app.closed) return;
    app.closed = true;
    for (const window of app.windows) window.handle.close();
    resolveClosed();
  };
  const app: FakeApp = {
    boxes: [], menus: [], jumpLists: [], updates: 0, activations: 0, quitRequests: [], closed: false, windows: [],
    answers: { messageBox: [], saveFileDialog: [], openFileDialog: [] },
    jumpListResult: { supported: true, removed: [] },
    openFiles(files, initial = false) {
      for (const listener of [...openListeners]) listener(files, { initial, args: files, cwd: "" });
    },
    async endSession() {
      await Promise.all([...sessionHandlers].map(handler => handler({ reason: "logoff", expired: false })));
    },
    menuItem: (id, target = app) => find(target.menus.at(-1), id),
    until: done => new Promise(resolve => {
      if (done()) resolve();
      else waiters.add({ done, resolve });
    }),
    handle: {
      closed,
      update() { app.updates++; poke(); },
      activate() { app.activations++; poke(); },
      close,
      quit() {
        if (app.closed) return true;
        let prevented = false;
        const request: QuitRequest = { reason: "app", get defaultPrevented() { return prevented; }, preventDefault() { prevented = true; } };
        app.quitRequests.push(request);
        for (const handler of [...quitHandlers]) handler(request);
        if (prevented) return false;
        close();
        return true;
      },
      onQuitRequest(handler: (request: QuitRequest) => void) {
        quitHandlers.add(handler);
        return () => { quitHandlers.delete(handler); };
      },
      onSessionEnd(handler: (event: SessionEndEvent) => void | PromiseLike<void>) {
        sessionHandlers.add(handler);
        return () => { sessionHandlers.delete(handler); };
      },
      onOpenFiles(listener: (files: string[], event: OpenEvent) => void) {
        openListeners.add(listener);
        return () => { openListeners.delete(listener); };
      },
      menuBar(items: readonly MenuBarItem[] | null) { app.menus.push(items); poke(); },
      async messageBox(options: MessageBoxOptions): Promise<MessageBoxResult> {
        app.boxes.push(options);
        poke();
        return { button: await answer(app.answers.messageBox, `message box "${options.message}"`), checked: false, supported: true };
      },
      saveFileDialog: () => { poke(); return answer(app.answers.saveFileDialog, "the Save As dialog"); },
      openFileDialog: () => { poke(); return answer(app.answers.openFileDialog, "the Open dialog"); },
      async setJumpList(list: JumpList | null) {
        app.jumpLists.push(list);
        poke();
        return app.jumpListResult;
      },
      openWindow(view: () => VNode, options: Record<string, unknown> = {}) {
        const window = fakeWindow(app, view, options, poke);
        app.windows.push(window);
        return window.handle;
      },
      onFocusChange: () => () => {},
    } as unknown as AppHandle,
  };
  return app;
}

function fakeWindow(app: FakeApp, view: () => VNode, options: Record<string, unknown>, poke: () => void): FakeWindow {
  const focusListeners = new Set<(focused: boolean) => void>();
  let resolveClosed!: () => void;
  const closed = new Promise<void>(resolve => { resolveClosed = resolve; });
  const window: FakeWindow = {
    view, options, menus: [], updates: 0, activations: 0, closed: false,
    requestClose() {
      const event = closeRequest();
      (view().props.onCloseRequest as ((event: CloseRequest) => void) | undefined)?.(event);
      if (!event.defaultPrevented) window.handle.close();
      return event;
    },
    focus() { for (const listener of [...focusListeners]) listener(true); },
    handle: {
      closed,
      update() { window.updates++; poke(); },
      activate() { window.activations++; poke(); },
      close() {
        if (window.closed) return;
        window.closed = true;
        poke();
        resolveClosed();
      },
      menuBar(items: readonly MenuBarItem[] | null) { window.menus.push(items); poke(); },
      messageBox: (options: MessageBoxOptions) => app.handle.messageBox(options),
      saveFileDialog: () => app.handle.saveFileDialog(),
      onFocusChange(listener: (focused: boolean) => void) {
        focusListeners.add(listener);
        return () => { focusListeners.delete(listener); };
      },
    } as unknown as AppHandle,
  };
  return window;
}

/** The next turn of the event loop: every promise job queued before it (none waiting on I/O) has run. */
export function nextTurn(): Promise<void> {
  return new Promise(resolve => setImmediate(resolve));
}
