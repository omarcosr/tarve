import type { Insets, Length, MotionEasing, Style, Transform, GradientSide, LinearGradient } from "./protocol";
import { theme } from "./theme";
import { PALETTE } from "./tailwind-palette";
import { LogicalCascade, logicalSide } from "./reconciler/variants";
import { type Side, UNIT, BASE_FONT, SIDES, LOGICAL_SIDES, SHADES, NAMED_COLORS, FONT_SIZES, FONT_WEIGHTS, FONT_FAMILIES, LEADING, TRACKING, RADII, CONTAINERS, SHADOWS, TEXT_SHADOWS, BLURS, OBJECT_FITS, INSET_SHADOWS, EASINGS, CURSORS, BORDER_STYLES, OVERFLOWS, WHITESPACE, STATE_VARIANTS, WRAPPER_VARIANTS } from "./tailwind-tables";

/**
 * Tailwind utility classes compiled to Tarve styles, with no CSS and no DOM.
 * `className="flex items-center gap-2 p-4 bg-zinc-900 hover:bg-zinc-800"`
 * becomes the equivalent `style` object at the JSX call site; `tw()` does the
 * same for component `style` props. Only what the native protocol can paint is
 * mapped: there are no media queries, so responsive (`md:`) and `dark:`
 * variants are dropped, and per-corner radii fall back to nothing.
 */

type Out = Record<string, unknown>;


