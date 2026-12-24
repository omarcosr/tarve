import type { BackdropFilterFunction, BoxShadow, FilterFunction, FilterObject, Gradient, StateStyle, Style, StyleAnimation, SyntaxTheme, SystemColors, TextShadow } from "./protocol";
import { cssColor, GRADIENT, normalizeGradient, parseBoxShadow, parseGradient, parseTextShadow, parseTransform, SYSTEM_COLOR_NAMES } from "./css-shadow";
import { splitTopLevel, type ColorTheme } from "./css-color";
import { STYLE_KEYS } from "./bridge/wire-keys";
import { canonicalizeIntrinsicStyle } from "./intrinsic-style";
import { appearanceEpoch, currentContrast, readSystemColors, systemAppearance, type ColorScheme } from "./viewport";

export interface ThemeColors {
  background: string;
  card: string;
  foreground: string;
  muted: string;
  mutedForeground: string;
  border: string;
  input: string;
  primary: string;
  primaryForeground: string;
  primaryHover: string;
  primaryActive: string;
  secondary: string;
  secondaryForeground: string;
  secondaryHover: string;
  secondaryActive: string;
  destructive: string;
  destructiveForeground: string;
  destructiveHover: string;
  destructiveActive: string;
  /** Destructive colour for text and icons on the background: errors, alerts. */
  destructiveText: string;
  ring: string;
  ringSoft: string;
  success: string;
  successMuted: string;
  /** Diff washes. A wash is a background tint, not an action colour: a
   * saturated `destructive` red behind a line of code is unreadable, so the
   * diff carries its own low-chroma tokens. */
  diffAddBackground: string;
  diffAddEmphasisBackground: string;
  diffAddForeground: string;
  diffAddAccent: string;
  diffRemoveBackground: string;
  diffRemoveEmphasisBackground: string;
  diffRemoveForeground: string;
  diffRemoveAccent: string;
  disabled: string;
  disabledForeground: string;
  placeholder: string;
  selection: string;
  /**
   * The built-in fields' selection while the window is not the active one. Without it, `selection`'s
   * grey (of the same relative luminance), as the systems draw it.
   */
  selectionInactive?: string;
  scrollbar: string;
  overlay: string;
  imagePlaceholder: string;
  sliderThumb: string;
  windowCloseHover: string;
  windowCloseActive: string;
  /**
   * The accent colour, and text on it. The built-in themes take the system's (`AccentColor`,
   * `AccentColorText`, as CSS names them), which follows its changes; `ACCENT_FALLBACK` where the
   * system has none. A theme may set its own.
   */
  accent: string;
  accentForeground: string;
}

export interface ThemeDefinition {
  colors: ThemeColors;
  syntax: SyntaxTheme;
  focusOutline?: ThemeFocusOutline;
}

export interface ThemeOverrides {
  colors?: Partial<ThemeColors>;
  syntax?: Partial<SyntaxTheme>;
  focusOutline?: Partial<ThemeFocusOutline>;
}

export type ThemeFocusOutline = Pick<StateStyle,
  "outlineWidth" | "outlineColor" | "outlineOffset" | "outlineRadius" | "outlineStyle"
>;

const defaultFocusOutline: ThemeFocusOutline = {
  outlineWidth: 2,
  outlineOffset: 2,
  outlineStyle: "solid",
};

export const lightTheme: ThemeDefinition = {
  focusOutline: { ...defaultFocusOutline },
  syntax: {
    comment: "#6e7781", keyword: "#cf222e", string: "#0a3069", stringSpecial: "#0550ae", escape: "#953800",
    number: "#0550ae", boolean: "#0550ae", typeName: "#8250df", typeBuiltin: "#8250df", constructor: "#8250df",
    function: "#8250df", functionBuiltin: "#6639ba", macro: "#8250df", property: "#953800", constant: "#0550ae",
    variable: "#24292f", variableSpecial: "#953800", parameter: "#24292f", operator: "#cf222e", punctuation: "#57606a",
    tag: "#116329", attribute: "#0550ae", label: "#953800", embedded: "#24292f", invalid: "#cf222e",
  },
  colors: {
    background: "#fafafa",
    card: "#ffffff",
    foreground: "#18181b",
    muted: "#f4f4f5",
    mutedForeground: "#71717a",
    border: "#e4e4e7",
    input: "#ffffff",
    primary: "#18181b",
    primaryForeground: "#fafafa",
    primaryHover: "#303036",
    primaryActive: "#3f3f46",
    secondary: "#f4f4f5",
    secondaryForeground: "#18181b",
    secondaryHover: "#e4e4e7",
    secondaryActive: "#d4d4d8",
    destructive: "#dc2626",
    destructiveForeground: "#ffffff",
    destructiveHover: "#b91c1c",
    destructiveActive: "#991b1b",
    destructiveText: "#dc2626",
    ring: "#a1a1aa",
    ringSoft: "#aeaeb6",
    success: "#15803d",
    successMuted: "#f0fdf4",
    diffAddBackground: "#dcfce7",
    diffAddEmphasisBackground: "#bbf7d0",
    diffAddForeground: "#14532d",
    diffAddAccent: "#15803d",
    diffRemoveBackground: "#fee2e2",
    diffRemoveEmphasisBackground: "#fecaca",
    diffRemoveForeground: "#7f1d1d",
    diffRemoveAccent: "#dc2626",
    disabled: "#e4e4e7",
    disabledForeground: "#a1a1aa",
    placeholder: "#a1a1aa",
    selection: "#dbeafe",
    selectionInactive: "#e8e8e8",
    scrollbar: "#d4d4d8",
    overlay: "#00000066",
    imagePlaceholder: "#f4f4f5",
    sliderThumb: "#ffffff",
    windowCloseHover: "#e81123",
    windowCloseActive: "#c50f1f",
    accent: "AccentColor",
    accentForeground: "AccentColorText",
  },
};

