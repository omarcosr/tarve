import type { ImageSource } from "../components/image";
import type { AppBarChangeKind, AppBarEdge, AppLifecycleState, AttentionKind, MessageBoxKind, TaskbarProgressState, DropEffect, EditMenuAction, FocusNavigation, ScreenInfo, FileDialogOptions, LayoutBox, NativeEvent, NativeCommand, NativeStats, NativeSystemMediaSession, PermissionState, PhaseSummary, Renderer, SelectionDirection, SelectMode, Snapshot, TextRendering, WindowChangeKind, WindowPopup } from "../protocol";
import type { TextSelectionRange } from "../components/input";
import { type MediaController } from "../media-element";
import { type SurfaceController } from "../surface";
import { type CanvasController } from "../canvas";
import { type NativeBridge } from "../bridge";
import { type HotkeyHandler, type HotkeyOptions } from "../hotkeys";
import { type GlobalHotkeyOptions, type GlobalHotkeyResult } from "./global-hotkeys";
import { type VNode } from "../jsx-runtime";
import { type WebSignInOptions } from "./requests";
import { type TrayHandle, type TrayOptions } from "./tray";
import type { JumpList, JumpListResult, ThumbnailButton } from "./jump-list";
import { type MenuBarItem, type MenuBarOptions } from "./menu-bar";
import type { ComponentAdapter } from "../component-adapter";
import { type DevOptions } from "../devtools/inspector";
import { type TarvePlugin } from "../plugins";
import { type OpenFilesListener, type OpenUrlListener } from "./open-requests";
import { type KeepAlive, type KeepAliveOptions, type SecureStore, type AuthenticateOptions, type AuthenticateResult, type PositionOptions, type PositionResult, type ShareOptions, type ShareResult, type SpeechOptions, type SpeechSession, type DeviceResult, type HapticFeedbackKind, type HapticFeedbackResult, type OrientationLock, type PickMediaOptions, type PickMediaResult, type ReadContentResult, type SystemBarsOptions } from "./device";
import { type ShareReceivedListener } from "./share-received";
import type { BatteryStatus, KeepAwakeHold, KeepAwakeOptions, MemoryPressure, NetworkStatus, PowerChange, PowerState, StartAtLoginOptions, StartAtLoginResult, SystemLocale } from "./system-state";
import type { FileIconOptions, FileIconResult, FileResult, StandardDirectoriesResult } from "./files";
import type { FileTypeAssociation } from "../associations";
import type { AppPerformance } from "./performance";
import type { ScrollIntoViewOptions } from "../refs";
import type { QuitRequest, RelaunchOptions, SessionEndEvent } from "./quit";

export type AppErrorSource =
  | "render"
  | "event-handler"
  | "listener"
  | "hotkey"
  | "bridge"
  | "native"
  | "request"
  | "file-dialog"
  | "plugin"
  /** A component's effect, `onMount` or cleanup, or a `ref` callback, that no ErrorBoundary caught. */
  | "lifecycle"
  /** An error nothing caught: process "uncaughtException" (event) or "unhandledRejection". */
  | "process"
  /** An error the app, or a package it uses, caught and passed to `app.reportError`. */
  | "app";

/** An image read from the clipboard: straight (not premultiplied) RGBA rows. */
export interface ClipboardImage {
  width: number;
  height: number;
  rgba: Uint8Array;
}

export interface ClipboardWriteOptions {
  /**
   * A secret (a password, a token): kept out of clipboard history, cloud sync and clipboard
   * managers. Windows adds ExcludeClipboardContentFromMonitorProcessing, and
   * CanIncludeInClipboardHistory and CanUploadToCloudClipboard set to 0; Linux adds
   * x-kde-passwordManagerHint. The write rejects on macOS and Android, which Tarve does not mark.
   */
  sensitive?: boolean;
}

export interface ClipboardHtmlOptions extends ClipboardWriteOptions {
  /** The plain text apps without HTML paste; when absent or empty they find no text. */
  text?: string;
}

/** What `clipboard.onChange` listeners get: a change, or why watching could not start or stopped (it then stopped). */
export type ClipboardChange = { supported: true } | { supported: false; error: string };

/**
 * The system clipboard. Each write replaces what the clipboard held; each read resolves
 * `undefined` when it holds none of that kind. Text works on Windows, Linux, macOS and Android;
 * HTML, images, files, `sensitive` and `onChange` on Windows and Linux (X11, and Wayland through
 * XWayland), and they reject (`onChange`: `{ supported: false }`) on macOS and Android. Reads take
 * what a paste takes, and reject past it: an image of at most 16384 pixels a side and 64 MiB of
 * RGBA, at most 4096 files, and on X11 at most 64 MiB from the app that copied.
 */
export interface AppClipboard {
  readText(): Promise<string | undefined>;
  writeText(text: string, options?: ClipboardWriteOptions): Promise<void>;
  /** The HTML fragment a copy carried (Windows CF_HTML without its header, Linux text/html). */
  readHtml(): Promise<string | undefined>;
  /** HTML (Windows CF_HTML, Linux text/html), with `options.text` as its plain-text alternative. */
  writeHtml(html: string, options?: ClipboardHtmlOptions): Promise<void>;
  /** A copied image (Windows PNG, else the bitmap; Linux image/png). */
  readImage(): Promise<ClipboardImage | undefined>;
  /** Image bytes (PNG, JPEG, WebP…) or `{ width, height, rgba }`, offered as PNG (and a bitmap on Windows). */
  writeImage(image: Exclude<ImageSource, string>, options?: ClipboardWriteOptions): Promise<void>;
  /**
   * Copied files and folders (Windows CF_HDROP, Linux text/uri-list or x-special/gnome-copied-files;
   * `file://localhost/` URIs are local, those naming another host are left out). A list with a
   * path that is not valid Unicode, which a string cannot hold, rejects.
   */
  readFiles(): Promise<string[] | undefined>;
  /** Files and folders to paste in a file manager (CF_HDROP; text/uri-list and x-special/gnome-copied-files); each must exist. */
  writeFiles(paths: readonly string[], options?: ClipboardWriteOptions): Promise<void>;
  /**
   * Calls `listener` each time the clipboard's content changes, by a copy in any app (this one
   * included), until the returned function is called. Watching costs nothing while no listener
   * is added. Where it cannot watch, or once watching stops (its X11 connection broke), each
   * listener gets `{ supported: false, error }` once and is removed; `onChange` again watches
   * anew. Each call adds a listener, the same function too.
   */
  onChange(listener: (change: ClipboardChange) => void): () => void;
}

/** What `app.startDrag` drags out to other apps: any of text, URLs, file paths and an image. */
export interface DragOutData {
  text?: string;
  urls?: string[];
  /** Absolute paths of files the target copies, moves or links. */
  paths?: string[];
  /** Image bytes (PNG, JPEG, WebP…) or `{ width, height, rgba }`, offered as PNG and a bitmap. */
  image?: Exclude<ImageSource, string>;
}

export interface DragOutOptions {
  /** The picture under the pointer; by default the element as it shows. */
  dragImage?: Exclude<ImageSource, string>;
  /** What the target may do with the data; all three by default. */
  effects?: readonly Exclude<DropEffect, "none">[];
}

/** How a drag out ended: the effect the target took (`none`: dropped nowhere, refused, cancelled, or the press had ended). */
export interface DragOutResult {
  effect: DropEffect;
  /** False where the platform has no drag out (Linux, the browser and headless builds). */
  supported: boolean;
  error?: string;
}

export interface AppErrorEvent {
  error: Error;
  source: AppErrorSource;
  event?: string;
  targetId?: string;
}

/** What `onError` hears with an error passed to `app.reportError`. */
export interface ReportErrorOptions {
  /** `"app"` (the default), or `"listener"` for a callback the app called that threw. */
  source?: "app" | "listener";
  /** What failed, as `AppErrorEvent.event`. */
  event?: string;
}