const STATIC: Record<string, Out> = {
  flex: { display: "flex" }, "inline-flex": { display: "flex" }, grid: { display: "grid" }, "inline-grid": { display: "grid" },
  block: { display: "block" }, hidden: { display: "none" },
  "flex-row": { direction: "row" }, "flex-row-reverse": { direction: "row-reverse" },
  "flex-col": { direction: "column" }, "flex-col-reverse": { direction: "column-reverse" },
  "flex-wrap": { wrap: true }, "flex-nowrap": { wrap: false }, "flex-wrap-reverse": { wrap: "reverse" },
  "order-first": { order: -9999 }, "order-last": { order: 9999 }, "order-none": { order: 0 },
  "grid-flow-row": { autoFlow: "row" }, "grid-flow-col": { autoFlow: "column" }, "grid-flow-dense": { autoFlow: "dense" },
  "grid-flow-row-dense": { autoFlow: "row dense" }, "grid-flow-col-dense": { autoFlow: "column dense" },
  visible: { visibility: "visible" }, invisible: { visibility: "hidden" },
  "flex-1": { flex: 1 }, "flex-auto": { flex: "1 1 auto" }, "flex-initial": { flex: "0 1 auto" }, "flex-none": { flex: "none" },
  grow: { grow: 1 }, "grow-0": { grow: 0 }, shrink: { shrink: 1 }, "shrink-0": { shrink: 0 },
  "flex-grow": { grow: 1 }, "flex-grow-0": { grow: 0 }, "flex-shrink": { shrink: 1 }, "flex-shrink-0": { shrink: 0 },
  "items-start": { align: "flex-start" }, "items-center": { align: "center" }, "items-end": { align: "flex-end" }, "items-stretch": { align: "stretch" }, "items-baseline": { align: "baseline" },
  "self-auto": { alignSelf: undefined }, "self-start": { alignSelf: "flex-start" }, "self-center": { alignSelf: "center" }, "self-end": { alignSelf: "flex-end" }, "self-stretch": { alignSelf: "stretch" }, "self-baseline": { alignSelf: "baseline" },
  "content-start": { alignContent: "flex-start" }, "content-center": { alignContent: "center" }, "content-end": { alignContent: "flex-end" }, "content-stretch": { alignContent: "stretch" },
  "content-between": { alignContent: "between" }, "content-around": { alignContent: "around" }, "content-evenly": { alignContent: "evenly" },
  "justify-items-start": { justifyItems: "start" }, "justify-items-center": { justifyItems: "center" }, "justify-items-end": { justifyItems: "end" }, "justify-items-stretch": { justifyItems: "stretch" },
  "justify-self-auto": { justifySelf: undefined }, "justify-self-start": { justifySelf: "flex-start" }, "justify-self-center": { justifySelf: "center" }, "justify-self-end": { justifySelf: "flex-end" }, "justify-self-stretch": { justifySelf: "stretch" },
  "place-items-start": { align: "start", justifyItems: "start" }, "place-items-center": { align: "center", justifyItems: "center" }, "place-items-end": { align: "end", justifyItems: "end" }, "place-items-stretch": { align: "stretch", justifyItems: "stretch" },
  "place-content-start": { alignContent: "start", justify: "start" }, "place-content-center": { alignContent: "center", justify: "center" }, "place-content-end": { alignContent: "end", justify: "end" },
  "place-content-between": { alignContent: "between", justify: "between" }, "place-content-around": { alignContent: "around", justify: "around" }, "place-content-evenly": { alignContent: "evenly", justify: "evenly" }, "place-content-stretch": { alignContent: "stretch", justify: "stretch" },
  "place-self-auto": { alignSelf: undefined, justifySelf: undefined }, "place-self-start": { alignSelf: "start", justifySelf: "start" }, "place-self-center": { alignSelf: "center", justifySelf: "center" }, "place-self-end": { alignSelf: "end", justifySelf: "end" }, "place-self-stretch": { alignSelf: "stretch", justifySelf: "stretch" },
  "justify-stretch": { justify: "stretch" }, "text-justify": { textAlign: "justify" },
  group: { group: true }, "pointer-events-none": { pointerEvents: "none" },
  "origin-center": { transform: { originX: 0.5, originY: 0.5 } }, "origin-top": { transform: { originX: 0.5, originY: 0 } }, "origin-top-right": { transform: { originX: 1, originY: 0 } },
  "origin-right": { transform: { originX: 1, originY: 0.5 } }, "origin-bottom-right": { transform: { originX: 1, originY: 1 } }, "origin-bottom": { transform: { originX: 0.5, originY: 1 } },
  "origin-bottom-left": { transform: { originX: 0, originY: 1 } }, "origin-left": { transform: { originX: 0, originY: 0.5 } }, "origin-top-left": { transform: { originX: 0, originY: 0 } },
  "justify-start": { justify: "flex-start" }, "justify-center": { justify: "center" }, "justify-end": { justify: "flex-end" }, "justify-between": { justify: "between" },
  "justify-around": { justify: "around" }, "justify-evenly": { justify: "evenly" },
  relative: { position: "relative" }, absolute: { position: "absolute" }, static: { position: "relative" }, sticky: { position: "sticky" },
  // Visually hidden, still in the tree for assistive technology, as Tailwind's `sr-only`.
  "sr-only": { position: "absolute", width: 1, height: 1, padding: 0, margin: -1, overflow: "hidden", whiteSpace: "nowrap" },
  "pointer-events-auto": { pointerEvents: "auto" }, "transition-none": { transition: undefined },
  italic: { fontStyle: "italic" }, "not-italic": { fontStyle: "normal" },
  "text-left": { textAlign: "left" }, "text-start": { textAlign: "start" }, "text-center": { textAlign: "center" },
  "text-right": { textAlign: "right" }, "text-end": { textAlign: "end" },
  "text-ellipsis": { textOverflow: "ellipsis" }, "text-clip": { textOverflow: "clip" },
  truncate: { overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
  uppercase: { textTransform: "uppercase" }, lowercase: { textTransform: "lowercase" },
  capitalize: { textTransform: "capitalize" }, "normal-case": { textTransform: "none" },
  underline: { textDecoration: "underline" }, overline: { textDecoration: "overline" },
  "line-through": { textDecoration: "line-through" }, "no-underline": { textDecoration: "none" },
  "decoration-solid": { textDecorationStyle: "solid" }, "decoration-double": { textDecorationStyle: "double" },
  "decoration-dotted": { textDecorationStyle: "dotted" }, "decoration-dashed": { textDecorationStyle: "dashed" }, "decoration-wavy": { textDecorationStyle: "wavy" },
  "decoration-auto": { textDecorationThickness: "auto" }, "underline-offset-auto": { textUnderlineOffset: "auto" },
  "break-normal": { wordBreak: "normal", overflowWrap: "normal" }, "break-words": { overflowWrap: "break-word" },
  "break-all": { wordBreak: "break-all" }, "break-keep": { wordBreak: "keep-all" },
  "wrap-normal": { overflowWrap: "normal" }, "wrap-break-word": { overflowWrap: "break-word" }, "wrap-anywhere": { overflowWrap: "anywhere" },
  "tabular-nums": { fontVariantNumeric: "tabular-nums" }, "normal-nums": { fontVariantNumeric: "normal" },
  "slashed-zero": { fontVariantNumeric: "slashed-zero" },
  "select-none": { userSelect: "none" }, "select-text": { userSelect: "text" }, "select-all": { userSelect: "all" }, "select-auto": { userSelect: "auto" },
  "aspect-square": { aspectRatio: 1 }, "aspect-video": { aspectRatio: 16 / 9 },
  "col-span-full": { gridColumn: "1 / -1" }, "row-span-full": { gridRow: "1 / -1" },
  "outline-none": { outlineStyle: "none" }, "outline-hidden": { outlineStyle: "none" }, "outline-solid": { outlineStyle: "solid" }, "outline-dashed": { outlineStyle: "dashed" }, "outline-dotted": { outlineStyle: "dotted" },
  "line-clamp-none": { lineClamp: undefined },
  "shadow-none": { boxShadow: "none" },
  "filter-none": { filter: undefined }, "backdrop-filter-none": { glass: undefined },
};

function arbitrary(value: string): string | undefined {
  return value.length > 2 && value.startsWith("[") && value.endsWith("]") ? value.slice(1, -1).replace(/_/g, " ") : undefined;
}

function px(raw: string): number | undefined {
  const match = /^(-?\d*\.?\d+)(px|rem|em)?$/.exec(raw);
  if (!match) return undefined;
  const number = Number(match[1]);
  return match[2] === "rem" || match[2] === "em" ? number * BASE_FONT : number;
}

/** A spacing-scale value as px, or a length (`full`, `1/2`, `auto`, `[50%]`). */
function length(value: string, allowAuto = true): Length | undefined {
  const raw = arbitrary(value);
  if (raw !== undefined) return /^-?\d*\.?\d+%$/.test(raw) ? raw as `${number}%` : px(raw);
  if (value === "full") return "100%";
  if (value === "auto") return allowAuto ? "auto" : undefined;
  if (value === "px") return 1;
  const fraction = /^(\d+)\/(\d+)$/.exec(value);
  if (fraction) return `${Math.round((Number(fraction[1]) / Number(fraction[2])) * 1e6) / 1e4}%`;
  const number = /^\d*\.?\d+$/.test(value) ? Number(value) : undefined;
  return number === undefined ? undefined : number * UNIT;
}

function number(value: string): number | undefined {
  const raw = arbitrary(value) ?? value;
  return /^-?\d*\.?\d+$/.test(raw) ? Number(raw) : undefined;
}

function alpha(hex: string, opacity: number): string {
  const channel = Math.round(Math.max(0, Math.min(1, opacity)) * 255).toString(16).padStart(2, "0");
  return (hex.length === 4 ? "#" + [...hex.slice(1)].map(c => c + c).join("") : hex) + channel;
}

const camel = (name: string) => name.replace(/-([a-z])/g, (_, c: string) => c.toUpperCase());

/** Colours an app adds to the palette (Tailwind v4's `@theme { --color-<name>: … }`). */
const themeColors = new Map<string, string>();

/**
 * Extends the Tailwind utilities with an app's own theme, as Tailwind v4's `@theme` block does:
 * `extendTailwind({ colors: { lead: "#ff0000" } })` makes `bg-lead`, `text-lead/50` and
 * `ring-lead` work. Values are CSS colours; later calls add to or replace earlier names.
 */
export function extendTailwind(theme: { colors?: Record<string, string> }): void {
  for (const [name, value] of Object.entries(theme.colors ?? {})) {
    if (!/^[a-z][\w-]*$/i.test(name) || typeof value !== "string" || !value.trim()) throw new TypeError(`extendTailwind: invalid colour ${name}`);
    themeColors.set(name, value.trim());
  }
  cache.clear();
}

/** `value` at `opacity` percent, as Tailwind v4 writes one that is not hex. */
function translucent(value: string, opacity: number): string {
  return value.startsWith("#") ? alpha(value, opacity / 100) : `color-mix(in oklab, ${value} ${Math.max(0, Math.min(100, opacity))}%, transparent)`;
}

/** Palette (`red-500`, `white`, `red-500/50`), theme token (`primary`, `muted-foreground`) or arbitrary colour. */
function color(value: string): string | undefined {
  const raw = arbitrary(value);
  if (raw !== undefined) return raw;
  const slash = value.lastIndexOf("/");
  // `[#fff]/50`: an arbitrary colour with an opacity modifier.
  if (slash > 0 && value[slash - 1] === "]") {
    const inner = arbitrary(value.slice(0, slash));
    const opacity = number(value.slice(slash + 1));
    if (inner === undefined || opacity === undefined) return undefined;
    return translucent(inner, opacity);
  }
  const opacity = slash > 0 ? number(value.slice(slash + 1)) : undefined;
  const name = slash > 0 && opacity !== undefined ? value.slice(0, slash) : value;
  let resolved = themeColors.get(name) ?? NAMED_COLORS[name];
  if (resolved === undefined) {
    const dash = name.lastIndexOf("-");
    const family = PALETTE[name.slice(0, dash)];
    const shade = SHADES.indexOf(name.slice(dash + 1));
    if (family && shade >= 0) resolved = "#" + family.split(" ")[shade];
  }
  if (resolved === undefined) resolved = (theme.colors as Record<string, string>)[camel(name)];
  if (resolved === undefined || opacity === undefined) return resolved;
  // Theme tokens resolve per theme later; the reconciler applies the opacity then.
  if (resolved.startsWith("var(")) return `${resolved}/${Math.max(0, Math.min(100, opacity))}`;
  return translucent(resolved, opacity);
}

function setInsets(out: Out, key: "padding" | "margin" | "borderWidth", sides: readonly Side[] | "all", value: number | "auto"): void {
  if (sides === "all") { out[key] = value; return; }
  const current = out[key] as Insets | "auto" | undefined;
  const next: Record<string, number | "auto"> = typeof current === "number" || current === "auto"
    ? { top: current, right: current, bottom: current, left: current }
    : { ...(current ?? {}) };
  for (const side of sides) next[side] = value;
  out[key] = next;
}

function setTransform(out: Out, patch: Transform): void {
  out.transform = { ...(typeof out.transform === "object" && out.transform ? out.transform as Transform : {}), ...patch };
}

/**
 * Transition pieces collect until the class list is compiled: as in CSS, `duration-*`,
 * `delay-*` and `ease-*` only animate once there is a duration (`transition` brings
 * Tailwind's 150ms ease-in-out; `duration-*` alone animates everything, CSS's default).
 */
function setTransition(out: Out, patch: { duration?: number; delay?: number; easing?: MotionEasing }): void {
  out[TRANSITION] = { ...(out[TRANSITION] as object | undefined), ...patch };
}

function finishTransition(out: Out): void {
  const pending = out[TRANSITION] as { duration?: number; delay?: number; easing?: MotionEasing } | undefined;
  if (!pending) return;
  delete out[TRANSITION];
  if (pending.duration === undefined || pending.duration <= 0) return;
  out.transition = { all: pending };
}

function fontSizeOf(out: Out): number {
  return typeof out.fontSize === "number" ? out.fontSize : theme.font.size || BASE_FONT;
}

type Handler = (out: Out, value: string, negative: boolean) => void;

function insetHandler(key: "padding" | "margin", sides: readonly Side[] | "all"): Handler {
  return (out, value, negative) => {
    // CSS auto margins (`mx-auto` centres a box); padding has no auto.
    if (value === "auto" && key === "margin") { setInsets(out, key, sides, "auto"); return; }
    const resolved = length(value, false);
    if (typeof resolved === "number") setInsets(out, key, sides, negative ? -resolved : resolved);
  };
}

/** Widths also take the container scale (`w-xs` = 20rem). */
function containerHandler(key: string, allowAuto = true): Handler {
  const plain = lengthHandler(key, allowAuto);
  return (out, value, negative) => {
    const named = CONTAINERS[value];
    if (named !== undefined) out[key] = named; else plain(out, value, negative);
  };
}

function lengthHandler(key: string, allowAuto = true): Handler {
  return (out, value, negative) => {
    const resolved = length(value, allowAuto);
    if (resolved !== undefined) out[key] = negative && typeof resolved === "number" ? -resolved : resolved;
  };
}

function offsetHandler(keys: readonly string[]): Handler {
  return (out, value, negative) => {
    const resolved = length(value);
    if (resolved === undefined) return;
    for (const key of keys) out[key] = negative && typeof resolved === "number" ? -resolved : resolved;
  };
}

function borderSideHandler(sides: readonly Side[]): Handler {
  return (out, value) => {
    const width = value === "" ? 1 : px(arbitrary(value) ?? value);
    if (width !== undefined) setInsets(out, "borderWidth", sides, width);
  };
}

const HANDLERS: Record<string, Handler> = {
  p: insetHandler("padding", "all"), m: insetHandler("margin", "all"),
  w: containerHandler("width"), h: lengthHandler("height"),
  "min-w": containerHandler("minWidth", false), "min-h": lengthHandler("minHeight", false),
  "max-h": lengthHandler("maxHeight", false),
  "max-w": (out, value) => {
    if (value === "none") { out.maxWidth = undefined; return; }
    const resolved = CONTAINERS[value] ?? length(value, false);
    if (resolved !== undefined) out.maxWidth = resolved;
  },
  // Logical offsets: the left, or the right under `textDirection: "rtl"` (the reconciler folds them).
  start: offsetHandler(["insetInlineStart"]), end: offsetHandler(["insetInlineEnd"]),
  // `space-x-*`/`space-y-*` put margins between siblings; a flex gap is the same spacing.
  "space-x": lengthHandler("columnGap", false), "space-y": lengthHandler("rowGap", false),
  object: (out, value) => { if (OBJECT_FITS.has(value)) out.objectFit = value; },
  animate: (out, value) => { if (value === "spin") out.spin = 1000; else if (value === "none") out.spin = undefined; },
  "backdrop-blur": (out, value) => {
    const blur = value === "" ? 8 : BLURS[value] ?? px(arbitrary(value) ?? "");
    if (blur !== undefined) setGlass(out, { blur });
  },
  blur: (out, value) => {
    const blur = value === "" ? 8 : BLURS[value] ?? px(arbitrary(value) ?? "");
    if (blur !== undefined) setFilter(out, "blur", blur || undefined);
  },
  grayscale: (out, value) => setFilter(out, "grayscale", filterAmount(value, 1)),
  sepia: (out, value) => setFilter(out, "sepia", filterAmount(value, 1)),
  invert: (out, value) => setFilter(out, "invert", filterAmount(value, 1)),
  saturate: (out, value) => setFilter(out, "saturate", filterAmount(value)),
  brightness: (out, value) => setFilter(out, "brightness", filterAmount(value)),
  contrast: (out, value) => setFilter(out, "contrast", filterAmount(value)),
  "hue-rotate": (out, value, negative) => setFilter(out, "hueRotate", filterAngle(value, negative)),
  "backdrop-saturate": (out, value) => setBackdropFilter(out, "saturate", filterAmount(value)),
  "backdrop-grayscale": (out, value) => setBackdropFilter(out, "grayscale", filterAmount(value, 1)),
  "backdrop-sepia": (out, value) => setBackdropFilter(out, "sepia", filterAmount(value, 1)),
  "backdrop-invert": (out, value) => setBackdropFilter(out, "invert", filterAmount(value, 1)),
  "backdrop-brightness": (out, value) => setBackdropFilter(out, "brightness", filterAmount(value)),
  "backdrop-contrast": (out, value) => setBackdropFilter(out, "contrast", filterAmount(value)),
  "backdrop-opacity": (out, value) => setBackdropFilter(out, "opacity", filterAmount(value)),
  "backdrop-hue-rotate": (out, value, negative) => setBackdropFilter(out, "hueRotate", filterAngle(value, negative)),
  "text-shadow": (out, value) => {
    const named = TEXT_SHADOWS[value];
    if (named !== undefined) { out.textShadow = named; return; }
    const c = color(value);
    if (c !== undefined) pendingShadow(out).text = c;
  },
  size: (out, value) => {
    const resolved = length(value);
    if (resolved !== undefined) { out.width = resolved; out.height = resolved; }
  },
  gap: lengthHandler("gap", false), "gap-x": lengthHandler("columnGap", false), "gap-y": lengthHandler("rowGap", false),
  top: offsetHandler(["top"]), right: offsetHandler(["right"]), bottom: offsetHandler(["bottom"]), left: offsetHandler(["left"]),
  inset: offsetHandler(["top", "right", "bottom", "left"]), "inset-x": offsetHandler(["left", "right"]), "inset-y": offsetHandler(["top", "bottom"]),
  z: (out, value, negative) => {
    const resolved = number(value);
    if (resolved !== undefined) out.zIndex = negative ? -resolved : resolved;
  },
  order: (out, value, negative) => {
    const resolved = number(value);
    if (resolved !== undefined && Number.isInteger(resolved)) out.order = negative ? -resolved : resolved;
  },
  flex: (out, value) => {
    const raw = arbitrary(value);
    if (raw !== undefined) out.flex = /^\d+$/.test(raw) ? Number(raw) : raw;
  },
  grow: (out, value) => { const n = number(value); if (n !== undefined) out.grow = n; },
  shrink: (out, value) => { const n = number(value); if (n !== undefined) out.shrink = n; },
  basis: lengthHandler("basis"),
  "grid-cols": (out, value) => {
    const raw = arbitrary(value);
    if (raw !== undefined) out.columns = raw;
    else if (/^\d+$/.test(value)) out.columns = Number(value);
  },
  "grid-rows": (out, value) => {
    const raw = arbitrary(value);
    if (raw !== undefined) out.rows = raw;
    else if (/^\d+$/.test(value)) out.rows = Number(value);
  },
  "col-span": (out, value) => { if (/^\d+$/.test(value)) out.gridColumn = `span ${value}`; },
  "row-span": (out, value) => { if (/^\d+$/.test(value)) out.gridRow = `span ${value}`; },
  "col-start": (out, value) => { if (/^\d+$/.test(value)) out.gridColumn = Number(value); },
  "row-start": (out, value) => { if (/^\d+$/.test(value)) out.gridRow = Number(value); },
  text: (out, value) => {
    // `text-sm/6`: font size with its own line height (a scale step or a `leading-*` name).
    const slash = value.indexOf("/");
    const size = FONT_SIZES[slash > 0 ? value.slice(0, slash) : value];
    if (size) {
      out.fontSize = size[0];
      out.lineHeight = Math.round((size[1] / size[0]) * 1000) / 1000;
      if (slash > 0) HANDLERS.leading!(out, value.slice(slash + 1), false);
      return;
    }
    const raw = arbitrary(value);
    if (raw !== undefined) {
      const resolved = px(raw);
      if (resolved !== undefined) out.fontSize = resolved;
      else out.foreground = raw;
      return;
    }
    const resolved = color(value);
    if (resolved !== undefined) out.foreground = resolved;
  },
  font: (out, value) => {
    const weight = FONT_WEIGHTS[value];
    if (weight !== undefined) { out.fontWeight = weight; return; }
    const raw = arbitrary(value);
    if (raw !== undefined) { if (/^\d+$/.test(raw)) out.fontWeight = Number(raw); else out.fontFamily = raw; return; }
    const family = FONT_FAMILIES[value];
    if (family !== undefined) out.fontFamily = family;
  },
  leading: (out, value) => {
    const named = LEADING[value];
    if (named !== undefined) { out.lineHeight = named; return; }
    const raw = arbitrary(value);
    if (raw !== undefined && /^\d*\.?\d+$/.test(raw)) { out.lineHeight = Number(raw); return; }
    const resolved = raw !== undefined ? px(raw) : length(value, false);
    if (typeof resolved === "number") out.lineHeight = `${resolved}px`;
  },
  indent: (out, value, negative) => {
    const resolved = length(value, false);
    if (typeof resolved === "number") out.textIndent = negative ? -resolved : resolved;
  },
  decoration: (out, value) => {
    const thickness = px(arbitrary(value) ?? value);
    if (thickness !== undefined) { out.textDecorationThickness = thickness; return; }
    const resolved = color(value);
    if (resolved !== undefined) out.textDecorationColor = resolved;
  },
  "underline-offset": (out, value, negative) => {
    const offset = px(arbitrary(value) ?? value);
    if (offset !== undefined) out.textUnderlineOffset = negative ? -offset : offset;
  },
  tracking: (out, value, negative) => {
    const em = TRACKING[value];
    if (em !== undefined) { out.letterSpacing = Math.round(em * fontSizeOf(out) * 100) / 100; return; }
    const raw = arbitrary(value) ?? "";
    const ems = /^(-?\d*\.?\d+)em$/.exec(raw);
    const resolved = ems ? Math.round(Number(ems[1]) * fontSizeOf(out) * 100) / 100 : px(raw);
    if (resolved !== undefined) out.letterSpacing = negative ? -resolved : resolved;
  },
  "line-clamp": (out, value) => {
    const n = number(value);
    if (n !== undefined) { out.lineClamp = n; out.overflow = "hidden"; }
  },
  whitespace: (out, value) => { if (WHITESPACE.has(value)) out.whiteSpace = value; },
  bg: (out, value) => {
    const direction = /^(?:gradient|linear)-to-(t|tr|r|br|b|bl|l|tl)$/.exec(value);
    if (direction) { gradientOf(out).to = GRADIENT_SIDES[direction[1]!]; return; }
    const angle = /^linear-(\d+)$/.exec(value);
    if (angle) { gradientOf(out).angle = Number(angle[1]); return; }
    if (value === "radial") { gradientOf(out).shape = "radial"; return; }
    const conic = /^conic(?:-(\d+))?$/.exec(value);
    if (conic) { gradientOf(out).shape = "conic"; gradientOf(out).angle = conic[1] ? Number(conic[1]) : 0; return; }
    const resolved = color(value);
    if (resolved !== undefined) out.background = resolved;
  },
  from: (out, value) => gradientStop(out, "from", value),
  via: (out, value) => gradientStop(out, "via", value),
  to: (out, value) => gradientStop(out, "stop", value),
  border: (out, value) => {
    if (value === "") { setInsets(out, "borderWidth", "all", 1); return; }
    if (BORDER_STYLES.has(value)) { out.borderStyle = value; return; }
    const dash = value.indexOf("-");
    const head = dash < 0 ? value : value.slice(0, dash);
    // `border-s`, `border-e-2`, `border-s-red-500`: the logical side's width or colour.
    const logical = LOGICAL_SIDES[head];
    if (logical) {
      const rest = dash < 0 ? "" : value.slice(dash + 1);
      const width = rest === "" ? 1 : px(arbitrary(rest) ?? rest);
      if (width !== undefined) { out[`border${logical}Width`] = width; return; }
      const resolved = color(rest);
      if (resolved !== undefined) out[`border${logical}Color`] = resolved;
      return;
    }
    const sides = head.length === 1 ? SIDES[head] : undefined;
    if (sides && sides !== "all" && (dash < 0 || /^(\d|\[)/.test(value.slice(dash + 1)))) {
      borderSideHandler(sides)(out, dash < 0 ? "" : value.slice(dash + 1), false);
      return;
    }
    const width = px(arbitrary(value) ?? value);
    if (width !== undefined) { setInsets(out, "borderWidth", "all", width); return; }
    const resolved = color(value);
    if (resolved !== undefined) out.borderColor = resolved;
  },
  rounded: (out, value) => {
    // `rounded-t-lg`: a side or corner prefix, then the size (`rounded-t` alone is the default size).
    const dash = value.indexOf("-");
    const head = dash < 0 ? value : value.slice(0, dash);
    const corners = CORNERS[head];
    const size = corners ? (dash < 0 ? "" : value.slice(dash + 1)) : value;
    const resolved = RADII[size] ?? px(arbitrary(size) ?? "");
    if (resolved === undefined) return;
    const logical = LOGICAL_CORNERS[head];
    if (logical) { for (const corner of logical) out[corner] = resolved; return; }
    if (!corners) { out.radius = resolved; return; }
    const current = out.radius;
    const next: Record<Corner, number> = typeof current === "number"
      ? { topLeft: current, topRight: current, bottomRight: current, bottomLeft: current }
      : { topLeft: 0, topRight: 0, bottomRight: 0, bottomLeft: 0, ...(current as Partial<Record<Corner, number>> | undefined) };
    for (const corner of corners) next[corner] = resolved;
    const values = Object.values(next);
    out.radius = values.every(v => v === values[0]) ? values[0] : next;
  },
  opacity: (out, value) => {
    const n = number(value);
    if (n !== undefined) out.opacity = arbitrary(value) !== undefined ? n : n / 100;
  },
  shadow: (out, value) => {
    const named = SHADOWS[value] ?? arbitrary(value);
    if (named !== undefined) { out.boxShadow = named; return; }
    const c = color(value);
    if (c !== undefined) pendingShadow(out).box = c;
  },
  "inset-shadow": (out, value) => {
    const named = INSET_SHADOWS[value] ?? arbitrary(value);
    if (named !== undefined) { out.boxShadow = named; return; }
    const c = color(value);
    if (c !== undefined) pendingShadow(out).box = c;
  },
  cursor: (out, value) => { if (CURSORS.has(value)) out.cursor = value; },
  overflow: (out, value) => { if (OVERFLOWS.has(value)) out.overflow = value; },
  "overflow-x": (out, value) => { if (OVERFLOWS.has(value)) out.overflowX = value; },
  "overflow-y": (out, value) => { if (OVERFLOWS.has(value)) out.overflowY = value; },
  scale: (out, value, negative) => {
    const n = number(value);
    if (n !== undefined) setTransform(out, { scale: (negative ? -n : n) / (arbitrary(value) !== undefined ? 1 : 100) });
  },
  rotate: (out, value, negative) => {
    const raw = arbitrary(value) ?? value;
    const n = /^(-?\d*\.?\d+)(deg)?$/.exec(raw);
    if (n) setTransform(out, { rotate: negative ? -Number(n[1]) : Number(n[1]) });
  },
  "skew-x": (out, value, negative) => { const n = number(value); if (n !== undefined) setTransform(out, { skewX: negative ? -n : n }); },
  "skew-y": (out, value, negative) => { const n = number(value); if (n !== undefined) setTransform(out, { skewY: negative ? -n : n }); },
  skew: (out, value, negative) => { const n = number(value); if (n !== undefined) setTransform(out, { skewX: negative ? -n : n, skewY: negative ? -n : n }); },
  "scale-x": (out, value) => { const n = number(value); if (n !== undefined) setTransform(out, { scaleX: n / 100 }); },
  "scale-y": (out, value) => { const n = number(value); if (n !== undefined) setTransform(out, { scaleY: n / 100 }); },
  "translate-x": (out, value, negative) => {
    const resolved = length(value, false);
    if (typeof resolved === "number") setTransform(out, { x: negative ? -resolved : resolved });
  },
  "translate-y": (out, value, negative) => {
    const resolved = length(value, false);
    if (typeof resolved === "number") setTransform(out, { y: negative ? -resolved : resolved });
  },
  transition: (out) => setTransition(out, { duration: 150, easing: "easeInOut" }),
  duration: (out, value) => { const n = number(value); if (n !== undefined) setTransition(out, { duration: n }); },
  delay: (out, value) => { const n = number(value); if (n !== undefined) setTransition(out, { delay: n }); },
  ease: (out, value) => {
    const raw = arbitrary(value);
    // `ease-[cubic-bezier(0.95,0.05,0.795,0.035)]`, `ease-[steps(4,jump-end)]`, `ease-[step-end]`: CSS timing functions.
    const easing = raw === undefined ? EASINGS[value] : /^((cubic-bezier|steps)\(.*\)|step-start|step-end)$/.test(raw) ? raw as MotionEasing : undefined;
    if (easing) setTransition(out, { easing });
  },
  aspect: (out, value) => {
    const raw = arbitrary(value) ?? value;
    if (raw === "auto") { out.aspectRatio = undefined; return; }
    const ratio = /^(\d*\.?\d+)\s*\/\s*(\d*\.?\d+)$/.exec(raw);
    const resolved = ratio ? Number(ratio[1]) / Number(ratio[2]) : number(raw);
    if (resolved !== undefined) out.aspectRatio = resolved;
  },
  ring: (out, value) => {
    if (value === "") { out.outlineWidth = 1; out.outlineStyle = "solid"; return; }
    const width = px(arbitrary(value) ?? value);
    if (width !== undefined) { out.outlineWidth = width; out.outlineStyle = "solid"; return; }
    const resolved = color(value);
    if (resolved !== undefined) out.outlineColor = resolved;
  },
  "ring-offset": (out, value) => { const n = px(arbitrary(value) ?? value); if (n !== undefined) out.outlineOffset = n; },
  outline: (out, value) => {
    if (value === "") { out.outlineWidth = 1; out.outlineStyle = "solid"; return; }
    const width = px(arbitrary(value) ?? value);
    if (width !== undefined) { out.outlineWidth = width; out.outlineStyle = "solid"; return; }
    const resolved = color(value);
    if (resolved !== undefined) out.outlineColor = resolved;
  },
  "outline-offset": (out, value) => { const n = px(arbitrary(value) ?? value); if (n !== undefined) out.outlineOffset = n; },
  stroke: (out, value) => { const n = number(value); if (n !== undefined) out.strokeWidth = n; },
  placeholder: (out, value) => { const c = color(value); if (c !== undefined) out.placeholderColor = c; },
  caret: (out, value) => { const c = color(value); if (c !== undefined) out.caretColor = c; },
  selection: (out, value) => { const c = color(value); if (c !== undefined) out.selectionColor = c; },
};

for (const [suffix, sides] of Object.entries(SIDES)) {
  if (suffix === "") continue;
  HANDLERS[`p${suffix}`] = insetHandler("padding", sides);
  HANDLERS[`m${suffix}`] = insetHandler("margin", sides);
}
for (const [suffix, side] of Object.entries(LOGICAL_SIDES)) {
  HANDLERS[`p${suffix}`] = (out, value) => {
    const resolved = length(value, false);
    if (typeof resolved === "number") out[`padding${side}`] = resolved;
  };
  HANDLERS[`m${suffix}`] = (out, value, negative) => {
    const resolved = length(value);
    if (resolved !== undefined) out[`margin${side}`] = negative && typeof resolved === "number" ? -resolved : resolved;
  };
}

const PREFIXES = Object.keys(HANDLERS).sort((a, b) => b.length - a.length);

/** Splits on `:` outside brackets: `hover:bg-[rgb(0_0_0)]` → `["hover", "bg-[rgb(0_0_0)]"]`. */
function splitVariants(token: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < token.length; i++) {
    const c = token[i];
    if (c === "[") depth++;
    else if (c === "]") depth--;
    else if (c === ":" && depth === 0) { parts.push(token.slice(start, i)); start = i + 1; }
  }
  parts.push(token.slice(start));
  return parts;
}

function applyUtility(out: Out, utility: string): void {
  const negative = utility.startsWith("-");
  const token = negative ? utility.slice(1) : utility;
  const fixed = STATIC[token];
  if (fixed && !negative) {
    // `origin-*` joins the transform instead of replacing it.
    if (fixed.transform) { setTransform(out, fixed.transform as Transform); return; }
    Object.assign(out, fixed);
    // `filter-none` and `backdrop-filter-none` clear every function, the element's too.
    if (Object.hasOwn(fixed, "filter")) delete out[FILTER_SET];
    if (Object.hasOwn(fixed, "glass")) delete out[BACKDROP_SET];
    return;
  }
  for (const prefix of PREFIXES) {
    if (token === prefix) { HANDLERS[prefix](out, "", negative); return; }
    if (token.startsWith(prefix + "-")) { HANDLERS[prefix](out, token.slice(prefix.length + 1), negative); return; }
  }
}

/** A style a class writes to with the logical values waiting there (`LogicalCascade`). */
interface LogicalScope { cascade: LogicalCascade; holder: Out; state?: string; direction?: "rtl" | "ltr" }

const UNSET = Symbol("unset");
const SIDES_UNSET = () => ({ top: UNSET, right: UNSET, bottom: UNSET, left: UNSET });

/**
 * The physical sides and corners a utility sets: it runs over a style whose sides are all
 * `UNSET`, and what it leaves `UNSET` it did not set (`rounded-l-sm` fills the other corners in).
 */
function physicalWrites(utility: string): Out {
  const probe: Out = {
    padding: SIDES_UNSET(), margin: SIDES_UNSET(), borderWidth: SIDES_UNSET(), borderColors: SIDES_UNSET(),
    radius: { topLeft: UNSET, topRight: UNSET, bottomRight: UNSET, bottomLeft: UNSET }, ...SIDES_UNSET(),
  };
  applyUtility(probe, utility);
  const writes: Out = {};
  for (const key in probe) {
    const value = probe[key];
    if (value === UNSET) continue;
    if (value === null || typeof value !== "object") { writes[key] = value; continue; }
    const set = Object.entries(value).filter(([, side]) => side !== UNSET);
    if (set.length) writes[key] = Object.fromEntries(set);
  }
  return writes;
}

function compile(classes: string): Out {
  const out: Out = {};
  const wrappers: Out[] = [out];
  let logical: Map<Out, LogicalScope> | undefined;
  for (const token of classes.split(/\s+/)) {
    if (!token) continue;
    const parts = splitVariants(token);
    const utility = parts.pop()!;
    // Wrapper variants (`dark:`, `md:`, `first:`) nest in order; a state variant (`hover:`) goes last,
    // inside them. Variants the native tree has no notion of (`print:`, `peer-*`) drop the class.
    let target = out;
    let state: (typeof STATE_VARIANTS)[string] | undefined;
    let direction: "rtl" | "ltr" | undefined;
    let supported = true;
    for (const variant of parts) {
      if (Object.hasOwn(WRAPPER_VARIANTS, variant)) {
        const key = WRAPPER_VARIANTS[variant]!, next = (target[key] as Out | undefined) ?? (target[key] = {});
        if (!wrappers.includes(next)) wrappers.push(next);
        target = next;
        if (key === "rtl" || key === "ltr") direction = key;
      } else if (STATE_VARIANTS[variant]) state = STATE_VARIANTS[variant];
      else supported = false;
    }
    if (!supported) continue;
    const holder = target;
    if (state) target = (target[state] as Out | undefined) ?? (target[state] = {});
    // Classes apply in order: a physical side after a logical one wins where they meet (`ps-4 pl-2`
    // pads the left 8 left-to-right and the right 16 right-to-left, as Tailwind's CSS does).
    const scope = logical?.get(target);
    if (scope?.cascade.size) scope.cascade.override(physicalWrites(utility));
    applyUtility(target, utility);
    for (const key in target) {
      if (!logicalSide(key)) continue;
      let entry = scope;
      if (!entry) (logical ??= new Map()).set(target, entry = { cascade: new LogicalCascade(), holder, state, direction });
      entry.cascade.take(target);
      break;
    }
  }
  if (logical) for (const [target, { cascade, holder, state, direction }] of logical) cascade.place(target, holder, state, direction);
  for (const wrapper of wrappers) finishGradients(wrapper);
  finishFilters(out);
  return out;
}

const cache = new Map<string, Out>();
/** The variants (`hover`, `md`) each cached class list has, most often none. */
const variantCache = new Map<string, readonly string[]>();
const VARIANTS = ["hover", "focus", "focusVisible", "active", "disabled", "groupHover", "groupActive", "focusWithin", "inactive", "dark", "rtl", "ltr", "first", "last", "odd", "even", "sm", "md", "lg", "xl", "2xl", "portrait", "landscape", "pointerCoarse", "pointerFine", "motionReduce", "motionSafe", "contrastMore", "forcedColors", "notForcedColors"] as const;

/**
 * Tailwind utility classes as a Tarve style. Falsy arguments are skipped, so it
 * composes like `clsx`: `tw("p-4", active && "bg-primary")`. Later classes win.
 */
export function tw(...classes: readonly (string | false | null | undefined)[]): Style {
  const joined = classes.filter((value): value is string => typeof value === "string" && value.length > 0).join(" ");
  let compiled = cache.get(joined);
  if (!compiled) {
    if (cache.size > 4096) { cache.clear(); variantCache.clear(); }
    compiled = compile(joined);
    for (const key of Object.keys(compiled)) if (compiled[key] === undefined) delete compiled[key];
    // `grid` without `grid-cols-*` is one implicit column in CSS; Tarve's own default is two.
    if (compiled.display === "grid" && compiled.columns === undefined) compiled.columns = "none";
    cache.set(joined, compiled);
    variantCache.set(joined, VARIANTS.filter(name => compiled![name] !== undefined));
  }
  return { ...compiled } as Style;
}

const VARIANT_NAMES: ReadonlySet<string> = new Set(VARIANTS);
/** Keys a renderer may fill in beside the author's: a class's variant still sets them. */
const FILLED = new Set(["display", "shrink", "boxSizing"]);
/** A class variant under an explicit `style`, whose keys win in it too, as inline declarations win over `:hover` and `@media` rules. */
function variantUnder(variant: Out, style: Record<string, unknown>): Out | undefined {
  let out: Out | undefined;
  for (const key in variant) {
    const value = variant[key], alias = STYLE_ALIASES[key];
    if (typeof value === "object" && VARIANT_NAMES.has(key)) {
      const kept = variantUnder(value as Out, style);
      if (kept) (out ??= {})[key] = kept;
    } else if ((style[key] === undefined && (alias === undefined || style[alias] === undefined)) || FILLED.has(key)) (out ??= {})[key] = value;
  }
  return out;
}

const ALIASES: Record<string, keyof Style> = {
  backgroundColor: "background", color: "foreground", borderRadius: "radius", flexDirection: "direction",
  alignItems: "align", justifyContent: "justify",
};

/** `ALIASES` the other way: the CSS name a style may set a key by. */
const STYLE_ALIASES: Record<string, string> = Object.fromEntries(Object.entries(ALIASES).map(([alias, key]) => [key, alias]));

/** `className` compiled under an explicit `style`: inline wins, as it does in CSS. */
export function styleWithClassName(className: string, style: Record<string, unknown> | undefined): Record<string, unknown> {
  const compiled = tw(className) as Out;
  if (!style) return compiled;
  for (const alias of Object.keys(ALIASES)) if (style[alias] !== undefined) delete compiled[ALIASES[alias]];
  const merged: Out = { ...compiled, ...style };
  for (const name of variantCache.get(className) ?? []) {
    const kept = variantUnder(compiled[name] as Out, style), own = style[name] as Out | undefined;
    if (own) merged[name] = { ...kept, ...own };
    else if (kept) merged[name] = kept;
    else delete merged[name];
  }
  return merged;
}
const GRADIENT = "\0gradient";
const TRANSITION = "\0transition";
const GRADIENT_SIDES: Record<string, GradientSide> = {
  t: "top", tr: "top right", r: "right", br: "bottom right", b: "bottom", bl: "bottom left", l: "left", tl: "top left",
};
interface PendingGradient {
  to?: GradientSide; angle?: number; shape?: "radial" | "conic";
  from?: string; via?: string; stop?: string;
  fromAt?: number; viaAt?: number; stopAt?: number;
}

/** `from-red-500` sets a stop's colour, `from-10%` its position. */
function gradientStop(out: Out, stop: "from" | "via" | "stop", value: string): void {
  const position = /^(\d*\.?\d+)%$/.exec(value);
  if (position) { gradientOf(out)[`${stop}At`] = Number(position[1]) / 100; return; }
  const c = color(value);
  if (c !== undefined) gradientOf(out)[stop] = c;
}

const SHADOW = "\0shadow";
interface PendingShadow { box?: string; text?: string }
function pendingShadow(out: Out): PendingShadow {
  return (out[SHADOW] as PendingShadow | undefined) ?? (out[SHADOW] = {});
}

/** `shadow-red-500` recolours the shadow layers (Tailwind's `--tw-shadow-color` replaces the default black). */
function finishShadow(out: Out): void {
  const pending = out[SHADOW] as PendingShadow | undefined;
  if (!pending) return;
  delete out[SHADOW];
  const recolour = (shadow: string, colour: string) => shadow.replace(/#[0-9a-f]{6,8}\b/gi, colour);
  if (pending.box !== undefined && typeof out.boxShadow === "string" && out.boxShadow !== "none") out.boxShadow = recolour(out.boxShadow, pending.box);
  if (pending.text !== undefined && typeof out.textShadow === "string") out.textShadow = recolour(out.textShadow, pending.text);
}

function setGlass(out: Out, patch: { blur?: number; saturate?: number }): void {
  out.glass = { blur: 0, ...(typeof out.glass === "object" && out.glass ? out.glass as object : {}), ...patch };
  for (const key of Object.keys(patch)) touch(out, BACKDROP_SET, key);
}

/**
 * The `filter` and `backdrop-filter` functions a style's classes set or removed. Tailwind
 * composes both from one variable per function, so a variant (`hover:grayscale`) adds to the
 * functions the element has (`blur-sm`) instead of replacing them (`finishFilters`).
 */
const FILTER_SET = "\0filter";
const BACKDROP_SET = "\0backdrop";
function touch(out: Out, set: string, key: string): void {
  ((out[set] as Set<string> | undefined) ?? (out[set] = new Set<string>()) as Set<string>).add(key);
}

/** A filter amount class: `-50` is 50%, `-[0.5]` and `-[50%]` as written; the bare class is `fallback`. */
function filterAmount(value: string, fallback?: number): number | undefined {
  if (value === "") return fallback;
  const raw = arbitrary(value);
  if (raw === undefined) return /^\d+$/.test(value) ? Number(value) / 100 : undefined;
  const match = /^(\d*\.?\d+)(%)?$/.exec(raw);
  return match ? Number(match[1]) / (match[2] ? 100 : 1) : undefined;
}

const ANGLE_UNITS: Record<string, number> = { deg: 1, rad: 180 / Math.PI, grad: 0.9, turn: 360 };
/** `hue-rotate-15` and `hue-rotate-[0.5turn]` in degrees. */
function filterAngle(value: string, negative: boolean): number | undefined {
  const raw = arbitrary(value);
  const match = raw === undefined ? /^(\d+)()$/.exec(value) : /^(-?\d*\.?\d+)(deg|rad|grad|turn)?$/.exec(raw);
  if (!match) return undefined;
  const degrees = Number(match[1]) * (match[2] ? ANGLE_UNITS[match[2]]! : 1);
  return negative ? -degrees : degrees;
}

type FilterStep = Record<string, unknown>;
const stepKey = (step: FilterStep) => Object.keys(step)[0]!;
/** The order Tailwind's `filter` and `backdrop-filter` list their functions in, whatever order the classes come in. */
const FILTER_ORDER = ["blur", "brightness", "contrast", "grayscale", "hueRotate", "invert", "saturate", "sepia", "dropShadow"];
const BACKDROP_ORDER = ["brightness", "contrast", "grayscale", "hueRotate", "invert", "opacity", "saturate", "sepia"];
const inOrder = (order: string[]) => (a: FilterStep, b: FilterStep) => order.indexOf(stepKey(a)) - order.indexOf(stepKey(b));

/** A style's `filter` as one-function steps. */
function filterSteps(filter: unknown): FilterStep[] {
  return Array.isArray(filter) ? filter as FilterStep[]
    : filter && typeof filter === "object" ? Object.entries(filter).map(([name, value]) => ({ [name]: value })) : [];
}

/** `filter` steps in Tailwind's order: a lone blur stays `{ blur }`. */
function filterValue(steps: FilterStep[]): unknown {
  steps.sort(inOrder(FILTER_ORDER));
  return steps.length === 0 ? undefined : steps.length === 1 && stepKey(steps[0]!) === "blur" ? steps[0] : steps;
}

/** Sets (or with `undefined` removes) one `filter` function. */
function setFilter(out: Out, key: string, amount: number | undefined): void {
  const steps = filterSteps(out.filter).filter(step => stepKey(step) !== key);
  if (amount !== undefined) steps.push({ [key]: amount });
  out.filter = filterValue(steps);
  touch(out, FILTER_SET, key);
}

/** A glass's `backdrop-filter` as one-function steps, its blur first. */
function backdropSteps(glass: unknown): FilterStep[] {
  if (!glass || typeof glass !== "object") return [];
  const { blur, saturate, filter } = glass as { blur?: number; saturate?: number; filter?: FilterStep[] };
  return [...(blur ? [{ blur }] : []), ...(saturate !== undefined ? [{ saturate }] : []), ...(filter ?? [])];
}

/** The glass of `backdrop-filter` steps in Tailwind's order: a lone saturate is its `saturate`. */
function glassValue(steps: FilterStep[], base: Out = {}): Out {
  const glass: Out = { ...base, blur: (steps.find(step => stepKey(step) === "blur")?.blur as number | undefined) ?? 0 };
  delete glass.saturate;
  delete glass.filter;
  const functions = steps.filter(step => stepKey(step) !== "blur").sort(inOrder(BACKDROP_ORDER));
  if (functions.length === 1 && stepKey(functions[0]!) === "saturate") glass.saturate = functions[0]!.saturate;
  else if (functions.length) glass.filter = functions;
  return glass;
}

/** Sets one `backdrop-filter` colour function of the glass. */
function setBackdropFilter(out: Out, key: string, amount: number | undefined): void {
  if (amount === undefined) return;
  const glass = typeof out.glass === "object" && out.glass ? out.glass as Out : {};
  const steps = backdropSteps(glass).filter(step => stepKey(step) !== key);
  steps.push({ [key]: amount });
  out.glass = glassValue(steps, glass);
  touch(out, BACKDROP_SET, key);
}

type FilterLists = { filter: FilterStep[]; backdrop: FilterStep[] };

/** What a class set on one style for its filters, before `finishFilters` combines it. */
interface FilterTouch { filterSet?: Set<string>; filter?: unknown; hasFilter: boolean; backdropSet?: Set<string>; glass?: unknown; hasGlass: boolean }

function filterTouch(style: Out): FilterTouch | undefined {
  const touch: FilterTouch = {
    filterSet: style[FILTER_SET] as Set<string> | undefined, filter: style.filter, hasFilter: Object.hasOwn(style, "filter"),
    backdropSet: style[BACKDROP_SET] as Set<string> | undefined, glass: style.glass, hasGlass: Object.hasOwn(style, "glass"),
  };
  return touch.hasFilter || touch.filterSet || touch.hasGlass || touch.backdropSet ? touch : undefined;
}

/**
 * `outer`'s filter classes under `style`'s, as both apply at once (`hover:invert` and
 * `md:hover:sepia` on a wide window): `style`'s own win per function.
 */
function underlay(style: Out, outer: FilterTouch): void {
  const own = filterTouch(style);
  if (!own?.hasFilter && !own?.filterSet) {
    if (outer.hasFilter) style.filter = outer.filter;
    if (outer.filterSet) style[FILTER_SET] = new Set(outer.filterSet);
  } else if (own.filterSet && outer.filterSet) {
    const mine = filterSteps(style.filter);
    style.filter = [...filterSteps(outer.filter).filter(step => !own.filterSet!.has(stepKey(step))), ...mine];
    style[FILTER_SET] = new Set([...outer.filterSet, ...own.filterSet]);
  }
  if (!own?.hasGlass && !own?.backdropSet) {
    if (outer.hasGlass) style.glass = outer.glass;
    if (outer.backdropSet) style[BACKDROP_SET] = new Set(outer.backdropSet);
  } else if (own.backdropSet && outer.backdropSet) {
    const glass = (style.glass ?? {}) as Out;
    const mine = backdropSteps(glass);
    style.glass = glassValue([...backdropSteps(outer.glass).filter(step => !own.backdropSet!.has(stepKey(step))), ...mine], glass);
    style[BACKDROP_SET] = new Set([...outer.backdropSet, ...own.backdropSet]);
  }
}

/**
 * Variants add their filter functions to those the element has: each state of `out` (and of
 * its wrappers, `md:`, `dark:`, which add to what they wrap) takes the functions `inherited`
 * and `out` set but the ones it sets or removes itself. A wrapper that sets functions also
 * takes the states `outer` set, composed with its own: the reconciler merges a wrapper's
 * state over the element's, and a state's filter replaces the whole list.
 */
function finishFilters(out: Out, inherited: FilterLists = { filter: [], backdrop: [] }, outer: Partial<Record<string, FilterTouch>> = {}): void {
  const combine = (style: Out, base: FilterLists) => {
    const own = { filter: style[FILTER_SET] as Set<string> | undefined, backdrop: style[BACKDROP_SET] as Set<string> | undefined };
    delete style[FILTER_SET];
    delete style[BACKDROP_SET];
    const filter = own.filter
      ? [...base.filter.filter(step => !own.filter!.has(stepKey(step))), ...filterSteps(style.filter)]
      : Object.hasOwn(style, "filter") ? filterSteps(style.filter) : base.filter;
    const backdrop = own.backdrop
      ? [...base.backdrop.filter(step => !own.backdrop!.has(stepKey(step))), ...backdropSteps(style.glass)]
      : Object.hasOwn(style, "glass") ? backdropSteps(style.glass) : base.backdrop;
    // A style its classes leave with no function says so, whatever it inherits here: the wire
    // drops `undefined`, which would keep functions from the base or a sibling wrapper
    // (`hover:blur-none`, `md:blur-sm dark:hover:blur-none`).
    if (own.filter || Object.hasOwn(style, "filter")) {
      if (!filter.length) style.filter = [];
      else if (own.filter) style.filter = filterValue([...filter]);
    }
    if (own.backdrop || Object.hasOwn(style, "glass")) {
      if (!backdrop.length) style.glass = {};
      else if (own.backdrop) style.glass = glassValue([...backdrop], style.glass as Out);
    }
    return { filter, backdrop };
  };
  const touches: Partial<Record<string, FilterTouch>> = { ...outer };
  for (const state of Object.values(STATE_VARIANTS)) {
    const touch = out[state] ? filterTouch(out[state] as Out) : undefined;
    if (touch) touches[state] = touch;
  }
  const setsFunctions = filterTouch(out) !== undefined;
  for (const state of Object.values(STATE_VARIANTS)) {
    const from = outer[state];
    if (!from || !setsFunctions) continue;
    underlay((out[state] ??= {}) as Out, from);
  }
  const effective = combine(out, inherited);
  for (const state of Object.values(STATE_VARIANTS)) if (out[state]) combine(out[state] as Out, effective);
  for (const wrapper of new Set(Object.values(WRAPPER_VARIANTS))) if (out[wrapper]) finishFilters(out[wrapper] as Out, effective, touches);
}

function gradientOf(out: Out): PendingGradient {
  return (out[GRADIENT] as PendingGradient | undefined) ?? (out[GRADIENT] = {});
}

function finishGradient(out: Out): void {
  const pending = out[GRADIENT] as PendingGradient | undefined;
  if (!pending) return;
  delete out[GRADIENT];
  if (pending.from === undefined && pending.via === undefined && pending.stop === undefined) return;
  const from = pending.from ?? "transparent";
  const stops = [{ color: from, offset: pending.fromAt ?? 0 }];
  if (pending.via !== undefined) stops.push({ color: pending.via, offset: pending.viaAt ?? 0.5 });
  // Tailwind 4's implicit end stop is transparent (`--tw-gradient-to: #0000`).
  stops.push({ color: pending.stop ?? "transparent", offset: pending.stopAt ?? 1 });
  if (pending.shape === "radial") out.background = { type: "radial", stops };
  else if (pending.shape === "conic") out.background = { type: "conic", from: pending.angle ?? 0, stops };
  else if (pending.angle !== undefined) out.background = { type: "linear", angle: pending.angle, stops } satisfies LinearGradient;
  else out.background = { type: "linear", to: pending.to ?? "bottom", stops } satisfies LinearGradient;
}

function finishGradients(out: Out): void {
  finishGradient(out);
  finishTransition(out);
  finishShadow(out);
  for (const state of Object.values(STATE_VARIANTS)) {
    if (!out[state]) continue;
    finishGradient(out[state] as Out);
    finishTransition(out[state] as Out);
    finishShadow(out[state] as Out);
  }
}
type Corner = "topLeft" | "topRight" | "bottomRight" | "bottomLeft";
const CORNERS: Record<string, readonly Corner[]> = {
  t: ["topLeft", "topRight"], r: ["topRight", "bottomRight"], b: ["bottomRight", "bottomLeft"], l: ["topLeft", "bottomLeft"],
  s: [], e: [], ss: [], se: [], es: [], ee: [],
  tl: ["topLeft"], tr: ["topRight"], br: ["bottomRight"], bl: ["bottomLeft"],
};
/** `rounded-s`, `rounded-ee`…: logical corners, which `textDirection` maps to physical ones. */
const LOGICAL_CORNERS: Record<string, readonly string[]> = {
  s: ["borderStartStartRadius", "borderEndStartRadius"], e: ["borderStartEndRadius", "borderEndEndRadius"],
  ss: ["borderStartStartRadius"], se: ["borderStartEndRadius"], es: ["borderEndStartRadius"], ee: ["borderEndEndRadius"],
};


