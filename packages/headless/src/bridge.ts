import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, extname, isAbsolute, resolve } from "node:path";
import type { NativeBridge, RgbaImage, SystemColors } from "@tarve/core";
import { encodePng } from "./png";
import { canvasEngineSlot, headlessRuntime, type WebTreeHandle } from "./runtime";
import { SceneTreeMirror, type SceneNode } from "./tree";

type SceneDocument = Parameters<NativeBridge["start"]>[0];
type NativeEvent = Parameters<Parameters<NativeBridge["start"]>[1]>[0];
type NativeCommand = Parameters<NativeBridge["send"]>[0];
type SessionEndReason = Extract<NativeEvent, { type: "sessionEnd" }>["reason"];
type SystemAppearanceAnswer = NonNullable<ReturnType<NonNullable<NativeBridge["systemAppearance"]>>>;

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
  /** Emits `frame` at 60 Hz while `requestAnimationFrame` callbacks wait (`frameCallbacks`). */
  private frameTimer?: ReturnType<typeof setInterval>;
  private frames = 0;
  /** `stepped`: the clock's time (ms), and whether `requestAnimationFrame` callbacks wait. */
  private steppedTime = 0;
  private steppedCallbacks = false;
  private readonly epoch = performance.now();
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
  private appearance: Required<SimulatedSystemAppearance> = { colorScheme: "light", accentColor: null, highContrast: false, forcedColors: null };
  private appearanceAsked = false;
  private readonly announced: Announcement[] = [];

  constructor(private readonly options: HeadlessBridgeOptions = {}) {
    if (options.systemAppearance) this.appearance = { ...this.appearance, ...options.systemAppearance };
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

  /** The `environment` event a window sends as it opens and when the simulated contrast settings change. */
  private environment(): Extract<NativeEvent, { type: "environment" }> {
    const { highContrast, forcedColors } = this.appearance;
    return { type: "environment", fontScale: 1, reducedMotion: false, pointer: "fine", highContrast, ...(forcedColors ? { forcedColors } : {}) };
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
    this.keepRunning = document.keepRunning === true;
    this.mirror.reset(document.root);
    const { WebTree } = headlessRuntime();
    this.tree = new WebTree(this.json(document));
    this.tree.resize(
      this.options.width ?? document.window.width,
      this.options.height ?? document.window.height,
      this.options.scale ?? 1,
    );
    queueMicrotask(() => {
      this.flush();
      // A window reports the system's environment as it opens, and that it is the active one
      // (the tree starts so: `setWindowFocused` changes it).
      this.onEvent?.(this.environment());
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
      case "sessionEnd":
        this.sessionWatched = command.watch;
        return;
      case "sessionEndReady":
        this.sessionAnswered?.();
        return;
      case "cancelCloseRequest":
        return;
      case "frameCallbacks":
        clearInterval(this.frameTimer);
        this.frameTimer = undefined;
        if (this.options.clock === "stepped") this.steppedCallbacks = command.enabled;
        else if (command.enabled) {
          this.frameTimer = setInterval(() => {
            this.flush();
            if (!this.closed) this.onEvent?.({ type: "frame", frames: ++this.frames });
          }, 1000 / 60);
          (this.frameTimer as { unref?: () => void }).unref?.();
        }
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
    let quiet = 0;
    for (let turn = 0; turn < maxTurns && quiet < 3; turn++) {
      const before = this.activity;
      await new Promise((resolve) => setTimeout(resolve, 0));
      this.flush();
      quiet = this.activity === before && this.fetching === 0 ? quiet + 1 : 0;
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
    clearInterval(this.frameTimer);
    this.tree?.free();
    this.tree = undefined;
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
