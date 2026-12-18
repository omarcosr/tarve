/**
 * The window and system the UI renders for: its content size and orientation, the pointer
 * (a finger or a mouse), the system text size, whether to animate, and what covers the window's
 * edges (Android's system bars, display cutout and keyboard: `safeArea`). `viewport()` inside a
 * view re-renders it when any of them changes; the `portrait`/`landscape`,
 * `pointerCoarse`/`pointerFine` and `motionReduce`/`motionSafe` style variants fold the same values.
 * `systemAppearance()` is the system's look (light or dark, accent colour, contrast), which the
 * `"system"` window theme, the `accent` token and the `contrastMore`/`forcedColors` variants follow.
 * On Linux the contrast setting comes from the XDG desktop portal, asked only once the app uses one
 * of these: until then the built-in focus rings and borders do not adapt to it.
 */
import type { EdgeInsets, NativeSystemAppearance, SystemColors } from "./protocol";

export type { EdgeInsets } from "./protocol";
export type ViewportOrientation = "portrait" | "landscape";

/** What covers the window's edges, each part on its own (CSS px). */
export interface ViewportInsets {
  /** The status and navigation bars (zero while hidden). */
  systemBars: EdgeInsets;
  /** The camera cutout or notch. */
  displayCutout: EdgeInsets;
  /** The soft keyboard (IME), while it is up. */
  keyboard: EdgeInsets;
}
export type ViewportPointer = "coarse" | "fine";
export type ColorScheme = "light" | "dark";

export interface Viewport {
  /** The window's content width (CSS px) — on Android, the area between the system bars. */
  width: number;
  height: number;
  orientation: ViewportOrientation;
  /** `coarse` for a finger (Android), `fine` for a mouse: CSS `pointer`. */
  pointer: ViewportPointer;
  /** The system text size (Android's font size setting); the runtime already scales text by it. */
  fontScale: number;
  /** The system asks for no animation; the runtime already skips style transitions. */
  reducedMotion: boolean;
  /**
   * What covers each edge of the window (CSS px): on Android the system bars, the display cutout
   * and the keyboard, each side's largest. The layout keeps the UI inside it, unless
   * `setSystemBars({ edgeToEdge: true })` lays it out under them, for the app to keep clear of
   * this. Zero on desktops, whose windows nothing covers.
   */
  safeArea: EdgeInsets;
  /** The parts of `safeArea`. */
  insets: ViewportInsets;
}

export interface ViewportEnvironment {
  fontScale: number; reducedMotion: boolean; pointer: ViewportPointer;
  /** The system asks for more contrast (CSS `prefers-contrast: more`). */
  highContrast?: boolean;
  /** The palette a forced-colours mode (a Windows high contrast theme) imposes, while one is on. */
  forcedColors?: SystemColors;
}

/** The system's look: `systemAppearance()`. */
export interface SystemAppearance {
  /** The system's light or dark setting. */
  colorScheme: ColorScheme;
  /** The system's accent colour (`#rrggbb`); undefined where it has none. */
  accentColor: string | undefined;
  /** The system asks for more contrast (the `contrastMore` variant, Tailwind `contrast-more:`). */
  highContrast: boolean;
  /** The palette a forced-colours mode imposes, while one is on (the `forcedColors` variant, Tailwind `forced-colors:`). */
  forcedColors: SystemColors | undefined;
}

/** The system's contrast settings: more contrast asked for, the palette a forced-colours mode imposes. */
export interface SystemContrast { highContrast?: boolean; forcedColors?: SystemColors }

/** What the system answers when asked for its look (`tarve_system_appearance`). */
export type SystemAppearanceAnswer = NativeSystemAppearance & SystemContrast;

