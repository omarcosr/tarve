// Style variants the reconciler folds before the native tree sees the style.
import { STATE_KEYS, type ThemeDefinition } from "../theme";
import { Style } from "../style";
import { readEnvironment } from "../viewport";

/**
 * A variant's `padding: { top: 0 }` overrides one side of the base's padding, as `first:pt-0`
 * over `p-2` does in CSS; a plain merge would drop the other three sides.
 */
function combineSides(base: Style, variant: Style): Partial<Style> {
  const out: Record<string, unknown> = {};
  for (const key of ["padding", "margin", "borderWidth"] as const) {
    const a = base[key], b = variant[key];
    if (a === undefined || b === undefined || typeof b !== "object") continue;
    const expanded = typeof a === "object" ? { ...a } : { top: a, right: a, bottom: a, left: a };
    out[key] = { ...expanded, ...b };
  }
  const a = base.radius, b = variant.radius;
  if (a !== undefined && b !== undefined && typeof b === "object") {
    const expanded = typeof a === "object" ? { ...a } : { topLeft: a, topRight: a, bottomRight: a, bottomLeft: a };
    out.radius = { ...expanded, ...b };
  }
  return out as Partial<Style>;
}

/** Where a node sits among its parent's element children, for `first`/`last`/`odd`/`even`. */
export interface Position { index: number; count: number }

/** Tailwind's breakpoints: the window must be at least this wide (CSS px) for the variant to apply. */
export const BREAKPOINTS: readonly [keyof Style, number][] = [["sm", 640], ["md", 768], ["lg", 1024], ["xl", 1280], ["2xl", 1536]];

export interface VariantContext {
  position?: Position; viewportWidth: number; viewportHeight: number; usedViewport: () => void; usedPosition?: () => void;
  /** The `textDirection` the node inherits (left-to-right when unset); its own value wins. */
  direction?: unknown;
}

type Corner = "topLeft" | "topRight" | "bottomRight" | "bottomLeft";
export type LogicalGroup = "margin" | "padding" | "borderWidth" | "borderColors" | "inset" | "radius";
/**
 * Each logical key: the physical style it writes and the side it lands on left-to-right and
 * right-to-left (block sides are the same both ways: Tarve lays text out horizontally).
 */
const LOGICAL: Record<string, readonly [group: LogicalGroup, ltr: string, rtl: string]> = {
  marginInlineStart: ["margin", "left", "right"], marginInlineEnd: ["margin", "right", "left"],
  marginBlockStart: ["margin", "top", "top"], marginBlockEnd: ["margin", "bottom", "bottom"],
  paddingInlineStart: ["padding", "left", "right"], paddingInlineEnd: ["padding", "right", "left"],
  paddingBlockStart: ["padding", "top", "top"], paddingBlockEnd: ["padding", "bottom", "bottom"],
  insetInlineStart: ["inset", "left", "right"], insetInlineEnd: ["inset", "right", "left"],
  insetBlockStart: ["inset", "top", "top"], insetBlockEnd: ["inset", "bottom", "bottom"],
  borderInlineStartWidth: ["borderWidth", "left", "right"], borderInlineEndWidth: ["borderWidth", "right", "left"],
  borderBlockStartWidth: ["borderWidth", "top", "top"], borderBlockEndWidth: ["borderWidth", "bottom", "bottom"],
  borderInlineStartColor: ["borderColors", "left", "right"], borderInlineEndColor: ["borderColors", "right", "left"],
  borderBlockStartColor: ["borderColors", "top", "top"], borderBlockEndColor: ["borderColors", "bottom", "bottom"],
  borderStartStartRadius: ["radius", "topLeft", "topRight"], borderStartEndRadius: ["radius", "topRight", "topLeft"],
  borderEndStartRadius: ["radius", "bottomLeft", "bottomRight"], borderEndEndRadius: ["radius", "bottomRight", "bottomLeft"],
};

/** A logical key's physical style and the sides it lands on left-to-right and right-to-left; undefined for other keys. */
export function logicalSide(key: string): readonly [group: LogicalGroup, ltr: string, rtl: string] | undefined {
  return LOGICAL[key];
}

const STATES: ReadonlySet<string> = new Set(STATE_KEYS);

