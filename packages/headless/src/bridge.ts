import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, extname, isAbsolute, resolve } from "node:path";
import type { NativeBridge, RgbaImage, SystemColors } from "@tarve/core";
import { headlessClipboard } from "./clipboard";
import { encodePng } from "./png";
import { canvasEngineSlot, headlessRuntime, type WebTreeHandle } from "./runtime";
import { SceneTreeMirror, type SceneNode } from "./tree";
import { RealTurns } from "./turns";

type SceneDocument = Parameters<NativeBridge["start"]>[0];
type NativeEvent = Parameters<Parameters<NativeBridge["start"]>[1]>[0];
type NativeCommand = Parameters<NativeBridge["send"]>[0];
type SessionEndReason = Extract<NativeEvent, { type: "sessionEnd" }>["reason"];
type SystemAppearanceAnswer = NonNullable<ReturnType<NonNullable<NativeBridge["systemAppearance"]>>>;
type SystemTopic = Extract<NativeCommand, { type: "systemWatch" }>["topics"][number];

// A test's fake clock (@tarve/test `installClock`) replaces the global timers: waiting for the app
// to go quiet takes real turns of the event loop whatever clock is installed.
const realSetTimeout = setTimeout;

/** Milliseconds between `frame` events: they come on this grid of `performance.now()`, the one a fake clock's `runToFrame` steps to. */
export const HEADLESS_FRAME_MS = 16;

/** The system settings a headless app sees, as a window's `environment` event reports them; `setEnvironment` changes them. */
export interface SimulatedEnvironment {
  /** The system text size: text scales by it natively, as with Android's font size setting. Default 1. */
  fontScale?: number;
  /** The system asks for no animation: style transitions apply at once and `motionReduce` styles apply. Default false. */
  reducedMotion?: boolean;
  /** `coarse` for a finger (as on Android), `fine` for a mouse (the default): the `pointerCoarse` styles. */
  pointer?: "coarse" | "fine";
}

/** The user's languages and regional formats `app.locale()` reads (see `SystemLocale`); unset fields keep US English's. */
export interface SimulatedLocale {
  languages?: string[];
  formatLocale?: string;
  region?: string | null;
  shortDate?: string;
  longDate?: string | null;
  shortTime?: string;
  longTime?: string;
  hour12?: boolean;
  firstDayOfWeek?: number;
  decimalSeparator?: string;
  groupSeparator?: string;
  currency?: string | null;
  currencySymbol?: string;
}

const US_LOCALE: Required<SimulatedLocale> = {
  languages: ["en-US"], formatLocale: "en-US", region: "US", shortDate: "M/d/y", longDate: "EEEE, MMMM d, y",
  shortTime: "h:mm a", longTime: "h:mm:ss a", hour12: true, firstDayOfWeek: 7, decimalSeparator: ".", groupSeparator: ",",
  currency: "USD", currencySymbol: "$",
};

/** The text scale and reduced motion the WebAssembly runtime holds now: process-wide, as a system's, so each bridge sets its own before driving its tree. */
let appliedEnvironment: string | undefined;

/**
 * Bridges whose app runs, in the order they started. Core too keeps one environment for the
 * process (`viewport()`), as a window last reported it: as one closes, the one started last of
 * those left reports its own again, and with none left core is given the defaults back.
 */
const running = new Set<HeadlessBridge>();

/** The system's look a headless app sees (`systemAppearance()`), as `setSystemAppearance` changes it. */
export interface SimulatedSystemAppearance {
  /** The system's light or dark setting. Default `light`. */
  colorScheme?: "light" | "dark";
  /** The accent colour (`#rrggbb`); `null` for a system with none (the default). */
  accentColor?: string | null;
  /** More contrast asked for. Default false. */
  highContrast?: boolean;
  /** The palette a forced-colours mode imposes (a Windows high contrast theme); `null` for none (the default). */
  forcedColors?: SystemColors | null;
}

const DEFAULT_SETTINGS: Readonly<Required<SimulatedEnvironment>> = { fontScale: 1, reducedMotion: false, pointer: "fine" };
const DEFAULT_APPEARANCE: Readonly<Required<SimulatedSystemAppearance>> = { colorScheme: "light", accentColor: null, highContrast: false, forcedColors: null };