const android = typeof process !== "undefined" && (process.platform as string) === "android";
let environment: ViewportEnvironment = { fontScale: 1, reducedMotion: false, pointer: android ? "coarse" : "fine" };
/** The colour scheme and accent colour, once asked for (`systemAppearance`). */
let scheme: { colorScheme: ColorScheme; accentColor: string | undefined } | undefined;
/** Asks the system for its look (the app's bridge); asking also has it report changes from then on. */
let appearanceSource: (() => SystemAppearanceAnswer | undefined) | undefined;
/** A colour resolved to the accent or a forced colour (`readSystemColors`): their changes restyle. */
let systemColorsUsed = false;
/** `appearanceEpoch()`. */
let epoch = 0;
const appearanceListeners = new Set<(appearance: SystemAppearance) => void>();
let lastSize: { width: number; height: number } | undefined;

const NO_INSETS: EdgeInsets = Object.freeze({ top: 0, right: 0, bottom: 0, left: 0 });
/** The safe area and the insets apart, as one value to compare. */
const insetsKey = (area: EdgeInsets, insets: ViewportInsets) =>
  [area, insets.systemBars, insets.displayCutout, insets.keyboard].map(edges => `${edges.top},${edges.right},${edges.bottom},${edges.left}`).join("|");
const NO_VIEWPORT_INSETS: ViewportInsets = Object.freeze({ systemBars: NO_INSETS, displayCutout: NO_INSETS, keyboard: NO_INSETS });
/** What covers the window (Android `safeArea` events); zero until one came. */
let safeArea: { safeArea: EdgeInsets; insets: ViewportInsets; key: string } = {
  safeArea: NO_INSETS, insets: NO_VIEWPORT_INSETS, key: insetsKey(NO_INSETS, NO_VIEWPORT_INSETS),
};

interface Reading { size: { width: number; height: number }; sizeRead: boolean; environmentRead: boolean; safeAreaRead: boolean }
let reading: Reading | undefined;
/** Set by the compile in progress: `viewport()` inside a memoized subtree keys it on the size. */
let hook: (() => void) | undefined;

/** Installs the compile's read hook; returns the one it replaces. */
export function setViewportHook(next: (() => void) | undefined): (() => void) | undefined {
  const previous = hook;
  hook = next;
  return previous;
}

/** The screen the native runtime reported before the first layout (Android: `TARVE_VIEWPORT`, `WxH` in dp). */
export function initialViewport(): { width: number; height: number } | undefined {
  const value = typeof process !== "undefined" ? process.env?.TARVE_VIEWPORT : undefined;
  const match = value ? /^(\d+(?:\.\d+)?)x(\d+(?:\.\d+)?)$/.exec(value) : null;
  return match ? { width: Number(match[1]), height: Number(match[2]) } : undefined;
}

/** The current window and system. Inside a view, reading it re-renders the view when they change. */
export function viewport(): Viewport {
  const size = reading?.size ?? lastSize ?? initialViewport() ?? { width: 1120, height: 760 };
  if (reading) { reading.sizeRead = true; reading.environmentRead = true; reading.safeAreaRead = true; }
  hook?.();
  return {
    width: size.width, height: size.height, orientation: size.height > size.width ? "portrait" : "landscape", ...environment,
    safeArea: safeArea.safeArea, insets: safeArea.insets,
  };
}

/** A key that changes whenever the safe area does: views that read `viewport()` render again. */
export function safeAreaKey(): string {
  return safeArea.key;
}

function edgeInsets(value: Partial<EdgeInsets> | undefined): EdgeInsets {
  const side = (inset: unknown) => typeof inset === "number" && Number.isFinite(inset) && inset > 0 ? inset : 0;
  return Object.freeze({ top: side(value?.top), right: side(value?.right), bottom: side(value?.bottom), left: side(value?.left) });
}

/** Applies a native `safeArea` event; true when it changed. */
export function setSafeArea(next: { safeArea?: Partial<EdgeInsets>; systemBars?: Partial<EdgeInsets>; displayCutout?: Partial<EdgeInsets>; keyboard?: Partial<EdgeInsets> }): boolean {
  const area = edgeInsets(next.safeArea);
  const insets = Object.freeze({ systemBars: edgeInsets(next.systemBars), displayCutout: edgeInsets(next.displayCutout), keyboard: edgeInsets(next.keyboard) });
  const key = insetsKey(area, insets);
  if (key === safeArea.key) return false;
  safeArea = { safeArea: area, insets, key };
  return true;
}

