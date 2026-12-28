import type { AppBarEdge, AppLifecycleState, AttentionKind, EditMenuAction, FocusNavigation, TaskbarProgressState, ScreenInfo, SceneDocument, LayoutBox, NativeEvent, NativeCommand, NativeNode, NativeStats, SelectionDirection, SelectMode, Snapshot, WindowOptions, WindowPopup } from "./protocol";
import type { TextSelectionRange } from "./components/input";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { appearanceEpoch, emitSystemAppearance, environmentKey, initialViewport, safeAreaKey, setEnvironment, setSafeArea, setSystemAppearance, setSystemAppearanceSource, setSystemContrast, trackViewport } from "./viewport";
import { applyMediaEvent, quietMediaEvent, type MediaController } from "./media-element";
import { BunFfiBridge, type NativeBridge } from "./bridge";
import { NativeBytes, eventBytes } from "./bridge/bytes";
import { boundControlValue, boundLabel, boundText, compileTree, resolveBoundStyle, type CompiledTree, type NodeBinding, invalidateMemos } from "./reconciler";
import { layoutInline, layoutPlain, type BoundInline } from "./inline-text";
import { setAppFonts } from "./text-layout-link";
import type { Owner, Signal } from "./signal";
import { NodeSetsCommand } from "./app/node-sets";
import { collectInBackground, noteFlushedValues, noteUpdate } from "./app/gc-pacer";
import { resolveStyleString } from "./theme";
import { normalizeHotkey, type HotkeyHandler, type HotkeyOptions } from "./hotkeys";
import { jsx, type VNode } from "./jsx-runtime";
import { createElementDispatcher } from "./app/element-events";
import { textBindingBatch } from "./reconciler/bindings";
import { createMediaSync, mediaController } from "./app/media";
import { surfaceController, trackSurfaceHandles, type SurfaceController } from "./surface";
import { CanvasRenderingContext2D, canvasFiles, canvasListSize, type CanvasController } from "./canvas";
import { flatNode, sameCanvas } from "./reconciler/diff";
import { createNativeRequests } from "./app/requests";
import { createClipboard } from "./app/clipboard";
import { answerEdit, editShadowNode, nativeShadow, reconciliationCommand, reconciliationCommands, shadowNode, windowOptionCommands, type ShadowTree } from "./app/shadow";
import { createTrayController, type TrayHandle, type TrayOptions } from "./app/tray";
import { createMenuBarController, prepareMenu, toNative as toNativeMenu, withMenuBar, type MenuBarItem, type MenuBarOptions } from "./app/menu-bar";
import { onToastsChange, withToasts } from "./toast";
import { flushStoreChanges, onStoreChange, storeChangesPending, trackStoreReads, type StoreReads } from "./store";
import { AppMenuBar, isMenuRole, menuBarState } from "./menu-bar";
import { renderRequested, takeFocusRequest, withRenderScope } from "./render-scope";
import { abandonOwners, commitOwners, disposeOwners, ownerFailed, type LifecycleHost } from "./lifecycle";
import { alignDelta, attachRef, detachRef, elementHandle, type ElementHandle, type ElementHost, type ScrollIntoViewOptions } from "./refs";
import type { Handlers } from "./reconciler/handlers";
export type { MenuBarItem, MenuBarOptions, MenuRoleItem } from "./app/menu-bar";

const APP_MENU_BAR_ID = "tarve-menubar";
/** A hotkey's flag: it also runs while a modal is open (`whileModal`). */
const WHILE_MODAL = 1;
/** A hotkey's flag: it opens the menu bar (F10, an Alt access key), so a text client taking raw keys gets the key instead. */
const MENU_KEY = 2;
/** The answer to a held input that changed nothing (`answerHeldInput`). */
const EMPTY_PATCH: NativeCommand = { type: "patch", nodes: [] };
/** How long after taking a held input JS may still answer it: under native's 33 ms hold
 * (`ANSWERED_INPUT_HOLD`), which starts when the input arrives, before JS takes it. */
const HELD_ANSWER_MS = 30;
/** How long after native took a held input JS waits for a promise its handlers returned: the
 * hold of a host that does not answer (`INPUT_HOLD`), so a slow one draws the release as soon. */
const HELD_PROMISE_MS = 10;

import { PhaseSamples } from "./app/stats";
import { DevErrorOverlay } from "./dev-overlay";
import { iconBytes, iconFileForShell, runtimeAppMetadata, userAgentProduct } from "./app-metadata";
export { render } from "./app/render";
import { applySavedState, useAppIdentity, windowStateStore } from "./window-state";
import { nativeAssetPath } from "./embedded-assets";
import { readAutomation, runAutomation } from "./app/automation";
import type { Inspector } from "./devtools/inspector";
import { loadDevtools, readControlAddress } from "./devtools/load";
export type { DevOptions } from "./devtools/inspector";

/** Bridges of windows opened with `openWindow`: they never get an inspector of their own. */
const childWindowBridges = new WeakSet<NativeBridge>();
/** Windows opened with `openWindow` share the first window's plugins and their commands. */
const childPluginHosts = new WeakMap<NativeBridge, PluginHost>();
/** And its quit, session end, last window and relaunch: they are the app's. */
const childLifecycles = new WeakMap<NativeBridge, AppLifecycle>();

type HostProcess = { cwd?(): string; env?: Record<string, string | undefined>; exit?(code: number): never; platform?: string };
const hostProcess = (): HostProcess | undefined => (globalThis as { process?: HostProcess }).process;

/** The directory the program was started in, noted as Tarve loads: a relaunch starts from it. */
const LAUNCH_DIRECTORY = (() => {
  // process.cwd() throws once the directory was removed under the process.
  try { return hostProcess()?.cwd?.(); } catch { return undefined; }
})();

/**
 * The file `tarve run` and `tarve dev` mark for a relaunch (supervise.ts), given to the process the
 * CLI starts as "<nonce>:<file>", the file holding the nonce. The first process to load Tarve with
 * it is the CLI's app, also through a shim between them (Volta's and Scoop's node.exe start node
 * as their child), and takes the nonce out of the file and the variable out of the environment: a
 * process the app starts with the variable all the same (Bun.spawn passes the environment the
 * process started with) finds no nonce, and relaunches on its own.
 */
const RELAUNCH_MARKER = (() => {
  const host = hostProcess();
  const value = host?.env?.TARVE_RELAUNCH;
  if (value === undefined) return undefined;
  delete host!.env!.TARVE_RELAUNCH;
  const [, nonce, marker] = /^([^:]+):(.+)$/s.exec(value) ?? [];
  if (marker === undefined || !existsSync(marker) || readFileSync(marker, "utf8") !== nonce) return undefined;
  rmSync(marker);
  return marker;
})();

/**
 * What starts the program again for `app.relaunch()`. Under `tarve run` and `tarve dev` the CLI
 * that started the app runs it again, as the app's temporary build and its place in the terminal
 * go with this process: the app marks the CLI's file as the relaunch begins (a stop the CLI hears
 * from then on ends it), then for the start. Elsewhere native starts this program with its
 * arguments, from the directory it was started in.
 */
function relaunchProgram(bridge: NativeBridge): Relauncher | undefined {
  const marker = RELAUNCH_MARKER;
  if (marker) return { begin: () => writeFileSync(marker, ""), start: () => writeFileSync(marker, "start") };
  if (!bridge.relaunch || LAUNCH_DIRECTORY === undefined) return undefined;
  return { start: () => bridge.relaunch!(LAUNCH_DIRECTORY) };
}

/** What a window opened with `openWindow` is to the first window: owned, modal, a popup. */
const childWindowRelations = new WeakMap<NativeBridge, Pick<WindowOptions, "owner" | "modal" | "popup">>();

/** A popup's anchor as native takes it; throws on anything else. */
function popupAnchor(popup: WindowPopup): WindowPopup {
  const anchor = popup?.anchor;
  if (anchor === "tray") return { anchor };
  // As native takes them: finite and under 1e7 either way.
  const finite = (value: unknown, least: number) => typeof value === "number" && Number.isFinite(value) && value >= least && Math.abs(value) < 1e7;
  if (typeof anchor !== "object" || anchor === null || !finite(anchor.x, -Infinity) || !finite(anchor.y, -Infinity)
    || (anchor.width !== undefined && !finite(anchor.width, 0)) || (anchor.height !== undefined && !finite(anchor.height, 0))) {
    throw new TypeError(`openWindow popup anchor must be "tray" or { x, y, width?, height?, physical? } with finite numbers under 1e7`);
  }
  return { anchor: { x: anchor.x, y: anchor.y, ...(anchor.width ? { width: anchor.width } : {}), ...(anchor.height ? { height: anchor.height } : {}), ...(anchor.physical ? { physical: true } : {}) } };
}
import { createPluginHost, type PluginHost } from "./plugins";
import { quitOnSignal } from "./app/shutdown";
import { createAppLifecycle, type AppLifecycle, type Relauncher } from "./app/quit";
import { createOpenRequests } from "./app/open-requests";
import { createShareReceiver } from "./app/share-received";
import { createDeviceRequests, type DeviceRequests } from "./app/device";
import { createSystemState } from "./app/system-state";
import { createFileRequests } from "./app/files";
import { createNotifications } from "./app/notifications";
import { createGlobalHotkeys } from "./app/global-hotkeys";
export type { GlobalHotkeyErrorCode, GlobalHotkeyOptions, GlobalHotkeyResult } from "./app/global-hotkeys";
import { createThumbnailButtons, jumpListCommand, jumpListResult, thumbnailButtonsSupported, type JumpList, type JumpListResult, type ThumbnailButton } from "./app/jump-list";
import { launchCommand } from "./associations";
export type { JumpList, JumpListCategory, JumpListItem, JumpListResult, JumpListTask, ThumbnailButton } from "./app/jump-list";
export type { OpenEvent, OpenFilesListener, OpenUrlListener } from "./app/open-requests";

/** Per app: settles once its window closed, native joined and its plugins' onClosed cleanup ran. */
const finishedApps = new WeakMap<AppHandle, Promise<void>>();
export function appFinished(app: AppHandle): Promise<void> {
  return finishedApps.get(app)!;
}

/** The command-line automation (`--tarve-script`, `--tarve-snapshot`) drives the first app only. */
let automationClaimed = false;

export type { TrayAvailability, TrayIconRect, TrayMenuItem, TrayOptions, TrayHandle, TrayPointerEvent } from "./app/tray";
export type { AppErrorSource, AppErrorEvent, ReportErrorOptions, AppOptions, SystemMediaSession, NotifyOptions, DiagnosticInput, AppJsStats, AppStats, OpenWindowOptions, AppHandle, NotifyResult, NotificationPlace, NotificationClick, TaskbarResult, MessageBoxOptions, MessageBoxResult, FocusOptions, ShowOptions, AnnounceOptions, PopupMenuOptions } from "./app/types";
export type { AppPerformance, SyncRequestStats } from "./app/performance";
export type { QuitReason, QuitRequest, RelaunchOptions, SessionEndEvent } from "./app/quit";
export type { TextFieldHandle, WindowFocusChange, WindowChange, AppBarChange, TaskbarState } from "./app/types";
import type { TextFieldHandle, WindowFocusChange, WindowChange, AppBarChange, TaskbarState } from "./app/types";
import { createPerformanceMonitor, type AppPerformance } from "./app/performance";
import type { AppErrorSource, AppErrorEvent, ReportErrorOptions, AppOptions, SystemMediaSession, DiagnosticInput, AppJsStats, AppStats, OpenWindowOptions, AppHandle, FocusOptions, ShowOptions, DragOutData, DragOutOptions, DragOutResult, AnnounceOptions, PopupMenuOptions, TaskbarResult } from "./app/types";
const TASKBAR_PROGRESS_STATES = ["normal", "indeterminate", "error", "paused"] as const;
const FOCUS_NAVIGATION = new Set<string>(["up", "down", "left", "right", "next", "previous", "activate", "cancel"] satisfies FocusNavigation[]);
/** Where the taskbar button methods do something: Windows and Linux (crate::taskbar). */
const taskbarSupported = (): boolean => process.platform === "win32" || process.platform === "linux";
import { nativeDragData, imageOnly } from "./app/drag-data";
const DEV_OVERLAY_SOURCES = new Set<AppErrorSource>(["render", "event-handler", "listener", "hotkey", "lifecycle", "process"]);
// <input type="file"> and <audio controls> reach the app that is rendering or
// handling an event through this slot, as DOM elements reach their document.
const ACTIVE_APP_KEY = Symbol.for("tarve.activeApp");
/** The largest text offset sent to native (`app.textField`): a value's end for any text there is. */
const MAX_OFFSET = 0x7fff_ffff;

/** A node whose `onEscape` means "Escape while I have focus" (a text field, a focus target), not an overlay's close. */
function focusEscape(tree: CompiledTree, id: string): boolean {
  const node = tree.nodes.get(id);
  return node !== undefined && (node.kind === "input" || node.kind === "textarea" || node.focusTarget === true);
}

/** The ids of the `scroll` nodes around node `id`, innermost first; undefined when `root` does not hold it. */
function scrollAreasAround(root: NativeNode, id: string): string[] | undefined {
  const above: NativeNode[] = [];
  const find = (node: NativeNode): boolean => {
    if (node.id === id) return true;
    above.push(node);
    for (const child of node.children) if (find(child)) return true;
    above.pop();
    return false;
  };
  if (!find(root)) return undefined;
  const areas: string[] = [];
  for (let index = above.length - 1; index >= 0; index--) if (above[index]!.kind === "scroll") areas.push(above[index]!.id);
  return areas;
}

function envFlag(name: string): boolean {
  return typeof process !== "undefined" && process.env?.[name] === "1";
}

function asError(value: unknown): Error {
  return value instanceof Error ? value : new Error(String(value));
}