export interface AppOptions {
  debug?: boolean;
  /** Keep the native window hidden while still creating a real renderer surface. */
  headless?: boolean;
  /** Native renderer selected when the app starts. Explicit cpu/gpu wins over TARVE_RENDERER. */
  renderer?: Renderer;
  /** Optional adapters that translate foreign component types into Tarve VNodes. */
  componentAdapters?: readonly ComponentAdapter[];
  bridge?: NativeBridge;
  /**
   * Errors the app did not catch: render, event handlers, listeners, native and plugins. With it,
   * the app also takes the process's uncaught exceptions and unhandled rejections (source
   * "process") until it closes, so one failed promise no longer ends the process and its window.
   */
  onError?: (event: AppErrorEvent) => void;
  /**
   * A `tarve build` executable whose `render()` fails (the window could not open, or a native
   * failure ended it) writes `<config>/logs/crash-<time>.log` and shows the error in a native
   * dialog (Windows, Linux) before `render()` throws: such an executable has no console.
   * `false` keeps only the log. Ignored by `tarve run`/`tarve dev`, whose terminal shows the error.
   */
  fatalDialog?: boolean;
  /**
   * Development mode: runtime errors render an in-window overlay and render() remounts in the same window. Defaults to TARVE_DEV=1.
   * `{ inspector: true }` also opens the visual inspector window (component tree, props, layout, picker, render counts,
   * events); `TARVE_INSPECTOR=1` (`tarve dev --inspect`) opens it too. (TARVE_INSPECT is the automation's node-tree path.)
   */
  dev?: boolean | DevOptions;
  /** Show the native frame-time graph. Defaults to TARVE_FRAME_OVERLAY=1. Never schedules frames on its own. */
  frameOverlay?: boolean;
  /** Animation frames per second (transitions, `spin`, keyframes); `null` follows the display's refresh rate. Default 60. */
  maxFps?: number | null;
  /**
   * Font files the app ships, like CSS `@font-face`: TTF/OTF/WOFF2 paths (or `import font from "./Inter.ttf" with { type: "file" }`).
   * Each font is then available by its family name in `fontFamily`.
   */
  fontFaces?: readonly string[];
  /**
   * Remember the window's size, position and maximized state between runs, per user
   * (`<config dir>/<app>/window-state.json`): `true` for this window, or a key naming it.
   * A saved position off every monitor reopens the window centred.
   */
  rememberWindow?: boolean | string;
  /** What the window close button does without an onCloseRequest handler: quit (default) or hide the window, e.g. for tray apps. */
  closeBehavior?: "exit" | "hide";
  /**
   * Windows and Linux, opt-in (tray apps): closing the window (its close button, `close()`) no
   * longer ends the app, nor the windows `openWindow` opened. The window goes away with its GPU
   * renderer (on Windows and X11 it is hidden; Wayland, which cannot hide a window, destroys it)
   * and `show()` or `activate()` opens it again as it was; `onLastWindowClosed` tells when no
   * window is left open. The app then runs until `quit()`, a stop signal or the session's end.
   * Elsewhere (macOS, Android) it is reported as unsupported and closing the window quits.
   */
  keepRunning?: boolean;
  /**
   * GPU antialiasing on Windows (D3D11). `0` (default): no multisampling; shape edges
   * get a one-pixel coverage fringe, ~30 MB less memory. `2`, `4` or `8`: MSAA with that
   * many samples, smoother clip edges (rounded `overflow: hidden`, gradients). `TARVE_MSAA` overrides it.
   */
  msaa?: 0 | 2 | 4 | 8;
  /**
   * Text on Windows' GPU renderer. `"grayscale"` (default): the same glyph pixels as the
   * CPU renderer and Linux. `"cleartype"`: DirectWrite rasterizes glyphs with Windows'
   * hinting and subpixel ClearType, as native apps draw them; transparent windows, variable
   * fonts and a system with ClearType turned off keep grayscale. `TARVE_TEXT_RENDERING` overrides it.
   */
  textRendering?: TextRendering;
  /**
   * Report every key press and release to `onEvent` as `keyboard` events (DOM `key`/`code`, and
   * `shortcut`/`shortcutFallback`, the names app hotkeys match it as), whatever is focused.
   */
  keyboardEvents?: boolean;
  /** Report every mouse button press/release and wheel turn to `onEvent` as `pointer` events, on the deepest node under the pointer. */
  pointerEvents?: boolean;
  /**
   * `false`: an event handler, hotkey, menu, tray or notification click, thumbnail button, Escape
   * or Back that ran no longer renders the app again by itself (each render runs the whole view):
   * renders come from `store()` writes, `app.update()`, a component's `rerender()` and the other
   * triggers, and signals still set their nodes without one. For apps that keep their state in
   * stores and signals (a hover that changes nothing renders nothing). An edit of a text field or
   * a value control still renders (a controlled field shows what its handler kept), as does a
   * built-in control's own state (an uncontrolled Select, a Tooltip, the menu bar) and a focus a
   * component asks for. `@tarve/ui-extra`'s command components (`EditableText`, `FindBar`,
   * `GridView`, `ShortcutRecorder`, `SplitButton`, `Toolbar`) keep their uncontrolled state in
   * plain variables: control their values, or leave this on. Default `true`. Windows opened with
   * `openWindow` take the opener's.
   */
  renderAfterHandlers?: boolean;
  /**
   * Windows, opt-in: after this many ms without a new frame, move the process's pages to the
   * standby list (`EmptyWorkingSet`), and do the same when a window is hidden or minimized.
   * Task Manager's working set drops but nothing is freed: commit stays the same and touched
   * pages fault back in. Unset or `false` never trims. `TARVE_TRIM` (ms, or 0 to disable) overrides it.
   */
  memoryTrimDelay?: number | false;
  /**
   * Least memory over speed: the CPU renderer (no GPU driver, ~90 MB less, more CPU
   * per frame while animating or scrolling) and no MSAA. Explicit `renderer` and `msaa`
   * still win. A minimized or hidden window gives its renderer back
   * and asks Windows for EcoQoS with or without this option.
   */
  lowPower?: boolean;
  /**
   * Windows app identity (AppUserModelID). Without it, media controls and notifications show
   * the host executable (bun.exe, node.exe) or "Unknown app". `icon` is an .ico/.png path.
   * The app never writes a Start menu shortcut itself; the installer (`tarve package --format setup`) does,
   * and the media flyout takes the app's name from that shortcut.
   * `id` also names the app's folders (`appConfigDirectory()`, `standardDirectories()`'s
   * `appConfig`, `appData`, `appCache`). Tarve moves its own files there (window state,
   * `secureStore`, crash logs) from the folder named after the package; the app moves its own
   * from `appConfigDirectory(<package.json tarve.appId or name>)` itself, and that folder stays.
   */
  appIdentity?: { id: string; name: string; icon?: string };
  /**
   * How the app names itself in the User-Agent of the runtime's remote image and media
   * requests, which the runtime follows with `(tarve/<version>)`; `fetch`, the updater and
   * WebSocket connections don't send it. By default the app's `name/version` (package.json
   * under `tarve run`/`dev`/`build`, else `appIdentity.name`, else package.json `tarve.appId`).
   * Tile and API servers may ask for one that identifies the app and a contact
   * (`"MyMap/1.2 (+https://mymap.example/contact)"`).
   */
  userAgent?: string;
  /**
   * Window and taskbar icon: a .png/.ico/.jpg/.webp path (or `import icon from "./icon.png" with { type: "file" }`)
   * or a data URL. Defaults to the `tarve.icon` of the app's package.json under `tarve run`/`dev`/`build`.
   */
  icon?: string;
  /** URL schemes the app opens (`"myapp"` for `myapp://…`): what `onOpenUrl` reports. Register them with `registerProtocol` or a package. */
  protocols?: readonly string[];
  /** File types the app opens: what `onOpenFiles` reports. Register them with `registerFileType` or a package. */
  fileTypes?: readonly FileTypeAssociation[];
  /**
   * Plugins (`definePlugin`, usually imported from their npm package). Each one's setup runs
   * once, before the window opens; their commands are called with `app.invoke`.
   */
  plugins?: readonly TarvePlugin[];
}

export interface SystemMediaSession extends NativeSystemMediaSession {
  onAction?: (action: "play" | "pause" | "next" | "previous" | "seek", time?: number) => void;
}

/**
 * A system notification: a toast on Windows, org.freedesktop.Notifications on Linux, the
 * notification shade on Android (which asks for POST_NOTIFICATIONS the first time on Android
 * 13+). No tray icon is needed. Clicking it brings the window forward and runs `onClick`.
 */