/** The environment the variants fold against, noting that the render read it. */
export function readEnvironment(): ViewportEnvironment {
  if (reading) reading.environmentRead = true;
  return environment;
}

/**
 * The environment the `contrastMore`/`forcedColors`/`notForcedColors` variants fold against. The
 * first read asks the system for its look, as `systemAppearance()` does: on Linux, asking is what
 * has its contrast setting followed at all.
 */
export function readContrast(): ViewportEnvironment {
  askedScheme();
  return readEnvironment();
}

/** A key that changes whenever the environment or the system's look does: the app re-renders views that read it. */
export function environmentKey(): string {
  const forced = environment.forcedColors;
  return `${environment.fontScale}|${environment.reducedMotion}|${environment.pointer}|${environment.highContrast === true}`
    + `|${forced ? Object.values(forced).join(",") : ""}|${scheme ? `${scheme.colorScheme}|${scheme.accentColor ?? ""}` : ""}`;
}

/** Applies a native `environment` event; true when the system's look changed (`emitSystemAppearance`). */
export function setEnvironment(next: ViewportEnvironment): boolean {
  const before = appearanceKey();
  environment = withContrast({ fontScale: next.fontScale, reducedMotion: next.reducedMotion, pointer: next.pointer === "coarse" ? "coarse" : "fine" }, next);
  return appearanceChanged(before);
}

const HEX = /^#[0-9a-f]{6}$/i;

/**
 * Applies the system's contrast settings as native read them before the window opened
 * (`tarve_contrast`); true when they changed what the view compiles to.
 */
export function setSystemContrast(next: SystemContrast): boolean {
  const before = contrastKey();
  environment = withContrast(environment, next);
  if (contrastKey() === before) return false;
  epoch++;
  return true;
}

function withContrast(base: ViewportEnvironment, next: SystemContrast): ViewportEnvironment {
  const { highContrast: _, forcedColors: __, ...rest } = base;
  const out: ViewportEnvironment = rest;
  if (next.highContrast === true) out.highContrast = true;
  if (next.forcedColors && typeof next.forcedColors === "object") out.forcedColors = { ...next.forcedColors };
  return out;
}

function contrastKey(): string {
  const forced = environment.forcedColors;
  return `${environment.highContrast === true}|${forced ? Object.values(forced).join(",") : ""}`;
}

function appearanceKey(): { scheme: string; contrast: string } {
  return { scheme: `${scheme?.colorScheme}|${scheme?.accentColor}`, contrast: contrastKey() };
}

/**
 * Whether the look changed since `before`. A contrast change restyles every window (its theme
 * adapts), a change of the accent those whose colours resolved to system colours.
 */
function appearanceChanged(before: { scheme: string; contrast: string }): boolean {
  const after = appearanceKey();
  const contrast = before.contrast !== after.contrast;
  if (!contrast && before.scheme === after.scheme) return false;
  if (contrast || systemColorsUsed) epoch++;
  return true;
}

/** The colour scheme and accent colour, asked for the first time they are needed. */
function askedScheme(): { colorScheme: ColorScheme; accentColor: string | undefined } {
  if (!scheme) {
    const answer = appearanceSource?.();
    scheme = { colorScheme: answer?.colorScheme === "dark" ? "dark" : "light", accentColor: accent(answer?.accentColor) };
    // The contrast the window's `environment` event would bring later, now.
    if (typeof answer?.highContrast === "boolean") setSystemContrast(answer);
  }
  return scheme;
}

function accent(value: unknown): string | undefined {
  return typeof value === "string" && HEX.test(value) ? value.toLowerCase() : undefined;
}