/** The `environment` event a window sends for these settings and this look. */
function environmentEvent(settings: Required<SimulatedEnvironment>, appearance: Required<SimulatedSystemAppearance>): Extract<NativeEvent, { type: "environment" }> {
  const { highContrast, forcedColors } = appearance;
  const { fontScale, reducedMotion, pointer } = settings;
  return { type: "environment", fontScale, reducedMotion, pointer, highContrast, ...(forcedColors ? { forcedColors } : {}) };
}

/** What `app.announce` asked screen readers to say. */
export interface Announcement {
  text: string;
  politeness: "polite" | "assertive";
}

export interface HeadlessBridgeOptions {
  /** Logical size of the render target. Defaults to the Window's width and height. */
  width?: number;
  height?: number;
  /** Device pixel ratio of captures. Default 1. */
  scale?: number;
  /**
   * `manual` (default): time stands still and only `advanceMotion` moves it, so transitions,
   * spinners and the caret are frozen and every capture is reproducible.
   * `stepped`: `manual`, and `requestAnimationFrame` callbacks run only when the clock moves too:
   * once per `advanceMotion`, with the clock's time (ms from 0), instead of 60 times a second of
   * real time. Nothing moves with real time: each step is one frame (a video renderer's clock).
   * `realtime`: the clock follows `performance.now()`, as in a window.
   */
  clock?: "manual" | "stepped" | "realtime";
  /** Directory relative `Image` paths (and web-style `/…` paths) are read from. Default `process.cwd()`. */
  assetRoot?: string;
  /** The system's look when the app starts; `setSystemAppearance` changes it. Default: light, no accent, no contrast setting. */
  systemAppearance?: SimulatedSystemAppearance;
  /** The system's text size, motion and pointer settings when the app starts; `setEnvironment` changes them. */
  environment?: SimulatedEnvironment;
  /** The locale `app.locale()` reads; `setLocale` changes it. Default: US English. */
  locale?: SimulatedLocale;
}

const MEDIA: Record<string, string> = {
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".gif": "image/gif",
  ".svg": "image/svg+xml",
};

/**
 * A `NativeBridge` over the WebAssembly build of Tarve's native tree: the same layout, text,
 * input and CPU painter as a window, with no window, GPU or native library. Pass it to
 * `createApp({ bridge })`; `inspect`, `debug` input, `advanceMotion` and `capture` all work.
 */
export class HeadlessBridge implements NativeBridge {
  readonly headless = true;
  private tree?: WebTreeHandle;
  private onEvent?: (event: NativeEvent) => void;
  private flushQueued = false;
  private tickTimer?: ReturnType<typeof setTimeout>;
  /** Emits the next `frame` while `requestAnimationFrame` callbacks wait (`frameCallbacks`). */
  private frameTimer?: ReturnType<typeof setTimeout>;
  private frames = 0;
  /** `stepped`: the clock's time (ms), and whether `requestAnimationFrame` callbacks wait. */
  private steppedTime = 0;
  private steppedCallbacks = false;
  private epoch = performance.now();
  private closed = false;
  /** `keepRunning`: closing the window leaves the app running, as on a desktop; `windowClosed` until it is shown again. */
  private keepRunning = false;
  private windowClosed = false;
  /** The app follows the session's end (`onSessionEnd`), and what its answer settles (`endSession`). */
  private sessionWatched = false;
  private sessionAnswered?: () => void;
  /** Bumped by every command and every delivered event, so `settle` can tell when work stops. */
  private activity = 0;
  /** Remote images being fetched; `settle` waits for them. */
  private fetching = 0;
  /** Events the tree emitted while answering a `requestSync`, delivered with the next flush. */
  private backlog: NativeEvent[] = [];

  /** The scene tree the app sent, kept in step with every command (see `scene`). */
  private readonly mirror = new SceneTreeMirror();
  /** The simulated system look, and whether the app asked for it (it gets `systemAppearance` events from then on, as from a window). */
  private appearance: Required<SimulatedSystemAppearance> = DEFAULT_APPEARANCE;
  private appearanceAsked = false;
  private readonly announced: Announcement[] = [];
  private settings: Required<SimulatedEnvironment> = DEFAULT_SETTINGS;
  private localeSettings: Required<SimulatedLocale> = US_LOCALE;
  /** The system topics the app follows (`systemWatch`). */
  private watched: SystemTopic[] = [];
  private stopClipboardWatch?: () => void;
  /** The logical size and device pixel ratio of the render target, once started. */
  private size = { width: 0, height: 0, scale: 1 };
  private readonly hotkeyList = new Map<string, { whileModal: boolean }>();
  private title = "";
  /** The app asked for DOM `keyboard` events (`keyboardEvents`). */
  private reportsKeys = false;