function hasLogical(style: object): boolean {
  for (const key in style) if (LOGICAL[key]) return true;
  return false;
}

/** A state style (`hover`, …) holding logical keys, which resolve inside it as in the base style. */
function stateLogical(key: string, value: unknown): boolean {
  return STATES.has(key) && value !== null && typeof value === "object" && hasLogical(value);
}

/** Writes a logical key's `value` to the side `rtl` maps it to in `out`, over the rest of that physical style. */
export function writeLogical(out: Record<string, unknown>, key: string, value: unknown, rtl: boolean): void {
  const [group, ltrSide, rtlSide] = LOGICAL[key]!;
  const side = rtl ? rtlSide : ltrSide;
  if (group === "inset") { out[side] = value; return; }
  const current = out[group];
  const expanded: Record<string, unknown> = current !== null && typeof current === "object" ? { ...current }
    : current === undefined ? {}
    : group === "radius" ? { topLeft: current, topRight: current, bottomRight: current, bottomLeft: current } satisfies Record<Corner, unknown>
    // A single `borderColor` stays the colour of the sides `borderColors` leaves out.
    : group === "borderColors" ? {}
    : { top: current, right: current, bottom: current, left: current };
  expanded[side] = value;
  out[group] = expanded;
}

/**
 * The logical keys of `style` and of its state styles written to the physical sides `rtl` maps
 * them to; each wins over that side (Tailwind classes and CSS declarations settle their order
 * before: `LogicalCascade`).
 */
function resolveLogical(style: Record<string, unknown>, rtl: boolean): Record<string, unknown> {
  let out: Record<string, unknown> | undefined;
  for (const key in style) {
    const value = style[key];
    if (stateLogical(key, value)) {
      (out ??= { ...style })[key] = resolveLogical(value as Record<string, unknown>, rtl);
      continue;
    }
    if (!LOGICAL[key]) continue;
    out ??= { ...style };
    delete out[key];
    if (value !== undefined) writeLogical(out, key, value, rtl);
  }
  return out ?? style;
}

/** Keys that set physical sides a logical key also lands on. */
const PHYSICAL_SIDES = new Set(["margin", "padding", "borderWidth", "borderColors", "borderColor", "radius", "top", "right", "bottom", "left"]);

function setsSides(style: Record<string, unknown>): boolean {
  for (const key in style) {
    if (PHYSICAL_SIDES.has(key)) return true;
    const value = style[key];
    if (STATES.has(key) && value !== null && typeof value === "object" && setsSides(value as Record<string, unknown>)) return true;
  }
  return false;
}

/** The sides `group` that a style fragment sets: all of them for a single value. */
function sidesSet(write: Record<string, unknown>, group: LogicalGroup): readonly string[] | "all" {
  if (group === "inset") return ["top", "right", "bottom", "left"].filter(side => write[side] !== undefined);
  // Per-side colours name their sides; a single colour alone covers all of them.
  if (group === "borderColors" && write.borderColors === undefined && write.borderColor !== undefined) return "all";
  const value = write[group];
  if (value === undefined) return [];
  return value !== null && typeof value === "object" ? Object.keys(value) : "all";
}

/** A logical value waiting for the end of its cascade, and the directions no later physical side overrode it in. */
interface PendingLogical { value: unknown; ltr: boolean; rtl: boolean }

/**
 * Logical keys among physical ones in cascade order (Tailwind classes, CSS declarations): the
 * later wins on the side both set. `take` moves the logical keys a write left in a style aside,
 * `override` marks those a later write's physical sides cover, and `place` puts back what is
 * left: as it is while it applies both ways, under `rtl`/`ltr` while it applies one way.
 */
export class LogicalCascade {
  private readonly pending = new Map<string, PendingLogical>();

  take(style: Record<string, unknown>): void {
    for (const key in style) {
      if (!LOGICAL[key]) continue;
      this.pending.set(key, { value: style[key], ltr: true, rtl: true });
      delete style[key];
    }
  }

  override(write: Record<string, unknown>): void {
    for (const [key, entry] of this.pending) {
      const [group, ltrSide, rtlSide] = LOGICAL[key]!;
      const sides = sidesSet(write, group);
      if (sides === "all" || sides.includes(ltrSide)) entry.ltr = false;
      if (sides === "all" || sides.includes(rtlSide)) entry.rtl = false;
    }
  }