export interface NotifyOptions {
  title: string;
  body?: string;
  onClick?: () => void;
  /** Names the notification: a later `notify` with the same id replaces it, `cancelNotification(id)` drops it. */
  id?: string;
  /**
   * Show it later (a `Date` or epoch ms). Android arms an alarm that fires with the app closed
   * (declare RECEIVE_BOOT_COMPLETED to keep it across a reboot, SCHEDULE_EXACT_ALARM for exact
   * timing); desktops keep a timer while the app runs.
   */
  at?: Date | number;
  /**
   * Android: show it on entering (or, with `leave`, leaving) a circle around a place, with the
   * app closed too. Needs ACCESS_FINE_LOCATION, and ACCESS_BACKGROUND_LOCATION ("Allow all the
   * time") to fire in the background; the app asks for them. `{ supported: false }` on desktops.
   */
  place?: NotificationPlace;
  /** An absolute path of a picture shown with it (Windows: the toast's logo; Linux: the `image-path` hint). */
  image?: string;
  /** Shown without a sound. */
  silent?: boolean;
  /** Replaces the notification still shown with the same `tag` (and `group`, Windows) instead of adding one. */
  tag?: string;
  /** Windows: the toast group `tag` is unique within. */
  group?: string;
  /**
   * Text handed back with the click (`onNotificationClick`). On Windows a click after the app exited starts
   * it and delivers this notification's `id` and `args` to the new run.
   */
  args?: string;
}
/** A click on a notification (`onNotificationClick`): its `id` and `args`. */
export interface NotificationClick { id?: string; args?: string }
export type { TaskbarProgressState, AttentionKind, MessageBoxKind } from "../protocol";
/** `supported: false` where the platform has no taskbar button (macOS, Android, the browser). */
export interface TaskbarResult { supported: boolean }
export interface MessageBoxOptions {
  /** The window title; the app's name by default. */
  title?: string;
  message: string;
  /** Text under the message. */
  detail?: string;
  /** Button labels, in order; `["OK"]` by default. */
  buttons?: readonly string[];
  /** The button Enter presses (index); the first by default. */
  defaultId?: number;
  /** The button a dismissal (Escape, the close button) answers (index); -1 when unset. */
  cancelId?: number;
  kind?: MessageBoxKind;
  /** A checkbox under the message. */
  checkbox?: { label: string; checked?: boolean };
}
export interface MessageBoxResult {
  /** The index of the button pressed: `cancelId` (or -1) when dismissed. */
  button: number;
  /** The checkbox's state when it closed. */
  checked: boolean;
  /** False where there is no native message box (macOS, Android, headless): nothing was shown. */
  supported: boolean;
}
export interface NotificationPlace {
  latitude: number;
  longitude: number;
  /** Metres; default 150. */
  radius?: number;
  leave?: boolean;
}
/** `supported: false` when the platform cannot honour `place`. */
export interface NotifyResult { supported: boolean }

export type DiagnosticInput = Extract<NativeCommand, { type: "input" | "resize" }>;
/** JS update phases, each a summary in milliseconds. */
export interface AppJsStats {
  /** The view function and compileTree. */
  render: PhaseSummary;
  /** Building the patch against what the native tree holds. */
  diff: PhaseSummary;
  /** Updating the JS mirror of the native tree. */
  shadow: PhaseSummary;
  /** Serializing the patch and handing it to the native thread. */
  send: PhaseSummary;
  /** One whole update, from the queued render to the patch sent. */
  update: PhaseSummary;
  heapUsedMb: number;
}
export interface AppStats { js: AppJsStats; native: NativeStats }
/** Where the focus went when a window lost it; empty when it went to another app or is unknown. */
export interface WindowFocusChange {
  /** The app's window that took it: `"main"` for the first window, else its `openWindow` id. */
  to?: string;
  /** The node of that window under the pointer that a press reaches (the click that took the focus). */
  pointerTarget?: string;
}
/** `app.announce` options: `assertive` interrupts what the screen reader is saying. */
export interface AnnounceOptions {
  politeness?: "polite" | "assertive";
}
/** Where `app.popupMenu` opens: both in logical window px, or neither (at the pointer). */
export interface PopupMenuOptions {
  x?: number;
  y?: number;
}
/** `app.show` options. */
export interface ShowOptions {
  /**
   * `false` shows the window, restoring it if minimized, without taking the foreground: the app
   * in use keeps the keyboard and a drag in progress in another window goes on. Windows does
   * that; on macOS showing the window still makes it the key window, and on X11 restoring a
   * minimized window asks the window manager to activate it. Default `true`: the window
   * activates when shown, unless its `activation` says otherwise.
   */
  activate?: boolean;
}
/** `app.focus` options, as DOM `focus()` takes them. */
export interface FocusOptions {
  /** Leave every scroll area where it is instead of scrolling the node into view. */
  preventScroll?: boolean;
}
/** Options of a window opened with `app.openWindow`: an app of its own on the same native app. */
export interface OpenWindowOptions extends Pick<AppOptions, "rememberWindow" | "debug" | "renderer" | "componentAdapters" | "onError" | "dev" | "maxFps" | "msaa" | "textRendering" | "lowPower" | "keyboardEvents" | "pointerEvents" | "closeBehavior" | "renderAfterHandlers"> {
  /** Names the window in native events; unique among the app's open windows. Default `window-<n>`. */
  id?: string;
  /**
   * The window's own icon, as `icon` in the app options (default the app's). Windows and X11;
   * Wayland and macOS show the app's icon on every window, so an icon other than the first
   * window's gets an `error` there.
   */
  icon?: string;
  /**
   * A child window, owned by the app's first window: it stays above it, minimizes and restores
   * with it and closes with it (Windows owned window, X11 `WM_TRANSIENT_FOR`). On Wayland, where
   * winit cannot set the parent, it opens as a window of its own and the app gets an `error`.
   */
  child?: boolean;
  /**
   * A modal child window (`child` implied): until it closes, no pointer or keyboard input reaches
   * the first window, and a click there brings the modal window forward (Windows disables the
   * owner, as for system dialogs; X11 also marks it `_NET_WM_STATE_MODAL`). Blocking the owner's
   * input holds on every platform, Wayland included.
   */
  modal?: boolean;
  /**
   * An OS popup: frameless, above other windows, without a taskbar button, placed next to
   * `anchor` and closed (a close request, as the close button) when it loses the focus. `"tray"`
   * opens it by the app's tray icon (where Windows shows it; on Linux where the tray host last
   * said the icon was clicked, so one opened later without a click, e.g. from a shortcut, opens at
   * that last click point, which a panel moved since leaves behind; else at the pointer); a
   * point or rectangle `{ x, y, width?, height? }` is in logical px of the primary monitor
   * (`physical: true`: screen px), each under 1e7. Below the anchor, or above it where there is no
   * room, inside the work area of its monitor (X11: the part of it inside `_NET_WORKAREA`).
   * Wayland does not let a window place itself: there it opens where the compositor puts it, and
   * the app gets an `error`.
   */
  popup?: WindowPopup;
}

/** A `windowChange` the window went through (`app.onWindowChange`). */
export interface WindowChange {
  /** `restore` is back from minimized, `unmaximize` back from maximized. */
  change: WindowChangeKind;
  /** `move`: the window's outer top-left, in physical screen px (as `setBounds({ physical: true })` takes). */
  x?: number;
  y?: number;
}

/** What the shell told the window's AppBar (`app.onAppBarChange`). */
export interface AppBarChange {
  change: AppBarChangeKind;
}

/**
 * The taskbar's state (`app.taskbarState()`). `alwaysOnTop` is what the shell answers: since Windows 7
 * the taskbar is always on top, and Explorer neither reports nor takes it (`false`). `supported: false`
 * off Windows; `error` when the shell did not answer (no taskbar, or Explorer hung), the state then `false`.
 */
export interface TaskbarState { supported: boolean; autoHide: boolean; alwaysOnTop: boolean; error?: string }