/**
 * The system's look: its light or dark setting, accent colour and contrast. Asked for the first
 * time it is read (an app that never reads it asks nothing). Inside a view, reading it re-renders
 * the view when it changes; `onSystemAppearanceChange` reports the changes elsewhere.
 */
export function systemAppearance(): SystemAppearance {
  const { colorScheme, accentColor } = askedScheme();
  if (reading) reading.environmentRead = true;
  hook?.();
  return { colorScheme, accentColor, highContrast: environment.highContrast === true, forcedColors: environment.forcedColors };
}

/**
 * Calls `listener` whenever the system's look changes: the light or dark setting, the accent
 * colour, more contrast or a forced palette, as the system reports them (no polling). Returns
 * the unsubscribe function.
 */
export function onSystemAppearanceChange(listener: (appearance: SystemAppearance) => void): () => void {
  if (typeof listener !== "function") throw new TypeError("onSystemAppearanceChange: listener must be a function");
  // Asking has the system report changes from now on.
  askedScheme();
  appearanceListeners.add(listener);
  return () => { appearanceListeners.delete(listener); };
}

/** Applies a native `systemAppearance` event; true when the look changed (`emitSystemAppearance`). */
export function setSystemAppearance(next: Partial<NativeSystemAppearance>): boolean {
  const before = appearanceKey();
  scheme = { colorScheme: next.colorScheme === "dark" ? "dark" : "light", accentColor: accent(next.accentColor) };
  return appearanceChanged(before);
}

/** Calls the `onSystemAppearanceChange` listeners, after `setEnvironment` or `setSystemAppearance` said the look changed. */
export function emitSystemAppearance(report: (error: unknown) => void): void {
  if (!appearanceListeners.size) return;
  const appearance = systemAppearance();
  for (const listener of [...appearanceListeners]) {
    try { listener(appearance); } catch (error) { report(error); }
  }
}

/** Installs how the system is asked for its look (the app's bridge); what was asked before is forgotten. */
export function setSystemAppearanceSource(source: (() => SystemAppearanceAnswer | undefined) | undefined): void {
  appearanceSource = source;
  scheme = undefined;
}

/**
 * The accent colour and forced palette CSS system colours (`AccentColor`, `Canvas`…) resolve to,
 * for theme.ts. From now on their changes restyle (`appearanceEpoch`).
 */
export function readSystemColors(): { accentColor: string | undefined; forcedColors: SystemColors | undefined } {
  systemColorsUsed = true;
  return { accentColor: askedScheme().accentColor, forcedColors: environment.forcedColors };
}

/** The contrast settings the window theme adapts to (theme.ts `contrasted`); their changes bump `appearanceEpoch`. */
export function currentContrast(): { highContrast: boolean; forcedColors: SystemColors | undefined } {
  return { highContrast: environment.highContrast === true, forcedColors: environment.forcedColors };
}

/**
 * Bumped whenever what the window theme resolves to may have changed: the contrast settings, or the
 * accent colour and forced palette once a colour resolved to them. Each window renders again then,
 * with a new theme object (resolved styles and memoized views are kept per theme object). 0 until then.
 */
export function appearanceEpoch(): number {
  return epoch;
}

/** Runs one render with `size` as the viewport and reports what it read. */
export function trackViewport<T>(size: { width: number; height: number }, render: () => T): { value: T; readSize: boolean; readEnvironment: boolean; readSafeArea: boolean } {
  const outer = reading;
  const current: Reading = { size, sizeRead: false, environmentRead: false, safeAreaRead: false };
  reading = current;
  lastSize = size;
  try {
    const value = render();
    return { value, readSize: current.sizeRead, readEnvironment: current.environmentRead, readSafeArea: current.safeAreaRead };
  } finally {
    reading = outer;
    if (outer) { outer.sizeRead ||= current.sizeRead; outer.environmentRead ||= current.environmentRead; outer.safeAreaRead ||= current.safeAreaRead; }
  }
}