  get size(): number { return this.pending.size; }

  /**
   * `holder`: the style that holds `style` as its `state` (`hover`), where a one-way value goes
   * under `rtl`/`ltr`; `direction`: the one the style applies in already (`rtl:ps-4`).
   */
  place(style: Record<string, unknown>, holder = style, state?: string, direction?: "rtl" | "ltr"): void {
    for (const [key, { value, ltr, rtl }] of this.pending) {
      const only = ltr && rtl ? undefined : ltr ? "ltr" : rtl ? "rtl" : null;
      if (only === null || (only && direction && only !== direction)) continue;
      if (only === undefined || only === direction) { style[key] = value; continue; }
      let target = (holder[only] ??= {}) as Record<string, unknown>;
      if (state) target = (target[state] ??= {}) as Record<string, unknown>;
      // An `rtl:`/`ltr:` class comes later in the cascade than a plain one.
      if (!(key in target)) target[key] = value;
    }
    this.pending.clear();
  }
}

/**
 * Folds the reconciler-side variants into the style and drops their keys, so the native
 * tree never sees them: `first`/`last`/`odd`/`even` by position, `sm`…`2xl` by window
 * width (ascending, so a wider breakpoint wins), `portrait`/`landscape` by the window's
 * shape, `pointerCoarse`/`pointerFine` and `motionReduce`/`motionSafe` by the system
 * (see viewport.ts), `rtl`/`ltr` by the node's direction, then `dark` by theme, whose own
 * variants fold the same way. Logical properties go to their physical sides last.
 */
const VARIANT_KEYS = new Set(["first", "last", "odd", "even", "sm", "md", "lg", "xl", "2xl", "portrait", "landscape", "pointerCoarse", "pointerFine", "motionReduce", "motionSafe", "dark", "rtl", "ltr", ...Object.keys(LOGICAL)]);

/** `50vh`, `100vw`, `10vmin`, `10vmax` (and the `dvh`/`svh`/`lvh` forms): CSS viewport units. */
const VIEWPORT_UNIT = /^(-?\d*\.?\d+)(d|s|l)?(vh|vw|vmin|vmax)$/;

function viewportLength(value: unknown, context: VariantContext): unknown {
  if (typeof value !== "string") return value;
  const match = VIEWPORT_UNIT.exec(value.trim());
  if (!match) return value;
  context.usedViewport();
  const { viewportWidth: width, viewportHeight: height } = context;
  const base = match[3] === "vh" ? height : match[3] === "vw" ? width : match[3] === "vmin" ? Math.min(width, height) : Math.max(width, height);
  return Number(match[1]) * base / 100;
}

/** Viewport units become px for the window the tree renders for; reading them re-renders on resize. */
function resolveViewportUnits(style: Record<string, unknown>, context: VariantContext): Record<string, unknown> {
  let out: Record<string, unknown> | undefined;
  for (const key in style) {
    const value = style[key];
    let next = value;
    if (typeof value === "string") next = viewportLength(value, context);
    else if ((key === "padding" || key === "margin" || key === "inset" || key === "borderWidth") && value && typeof value === "object") {
      let sides: Record<string, unknown> | undefined;
      for (const side in value as Record<string, unknown>) {
        const raw = (value as Record<string, unknown>)[side];
        const resolved = viewportLength(raw, context);
        if (resolved !== raw) (sides ??= { ...(value as Record<string, unknown>) })[side] = resolved;
      }
      if (sides) next = sides;
    }
    if (next !== value) (out ??= { ...style })[key] = next;
  }
  return out ?? style;
}

function viewportUnitAt(key: string, value: unknown): boolean {
  if (typeof value === "string") return value.includes("v") && VIEWPORT_UNIT.test(value.trim());
  if ((key === "padding" || key === "margin" || key === "inset" || key === "borderWidth") && value && typeof value === "object") {
    for (const side of Object.values(value)) if (typeof side === "string" && VIEWPORT_UNIT.test(side.trim())) return true;
  }
  return false;
}

function hasViewportUnit(style: Record<string, unknown>): boolean {
  for (const key in style) if (viewportUnitAt(key, style[key])) return true;
  return false;
}