  /** The window's title, as screen readers name the window. */
  get windowTitle(): string {
    return this.title;
  }

  /** Whether the app listens to every key as DOM `keyboard` events (`keyboardEvents`), which a window then sends. */
  get keyboardEvents(): boolean {
    return this.reportsKeys;
  }

  constructor(private readonly options: HeadlessBridgeOptions = {}) {
    if (options.systemAppearance) this.appearance = { ...this.appearance, ...options.systemAppearance };
    if (options.environment) this.settings = { ...this.settings, ...options.environment };
    if (options.locale) this.localeSettings = { ...US_LOCALE, ...options.locale };
  }

  /**
   * Simulates the system changing its text size, motion or pointer setting, as a window reports
   * it: an `environment` event, and natively text scaled and style transitions skipped.
   */
  setEnvironment(change: SimulatedEnvironment): void {
    this.settings = { ...this.settings, ...change };
    if (!this.onEvent || this.closed) return;
    this.emit(this.environment());
  }

  /** The simulated environment now. */
  environmentSettings(): Readonly<Required<SimulatedEnvironment>> {
    return this.settings;
  }

  /** Simulates the user changing their regional settings: apps following the locale (`onLocaleChange`) hear it. */
  setLocale(change: SimulatedLocale): void {
    this.localeSettings = { ...this.localeSettings, ...change };
    if (this.onEvent && !this.closed && this.watched.includes("locale")) this.emit(this.localeEvent());
  }

  /** Resizes the render target as a window resized by the user (or moved to a display of another `scale`). */
  resize(change: { width?: number; height?: number; scale?: number }): void {
    if (!this.tree || this.closed) throw new Error(this.closed ? "The headless app is closed" : "The headless app has not started");
    this.size = { ...this.size, ...change };
    this.activity++;
    this.tree.resize(this.size.width, this.size.height, this.size.scale);
    this.queueFlush();
  }

  /** The app's hotkeys (`app.hotkey`, menu accelerators) as native holds them: a key press that matches one goes to it, not to the focused node. */
  hotkeys(): ReadonlyMap<string, { whileModal: boolean }> {
    return this.hotkeyList;
  }

  private localeEvent(requestId?: string): Extract<NativeEvent, { type: "locale" }> {
    return { type: "locale", ...(requestId ? { requestId } : {}), supported: true, ...this.localeSettings, languages: [...this.localeSettings.languages] };
  }

  /** A system topic headless has no source for, as native reports one. */
  private unsupported(topic: SystemTopic, requestId?: string): NativeEvent {
    return { type: topic === "memory" ? "memoryPressure" : topic, ...(requestId ? { requestId } : {}), supported: false, error: `${topic} is not available headless` } as NativeEvent;
  }

  /** Sets the process-wide text scale and reduced motion to this app's before the tree runs. */
  private syncEnvironment(tree: WebTreeHandle): void {
    const key = `${this.settings.fontScale}|${this.settings.reducedMotion}`;
    if (appliedEnvironment === key) return;
    appliedEnvironment = key;
    tree.setEnvironment(this.settings.fontScale, this.settings.reducedMotion);
  }

  /** The simulated system look, as `tarve_system_appearance` answers a window's app. */
  systemAppearance(): SystemAppearanceAnswer {
    this.appearanceAsked = true;
    const { colorScheme, accentColor, highContrast, forcedColors } = this.appearance;
    return { colorScheme, ...(accentColor ? { accentColor } : {}), highContrast, ...(forcedColors ? { forcedColors } : {}) };
  }

  /**
   * Simulates the system changing its look, with the events a window gets from the system: a
   * `systemAppearance` event for the colour scheme and accent colour (once the app asked for
   * them), an `environment` event for the contrast settings.
   */
  setSystemAppearance(change: SimulatedSystemAppearance): void {
    const before = this.appearance;
    this.appearance = { ...before, ...change };
    if (!this.onEvent || this.closed) return;
    const { colorScheme, accentColor } = this.appearance;
    if (this.appearanceAsked && (colorScheme !== before.colorScheme || accentColor !== before.accentColor)) {
      this.emit({ type: "systemAppearance", colorScheme, ...(accentColor ? { accentColor } : {}) });
    }
    if (this.appearance.highContrast !== before.highContrast || JSON.stringify(this.appearance.forcedColors) !== JSON.stringify(before.forcedColors)) {
      this.emit(this.environment());
    }
  }