export const darkTheme: ThemeDefinition = {
  focusOutline: { ...defaultFocusOutline },
  syntax: {
    comment: "#8b949e", keyword: "#ff7b72", string: "#a5d6ff", stringSpecial: "#79c0ff", escape: "#ffa657",
    number: "#79c0ff", boolean: "#79c0ff", typeName: "#d2a8ff", typeBuiltin: "#d2a8ff", constructor: "#d2a8ff",
    function: "#d2a8ff", functionBuiltin: "#bc8cff", macro: "#d2a8ff", property: "#ffa657", constant: "#79c0ff",
    variable: "#c9d1d9", variableSpecial: "#ffa657", parameter: "#c9d1d9", operator: "#ff7b72", punctuation: "#8b949e",
    tag: "#7ee787", attribute: "#79c0ff", label: "#ffa657", embedded: "#c9d1d9", invalid: "#f85149",
  },
  colors: {
    background: "#09090b",
    card: "#09090b",
    foreground: "#fafafa",
    muted: "#27272a",
    mutedForeground: "#a1a1aa",
    border: "#27272a",
    input: "#18181b",
    primary: "#fafafa",
    primaryForeground: "#18181b",
    primaryHover: "#e4e4e7",
    primaryActive: "#d4d4d8",
    secondary: "#27272a",
    secondaryForeground: "#fafafa",
    secondaryHover: "#3f3f46",
    secondaryActive: "#52525b",
    destructive: "#7f1d1d",
    destructiveForeground: "#fafafa",
    destructiveHover: "#991b1b",
    destructiveActive: "#b91c1c",
    destructiveText: "#f87171",
    ring: "#d4d4d8",
    ringSoft: "#b1b1b5",
    success: "#4ade80",
    successMuted: "#052e16",
    diffAddBackground: "#052e16",
    diffAddEmphasisBackground: "#14532d",
    diffAddForeground: "#a7f3d0",
    diffAddAccent: "#4ade80",
    diffRemoveBackground: "#450a0a",
    diffRemoveEmphasisBackground: "#7f1d1d",
    diffRemoveForeground: "#fecaca",
    diffRemoveAccent: "#f87171",
    disabled: "#27272a",
    disabledForeground: "#71717a",
    placeholder: "#71717a",
    selection: "#1e3a5f",
    selectionInactive: "#393939",
    scrollbar: "#52525b",
    overlay: "#00000099",
    imagePlaceholder: "#18181b",
    sliderThumb: "#fafafa",
    windowCloseHover: "#e81123",
    windowCloseActive: "#c50f1f",
    accent: "AccentColor",
    accentForeground: "AccentColorText",
  },
};

export function createTheme(overrides: ThemeOverrides = {}, base: ThemeDefinition = lightTheme): ThemeDefinition {
  const colors = { ...base.colors, ...overrides.colors };
  // A new selection without its own inactive colour turns its own grey, not the base selection's.
  if (overrides.colors?.selection !== undefined && overrides.colors.selectionInactive === undefined) delete colors.selectionInactive;
  return {
    colors,
    syntax: { ...base.syntax, ...overrides.syntax },
    focusOutline: { ...defaultFocusOutline, ...base.focusOutline, ...overrides.focusOutline },
  };
}

/** Theme composition with base-first argument order, useful for conditional light/dark themes. */
export const Theme = {
  create(base: ThemeDefinition = lightTheme, overrides: ThemeOverrides = {}): ThemeDefinition {
    return createTheme(overrides, base);
  },
} as const;

/** A light and a dark theme, for the system's setting to choose between. */
export interface SystemThemes { light: ThemeDefinition; dark: ThemeDefinition }

/**
 * A window's `theme`: a theme, `"system"` (the built-in light and dark themes, following the
 * system's light or dark setting live) or a light and dark pair following it the same way.
 */
export type ThemeChoice = ThemeDefinition | "system" | SystemThemes;

/** The theme `choice` stands for now. A choice that follows the system reads its setting (`systemAppearance`). */
export function chooseTheme(choice: ThemeChoice | undefined): ThemeDefinition {
  let chosen: ThemeDefinition;
  if (choice === undefined) chosen = lightTheme;
  else if (choice === "system") chosen = systemAppearance().colorScheme === "dark" ? darkTheme : lightTheme;
  else if (typeof choice === "object" && choice !== null && "colors" in choice) chosen = choice;
  else if (typeof choice === "object" && choice !== null && choice.light?.colors && choice.dark?.colors) {
    chosen = systemAppearance().colorScheme === "dark" ? choice.dark : choice.light;
  } else throw new TypeError(`Window theme must be a theme, "system" or { light, dark } themes`);
  return systemColored(contrasted(chosen));
}

const contrastedThemes = new WeakMap<ThemeDefinition, { key: string; theme: ThemeDefinition }>();