/**
 * An Input or TextArea, as script reaches an HTML `<input>`/`<textarea>` (`app.textField(id)`).
 * Offsets are UTF-16 code units of its value, as in the DOM. Only the focused field holds a
 * selection: reads give `null` for another field, and `setSelectionRange` focuses the field first.
 */
export interface TextFieldHandle {
  readonly id: string;
  /** DOM `selectionStart`, read synchronously from native; `null` while the field does not have focus. */
  readonly selectionStart: number | null;
  /** DOM `selectionEnd`; equal to `selectionStart` at a caret. */
  readonly selectionEnd: number | null;
  /** DOM `selectionDirection`: `"backward"` when the caret is at the start; `"none"` at a caret. */
  readonly selectionDirection: SelectionDirection | null;
  /** The three in one native read; `null` while the field does not have focus. */
  selection(): TextSelectionRange | null;
  /**
   * DOM `setSelectionRange`: selects `start..end` (clamped to the value; a start past the end
   * starts there), the caret at the end `direction` names. `setSelectionRange(n, n)` places the
   * caret. The field takes focus first. Applied after a render `update()` queued.
   */
  setSelectionRange(start: number, end: number, direction?: SelectionDirection): void;
  /** DOM `select()`: selects the whole value (and focuses the field). */
  select(): void;
  /**
   * DOM `setRangeText`: `text` replaces `start..end`, or without them the selection (a field
   * without focus has its caret at the end). Typed as a paste is: one undo step (Ctrl+Z restores
   * the text it replaced), `onChange` with the new value, cut to `maxLength`; a read-only field,
   * or a number field it would make invalid, keeps its value. `selectMode` places the selection
   * after it (default `"preserve"`).
   */
  setRangeText(text: string, start?: number, end?: number, selectMode?: SelectMode): void;
  /** `document.execCommand("insertText")`: `text` replaces the selection, the caret after it. */
  insertText(text: string): void;
}

