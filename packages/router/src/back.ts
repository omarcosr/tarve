/**
 * Back navigation wiring: desktop shortcuts and the mouse back button through an app handle,
 * Android's hardware back through the window's close request. No Tarve runtime import.
 */

/** What a router needs from `createApp(...)`'s handle; `AppHandle` satisfies it. */
export interface RouterApp {
  update(): void;
  registerHotkey?(shortcut: string, handler: () => void): () => void;
  onEvent?(listener: (event: RouterAppEvent) => void): () => void;
}

/** The fields of a native event the router reads (`pointer` events need `createApp(view, { pointerEvents: true })`). */
export interface RouterAppEvent {
  type: string;
  phase?: string;
  button?: number;
}

export interface BackTarget {
  back(): boolean;
  canGoBack(): boolean;
  forward?(): boolean;
}

export interface AttachOptions {
  /**
   * Shortcuts that go back. Default `["Alt+Left"]`; on macOS `["Cmd+["]`, as Option+Left moves by
   * word there. `false` registers none.
   */
  hotkeys?: readonly string[] | false;
  /**
   * Going forward from the keyboard and the mouse's forward button (4): `true` registers
   * Alt+Right (Cmd+] on macOS), a list those shortcuts. Default off.
   */
  forwardHotkeys?: boolean | readonly string[];
  /** The mouse's back button (3) goes back; with `forwardHotkeys`, its forward button (4) goes forward. Needs `pointerEvents: true` on the app. Default true. */
  mouseBack?: boolean;
}

/** `<Window onCloseRequest>`'s event. */
export interface CloseRequestEvent {
  preventDefault(): void;
}

/**
 * When the window's close request means "back": `"android"` (default) only on Android, where the
 * hardware back key asks to close the window; `"always"` also on desktops; `false` never.
 */
export type BackOnCloseRequest = "android" | "always" | false;

/** The mouse button number native reports for the back button (winit `MouseButton::Back`). */
export const MOUSE_BACK_BUTTON = 3;
/** The mouse button number native reports for the forward button (winit `MouseButton::Forward`). */
export const MOUSE_FORWARD_BUTTON = 4;

export function isAndroid(): boolean {
  return typeof process !== "undefined" && (process.platform as string) === "android";
}

/** Registers the back (and, opted in, forward) shortcuts and mouse buttons of `target` on `app`; returns the undo. */
export function attachBack(app: RouterApp, target: BackTarget, options: AttachOptions = {}): () => void {
  const undo: (() => void)[] = [];
  const mac = typeof process !== "undefined" && process.platform === "darwin";
  const hotkeys = options.hotkeys === false ? [] : options.hotkeys ?? [mac ? "Cmd+[" : "Alt+Left"];
  const forwards = !!target.forward && !!options.forwardHotkeys;
  const forwardHotkeys = !forwards ? [] : options.forwardHotkeys === true ? [mac ? "Cmd+]" : "Alt+Right"] : options.forwardHotkeys as readonly string[];
  if (app.registerHotkey) {
    for (const shortcut of hotkeys) undo.push(app.registerHotkey(shortcut, () => { target.back(); }));
    for (const shortcut of forwardHotkeys) undo.push(app.registerHotkey(shortcut, () => { target.forward!(); }));
  }
  if (options.mouseBack !== false && app.onEvent) {
    undo.push(app.onEvent(event => {
      if (event.type !== "pointer" || event.phase !== "up") return;
      const moved = event.button === MOUSE_BACK_BUTTON ? target.back() : event.button === MOUSE_FORWARD_BUTTON && forwards && target.forward!();
      if (moved) app.update();
    }));
  }
  return () => {
    for (const fn of undo.splice(0)) fn();
  };
}

/** A `<Window onCloseRequest>` handler that goes back instead of closing while the router can (or cancels a navigation waiting on a guard). */
export function closeRequestBack(target: BackTarget, mode: BackOnCloseRequest): (event: CloseRequestEvent) => void {
  return event => {
    const handles = mode === "always" || (mode === "android" && isAndroid());
    if (handles && target.back()) event.preventDefault();
  };
}

const ACTIVE_APP_KEY = Symbol.for("tarve.activeApp");

/**
 * Asks for a render after a navigation. Inside an event handler Tarve renders anyway; outside one
 * (a timer, a fetch) the attached apps, else the app that last handled an event, render.
 */
export function requestRender(apps: ReadonlySet<RouterApp>): void {
  if (apps.size > 0) {
    for (const app of apps) app.update();
    return;
  }
  const active = (globalThis as Record<symbol, { update?(): void } | undefined>)[ACTIVE_APP_KEY];
  active?.update?.();
}