/**
 * `selected` under the system's contrast settings, so that focus rings and borders stay visible:
 * with more contrast asked for, rings take the text colour and borders the muted text colour; with
 * a forced palette (a Windows high contrast theme), the theme's colours take the palette's, as a
 * browser's built-in styles do. Unchanged otherwise. On Linux more contrast is known only once the
 * app uses the system's look (viewport.ts).
 */
function contrasted(selected: ThemeDefinition): ThemeDefinition {
  const { highContrast, forcedColors: forced } = currentContrast();
  if (!highContrast && !forced) return selected;
  const key = forced ? Object.values(forced).join(",") : "more";
  const known = contrastedThemes.get(selected);
  if (known?.key === key) return known.theme;
  const { colors } = selected;
  const adapted: Partial<ThemeColors> = forced ? {
    background: forced.canvas, card: forced.canvas, muted: forced.canvas, imagePlaceholder: forced.canvas, disabled: forced.canvas,
    input: forced.buttonFace, secondary: forced.buttonFace, secondaryHover: forced.buttonFace, secondaryActive: forced.buttonFace, sliderThumb: forced.buttonFace,
    foreground: forced.canvasText, mutedForeground: forced.canvasText, secondaryForeground: forced.buttonText, destructiveText: forced.canvasText,
    border: forced.canvasText, scrollbar: forced.canvasText, ring: forced.highlight, ringSoft: forced.highlight, selection: forced.highlight, selectionInactive: forced.highlight,
    primary: forced.highlight, primaryHover: forced.highlight, primaryActive: forced.highlight, primaryForeground: forced.highlightText,
    destructive: forced.highlight, destructiveHover: forced.highlight, destructiveActive: forced.highlight, destructiveForeground: forced.highlightText,
    accent: forced.highlight, accentForeground: forced.highlightText, disabledForeground: forced.grayText, placeholder: forced.grayText,
  } : { ring: colors.foreground, ringSoft: colors.foreground, border: colors.mutedForeground };
  const theme: ThemeDefinition = { ...selected, colors: { ...colors, ...adapted } };
  contrastedThemes.set(selected, { key, theme });
  return theme;
}

const systemColoredThemes = new WeakMap<ThemeDefinition, { epoch: number; theme: ThemeDefinition }>();

/**
 * `selected`, as a new object each time the system colours it resolved (`AccentColor`, `Canvas`…)
 * may have changed (`appearanceEpoch`): resolved styles are cached per theme object, and memoized
 * views per theme.
 */
function systemColored(selected: ThemeDefinition): ThemeDefinition {
  const epoch = appearanceEpoch();
  if (epoch === 0) return selected;
  let entry = systemColoredThemes.get(selected);
  if (entry?.epoch !== epoch) systemColoredThemes.set(selected, entry = { epoch, theme: { ...selected } });
  return entry.theme;
}

