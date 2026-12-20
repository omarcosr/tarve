import { Window, systemDragInput, type AccessibleAction, type AppOptions, type DragDataInput, type EditMenuAction, type EditMenuSnapshot, type PixelComparison, type RgbaImage, type SystemColors, type SystemDragOptions, type ThemeChoice, type TouchSelectionSnapshot, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import {
  createHeadlessApp,
  headlessClipboard,
  matchImageSnapshot,
  type HeadlessApp,
  type HeadlessBridge,
  type HeadlessBridgeOptions,
  type HeadlessRuntimeOptions,
  type ImageSnapshotOptions,
  type SceneNode,
  type SimulatedEnvironment,
  type SimulatedLocale,
  type SimulatedSystemAppearance,
} from "@tarve/headless";
import {
  accessibleRoleQuery,
  activeModal,
  buildAccessibilityTree,
  isLiveRegion,
  liveRegionTexts,
  printAccessibilityTree,
  type AccessibleNode as ScreenReaderNode,
  type AccessibleRoleOptions,
  type Announcement,
} from "./accessibility";
import { currentClock, setRenderRetimer, setRenderSettler } from "./clock";
import { TestElement, type ElementHost } from "./element";
import { clipboardKey, domKey, fieldKeepsKey, parseChord, shortcutName, treeKeyName, type ChordOptions } from "./keyboard";
import { bindKind, bindQueries, type Queries, type WaitForOptions } from "./queries";

export { TestElement, roleOf, type Role } from "./element";
export type { Matcher, MatcherOptions, Queries, RoleOptions, WaitForOptions } from "./queries";
export type { SceneNode, ClipboardContents, SimulatedClipboard, SimulatedLocale } from "@tarve/headless";
export { installClock, type ClockOptions, type FakeClock, type RunOptions, type TimerHandle } from "./clock";
export type { AccessibleNode, AccessibleRoleOptions, Announcement } from "./accessibility";
export type { ChordOptions } from "./keyboard";

type NativeEvent = Parameters<HeadlessBridge["emit"]>[0];
type AccessibleNode = TestElement["accessibleNodes"][number];
type NodeBox = Awaited<ReturnType<HeadlessApp["inspect"]>>["nodes"][number];

/**
 * The system and window a render runs in, set per render (`render(ui, { environment })`) and
 * changed live (`view.setEnvironment`). Everything goes with the render, but `platform`, which is
 * the process's until `cleanup()` puts it back.
 */
export interface TestEnvironment {
  /** The system's light or dark setting (what the `"system"` theme, `dark` styles and `colorScheme()` follow). */
  colorScheme?: "light" | "dark";
  /** The system accent colour (`#rrggbb`), or `null` for none. */
  accentColor?: string | null;
  /** More contrast asked for (`contrastMore` styles, the theme's stronger borders). */
  highContrast?: boolean;
  /** A forced-colours palette (a Windows high contrast theme), or `null` for none. */
  forcedColors?: SystemColors | null;
  /** The system asks for no animation: transitions apply at once, `motionReduce` styles apply. */
  reducedMotion?: boolean;
  /** The system text size (Android's font size setting). */
  fontScale?: number;
  /** `coarse` for a finger, `fine` for a mouse (`pointerCoarse`/`pointerFine` styles, `viewport().pointer`). */
  pointer?: "coarse" | "fine";
  /** What `app.locale()` reads: a BCP 47 tag (`"ar-EG"`) or the fields (see `SystemLocale`). Default: US English. */
  locale?: string | SimulatedLocale;
  /** The window's text direction (`textDirection` on it, which its content inherits). */
  direction?: "ltr" | "rtl";
  /** The theme of the window (the wrapping one, or the view's own). */
  theme?: ThemeChoice;
  /**
   * What `process.platform` says, for the app's code that branches on it. Process-wide until
   * `cleanup()`. Tarve's own platform behaviour (the default pointer, the title bar, media
   * sessions) reads the real platform as it loaded and does not follow it.
   */
  platform?: NodeJS.Platform | "android";
}

/** A live change of the environment, and of the window's size and pixel density. */
export interface EnvironmentChange extends TestEnvironment {
  width?: number;
  height?: number;
  /** Device pixel ratio, as when the window moves to a display of another density. */
  scale?: number;
}

export interface RenderOptions extends Omit<AppOptions, "bridge" | "debug" | "headless">, Omit<HeadlessBridgeOptions, "environment" | "locale">, HeadlessRuntimeOptions {
  /** Theme of the Window wrapped around a view that is not a Window. */
  theme?: ThemeChoice;
  /** The system and window the render runs in (see `TestEnvironment`). */
  environment?: TestEnvironment;
}

/** A pointer's input, as a window gets it from a mouse, a pen or a finger. */
export interface PointerOptions {
  /** DOM `button`: 0 (default) the primary, 1 the middle, 2 the secondary. */
  button?: number;
  /** `mouse` (default), `pen` or `touch`. */
  pointerType?: "mouse" | "pen" | "touch";
}

export interface PointerDownOptions extends PointerOptions {
  /** Its place in a run of clicks (1 starts one); without it, it counts by time and place like a real press. */
  clickCount?: number;
}

export interface DragOptions extends PointerOptions {
  /** Moves between the press and the release, evenly spaced. Default 8. */
  steps?: number;
}

export interface GestureOptions {
  /** Steps the gesture is reported in. Default 4. */
  steps?: number;
}

export interface ComposeOptions {
  /** What the IME enters at the end: default the last composing text; `false` leaves the composition open. */
  commit?: string | false;
}

/** Where an event goes: an element, or a node id in the render. */
export type Target = TestElement | string;

/** A point in window coordinates (a touch selection handle's or toolbar item's, from `touchSelection()`). */
export interface Point { x: number; y: number }

export interface TouchDragOptions {
  /** The finger is held still for a long press before it moves (on text: selects the word, then extends by words). */
  longPress?: boolean;
}

export interface ClickOptions {
  /**
   * `pointer` (default): move, press and release at the element's centre, through native hit
   * testing, like a user (a disabled or covered element does not get the click). `event`:
   * deliver a `click` event for the node straight to the app's handler dispatch.
   */
  via?: "pointer" | "event";
}

export interface TypeOptions {
  /** Select everything and delete it first. */
  clear?: boolean;
}

export interface ScrollOptions {
  delta?: number;
  deltaX?: number;
  deltaY?: number;
}

export interface ContextMenuOptions {
  /** `pointer` (default): a secondary click at the element's centre. `keyboard`: the Menu key (Shift+F10) with the element focused. */
  via?: "pointer" | "keyboard";
}

/** Input for one render. Every call waits until the app has re-rendered (`settle`). */
export interface FireEvent {
  click(target: Target, options?: ClickOptions): Promise<void>;
  /**
   * Two clicks in a row at the element's centre, through native hit testing: `onClick` twice
   * (`clickCount` 1, then 2), then `onDoubleClick`; text under it selects a word.
   */
  doubleClick(target: Target): Promise<void>;
  /** Moves the pointer over the element's centre. */
  hover(target: Target): Promise<void>;
  /** Focuses the element and types `text`. `{Enter}`, `{Tab}`, `{Backspace}`… inside it press keys. */
  type(target: Target, text: string, options?: TypeOptions): Promise<void>;
  /** Selects everything in a field and deletes it. */
  clear(target: Target): Promise<void>;
  /** Presses a key (`Enter`, `Escape`, `Tab`, `ArrowDown`, `Backspace`, `SelectAll`…), on `target` when given (it gets focus). */
  key(key: string, target?: Target): Promise<void>;
  /** Wheels over the element's centre: a number is the vertical delta in pixels. */
  scroll(target: Target, options: number | ScrollOptions): Promise<void>;
  /**
   * Asks for a context menu on the element as a user does: its `onContextMenu` runs and, unless that called
   * `preventDefault()`, a text field or selectable text opens its built-in edit menu (`editMenu()`).
   */
  contextMenu(target: Target, options?: ContextMenuOptions): Promise<void>;
  /** Chooses an item of the open edit menu, as a click on it does; throws when none is open or the item is disabled. */
  chooseMenuItem(action: EditMenuAction): Promise<void>;
  /**
   * A drag from another app carrying `data` (text, urls, paths, image) moves over the element's
   * centre, as the system would report it: data drop targets see `onDataDragEnter`/`onDataDragOver`,
   * file drop targets the file drag events, and a scroll area whose edge it rests at scrolls as
   * `advance` moves the clock.
   */
  dragOver(target: Target, data: DragDataInput, options?: SystemDragOptions): Promise<void>;
  /** Drops `data` from another app on the element's centre. */
  drop(target: Target, data: DragDataInput, options?: SystemDragOptions): Promise<void>;
  /** The drag from another app leaves the window (`target` names the render). */
  dragLeave(target: Target): Promise<void>;
  /**
   * A finger's tap at the element's centre or at a point: a click, and on a text field the caret with its touch
   * handle (`touchSelection()`). A tap on a handle shows or hides the toolbar; on a toolbar item, runs it.
   */
  tap(target: Target | Point): Promise<void>;
  /** A finger held still on the element's centre or a point, then lifted: on text it selects the word, with handles and the toolbar. */
  longPress(target: Target | Point): Promise<void>;
  /** A finger pressed at `from` and moved to `to` before it lifts: a touch selection handle drags its end of the selection. */
  touchDrag(from: Target | Point, to: Point, options?: TouchDragOptions): Promise<void>;
  /** Delivers a native event to the app as the native tree would (`{ type: "change", id, value }`…). */
  native(event: NativeEvent): Promise<void>;
  /** The window becomes (`true`) or stops being (`false`) the active one, as when the user switches apps: `inactive` styles apply while it is not. */
  windowFocus(focused: boolean): Promise<void>;
  /** The system changes its look (light or dark, accent colour, contrast), with the events a window gets from the system. */
  systemAppearance(change: SimulatedSystemAppearance): Promise<void>;
  /**
   * Asks `action` of the virtual accessible node `node` of the element (`aria.nodes`), as a screen
   * reader does: its `onAccessibleAction` runs. Throws when the node does not take the action or
   * is disabled (`aria-disabled`: but for `focus` and `scrollIntoView`), where native would send nothing.
   */
  accessibleAction(target: Target, node: string, action: AccessibleAction, value?: number | string): Promise<void>;
  /** Moves the pointer to the element's centre (or a point) and presses a button: `onPointerDown`, a drag's start. */
  pointerDown(place: Target | Point, options?: PointerDownOptions): Promise<void>;
  /** Moves the pointer (with a button held, a drag: past 4 px it starts `onDragStart`). */
  pointerMove(place: Target | Point, options?: PointerOptions): Promise<void>;
  /** Releases the button, where the pointer is or after moving it to `place`. */
  pointerUp(place?: Target | Point, options?: PointerOptions): Promise<void>;
  /**
   * Presses at `from`, moves to `to` in `steps` and releases: past the 4 px threshold a drag
   * (`onDragStart`, `onDragMove`, `onDrop` on the target under it, `onDragEnd`), a slider or splitter
   * follows, text selects; within it, a click.
   */
  drag(from: Target | Point, to: Target | Point, options?: DragOptions): Promise<void>;
  /** Moves the pointer out of the window: what it hovered is left (`onHover(false)`). */
  unhover(): Promise<void>;
  /**
   * A touchpad's two-finger scroll over the element: `delta` in pixels, reported in `steps` with
   * the gesture's start and end (overscroll springs back as it ends), as a window gets precision scrolling.
   */
  scrollGesture(target: Target, delta: { deltaX?: number; deltaY?: number }, options?: GestureOptions): Promise<void>;
  /** Two fingers pinch over the element's centre (or a point) until the scale is `scale` (2: twice as large): `onPinch` with each step. */
  pinch(place: Target | Point, scale: number, options?: GestureOptions): Promise<void>;
  /**
   * Presses a key with modifiers (`"Ctrl+S"`, `"Shift+Tab"`, `"A"`), as a desktop window gets it:
   * app hotkeys and menu accelerators take it first (unless a focused text field keeps the key),
   * then focus moves, the focused control or field acts on it and a character key types; apps
   * with `keyboardEvents` see its DOM `keydown`/`keyup`. `options.code` is the physical key: on a
   * layout whose key there differs, shortcuts match the US key at that place too.
   */
  press(chord: string, target?: Target, options?: ChordOptions): Promise<void>;
  /** Tab (or Shift+Tab, `shift`): focus moves to the next (previous) control in order. */
  tab(options?: { shift?: boolean }): Promise<void>;
  /**
   * An IME composition in the element (it gets focus): each text in `preedit` shows composing in
   * turn, with no `onChange`; then the IME enters `options.commit` (default the last one).
   */
  compose(target: Target, preedit: string | readonly string[], options?: ComposeOptions): Promise<void>;
  /** Copies the selection (of the element, which gets focus first) to the clipboard, as Ctrl+C. */
  copy(target?: Target): Promise<void>;
  /** Cuts the selection of the element (or the focused field), as Ctrl+X. */
  cut(target?: Target): Promise<void>;
  /** Pastes the clipboard's text into the element (or the focused field), as Ctrl+V; `text` is copied to the clipboard first. */
  paste(target?: Target, text?: string): Promise<void>;
}

/** The accessibility tree, as screen readers get it from native, and queries on it. */
export interface AccessibilityQueries {
  getByRole(role: string, options?: AccessibleRoleOptions): TestElement;
  getAllByRole(role: string, options?: AccessibleRoleOptions): TestElement[];
  queryByRole(role: string, options?: AccessibleRoleOptions): TestElement | null;
  queryAllByRole(role: string, options?: AccessibleRoleOptions): TestElement[];
  findByRole(role: string, options?: AccessibleRoleOptions, waitForOptions?: WaitForOptions): Promise<TestElement>;
  findAllByRole(role: string, options?: AccessibleRoleOptions, waitForOptions?: WaitForOptions): Promise<TestElement[]>;
  /** The element's node in the tree, or undefined when screen readers do not read it (left out, hidden). */
  node(target: Target): ScreenReaderNode | undefined;
  /** The whole tree, with which node has focus. */
  tree(): Promise<ScreenReaderNode | undefined>;
  /** The tree as an outline: `role "name" = value [states]`, one node a line. */
  print(): Promise<string>;
}

export interface RenderResult extends Queries {
  readonly app: HeadlessApp;
  /** The root element: the Window. */
  readonly container: TestElement;
  readonly fireEvent: FireEvent;
  /** The compiled scene tree as the app last sent it (no layout). */
  scene(): SceneNode;
  /** The element with this node id, or undefined. */
  element(id: string): TestElement | undefined;
  /** Every element in document order. */
  elements(): TestElement[];
  /** The tree as indented text, as printed under a failed query. */
  debug(): string;
  /** Renders again: the same view, or `ui` in its place. Component state in your own variables stays. */
  rerender(ui?: VNode | (() => VNode)): Promise<void>;
  /** Closes the app, one that `keepRunning` keeps too. `cleanup()` unmounts every render still open. */
  unmount(): void;
  /** Waits until layout feedback and re-renders stop. */
  settle(): Promise<void>;
  /** Layout box of an element from the native tree, or undefined when it is not laid out. */
  box(target: Target): Promise<NodeBox | undefined>;
  /** The open built-in edit menu (its items, whether each is enabled, where it is), or null. */
  editMenu(): Promise<EditMenuSnapshot | null>;
  /** The selection handles and floating toolbar of text a finger pressed, or null. */
  touchSelection(): Promise<TouchSelectionSnapshot | null>;
  /** The current frame as PNG bytes. */
  snapshot(): Uint8Array;
  /** The current frame as RGBA pixels. */
  pixels(): RgbaImage;
  /**
   * Moves time on and settles: the fake clock when the render runs on one (`installClock`), which
   * fires timers too; else the manual motion clock (transitions, spinners).
   */
  advance(milliseconds: number): Promise<void>;
  /** What screen readers were asked to say, in order: `app.announce`, and the new content of live regions (with their `id`). */
  announcements(): readonly Announcement[];
  /** The accessibility tree and its queries (roles as native gives them to screen readers). */
  readonly accessibility: AccessibilityQueries;
  /** The element with keyboard focus, or null. */
  focused(): Promise<TestElement | null>;
  /** Changes the system or the window as a user would (dark mode, reduced motion, locale, size…), with the events a window gets. */
  setEnvironment(change: EnvironmentChange): Promise<void>;
}

/** The system clipboard of headless renders: Copy, Cut and Paste in their fields and `app.clipboard` use it. `cleanup()` empties it. */
export const clipboard = headlessClipboard;

const mounted = new Set<RenderResult>();
const owners = new WeakMap<TestElement, RenderResult>();

function asView(ui: VNode | (() => VNode)): () => VNode {
  return typeof ui === "function" ? ui : () => ui;
}

interface Indexed {
  version: number;
  nodes: Map<string, SceneNode>;
  parents: Map<string, string | undefined>;
  children: Map<string, string[]>;
  order: string[];
  /** Some node is a live region (announcements then need the accessibility tree). */
  live: boolean;
}

function indexScene(root: SceneNode | undefined, version: number): Indexed {
  const index: Indexed = { version, nodes: new Map(), parents: new Map(), children: new Map(), order: [], live: false };
  const walk = (node: SceneNode, parent: string | undefined) => {
    if (!index.live && isLiveRegion(node)) index.live = true;
    index.nodes.set(node.id, node);
    index.parents.set(node.id, parent);
    index.children.set(node.id, node.children.map((child) => child.id));
    index.order.push(node.id);
    for (const child of node.children) walk(child, node.id);
  };
  if (root) walk(root, undefined);
  return index;
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

const settleAll = async () => {
  await Promise.all([...mounted].map((result) => result.settle()));
};
setRenderSettler(settleAll);
setRenderRetimer((shift) => {
  for (const result of mounted) result.app.bridge.retime(shift);
});

/**
 * Retries `callback` until it stops throwing (and settles every open render before each try), then
 * returns its value. Throws its last error after `timeout` ms. With a fake clock installed, the
 * clock advances `interval` between tries instead of real time passing.
 */
export async function waitFor<T>(callback: () => T | Promise<T>, options: WaitForOptions = {}): Promise<T> {
  const timeout = options.timeout ?? 1000;
  const interval = options.interval ?? 10;
  const deadline = performance.now() + timeout;
  for (;;) {
    await settleAll();
    try {
      return await callback();
    } catch (error) {
      if (performance.now() >= deadline) {
        if (error instanceof Error) error.message = `waitFor timed out after ${timeout}ms: ${error.message}`;
        throw error;
      }
    }
    const clock = currentClock();
    if (clock) await clock.advance(interval);
    else await sleep(interval);
  }
}

/** What the system's look is made of, of a `TestEnvironment`. */
function appearanceOf(change: TestEnvironment): SimulatedSystemAppearance | undefined {
  const { colorScheme, accentColor, highContrast, forcedColors } = change;
  const out: SimulatedSystemAppearance = {
    ...(colorScheme !== undefined ? { colorScheme } : {}), ...(accentColor !== undefined ? { accentColor } : {}),
    ...(highContrast !== undefined ? { highContrast } : {}), ...(forcedColors !== undefined ? { forcedColors } : {}),
  };
  return Object.keys(out).length ? out : undefined;
}

/** What the system's settings are made of, of a `TestEnvironment`. */
function settingsOf(change: TestEnvironment): SimulatedEnvironment | undefined {
  const { fontScale, reducedMotion, pointer } = change;
  const out: SimulatedEnvironment = {
    ...(fontScale !== undefined ? { fontScale } : {}), ...(reducedMotion !== undefined ? { reducedMotion } : {}), ...(pointer !== undefined ? { pointer } : {}),
  };
  return Object.keys(out).length ? out : undefined;
}

/** A locale given as a BCP 47 tag: its languages, formats and region (`ar-EG`: Egypt). */
function localeOf(locale: string | SimulatedLocale): SimulatedLocale {
  if (typeof locale !== "string") return locale;
  const region = /-([A-Z]{2}|\d{3})(?=-|$)/.exec(locale)?.[1] ?? null;
  return { languages: [locale], formatLocale: locale, region };
}

/** `process.platform` as the process had it before a render's `platform` changed it. */
let restorePlatform: (() => void) | undefined;

function setPlatform(platform: string): void {
  if (!restorePlatform) {
    const own = Object.getOwnPropertyDescriptor(process, "platform");
    restorePlatform = () => {
      if (own) Object.defineProperty(process, "platform", own);
      else delete (process as { platform?: string }).platform;
    };
  }
  Object.defineProperty(process, "platform", { value: platform, configurable: true, enumerable: true, writable: false });
}

/** Waits until `callback` throws or returns `null`/`undefined`/`false`/an empty array: the element went away. */
export async function waitForElementToBeRemoved(callback: () => unknown, options?: WaitForOptions): Promise<void> {
  await waitFor(() => {
    let value: unknown;
    try {
      value = callback();
    } catch {
      return;
    }
    if (value instanceof TestElement && !value.isConnected) return;
    if (value === null || value === undefined || value === false || (Array.isArray(value) && value.length === 0)) return;
    throw new Error(`Still present: ${String(value)}`);
  }, options);
}

const KEY_TOKEN = /\{([^{}]+)\}/g;

/**
 * Renders `ui` on the headless WebAssembly runtime (no window, no GPU) and returns queries over
 * its compiled scene tree, input that goes through the same native event dispatch as a window,
 * and pixel snapshots. A view that is not a `Window` is wrapped in one (640×480 by default).
 */
export async function render(ui: VNode | (() => VNode), options: RenderOptions = {}): Promise<RenderResult> {
  const { theme, environment: initial = {}, systemAppearance, ...appOptions } = options;
  let view = asView(ui);
  // The environment's theme and direction apply to the view's own Window too; `theme` only to the wrapping one.
  let windowTheme = initial.theme;
  let direction = initial.direction;
  const root = () => {
    const node = view();
    if (node.type === Window) {
      if (!windowTheme && !direction) return node;
      const props = node.props as { style?: object };
      return { ...node, props: { ...props, ...(windowTheme ? { theme: windowTheme } : {}), ...(direction ? { style: { textDirection: direction, ...props.style } } : {}) } };
    }
    const shownTheme = windowTheme ?? theme;
    return jsx(Window, {
      width: options.width ?? 640, height: options.height ?? 480, ...(shownTheme ? { theme: shownTheme } : {}),
      ...(direction ? { style: { textDirection: direction } } : {}), children: node,
    });
  };
  if (initial.platform) setPlatform(initial.platform);
  // Made with a fake clock installed, the render runs on it: its frames and motion step as it advances.
  const fakeClock = appOptions.clock === undefined ? currentClock() : undefined;
  const appearance = appearanceOf(initial);
  const settings = settingsOf(initial);
  const app = await createHeadlessApp(root, {
    ...appOptions,
    ...(fakeClock ? { clock: "realtime" as const } : {}),
    ...(systemAppearance || appearance ? { systemAppearance: { ...systemAppearance, ...appearance } } : {}),
    ...(settings ? { environment: settings } : {}),
    ...(initial.locale !== undefined ? { locale: localeOf(initial.locale) } : {}),
  });
  const bridge = app.bridge;
  let index = indexScene(bridge.scene(), bridge.sceneVersion);
  let closed = false;
  const elementCache = new Map<string, TestElement>();

  const current = (): Indexed => {
    if (index.version !== bridge.sceneVersion) index = indexScene(bridge.scene(), bridge.sceneVersion);
    return index;
  };
  const host: ElementHost = {
    node: (id) => current().nodes.get(id),
    parentId: (id) => current().parents.get(id),
    childIds: (id) => current().children.get(id) ?? [],
    element: (id) => {
      let element = elementCache.get(id);
      if (!element) {
        elementCache.set(id, (element = new TestElement(host, id)));
        owners.set(element, result);
      }
      return element;
    },
  };
  const elements = () => current().order.map((id) => host.element(id));
  const debug = () => printTree(elements()[0]);

  // What screen readers read: built again when the scene changed.
  const accessibilityHost = {
    root: () => elements()[0],
    element: (id: string) => (current().nodes.has(id) ? host.element(id) : undefined),
    title: () => bridge.windowTitle,
  };
  let built: { version: number; tree: ReturnType<typeof buildAccessibilityTree>; byId: Map<string, ScreenReaderNode> } | undefined;
  const screenReader = () => {
    const version = bridge.sceneVersion;
    if (built?.version !== version) {
      const tree = buildAccessibilityTree(accessibilityHost);
      built = { version, tree, byId: new Map(tree.nodes.map((node) => [node.element.id, node])) };
    }
    return built;
  };
  // Announcements in the order they were seen: `app.announce`'s, then live regions whose content changed.
  const spoken: Announcement[] = [];
  let announcedSeen = 0;
  let liveTexts: Map<string, string> | undefined;
  let liveVersion = -1;
  const syncSpoken = () => {
    if (closed) return;
    const announced = bridge.announcements();
    for (; announcedSeen < announced.length; announcedSeen++) spoken.push({ ...announced[announcedSeen]! });
    if (liveVersion === bridge.sceneVersion) return;
    liveVersion = bridge.sceneVersion;
    const regions = current().live ? liveRegionTexts(screenReader().tree.nodes) : new Map<string, never>();
    if (liveTexts) {
      for (const [id, { text, politeness }] of regions) if (text && liveTexts.get(id) !== text) spoken.push({ text, politeness, id });
    }
    liveTexts = new Map([...regions].map(([id, { text }]) => [id, text]));
  };

  const settle = async () => {
    if (closed) return;
    await app.settle();
    syncSpoken();
  };
  const resolve = (target: Target): TestElement => {
    if (typeof target !== "string") return target;
    if (!current().nodes.has(target)) throw new Error(`No node with id ${JSON.stringify(target)}\n\n${debug()}`);
    return host.element(target);
  };
  const box = async (target: Target) => {
    const id = resolve(target).id;
    return (await app.inspect()).nodes.find((node) => node.id === id);
  };
  const editMenu = async () => (await app.inspect()).editMenu ?? null;
  const touchSelection = async () => (await app.inspect()).touchSelection ?? null;
  const centre = async (target: Target) => {
    const snapshot = await box(target);
    // Mid `layout` move, the box is where it is painted: where a user would click it.
    const found = snapshot?.animatedBox ?? snapshot;
    if (!found || found.width <= 0 || found.height <= 0) return undefined;
    return { x: found.x + found.width / 2, y: found.y + found.height / 2 };
  };
  const touchPoint = async (target: Target | Point, what: string): Promise<Point> => {
    if (typeof target === "object" && !(target instanceof TestElement)) return target;
    const point = await centre(target);
    if (!point) throw new Error(`${resolve(target)} is not laid out: nothing to ${what}`);
    return point;
  };
  const input = (command: Parameters<HeadlessApp["debug"]>[0]) => app.debug(command);
  const dragPoint = async (target: Target, dragOptions: SystemDragOptions) => {
    const found = await box(target);
    if (!found || found.width <= 0 || found.height <= 0) throw new Error(`${resolve(target)} is not laid out: nothing to drag over`);
    const { offset } = dragOptions;
    return offset ? { x: found.x + offset.x, y: found.y + offset.y } : { x: found.x + found.width / 2, y: found.y + found.height / 2 };
  };
  const pointAt = async (place: Target | Point, what: string): Promise<Point> => {
    if (typeof place === "object" && !(place instanceof TestElement)) return place;
    const point = await centre(place);
    if (!point) throw new Error(`${resolve(place)} is not laid out: nothing to ${what}`);
    return point;
  };
  const pointer = (options: PointerOptions) => (options.pointerType && options.pointerType !== "mouse" ? { pointerType: options.pointerType } : {});
  const focus = (target: Target | undefined) => {
    if (target !== undefined) app.focus(resolve(target).id);
  };
  const press = async (chordText: string, pressOptions: ChordOptions) => {
    const chord = parseChord(chordText, pressOptions);
    const { modifiers } = chord;
    const snapshot = await app.inspect();
    const focusedNode = snapshot.focused ? current().nodes.get(snapshot.focused) : undefined;
    const mac = process.platform === "darwin";
    const keyboard = (phase: "down" | "up") => {
      if (bridge.keyboardEvents) {
        bridge.emit({
          type: "keyboard", phase, id: snapshot.focused ?? null, key: domKey(chord), code: chord.code, repeat: false,
          ctrlKey: modifiers.ctrl, altKey: modifiers.alt, shiftKey: modifiers.shift, metaKey: modifiers.meta,
        });
      }
    };
    keyboard("down");
    // As a desktop window: the clipboard keys first, then the app's shortcut, then what the focused node does.
    const command = chord.fallback ?? chord.shortcut;
    const clip = clipboardKey(command, modifiers);
    if (clip) input({ type: "input", action: "key", text: clip });
    const field = focusedNode?.kind === "input" || focusedNode?.kind === "textarea";
    let taken = false;
    if (!snapshot.editMenu && !(field && !focusedNode?.readOnly && fieldKeepsKey(command, modifiers))) {
      const shortcut = shortcutName(chord.shortcut, modifiers);
      const fallback = chord.fallback === undefined ? undefined : shortcutName(chord.fallback, modifiers);
      const modal = activeModal(elements()) !== undefined;
      bridge.emit({ type: "shortcut", shortcut, ...(fallback !== undefined && fallback !== shortcut ? { fallback } : {}), ...(modal ? { modal } : {}) });
      const hotkeys = bridge.hotkeys();
      const hotkey = hotkeys.get(shortcut) ?? (fallback === undefined ? undefined : hotkeys.get(fallback));
      taken = hotkey !== undefined && (hotkey.whileModal || !modal);
    }
    if (!taken) {
      if (command === "Escape") input({ type: "input", action: "key", text: "Escape" });
      const name = treeKeyName(command, modifiers, mac);
      if (name !== undefined) input({ type: "input", action: "key", text: name });
      // Alt with a key is a menu's access key outside macOS and Android: it types only into a text field.
      const accessKey = modifiers.alt && !mac && (process.platform as string) !== "android";
      if (chord.text !== undefined && !modifiers.ctrl && !modifiers.meta && (name === undefined || name === "Space" || name === "ShiftSpace") && (!accessKey || field)) {
        input({ type: "input", action: "text", text: chord.text });
      }
    }
    keyboard("up");
    await settle();
  };
  const typeText = (text: string) => {
    let last = 0;
    for (const match of text.matchAll(KEY_TOKEN)) {
      if (match.index > last) input({ type: "input", action: "text", text: text.slice(last, match.index) });
      input({ type: "input", action: "key", text: match[1]! });
      last = match.index + match[0].length;
    }
    if (last < text.length) input({ type: "input", action: "text", text: text.slice(last) });
  };

  const fireEvent: FireEvent = {
    async click(target, clickOptions = {}) {
      const element = resolve(target);
      const point = clickOptions.via === "event" ? undefined : await centre(element);
      if (point) {
        input({ type: "input", action: "move", ...point });
        // A click of its own: one right after another is no double click.
        input({ type: "input", action: "down", clickCount: 1 });
        input({ type: "input", action: "up" });
      } else {
        if (clickOptions.via !== "event" && element.disabled) throw new Error(`${element} is disabled and not laid out`);
        bridge.emit({ type: "click", id: element.id });
      }
      await settle();
    },
    async doubleClick(target) {
      const point = await centre(target);
      if (!point) throw new Error(`${resolve(target)} is not laid out: nothing to double-click`);
      input({ type: "input", action: "move", ...point });
      for (const clickCount of [1, 2]) {
        input({ type: "input", action: "down", clickCount });
        input({ type: "input", action: "up" });
      }
      await settle();
    },
    async hover(target) {
      const point = await centre(target);
      if (!point) throw new Error(`${resolve(target)} is not laid out: nothing to hover`);
      input({ type: "input", action: "move", ...point });
      await settle();
    },
    async type(target, text, typeOptions = {}) {
      const element = resolve(target);
      app.focus(element.id);
      if (typeOptions.clear) {
        input({ type: "input", action: "key", text: "SelectAll" });
        input({ type: "input", action: "key", text: "Backspace" });
      }
      typeText(text);
      await settle();
    },
    async clear(target) {
      app.focus(resolve(target).id);
      input({ type: "input", action: "key", text: "SelectAll" });
      input({ type: "input", action: "key", text: "Backspace" });
      await settle();
    },
    async key(key, target) {
      if (!key) throw new TypeError("fireEvent.key needs a key");
      if (target !== undefined) app.focus(resolve(target).id);
      input({ type: "input", action: "key", text: key });
      await settle();
    },
    async scroll(target, scrollOptions) {
      const point = await centre(target);
      if (!point) throw new Error(`${resolve(target)} is not laid out: nothing to scroll`);
      const wheel = typeof scrollOptions === "number" ? { deltaY: scrollOptions } : scrollOptions;
      input({ type: "input", action: "move", ...point });
      input({ type: "input", action: "wheel", ...wheel });
      await settle();
    },
    async contextMenu(target, menuOptions = {}) {
      const element = resolve(target);
      if (menuOptions.via === "keyboard") {
        app.focus(element.id);
        input({ type: "input", action: "key", text: "ContextMenu" });
      } else {
        const point = await centre(element);
        if (!point) throw new Error(`${element} is not laid out: nothing to open a context menu on`);
        input({ type: "input", action: "move", ...point });
        input({ type: "input", action: "down", button: 2 });
        input({ type: "input", action: "up", button: 2 });
      }
      await settle();
    },
    async chooseMenuItem(action) {
      const menu = await editMenu();
      if (!menu) throw new Error("No edit menu is open");
      const item = menu.items.find((entry) => entry.action === action);
      if (!item?.enabled) throw new Error(`The edit menu's ${action} is ${item ? "disabled" : "missing"}`);
      input({ type: "input", action: "menu", text: action });
      await settle();
    },
    async dragOver(target, data, dragOptions = {}) {
      const point = await dragPoint(target, dragOptions);
      input(systemDragInput("dragOver", point, data, dragOptions.effects));
      await settle();
    },
    async drop(target, data, dragOptions = {}) {
      const point = await dragPoint(target, dragOptions);
      input(systemDragInput("drop", point, data, dragOptions.effects));
      await settle();
    },
    async dragLeave(target) {
      resolve(target);
      input(systemDragInput("dragLeave", { x: 0, y: 0 }));
      await settle();
    },
    async tap(target) {
      const point = await touchPoint(target, "tap");
      input({ type: "input", action: "move", pointerType: "touch", ...point });
      // A tap of its own: one right after another is no double tap.
      input({ type: "input", action: "down", pointerType: "touch", clickCount: 1 });
      input({ type: "input", action: "up", pointerType: "touch" });
      await settle();
    },
    async longPress(target) {
      const point = await touchPoint(target, "long-press");
      input({ type: "input", action: "move", pointerType: "touch", ...point });
      input({ type: "input", action: "down", pointerType: "touch", clickCount: 1, longPress: true });
      input({ type: "input", action: "up", pointerType: "touch" });
      await settle();
    },
    async touchDrag(from, to, dragOptions = {}) {
      const start = await touchPoint(from, "drag");
      input({ type: "input", action: "move", pointerType: "touch", ...start });
      input({ type: "input", action: "down", pointerType: "touch", clickCount: 1, ...(dragOptions.longPress ? { longPress: true } : {}) });
      input({ type: "input", action: "move", pointerType: "touch", x: to.x, y: to.y });
      input({ type: "input", action: "up", pointerType: "touch" });
      await settle();
    },
    async native(event) {
      bridge.emit(event);
      await settle();
    },
    async windowFocus(focused) {
      bridge.setWindowFocused(focused);
      await settle();
    },
    async systemAppearance(change) {
      bridge.setSystemAppearance(change);
      await settle();
    },
    async accessibleAction(target, nodeId, action, value) {
      const element = resolve(target);
      // The node, and whether it or a virtual node holding it is `aria-disabled`.
      const find = (nodes: readonly AccessibleNode[], held: boolean): [AccessibleNode, boolean] | undefined => {
        for (const node of nodes) {
          const disabled = held || node.disabled === true;
          if (node.id === nodeId) return [node, disabled];
          const inner = find(node.children ?? [], disabled);
          if (inner) return inner;
        }
        return undefined;
      };
      const found = find(element.accessibleNodes, false);
      if (!found) throw new Error(`${element} has no accessible node ${JSON.stringify(nodeId)}`);
      const [node, ariaDisabled] = found;
      if (!node.actions?.includes(action)) throw new Error(`Accessible node ${JSON.stringify(nodeId)} of ${element} does not take ${action}`);
      // As native: a disabled or inert element's nodes take no action; `aria-disabled` ones (or an
      // `aria-disabled` element's) may take focus and be scrolled to, not be operated.
      const off = element.closest((each) => each.node.disabled === true || each.node.inert === true) !== undefined
        || ((ariaDisabled || element.closest((each) => each.node.aria?.disabled === true) !== undefined) && action !== "focus" && action !== "scrollIntoView");
      if (off) throw new Error(`Accessible node ${JSON.stringify(nodeId)} of ${element} is disabled`);
      bridge.emit(value === undefined ? { type: "accessibleAction", id: element.id, node: nodeId, action } : { type: "accessibleAction", id: element.id, node: nodeId, action, value });
      await settle();
    },
    async pointerDown(place, pointerOptions = {}) {
      const point = await pointAt(place, "press");
      input({ type: "input", action: "move", ...pointer(pointerOptions), ...point });
      input({ type: "input", action: "down", button: pointerOptions.button ?? 0, ...pointer(pointerOptions), ...(pointerOptions.clickCount !== undefined ? { clickCount: pointerOptions.clickCount } : {}) });
      await settle();
    },
    async pointerMove(place, pointerOptions = {}) {
      const point = await pointAt(place, "move over");
      input({ type: "input", action: "move", ...pointer(pointerOptions), ...point });
      await settle();
    },
    async pointerUp(place, pointerOptions = {}) {
      if (place !== undefined) input({ type: "input", action: "move", ...pointer(pointerOptions), ...(await pointAt(place, "release over")) });
      input({ type: "input", action: "up", button: pointerOptions.button ?? 0, ...pointer(pointerOptions) });
      await settle();
    },
    async drag(from, to, dragOptions = {}) {
      const start = await pointAt(from, "drag");
      const end = await pointAt(to, "drag to");
      const steps = Math.max(1, Math.floor(dragOptions.steps ?? 8));
      const button = dragOptions.button ?? 0;
      input({ type: "input", action: "move", ...pointer(dragOptions), ...start });
      input({ type: "input", action: "down", button, clickCount: 1, ...pointer(dragOptions) });
      for (let step = 1; step <= steps; step++) {
        input({ type: "input", action: "move", ...pointer(dragOptions), x: start.x + ((end.x - start.x) * step) / steps, y: start.y + ((end.y - start.y) * step) / steps });
        // Each move reaches the app before the next, as moves a frame apart do.
        await settle();
      }
      input({ type: "input", action: "up", button, ...pointer(dragOptions) });
      await settle();
    },
    async unhover() {
      input({ type: "input", action: "move", x: -1, y: -1 });
      await settle();
    },
    async scrollGesture(target, delta, gestureOptions = {}) {
      const point = await pointAt(target, "scroll");
      const steps = Math.max(1, Math.floor(gestureOptions.steps ?? 4));
      const deltaX = (delta.deltaX ?? 0) / steps;
      const deltaY = (delta.deltaY ?? 0) / steps;
      input({ type: "input", action: "move", ...point });
      for (let step = 0; step < steps; step++) {
        input({ type: "input", action: "scroll", phase: step === 0 ? "start" : "move", deltaX, deltaY });
        await settle();
      }
      input({ type: "input", action: "scroll", phase: "end", deltaX: 0, deltaY: 0 });
      await settle();
    },
    async pinch(place, scale, gestureOptions = {}) {
      if (!(scale > 0) || !Number.isFinite(scale)) throw new RangeError("pinch takes a finite scale above 0");
      const point = await pointAt(place, "pinch");
      const steps = Math.max(1, Math.floor(gestureOptions.steps ?? 4));
      // Native multiplies the scale by 1 + delta at each step.
      const delta = scale ** (1 / steps) - 1;
      input({ type: "input", action: "move", pointerType: "touch", ...point });
      input({ type: "input", action: "pinch", phase: "start", delta: 0 });
      for (let step = 0; step < steps; step++) {
        input({ type: "input", action: "pinch", phase: "move", delta });
        await settle();
      }
      input({ type: "input", action: "pinch", phase: "end", delta: 0 });
      await settle();
    },
    async press(chordText, target, chordOptions = {}) {
      focus(target);
      await press(chordText, chordOptions);
    },
    tab: (tabOptions = {}) => press(tabOptions.shift ? "Shift+Tab" : "Tab", {}),
    async compose(target, preedit, composeOptions = {}) {
      focus(target);
      const texts = typeof preedit === "string" ? [preedit] : preedit;
      for (const text of texts) {
        input({ type: "input", action: "imePreedit", text });
        await settle();
      }
      const commit = composeOptions.commit ?? texts.at(-1) ?? "";
      if (commit !== false) input({ type: "input", action: "imeCommit", text: commit });
      await settle();
    },
    async copy(target) {
      focus(target);
      input({ type: "input", action: "key", text: "Copy" });
      await settle();
    },
    async cut(target) {
      focus(target);
      input({ type: "input", action: "key", text: "Cut" });
      await settle();
    },
    async paste(target, text) {
      if (text !== undefined) headlessClipboard.write({ text });
      focus(target);
      input({ type: "input", action: "key", text: "Paste" });
      await settle();
    },
  };

  const queries = bindQueries({ elements, debug, waitFor });
  const nodeOf = (element: TestElement) => screenReader().byId.get(element.id);
  const accessibility: AccessibilityQueries = {
    ...(bindKind({
      // Only what screen readers read: the nodes of the accessibility tree.
      elements: () => screenReader().tree.nodes.map((node) => node.element),
      debug: () => printAccessibilityTree(screenReader().tree.root),
      waitFor,
    }, "Role", accessibleRoleQuery(nodeOf)) as unknown as Omit<AccessibilityQueries, "node" | "tree" | "print">),
    node: (target) => nodeOf(resolve(target)),
    async tree() {
      return buildAccessibilityTree(accessibilityHost, (await app.inspect()).focused ?? undefined).root;
    },
    async print() {
      return printAccessibilityTree(await accessibility.tree());
    },
  };
  const result: RenderResult = {
    ...queries,
    app,
    get container() {
      return host.element(current().order[0]!);
    },
    fireEvent,
    scene: () => {
      const scene = bridge.scene();
      if (!scene) throw new Error("The app has not rendered");
      return scene;
    },
    element: (id) => (current().nodes.has(id) ? host.element(id) : undefined),
    elements,
    debug,
    async rerender(next) {
      if (next !== undefined) view = asView(next);
      app.update();
      app.flush();
      await settle();
    },
    unmount() {
      if (closed) return;
      closed = true;
      mounted.delete(result);
      app.close();
      // Under keepRunning closing the window leaves the app running: it ends with the render, as with its process.
      bridge.send({ type: "quit" });
    },
    settle,
    box,
    editMenu,
    touchSelection,
    snapshot: () => app.png(),
    pixels: () => app.pixels(),
    async advance(milliseconds) {
      if (fakeClock && currentClock() === fakeClock) return fakeClock.advance(milliseconds);
      await app.advanceMotion(milliseconds);
      await settle();
    },
    announcements() {
      syncSpoken();
      return spoken;
    },
    accessibility,
    async focused() {
      const id = (await app.inspect()).focused;
      return id && current().nodes.has(id) ? host.element(id) : null;
    },
    async setEnvironment(change) {
      const appearance = appearanceOf(change);
      if (appearance) bridge.setSystemAppearance(appearance);
      const changed = settingsOf(change);
      if (changed) bridge.setEnvironment(changed);
      if (change.locale !== undefined) bridge.setLocale(localeOf(change.locale));
      if (change.platform !== undefined) setPlatform(change.platform);
      if (change.theme !== undefined) windowTheme = change.theme;
      if (change.direction !== undefined) direction = change.direction;
      if (change.platform !== undefined || change.theme !== undefined || change.direction !== undefined) app.update();
      const { width, height, scale } = change;
      if (width !== undefined || height !== undefined || scale !== undefined) {
        bridge.resize({ ...(width !== undefined ? { width } : {}), ...(height !== undefined ? { height } : {}), ...(scale !== undefined ? { scale } : {}) });
      }
      await settle();
    },
  };
  syncSpoken();
  mounted.add(result);
  return result;
}

/** Queries limited to an element and its descendants. */
export function within(element: TestElement): Queries {
  return bindQueries({
    elements: () => (element.isConnected ? [element, ...element.descendants()] : []),
    debug: () => (element.isConnected ? printTree(element) : String(element)),
    waitFor,
  });
}

function ownerOf(target: Target): RenderResult {
  const owner = typeof target === "string" ? [...mounted].at(-1) : owners.get(target);
  if (!owner) throw new Error("fireEvent: the element does not belong to an open render");
  return owner;
}

/** Input on the render an element belongs to (a string id targets the latest render). */
export const fireEvent: FireEvent = {
  click: (target, options) => ownerOf(target).fireEvent.click(target, options),
  doubleClick: (target) => ownerOf(target).fireEvent.doubleClick(target),
  hover: (target) => ownerOf(target).fireEvent.hover(target),
  type: (target, text, options) => ownerOf(target).fireEvent.type(target, text, options),
  clear: (target) => ownerOf(target).fireEvent.clear(target),
  key: (key, target) => (target === undefined ? latest() : ownerOf(target)).fireEvent.key(key, target),
  scroll: (target, options) => ownerOf(target).fireEvent.scroll(target, options),
  contextMenu: (target, options) => ownerOf(target).fireEvent.contextMenu(target, options),
  chooseMenuItem: (action) => latest().fireEvent.chooseMenuItem(action),
  dragOver: (target, data, options) => ownerOf(target).fireEvent.dragOver(target, data, options),
  drop: (target, data, options) => ownerOf(target).fireEvent.drop(target, data, options),
  dragLeave: (target) => ownerOf(target).fireEvent.dragLeave(target),
  tap: (target) => ownerOfPlace(target).fireEvent.tap(target),
  longPress: (target) => ownerOfPlace(target).fireEvent.longPress(target),
  touchDrag: (from, to, options) => ownerOfPlace(from).fireEvent.touchDrag(from, to, options),
  native: (event) => latest().fireEvent.native(event),
  windowFocus: (focused) => latest().fireEvent.windowFocus(focused),
  systemAppearance: (change) => latest().fireEvent.systemAppearance(change),
  accessibleAction: (target, node, action, value) => ownerOf(target).fireEvent.accessibleAction(target, node, action, value),
  pointerDown: (place, options) => ownerOfPlace(place).fireEvent.pointerDown(place, options),
  pointerMove: (place, options) => ownerOfPlace(place).fireEvent.pointerMove(place, options),
  pointerUp: (place, options) => (place === undefined ? latest() : ownerOfPlace(place)).fireEvent.pointerUp(place, options),
  drag: (from, to, options) => ownerOfPlace(from).fireEvent.drag(from, to, options),
  unhover: () => latest().fireEvent.unhover(),
  scrollGesture: (target, delta, options) => ownerOf(target).fireEvent.scrollGesture(target, delta, options),
  pinch: (place, scale, options) => ownerOfPlace(place).fireEvent.pinch(place, scale, options),
  press: (chord, target, options) => (target === undefined ? latest() : ownerOf(target)).fireEvent.press(chord, target, options),
  tab: (options) => latest().fireEvent.tab(options),
  compose: (target, preedit, options) => ownerOf(target).fireEvent.compose(target, preedit, options),
  copy: (target) => (target === undefined ? latest() : ownerOf(target)).fireEvent.copy(target),
  cut: (target) => (target === undefined ? latest() : ownerOf(target)).fireEvent.cut(target),
  paste: (target, text) => (target === undefined ? latest() : ownerOf(target)).fireEvent.paste(target, text),
};

/** The render input at `place` goes to: a point is the latest render's. */
function ownerOfPlace(place: Target | Point): RenderResult {
  return typeof place === "object" && !(place instanceof TestElement) ? latest() : ownerOf(place);
}

function latest(): RenderResult {
  const last = [...mounted].at(-1);
  if (!last) throw new Error("fireEvent: nothing is rendered");
  return last;
}

/**
 * Unmounts every render still open, uninstalls the fake clock, puts `process.platform` back and
 * empties the clipboard. Call it in `afterEach`.
 */
export function cleanup(): void {
  for (const result of [...mounted]) result.unmount();
  currentClock()?.uninstall();
  restorePlatform?.();
  restorePlatform = undefined;
  headlessClipboard.reset();
}

/** The tree under `element` as indented text. */
export function printTree(element: TestElement | undefined, maxLines = 200): string {
  if (!element) return "(empty tree)";
  const lines: string[] = [];
  const walk = (current: TestElement, depth: number) => {
    if (lines.length >= maxLines) return;
    lines.push(`${"  ".repeat(depth)}${current}`);
    for (const child of current.children) walk(child, depth + 1);
  };
  walk(element, 0);
  if (lines.length >= maxLines) lines.push("…");
  return lines.join("\n");
}

export interface MatchImageOptions extends ImageSnapshotOptions {}

/**
 * Compares the render's current frame (or an image) with the PNG at `file`. A missing file is
 * written (on CI it fails); a mismatch past `maxDifferenceRatio` (share of pixels, default 0)
 * — counting only channel deltas above `threshold` — writes `<file>.actual.png` and throws.
 * `TARVE_UPDATE_SNAPSHOTS=1` rewrites the stored images.
 */
export async function toMatchImageSnapshot(source: RenderResult | RgbaImage, file: string, options: MatchImageOptions = {}): Promise<PixelComparison | undefined> {
  if ("settle" in source) await source.settle();
  const image = "pixels" in source && typeof source.pixels === "function" ? source.pixels() : (source as RgbaImage);
  return matchImageSnapshot(image, file, options);
}

/**
 * Matchers for `expect.extend(tarveMatchers)`: `await expect(view).toMatchImageSnapshot(file, options)`.
 */
export const tarveMatchers = {
  async toMatchImageSnapshot(received: unknown, file: string, options?: MatchImageOptions) {
    try {
      await toMatchImageSnapshot(received as RenderResult | RgbaImage, file, options);
      return { pass: true, message: () => `expected the image not to match ${file}` };
    } catch (error) {
      return { pass: false, message: () => (error instanceof Error ? error.message : String(error)) };
    }
  },
};