/** Whether `foldVariants` reads this entry of a style: a style with none comes back as it is. */
export function foldsAt(key: string, value: unknown): boolean {
  return VARIANT_KEYS.has(key) || viewportUnitAt(key, value) || stateLogical(key, value);
}

export function foldVariants(style: Record<string, unknown>, selected: ThemeDefinition, context: VariantContext): Record<string, unknown> {
  const folded = foldStyleVariants(style, selected, context);
  return hasViewportUnit(folded) ? resolveViewportUnits(folded, context) : folded;
}

function foldStyleVariants(style: Record<string, unknown>, selected: ThemeDefinition, context: VariantContext): Record<string, unknown> {
  // Most styles have no variants: skip the rest-destructuring copy and the variant objects.
  let variant = false;
  for (const key in style) if (VARIANT_KEYS.has(key) || stateLogical(key, style[key])) { variant = true; break; }
  if (!variant) return style;
  const { first, last, odd, even, sm, md, lg, xl, "2xl": xxl, portrait, landscape, pointerCoarse, pointerFine, motionReduce, motionSafe, dark, rtl, ltr, ...base } = style;
  let out = base as Style;
  const merge = (variant: unknown) => {
    if (!variant || typeof variant !== "object") return;
    // A variant comes later in the cascade: the logical values its physical sides override land first.
    if (setsSides(variant as Record<string, unknown>)) out = resolveLogical(out as Record<string, unknown>, (out.textDirection ?? context.direction) === "rtl") as Style;
    const sides = combineSides(out, variant as Style);
    out = { ...Style.merge(out, variant as Style), ...sides };
  };
  const { position } = context;
  if (position && (first !== undefined || last !== undefined || odd !== undefined || even !== undefined)) context.usedPosition?.();
  if (position) {
    const nth = position.index + 1;
    if (nth === 1) merge(first);
    if (nth === position.count) merge(last);
    merge(nth % 2 === 1 ? odd : even);
  }
  const responsive: Record<string, unknown> = { sm, md, lg, xl, "2xl": xxl };
  if (Object.values(responsive).some(Boolean)) context.usedViewport();
  for (const [name, minWidth] of BREAKPOINTS) if (context.viewportWidth >= minWidth) merge(responsive[name]);
  if (portrait !== undefined || landscape !== undefined) {
    context.usedViewport();
    merge(context.viewportHeight > context.viewportWidth ? portrait : landscape);
  }
  if (pointerCoarse !== undefined || pointerFine !== undefined || motionReduce !== undefined || motionSafe !== undefined) {
    // Memoized subtrees key on the environment through the viewport (currentBreakpoint).
    context.usedViewport();
    const system = readEnvironment();
    merge(system.pointer === "coarse" ? pointerCoarse : pointerFine);
    merge(system.reducedMotion ? motionReduce : motionSafe);
  }
  const rightToLeft = (out.textDirection ?? context.direction) === "rtl";
  merge(rightToLeft ? rtl : ltr);
  // A wrapper variant's own `rtl`/`ltr` (`md:rtl:…`, or a class's one-way logical value), merged with it above.
  if (out.rtl !== undefined || out.ltr !== undefined) {
    const { rtl: nestedRtl, ltr: nestedLtr, ...rest } = out;
    out = rest;
    merge(rightToLeft ? nestedRtl : nestedLtr);
  }
  if (dark && typeof dark === "object") {
    const themed = luminance(selected.colors.background);
    if (themed !== null && themed < 0.5) out = foldStyleVariants(Style.merge(out, dark as Style) as Record<string, unknown>, selected, context) as Style;
  }
  return resolveLogical(out as Record<string, unknown>, rightToLeft);
}

/** Relative luminance (0–1) of `#rgb`/`#rrggbb`, or null for other colors. */
export function luminance(color: string): number | null {
  const hex = color.trim().replace(/^#/, "");
  const full = hex.length === 3 || hex.length === 4 ? [...hex.slice(0, 3)].map(c => c + c).join("") : hex.slice(0, 6);
  if (!/^[0-9a-f]{6}$/i.test(full)) return null;
  const [r, g, b] = [0, 2, 4].map(i => parseInt(full.slice(i, i + 2), 16) / 255);
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}