/** Relative luminance (0–1) of `#rgb`/`#rrggbb`, or null for other colors. */
export function luminance(color: string): number | null {
  const hex = color.trim().replace(/^#/, "");
  const full = hex.length === 3 || hex.length === 4 ? [...hex.slice(0, 3)].map(c => c + c).join("") : hex.slice(0, 6);
  if (!/^[0-9a-f]{6}$/i.test(full)) {
    if (color.startsWith("#")) return null;
    let converted: string;
    try { converted = cssColor(color); } catch { return null; }
    // A system colour or a token comes back as it is.
    return converted.startsWith("#") ? luminance(converted) : null;
  }
  const [r, g, b] = [0, 2, 4].map(i => parseInt(full.slice(i, i + 2), 16) / 255);
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

/**
 * Whether `selected` is a dark theme (its background is dark): what `dark` styles, CSS system
 * colours and `colorScheme()` follow, the one answer to "is this UI dark".
 */
export function themeColorScheme(selected: ThemeDefinition): ColorScheme {
  const themed = luminance(selected.colors.background);
  return themed !== null && themed < 0.5 ? "dark" : "light";
}

/** The theme of the window compiled last (`setRenderedTheme`). */
export let renderedTheme: ThemeDefinition = lightTheme;

/** Notes the theme the window renders with now (the reconciler, as it compiles the window). */
export function setRenderedTheme(selected: ThemeDefinition): void {
  renderedTheme = selected;
}

/**
 * The colour scheme the UI renders in: its window theme's (`themeColorScheme`). With the
 * `"system"` theme it is the system's setting, and changes with it.
 */
export function colorScheme(): ColorScheme {
  return themeColorScheme(renderedTheme);
}

/** The accent colour where the system has none (Windows' default accent). */
export const ACCENT_FALLBACK = "#0078d4";

/** CSS system colours while no palette is forced, for a light and a dark theme (Chromium's). */
const UNFORCED_COLORS: Record<ColorScheme, SystemColors> = {
  light: { canvas: "#ffffff", canvasText: "#000000", highlight: "#0078d4", highlightText: "#ffffff", buttonFace: "#efefef", buttonText: "#000000", grayText: "#6d6d6d", linkText: "#0000ee" },
  dark: { canvas: "#121212", canvasText: "#ffffff", highlight: "#0078d4", highlightText: "#ffffff", buttonFace: "#6b6b6b", buttonText: "#ffffff", grayText: "#a8a8a8", linkText: "#9e9eff" },
};

/** A CSS system colour name (`AccentColor`, `Canvas`…) as the colour the system gives it; anything else unchanged. */
function systemColor(value: string, selected: ThemeDefinition): string {
  // Hex colours and theme tokens, nearly every value, start with `#` or `v`.
  const first = value.charCodeAt(0);
  if (first === 35 || first === 118) return value;
  const name = SYSTEM_COLOR_NAMES.get(value.toLowerCase());
  if (name === undefined) return value;
  const { accentColor, forcedColors } = readSystemColors();
  const accent = accentColor ?? ACCENT_FALLBACK;
  if (name === "accentColor") return accent;
  if (name === "accentColorText") return (luminance(accent) ?? 0) > 0.5 ? "#000000" : "#ffffff";
  return (forcedColors ?? UNFORCED_COLORS[themeColorScheme(selected)])[name];
}


const names = Object.keys(lightTheme.colors) as (keyof ThemeColors)[];
const cssName = (name: string) => name.replace(/[A-Z]/g, value => `-${value.toLowerCase()}`);
const refs = Object.fromEntries(names.map(name => [name, `var(--${cssName(name)})`])) as Record<keyof ThemeColors, string>;
const keyByRef = new Map(names.map(name => [refs[name], name] as const));

/** Semantic tokens used by components and application styles. */
export const theme = {
  colors: refs,
  space: { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 },
  radius: { sm: 6, md: 8, lg: 12 },
  font: { family: "system-ui", size: 14, lineHeight: 1.5 },
} as const;

/** A theme token with an opacity, as Tailwind's `bg-primary/50`: `var(--primary)/50`. */
const TOKEN_ALPHA = /^(var\(--[\w-]+\))\/(\d{1,3})$/;

export function resolveThemeColor(value: string, selected: ThemeDefinition): string {
  return resolveThemeToken(value, selected) ?? systemColor(value, selected);
}

/** What colour functions read from the theme that painted last: made once, as nearly every colour is of one theme. */
let colorTheme: ColorTheme & { of?: ThemeDefinition } = { resolve: value => value, dark: () => false };

function colorsOf(selected: ThemeDefinition): ColorTheme {
  if (colorTheme.of !== selected) {
    colorTheme = { of: selected, resolve: part => resolveThemeColor(part, selected), dark: () => themeColorScheme(selected) === "dark" };
  }
  return colorTheme;
}

/** A CSS colour or theme token as `selected` paints it. */
function cssColorIn(value: string, selected: ThemeDefinition): string {
  if (value.charCodeAt(0) === 35 && PLAIN_HEX.test(value)) return value;
  const color = cssColor(value, colorsOf(selected));
  return color.charCodeAt(0) === 35 ? color : resolveThemeColor(color, selected);
}

/** `selected`'s colour `key`. A theme without `selectionInactive` (one written before it) takes its selection's grey. */
function themeColor(selected: ThemeDefinition, key: keyof ThemeColors): string {
  const color = selected.colors[key];
  if (color !== undefined || key !== "selectionInactive") return color!;
  // A token resolves to its colour as the theme writes it: `rgb()`, a name, upper case hex.
  return luminanceGrey(cssColor(cssColorIn(selected.colors.selection, selected)));
}

/** The grey of `color`'s relative luminance, its alpha kept: text keeps its contrast on it. `color` itself when it is no hex colour. */
function luminanceGrey(color: string): string {
  if (!/^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(color)) return color;
  const linear = (at: number) => {
    const channel = parseInt(color.slice(at, at + 2), 16) / 255;
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4;
  };
  const luminance = 0.2126 * linear(1) + 0.7152 * linear(3) + 0.0722 * linear(5);
  const encoded = luminance <= 0.0031308 ? 12.92 * luminance : 1.055 * luminance ** (1 / 2.4) - 0.055;
  const grey = Math.round(encoded * 255).toString(16).padStart(2, "0");
  return `#${grey}${grey}${grey}${color.slice(7)}`;
}

/** A theme token (`var(--primary)`, `var(--primary)/50`) as the theme's colour; undefined for any other value. */
function resolveThemeToken(value: string, selected: ThemeDefinition): string | undefined {
  const key = keyByRef.get(value);
  if (key) {
    const color = systemColor(themeColor(selected, key), selected);
    // Native paints hex: a theme may write its colours as any other CSS one.
    return color.charCodeAt(0) === 35 ? color : cssColor(color, colorsOf(selected));
  }
  const alpha = TOKEN_ALPHA.exec(value);
  if (!alpha) return undefined;
  const base = resolveThemeToken(alpha[1]!, selected);
  if (base === undefined || base === alpha[1]) return value;
  const color = cssColor(base);
  const percent = Math.max(0, Math.min(100, Number(alpha[2])));
  const channel = Math.round((percent / 100) * 255).toString(16).padStart(2, "0");
  return /^#[0-9a-f]{6}$/i.test(color) ? `${color}${channel}` : /^#[0-9a-f]{8}$/i.test(color) ? `${color.slice(0, 7)}${channel}` : color;
}

/** Normalizes CSS shadow strings and CSS colours (rgba(), hsl(), names) and resolves theme tokens. */
/** Style keys that take a colour or a gradient. */
const PAINT_KEYS = ["background", "foreground", "borderColor", "trackBackground", "thumbColor", "thumbBorderColor"] as const;

/** Style keys in `boxShadow`'s shape. */
const SHADOW_KEYS = ["boxShadow", "thumbShadow"] as const;

function resolveShadowColors(style: StateStyle, selected: ThemeDefinition): void {
  // Nothing to resolve in the common case: no transform, shadow or object/gradient paint.
  if (style.transform === undefined && style.textShadow === undefined && style.boxShadow === undefined
    && style.thumbShadow === undefined && PAINT_KEYS.every(key => plainPaint(style[key]))) return;
  if (typeof style.transform === "string") style.transform = parseTransform(style.transform);
  const colour = (value: string) => cssColorIn(value, selected);
  if (typeof style.textShadow === "string") {
    const parsed = parseTextShadow(style.textShadow);
    if (parsed) style.textShadow = parsed;
    else delete style.textShadow;
  }
  if (style.textShadow && typeof style.textShadow === "object") {
    style.textShadow = { ...style.textShadow, color: colour(style.textShadow.color) };
  }
  for (const key of PAINT_KEYS) {
    const value = style[key];
    const gradient = typeof value === "string" && GRADIENT.test(value) ? parseGradient(value) : value;
    if (gradient && typeof gradient === "object") style[key] = normalizeGradient(gradient, colour);
  }
  for (const key of SHADOW_KEYS) {
    const box = typeof style[key] === "string" ? checkedShadows.get(style[key]) ?? parseBoxShadow(style[key]) : style[key];
    if (box !== undefined) {
      style[key] = Array.isArray(box)
        ? box.map(shadow => ({ ...shadow, color: colour(shadow.color) }))
        : { ...(box as BoxShadow), color: colour((box as BoxShadow).color) };
    }
  }
}

/** Style keys whose string value is a colour (background, borderColor, diffAddedBackground, …). */
/** A paint resolveShadowColors leaves as is: unset, or a colour string (not a gradient). */
function plainPaint(value: unknown): boolean {
  return value === undefined || (typeof value === "string" && (value.indexOf("gradient(") === -1 || !GRADIENT.test(value)));
}

const COLOR_KEY = /^(background|foreground|color)$|(Color|Background|Foreground|Accent|Rule)$/;

/** Theme token or CSS colour (hex, rgb(), hsl(), names) for colour keys; other strings unchanged. */
/** Resolved style strings per theme: every node repeats the same few colors. */
/** By key, then value: two lookups instead of building a joined key string per call. */
const resolvedStrings = new WeakMap<ThemeDefinition, Map<string, Map<string, string>>>();
let resolvedStringCount = 0;

/** A lowercase 6- or 8-digit hex colour: what `cssColor` and the theme return unchanged. */
const PLAIN_HEX = /^#(?:[0-9a-f]{6}|[0-9a-f]{8})$/;

export function resolveStyleString(key: string, value: string, selected: ThemeDefinition): string {
  // Resolves to itself: not cached, as an animated colour is a new value every frame and
  // would churn the cache (and the GC) for nothing.
  if (value.charCodeAt(0) === 35 && PLAIN_HEX.test(value)) return value;
  let cache = resolvedStrings.get(selected);
  if (!cache) resolvedStrings.set(selected, cache = new Map());
  let values = cache.get(key);
  if (!values) cache.set(key, values = new Map());
  let resolved = values.get(value);
  if (resolved === undefined) {
    if (++resolvedStringCount > 4096) {
      cache.clear();
      resolvedStringCount = 1;
      cache.set(key, values = new Map());
    }
    resolved = (PAINT_KEYS as readonly string[]).includes(key) && GRADIENT.test(value)
      ? value
      // The runtime takes the nearest ancestor's foreground, as CSS currentColor.
      : key === "foreground" && /^\s*currentcolor\s*$/i.test(value)
        ? "currentColor"
        : COLOR_KEY.test(key)
          ? cssColorIn(value, selected)
          // Not a colour key: Canvas may name a font, only a token is a colour here.
          : resolveThemeToken(value, selected) ?? value;
    values.set(value, resolved);
  }
  return resolved;
}

// Every state style resolves like the base one (theme tokens, CSS shadows, gradients).
export const STATE_KEYS = ["hover", "focus", "focusVisible", "active", "disabled", "focusWithin", "groupHover", "groupActive", "inactive"] as const;

const resolvedStyles = new WeakMap<ThemeDefinition, Map<string, Style>>();
let resolvedStyleCount = 0;

/**
 * Theme-resolved copy of a style. Equal styles (most nodes of a list share a handful)
 * resolve once per theme: the result is cached by the style's JSON, which QuickJS
 * serializes in C far faster than the resolution runs in JS. Nested objects (state
 * styles, shadows, gradients) are the cache's own copies, shared and frozen; the top
 * level is a fresh copy callers may extend.
 */
export function resolveThemeStyle(style: Style, selected: ThemeDefinition): Style {
  const shared = resolveThemeStyleShared(style, selected);
  return shared ? { ...shared } : resolveThemeStyleUncached(style, selected);
}

/**
 * The cache's own resolved style for `style` (see `resolveThemeStyle`), the same object for
 * equal styles: callers must not write to it. Undefined for a style the cache cannot key.
 */
export function resolveThemeStyleShared(style: Style, selected: ThemeDefinition): Style | undefined {
  let key: string;
  try {
    key = JSON.stringify(style);
  } catch {
    return undefined;
  }
  // JSON writes NaN and ±Infinity as null: such a style could share a key with another.
  if (key.includes("null")) return undefined;
  let cache = resolvedStyles.get(selected);
  if (!cache) resolvedStyles.set(selected, cache = new Map());
  let resolved = cache.get(key);
  if (resolved === undefined) {
    if (++resolvedStyleCount > 4096) {
      cache.clear();
      resolvedStyleCount = 1;
    }
    // Resolve a private deep copy: the caller's nested objects (a shared padding) must stay its own.
    resolved = resolveThemeStyleUncached(JSON.parse(key) as Style, selected);
    for (const name in resolved) {
      const value = (resolved as Record<string, unknown>)[name];
      if (value !== null && typeof value === "object") Object.freeze(value);
    }
    cache.set(key, resolved);
  }
  return resolved;
}

/** Top-level comma split, ignoring commas inside parentheses (`rgb(1, 2, 3)`). */
function splitLayers(value: string): string[] {
  const parts: string[] = [];
  let depth = 0, start = 0;
  for (let i = 0; i < value.length; i++) {
    const c = value[i];
    if (c === "(") depth++;
    else if (c === ")") depth--;
    else if (c === "," && depth === 0) { parts.push(value.slice(start, i).trim()); start = i + 1; }
  }
  parts.push(value.slice(start).trim());
  return parts.filter(Boolean);
}

// px, or rem/em at the 16 px root size.
const CSS_PX = /^(-?\d*\.?\d+)(px|rem|em)?$/;
function cssPx(value: string, what: string): number {
  const match = CSS_PX.exec(value.trim());
  if (!match || (match[2] === undefined && Number(match[1]) !== 0)) throw new TypeError(`${what} needs a px length, got "${value}"`);
  return Number(match[1]) * (match[2] === "rem" || match[2] === "em" ? 16 : 1);
}

/** CSS filter colour functions by their style key. */
const COLOR_FILTERS: Record<string, keyof FilterObject> = {
  grayscale: "grayscale", sepia: "sepia", saturate: "saturate", "hue-rotate": "hueRotate",
  invert: "invert", brightness: "brightness", contrast: "contrast", opacity: "opacity",
};
const COLOR_FILTER_KEYS = new Set<string>(Object.values(COLOR_FILTERS));
const ANGLE_DEGREES: Record<string, number> = { deg: 1, rad: 180 / Math.PI, grad: 0.9, turn: 360 };

/** A colour function's amount: a number or a percentage (100% without one); `hue-rotate()` an angle in degrees. */
function cssFilterAmount(name: string, args: string, what: string): number {
  const arg = args.trim();
  if (name === "hue-rotate") {
    const match = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|grad|turn)?$/i.exec(arg);
    if (arg === "") return 0;
    if (!match || (match[2] === undefined && Number(match[1]) !== 0)) throw new TypeError(`${what} hue-rotate() needs an angle, got "${args}"`);
    return Number(match[1]) * (match[2] ? ANGLE_DEGREES[match[2].toLowerCase()]! : 1);
  }
  if (arg === "") return 1;
  const match = /^\+?((?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%)?$/i.exec(arg);
  if (!match) throw new TypeError(`${what} ${name}() needs a number or percentage that is not negative, got "${args}"`);
  return Number(match[1]) / (match[2] ? 100 : 1);
}

/** CSS `filter` functions in order: `blur(r)`, `drop-shadow(x y [blur] [colour])` and the colour functions. */
function parseCssFilter(value: string, what: string): FilterFunction[] {
  if (value.trim() === "none") return [];
  const out: FilterFunction[] = [];
  for (const [name, args] of cssCalls(value, what)) {
    if (name === "blur") out.push({ blur: args === "" ? 0 : cssPx(args, `${what} blur()`) });
    else if (name === "drop-shadow") {
      const tokens = splitTopLevel(args, /[\s,]/);
      const lengths: number[] = [];
      // Without a colour, CSS casts the shadow in currentcolor.
      let color = "currentColor";
      for (const token of tokens) {
        if (CSS_PX.test(token)) lengths.push(cssPx(token, "drop-shadow()"));
        else color = /^currentcolor$/i.test(token) ? "currentColor" : token;
      }
      if (lengths.length < 2) throw new TypeError(`drop-shadow() needs an x and a y offset, got "${args}"`);
      out.push({ dropShadow: { x: lengths[0]!, y: lengths[1]!, blur: lengths[2] ?? 0, color } });
    } else if (COLOR_FILTERS[name]) out.push({ [COLOR_FILTERS[name]]: cssFilterAmount(name, args, what) } as FilterFunction);
    else throw new TypeError(`${what} supports blur(), drop-shadow() and the colour functions only, got ${name}()`);
  }
  return out;
}

/**
 * The native form of a filter list: `{ blur?, dropShadow? }` where that object says the same
 * (one function, or a shadow then a blur), else the list itself. A zero blur does nothing.
 */
function nativeFilter(list: readonly FilterFunction[]): FilterObject | FilterFunction[] | undefined {
  const steps = list.filter(step => !("blur" in step) || step.blur);
  const kinds = steps.map(step => Object.keys(step)[0]).join(" ");
  if (!kinds) return undefined;
  if (kinds === "blur" || kinds === "dropShadow" || kinds === "dropShadow blur") return Object.assign({}, ...steps) as FilterObject;
  return steps;
}

/** Top-level `name(args)` calls of a CSS function list, parentheses nested in args kept. */
function cssCalls(value: string, what: string): [string, string][] {
  const calls: [string, string][] = [];
  let i = 0;
  const input = value.trim();
  while (i < input.length) {
    while (input[i] === " ") i++;
    if (i >= input.length) break;
    const open = input.indexOf("(", i);
    const name = open < 0 ? "" : input.slice(i, open).trim();
    if (!/^[a-z-]+$/.test(name)) throw new TypeError(`Invalid ${what}: ${value}`);
    let depth = 0, end = open;
    for (; end < input.length; end++) {
      if (input[end] === "(") depth++;
      else if (input[end] === ")" && --depth === 0) break;
    }
    if (depth !== 0) throw new TypeError(`Invalid ${what}: ${value}`);
    calls.push([name, input.slice(open + 1, end).trim()]);
    i = end + 1;
  }
  return calls;
}

/** A `background` list's layers, top first, when it has several: the last paints as `background` under the others (`backgroundLayers`). */
export function cssBackgroundLayers(value: string): string[] | undefined {
  if (!value.includes("gradient(")) return undefined;
  const parts = splitLayers(value);
  return parts.length > 1 ? parts : undefined;
}

/**
 * CSS conveniences with a native form: `backdropBlur`/`backdropFilter` become a plain
 * glass blur (no lens, no rim) with its colour functions, `filter: "blur(…)"` an object or
 * a list of functions, and several backgrounds (`backgroundLayers`, or a comma list of
 * gradients in `background`) a bottom `background` under resolved `backgroundLayers` (first
 * on top, as in CSS).
 */
function resolveCssLayers(style: StateStyle, selected: ThemeDefinition, state: boolean): void {
  if (style.backdropBlur !== undefined || style.backdropFilter !== undefined) {
    const steps = typeof style.backdropFilter === "string" ? parseCssFilter(style.backdropFilter, "backdropFilter") : [];
    if (steps.some(step => "dropShadow" in step)) throw new TypeError("backdropFilter supports blur() and the colour functions only, got drop-shadow()");
    // The blurs before any colour function are the glass's own, one blur whose variance is theirs
    // added; the rest run after it in order (a later blur composes with it as the runtime does).
    let lead = 0, variance = 0;
    for (; lead < steps.length && "blur" in steps[lead]!; lead++) variance += (steps[lead] as { blur: number }).blur ** 2;
    const rest = steps.slice(lead).filter(step => !("blur" in step) || step.blur) as BackdropFilterFunction[];
    const blur = style.backdropBlur ?? (lead > 0 ? Math.sqrt(variance) : undefined);
    // A lone saturate() after the blur keeps the glass's own `saturate`; more functions run as a list.
    const only = rest.length === 1 && "saturate" in rest[0]! ? rest[0].saturate : undefined;
    if (blur !== undefined || rest.length) {
      style.glass = { blur: blur ?? 0, ...(only !== undefined ? { saturate: only } : rest.length ? { filter: rest } : {}), ...style.glass };
    }
    delete style.backdropBlur;
    delete style.backdropFilter;
  }
  if (style.filter !== undefined) {
    const value = style.filter;
    // An object with colour functions runs its keys in the order they are written.
    const filter = typeof value === "string" ? nativeFilter(checkedFilters.get(value) ?? parseCssFilter(value, "filter"))
      : Array.isArray(value) ? nativeFilter(value)
      : value && typeof value === "object" && Object.keys(value).some(key => COLOR_FILTER_KEYS.has(key))
        ? nativeFilter(Object.entries(value).map(([key, amount]) => ({ [key]: amount }) as FilterFunction))
        : value;
    const resolve = (step: FilterObject): FilterObject => typeof step.dropShadow?.color === "string"
      ? { ...step, dropShadow: { ...step.dropShadow, color: /^\s*currentcolor\s*$/i.test(step.dropShadow.color) ? "currentColor" : cssColorIn(step.dropShadow.color, selected) } }
      : step;
    // No function left is `none`: a state keeps it, as it clears the base filter; a base style
    // drops it, as a filter there costs culling.
    if (filter === undefined) {
      if (state) style.filter = [];
      else delete style.filter;
    } else style.filter = Array.isArray(filter) ? filter.map(step => resolve(step as FilterObject) as FilterFunction) : filter && typeof filter === "object" ? resolve(filter) : filter;
  }
  // Per-side border colours (CSS border-top-color and kin), each a theme token or CSS colour.
  if (style.borderColors && typeof style.borderColors === "object") {
    style.borderColors = Object.fromEntries(Object.entries(style.borderColors).filter(([, value]) => typeof value === "string")
      .map(([side, value]) => [side, cssColorIn(value as string, selected)]));
  }
  if (style.maskImage !== undefined) {
    const value = style.maskImage;
    const gradient = typeof value === "string" && GRADIENT.test(value) ? parseGradient(value) : value;
    if (gradient && typeof gradient === "object") style.maskImage = normalizeGradient(gradient, value => cssColorIn(value, selected));
    else delete style.maskImage;
  }
  let layers: (string | Gradient)[] | undefined = style.backgroundLayers ? [...style.backgroundLayers] : undefined;
  const parts = typeof style.background === "string" ? cssBackgroundLayers(style.background) : undefined;
  if (parts) {
    style.background = parts.at(-1)!;
    layers = [...(layers ?? []), ...parts.slice(0, -1)];
  }
  if (!layers) return;
  const colour = (value: string) => cssColorIn(value, selected);
  style.backgroundLayers = layers.map(layer => {
    const gradient = typeof layer === "string" && GRADIENT.test(layer) ? parseGradient(layer) : layer;
    return gradient && typeof gradient === "object" ? normalizeGradient(gradient, colour) : colour(gradient as string);
  });
}

/** `textShadow`'s largest blur and `boxShadow`'s most layers, as native validates them (protocol/style_validation.rs). */
const MAX_TEXT_SHADOW_BLUR = 200, MAX_BOX_SHADOWS = 8;

/**
 * Whether a style can hold the CSS text `value` for `key` (an enum key, a colour, a paint, a shadow or
 * a filter). One it cannot hold throws when the style compiles or natively; a style sheet drops the
 * declaration instead, as CSS does.
 */
export function acceptsStyleValue(key: string, value: string): boolean {
  try {
    if (key === "boxShadow") {
      const layers = parseBoxShadow(value);
      for (const { color } of layers) cssColorIn(color, lightTheme);
      remember(checkedShadows, value, layers);
      return layers.length <= MAX_BOX_SHADOWS;
    }
    if (key === "filter") {
      const steps = parseCssFilter(value, "filter");
      for (const step of steps) if ("dropShadow" in step && step.dropShadow.color !== "currentColor") cssColorIn(step.dropShadow.color!, lightTheme);
      remember(checkedFilters, value, steps);
      return true;
    }
    if (key === "color") {
      cssColorIn(value, lightTheme);
      return true;
    }
    const values = STYLE_KEYS.find(([name]) => name === key)?.[1];
    if (values) return values.includes(value);
    const { textShadow } = resolveThemeStyleUncached({ [key]: value }, lightTheme);
    return ((textShadow as TextShadow | undefined)?.blur ?? 0) <= MAX_TEXT_SHADOW_BLUR;
  } catch {
    return false;
  }
}

/** Whether Tarve has a form for every property of `style` (CSS `@supports`), written as `style` props are. */
export function acceptsStyle(style: Record<string, unknown>): boolean {
  const entries = Object.entries(canonicalizeIntrinsicStyle(style as never)).filter(([, value]) => value !== undefined);
  return entries.length > 0 && entries.every(([key, value]) => {
    const known = STYLE_KEYS.find(([name]) => name === key);
    return known !== undefined && (!known[1] || known[1].includes(value as string));
  });
}

/** What `acceptsStyleValue` parsed lately: the style compiles right after, and reads it instead of parsing the text again. */
const checkedShadows = new Map<string, BoxShadow[]>();
const checkedFilters = new Map<string, FilterFunction[]>();
function remember<T>(checked: Map<string, T>, value: string, parsed: T): void {
  if (checked.size >= 256) checked.clear();
  checked.set(value, parsed);
}

function resolveThemeStyleUncached(style: Style, selected: ThemeDefinition): Style {
  const resolved: Style = { ...style };
  resolveCssLayers(resolved, selected, false);
  for (const key of Object.keys(resolved) as (keyof Style)[]) {
    const value = resolved[key];
    if (typeof value === "string") (resolved as Record<string, unknown>)[key] = resolveStyleString(key, value, selected);
  }
  resolveShadowColors(resolved, selected);
  for (let index = 0; index < STATE_KEYS.length; index++) {
    const state = STATE_KEYS[index]!;
    const value = style[state];
    if (!value) continue;
    const next = { ...value };
    resolveCssLayers(next, selected, true);
    for (const key of Object.keys(next) as (keyof typeof next)[]) {
      const stateValue = next[key];
      if (typeof stateValue === "string") {
        (next as Record<string, unknown>)[key] = resolveStyleString(key, stateValue, selected);
      }
    }
    resolveShadowColors(next, selected);
    resolved[state] = next;
  }
  if (style.animation) {
    const frame = (values: StateStyle | undefined) => {
      if (!values) return undefined;
      const next = { ...values };
      for (const key of Object.keys(next) as (keyof StateStyle)[]) {
        const value = next[key];
        if (typeof value === "string") (next as Record<string, unknown>)[key] = resolveStyleString(key, value, selected);
      }
      resolveShadowColors(next, selected);
      return next;
    };
    const { from, to, ...timing } = style.animation;
    resolved.animation = { ...timing, from: frame(from as StateStyle) as StyleAnimation["from"], ...(to ? { to: frame(to as StateStyle) as StyleAnimation["to"] } : {}) };
  }
  return resolved;
}

export type ButtonVariant = "default" | "secondary" | "outline" | "ghost" | "destructive";
export const buttonVariants: Record<ButtonVariant, Style> = {
  default: {
    background: theme.colors.primary,
    foreground: theme.colors.primaryForeground,
    hover: { background: theme.colors.primaryHover },
    active: { background: theme.colors.primaryActive },
  },
  secondary: {
    background: theme.colors.secondary,
    foreground: theme.colors.secondaryForeground,
    hover: { background: theme.colors.secondaryHover },
    active: { background: theme.colors.secondaryActive },
  },
  outline: {
    background: theme.colors.input,
    foreground: theme.colors.foreground,
    borderColor: theme.colors.border,
    borderWidth: 1,
    hover: { background: theme.colors.muted },
    active: { background: theme.colors.secondaryActive },
  },
  ghost: {
    background: "#00000000",
    foreground: theme.colors.foreground,
    hover: { background: theme.colors.muted },
    active: { background: theme.colors.secondaryActive },
  },
  destructive: {
    background: theme.colors.destructive,
    foreground: theme.colors.destructiveForeground,
    hover: { background: theme.colors.destructiveHover },
    active: { background: theme.colors.destructiveActive },
  },
};