  /**
   * Simulates the OS ending the session, as a desktop does: an app with `onSessionEnd` handlers
   * gets `sessionEnd`, and once they settled (`sessionEndReady`) it quits. Resolves when the app
   * has answered, or at once when it does not listen (then it keeps running, as the OS would end
   * the process).
   */
  endSession(reason: SessionEndReason = "shutdown"): Promise<void> {
    if (this.closed || !this.sessionWatched) return Promise.resolve();
    return new Promise(resolve => {
      this.sessionAnswered = () => {
        this.sessionAnswered = undefined;
        this.send({ type: "quit" });
        resolve();
      };
      this.emit({ type: "sessionEnd", reason });
    });
  }

  /** Simulates the window becoming (or no longer being) the active one, as the system tells a window. */
  setWindowFocused(focused: boolean): void {
    this.send({ type: "input", action: focused ? "windowFocus" : "windowBlur" });
  }

  /** The simulated contrast settings, as `tarve_contrast` answers before the window opens (its first view compiles against them): undefined while neither is on. */
  contrast(): { highContrast: boolean; forcedColors?: SystemColors } | undefined {
    const { highContrast, forcedColors } = this.appearance;
    return highContrast || forcedColors ? { highContrast, ...(forcedColors ? { forcedColors } : {}) } : undefined;
  }

  /** The `environment` event a window sends as it opens and when the simulated settings change. */
  private environment(): Extract<NativeEvent, { type: "environment" }> {
    return environmentEvent(this.settings, this.appearance);
  }

  /**
   * The compiled scene tree as the app last sent it (`compileTree`'s document root with every
   * later patch applied): ids, kinds, text, values, `control` roles and labels. No layout; use
   * `inspect` for boxes. `undefined` before the app starts.
   */
  scene(): SceneNode | undefined {
    return this.mirror.root();
  }

  /** What `app.announce` asked screen readers to say, in order (no screen reader runs headless). */
  announcements(): readonly Announcement[] {
    return this.announced;
  }

  /** Bumped whenever the app sends the tree a change, so callers can cache what they derive from `scene()`. */
  get sceneVersion(): number {
    return this.mirror.version;
  }