export interface AppHandle {
  ready: Promise<void>;
  closed: Promise<void>;
  /**
   * The error that ended the app (the native window failed, its thread panicked or the
   * event transport broke); undefined while it runs and after a normal close. `render()`
   * throws it once the window is gone, so the process does not exit with code 0.
   */
  readonly error: Error | undefined;
  /**
   * Reports an error the app, or a package it uses, caught but cannot handle, as the app's own
   * errors are: `onError` hears it with `source` `"app"` or `"listener"`, or without `onError` it
   * is logged; a `"listener"` one puts up the dev error overlay as a listener's error does. Any
   * other `source` throws a TypeError, and nothing is reported.
   */
  reportError(error: unknown, options?: ReportErrorOptions): void;
  update(): void;
  /** Renders a queued `update()` now instead of at the end of the task. */
  flush(): void;
  /**
   * Lays the window out now and returns these nodes' boxes: a synchronous layout
   * read (`getBoundingClientRect` right after a change). Renders a queued update
   * first and blocks until native answers. `undefined` when the bridge cannot
   * answer synchronously or native did not answer in time.
   */
  layout(ids: string[]): Record<string, LayoutBox> | undefined;
  /**
   * `layout` without blocking: renders a queued update, then resolves with these nodes'
   * boxes once native answers, while the JS thread keeps running (another window opening
   * does not freeze it). `undefined` when the app has closed.
   */
  layoutAsync(ids: string[]): Promise<Record<string, LayoutBox> | undefined>;
  /**
   * The focused text field and its selection (UTF-8 offsets into its value), read
   * synchronously. `undefined` when nothing editable has focus or the bridge cannot answer.
   */
  textSelection(): { id: string; anchor: number; focus: number } | undefined;
  /**
   * The DOM editing API of Input or TextArea `id` (`selectionStart`, `setSelectionRange`,
   * `setRangeText`…), in UTF-16 offsets into its value as the DOM counts them. No render is
   * needed; the handle stays valid while the id does.
   */
  textField(id: string): TextFieldHandle;
  /**
   * Closes this window without asking its `onCloseRequest`. Closing the first window ends the app
   * and every window, unless the app keeps running (`keepRunning`); it does not ask `onQuitRequest`.
   */
  close(): void;
  /**
   * Asks the app to quit: every `onQuitRequest` handler runs, and unless one calls
   * `preventDefault()` (or throws) the app and all its windows close, also under `keepRunning`.
   * Returns whether it quits; an app that already closes (`close()`, a quit under way) or has
   * closed quits without asking. A window opened with `openWindow` quits the whole app.
   */
  quit(): boolean;
  /**
   * Hears every request to quit the app: `app.quit()` (`reason: "app"`), Ctrl+C or SIGTERM
   * (`"signal"`; a second signal exits at once), `app.relaunch()` (`"relaunch"`). `preventDefault()`
   * keeps the app running, e.g. to ask about unsaved work and quit later. Closing a window asks its
   * `onCloseRequest` instead. Returns what removes the handler.
   */
  onQuitRequest(handler: (request: QuitRequest) => void): () => void;
  /** Under `keepRunning`: the app's last open window closed (the first one, and every one `openWindow` opened). */
  onLastWindowClosed(listener: () => void): () => void;
  /**
   * Windows and Linux: the OS ends the session. Windows: logoff, shutdown, or an installer's
   * Restart Manager closing the app (`reason: "close"`). Linux: shutdown and reboot, through
   * logind (a delay inhibitor is held while a handler is registered). A Linux logout is no session
   * end: with logind's KillUserProcesses=yes it sends SIGTERM, a quit request (one a handler keeps
   * holds the logout until systemd's stop timeout, 90 s by default); otherwise the app loses its
   * display. The session waits until every handler (and the promise it returns) settled, for at
   * most 4 s on Windows (which reports an app that has not answered within 5 s) and logind's
   * InhibitDelayMaxSec on Linux (5 s by default), then the app quits without asking
   * `onQuitRequest` (`event.expired` turns true when the hold ran out first). Native requests the
   * handlers make meanwhile are answered; on Windows input that came before them waits for the
   * hold's end. Elsewhere (macOS, Android) registering reports an error. Returns what removes the
   * handler.
   */
  onSessionEnd(handler: (event: SessionEndEvent) => void | PromiseLike<void>): () => void;
  /**
   * Windows and Linux: quits the app (`onQuitRequest` with `reason: "relaunch"` may keep it) and,
   * once it closed, its plugins cleaned up and `cleanup` settled (one that fails is reported, and
   * the relaunch goes on), starts the program again with the arguments it was started with, from
   * the directory it was started in, on its own (the single-instance lock is released first), then
   * settles `app.closed` and ends the process: with 0, or 1 when the program could not start. A
   * stop signal during the relaunch, or an error that ended the app, lets `cleanup` run and starts
   * nothing: the process exits as the signal says, or with 1. Under `tarve run` and `tarve dev`
   * the CLI starts the app again. Returns false when a handler kept the app, or when a stop signal
   * quit it already: `cleanup` still runs, then the process exits as the signal says. Throws on
   * macOS and Android, where it is not supported.
   */
  relaunch(options?: RelaunchOptions): boolean;
  /**
   * Opens another window of the app, rendering `view` (a `<Window>` of its own: title,
   * size, position, backdrop…). It returns that window's own handle: `update()`,
   * `close()`, `closed`, `onEvent`, `inspect()`… for that window only. The tray,
   * notifications, media session, desktop widget and `alwaysOnBottom`/`skipTaskbar`
   * stay with the first window. Closing the first window closes every other one, unless
   * the app keeps running (`keepRunning`).
   */
  openWindow(view: () => VNode, options?: OpenWindowOptions): AppHandle;
  /**
   * Gives node `id` keyboard focus; ignored when it cannot take focus or does not exist. Its scroll
   * ancestors scroll to show it with room for its focus ring, unless `preventScroll`.
   */
  focus(id: string, options?: FocusOptions): void;
  /**
   * DOM `blur()`: clears keyboard focus, so typing no longer reaches a text field. With `id`, only
   * when that node has focus (`app.blur("search")`). The node that had focus gets `onBlur`.
   */
  blur(id?: string): void;
  /**
   * Ends the IME's composition where it shows (a text client gets `onComposition` with empty
   * text, then `onTextInput` with what it showed; a field takes it as typed), as focus leaving
   * does: before an editor's own change (a find-and-replace, a save) touches the text.
   */
  commitComposition(): void;
  /** Drops the IME's composition (a text client gets `onComposition` with empty text; a field shows what it had). */
  cancelComposition(): void;
  /**
   * Keyboard focus driven without a keyboard (a gamepad's D-pad, a TV remote): `up`, `down`,
   * `left` and `right` go to an open menu or Select as its arrow key, move a focused control only
   * along its own axis and up to its end (a slider a step, a text caret a character), move focus in
   * a group (radio buttons, tabs, a toggle group, a date grid, a tree, a navigation menu) to the
   * nearest member that way on screen, without wrapping, open a tree item on right and close it on
   * left, never reach `onKeyDown`, and otherwise move focus to the nearest node that takes it that
   * way on screen (from the window's top left or bottom right when none has focus), scrolling the
   * area around it while it shows none that way yet and resting on a scroll area that shows no
   * control, so a controller always gets out of a control and reads what scrolls; `next` and
   * `previous` go along the Tab order, and `activate` and `cancel` press Enter and Escape (A opens
   * a Select). The focus ring shows.
   */
  navigateFocus(action: FocusNavigation): void;
  /**
   * Screen readers speak `text` (a live region of the window): after what they are saying
   * (`politeness: "polite"`, default) or interrupting it (`"assertive"`). Nothing happens while no
   * assistive technology reads the window.
   */
  announce(text: string, options?: AnnounceOptions): void;
  /**
   * DOM `setPointerCapture`: pointer moves report to node `id` alone (`onPointerMove`), outside its
   * box too, and presses name it, until `capturePointer(null)` releases it. A drag needs it.
   */
  capturePointer(id: string | null): void;
  /** Scrolls a variable VirtualList to an item; `smooth` eases there like CSS `scroll-behavior: smooth`. */
  scrollToItem(id: string, index: number, offset?: number, options?: { smooth?: boolean }): void;
  /**
   * Scrolls a `<Scroll>` or a VirtualList (DOM `scrollTo`), each call even to where it is:
   * `y: "end"` reaches the bottom, after the layout of an update sent just before. A missing axis keeps its offset. `x` is CSS `scrollLeft`: `0`
   * and `"start"` are the start edge, the right one right to left, where offsets run negative
   * leftwards and `"end"` is the left end (as `onScrollPosition` reports them).
   */
  scrollTo(id: string, position: { x?: number | "start" | "end"; y?: number | "start" | "end"; smooth?: boolean }): void;
  /**
   * Scrolls each `<Scroll>` around node `id`, innermost first, until it shows (DOM
   * `scrollIntoView`; a `ref`'s `scrollIntoView`). It reads the layout synchronously: a bridge
   * that cannot answer scrolls nothing.
   */
  scrollIntoView(id: string, options?: ScrollIntoViewOptions): void;
  /**
   * Runs `handler` on `shortcut` while a window of this app has focus (not a system-wide hotkey); returns the unregister.
   * The key then does nothing else (a `Space` hotkey does not scroll or click), as `preventDefault` on a browser's keydown.
   * Not while a modal is open, unless `whileModal`. On a non-Latin layout a key also means the US key at its place.
   */
  registerHotkey(shortcut: string, handler: HotkeyHandler, options?: HotkeyOptions): () => void;
  /**
   * Runs `handler` on `accelerator` system-wide: whichever app has focus, and while this app's windows are hidden.
   * Resolves once the system answers: `registered`, else `code` and `error` say why (`conflict`: another app holds
   * the keys or this app registered it already; `unsupported`: macOS, Android, a Wayland desktop whose portal has
   * no GlobalShortcuts). The key is the one the active layout types the accelerator's character with, as for
   * `registerHotkey`. On Wayland the desktop asks the user to confirm the keys first (`description` names the hotkey there).
   */
  registerGlobalHotkey(accelerator: string, handler: HotkeyHandler, options?: GlobalHotkeyOptions): Promise<GlobalHotkeyResult>;
  /** Lets the keys of a global hotkey go: its handler runs no more. */
  unregisterGlobalHotkey(accelerator: string): Promise<void>;
  /** Lets every global hotkey of the app go. */
  unregisterAllGlobalHotkeys(): Promise<void>;
  /** Shows the window and restores it if minimized; `{ activate: false }` leaves the foreground where it is. */
  show(options?: ShowOptions): void;
  hide(): void;
  minimize(): void;
  /** Shows the window, restores it if minimized and brings it to the front (a second launch, a tray click). */
  activate(): void;
  /** Maximizes (`true`) or restores (`false`) the window. */
  setMaximized(maximized: boolean): void;
  /** Borderless full screen on the window's monitor (`true`), or back to the window it was (`false`). */
  setFullscreen(fullscreen: boolean): void;
  toggleFullscreen(): void;
  /** Whether the window is full screen now: the app's request, F11-style system shortcuts or the OS. */
  isFullscreen(): boolean;
  /** Called when the window enters or leaves full screen, however it happened. Returns the unsubscribe. */
  onFullscreenChange(listener: (fullscreen: boolean) => void): () => void;
  /** Whether the window is the active one (has the keyboard focus), as its `windowFocus` events report it. */
  isFocused(): boolean;
  /**
   * Called when the window becomes or stops being the active window (DOM `window` focus/blur).
   * On blur, `change` says where the focus went (Windows): `to` another window of this app and the
   * `pointerTarget` node the click there reaches, so a menu window that closes on blur can tell a
   * click on its own anchor (which would reopen it) without timing. Returns the unsubscribe.
   */
  onFocusChange(listener: (focused: boolean, change: WindowFocusChange) => void): () => void;
  /**
   * The native window: HWND on Windows, XID on X11 (`wl_surface*` on Wayland, `NSView*` on macOS),
   * as a decimal string for FFI. `undefined` until `ready`.
   */
  nativeHandle(): string | undefined;
  /**
   * Moves and/or resizes the window after it opened: `x`/`y` its outer top-left, `width`/`height`
   * its client size, in logical px (physical screen px with `physical: true`). Missing fields keep their value.
   */
  setBounds(bounds: { x?: number; y?: number; width?: number; height?: number; physical?: boolean }): void;
  /** The whole window's opacity, 0–1 (Windows and X11). The Window's `opacity` prop sets it declaratively. */
  setOpacity(opacity: number): void;
  /**
   * Called as the window is minimized, restored, maximized, unmaximized, shown, hidden or moved,
   * however that happened (the app, the user, the system), once per change; listening costs
   * nothing until the first listener. Windows and X11 report all of them; Wayland tells a window
   * neither that it is minimized nor where it is, so there `minimize`, `restore` and `move` never
   * come and the app gets an `error` saying so. macOS and Android report none: the app gets an
   * "unsupported" `error` as a listener registers. Returns the unsubscribe.
   */
  onWindowChange(listener: (change: WindowChange) => void): () => void;
  /**
   * The window's own icon from now on: a .png/.ico/.jpg/.webp path or a data URL (as `icon` in the
   * app options); an empty file or data URL throws. Windows (title bar and taskbar) and X11;
   * Wayland takes the icon from the app's desktop entry and macOS and Android have none per
   * window, so there the app gets an `error`.
   */
  setIcon(icon: string): void;
  /** The content zoom (0.25–5): layout and text are laid out and drawn this much larger; the window keeps its size. */
  setZoom(zoom: number): void;
  /** The content zoom now (1: none), as `zoom` events report it. */
  zoom(): number;
  /** Called when the content zoom changes (`setZoom`, the `zoom` prop or the zoom keys of `zoomShortcuts`). Returns the unsubscribe. */
  onZoomChange(listener: (zoom: number) => void): () => void;
  /**
   * Windows: docks the window to a screen edge as an AppBar, `size` logical px thick (default 48),
   * reserving that space (maximized windows and the desktop stop at it); `null` gives the space
   * back and releases the AppBar, which stays registered with the shell, reserving nothing, while
   * `onAppBarChange` listeners are registered. Released on close too. Pair with `frameless` and `skipTaskbar`. `overlap` (logical px, default 0)
   * lets the window reach that far past the reserved strip into the screen (a shadow, a hover
   * lift) without reserving it. `setBounds` on a docked bar re-docks it through the shell: the
   * size across the edge (less `overlap`) is the new thickness, `x`/`width` (`y`/`height` on a
   * side edge) the stretch of the edge the window covers, and the position picks the monitor.
   * Reaches Explorer's taskbar even when the app hosts a `Shell_TrayWnd` of its own.
   */
  appBar(edge: AppBarEdge | null, options?: { size?: number; overlap?: number }): void;
  /**
   * Windows: called with what the shell tells AppBars: a full-screen app opened or closed
   * (`fullscreenOpen`, `fullscreenClose`), the taskbar's auto-hide or always-on-top state changed
   * (`taskbarState`), the taskbar or another AppBar moved (`position`; a docked bar has docked again
   * by then), the user is about to cascade, tile or minimize every window or did (`arrangeStart`,
   * `arrangeEnd`). The shell tells only AppBars: while a listener is registered, a window that
   * `appBar` has not docked registers as an AppBar that reserves no space (`appBar(null)` keeps that
   * registration), let go as the last listener goes or the window closes. Without Explorer's
   * taskbar (the app started before it, Explorer restarting) an `error` says so, and the window
   * registers once the taskbar starts. Elsewhere never called:
   * Linux, macOS and Android report an `error` as a listener registers. Returns the unsubscribe.
   */
  onAppBarChange(listener: (change: AppBarChange) => void): () => void;
  /**
   * Windows: the taskbar's auto-hide and always-on-top state (`ABM_GETSTATE`), from Explorer's taskbar
   * even when the app hosts a `Shell_TrayWnd` of its own. Explorer takes 90–500 ms to answer while it is
   * busy: the call waits on a native thread of its own, never on the window's or the app's thread.
   */
  taskbarState(): Promise<TaskbarState>;
  /**
   * Windows: sets the taskbar's auto-hide and always-on-top state (`ABM_SETSTATE`; a field left out
   * keeps its value) and resolves with the state read back, as `taskbarState()` reaches it. Nothing is
   * set when the taskbar already is so. Changes no window's z-order.
   */
  setTaskbarState(state: { autoHide?: boolean; alwaysOnTop?: boolean }): Promise<TaskbarState>;
  /**
   * The progress the window's taskbar button shows, 0–1; `null` removes it. `state`: `normal` (default),
   * `indeterminate`, `error`, `paused`. Windows: ITaskbarList3. Linux: the Unity LauncherEntry (KDE Plasma,
   * Dash to Dock, Plank), which needs `appIdentity` and has one bar kind (`indeterminate` shows none).
   */
  setTaskbarProgress(progress: number | null, options?: { state?: TaskbarProgressState }): TaskbarResult;
  /**
   * A count on the taskbar button; `null` or 0 removes it. Windows: an overlay icon (`99+` past 99),
   * `description` read by screen readers. Linux: the LauncherEntry count (needs `appIdentity`).
   */
  setBadge(count: number | null, options?: { description?: string }): TaskbarResult;
  /**
   * Asks for the user's attention until the window is focused: Windows flashes the taskbar button
   * (`critical`, the default, also the title bar), X11 sets the urgency hint, Wayland asks for activation.
   * `null` stops; nothing happens while the window is active.
   */
  requestAttention(kind?: AttentionKind | null): TaskbarResult;
  /** Every monitor (physical px, work area, scale, primary) and the pointer's screen position (`null` where unknown, e.g. Wayland). */
  screens(): Promise<{ screens: ScreenInfo[]; cursor: { x: number; y: number } | null }>;
  /** The monitor the window is on (most of it), as `screens()` lists it; `undefined` where unknown (Wayland, no window yet). */
  screen(): Promise<ScreenInfo | undefined>;
  /**
   * Drags `data` out of element `id` to other apps (Explorer, Finder, a browser, an editor) as a
   * system drag, while the primary button that pressed is held: call it from `onDragStart` (that
   * in-app drag then ends, cancelled) or a pointer handler. Resolves once the drag ends, with the
   * effect the target took: on `move`, remove what was moved. Windows and macOS; elsewhere it
   * resolves `{ effect: "none", supported: false }`.
   */
  startDrag(id: string, data: DragOutData, options?: DragOutOptions): Promise<DragOutResult>;
  /**
   * Called with every monitor when they change: one added or removed, a resolution or scale
   * change, or (Windows) a work area moved by the taskbar or an AppBar. Event-driven, once for each
   * burst of system notifications that leaves the screens different: Windows' display messages;
   * on Linux RandR (X11) or the compositor's outputs (Wayland), followed only while a listener is
   * subscribed. macOS: not supported (never called). Returns the unsubscribe.
   */
  onScreensChange(listener: (screens: ScreenInfo[]) => void): () => void;
  /**
   * Whether the system starts the app when the user signs in: the Run value the Windows setup
   * writes (HKCU, named by the app id; off when the user turned it off in Task Manager), a packaged
   * (MSIX) app's StartupTask (`tarve package --format msix` with package.json `tarve.startAtLogin`),
   * a Linux XDG autostart entry (the user's, else a system-wide one of the same name, which turning
   * it off hides). `{ supported: false }` on macOS.
   */
  startAtLogin(options?: Pick<StartAtLoginOptions, "id">): Promise<StartAtLoginResult>;
  /**
   * Turns starting at sign-in on or off, at run time (a settings toggle): this executable (and its
   * script under a runtime) with `args`. Turning it on clears the user's earlier "off" in Task
   * Manager; a packaged app's StartupTask the user turned off stays off (`error` says so).
   */
  setStartAtLogin(enabled: boolean, options?: StartAtLoginOptions): Promise<StartAtLoginResult>;
  /**
   * Keeps the system from sleeping while held, and the screen on too with `display`: the window
   * thread's execution state on Windows. On Linux a logind `sleep:idle` block inhibitor, and what the
   * desktop honours: GNOME's session manager (and MATE's, Cinnamon's, Budgie's, which share its
   * interface) for suspend and, with `display`, idle; `org.freedesktop.PowerManagement` (KDE Plasma,
   * Xfce) for suspend; `org.freedesktop.ScreenSaver` for `display` elsewhere. A desktop with none of
   * these that suspends through logind as the user honours the inhibitor only from systemd 257 on.
   * `supported: false` with `error` when nothing could hold the system; `error` names any of these
   * that failed. Holds add up until each is released; closing the window releases them.
   * On Windows devices with Modern Standby a hold without `display` may not keep the system out of
   * standby once the display turns off; a `display` hold keeps the screen on, and so the system
   * awake. Sleep the user asks for (power button, lid, Start > Sleep) ends every hold.
   * `{ supported: false }` on macOS.
   */
  keepAwake(options?: KeepAwakeOptions): KeepAwakeHold;
  /** On battery or on AC now. */
  powerState(): Promise<PowerState>;
  /**
   * Called with the power state now, then whenever it changes (AC plugged or unplugged) and when the
   * system is about to suspend (`event: "suspend"`) or resumed (`"resume"`): powrprof notifications
   * on Windows; logind `PrepareForSleep` and UPower on Linux, where a logind delay inhibitor holds
   * the suspend until the app took the event, at most 2 s. Returns the unsubscribe.
   */
  onPowerChange(listener: (state: PowerChange) => void): () => void;
  /** The battery now (Windows `GetSystemPowerStatus`, UPower's display device on Linux). */
  battery(): Promise<BatteryStatus>;
  /**
   * Called with the battery now, then on its changes: on Linux every change UPower reports (level,
   * charging, estimates); on Windows when the power source (AC or battery) or the percentage changes,
   * the only battery changes Windows tells of, so `dischargingTime` is as of the last of those.
   * Returns the unsubscribe.
   */
  onBatteryChange(listener: (state: BatteryStatus) => void): () => void;
  /** Online (internet access) and metered now: the internet connection profile on Windows, NetworkManager on Linux. */
  network(): Promise<NetworkStatus>;
  /** Called with the network now, then whenever it goes online or offline or its cost changes. Returns the unsubscribe. */
  onNetworkChange(listener: (state: NetworkStatus) => void): () => void;
  /**
   * Called with whether memory is low now, then when that changes: Windows' memory resource
   * notifications; on Linux the kernel's memory pressure (a PSI trigger), or available memory under
   * 5 % (`/proc/meminfo`, read every 5 s while subscribed) where PSI triggers are not open to the user.
   * Returns the unsubscribe.
   */
  onMemoryPressure(listener: (state: MemoryPressure) => void): () => void;
  /** The user's languages and regional formats (see `SystemLocale`). */
  locale(): Promise<SystemLocale>;
  /** Called with the locale now, then when the user changes their regional settings (Windows; Linux sessions set it at sign-in). Returns the unsubscribe. */
  onLocaleChange(listener: (locale: SystemLocale) => void): () => void;
  /**
   * Shows a system tray icon (Windows, Linux); `onAvailability` / `availability()` say whether it can be seen.
   * Icons with different `id`s show side by side; a call with an id already shown (default `"tray"`) replaces
   * that icon.
   */
  tray(options: TrayOptions): TrayHandle;
  /**
   * Shows `items` as a context menu at `x`, `y` (logical window px; default: at the pointer) and resolves once it
   * closes with the id of the item chosen (after its `onSelect` ran), or null when dismissed or for an Edit role
   * item (which ran on the field). Windows shows its own popup menu (`TrackPopupMenuEx`); Linux draws it in the
   * window, as the edit menu is. Rejects where there is neither (macOS, Android, the browser), while another popup
   * menu of the window is open, and on Linux while the window is hidden or minimized (hiding or minimizing it
   * closes an open one with null). Asked for during a right press (`onContextMenu`), it shows once the button is up.
   * Its window comes forward first (the foreground on Windows; raised and focused on Linux), so one asked for from a
   * tray click or a timer has the keyboard and closes on a click elsewhere.
   */
  popupMenu(items: readonly MenuBarItem[], options?: PopupMenuOptions): Promise<string | null>;
  /**
   * Runs `action` on the focused text field as its shortcut does (Ctrl+Z, Ctrl+X…): what Edit menu items and
   * toolbar buttons do. While no field has focus it acts on the field focus last left for another node or window
   * (the button or menu that ran it took the focus), with the selection that field had.
   */
  editAction(action: EditMenuAction): void;
  /**
   * The window's menu bar, replaced as a whole on each call; `null` removes it. Drawn in
   * the theme at the top of the window (after a `TitleBar`), the same on every system, with
   * F10 and Alt access keys (`&File`). `{ native: true }` uses the system's instead (a
   * Win32 menu on Windows, framed windows only). Choosing an item runs its `onSelect` and
   * `onEvent` sees `{ type: "menu", id }`; an item's `accelerator` also runs it from the
   * keyboard. Place `<AppMenuBar items>` yourself to put it elsewhere (inside a `TitleBar`).
   */
  menuBar(items: readonly MenuBarItem[] | null, options?: MenuBarOptions): void;
  systemMedia(session: SystemMediaSession | null): void;
  /** Shows a system notification (see `NotifyOptions`); the same call on every platform. */
  notify(options: NotifyOptions): NotifyResult;
  /** Drops a notification `notify({ id, at | place })` armed and has not shown yet. */
  cancelNotification(id: string): void;
  /**
   * Every notification click, after its `onClick`: its `id` and `args`. On Windows this includes a click on a
   * notification of an earlier run, which starts the app; call it right after `createApp` to receive that one.
   */
  onNotificationClick(listener: (click: NotificationClick) => void): () => void;
  /**
   * A native message box modal to the window (Windows: a task dialog; Linux: zenity). Resolves with the
   * button pressed and the checkbox's state once it closes.
   */
  messageBox(options: MessageBoxOptions): Promise<MessageBoxResult>;
  /**
   * Windows: the app's jump list (right-click on the taskbar button or Start entry), replacing the last one;
   * `null` removes it. Each item starts the app again with its `args`. It stays after the app exits until
   * replaced, and the Windows installer removes it on uninstall. `supported: false` elsewhere; on Linux
   * declare tasks in package.json `tarve.jumpList.tasks`, which `tarve package` (deb, tar) writes as the
   * desktop entry's actions.
   */
  setJumpList(list: JumpList | null): Promise<JumpListResult>;
  /**
   * Windows: up to 7 buttons under the taskbar thumbnail of the window, replacing the last ones (`[]`
   * removes them). A click runs the button's `onClick` and the `onThumbnailButton` listeners.
   */
  setThumbnailButtons(buttons: readonly ThumbnailButton[]): TaskbarResult;
  /** Every thumbnail toolbar button click, after its `onClick`, with the button's id. */
  onThumbnailButton(listener: (id: string) => void): () => void;
  /** Runtime permission states by name (`CAMERA` or `android.permission.CAMERA`); every name is "granted" on desktops. */
  checkPermissions(names: readonly string[]): Promise<Record<string, PermissionState>>;
  /**
   * Android: shows the system prompt for the permissions not granted yet (each must be in the
   * manifest: package.json `tarve.android.permissions` or `tarve build --permission`) and
   * resolves with every state. Desktops grant every name at once.
   */
  requestPermissions(names: readonly string[]): Promise<Record<string, PermissionState>>;
  /** HTMLMediaElement methods for an `<audio>` element by id. */
  media(id: string): MediaController;
  /** Hands a producer's swap chain to a `<surface>` element by id. */
  surface(id: string): SurfaceController;
  /**
   * A mounted `<canvas>` by id, drawn imperatively: `app.canvas(id).getContext("2d")` keeps one
   * context per canvas, and what it draws reaches the canvas once per frame without a render.
   */
  canvas(id: string): CanvasController;
  openFileDialog(options?: FileDialogOptions): Promise<string | undefined>;
  openFilesDialog(options?: FileDialogOptions): Promise<string[]>;
  openFolderDialog(options?: FileDialogOptions): Promise<string | undefined>;
  saveFileDialog(options?: FileDialogOptions): Promise<string | undefined>;
  /** Android: a sign-in page in the system WebView; resolves with the cookies of `cookieUrl` (see `NativeRequests.webSignIn`). */
  webSignIn(options: WebSignInOptions): Promise<string | undefined>;
  onEvent(listener: (event: NativeEvent) => void): () => void;
  /**
   * Links of `protocols` the app is asked to open: those it was launched with (right after
   * this call), then those of later launches `requestSingleInstance` hands to this process.
   */
  onOpenUrl(listener: OpenUrlListener): () => void;
  /** Files (absolute paths) of `fileTypes` the app is asked to open, like `onOpenUrl`. Android copies a shared document into the app's cache first. */
  onOpenFiles(listener: OpenFilesListener): () => void;
  /** The system share sheet (Android chooser, Windows share UI); `{ supported: false }` on Linux. Resolves once it is shown. */
  share(options: ShareOptions): Promise<ShareResult>;
  /** One location fix (Android LocationManager, Windows Geolocator); asks for the location permission first. `{ supported: false }` on Linux. */
  getCurrentPosition(options?: PositionOptions): Promise<PositionResult>;
  /** Location fixes about every second until the returned function is called; errors come to `callback` too. */
  watchPosition(callback: (result: PositionResult) => void, options?: Pick<PositionOptions, "highAccuracy">): () => void;
  /** Dictation (Android SpeechRecognizer); asks for the microphone permission first. `{ supported: false }` on desktops for now. */
  recognizeSpeech(options?: SpeechOptions): SpeechSession;
  /** A biometric (or device PIN) check: Android BiometricPrompt, Windows Hello. `{ supported: false }` on Linux. */
  authenticate(options: AuthenticateOptions): Promise<AuthenticateResult>;
  /**
   * Keeps the app running in the background while held: on Android a foreground service with an
   * ongoing notification (the latest `update`'s title and text) until the last `release()`.
   * `{ supported: false }` on desktops, which never suspend a running app.
   */
  keepAlive(options?: KeepAliveOptions): KeepAlive;
  /**
   * Content other apps share with this one through Android's share sheet (text, links, images,
   * files of package.json `tarve.android.shareTargets`), the launch's own right after this call.
   * Nothing on desktops, which offer no share target.
   */
  onShareReceived(listener: ShareReceivedListener): () => void;
  /**
   * Whether the app is in front of the user, as Android's activity reports it, from the app's
   * first render on: `"active"` while resumed; `"inactive"` from its creation or start until it
   * resumes (a launch renders its first view `"inactive"`, then turns `"active"`) and from its
   * pause (a system dialog such as a permission prompt in front, on the way out; on Android 9
   * and earlier also another app's pane having the focus in multi-window, where from Android 10
   * both panes stay resumed); `"background"` from its stop (another app or the home screen in
   * front, the screen off, also one of the app's own full-screen activities such as the
   * `webSignIn` page). Always `"active"` on desktops for now.
   */
  lifecycle(): AppLifecycleState;
  /**
   * Calls `listener` with `lifecycle()` right after this call (in a microtask) and with each
   * change after that. Returns the unsubscribe.
   */
  onLifecycleChange(listener: (state: AppLifecycleState) => void): () => void;
  /** Android: the vibrator plays `pattern` (ms, vibrating and pausing in turn, fractions rounded up; `0` or `[]` stops it). `{ supported: false }` on desktops and devices without a vibrator. */
  vibrate(pattern: number | readonly number[]): Promise<DeviceResult>;
  /** Android: a system haptic (`HapticFeedbackConstants`) as the user's settings allow. `{ supported: false }` on desktops. */
  hapticFeedback(feedback: HapticFeedbackKind): Promise<HapticFeedbackResult>;
  /** Android: locks the screen to an orientation (the Screen Orientation API's lock types). `{ supported: false }` on desktops. */
  lockOrientation(lock: OrientationLock): Promise<DeviceResult>;
  /** Android: lets the screen follow the device and the user's rotation setting again. */
  unlockOrientation(): Promise<DeviceResult>;
  /** Android: shows or hides the status and navigation bars (immersive sticky too), picks their icons, and lays the UI out under them. `{ supported: false }` on desktops. */
  setSystemBars(options: SystemBarsOptions): Promise<DeviceResult>;
  /** Android: the system photo picker; resolves with the `content://` URIs picked (none when dismissed). `{ supported: false }` on desktops. */
  pickMedia(options?: PickMediaOptions): Promise<PickMediaResult>;
  /** Android: a `content://` URI's bytes (on the QuickJS engine `node:fs` reads them too). `{ supported: false }` on desktops. */
  readContent(uri: string): Promise<ReadContentResult>;
  /** Secrets only this app on this device can open: Android Keystore, Windows DPAPI, the Linux keyring (Secret Service). */
  readonly secureStore: SecureStore;
  /**
   * Opens the file manager on the folder holding `path`, `path` selected: Explorer
   * (`SHOpenFolderAndSelectItems`); on Linux the file manager on the session bus
   * (`org.freedesktop.FileManager1`), else `xdg-open` on the folder. An absolute `path` may be
   * written either way (`C:/a/../b.txt`); a `\\?\` path names the file exactly as written, and
   * one the Shell has no other name for (`\\?\C:\d\report.`) is an `error`. `/x` names no drive on
   * Windows and is refused. `{ supported: false }` on macOS, Android and headless. The file
   * services share four native threads, and their timeouts (30 s, two minutes for
   * `moveToTrash`) count the wait for one: calls stuck on an offline network drive can make
   * the next ones time out.
   */
  showInFolder(path: string): Promise<FileResult>;
  /**
   * Moves `path` (a file or a folder) to the trash: the Recycle Bin, undoable from Explorer, with
   * no prompt; the FreeDesktop trash on Linux. Never deletes for good: where the drive has no
   * Recycle Bin (a network share, a `subst` drive), its bin is turned off or smaller than `path`
   * (its size limit, a policy), `path` stays and `error` says "no Recycle Bin for this drive".
   * `{ supported: false }` on macOS, Android and headless.
   */
  moveToTrash(path: string): Promise<FileResult>;
  /**
   * The icon of a file (`{ path }`) or of a file type (`{ extension: "pdf" }`), `size` px square
   * (default 32), as premultiplied RGBA for `<Image src={icon}>`: the Shell's icon on Windows, the
   * icon theme's for the MIME type on Linux. `{ supported: false }` on macOS, Android and headless.
   */
  fileIcon(options: FileIconOptions): Promise<FileIconResult>;
  /**
   * The user's directories: home, temp, documents, downloads, desktop, pictures, music, videos
   * (KNOWNFOLDERID on Windows, xdg-user-dirs on Linux; a folder the system has none set for is
   * absent, but for the desktop on Linux, `~/Desktop` then), the bases of settings, data and
   * caches, and the app's own `appConfig`, `appData` and `appCache` under them, named by
   * `appIdentity.id`, else package.json `tarve.appId`, its name or the script's name: the
   * folder of `appConfigDirectory()` and of Tarve's own files (window state, `secureStore`,
   * crash logs), which move there from the package's folder when `appIdentity.id` names another
   * (the app's own files there stay: see `appIdentity`). `{ supported: false }` on macOS, Android
   * and headless.
   */
  standardDirectories(): Promise<StandardDirectoriesResult>;
  /**
   * The system clipboard (see `AppClipboard`): the activity's ClipboardManager on Android, the OS
   * clipboard on desktops. Reads resolve `undefined` when it holds none of that kind; requests
   * reject when the clipboard cannot be reached (a Linux session without a display server).
   */
  readonly clipboard: AppClipboard;
  /** Sends the app to the background (Android: the task goes behind the launcher), else minimizes the window. */
  moveToBackground(): void;
  /**
   * Back navigation: Android's Back button or gesture. The topmost open Modal, Sheet, Popover or
   * CommandPalette closes first, on its own; then listeners run, highest `priority` first
   * (default 0, then the latest added), until one returns `true`. When none does, Android goes on
   * to the Window's `onCloseRequest` (or closes). With `escape: true` the listener also runs for an
   * Escape no open overlay or focused control took (desktops): opt-in, so apps that read Escape
   * themselves (a terminal) keep it. Returns the function that removes the listener.
   */
  onBack(handler: () => boolean | void, options?: { priority?: number; escape?: boolean }): () => void;
  /**
   * Calls a plugin command (`"<namespace>.<command>"`, see `definePlugin`); rejects when no
   * installed plugin registered it. `plugin.client(app)` gives typed calls.
   */
  invoke<R = unknown>(command: string, ...args: unknown[]): Promise<R>;
  inspect(): Promise<Snapshot>;
  /**
   * Where time and memory go: percentiles (ms) of the JS update phases and of the
   * native frame phases over their recent samples, plus process memory after each
   * startup stage. `reset` clears the samples after reading them.
   */
  stats(options?: { reset?: boolean }): Promise<AppStats>;
  /**
   * This window's performance: JS update and native frame phase percentiles (ms, recent
   * samples), native events received (counted from the first reading on) and synchronous
   * native requests (`layout`, `textSelection`) with the time they blocked. Read-only: the
   * samples `stats({ reset })` clears are left alone. Costs nothing until first called.
   */
  performance(): Promise<AppPerformance>;
  /**
   * Calls `listener` with `performance()` every `intervalMs` (default 1000, at least 100)
   * until the returned function is called or the window closes. Readings never overlap.
   */
  onPerformance(listener: (reading: AppPerformance) => void, intervalMs?: number): () => void;
  capture(path: string): Promise<void>;
  /** Advance the native deterministic motion clock. Requires debug mode. */
  advanceMotion(milliseconds: number): Promise<void>;
  debug(command: DiagnosticInput): void;
  /** Replace the view in the same native window, resetting component state. */
  remount(view: () => VNode): void;
  /** Toggle the native frame-time overlay. */
  setFrameOverlay(enabled: boolean): void;
  /** Animation frames per second; `null` follows the display's refresh rate. Motion keeps its speed. */
  setMaxFps(fps: number | null): void;
  /**
   * Calls `callback` once, as this window's next frame starts (the browser's
   * `requestAnimationFrame`): on the display's vsync, at its refresh rate, with the time
   * (`performance.now()`; a headless app's stepped clock: its own time) all of that frame's callbacks share. Changes made in it (signals,
   * renders) are drawn in the frame after; request again from the callback to animate. No
   * frames come while the window is hidden or minimized. Returns the handle
   * `cancelAnimationFrame` takes.
   */
  requestAnimationFrame(callback: (time: number) => void): number;
  /** Cancels a `requestAnimationFrame` callback that has not run yet. */
  cancelAnimationFrame(handle: number): void;
}