export function createApp(view: () => VNode, options: AppOptions = {}): AppHandle {
  useAppIdentity(options.appIdentity?.id);
  // An HTTP header value: no line breaks or other control characters (tabs aside).
  if (options.userAgent !== undefined && (typeof options.userAgent !== "string" || /[\0-\x08\n-\x1f\x7f]/.test(options.userAgent))) {
    throw new TypeError("userAgent must be a string without control characters");
  }
  const automation = options.bridge || automationClaimed ? undefined : readAutomation();
  if (automation) {
    automationClaimed = true;
    options = { ...options, debug: true };
  }
  // A development tool (`@tarve/mcp`) drives this app: capture and diagnostic input need debug.
  const controlAddress = options.bridge || options.dev === false ? undefined : readControlAddress();
  if (controlAddress) options = { ...options, debug: true };
  const bridge = options.bridge ?? new BunFfiBridge();
  /** Event listeners of the windows opened with `openWindow`, by window id. */
  const windows = new Map<string, (event: NativeEvent) => void>();
  let windowCount = 0;
  /** A bridge for one more window of this app: its commands and events go through the app's bridge. */
  function windowBridge(id: string): NativeBridge {
    return {
      start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
        if (ended || closing) throw new Error("The app has closed");
        windows.set(id, onEvent);
        bridge.send({ type: "openWindow", window: id, document });
      },
      send(command: NativeCommand): void {
        bridge.send({ type: "toWindow", window: id, command });
      },
      join(): void {
        windows.delete(id);
      },
      ...(bridge.requestSync ? {
        requestSync(command: NativeCommand & { requestId: string }, timeoutMs: number): NativeEvent | undefined {
          return bridge.requestSync!({ type: "toWindow", window: id, command, requestId: command.requestId }, timeoutMs);
        },
      } : {}),
    };
  }
  /** A window opened with openWindow: its opener shows the toasts and takes uncaught errors. */
  const openedWindow = !!(options.bridge && childWindowBridges.has(options.bridge));
  /** Closing this window leaves the app running (`keepRunning`, the first window). */
  const keepsRunning = options.keepRunning === true && !openedWindow;
  // The system's look is asked for through this app's bridge, when something first reads it.
  if (!openedWindow) setSystemAppearanceSource(bridge.systemAppearance ? () => bridge.systemAppearance!() : undefined);
  /** `appearanceEpoch()` when the committed view compiled: a later one renders it again. */
  let compiledAppearance = 0;
  let renderScope: object = {};
  /** The store() data this window's renders read: only changes to it render the window again. */
  const storeReads: StoreReads = new WeakMap();
  let currentView = view;
  const devMode = options.dev === undefined ? envFlag("TARVE_DEV") : options.dev !== false;
  const wantsInspector = !(options.bridge && childWindowBridges.has(options.bridge)) && options.dev !== false
    && (typeof options.dev === "object" && options.dev.inspector !== undefined ? options.dev.inspector : envFlag("TARVE_INSPECTOR"));
  let inspector: Inspector | undefined;
  let devError: AppErrorEvent | undefined;
  let devOverlayBroken = false;
  let overlayCompiled = false;
  const overlayScope = {};
  let appWindow: CompiledTree["document"]["window"] | undefined;
  // Read once: the window is created from the first document only.
  let identityDocument: Pick<CompiledTree["document"], "windowIcon" | "appIdentity" | "launch" | "userAgent"> | undefined;
  /** The app's own icon: `createApp({ icon })`, else package.json `tarve.icon`. */
  const appIcon = (): string | undefined => options.icon ?? runtimeAppMetadata().icon;
  function appIdentityDocument(): Pick<CompiledTree["document"], "windowIcon" | "appIdentity" | "launch" | "userAgent"> {
    if (identityDocument) return identityDocument;
    const metadata = runtimeAppMetadata();
    const icon = appIcon();
    // package.json `tarve.appId` names the app to Windows without code; an explicit appIdentity wins.
    const identity = options.appIdentity ?? (metadata.appId ? { id: metadata.appId, name: metadata.name ?? metadata.appId, ...(icon ? { icon } : {}) } : undefined);
    const shellIcon = identity?.icon ? iconFileForShell(identity.icon) : undefined;
    const userAgent = options.userAgent ?? userAgentProduct(metadata.name ?? identity?.name, metadata.version);
    identityDocument = {
      ...(icon ? { windowIcon: new NativeBytes(iconBytes(icon), undefined, true) } : {}),
      ...(identity ? { appIdentity: { id: identity.id, name: identity.name, ...(shellIcon ? { icon: shellIcon } : {}) } } : {}),
      // Without an identity, Windows names the app by its script (`process.argv[1]`), not by bun.exe.
      ...(!identity && typeof process !== "undefined" && process.platform === "win32" ? { launch: launchCommand() } : {}),
      ...(userAgent ? { userAgent } : {}),
    };
    return identityDocument;
  }

  function compileView(): CompiledTree {
    const scope = renderScope;
    // A hidden (headless) window never reaches the screen: the CPU renderer draws and
    // captures the same pixels without loading a GPU driver (~85 MB, ~70 ms on Windows).
    const renderer = options.renderer ?? (options.headless || options.lowPower ? "cpu" : "auto");
    const shown = devError;
    const shownWindow = appWindow;
    overlayCompiled = false;
    if (shown && shownWindow && !devOverlayBroken) {
      try {
        // Separate scope: rendering the overlay must not advance the app's render
        // epochs, or epoch-swept state (AnimatePresence) is lost on dismiss.
        const overlay = withRenderScope(overlayScope, () => compileTree(
          DevErrorOverlay({ event: shown, onDismiss: dismissDevError, decorations: shownWindow.decorations }), options.debug, renderer, undefined, overlayScope, !options.headless,
        ));
        overlayCompiled = true;
        overlay.document.window = shownWindow;
        if (options.closeBehavior === "hide") overlay.document.root.closeIntercept = true;
        return overlay;
      } catch (overlayError) {
        devOverlayBroken = true;
        try { console.error("[tarve] dev error overlay failed", asError(overlayError)); } catch {}
      }
    }
    (globalThis as Record<symbol, unknown>)[ACTIVE_APP_KEY] = app;
    const drawnMenu = menus.drawn();
    const size = viewport ?? initialViewport() ?? { width: appWindow?.width ?? 1120, height: appWindow?.height ?? 760 };
    const compile = () => compileTree(
      (openedWindow ? (view: VNode) => view : withToasts)(drawnMenu ? withMenuBar(currentView(), jsx(AppMenuBar, { id: APP_MENU_BAR_ID, items: drawnMenu, onSelect: (id: string) => onNativeEvent({ type: "menu", id }) })) : currentView()), options.debug, renderer, options.componentAdapters, scope, !options.headless, viewport,
    );
    const appearance = appearanceEpoch();
    const tracked = trackViewport(size, () => trackStoreReads(storeReads, () => withRenderScope(scope, () => inspector ? inspector.compile(compile) : compile())));
    const tree = tracked.value;
    compiledAppearance = appearance;
    // It asked the system for its look for the first time, and that changed what the theme resolves to.
    if (appearanceEpoch() !== appearance) queueMicrotask(update);
    inspector?.decorate(tree, size);
    // `viewport()` read the size: the root reports it, and any change re-renders.
    if (tracked.readSize) { tree.usesViewport = true; tree.readsViewportSize = true; tree.document.root.reportSize = true; }
    if (tracked.readEnvironment) tree.environment = environmentKey();
    if (tracked.readSafeArea) tree.safeArea = safeAreaKey();
    appWindow = tree.document.window;
    if (options.closeBehavior === "hide") tree.document.root.closeIntercept = true;
    // Android Back closes the app unless JS intercepts it: it does while an overlay can close or onBack listens.
    if (ANDROID_BACK && !tree.document.root.closeIntercept && (backHandlers.length || topEscape(tree))) tree.document.root.closeIntercept = true;
    Object.assign(tree.document, appIdentityDocument());
    if (options.msaa !== undefined) tree.document.msaa = options.msaa;
    else if (options.lowPower) tree.document.msaa = 0;
    if (options.textRendering) tree.document.textRendering = options.textRendering;
    if (options.keyboardEvents) tree.document.keyboardEvents = true;
    if (options.pointerEvents) tree.document.pointerEvents = true;
    if (options.memoryTrimDelay !== undefined) tree.document.memoryTrimDelay = options.memoryTrimDelay === false ? -1 : options.memoryTrimDelay;
    if (options.lowPower) tree.document.lowPower = true;
    if (keepsRunning) tree.document.keepRunning = true;
    return tree;
  }

  /** Android: the system Back arrives as a close request (native/src/runtime/android_input.rs). */
  // No `process` in a browser (the WebAssembly playground).
  const ANDROID_BACK = (globalThis as { process?: NodeJS.Process }).process?.platform === "android";
  /** `app.onBack` listeners; the highest priority, then the latest, runs first. */
  const backHandlers: { handler: () => boolean | void; priority: number; order: number; escape: boolean }[] = [];
  let backOrder = 0;
  /** The topmost open overlay's close (Modal, Sheet, Popover, CommandPalette set onEscape). */
  function topEscape(tree: CompiledTree): [string, () => void] | undefined {
    let item: [string, () => void] | undefined;
    tree.handlers.forEach((handlers, id) => {
      if (handlers.onEscape && !focusEscape(tree, id)) item = [id, handlers.onEscape];
    });
    return item;
  }
  /** Runs onBack listeners until one returns true. */
  function runBackHandlers(fromEscape = false): boolean {
    const ordered = backHandlers.filter(entry => !fromEscape || entry.escape).sort((a, b) => b.priority - a.priority || b.order - a.order);
    for (const entry of ordered) {
      let taken: boolean;
      try { taken = entry.handler() === true; } catch (error) { reportError(error, { source: "event-handler", event: "back" }); taken = true; }
      if (taken) { handlerRan(); return true; }
    }
    return false;
  }

  function dismissDevError(): void {
    devError = undefined;
    update();
  }
  let committed: CompiledTree | undefined;
  let observed: ShadowTree | undefined;
  const jsStats = { render: new PhaseSamples(), diff: new PhaseSamples(), shadow: new PhaseSamples(), send: new PhaseSamples(), update: new PhaseSamples() };
  const jsSummary = (): AppJsStats => ({
    render: jsStats.render.summary(), diff: jsStats.diff.summary(), shadow: jsStats.shadow.summary(),
    send: jsStats.send.summary(), update: jsStats.update.summary(),
    heapUsedMb: Math.round(process.memoryUsage().heapUsed / 104857.6) / 10,
  });
  async function nativeStats(reset: boolean): Promise<NativeStats> {
    const event = await requests.request({ type: "stats", requestId: crypto.randomUUID(), reset });
    if (event.type !== "stats") {
      throw reportError(new Error("Unexpected native stats response"), { source: "request", event: "stats" });
    }
    return event.stats;
  }
  /** `app.performance()`: counts native events only once read, so it costs nothing before. */
  const perf = createPerformanceMonitor({
    jsStats: jsSummary, nativeStats: () => nativeStats(false),
    report: error => reportError(error, { source: "listener", event: "performance" }),
  });
  /** The window's content size, from the root's size reports; breakpoint styles read it. */
  let viewport: { width: number; height: number } | undefined;
  let queued = false;
  /** The view is compiling for a render. */
  let compiling = false;
  /** Commands `sendAfterRender` holds, in the order made, for the render or signal flush pending when they were made. */
  let waiting: NativeCommand[] | undefined;
  /** Update commands sent by renders and signal flushes: an update answers a held input. */
  let updatesSent = 0;
  /** Promises returned by the handlers of the held event being dispatched (`answerHeldInput`). */
  let heldPromises: PromiseLike<unknown>[] | undefined;
  /** The held input still to answer: the updates sent before it, its handlers' promises still
   * running, until when they are waited for, and when JS gives up on it (native's hold has run
   * out by then). */
  let heldAnswer: { sent: number; running: number; expires: number; waitsUntil: number } | undefined;
  let ended = false;
  let closing = false;
  /** `close` commands sent: under `keepRunning` the app is not closing after one. */
  let closesSent = 0;
  function noteCloseSent(): void {
    closesSent++;
    if (!keepsRunning) closing = true;
  }
  let started = false;
  let readySettled = false;
  let closedSettled = false;
  let terminalError: Error | undefined;
  const listeners = new Set<(event: NativeEvent) => void>();
  /** Each shortcut's handlers, with their `WHILE_MODAL` and `MENU_KEY` flags. */
  const hotkeys = new Map<string, Map<HotkeyHandler, number>>();
  let resolveReady!: () => void;
  let rejectReady!: (error: Error) => void;
  let resolveClosed!: () => void;
  let resolveAppClosed!: () => void;
  const ready = new Promise<void>((resolve, reject) => { resolveReady = resolve; rejectReady = reject; });
  /** The window closed: the app's own teardown and its plugins' cleanup follow it. */
  const closed = new Promise<void>((resolve) => { resolveClosed = resolve; });
  /** `app.closed`: with `closed`, or once a relaunch started the program again (an app that exits on it then leaves the new one running). */
  const appClosed = new Promise<void>((resolve) => { resolveAppClosed = resolve; });
  let resolveJoined!: () => void;
  const joined = new Promise<void>((resolve) => { resolveJoined = resolve; });
  const opens = createOpenRequests({ protocols: options.protocols, fileTypes: options.fileTypes, report: error => reportError(error, { source: "listener", event: "open" }) });
  void closed.then(() => opens.dispose({ appClosed: !childWindowBridges.has(bridge) }));
  const shares = createShareReceiver(error => reportError(error, { source: "listener", event: "shareReceived" }));
  void closed.then(() => shares.dispose());
  // Share, location and biometrics: created with the bridge's requests (below).
  let device!: DeviceRequests;
  void closed.then(() => { device?.dispose(); notifications.dispose(); perf.dispose(); });
  // toast(): every app re-renders its Toaster when the queue changes.
  if (!openedWindow) void closed.then(onToastsChange(() => { if (started && !ended) update(); }));
  // store(): a change renders again the windows whose renders read the changed data (update()
  // batches the renders). Reads add up across renders: a memoized subtree that is reused
  // without running keeps depending on what it read when it last ran.
  void closed.then(onStoreChange(() => { if (started && !ended) update(); }, storeReads, devMode));
  // With onError, uncaught errors are the app's (Node and Bun would otherwise exit, closing the
  // window); a window opened with openWindow leaves them to its opener.
  if (options.onError && !openedWindow) {
    const events = (globalThis as { process?: { on?(event: string, listener: (...args: any[]) => void): unknown; off?(event: string, listener: (...args: any[]) => void): unknown } }).process;
    if (typeof events?.on === "function" && typeof events.off === "function") {
      const onRejection = (reason: unknown) => { reportError(reason, { source: "process", event: "unhandledRejection" }); };
      const onException = (error: unknown) => { reportError(error, { source: "process", event: "uncaughtException" }); };
      events.on("unhandledRejection", onRejection);
      events.on("uncaughtException", onException);
      void closed.then(() => { events.off!("unhandledRejection", onRejection); events.off!("uncaughtException", onException); });
    }
  }
  /** Plugin setups and commands; a window opened with `openWindow` reuses its opener's. */
  let pluginHost: PluginHost | undefined = options.bridge ? childPluginHosts.get(options.bridge) : undefined;
  const lifecycle: AppLifecycle = (options.bridge && childLifecycles.get(options.bridge)) || createAppLifecycle({
    send: command => sendInternal(command, { source: "bridge", event: command.type }),
    quit: () => {
      if (!ended && !closing && sendInternal({ type: "quit" }, { source: "bridge", event: "quit" })) closing = true;
    },
    closing: () => ended || closing,
    update: () => update(),
    report: (error, source, event) => { reportError(error, { source, event }); },
    finished: () => appFinished(app),
    closed: () => appClosed,
    failed: () => terminalError !== undefined,
    relaunch: relaunchProgram(bridge),
    exit: code => { hostProcess()?.exit?.(code); },
    // No `process` in a browser (the WebAssembly playground).
    platform: hostProcess()?.platform ?? "browser",
  });

  function reportError(value: unknown, context: Omit<AppErrorEvent, "error">): Error {
    const error = asError(value);
    const event: AppErrorEvent = { error, ...context };
    if (options.onError) {
      try {
        options.onError(event);
      } catch (reportingError) {
        try {
          console.error("[tarve] onError callback failed", asError(reportingError));
          console.error(`[tarve] ${context.source}${context.event ? `:${context.event}` : ""}`, error);
        } catch {}
      }
    } else {
      try { console.error(`[tarve] ${context.source}${context.event ? `:${context.event}` : ""}`, error); } catch {}
    }
    if (devMode && context.source === "render" && overlayCompiled) {
      // The overlay itself failed to diff/commit; re-showing it would loop.
      devOverlayBroken = true;
    } else if (devMode && !devOverlayBroken && started && !ended && DEV_OVERLAY_SOURCES.has(context.source)) {
      devError = event;
      update();
    }
    return error;
  }

  function settleReadySuccess(): void {
    if (readySettled) return;
    readySettled = true;
    started = true;
    resolveReady();
    // Tells native this app answers every held input (`answerHeldInput`), so a slow render
    // still shows with its input; the windows it opens share the native host.
    if (!options.bridge) sendInternal(EMPTY_PATCH, { source: "bridge", event: "patch" });
    if (options.maxFps !== undefined) {
      sendInternal({ type: "frameRate", maxFps: options.maxFps }, { source: "bridge", event: "frameRate" });
    }
    if (options.frameOverlay ?? envFlag("TARVE_FRAME_OVERLAY")) {
      sendInternal({ type: "frameOverlay", enabled: true }, { source: "bridge", event: "frameOverlay" });
    }
  }

  function settleReadyFailure(error: Error): void {
    if (readySettled) return;
    readySettled = true;
    rejectReady(error);
  }

  function settleClosed(): void {
    if (closedSettled) return;
    closedSettled = true;
    resolveClosed();
    const relaunch = lifecycle.relaunchSettled();
    if (relaunch) void relaunch.then(resolveAppClosed);
    else resolveAppClosed();
  }

  function sendInternal(command: NativeCommand, context: Omit<AppErrorEvent, "error">): boolean {
    if (ended) return false;
    try {
      bridge.send(command);
      return true;
    } catch (error) {
      reportError(error, context);
      return false;
    }
  }

  function sendPublic(command: NativeCommand): void {
    try {
      bridge.send(command);
    } catch (error) {
      throw reportError(error, { source: "bridge", event: command.type });
    }
  }

  /** What native knows of a shortcut's hotkeys: none (undefined), else `WHILE_MODAL` when one runs while a modal is open and `MENU_KEY` when they all open the menu bar. */
  function nativeHotkey(shortcut: string): number | undefined {
    const handlers = hotkeys.get(shortcut);
    if (!handlers) return undefined;
    let whileModal = 0;
    let menuKey = MENU_KEY;
    for (const flags of handlers.values()) {
      whileModal |= flags & WHILE_MODAL;
      menuKey &= flags;
    }
    return whileModal | menuKey;
  }

  /** Sends the shortcut's hotkeys to native when they changed from `was`: a key with a hotkey runs nothing else (a scroll, a click, Escape's close of a modal). */
  function tellNativeHotkey(shortcut: string, was: number | undefined): void {
    const now = nativeHotkey(shortcut);
    if (ended || now === was) return;
    if (now === undefined) sendPublic({ type: "hotkey", shortcut, registered: false });
    else sendPublic({ type: "hotkey", shortcut, registered: true, ...(now & WHILE_MODAL ? { whileModal: true } : {}), ...(now & MENU_KEY ? { menuKey: true } : {}) });
  }

  /** Runs `handler` on `shortcut` (`WHILE_MODAL`, `MENU_KEY`: `flags`); returns the unregister. */
  function addHotkey(shortcut: string, handler: HotkeyHandler, flags: number): () => void {
    const canonical = normalizeHotkey(shortcut);
    const was = nativeHotkey(canonical);
    const handlers = hotkeys.get(canonical) ?? new Map<HotkeyHandler, number>();
    handlers.set(handler, flags);
    hotkeys.set(canonical, handlers);
    tellNativeHotkey(canonical, was);
    return () => {
      if (hotkeys.get(canonical) !== handlers || !handlers.has(handler)) return;
      const was = nativeHotkey(canonical);
      handlers.delete(handler);
      if (handlers.size === 0) hotkeys.delete(canonical);
      tellNativeHotkey(canonical, was);
    };
  }

  const requests = createNativeRequests({
    send: command => bridge.send(command),
    reportError,
    closedError: () => (ended ? terminalError ?? new Error("Native window is closed") : undefined),
  });
  const clipboard = createClipboard({
    request: command => requests.request(command),
    send: command => { if (!ended) sendPublic(command); },
    report: error => { reportError(error, { source: "listener", event: "clipboardChange" }); },
    unexpected: () => reportError(new Error("Unexpected native clipboard response"), { source: "request", event: "clipboard" }),
  });
  device = createDeviceRequests({
    request: (command, timeoutMs) => requests.request(command, timeoutMs),
    permissions: (action, names) => requests.permissions(action, names),
    send: command => { if (!ended) sendPublic(command); },
    report: (error, event) => reportError(error, { source: "listener", event }),
  });
  const system = createSystemState({
    request: (command, timeoutMs) => requests.request(command, timeoutMs),
    send: command => { if (!ended) sendPublic(command); },
    report: (error, event) => reportError(error, { source: "listener", event }),
  });
  void closed.then(() => system.dispose());
  const files = createFileRequests({ request: (command, timeoutMs) => requests.request(command, timeoutMs) });
  const notifications = createNotifications({ send: command => { if (!ended) sendPublic(command); }, permissions: (action, names) => requests.permissions(action, names) });
  const globalHotkeys = createGlobalHotkeys({
    // A register waits for the user on a Wayland desktop's dialog: no timeout. An unregister never
    // waits for one.
    request: command => requests.request(command, command.action === "register" ? null : undefined),
    run: (accelerator, handler) => {
      try {
        noteHandlerResult(handler() as unknown);
        return true;
      } catch (error) {
        reportError(error, { source: "hotkey", event: accelerator });
        return false;
      }
    },
  });
  const trays = createTrayController(appIcon, command => { if (!ended) sendPublic(command); }, command => requests.request(command));
  const thumbnails = createThumbnailButtons(command => { if (!ended) sendPublic(command); }, () => !options.bridge?.headless && thumbnailButtonsSupported());
  const menus = createMenuBarController({
    send: command => { if (!ended) sendPublic(command); },
    registerHotkey: (shortcut, handler, menuKey) => addHotkey(shortcut, handler, menuKey ? MENU_KEY : 0),
    editAction: action => app.editAction(action),
    update: () => { if (!ended) update(); },
    openMenu: index => {
      const state = menuBarState(APP_MENU_BAR_ID, renderScope);
      if (index === null) {
        // A menu that was open closes, under `renderAfterHandlers: false` too.
        if (state.open !== null || state.sub !== null) { state.open = null; state.sub = null; update(); }
        app.focus(`${APP_MENU_BAR_ID}-menu-0`);
        return;
      }
      state.open = index;
      state.sub = null;
      // Rendered first: the focus goes to an item of the menu this opens.
      update();
      const first = (menus.drawn()?.[index] as { items?: MenuBarItem[] } | undefined)?.items?.findIndex(item => item.type !== "separator" && !item.disabled) ?? -1;
      app.focus(first >= 0 ? `${APP_MENU_BAR_ID}-item-${index}-${first}` : `${APP_MENU_BAR_ID}-menu-${index}`);
    },
  });
  const syncLoadedMedia = createMediaSync((command, event, targetId) => sendInternal(command, { source: "bridge", event, targetId }));
  /** `TarveFrames` handles of the live `<surface>` elements, for `app.surface(id).present`. */
  const surfaceHandles = new Map<string, bigint>();
  const dispatchElementEvent = createElementDispatcher(invokeHandler, id => committed?.handlers.get(id), id => invalidateMemos(renderScope, id));

  function restoreCommitted(): void {
    if (ended || closing || !committed || !observed) return;
    let command: NativeCommand | undefined;
    try {
      command = reconciliationCommand(observed, committed);
    } catch (error) {
      reportError(error, { source: "render", event: "rollback" });
      return;
    }
    if (!command) return;
    let restoredObserved: ShadowTree;
    try {
      restoredObserved = nativeShadow(committed, observed);
    } catch (error) {
      reportError(error, { source: "render", event: "rollback-shadow" });
      return;
    }
    if (sendInternal(command, { source: "bridge", event: `rollback:${command.type}` })) {
      observed = restoredObserved;
    }
  }

  function update(): void {
    if (queued || ended || closing || !committed || !observed) return;
    queued = true;
    queueMicrotask(() => { if (queued) renderQueued(); });
  }

  const renderAfterHandlers = options.renderAfterHandlers !== false;
  /** Whether app code a native event ran (a handler, a hotkey) renders after it (`renderAfterHandlers`). */
  function handlerRenders(): boolean {
    return renderAfterHandlers || renderRequested(renderScope);
  }
  function handlerRan(): void {
    if (handlerRenders()) update();
  }

  /** The handlers holding the `ref` each node holds now, and the handle it was given (one per node while it keeps a ref). */
  const attachedRefs = new Map<string, Handlers>();
  const elementHandles = new Map<string, ElementHandle>();
  const lifecycleHost: LifecycleHost = {
    update: () => update(),
    report: (error, event) => { reportError(error, { source: "lifecycle", event }); },
  };
  const reportRefError = (error: unknown) => { reportError(error, { source: "lifecycle", event: "ref" }); };
  /** A ref callback threw: the boundary around the instance its node renders in catches it, else the app's `onError`. */
  function refFailed(error: unknown, owner: Owner | undefined): void {
    ownerFailed(owner, error, reportRefError);
  }
  /**
   * A render of the app's view is on screen (`refs` its nodes' refs): refs of nodes gone (or given
   * another ref: another object, or another function, as in React) are cleared, removed instances
   * clean up, the new refs are set, and new instances mount (lifecycle.ts). The dev error overlay
   * stands in for the view without removing it: its renders change nothing here.
   */
  function commitLifecycle(refs: Map<string, Handlers> | undefined): void {
    if (overlayCompiled) return;
    let attach: [string, Handlers][] | undefined;
    if (attachedRefs.size !== 0 || refs !== undefined) {
      for (const [id, held] of attachedRefs) {
        const next = refs?.get(id);
        if (next !== undefined && next.ref === held.ref) {
          attachedRefs.set(id, next);
          continue;
        }
        attachedRefs.delete(id);
        const handle = elementHandles.get(id)!;
        if (next === undefined) elementHandles.delete(id);
        try { detachRef(held.ref!, handle); } catch (error) { refFailed(error, held.refOwner); }
      }
      if (refs) for (const [id, next] of refs) if (!attachedRefs.has(id)) (attach ??= []).push([id, next]);
    }
    commitOwners(renderScope, lifecycleHost, attach && (() => {
      for (const [id, next] of attach!) {
        let handle = elementHandles.get(id);
        if (!handle) elementHandles.set(id, handle = elementHandle(id, elementHost));
        attachedRefs.set(id, next);
        try { attachRef(next.ref!, handle); } catch (error) { refFailed(error, next.refOwner); }
      }
    }));
  }
  /** The view of `scope` is gone (the app closed or remounted): every ref is cleared, every instance removed. */
  function endLifecycle(scope: object): void {
    for (const [id, held] of attachedRefs) {
      try { detachRef(held.ref!, elementHandles.get(id)!); } catch (error) { reportRefError(error); }
    }
    attachedRefs.clear();
    elementHandles.clear();
    try {
      disposeOwners(scope);
    } catch (error) {
      reportError(error, { source: "lifecycle", event: "dispose" });
    }
  }
  /** A render that did not reach the screen: the instances it made go. */
  function abandonLifecycle(): void {
    try {
      abandonOwners(renderScope);
    } catch (error) {
      reportError(error, { source: "lifecycle", event: "abandon" });
    }
  }
  /** Each scroll area around node `id`, innermost first, scrolls as far as it takes to show it. */
  function scrollIntoView(id: string, options: ScrollIntoViewOptions = {}): void {
    if (ended || closing) return;
    renderPending();
    const root = committed?.document.root;
    const areas = root && scrollAreasAround(root, id);
    if (!areas?.length) return;
    const boxes = app.layout([id, ...areas]);
    const box = boxes?.[id];
    if (!box) return;
    const block = options.block ?? "start", inline = options.inline ?? "nearest";
    // Layout boxes are where nodes sit unscrolled: on screen, each sits back by its scroll areas' offsets.
    let scrolledX = 0, scrolledY = 0;
    for (const area of areas) {
      scrolledX += boxes![area]?.scrollX ?? 0;
      scrolledY += boxes![area]?.scrollY ?? 0;
    }
    let x = box.x - scrolledX, y = box.y - scrolledY;
    for (const area of areas) {
      const view = boxes![area];
      if (!view) continue;
      const scrollX = view.scrollX ?? 0, scrollY = view.scrollY ?? 0;
      // An area's own offsets move what it holds, not the area.
      scrolledX -= scrollX;
      scrolledY -= scrollY;
      const viewX = view.x - scrolledX, viewY = view.y - scrolledY;
      const nextX = view.scrollMaxX ? Math.min(Math.max(scrollX + alignDelta(x, x + box.borderWidth, viewX, viewX + view.borderWidth, inline), 0), view.scrollMaxX) : scrollX;
      const nextY = view.scrollMaxY ? Math.min(Math.max(scrollY + alignDelta(y, y + box.borderHeight, viewY, viewY + view.borderHeight, block), 0), view.scrollMaxY) : scrollY;
      if (nextX === scrollX && nextY === scrollY) continue;
      app.scrollTo(area, { ...(nextX !== scrollX ? { x: nextX } : {}), ...(nextY !== scrollY ? { y: nextY } : {}), ...(options.smooth ? { smooth: true } : {}) });
      x -= nextX - scrollX;
      y -= nextY - scrollY;
    }
  }

  /** A node a signal sets, with a lookup cached until its compiled node map changes. */
  type BoundTarget = {
    id: string;
    binding: NodeBinding;
    nodes?: Map<string, NativeNode>;
    node?: NativeNode;
  };
  /** Signals the committed tree binds, with the node (or nodes) each one sets. `queued`: the
   * signal changed since the last flush (in `changedSignals` once). `listener`: what the signal
   * calls, bound to this entry. `synced`: the last `syncBindings` that found the signal bound;
   * `matched`: how many of `targets` its bindings repeated so far, or -1 once `targets` is
   * the new list it builds. */
  type BoundEntry = { targets: BoundTarget[]; queued: boolean; listener: () => void; synced: number; matched: number };
  const boundSignals = new Map<Signal<unknown>, BoundEntry>();
  let changedSignals: BoundEntry[] = [];
  const noTargets: BoundTarget[] = [];
  const scratchStyle = new Map<string, unknown>();
  let signalFlushQueued = false;
  let signalFlushEpoch = 0;
  let bindingSyncs = 0;
  /**
   * Points each signal at the nodes the tree binds it to, in the tree's order. A signal whose
   * bindings are the ones it had (a reused subtree's) keeps its targets.
   */
  function syncBindings(tree: CompiledTree): void {
    const sync = ++bindingSyncs;
    let added: [Signal<unknown>, BoundEntry][] | undefined;
    if (tree.bindings) {
      for (const [id, list] of tree.bindings) {
        for (const binding of list) {
          const signal = binding.signal;
          let entry = boundSignals.get(signal);
          if (!entry) {
            const created: BoundEntry = {
              targets: noTargets,
              queued: false,
              listener: () => {
                if (created.queued) return;
                created.queued = true;
                changedSignals[changedSignals.length] = created;
                if (signalFlushQueued) return;
                signalFlushQueued = true;
                queueMicrotask(flushSignals);
              },
              synced: 0,
              matched: 0,
            };
            entry = created;
            boundSignals.set(signal, entry);
            (added ??= []).push([signal, entry]);
          }
          if (entry.synced !== sync) {
            entry.synced = sync;
            entry.matched = 0;
          }
          const matched = entry.matched;
          if (matched < 0) {
            entry.targets.push({ id, binding });
            continue;
          }
          const kept = entry.targets[matched];
          if (kept !== undefined && kept.id === id && kept.binding === binding) {
            // A lookup an earlier flush cached holds that tree's node map: it must not outlive it.
            if (kept.nodes !== undefined) {
              kept.nodes = undefined;
              kept.node = undefined;
            }
            entry.matched = matched + 1;
            continue;
          }
          const targets = entry.targets.slice(0, matched);
          targets.push({ id, binding });
          entry.targets = targets;
          entry.matched = -1;
        }
      }
    }
    for (const [signal, entry] of boundSignals) {
      if (entry.synced !== sync) {
        signal.unsubscribe(entry.listener);
        boundSignals.delete(signal);
        // A change queued before this render may still be in `changedSignals`: it must not set
        // the nodes the signal no longer binds.
        entry.targets = noTargets;
      } else if (entry.matched >= 0 && entry.matched !== entry.targets.length) {
        entry.targets = entry.targets.slice(0, entry.matched);
      }
    }
    if (added) for (const [signal, entry] of added) signal.subscribe(entry.listener);
  }
  /**
   * Sends what changed signals show: only the bound fields of their nodes (`setNodes`), with
   * no render, compile or diff. The compiled nodes take the values too, so the next render
   * (which reads the signals again) finds nothing to send for them. The command keeps flat
   * lists the bridge packs (`NodeSetsCommand`): an animation of thousands of nodes keeps no
   * object per node between frames and makes almost none during one.
   */
  function flushSignals(): void {
    try {
      flushSignalValues();
    } finally {
      answerHeld();
      sendWaiting();
    }
  }

  function flushSignalValues(): void {
    signalFlushQueued = false;
    const changed = changedSignals;
    changedSignals = [];
    for (const entry of changed) entry.queued = false;
    if (ended || closing || !committed) return;
    const epoch = ++signalFlushEpoch;
    const command = new NodeSetsCommand();
    const setIds = command.ids, setKeys = command.keys, setValues = command.values;
    /** Nodes whose control a signal set: sent as a patch (`setNodes` carries style and text). */
    let patched: Set<NativeNode> | undefined;
    /** Inline texts laid out this flush: once each, however many of their signals changed. */
    let laidOut: Set<BoundInline> | undefined;
    const nodes = committed.nodes, edits = observed?.edits, bindings = committed.bindings;
    for (const entry of changed) {
      const targets = entry.targets;
      for (let index = 0; index < targets.length; index++) {
        const target = targets[index]!;
        const { id, binding } = target;
        if (target.nodes !== nodes) {
          target.nodes = nodes;
          target.node = nodes.get(id);
        }
        const node = target.node;
        if (!node) continue;
        const ownShadow = edits?.get(id);
        if (binding.control === "label") {
          if (!node.control) continue;
          const label = boundLabel(binding.label!);
          if (node.control.label === label && (!ownShadow?.control || ownShadow.control.label === label)) continue;
          node.control = { ...node.control, label };
          if (ownShadow?.control) ownShadow.control = { ...ownShadow.control, label };
          (patched ??= new Set()).add(node);
          continue;
        }
        if (binding.control) {
          if (!node.control) continue;
          const value = boundControlValue(binding.signal.value, node.control);
          if (node.control.value === value && (!ownShadow?.control || ownShadow.control.value === value)) continue;
          node.control = { ...node.control, value };
          if (ownShadow?.control) ownShadow.control = { ...ownShadow.control, value };
          (patched ??= new Set()).add(node);
          continue;
        }
        if (binding.inline) {
          // Its runs move with the signal's text, and `setNodes` carries no runs: a patch.
          if ((laidOut ??= new Set()).has(binding.inline)) continue;
          laidOut.add(binding.inline);
          const { text, runs } = layoutInline(binding.inline);
          for (const target of ownShadow ? [node, ownShadow] : [node]) {
            target.text = text;
            if (runs.length) target.runs = runs;
            else delete target.runs;
          }
          (patched ??= new Set()).add(node);
          continue;
        }
        let text: string | undefined;
        if (binding.text) {
          const textBatch = binding.textBatch ?? textBindingBatch(binding, bindings?.get(id));
          if (textBatch && textBatch.lastFlush === epoch) continue;
          text = boundText(binding.text);
          if (binding.layout) text = layoutPlain(text, binding.layout.whiteSpace, binding.layout.transform);
          if (textBatch) textBatch.lastFlush = epoch;
          node.text = text;
          if (ownShadow) ownShadow.text = text;
        }
        if (!binding.style) {
          if (text === undefined) continue;
          let collapsed: Record<string, unknown> | undefined;
          const display = binding.layout?.collapse ? (text === "" ? "none" : "flex") : undefined;
          if (display !== undefined && node.style.display !== display) {
            collapsed = { display };
            (node.style as Record<string, unknown>).display = display;
            if (ownShadow) (ownShadow.style as Record<string, unknown>).display = display;
          }
          command.add(id, collapsed, text);
          continue;
        }
        const value = binding.signal.value;
        const key = binding.style.key;
        // A colour or a number resolves to one value of its own key (`resolveBoundStyle`).
        if ((typeof value === "string" || typeof value === "number") && text === undefined && binding.style.rtl === undefined) {
          const resolved = typeof value === "string" ? resolveStyleString(key, value, binding.style.theme) : value;
          (node.style as Record<string, unknown>)[key] = resolved;
          if (ownShadow) (ownShadow.style as Record<string, unknown>)[key] = resolved;
          // `command.addValue`, in place (`NodeSetsCommand.ids`).
          const at = setIds.length;
          if (at === 0 || setIds[at - 1] !== id) command.records++;
          setIds[at] = id;
          setKeys[at] = key;
          setValues[at] = resolved;
          continue;
        }
        scratchStyle.clear();
        resolveBoundStyle(binding.style, value, scratchStyle, node.style as Record<string, unknown>);
        const style: Record<string, unknown> = {};
        for (const [name, resolved] of scratchStyle) {
          style[name] = resolved;
          (node.style as Record<string, unknown>)[name] = resolved;
          if (ownShadow) (ownShadow.style as Record<string, unknown>)[name] = resolved;
        }
        command.add(id, style, text);
      }
    }
    if (patched) {
      // A property patch carries each node once and without its children (a labelled pressable has some).
      sendInternal({ type: "patch", nodes: Array.from(patched, flatNode) }, { source: "bridge", event: "setNodes" });
      updatesSent++;
    }
    if (!command.length) return;
    sendInternal(command as unknown as NativeCommand, { source: "bridge", event: "setNodes" });
    updatesSent++;
    noteFlushedValues(command.length);
    noteUpdate();
  }


  /** Renders the queued update and sends its patch. */
  function renderQueued(): void {
    try {
      renderQueuedUpdate();
    } finally {
      answerHeld();
      sendWaiting();
    }
  }

  function renderQueuedUpdate(): void {
    queued = false;
    // The focus request of the handler behind this render, and then one a component made as it
    // rendered (a grid whose edited row went), which wins: applied only if the render commits, so
    // a render that throws does not leave them for a later, unrelated commit.
    const handlerFocus = takeFocusRequest(renderScope);
    if (ended || closing || !committed || !observed) return;
    const updateStarted = performance.now();

    let next: CompiledTree;
    try {
      compiling = true;
      try { next = jsStats.render.time(compileView); } finally { compiling = false; }
      if (committed.document.window.decorations !== next.document.window.decorations) {
        throw new Error("Adding or removing TitleBar after the native window has been created is not supported. Recreate the Window instead.");
      }
    } catch (error) {
      takeFocusRequest(renderScope);
      abandonLifecycle();
      reportError(error, { source: "render", event: "update" });
      restoreCommitted();
      return;
    }
    const requestedFocus = takeFocusRequest(renderScope) ?? handlerFocus;

    // Nodes whose text alone changed go first, set in place as signals set them
    // (reconciliationCommands): a frame native draws between the two never shows the rest without them.
    let commands: NativeCommand[];
    try {
      const current = observed;
      commands = jsStats.diff.time(() => {
        const { command, texts } = reconciliationCommands(current, next);
        return [texts as unknown as NativeCommand | undefined, command].filter((item): item is NativeCommand => item !== undefined);
      });
    } catch (error) {
      abandonLifecycle();
      reportError(error, { source: "render", event: "diff" });
      restoreCommitted();
      return;
    }

    let nextObserved: ShadowTree;
    try {
      const current = observed;
      nextObserved = jsStats.shadow.time(() => nativeShadow(next, current));
    } catch (error) {
      abandonLifecycle();
      reportError(error, { source: "render", event: "shadow" });
      restoreCommitted();
      return;
    }

    for (const command of commands) {
      if (!jsStats.send.time(() => sendInternal(command, { source: "bridge", event: command.type }))) {
        abandonLifecycle();
        restoreCommitted();
        return;
      }
    }
    if (commands.length) updatesSent++;
    for (const command of windowOptionCommands(committed.document.window, next.document.window)) {
      sendInternal(command, { source: "bridge", event: command.type });
    }
    const rendered = observed;
    committed = next;
    observed = nextObserved;
    if (canvasContexts.size) canvasesRendered(rendered, nextObserved, commands);
    syncBindings(next);
    syncMedia(requestedFocus);
    jsStats.update.push(performance.now() - updateStarted);
    // Before the instances mount: what their onMount sends comes after.
    sendWaiting();
    commitLifecycle(next.refs);
    noteUpdate();
  }

  /**
   * Sends a command that targets nodes after what the changes made so far send (`update()`, a
   * store write, signals): `state.editing = true; focus("new-field")` must find the field it adds.
   */
  function sendAfterRender(command: NativeCommand): void {
    // A store write queues its render only once the store notifies.
    if (storeChangesPending) flushStoreChanges();
    if (waiting === undefined && !queued && !signalFlushQueued) { sendPublic(command); return; }
    (waiting ??= []).push(command);
  }

  /** Sends the commands `sendAfterRender` holds once nothing sent before them is left to send. */
  function sendWaiting(): void {
    if (waiting === undefined || queued || signalFlushQueued) return;
    const commands = waiting;
    waiting = undefined;
    for (const command of commands) sendInternal(command, { source: "bridge", event: command.type });
  }

  /** Sends what the changes and calls made so far send now, for a read of native state that must find it. */
  function renderPending(): void {
    // Read while the view compiles, native's state is the one before this render: none runs inside it.
    if (compiling) return;
    if (storeChangesPending) flushStoreChanges();
    if (signalFlushQueued) flushSignals();
    if (queued) renderQueued();
    sendWaiting();
  }

  async function flushQueuedUpdate(): Promise<void> {
    while ((queued || signalFlushQueued) && !ended && !closing) {
      // `update()` batches rendering, and signals their `setNodes`, in a microtask. Request-style
      // APIs that inspect or advance native state must cross that boundary first so the
      // request is ordered after the declarative patch on the bridge.
      await Promise.resolve();
    }
  }

  function invokeHandler(event: string, targetId: string | undefined, handler: (...args: never[]) => void, ...args: never[]): boolean {
    try {
      noteHandlerResult(handler(...args) as unknown);
      return true;
    } catch (error) {
      reportError(error, { source: "event-handler", event, ...(targetId ? { targetId } : {}) });
      return false;
    }
  }

  /** A held input's handler that returned a promise is answered once it settles. */
  function noteHandlerResult(result: unknown): void {
    if (heldPromises && typeof (result as PromiseLike<unknown> | undefined)?.then === "function") heldPromises.push(result as PromiseLike<unknown>);
  }

  function finishClosed(): void {
    if (ended) return;
    // The app's other windows close with it.
    for (const onEvent of [...windows.values()]) onEvent({ type: "closed" });
    windows.clear();
    ended = true;
    closing = true;
    const closeError = terminalError ?? new Error("Native window closed");
    if (!started && !readySettled) {
      terminalError = closeError;
      reportError(closeError, { source: "native", event: "closed-before-ready" });
      settleReadyFailure(closeError);
    }
    requests.rejectAll(closeError);
    endLifecycle(renderScope);
    settleClosed();
    // Keep native teardown outside the event-dispatch stack. This also preserves deterministic
    // ordering if the close event was drained together with other queued native events.
    queueMicrotask(() => {
      try {
        bridge.join();
      } catch (error) {
        reportError(error, { source: "bridge", event: "join" });
      }
      resolveJoined();
    });
  }

  /** The window's full screen state, as its `fullscreen` events report it. */
  let fullscreen = false;
  const fullscreenListeners = new Set<(fullscreen: boolean) => void>();
  /** Whether the app is in front of the user: Android's activity at the start, then as its `lifecycle` events report it. */
  let lifecycleState: AppLifecycleState = "active";
  /** onLifecycleChange's listeners; `heard` once one got a state. */
  const lifecycleListeners = new Set<{ listener: (state: AppLifecycleState) => void; heard: boolean }>();
  const tellLifecycle = (entry: { listener: (state: AppLifecycleState) => void; heard: boolean }) => {
    entry.heard = true;
    try { entry.listener(lifecycleState); } catch (error) { reportError(error, { source: "listener", event: "lifecycle" }); }
  };
  /** Whether the window is the active one, as its `windowFocus` events report it. */
  let windowFocused = false;
  const focusListeners = new Set<(focused: boolean, change: WindowFocusChange) => void>();
  /** The native window handle the `ready` event carried. */
  let windowHandle: string | undefined;
  const screensListeners = new Set<(screens: ScreenInfo[]) => void>();
  /** `onWindowChange` listeners; native reports changes only while there are some (`windowEvents`). */
  const windowChangeListeners = new Set<(change: WindowChange) => void>();
  let windowEventsSent = false;
  function syncWindowEvents(): void {
    const wanted = windowChangeListeners.size > 0 && !ended;
    if (wanted === windowEventsSent) return;
    windowEventsSent = wanted;
    sendInternal({ type: "windowEvents", enabled: wanted }, { source: "bridge", event: "windowEvents" });
  }
  /** `onAppBarChange` listeners; native registers the window with the shell for them only while there are some (`appBarEvents`). */
  const appBarChangeListeners = new Set<(change: AppBarChange) => void>();
  let appBarEventsSent = false;
  function syncAppBarEvents(): void {
    const wanted = appBarChangeListeners.size > 0 && !ended;
    if (wanted === appBarEventsSent) return;
    appBarEventsSent = wanted;
    sendInternal({ type: "appBarEvents", enabled: wanted }, { source: "bridge", event: "appBarEvents" });
  }
  async function requestTaskbarState(set: { autoHide?: boolean; alwaysOnTop?: boolean }): Promise<TaskbarState> {
    // Native always answers: once the shell has, or each of its messages' 10 s bound passed.
    const event = await requests.request({ type: "taskbarState", requestId: crypto.randomUUID(), ...set }, null);
    if (event.type !== "taskbarState") throw reportError(new Error("Unexpected native response"), { source: "request", event: "taskbarState" });
    return { supported: event.supported, autoHide: event.autoHide, alwaysOnTop: event.alwaysOnTop, ...(event.error ? { error: event.error } : {}) };
  }
  /** The content zoom, as `zoom` events report it. */
  let zoomFactor = 1;
  const zoomListeners = new Set<(zoom: number) => void>();

  /** `requestAnimationFrame` callbacks for the next `frame` event, by handle. */
  let frameCallbacks = new Map<number, (time: number) => void>();
  /** The callbacks of the frame running now: a cancel during it still stops the later ones. */
  let runningFrameCallbacks: Map<number, (time: number) => void> | undefined;
  let lastFrameHandle = 0;
  /** What native was last told (`frameCallbacks`): it emits `frame` every frame while true. */
  let frameCallbacksSent = false;

  function syncFrameCallbacks(): void {
    const wanted = frameCallbacks.size > 0 && !ended;
    if (wanted === frameCallbacksSent) return;
    frameCallbacksSent = wanted;
    sendInternal({ type: "frameCallbacks", enabled: wanted }, { source: "bridge", event: "frameCallbacks" });
  }

  function runFrameCallbacks(time = performance.now()): void {
    if (!frameCallbacks.size) return;
    const due = frameCallbacks;
    frameCallbacks = new Map();
    runningFrameCallbacks = due;
    for (const [handle, callback] of due) {
      if (!due.delete(handle)) continue;
      try { callback(time); } catch (error) { reportError(error, { source: "listener", event: "frame" }); }
    }
    runningFrameCallbacks = undefined;
    if (changedCanvases.size) commitCanvases();
    syncFrameCallbacks();
  }

  /** `app.canvas(id)` contexts by canvas id, and those that drew since they were last sent. */
  const canvasContexts = new Map<string, CanvasRenderingContext2D>();
  const changedCanvases = new Set<string>();
  /** The frame asked for by drawing outside a frame: what was drawn goes after its callbacks. */
  let canvasFrame = 0;
  const canvasFrameDue = (): void => { canvasFrame = 0; };

  /** Sends each changed canvas's calls once the frame's callbacks ran: one command per canvas per frame. */
  function commitCanvases(): void {
    for (const id of changedCanvases) commitCanvas(id);
    changedCanvases.clear();
  }

  /** Sends the canvas `id`'s calls so far, if any. */
  function commitCanvas(id: string): void {
    changedCanvases.delete(id);
    const context = canvasContexts.get(id);
    if (observed?.nodes.get(id)?.kind !== "canvas") {
      canvasContexts.delete(id);
      return;
    }
    const canvas = context?.takeChange();
    if (canvas && !ended) sendPublic({ type: "canvas", id, canvas });
  }

  /** `getImageData`: the canvas's calls so far go first, then native answers with its pixels. */
  function readCanvas(id: string, x: number, y: number, width: number, height: number): Uint8Array {
    if (ended || closing || !bridge.requestSync) throw new Error("getImageData needs a running app whose bridge answers synchronously");
    renderPending();
    commitCanvas(id);
    const event = perf.sync(() => bridge.requestSync!({ type: "canvasRead", requestId: crypto.randomUUID(), id, x, y, width, height }, started ? 1000 : 5000));
    if (event?.type !== "canvasPixels") throw new Error(`getImageData: canvas "${id}" did not answer`);
    if (event.error !== undefined || event.rgba === undefined) throw new Error(`getImageData: ${event.error ?? "no pixels"}`);
    return eventBytes(event.rgba);
  }
  const canvasHost = { commit: commitCanvas, read: readCanvas };

  function canvasChanged(id: string): void {
    changedCanvases.add(id);
    // Drawn in a frame callback: sent once the frame's callbacks ran; else after the next frame's.
    if (!runningFrameCallbacks && !canvasFrame && !ended) canvasFrame = app.requestAnimationFrame(canvasFrameDue);
  }

  /**
   * A render sent native a `<canvas>`'s own list (an `onDraw` drawing, or the whole tree): its
   * context's next drawing goes even if it is the one sent last. An unmounted canvas's context is
   * dropped: mounted again, the canvas gets a new one.
   */
  function canvasesRendered(previous: ShadowTree, next: ShadowTree, commands: readonly NativeCommand[]): void {
    const whole = commands.some(command => command.type === "update");
    for (const [id, context] of canvasContexts) {
      const old = previous.nodes.get(id), node = next.nodes.get(id);
      if (node?.kind !== "canvas") {
        canvasContexts.delete(id);
        continue;
      }
      if (whole || (old?.canvas !== node.canvas && !sameCanvas(old?.canvas, node.canvas))) context.forgetTaken();
      // A new width or height: the context the app holds draws at the new size, from empty.
      const size = canvasListSize(node.canvas);
      if (size && (size.width !== context.width || size.height !== context.height)) context.resize(size.width, size.height);
    }
  }

  function dispatchNativeEvent(event: NativeEvent): void {
    (globalThis as Record<symbol, unknown>)[ACTIVE_APP_KEY] = app;
    if (event.type === "frame") runFrameCallbacks(event.time);
    if (event.type === "ready") {
      if (event.handle) windowHandle = event.handle;
      settleReadySuccess();
    }
    if (event.type === "windowFocus" && event.focused !== windowFocused) {
      windowFocused = event.focused;
      const change: WindowFocusChange = {};
      if (event.to !== undefined) change.to = event.to;
      if (event.pointerTarget !== undefined) change.pointerTarget = event.pointerTarget;
      for (const listener of [...focusListeners]) {
        try { listener(windowFocused, change); } catch (error) { reportError(error, { source: "listener", event: "windowFocus" }); }
      }
    }

    if (event.type === "error") {
      const error = new Error(event.message);
      if (event.fatal === true || (!started && !readySettled && event.fatal !== false)) {
        // A fatal error ends the window: `closed` follows, and `render()` throws it.
        terminalError ??= error;
        settleReadyFailure(error);
      }
      reportError(error, { source: "native", event: "error" });
    }

    if (event.type === "screensChange") {
      for (const listener of [...screensListeners]) {
        try { listener(event.screens); } catch (error) { reportError(error, { source: "listener", event: "screensChange" }); }
      }
    }
    if (event.type === "fullscreen" && event.fullscreen !== fullscreen) {
      fullscreen = event.fullscreen;
      for (const listener of [...fullscreenListeners]) listener(fullscreen);
    }
    if (event.type === "windowChange") {
      const change: WindowChange = event.x !== undefined && event.y !== undefined ? { change: event.change, x: event.x, y: event.y } : { change: event.change };
      for (const listener of [...windowChangeListeners]) {
        try { listener(change); } catch (error) { reportError(error, { source: "listener", event: "windowChange" }); }
      }
    }
    if (event.type === "appBarChange") {
      const change: AppBarChange = { change: event.change };
      for (const listener of [...appBarChangeListeners]) {
        try { listener(change); } catch (error) { reportError(error, { source: "listener", event: "appBarChange" }); }
      }
    }
    if (event.type === "zoom" && event.zoom !== zoomFactor) {
      zoomFactor = event.zoom;
      for (const listener of [...zoomListeners]) {
        try { listener(zoomFactor); } catch (error) { reportError(error, { source: "listener", event: "zoom" }); }
      }
    }
    if (event.type === "windowState" && rememberKey) {
      windowStateStore().set(rememberKey, { x: event.x, y: event.y, width: event.width, height: event.height, maximized: event.maximized, ...(event.physical ? { physical: true } : {}) });
    }
    if (!ended && event.type === "background") {
      collectInBackground(() => { sendInternal({ type: "releaseMemory" }, { source: "bridge", event: "releaseMemory" }); });
    }
    if (event.type === "pluginEvent") {
      pluginHost?.event(event.channel, Buffer.from(event.data, "base64"));
      return;
    }
    if (event.type === "closed") {
      if (rememberKey) windowStateStore().flush();
      finishClosed();
    }

    if (!ended && committed && observed && event.type === "escape") {
      // A focused field's (or focus target's) own onEscape takes it first; else the topmost overlay.
      const target = event.target ?? undefined;
      const own = target !== undefined && focusEscape(committed, target) ? committed.handlers.get(target)?.onEscape : undefined;
      const item = own ? [target!, own] as const : topEscape(committed);
      if (item) {
        if (invokeHandler("escape", item[0], item[1])) handlerRan();
      } else runBackHandlers(true);
    }

    // Android Back: the topmost overlay closes, else an onBack listener takes it, else the window's close request.
    let backTaken = false;
    if (!ended && committed && event.type === "closeRequest" && ANDROID_BACK) {
      const overlay = topEscape(committed);
      if (overlay) {
        backTaken = true;
        if (invokeHandler("back", overlay[0], overlay[1])) handlerRan();
      } else backTaken = runBackHandlers();
      if (backTaken) sendInternal({ type: "cancelCloseRequest" }, { source: "bridge", event: "cancelCloseRequest:back", targetId: committed.document.root.id });
    }
    if (!ended && committed && event.type === "closeRequest" && !backTaken) {
      const targetId = committed.document.root.id;
      const handler = committed.handlers.get(targetId)?.onCloseRequest;
      const closeWindow = (): void => {
        if (sendInternal({ type: "close" }, { source: "bridge", event: "closeRequest:close", targetId })) noteCloseSent();
      };
      if (!handler) {
        if (options.closeBehavior === "hide") {
          sendInternal({ type: "window", action: "hide" }, { source: "bridge", event: "closeRequest:hide", targetId });
          sendInternal({ type: "cancelCloseRequest" }, { source: "bridge", event: "cancelCloseRequest", targetId });
        } else closeWindow();
      } else {
        let defaultPrevented = false;
        const closeRequest = {
          get defaultPrevented(): boolean { return defaultPrevented; },
          preventDefault(): void { defaultPrevented = true; },
        };
        const closesBefore = closesSent;
        const succeeded = invokeHandler("closeRequest", targetId, handler as (...args: never[]) => void, closeRequest as never);
        // The handler closed the window itself (`app.close()`): no second decision.
        const decided = closing || closesSent !== closesBefore;
        if (!succeeded) {
          if (!decided) sendInternal({ type: "cancelCloseRequest" }, { source: "bridge", event: "cancelCloseRequest", targetId });
        } else if (!decided && defaultPrevented) {
          if (sendInternal({ type: "cancelCloseRequest" }, { source: "bridge", event: "cancelCloseRequest", targetId })) handlerRan();
        } else if (!decided) {
          closeWindow();
        }
      }
    }
    if (!ended && (event.type === "lastWindowClosed" || event.type === "sessionEnd" || event.type === "sessionEndExpired")) lifecycle.event(event);

    if (!ended && (event.type === "tray" || event.type === "trayMenu" || event.type === "trayAvailability" || event.type === "notificationClick")) {
      const run = (name: string, handler: (() => void) | undefined): boolean => {
        if (!handler) return false;
        try { handler(); return true; } catch (error) { reportError(error, { source: "event-handler", event: name }); return false; }
      };
      let ran: boolean;
      if (event.type !== "notificationClick") ran = trays.dispatch(event, run);
      else {
        ran = run("notificationClick", notifications.click(event.id));
        const click = { ...event.id !== undefined ? { id: event.id } : {}, ...event.args !== undefined ? { args: event.args } : {} };
        for (const listener of notifications.listeners()) {
          try { listener(click); ran = true; } catch (error) { reportError(error, { source: "listener", event: "notificationClick" }); }
        }
      }
      if (ran) handlerRan();
    }

    if (!ended && event.type === "menu") {
      const handler = menus.handler(event.id);
      if (handler && invokeHandler("menu", event.id, handler)) handlerRan();
    }

    if (!ended && event.type === "thumbnailButton") {
      const handler = thumbnails.handler(event.id);
      let ran = !!handler && invokeHandler("thumbnailButton", event.id, handler);
      for (const listener of thumbnails.listeners()) {
        try { listener(event.id); ran = true; } catch (error) { reportError(error, { source: "listener", event: "thumbnailButton" }); }
      }
      if (ran) handlerRan();
    }

    if (!ended && event.type === "systemMedia" && systemMediaAction) {
      try { systemMediaAction(event.action, event.time); } catch (error) { reportError(error, { source: "event-handler", event: `systemMedia:${event.action}` }); }
    }

    if (event.type === "surface") trackSurfaceHandles(surfaceHandles, event);

    if (!ended && event.type === "media") {
      const request = committed?.media?.get(event.id);
      const handler = applyMediaEvent(event, request, renderScope);
      if (handler) {
        try { handler(); } catch (error) { reportError(error, { source: "event-handler", event: `media:${event.event}`, targetId: event.id }); }
      }
      // The position alone (a bound `time` signal) updates its nodes without a render.
      if ((handler && handlerRenders()) || !quietMediaEvent(event.event, request, event.id, renderScope)) update();
    }

    if (!ended && event.type === "shortcut") {
      const handlers = hotkeys.get(event.shortcut) ?? (event.fallback === undefined ? undefined : hotkeys.get(event.fallback));
      if (handlers) {
        let succeeded = false;
        for (const [handler, flags] of [...handlers]) {
          if (event.modal && !(flags & WHILE_MODAL)) continue;
          if (event.rawKeys && flags & MENU_KEY) continue;
          try {
            noteHandlerResult(handler() as unknown);
            succeeded = true;
          } catch (error) {
            reportError(error, { source: "hotkey", event: event.shortcut });
          }
        }
        if (succeeded) handlerRan();
      }
    }

    if (!ended && event.type === "globalHotkeyPress" && globalHotkeys.press(event)) handlerRan();

    requests.settle(event);
    if (!ended && (event.type === "position" || event.type === "speech")) device[event.type](event);
    if (!ended) system.dispatch(event);
    if (!ended && event.type === "open") opens.deliver(event, event.initial);
    if (!ended && event.type === "clipboardChange") clipboard.changed(event);
    if (!ended && event.type === "shareReceived") shares.deliver(event);
    if (!ended && event.type === "lifecycle" && event.state !== lifecycleState) {
      lifecycleState = event.state;
      for (const entry of [...lifecycleListeners]) tellLifecycle(entry);
    }
    if (event.type === "safeArea" && setSafeArea(event) && !ended && committed?.safeArea !== undefined && committed.safeArea !== safeAreaKey()) update();

    if (event.type === "environment" || event.type === "systemAppearance") {
      const changed = event.type === "environment" ? setEnvironment(event) : setSystemAppearance(event);
      if (changed) emitSystemAppearance(error => reportError(error, { source: "listener", event: "systemAppearance" }));
      if (!ended && committed && ((committed.environment !== undefined && committed.environment !== environmentKey())
        || compiledAppearance !== appearanceEpoch())) update();
    }

    if (!ended && committed && event.type === "size" && event.id === committed.document.root.id) {
      const portrait = (size?: { width: number; height: number }) => !!size && size.height > size.width;
      const crossed = committed.usesViewport && (viewport?.width !== event.width || portrait(viewport) !== portrait(event))
        || !!committed.readsViewportSize && viewport?.height !== event.height;
      viewport = { width: event.width, height: event.height };
      if (crossed) update();
    }
    // `keyboard` and `pointer` events go to `onEvent` listeners only: they name the focused node, not a handler.
    if (!ended && committed && observed && event.type !== "keyboard" && event.type !== "pointer" && event.type !== "notificationClick" && event.type !== "popupMenu" && "id" in event) {
      const handlers = committed.handlers.get(event.id);
      if (handlers) invalidateMemos(renderScope, event.id);
      let optimisticEdit = false;
      if (event.type === "change") {
        const node = shadowNode(observed, event.id);
        if (node && (node.kind === "input" || node.kind === "textarea")) {
          editShadowNode(observed, event.id, { value: event.value });
          if (event.edits !== undefined) answerEdit(observed, event.id, event.edits);
          optimisticEdit = true;
        }
      }
      if (event.type === "valueChange") {
        const node = shadowNode(observed, event.id);
        if (node?.control) {
          editShadowNode(observed, event.id, { control: { ...node.control, value: event.value } });
          optimisticEdit = true;
        }
      }

      const { handled, succeeded, consumed } = dispatchElementEvent(event, handlers);
      // Native holds each wheel turn over an `onWheel` node until every one of its events is answered.
      if (event.type === "wheel") sendInternal({ type: "wheelResult", seq: event.seq, consumed: consumed === true }, { source: "bridge", event: "wheelResult", targetId: event.id });
      // A `seq` holds the built-in edit menu until the handler had its say.
      if (event.type === "context" && event.seq !== undefined) sendInternal({ type: "contextResult", seq: event.seq, prevented: consumed === true }, { source: "bridge", event: "contextResult", targetId: event.id });
      // An image without `onError` fails loudly; one that handles it (a fallback) does not.
      if (event.type === "imageError" && !handled) reportError(new Error(`Image '${event.src}': ${event.message}`), { source: "native", event: "imageError", targetId: event.id });

      if (!succeeded) {
        // Motion completion is a notification, not an optimistic native edit: what the
        // handler changed before it threw still renders.
        if (event.type === "motionComplete") update();
        else restoreCommitted();
      }
      // A producer's `frame` is its clock, as a frame callback is: it renders nothing by itself. An
      // edit renders under `renderAfterHandlers: false` too: a controlled field shows what its handler kept.
      else if ((handled && !(event.type === "surface" && event.event === "frame") && handlerRenders()) || optimisticEdit) update();
    }
  }

  let systemMediaAction: SystemMediaSession["onAction"];

  function syncMedia(requested?: string): void {
    if (!ended && committed) syncLoadedMedia(committed);
    syncAutoFocus(requested);
  }

  /** `autoFocus` controls already focused, kept while their node stays in the tree. */
  const autoFocused = new Set<string>();
  function syncAutoFocus(requested: string | undefined): void {
    if (ended || !committed) return;
    for (const id of autoFocused) if (!committed.nodes.has(id)) autoFocused.delete(id);
    let last: string | undefined;
    for (const id of committed.autoFocus ?? []) {
      if (autoFocused.has(id)) continue;
      autoFocused.add(id);
      last = id;
    }
    // Several appeared together: the last one in document order wins, as in a browser.
    // A component's focus request (made by the handler behind this commit or as it rendered) comes after them.
    if (requested !== undefined && committed.nodes.has(requested)) last = requested;
    if (last !== undefined) sendInternal({ type: "focus", id: last }, { source: "bridge", event: "autoFocus", targetId: last });
  }

  function onNativeEvent(event: NativeEvent): void {
    // Events of the app's other windows go to their own app handles.
    const target = (event as { window?: string }).window;
    if (target !== undefined) {
      const { window: _, ...own } = event as NativeEvent & { window: string };
      windows.get(target)?.(own as NativeEvent);
      return;
    }
    perf.count(event.type);
    const held = event.held === true;
    // A handler's `app.flush()` or `app.layout()` sends the update that answers its input.
    const sentBefore = updatesSent;
    if (held) heldPromises = [];
    try {
      dispatchNativeEvent(event);
    } catch (error) {
      reportError(error, { source: "native", event: `dispatch:${event.type}` });
      restoreCommitted();
    }
    if (listeners.size) for (const listener of [...listeners]) {
      try {
        listener(event);
      } catch (error) {
        reportError(error, { source: "listener", event: event.type, ...("id" in event && event.id !== null ? { targetId: event.id } : {}) });
      }
    }
    if (held) {
      const promises = heldPromises!;
      heldPromises = undefined;
      answerHeldInput(promises, event.heldAt, sentBefore);
    }
  }

  /**
   * Native holds its next frame after a click's release or a key (`held` on the input's last
   * event) until the app answers, so the input and what its handlers changed show together.
   * An update answers. When the handlers' renders and signal flushes, and the promises the
   * handlers returned, are done without one, an empty patch does, instead of the hold running
   * out. A promise is waited for only until `HELD_PROMISE_MS` after native took the input
   * (`heldAt`): a slow one (a save) lets the release draw, and its update comes as any other.
   * A newer held input replaces this one's answer, and one past native's hold is not sent:
   * it would end a later input's hold early.
   */
  function answerHeldInput(promises: PromiseLike<unknown>[], heldAt: number | undefined, sent: number): void {
    const now = performance.now();
    const age = heldAt === undefined ? 0 : Math.max(0, Date.now() - heldAt);
    const answer = {
      sent, running: promises.length, expires: now + HELD_ANSWER_MS,
      waitsUntil: now + Math.max(0, HELD_PROMISE_MS - age),
    };
    heldAnswer = answer;
    const settled = (): void => {
      answer.running--;
      answerHeld();
    };
    // A rejection still goes on unhandled, as without this, to the app's error reporting.
    for (const promise of promises) Promise.resolve(promise).then(settled, (error: unknown) => { settled(); throw error; });
    if (promises.length) {
      // The timer marks the wait over: timers can fire a fraction of a ms early.
      const timer = setTimeout(() => {
        answer.waitsUntil = -Infinity;
        if (heldAnswer === answer) answerHeld();
      }, answer.waitsUntil - now);
      (timer as { unref?: () => void }).unref?.();
    }
    queueMicrotask(answerHeld);
  }

  function answerHeld(): void {
    const answer = heldAnswer;
    if (!answer) return;
    const now = performance.now();
    if (ended || closing || updatesSent !== answer.sent || now > answer.expires) {
      heldAnswer = undefined;
      return;
    }
    // A render or signal flush still to run, or a handler still running within its time, may
    // yet update: each asks again when done.
    if (queued || signalFlushQueued || (answer.running > 0 && now < answer.waitsUntil)) return;
    heldAnswer = undefined;
    sendInternal(EMPTY_PATCH, { source: "bridge", event: "patch" });
  }

  /** `app.layoutAsync`; with `detail` (the inspector's), each box also carries what its overlays draw. */
  async function requestLayout(ids: string[], detail?: boolean): Promise<Record<string, LayoutBox> | undefined> {
    if (ended || closing) return undefined;
    renderPending();
    try {
      const event = await requests.request({ type: "layout", ids, requestId: crypto.randomUUID(), ...(detail ? { detail } : {}) });
      return event.type === "layout" ? event.boxes : undefined;
    } catch (error) {
      if (ended || closing) return undefined;
      throw error;
    }
  }

  const app: AppHandle = {
    ready,
    closed: appClosed,
    get error() {
      return terminalError;
    },
    reportError(error: unknown, options?: ReportErrorOptions): void {
      const source = options?.source === undefined ? "app" : options.source;
      if (source !== "app" && source !== "listener") throw new TypeError(`app.reportError: source must be "app" or "listener", not ${JSON.stringify(String(source))}`);
      reportError(error, { source, ...(options?.event === undefined ? {} : { event: options.event }) });
    },
    update,
    flush(): void {
      if (queued) renderQueued();
    },
    layout(ids: string[]): Record<string, LayoutBox> | undefined {
      if (ended || closing || !bridge.requestSync) return undefined;
      renderPending();
      try {
        // Startup can wait for the window and graphics device to come up.
        const event = perf.sync(() => bridge.requestSync!({ type: "layout", ids, requestId: crypto.randomUUID() }, started ? 1000 : 5000));
        return event?.type === "layout" ? event.boxes : undefined;
      } catch (error) {
        reportError(error, { source: "bridge", event: "layout" });
        return undefined;
      }
    },
    layoutAsync: requestLayout,
    textSelection(): { id: string; anchor: number; focus: number } | undefined {
      if (ended || closing || !bridge.requestSync) return undefined;
      renderPending();
      try {
        const event = perf.sync(() => bridge.requestSync!({ type: "selection", requestId: crypto.randomUUID() }, 1000));
        return event?.type === "selection" && event.target !== null ? { id: event.target, anchor: event.anchor, focus: event.focus } : undefined;
      } catch (error) {
        reportError(error, { source: "bridge", event: "selection" });
        return undefined;
      }
    },
    textField(id: string): TextFieldHandle {
      if (!id) throw new TypeError("textField requires a field id");
      const selection = (): TextSelectionRange | null => {
        if (ended || closing || !bridge.requestSync) return null;
        // A field an update just added or changed is native's only once that update is sent.
        renderPending();
        try {
          const event = perf.sync(() => bridge.requestSync!({ type: "selection", id, requestId: crypto.randomUUID() }, 1000));
          return event?.type === "selection" && event.start !== undefined && event.end !== undefined
            ? { start: event.start, end: event.end, direction: event.direction ?? "none" } : null;
        } catch (error) {
          reportError(error, { source: "bridge", event: "selection" });
          return null;
        }
      };
      // Offsets past the value clamp to its end natively; past MAX_OFFSET they are clamped here,
      // so a 32-bit native (WebAssembly) reads them too.
      const offset = (value: number, name: string): number => {
        if (!Number.isInteger(value) || value < 0) throw new RangeError(`${name} must be a nonnegative integer`);
        return Math.min(value, MAX_OFFSET);
      };
      const replace = (text: string, start: number | undefined, end: number | undefined, selectMode: SelectMode | undefined): void => {
        if (typeof text !== "string") throw new TypeError("setRangeText text must be a string");
        if ((start === undefined) !== (end === undefined)) throw new TypeError("setRangeText takes start and end together");
        const range = start === undefined ? undefined : { start: offset(start, "start"), end: offset(end!, "end") };
        if (range && range.start > range.end) throw new RangeError("setRangeText start must not be after end");
        if (!ended) sendAfterRender({ type: "replaceText", id, text, ...range, ...(selectMode && selectMode !== "preserve" ? { selectMode } : {}) });
      };
      return {
        id,
        get selectionStart() { return selection()?.start ?? null; },
        get selectionEnd() { return selection()?.end ?? null; },
        get selectionDirection() { return selection()?.direction ?? null; },
        selection,
        setSelectionRange(start: number, end: number, direction?: SelectionDirection): void {
          const range = { start: offset(start, "start"), end: offset(end, "end") };
          if (!ended) sendAfterRender({ type: "setSelection", id, ...range, ...(direction && direction !== "none" ? { direction } : {}) });
        },
        select(): void {
          if (!ended) sendAfterRender({ type: "setSelection", id, start: 0, end: MAX_OFFSET });
        },
        setRangeText: replace,
        insertText(text: string): void { replace(text, undefined, undefined, "end"); },
      };
    },
    openWindow(windowView: () => VNode, windowOptions: OpenWindowOptions = {}): AppHandle {
      if (ended || closing) throw new Error("The app has closed");
      const { id = `window-${++windowCount}`, rememberWindow, child, modal, popup, ...rest } = windowOptions;
      if (windows.has(id)) throw new Error(`Window '${id}' is already open`);
      const relation = {
        ...(child || modal ? { owner: "main" } : {}),
        ...(modal ? { modal: true } : {}),
        ...(popup ? { popup: popupAnchor(popup) } : {}),
      };
      const childBridge = windowBridge(id);
      childWindowBridges.add(childBridge);
      if (relation.owner || relation.popup) childWindowRelations.set(childBridge, relation);
      if (pluginHost) childPluginHosts.set(childBridge, pluginHost);
      childLifecycles.set(childBridge, lifecycle);
      return createApp(windowView, {
        debug: options.debug, renderer: options.renderer, componentAdapters: options.componentAdapters,
        onError: options.onError, maxFps: options.maxFps, msaa: options.msaa, textRendering: options.textRendering, lowPower: options.lowPower,
        renderAfterHandlers: options.renderAfterHandlers, ...rest,
        ...(rememberWindow ? { rememberWindow: rememberWindow === true ? id : rememberWindow } : {}),
        bridge: childBridge,
      });
    },
    close(): void {
      if (ended || closing) return;
      sendPublic({ type: "close" });
      noteCloseSent();
    },
    quit: () => lifecycle.quit("app"),
    onQuitRequest: handler => lifecycle.onQuitRequest(handler),
    onLastWindowClosed: listener => lifecycle.onLastWindowClosed(listener),
    onSessionEnd: handler => lifecycle.onSessionEnd(handler),
    relaunch: relaunchOptions => lifecycle.relaunch(relaunchOptions),
    focus(id: string, options?: FocusOptions): void {
      if (!ended) sendAfterRender(options?.preventScroll ? { type: "focus", id, preventScroll: true } : { type: "focus", id });
    },
    blur(id?: string): void {
      if (!ended) sendAfterRender(id === undefined ? { type: "blur" } : { type: "blur", id });
    },
    commitComposition(): void {
      if (!ended) sendAfterRender({ type: "endComposition", commit: true });
    },
    cancelComposition(): void {
      if (!ended) sendAfterRender({ type: "endComposition", commit: false });
    },
    navigateFocus(action: FocusNavigation): void {
      if (!FOCUS_NAVIGATION.has(action)) throw new TypeError(`navigateFocus: unknown action ${String(action)}`);
      if (!ended) sendAfterRender({ type: "navigateFocus", action });
    },
    announce(text: string, options?: AnnounceOptions): void {
      if (ended || text === "") return;
      sendAfterRender(options?.politeness === "assertive" ? { type: "announce", text, politeness: "assertive" } : { type: "announce", text });
    },
    capturePointer(id: string | null): void {
      if (!ended) sendAfterRender({ type: "capturePointer", id });
    },
    scrollToItem(id: string, index: number, offset = 0, options: { smooth?: boolean } = {}): void {
      if (!id) throw new TypeError("scrollToItem requires a list id");
      if (!Number.isInteger(index) || index < 0) throw new RangeError("scrollToItem index must be a nonnegative integer");
      if (!Number.isFinite(offset)) throw new RangeError("scrollToItem offset must be finite");
      if (!ended) sendAfterRender({ type: "scrollToItem", id, index, ...(offset !== 0 ? { offset } : {}), ...(options.smooth ? { smooth: true } : {}) });
    },
    scrollIntoView,
    scrollTo(id: string, position: { x?: number | "start" | "end"; y?: number | "start" | "end"; smooth?: boolean }): void {
      if (!id) throw new TypeError("scrollTo requires a scroll area id");
      // JSON has no Infinity: the bottom is the largest finite offset, which native clamps. Sideways,
      // offsets are CSS `scrollLeft` (from the start edge, negative leftwards right to left) and
      // `"end"` is the left end right to left: native knows the direction.
      const axis = (value: number | "start" | "end" | undefined, name: "x" | "y"): number | undefined => {
        if (value === undefined) return undefined;
        if (value === "start") return 0;
        if (value === "end" || value === Infinity) return Number.MAX_VALUE;
        if (typeof value !== "number" || Number.isNaN(value)) throw new RangeError(`scrollTo ${name} must be a number, "start" or "end"`);
        if (name === "y") return Math.max(0, value);
        return value === -Infinity ? -Number.MAX_VALUE : value;
      };
      const x = position.x === "end" || position.x === Infinity ? "end" : axis(position.x, "x");
      const y = axis(position.y, "y");
      if (!ended) sendAfterRender({ type: "scrollTo", id, ...(x !== undefined ? { x } : {}), ...(y !== undefined ? { y } : {}), ...(position.smooth ? { smooth: true } : {}) });
    },
    show(options?: ShowOptions): void {
      if (!ended) sendPublic({ type: "window", action: "show", ...(options?.activate === false ? { activate: false } : {}) });
    },
    hide(): void {
      if (!ended) sendPublic({ type: "window", action: "hide" });
    },
    minimize(): void {
      if (!ended) sendPublic({ type: "window", action: "minimize" });
    },
    activate(): void {
      if (!ended) sendPublic({ type: "window", action: "activate" });
    },
    setMaximized(maximized: boolean): void {
      if (!ended) sendPublic({ type: "window", action: maximized ? "maximize" : "unmaximize" });
    },
    setFullscreen(fullscreen: boolean): void {
      if (!ended) sendPublic({ type: "window", action: fullscreen ? "fullscreen" : "exitFullscreen" });
    },
    toggleFullscreen(): void {
      if (!ended) sendPublic({ type: "window", action: "toggleFullscreen" });
    },
    isFullscreen(): boolean {
      return fullscreen;
    },
    onFullscreenChange(listener: (fullscreen: boolean) => void): () => void {
      fullscreenListeners.add(listener);
      return () => { fullscreenListeners.delete(listener); };
    },
    isFocused(): boolean {
      return windowFocused;
    },
    onFocusChange(listener: (focused: boolean, change: WindowFocusChange) => void): () => void {
      focusListeners.add(listener);
      return () => { focusListeners.delete(listener); };
    },
    nativeHandle(): string | undefined {
      return windowHandle;
    },
    setBounds(bounds: { x?: number; y?: number; width?: number; height?: number; physical?: boolean }): void {
      const command: Extract<NativeCommand, { type: "windowBounds" }> = { type: "windowBounds" };
      for (const key of ["x", "y", "width", "height"] as const) {
        const value = bounds[key];
        if (value === undefined) continue;
        if (typeof value !== "number" || !Number.isFinite(value)) throw new RangeError(`setBounds ${key} must be a finite number`);
        if ((key === "width" || key === "height") && value <= 0) throw new RangeError(`setBounds ${key} must be positive`);
        command[key] = value;
      }
      if (bounds.physical) command.physical = true;
      if (!ended) sendPublic(command);
    },
    setOpacity(opacity: number): void {
      if (typeof opacity !== "number" || !Number.isFinite(opacity)) throw new RangeError("setOpacity takes a number from 0 to 1");
      if (!ended) sendPublic({ type: "windowOpacity", opacity: Math.min(1, Math.max(0, opacity)) });
    },
    onWindowChange(listener: (change: WindowChange) => void): () => void {
      windowChangeListeners.add(listener);
      syncWindowEvents();
      return () => {
        windowChangeListeners.delete(listener);
        syncWindowEvents();
      };
    },
    setIcon(icon: string): void {
      if (typeof icon !== "string" || !icon) throw new TypeError("setIcon takes an image path or data URL");
      const bytes = iconBytes(icon);
      if (!bytes.length) throw new TypeError(`setIcon: ${icon.startsWith("data:") ? "the data URL" : icon} is empty`);
      if (!ended) sendPublic({ type: "windowIcon", icon: new NativeBytes(bytes, undefined, true) });
    },
    setZoom(zoom: number): void {
      if (typeof zoom !== "number" || !(zoom >= 0.25 && zoom <= 5)) throw new RangeError("setZoom takes a number from 0.25 to 5");
      if (!ended) sendPublic({ type: "windowZoom", zoom });
    },
    zoom(): number {
      return zoomFactor;
    },
    onZoomChange(listener: (zoom: number) => void): () => void {
      zoomListeners.add(listener);
      return () => { zoomListeners.delete(listener); };
    },
    appBar(edge: AppBarEdge | null, appBarOptions: { size?: number; overlap?: number } = {}): void {
      if (edge !== null && !(["top", "bottom", "left", "right"] as unknown[]).includes(edge)) throw new RangeError(`appBar edge must be "top", "bottom", "left", "right" or null`);
      const { size, overlap } = appBarOptions;
      if (size !== undefined && !(typeof size === "number" && Number.isFinite(size) && size > 0)) throw new RangeError("appBar size must be a positive number");
      if (overlap !== undefined && !(typeof overlap === "number" && Number.isFinite(overlap) && overlap >= 0)) throw new RangeError("appBar overlap must be a number of 0 or more");
      if (!ended) sendPublic({ type: "appBar", edge, ...(size !== undefined ? { size } : {}), ...(overlap !== undefined ? { overlap } : {}) });
    },
    onAppBarChange(listener: (change: AppBarChange) => void): () => void {
      appBarChangeListeners.add(listener);
      syncAppBarEvents();
      return () => {
        appBarChangeListeners.delete(listener);
        syncAppBarEvents();
      };
    },
    taskbarState(): Promise<TaskbarState> {
      return requestTaskbarState({});
    },
    setTaskbarState(state: { autoHide?: boolean; alwaysOnTop?: boolean }): Promise<TaskbarState> {
      const { autoHide, alwaysOnTop } = state;
      if (autoHide !== undefined && typeof autoHide !== "boolean") throw new TypeError("setTaskbarState autoHide must be a boolean");
      if (alwaysOnTop !== undefined && typeof alwaysOnTop !== "boolean") throw new TypeError("setTaskbarState alwaysOnTop must be a boolean");
      return requestTaskbarState({ ...(autoHide !== undefined ? { autoHide } : {}), ...(alwaysOnTop !== undefined ? { alwaysOnTop } : {}) });
    },
    setTaskbarProgress(progress: number | null, progressOptions: { state?: TaskbarProgressState } = {}): TaskbarResult {
      const { state = "normal" } = progressOptions;
      if (!(TASKBAR_PROGRESS_STATES as readonly unknown[]).includes(state)) throw new RangeError(`setTaskbarProgress state must be one of ${TASKBAR_PROGRESS_STATES.join(", ")}`);
      if (progress !== null && !(typeof progress === "number" && Number.isFinite(progress))) throw new RangeError("setTaskbarProgress takes a number from 0 to 1 or null");
      if (!ended) sendPublic(progress === null ? { type: "taskbarProgress", state: "none" } : { type: "taskbarProgress", state, value: Math.min(1, Math.max(0, progress)) });
      return { supported: taskbarSupported() };
    },
    setBadge(count: number | null, badgeOptions: { description?: string } = {}): TaskbarResult {
      if (count !== null && !(Number.isInteger(count) && count >= 0 && count <= 0x7fff_ffff)) throw new RangeError("setBadge takes a whole number of 0 or more, or null");
      const { description } = badgeOptions;
      if (description !== undefined && typeof description !== "string") throw new TypeError("setBadge description must be a string");
      if (!ended) sendPublic({ type: "taskbarBadge", count: count || null, ...(description ? { description } : {}) });
      return { supported: taskbarSupported() };
    },
    requestAttention(kind: AttentionKind | null = "critical"): TaskbarResult {
      if (kind !== null && kind !== "informational" && kind !== "critical") throw new RangeError(`requestAttention takes "informational", "critical" or null`);
      if (!ended) sendPublic({ type: "requestAttention", kind });
      return { supported: taskbarSupported() };
    },
    async screens(): Promise<{ screens: ScreenInfo[]; cursor: { x: number; y: number } | null }> {
      const event = await requests.request({ type: "screens", requestId: crypto.randomUUID() });
      if (event.type !== "screens") throw reportError(new Error("Unexpected native response"), { source: "request", event: "screens" });
      return { screens: event.screens, cursor: event.cursor };
    },
    async screen(): Promise<ScreenInfo | undefined> {
      const event = await requests.request({ type: "screens", requestId: crypto.randomUUID() });
      if (event.type !== "screens") throw reportError(new Error("Unexpected native response"), { source: "request", event: "screens" });
      return typeof event.windowScreen === "number" ? event.screens[event.windowScreen] : undefined;
    },
    async startDrag(id: string, data: DragOutData, dragOptions: DragOutOptions = {}): Promise<DragOutResult> {
      if (typeof id !== "string" || !id) throw new TypeError("startDrag needs an element id");
      const native = nativeDragData(data);
      if (!native.text && !native.urls?.length && !native.paths?.length && !native.image) throw new TypeError("startDrag needs text, urls, paths or an image");
      const dragImage = dragOptions.dragImage === undefined ? undefined : imageOnly(dragOptions.dragImage, "dragImage");
      const effects = dragOptions.effects === undefined ? undefined : [...dragOptions.effects];
      if (effects?.some(effect => effect !== "copy" && effect !== "move" && effect !== "link")) throw new TypeError("startDrag effects are copy, move and link");
      // The drag lasts as long as the user holds the button: no timeout.
      const event = await requests.request({
        type: "startDrag", requestId: crypto.randomUUID(), id, data: native,
        ...(dragImage ? { dragImage } : {}), ...(effects ? { effects } : {}),
      }, null);
      if (event.type !== "dragOut") throw reportError(new Error("Unexpected native drag response"), { source: "request", event: "startDrag" });
      return { effect: event.effect, supported: event.supported, ...(event.error ? { error: event.error } : {}) };
    },
    onScreensChange(listener: (screens: ScreenInfo[]) => void): () => void {
      screensListeners.add(listener);
      system.followScreens(true);
      return () => {
        if (screensListeners.delete(listener) && !screensListeners.size) system.followScreens(false);
      };
    },
    startAtLogin: loginOptions => system.startAtLogin(loginOptions),
    setStartAtLogin: (enabled, loginOptions) => system.setStartAtLogin(enabled, loginOptions),
    keepAwake: awakeOptions => system.keepAwake(awakeOptions),
    powerState: () => system.power(),
    onPowerChange: listener => system.onPowerChange(listener),
    battery: () => system.battery(),
    onBatteryChange: listener => system.onBatteryChange(listener),
    network: () => system.network(),
    onNetworkChange: listener => system.onNetworkChange(listener),
    onMemoryPressure: listener => system.onMemoryPressure(listener),
    locale: () => system.locale(),
    onLocaleChange: listener => system.onLocaleChange(listener),
    tray(initial: TrayOptions): TrayHandle {
      return trays.tray(initial);
    },
    menuBar(items: readonly MenuBarItem[] | null, menuOptions?: MenuBarOptions): void {
      if (!ended) menus.set(items, menuOptions);
    },
    async popupMenu(items: readonly MenuBarItem[], popupOptions: PopupMenuOptions = {}): Promise<string | null> {
      const { x, y } = popupOptions;
      if ((x === undefined) !== (y === undefined)) throw new TypeError("popupMenu takes both x and y, or neither");
      if (x !== undefined && !(Number.isFinite(x) && Number.isFinite(y))) throw new RangeError("popupMenu x and y must be finite numbers");
      const handlers = new Map<string, () => void>();
      let generated = 0;
      const menu = toNativeMenu(prepareMenu(items, handlers, () => `menu-${++generated}`));
      // The menu stays open as long as the user leaves it: no timeout.
      const event = await requests.request({ type: "popupMenu", requestId: crypto.randomUUID(), menu, ...(x !== undefined ? { x, y } : {}) }, null);
      if (event.type !== "popupMenu") throw reportError(new Error("Unexpected native popup menu response"), { source: "request", event: "popupMenu" });
      if (event.error !== undefined) throw new Error(event.error);
      const handler = event.id === null ? undefined : handlers.get(event.id);
      if (handler && invokeHandler("popupMenu", event.id!, handler)) handlerRan();
      return event.id;
    },
    editAction(action: EditMenuAction): void {
      if (!isMenuRole(action) || (action as string) === "edit") throw new TypeError(`unknown edit action ${JSON.stringify(action)}`);
      if (!ended) sendPublic({ type: "editAction", action });
    },
    systemMedia(session: SystemMediaSession | null): void {
      if (session) {
        const { onAction, ...nativeSession } = session;
        systemMediaAction = onAction;
        if (!ended) sendPublic({ type: "systemMedia", session: nativeSession });
      } else {
        systemMediaAction = undefined;
        if (!ended) sendPublic({ type: "systemMedia", session: null });
      }
    },
    notify: options => notifications.notify(options),
    cancelNotification: id => notifications.cancel(id),
    onNotificationClick: listener => notifications.listen(listener),
    messageBox: boxOptions => requests.messageBox(boxOptions),
    async setJumpList(list: JumpList | null): Promise<JumpListResult> {
      const event = await requests.request(jumpListCommand(list, crypto.randomUUID()));
      if (event.type !== "jumpList") throw reportError(new Error("Unexpected native jump list response"), { source: "request", event: "jumpList" });
      if (event.error) throw reportError(new Error(event.error), { source: "request", event: "jumpList" });
      return jumpListResult(list, event);
    },
    setThumbnailButtons: (buttons: readonly ThumbnailButton[]): TaskbarResult => thumbnails.set(buttons),
    onThumbnailButton: (listener: (id: string) => void) => thumbnails.listen(listener),
    checkPermissions: names => requests.permissions("check", names),
    requestPermissions: names => requests.permissions("request", names),
    media(id: string): MediaController {
      return mediaController(id, command => { if (!ended) sendPublic(command); });
    },
    surface(id: string): SurfaceController {
      return surfaceController(id, command => { if (!ended) sendPublic(command); }, surfaceId => surfaceHandles.get(surfaceId));
    },
    canvas(id: string): CanvasController {
      const controller: CanvasController = {
        id,
        getContext(type, settings) {
          if (type !== "2d") throw new TypeError(`canvas getContext: only "2d" is supported, not ${JSON.stringify(type)}`);
          const node = observed?.nodes.get(id);
          const size = node?.kind === "canvas" ? canvasListSize(node.canvas) : undefined;
          if (!size) throw new Error(`app.canvas: no <canvas> with id "${id}" is mounted`);
          let context = canvasContexts.get(id);
          if (!context) {
            const created = new CanvasRenderingContext2D(size.width, size.height, settings);
            created.onChange = () => canvasChanged(id);
            created.attach(id, canvasHost);
            canvasContexts.set(id, created);
            context = created;
          } else if (context.width !== size.width || context.height !== size.height) {
            context.resize(size.width, size.height);
          }
          return context;
        },
        ...canvasFiles(() => controller.getContext("2d")),
      };
      return controller;
    },
    registerHotkey(shortcut: string, handler: HotkeyHandler, hotkeyOptions?: HotkeyOptions): () => void {
      return addHotkey(shortcut, handler, hotkeyOptions?.whileModal === true ? WHILE_MODAL : 0);
    },
    registerGlobalHotkey: (accelerator, handler, hotkeyOptions) => globalHotkeys.register(accelerator, handler, hotkeyOptions),
    unregisterGlobalHotkey: accelerator => globalHotkeys.unregister(accelerator),
    unregisterAllGlobalHotkeys: () => globalHotkeys.unregisterAll(),
    openFileDialog: async dialogOptions => (await requests.fileDialog("openFile", dialogOptions))[0],
    openFilesDialog: dialogOptions => requests.fileDialog("openFiles", dialogOptions),
    openFolderDialog: async dialogOptions => (await requests.fileDialog("openFolder", dialogOptions))[0],
    saveFileDialog: async dialogOptions => (await requests.fileDialog("saveFile", dialogOptions))[0],
    webSignIn: options => requests.webSignIn(options),
    onOpenUrl: listener => opens.onOpenUrl(listener),
    onOpenFiles: listener => opens.onOpenFiles(listener),
    share: shareOptions => device.share(shareOptions),
    getCurrentPosition: positionOptions => device.getCurrentPosition(positionOptions),
    watchPosition: (callback, positionOptions) => device.watchPosition(callback, positionOptions),
    authenticate: authOptions => device.authenticate(authOptions),
    recognizeSpeech: speechOptions => device.recognizeSpeech(speechOptions),
    keepAlive: keepAliveOptions => device.keepAlive(keepAliveOptions),
    onShareReceived: listener => shares.onShareReceived(listener),
    lifecycle: () => lifecycleState,
    onLifecycleChange(listener) {
      if (typeof listener !== "function") throw new TypeError("onLifecycleChange: listener must be a function");
      const entry = { listener, heard: false };
      lifecycleListeners.add(entry);
      queueMicrotask(() => { if (!entry.heard && lifecycleListeners.has(entry)) tellLifecycle(entry); });
      return () => { lifecycleListeners.delete(entry); };
    },
    vibrate: pattern => device.vibrate(pattern),
    hapticFeedback: feedback => device.hapticFeedback(feedback),
    lockOrientation: lock => device.lockOrientation(lock),
    unlockOrientation: () => device.unlockOrientation(),
    setSystemBars: barsOptions => device.setSystemBars(barsOptions),
    pickMedia: pickOptions => device.pickMedia(pickOptions),
    readContent: uri => device.readContent(uri),
    clipboard: clipboard.api,
    onBack(handler, backOptions = {}) {
      if (typeof handler !== "function") throw new TypeError("onBack needs a function");
      const priority = backOptions.priority ?? 0;
      if (!Number.isFinite(priority)) throw new TypeError("onBack priority must be a finite number");
      const entry = { handler, priority, order: backOrder++, escape: backOptions.escape === true };
      backHandlers.push(entry);
      if (backHandlers.length === 1) update();
      return () => {
        const index = backHandlers.indexOf(entry);
        if (index < 0) return;
        backHandlers.splice(index, 1);
        if (!backHandlers.length) update();
      };
    },
    get secureStore() { return device.secureStore; },
    showInFolder: path => files.showInFolder(path),
    moveToTrash: path => files.moveToTrash(path),
    fileIcon: iconOptions => files.fileIcon(iconOptions),
    standardDirectories: () => files.standardDirectories(),
    moveToBackground(): void {
      if (!ended) sendPublic({ type: "window", action: "minimize" });
    },
    invoke<R = unknown>(command: string, ...args: unknown[]): Promise<R> {
      if (!pluginHost) return Promise.reject(new Error(`Unknown plugin command: ${command} (the app has no plugins)`));
      return pluginHost.invoke(command, args) as Promise<R>;
    },
    onEvent(listener: (event: NativeEvent) => void): () => void {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    async inspect(): Promise<Snapshot> {
      if (queued || signalFlushQueued) await flushQueuedUpdate();
      const event = await requests.request({ type: "inspect", requestId: crypto.randomUUID() });
      if (event.type !== "inspect") {
        const error = reportError(new Error("Unexpected native response"), { source: "request", event: "inspect" });
        throw error;
      }
      return event.snapshot;
    },
    async stats(statsOptions: { reset?: boolean } = {}): Promise<AppStats> {
      if (queued || signalFlushQueued) await flushQueuedUpdate();
      const reset = statsOptions.reset === true;
      const native = await nativeStats(reset);
      const js = jsSummary();
      if (reset) for (const samples of Object.values(jsStats)) samples.reset();
      return { js, native };
    },
    async performance(): Promise<AppPerformance> {
      if (queued || signalFlushQueued) await flushQueuedUpdate();
      return perf.read();
    },
    onPerformance(listener: (reading: AppPerformance) => void, intervalMs?: number): () => void {
      return perf.listen(listener, intervalMs);
    },
    async capture(path: string): Promise<void> {
      if (!options.debug) throw new Error("Enable debug to capture the rendered scene");
      if (queued || signalFlushQueued) await flushQueuedUpdate();
      const event = await requests.request({ type: "capture", path, requestId: crypto.randomUUID() });
      if (event.type !== "captured") {
        const error = reportError(new Error("Unexpected native capture response"), { source: "request", event: "capture" });
        throw error;
      }
      if (event.error) {
        const error = reportError(new Error(event.error), { source: "request", event: "capture" });
        throw error;
      }
    },
    async advanceMotion(milliseconds: number): Promise<void> {
      if (!options.debug) throw new Error("Enable debug to advance native motion");
      if (!Number.isFinite(milliseconds) || milliseconds < 0 || milliseconds > 60_000) {
        throw new RangeError("advanceMotion milliseconds must be finite and between 0 and 60000");
      }
      if (queued || signalFlushQueued) await flushQueuedUpdate();
      const event = await requests.request({ type: "motionAdvance", milliseconds, requestId: crypto.randomUUID() });
      if (event.type !== "motionAdvanced") {
        const error = reportError(new Error("Unexpected native motion response"), { source: "request", event: "motionAdvance" });
        throw error;
      }
      if (event.error) {
        const error = reportError(new Error(event.error), { source: "request", event: "motionAdvance" });
        throw error;
      }
    },
    debug(command: DiagnosticInput): void {
      if (!options.debug) throw new Error("Enable debug to use diagnostic input/resize");
      // `focus(id)` then typed text must type into that node.
      if (waiting) renderPending();
      sendPublic(command);
    },
    remount(nextView: () => VNode): void {
      if (ended || closing) return;
      currentView = nextView;
      const previousScope = renderScope;
      renderScope = {};
      endLifecycle(previousScope);
      devError = undefined;
      devOverlayBroken = false;
      update();
    },
    setFrameOverlay(enabled: boolean): void {
      if (!ended) sendPublic({ type: "frameOverlay", enabled });
    },
    setMaxFps(fps: number | null): void {
      if (fps !== null && !(Number.isFinite(fps) && fps > 0)) throw new RangeError("setMaxFps expects a positive number or null");
      if (!ended) sendPublic({ type: "frameRate", maxFps: fps });
    },
    requestAnimationFrame(callback: (time: number) => void): number {
      if (typeof callback !== "function") throw new TypeError("requestAnimationFrame expects a function");
      const handle = ++lastFrameHandle;
      if (ended) return handle;
      frameCallbacks.set(handle, callback);
      if (!runningFrameCallbacks) syncFrameCallbacks();
      return handle;
    },
    cancelAnimationFrame(handle: number): void {
      runningFrameCallbacks?.delete(handle);
      if (frameCallbacks.delete(handle) && !runningFrameCallbacks) syncFrameCallbacks();
    },
  };

  const elementHost: ElementHost = {
    focus: (id, focusOptions) => app.focus(id, focusOptions),
    blur: id => app.blur(id),
    scrollIntoView: (id, scrollOptions) => app.scrollIntoView(id, scrollOptions),
    scrollTo: (id, position) => app.scrollTo(id, position),
    scrollToItem: (id, index, offset, scrollOptions) => app.scrollToItem(id, index, offset, scrollOptions),
    layout: ids => app.layout(ids),
    layoutAsync: ids => app.layoutAsync(ids),
    textSelection: () => app.textSelection(),
    capturePointer: id => app.capturePointer(id),
    media: id => app.media(id),
    canvas: id => app.canvas(id),
    surface: id => app.surface(id),
  };

  if (wantsInspector) {
    const { createInspector, INSPECTOR_SLOT } = loadDevtools();
    inspector = createInspector(app, { layoutDetail: ids => requestLayout(ids, true) });
    // Not public API: smoke tests reach the inspector through this slot.
    Object.defineProperty(app, INSPECTOR_SLOT, { value: inspector });
  }
  if (!pluginHost && options.plugins?.length) {
    pluginHost = createPluginHost(options.plugins, {
      app,
      closed,
      request: (command, timeoutMs) => requests.request(command, timeoutMs),
      report: (error, event) => { reportError(error, { source: "plugin", event }); },
    });
  }
  // A window opened with openWindow shares its opener's plugins: they clean up when the opener closes.
  finishedApps.set(app, Promise.all([joined, openedWindow ? undefined : pluginHost?.closed]).then(() => {}));
  // The library loads, and native warms its text engine and GPU device, while the first view compiles.
  try {
    bridge.prewarm?.(options.renderer ?? (options.headless || options.lowPower ? "cpu" : "auto"));
  } catch {
    // start() reports a library that cannot load.
  }
  // The app's fonts, which text layouts made by the first view (before its window registers
  // them) lay out with as well. One that cannot be read fails the start, as it did.
  let fontBytes: Uint8Array[] | undefined;
  let fontError: unknown;
  try {
    fontBytes = options.fontFaces?.map(path => readFileSync(nativeAssetPath(path)));
  } catch (error) {
    fontError = error;
  }
  try {
    if (fontBytes?.length && !openedWindow) setAppFonts(fontBytes);
    // Whether the app is in front of the user: one started behind another app (Home during its
    // boot) renders as it is, and onLifecycleChange's first call says so.
    if (!openedWindow) lifecycleState = bridge.lifecycle?.() ?? lifecycleState;
    committed = compileView();
    // The system's contrast settings, read by native while the view compiled: under more
    // contrast or a forced palette it compiles again, rather than the window's first
    // `environment` event correcting its first frame.
    const contrast = openedWindow ? undefined : bridge.contrast?.();
    if (contrast && setSystemContrast(contrast)) committed = compileView();
    observed = nativeShadow(committed);
  } catch (error) {
    endLifecycle(renderScope);
    const startupError = reportError(error, { source: "render", event: "startup" });
    terminalError = startupError;
    ended = true;
    settleReadyFailure(startupError);
    settleClosed();
    resolveJoined();
    return app;
  }

  const rememberKey = options.rememberWindow === true ? "main" : options.rememberWindow || undefined;
  if (rememberKey) {
    try {
      committed.document.window = applySavedState(committed.document.window, windowStateStore().get(rememberKey));
    } catch (error) {
      reportError(error, { source: "bridge", event: "rememberWindow" });
    }
  }
  const relation = options.bridge && childWindowRelations.get(options.bridge);
  if (relation) committed.document.window = { ...committed.document.window, ...relation };
  try {
    if (fontError) throw fontError;
    const fonts = fontBytes?.map(bytes => new NativeBytes(bytes, undefined, true));
    zoomFactor = committed.document.window.zoom ?? 1;
    bridge.start(fonts?.length ? { ...committed.document, fonts } : committed.document, onNativeEvent);
    // Native registered them as it started.
    if (fonts?.length) setAppFonts(undefined);
    syncMedia();
    syncBindings(committed);
    noteUpdate();
  } catch (error) {
    endLifecycle(renderScope);
    const startupError = reportError(error, { source: "bridge", event: "start" });
    terminalError = startupError;
    ended = true;
    settleReadyFailure(startupError);
    requests.rejectAll(startupError);
    settleClosed();
    resolveJoined();
  }

  if (!ended) commitLifecycle(committed.refs);
  if (!ended && !openedWindow) quitOnSignal(() => lifecycle.quit("signal"), appFinished(app));
  if (controlAddress && !ended) loadDevtools().attachControl(controlAddress, { app, root: () => committed?.document.root });
  if (automation && !ended) void runAutomation(app, automation);
  return app;
}