  /**
   * Delivers `event` to the app exactly as if the native tree had emitted it: the app dispatches
   * it to the node's handlers (`onClick`, `onChange`, `onKeyDown`…) and re-renders. Prefer
   * `debug` input, which goes through hit testing and focus like a user; use this for events
   * input cannot produce headless.
   */
  emit(event: NativeEvent): void {
    if (this.closed || !this.onEvent) throw new Error(this.closed ? "The headless app is closed" : "The headless app has not started");
    this.activity++;
    this.mirror.observe(event);
    this.onEvent(event);
    this.queueFlush();
  }

  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.onEvent = onEvent;
    running.add(this);
    this.keepRunning = document.keepRunning === true;
    this.title = document.window.title;
    this.reportsKeys = document.keyboardEvents === true;
    this.mirror.reset(document.root);
    const { WebTree } = headlessRuntime();
    this.tree = new WebTree(this.json(document));
    this.syncEnvironment(this.tree);
    this.size = { width: this.options.width ?? document.window.width, height: this.options.height ?? document.window.height, scale: this.options.scale ?? 1 };
    this.tree.resize(this.size.width, this.size.height, this.size.scale);
    queueMicrotask(() => {
      this.flush();
      // A window reports the system's environment as it opens, and that it is the active one
      // (the tree starts so: `setWindowFocused` changes it). Closed already, it has none: core
      // was given the defaults (or the last running app's) back as it closed.
      if (!this.closed) this.onEvent?.(this.environment());
      this.onEvent?.({ type: "windowFocus", focused: true });
      this.onEvent?.({ type: "ready" });
    });
  }

  send(command: NativeCommand): void {
    if (this.closed || !this.tree) return;
    this.activity++;
    switch (command.type) {
      case "close":
        if (this.keepRunning) {
          // Its only window: closing it leaves no window open.
          if (!this.windowClosed) this.emitSoon({ type: "lastWindowClosed" });
          this.windowClosed = true;
          return;
        }
        this.dispose();
        queueMicrotask(() => this.onEvent?.({ type: "closed" }));
        return;
      case "quit":
        this.dispose();
        queueMicrotask(() => this.onEvent?.({ type: "closed" }));
        return;
      case "window":
        if (command.action === "show" || command.action === "activate") this.windowClosed = false;
        break;
      case "windowTitle":
        this.title = command.title;
        break;
      case "sessionEnd":
        this.sessionWatched = command.watch;
        return;
      case "sessionEndReady":
        this.sessionAnswered?.();
        return;
      case "cancelCloseRequest":
        return;
      case "frameCallbacks":
        clearTimeout(this.frameTimer);
        this.frameTimer = undefined;
        if (this.options.clock === "stepped") this.steppedCallbacks = command.enabled;
        else if (command.enabled) this.scheduleFrame();
        return;
      case "clipboard":
        this.emitSoon(headlessClipboard.answer(command));
        return;
      case "clipboardWatch":
        this.stopClipboardWatch?.();
        this.stopClipboardWatch = command.watching
          ? headlessClipboard.onChange(() => this.emitSoon({ type: "clipboardChange", supported: true }))
          : undefined;
        return;
      case "systemState":
        this.emitSoon(command.topic === "locale" ? this.localeEvent(command.requestId) : this.unsupported(command.topic, command.requestId));
        return;
      case "systemWatch": {
        // A newly followed topic reports its state at once, as native's watches do; there are no screens to follow.
        const added = command.topics.filter((topic) => !this.watched.includes(topic) && topic !== "screens");
        this.watched = [...command.topics];
        for (const topic of added) this.emitSoon(topic === "locale" ? this.localeEvent() : this.unsupported(topic));
        return;
      }
      case "hotkey":
        if (command.registered) this.hotkeyList.set(command.shortcut, { whileModal: command.whileModal === true });
        else this.hotkeyList.delete(command.shortcut);
        return;
      case "capture":
        this.captureTo(command.path, command.requestId);
        return;
      case "fileDialog":
        this.emitSoon({ type: "fileDialog", requestId: command.requestId, paths: [], error: "File dialogs are not available headless" });
        return;
      case "messageBox":
        this.emitSoon({ type: "messageBox", requestId: command.requestId, supported: false, button: command.cancelId ?? -1, checked: !!command.checkbox?.checked });
        return;
      case "jumpList":
        this.emitSoon({ type: "jumpList", requestId: command.requestId, supported: false });
        return;
      // No taskbar headless: setThumbnailButtons reports `supported: false` without sending this.
      case "thumbnailButtons":
        return;
      case "showInFolder":
      case "moveToTrash":
      case "fileIcon":
      case "standardDirectories":
        this.emitSoon({ type: command.type, requestId: command.requestId, supported: false, error: `${command.type} is not available headless` } as NativeEvent);
        return;
      case "announce":
        this.announced.push({ text: command.text, politeness: command.politeness ?? "polite" });
        return;
    }
    this.mirror.apply(command);
    try {
      this.syncEnvironment(this.tree);
      this.tree.advanceClock(this.now());
      this.tree.command(this.json(command));
      if (command.type === "motionAdvance" && this.options.clock === "stepped" && Number.isFinite(command.milliseconds) && command.milliseconds >= 0 && command.milliseconds <= 60_000) {
        // The tree's motion clock moved by the same amount: the step's frame runs at its time.
        this.steppedTime += command.milliseconds;
        if (this.steppedCallbacks) {
          this.stepFrame();
          return;
        }
      }
    } catch (error) {
      this.emitSoon({ type: "error", message: error instanceof Error ? error.message : String(error) });
    }
    this.queueFlush();
  }

  /**
   * A stepped clock's frame, as a browser runs one: the `requestAnimationFrame` callbacks first,
   * then what they changed (their signals and renders go out in microtasks), then one paint.
   */
  private stepFrame(): void {
    // Held until the timer: commands sent meanwhile queue no paint of their own.
    this.flushQueued = true;
    queueMicrotask(() => {
      if (!this.closed) this.onEvent?.({ type: "frame", frames: ++this.frames, time: this.steppedTime });
    });
    setTimeout(() => this.flush(), 0);
  }

  /**
   * A command the tree answers as it applies it (`canvasRead` for `getImageData`): the answer,
   * or undefined when the tree has none. Its other events go out with the next flush.
   */
  requestSync(command: NativeCommand & { requestId: string }, _timeoutMs: number): NativeEvent | undefined {
    if (this.closed || !this.tree) return undefined;
    this.send(command);
    let answer: NativeEvent | undefined;
    for (const event of JSON.parse(this.tree.takeEvents()) as NativeEvent[]) {
      if ("requestId" in event && event.requestId === command.requestId) answer = event;
      else this.backlog.push(event);
    }
    return answer;
  }

  join(): void {}

  /** Lays out, paints if needed and returns the current frame. */
  pixels(): RgbaImage {
    const tree = this.requireTree();
    this.flush();
    const { memory } = headlessRuntime();
    return {
      width: tree.deviceWidth(),
      height: tree.deviceHeight(),
      rgba: new Uint8Array(memory.buffer, tree.pixelsPtr(), tree.pixelsLen()).slice(),
    };
  }

  /** The current frame as PNG bytes. */
  png(): Uint8Array {
    const image = this.pixels();
    return encodePng(image.rgba, image.width, image.height);
  }

  /**
   * Resolves once the app stops reacting: no commands and no events for a few turns of the event
   * loop. Layout feedback (virtual lists, scroll positions) and the re-renders it triggers are
   * done by then.
   */
  async settle(maxTurns = 100): Promise<void> {
    // The app's timers, while they are the runtime's own, hold work a turn waits behind: a turn is
    // a timer then. A fake clock that replaced them runs them as it advances, and a turn needs no
    // timer, which Node.js holds a millisecond (on Windows ~15).
    const turns = globalThis.setTimeout === realSetTimeout ? undefined : new RealTurns();
    try {
      let quiet = 0;
      for (let turn = 0; turn < maxTurns && quiet < 3; turn++) {
        const before = this.activity;
        await (turns ? turns.next() : new Promise((resolve) => realSetTimeout(resolve, 0)));
        this.flush();
        quiet = this.activity === before && this.fetching === 0 ? quiet + 1 : 0;
      }
    } finally {
      turns?.close();
    }
  }

  private now(): number {
    return this.options.clock === "realtime" ? performance.now() - this.epoch : 0;
  }

  private requireTree(): WebTreeHandle {
    if (!this.tree) throw new Error(this.closed ? "The headless app is closed" : "The headless app has not started");
    return this.tree;
  }

  private queueFlush(): void {
    if (this.flushQueued) return;
    this.flushQueued = true;
    queueMicrotask(() => this.flush());
  }

  /** Steps the clock, lays out, paints, and delivers whatever the tree emitted. */
  private flush(): void {
    this.flushQueued = false;
    const tree = this.tree;
    if (!tree || this.closed) return;
    try {
      this.syncEnvironment(tree);
      tree.frame(this.now());
    } catch (error) {
      this.onEvent?.({ type: "error", message: error instanceof Error ? error.message : String(error) });
    }
    for (const url of JSON.parse(tree.takeRemoteImageRequests()) as string[]) this.fetchImage(url);
    const events = [...this.backlog.splice(0), ...JSON.parse(tree.takeEvents()) as NativeEvent[]];
    if (events.length > 0) this.activity++;
    for (const event of events) {
      if (this.closed) break;
      this.mirror.observe(event);
      this.onEvent?.(event);
    }
    if (this.options.clock === "realtime") this.scheduleTick();
  }

  /** The next `frame`, at the next step of the `HEADLESS_FRAME_MS` grid. */
  private scheduleFrame(): void {
    this.frameTimer = setTimeout(() => {
      this.flush();
      if (this.closed) return;
      // Before the callbacks run: one that stops asking clears it.
      this.scheduleFrame();
      this.onEvent?.({ type: "frame", frames: ++this.frames });
    }, HEADLESS_FRAME_MS - (Math.floor(performance.now()) % HEADLESS_FRAME_MS));
    (this.frameTimer as { unref?: () => void }).unref?.();
  }

  /**
   * The global timers were swapped and `performance.now()` jumped by `shift` ms (a test's fake
   * clock was put away): the app's clock goes on from where it was, and the frame and motion
   * timers the old timers held are set again with the ones there are now.
   */
  retime(shift: number): void {
    this.epoch += shift;
    if (this.closed) return;
    // A timer set before the swap is still armed (due after it): cleared, or two would run.
    if (this.frameTimer !== undefined) {
      clearTimeout(this.frameTimer);
      this.scheduleFrame();
    }
    if (this.tickTimer !== undefined) this.scheduleTick();
  }

  private scheduleTick(): void {
    clearTimeout(this.tickTimer);
    const next = this.tree?.nextTickMs() ?? -1;
    if (next < 0) return;
    this.tickTimer = setTimeout(() => this.flush(), Math.max(0, next - this.now()));
    (this.tickTimer as { unref?: () => void }).unref?.();
  }

  /** A painted `http(s)://` image: fetched here, decoded by the tree like in a window. */
  private fetchImage(url: string): void {
    this.fetching++;
    const finish = (bytes: Uint8Array, error?: string) => {
      this.fetching--;
      this.activity++;
      if (this.closed || !this.tree) return;
      this.tree.finishRemoteImage(url, bytes, error);
      this.queueFlush();
    };
    // Settle the fetch first, then hand it over once: a throw inside finish must not finish twice.
    fetch(url)
      .then(async (response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        return { bytes: new Uint8Array(await response.arrayBuffer()) };
      })
      .catch((error: unknown) => ({ bytes: new Uint8Array(), error: error instanceof Error ? error.message : String(error) }))
      .then(({ bytes, error }: { bytes: Uint8Array; error?: string }) => finish(bytes, error));
  }

  private emitSoon(event: NativeEvent): void {
    queueMicrotask(() => {
      if (!this.closed) this.onEvent?.(event);
    });
  }

  private captureTo(path: string, requestId: string): void {
    try {
      const png = this.png();
      mkdirSync(dirname(resolve(path)), { recursive: true });
      writeFileSync(path, png);
      this.emitSoon({ type: "captured", requestId, path });
    } catch (error) {
      this.emitSoon({ type: "captured", requestId, path, error: error instanceof Error ? error.message : String(error) });
    }
  }

  private dispose(): void {
    this.closed = true;
    clearTimeout(this.tickTimer);
    clearTimeout(this.frameTimer);
    this.stopClipboardWatch?.();
    this.tree?.free();
    this.tree = undefined;
    running.delete(this);
    const last = [...running].at(-1);
    if (last) last.emit(last.environment());
    else this.onEvent?.(environmentEvent(DEFAULT_SETTINGS, DEFAULT_APPEARANCE));
  }

  /**
   * The JSON for the wasm tree, which cannot open files: `Image` sources that are paths are read
   * here and inlined. The commands' nodes are the app's compiled nodes, so they are left as they are.
   */
  private json(value: unknown): string {
    // The tree reads the images OffscreenCanvases on this runtime hold by handle.
    const slot = canvasEngineSlot(), previous = slot.encoding;
    slot.encoding = headlessRuntime().canvasEngine;
    try {
      return JSON.stringify(value, (key, item) => key === "style" ? item : this.inlineImage(item));
    } finally {
      slot.encoding = previous;
    }
  }

  private inlineImage(value: unknown): unknown {
    if (!value || typeof value !== "object" || Array.isArray(value)) return value;
    const node = value as Record<string, unknown> & { src?: unknown; image?: unknown };
    if (typeof node.kind !== "string" || typeof node.id !== "string" || typeof node.src !== "string" || node.image) return value;
    const src = node.src;
    // A single letter before ":" is a Windows drive, not a URL scheme.
    if (/^[a-z][a-z0-9+.-]+:/i.test(src) && !src.startsWith("file:")) return value;
    const path = src.startsWith("file:") ? new URL(src).pathname : src;
    const root = this.options.assetRoot ?? process.cwd();
    // "/assets/a.png" is a real absolute path, or, as on the web, rooted at assetRoot.
    const file = [isAbsolute(path) ? path : resolve(root, path), resolve(root, path.replace(/^[\\/]+/, ""))].find((candidate) => existsSync(candidate));
    if (!file) return value;
    const { src: _, ...rest } = node;
    return { ...rest, image: { kind: "encoded", key: src, data: readFileSync(file).toString("base64"), mediaType: MEDIA[extname(file).toLowerCase()] } };
  }
}
