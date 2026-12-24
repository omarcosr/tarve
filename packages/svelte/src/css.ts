import { acceptsStyleValue, extendTailwind, LogicalCascade, onSystemAppearanceChange, systemAppearance, tw } from "@tarve/core";
import { camelCase, declarationList, documentInstance, followFontSize, followVariables, restyleAll, setDeclarationCheck, setPageFontHook, styleDependencies, windowInstance, type TElement } from "./dom";
import { mediaHolds, parseMedia, type Media } from "./media";
import { ancestorState, parseSelectorList, ruleState, selectorMatches, selectorReads, stateAnchors, stateVariants, usesHas, withoutNegatedStates, type PseudoElement, type Selector, type State } from "./selectors";
export { cssImports, parseCss, type CssImport } from "./stylesheet";

/**
 * Svelte's component CSS for Tarve. The compiler emits each rule's selector and
 * declarations (`parseCss`, at build time); the view matches them against the
 * Svelte DOM: compound selectors by class/tag index, combinators and structural
 * pseudo-classes against the element's ancestors and siblings, `@media` width
 * queries against the window, and `var()`/`vw`/`vh` when the element renders.
 */
export interface CssRule {
  selector: string;
  declarations: [string, string][];
  /** `@keyframes` (with `selector` empty): its frames by offset. */
  keyframes?: { name: string; frames: { offset: number; declarations: [string, string][] }[] };
  /** The `@media` conditions it is under, all of which must hold. */
  media?: string[];
  /** Its cascade layer (`base.reset`). */
  layer?: string;
  /** Its declarations are `!important`. */
  important?: true;
  /** `@layer base, utilities;` (with `selector` empty): the layers in order. */
  layers?: string[];
  /** `@property` (with `selector` empty): a custom property and its initial value. */
  initial?: { name: string; value: string; inherits: boolean };
  /** Added to its selector's specificity: what `&` of a parent list takes from the list's most specific. */
  raise?: number;
  /** Tailwind v4 `@theme` (with `selector` empty): its custom properties (`--color-lead: …`). */
  theme?: [string, string][];
  /** The sheet imports Tailwind (`@import "tailwindcss"`): every utility class applies, as in the browser. */
  tailwind?: true;
}

const UNITLESS = new Set(["opacity", "flex", "flexGrow", "flexShrink", "fontWeight", "zIndex", "lineHeight", "order", "aspectRatio", "grow", "shrink", "lineClamp", "columns"]);
const ALIASES: Record<string, string> = { flexGrow: "grow", flexShrink: "shrink", flexBasis: "basis", borderRadius: "radius", gridTemplateColumns: "columns", gridTemplateRows: "rows", gridAutoRows: "autoRows", gridAutoColumns: "autoColumns", scrollbarThumbColor: "scrollbarColor", wordWrap: "overflowWrap" };
const BOXES = new Set(["padding", "margin", "borderWidth"]);
const CORNERS = ["topLeft", "topRight", "bottomRight", "bottomLeft"] as const;
const DYNAMIC = /var\(|light-dark\(|\d[dsl]?(vw|vh|vmin|vmax)\b/;
/** Properties that write logical keys (`padding-inline-start`, `border-inline`, `border-start-end-radius`). */
const LOGICAL_PROPERTY = /Inline|Block|^border(Start|End)(Start|End)Radius$/;
/** Inherited like a custom property, and kept with them: "light" or "dark", for `light-dark()`. */
const COLOR_SCHEME = "color-scheme";
const inherits = (name: string) => name.startsWith("--") || name === COLOR_SCHEME;
const kebab = (name: string) => name.startsWith("--") ? name : name.replace(/[A-Z]/g, letter => "-" + letter.toLowerCase());

/** What a value is resolved against: the viewport for `vw`/`vh`, the font size for `em`. */
export interface CssContext { width: number; height: number; fontSize: number; /** The element's size: `transform` turns about its centre, as CSS does. */ box?: { width: number; height: number }; /** The root's font size (`rem`), 16 px by default. */ rem?: number; /** The element's line box in px (`lh`). */ lineHeight?: number; /** The parent's font size, which `font-size` is of, where not `fontSize`. */ inheritedFontSize?: number; /** The element's own font size, when the cascade settled it before these declarations. */ ownFontSize?: number; /** The values were checked as they were set (`setDeclarationCheck`), but for those `DEFERRED`. */ checked?: boolean }
const DEFAULT_CONTEXT: CssContext = { width: 1120, height: 820, fontSize: 16 };

/** CSS 1–4 value box shorthand as Tarve's per-side object. */
function box(value: unknown): unknown {
  if (!Array.isArray(value)) return value;
  const [top, right = top, bottom = top, left = right] = value;
  return { top, right, bottom, left };
}

/** Tarve's line box when no `line-height` says otherwise (the theme's font), for `lh` and `rlh`. */
const LINE_HEIGHT = 1.5;
/** px per CSS absolute unit (1in = 96px = 2.54cm, 1Q = 0.25mm, 1pt = 1/72in, 1pc = 12pt). */
const ABSOLUTE: Record<string, number> = { cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6, in: 96, pt: 4 / 3, pc: 16 };
/** deg per CSS angle unit. */
const ANGLES: Record<string, number> = { deg: 1, rad: 180 / Math.PI, turn: 360, grad: 0.9 };

/** px per `unit`, or undefined when it is not a length unit known here. */
function unitLength(unit: string, context: CssContext): number | undefined {
  // `dvh`/`svh`/`lvh` (and `*vw`…): a desktop window has no collapsing browser toolbars, so all are `vh`.
  const viewport = unit.length > 2 && unit.charCodeAt(1) === 118 && (unit[0] === "d" || unit[0] === "s" || unit[0] === "l") ? unit.slice(1) : unit;
  switch (viewport) {
    case "rem": return context.rem ?? 16;
    case "em": return context.fontSize;
    // Without the font's metrics, CSS takes `ch` and `ex` as 0.5em.
    case "ch": case "ex": return context.fontSize / 2;
    case "lh": return context.lineHeight ?? context.fontSize * LINE_HEIGHT;
    case "rlh": return (context.rem ?? 16) * LINE_HEIGHT;
    case "vw": case "vi": return context.width / 100;
    case "vh": case "vb": return context.height / 100;
    case "vmin": return Math.min(context.width, context.height) / 100;
    case "vmax": return Math.max(context.width, context.height) / 100;
    default: {
      const lower = unit.toLowerCase();
      return lower !== unit ? unitLength(lower, context) : ABSOLUTE[unit];
    }
  }
}

/** A math value in its canonical unit: a number (""), px, %, deg or ms; px also take `percent` % of the box. */
interface Quantity { value: number; unit: string; percent: number }
/** An infinite calculation is the largest value its context holds (CSS leaves the bound to the engine). */
const LARGEST = 2147483647;
const MATH_START = /^(?:calc|min|max|clamp|round|mod|rem|sin|cos|tan|asin|acos|atan2?|pow|sqrt|hypot|log|exp|abs|sign)\(/i;
const MATH_NAME = /(calc|min|max|clamp|round|mod|rem|sin|cos|tan|asin|acos|atan2|atan|pow|sqrt|hypot|log|exp|abs|sign)\(/iy;
const NUMBER_TOKEN = /([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%|[a-z]+)?/iy;
const CONSTANT = /(-?)(pi|e|infinity|nan)(?![\w(-])/iy;
const STRATEGY = /(nearest|up|down|to-zero)\s*,/iy;
const NONE = /none(?![\w(-])/iy;
const MATH_ERROR = new SyntaxError("not a math value");
const plain = (value: number): Quantity => ({ value, unit: "", percent: 0 });
const scaled = (quantity: Quantity, by: number): Quantity => ({ value: quantity.value * by, unit: quantity.unit, percent: quantity.percent * by });
const finite = (value: number) => Number.isNaN(value) ? 0 : Math.max(-LARGEST, Math.min(LARGEST, value));

function quantityOf(number: number, unit: string, context: CssContext): Quantity | undefined {
  if (!unit || unit === "%") return { value: number, unit, percent: 0 };
  if (unit === "px") return { value: number, unit, percent: 0 };
  const lower = unit.toLowerCase();
  const angle = ANGLES[lower];
  if (angle) return { value: number * angle, unit: "deg", percent: 0 };
  if (lower === "s" || lower === "ms") return { value: lower === "s" ? number * 1000 : number, unit: "ms", percent: 0 };
  const px = unitLength(unit, context);
  return px === undefined ? undefined : { value: number * px, unit: "px", percent: 0 };
}

/**
 * CSS math (`calc()`, `min()`, `clamp()`, `round()`, `sin()`, `pow()`, `pi`…) at `from`: the call
 * there, or with `whole` the expression filling `source`. Its value and where it ends; undefined for
 * one that does not compute here (mixed units, a percentage inside `min()`, an unknown unit).
 */
function parseMath(source: string, from: number, context: CssContext, whole: boolean): [Quantity, number] | undefined {
  let index = from;
  const fail = (): never => { throw MATH_ERROR; };
  const space = () => { while (index < source.length && source.charCodeAt(index) <= 32) index++; };
  const sticky = (pattern: RegExp) => {
    pattern.lastIndex = index;
    const match = pattern.exec(source);
    if (match) index = pattern.lastIndex;
    return match;
  };
  const expect = (char: string) => { space(); if (source[index] !== char) fail(); index++; };
  /** The unit `values` share; a length with a percentage shares none. */
  const same = (values: Quantity[]) => {
    const unit = values[0]!.unit;
    if (values.some(value => value.unit !== unit || value.percent)) fail();
    return unit;
  };
  const number = (quantity: Quantity) => quantity.unit ? fail() : quantity.value;
  const add = (a: Quantity, b: Quantity): Quantity => {
    if (a.unit === b.unit) return { value: a.value + b.value, unit: a.unit, percent: a.percent + b.percent };
    if (a.unit === "%" && b.unit === "px") return { value: b.value, unit: "px", percent: b.percent + a.value };
    if (a.unit === "px" && b.unit === "%") return { value: a.value, unit: "px", percent: a.percent + b.value };
    return fail();
  };
  const list = (): Quantity[] => {
    const values = [sum()];
    for (space(); source[index] === ","; space()) { index++; values.push(sum()); }
    expect(")");
    return values;
  };
  const call = (name: string): Quantity => {
    if (name === "clamp") {
      const bound = () => { space(); return sticky(NONE) ? undefined : sum(); };
      const low = bound();
      expect(",");
      const middle = sum();
      expect(",");
      const high = bound();
      expect(")");
      const unit = same([middle, ...(low ? [low] : []), ...(high ? [high] : [])]);
      return { value: Math.max(low?.value ?? -Infinity, Math.min(middle.value, high?.value ?? Infinity)), unit, percent: 0 };
    }
    space();
    const strategy = name === "round" ? sticky(STRATEGY)?.[1]!.toLowerCase() ?? "nearest" : "";
    const values = list();
    const [a, b] = values as [Quantity, Quantity | undefined];
    const count = (least: number, most = least) => { if (values.length < least || values.length > most) fail(); };
    switch (name) {
      case "calc": count(1); return a;
      case "min": case "max": return { value: (name === "min" ? Math.min : Math.max)(...values.map(value => value.value)), unit: same(values), percent: 0 };
      case "round": {
        count(1, 2);
        // A number rounds to an integer; any other value needs its step.
        const step = b ?? (a.unit ? fail() : plain(1));
        const unit = same([a, step]);
        const ratio = a.value / step.value, down = Math.floor(ratio) * step.value, up = Math.ceil(ratio) * step.value;
        const value = strategy === "up" ? up : strategy === "down" ? down : strategy === "to-zero" ? Math.trunc(ratio) * step.value
          : a.value - down < up - a.value ? down : up;
        return { value, unit, percent: 0 };
      }
      case "mod": case "rem": {
        count(2);
        const unit = same(values), ratio = a.value / b!.value;
        // `mod()` takes the sign of the divisor, `rem()` that of the dividend.
        return { value: a.value - b!.value * (name === "mod" ? Math.floor(ratio) : Math.trunc(ratio)), unit, percent: 0 };
      }
      case "sin": case "cos": case "tan": {
        count(1);
        if (a.unit !== "" && a.unit !== "deg") fail();
        return plain(Math[name](a.unit ? a.value * Math.PI / 180 : a.value));
      }
      case "asin": case "acos": case "atan": count(1); return { value: Math[name](number(a)) * 180 / Math.PI, unit: "deg", percent: 0 };
      case "atan2": count(2); same(values); return { value: Math.atan2(a.value, b!.value) * 180 / Math.PI, unit: "deg", percent: 0 };
      case "pow": count(2); return plain(number(a) ** number(b!));
      case "sqrt": count(1); return plain(Math.sqrt(number(a)));
      case "hypot": return { value: Math.hypot(...values.map(value => value.value)), unit: same(values), percent: 0 };
      case "log": count(1, 2); return plain(b ? Math.log(number(a)) / Math.log(number(b)) : Math.log(number(a)));
      case "exp": count(1); return plain(Math.exp(number(a)));
      case "abs": count(1); return { value: Math.abs(a.value), unit: same(values), percent: 0 };
      default: count(1); same(values); return plain(Math.sign(a.value));
    }
  };
  const atom = (): Quantity => {
    space();
    if (source[index] === "(") { index++; const value = sum(); expect(")"); return value; }
    const name = sticky(MATH_NAME);
    if (name) return call(name[1]!.toLowerCase());
    const token = sticky(NUMBER_TOKEN);
    if (token) return quantityOf(Number(token[1]), token[2] ?? "", context) ?? fail();
    const constant = sticky(CONSTANT);
    if (!constant) return fail();
    const which = constant[2]!.toLowerCase();
    const value = which === "pi" ? Math.PI : which === "e" ? Math.E : which === "nan" ? NaN : Infinity;
    return plain(constant[1] ? -value : value);
  };
  const product = (): Quantity => {
    let left = atom();
    for (;;) {
      space();
      const operator = source[index];
      if (operator !== "*" && operator !== "/") return left;
      index++;
      const right = atom();
      if (operator === "*") left = !left.unit ? scaled(right, left.value) : !right.unit ? scaled(left, right.value) : fail();
      else left = !right.unit ? scaled(left, 1 / right.value) : left.unit === right.unit && !left.percent && !right.percent ? plain(left.value / right.value) : fail();
    }
  };
  const sum = (): Quantity => {
    let left = product();
    for (;;) {
      space();
      const operator = source[index];
      if (operator !== "+" && operator !== "-") return left;
      index++;
      const right = product();
      left = add(left, operator === "-" ? scaled(right, -1) : right);
    }
  };
  try {
    const value = whole ? sum() : atom();
    if (whole) { space(); if (index !== source.length) return undefined; }
    return [value, index];
  } catch (error) {
    if (error !== MATH_ERROR) throw error;
    return undefined;
  }
}

/** A math value as CSS text; a length with a percentage in px and % alone (`calc(50% - 12px)`). */
function mathText({ value, unit, percent }: Quantity): string {
  const amount = finite(value);
  if (unit === "px" && percent) {
    const share = `${Math.round(finite(percent) * 1e6) / 1e6}%`;
    return amount ? `calc(${share} ${amount < 0 ? "-" : "+"} ${Math.round(Math.abs(amount) * 1000) / 1000}px)` : share;
  }
  return unit === "px" ? `${Math.round(amount * 1000) / 1000}px` : `${Math.round(amount * 1e6) / 1e6}${unit}`;
}
/** What `mathText` writes for a length with a percentage. */
const MIXED_LENGTH = /^calc\((-?\d*\.?\d+)% ([+-]) (\d*\.?\d+)px\)$/;
const PERCENTAGE = /^(-?\d*\.?\d+)%$/;

/** A math expression of lengths (or numbers) alone, in px. */
function mathLength(text: string, context: CssContext): number | undefined {
  const [quantity] = parseMath(text, 0, context, true) ?? [];
  return quantity && (quantity.unit === "" || (quantity.unit === "px" && !quantity.percent)) ? finite(quantity.value) : undefined;
}

/** px plus a percentage of the box: a length, `50%` or `calc(50% - 12px)`. */
function lengthPercentage(text: string, context: CssContext): [px: number, percent: number] | undefined {
  const px = length(text, "x", context);
  if (px !== undefined) return [px, 0];
  const percent = PERCENTAGE.exec(text);
  if (percent) return [0, Number(percent[1])];
  const mixed = MIXED_LENGTH.exec(text);
  return mixed ? [Number(mixed[3]) * (mixed[2] === "-" ? -1 : 1), Number(mixed[1])] : undefined;
}

const LENGTH = /^(-?\d*\.?\d+(?:e[+-]?\d+)?)([a-z]*)$/i;
function length(part: string, property: string, context: CssContext): number | undefined {
  const match = LENGTH.exec(part);
  if (!match) return MATH_START.test(part) ? mathLength(part, context) : undefined;
  const value = Number(match[1]), unit = match[2]!;
  if (unit === "px") return value;
  if (!unit) return value === 0 || UNITLESS.has(property) ? value : undefined;
  const px = unitLength(unit, context);
  return px === undefined ? undefined : value * px;
}

function cssValue(property: string, raw: string, context: CssContext): unknown {
  const value = raw.trim();
  // A number is a multiple of the font size; a length (`20px`, `1.5rem`, `2em`) is Tarve's `"Npx"`.
  if (property === "lineHeight" && !/^\d*\.?\d+$/.test(value)) {
    const px = length(value, property, context);
    if (px !== undefined) return `${px}px`;
  }
  const parts = words(value);
  // Percentages stay CSS text per side (`padding: 5% 10%`): native resolves them against the box.
  const lengths = parts.map(part => length(part, property, context)
    ?? (PERCENTAGE.test(part) || (part === "auto" && property === "margin") ? part : undefined));
  if (lengths.every(item => item !== undefined)) return lengths.length === 1 ? lengths[0] : lengths;
  return parts.some(isMath) ? undefined : value;
}
const isMath = (part: string) => part.endsWith(")") && MATH_START.test(part);
/** Whether a computed value still holds math (a percentage with a length), which only the box resolves and native has no form for: the declaration is dropped. */
const leavesMath = (value: string) => value.includes("(") && words(value).some(isMath);

/** Grid tracks as native reads them: `min(100%, 200px)` is the length and `calc(50% - 8px)` the percentage, the closest it has; undefined with other math. */
function gridTracks(value: string, context: CssContext): string | undefined {
  if (!MATH_OR_ENV.test(value)) return value;
  const out = value.replace(/\bmin\(([^(),]*),([^(),]*)\)/gi, (whole, ...args: string[]) => {
    const [first, second] = [args[0]!, args[1]!].map(arg => parseMath(arg, 0, context, true)?.[0]);
    const limit = first?.unit === "%" && first.value === 100 ? second : second?.unit === "%" && second.value === 100 ? first : undefined;
    return limit?.unit === "px" && !limit.percent ? `${limit.value}px` : whole;
  }).replace(/\bcalc\((-?\d*\.?\d+%) [+-] \d*\.?\d+px\)/g, "$1");
  return MATH_OR_ENV.test(out) ? undefined : out;
}

const ENV = /\benv\(([^()]*)\)/g;
const MATH_CALL = /\b(?:calc|min|max|clamp|round|mod|rem|sin|cos|tan|asin|acos|atan2?|pow|sqrt|hypot|log|exp|abs|sign)\(/gi;
// One test, cheaper than MATH_CALL's search, for the values (nearly all) with no math in them.
const MATH_OR_ENV = /\b(?:calc|min|max|clamp|round|mod|rem|sin|cos|tan|asin|acos|atan2?|pow|sqrt|hypot|log|exp|abs|sign|env)\(/i;
/**
 * The math in a value computed (`calc()`, `min()`, `clamp()`, `round()`, `sin()`…, of px, rem, em,
 * viewport and absolute units): each call that computes becomes its value, a length with a percentage
 * `calc()` of px and % for the box to resolve. One that does not keeps its text, the calls inside it
 * computed. `env()` takes its fallback, else 0 (no notch, no safe-area insets on a desktop window).
 */
function resolveMath(value: string, context: CssContext): string {
  if (!MATH_OR_ENV.test(value)) return value;
  if (value.includes("env(")) value = value.replace(ENV, (_, args: string) => args.split(",").slice(1).join(",").trim() || "0px");
  MATH_CALL.lastIndex = 0;
  let match = MATH_CALL.exec(value);
  if (!match) return value;
  let out = "", last = 0;
  for (; match; match = MATH_CALL.exec(value)) {
    const parsed = parseMath(value, match.index, context, false);
    if (!parsed) continue;
    out += value.slice(last, match.index) + mathText(parsed[0]);
    last = MATH_CALL.lastIndex = parsed[1];
  }
  return last ? out + value.slice(last) : value;
}

type Matrix = [number, number, number, number, number, number];
const multiply = (m: Matrix, n: Matrix): Matrix => [
  m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1],
  m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3],
  m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5],
];

/** A transform function and its arguments, a `calc()` among them kept whole (`translateX(calc(50% - 4px))`). */
const TRANSFORM_FUNCTION = /([a-zA-Z0-9]+)\(((?:[^()]|\([^()]*\))*)\)/g;
const transformArguments = (args: string) => args.includes("(") ? words(args.replace(/,/g, " ")) : args.split(/\s*,\s*|\s+/).filter(Boolean);

/**
 * A CSS `transform` list in the order Tarve's `transform` composes (translate, rotate, skew,
 * scale, about the box's centre), so it needs no box size: percents stay percents of the box.
 * Undefined for another order or `matrix()`, which take the matrix form.
 */
function transformObject(value: string, context: CssContext): Record<string, number> | undefined {
  if (value.trim() === "none") return {};
  const out = { x: 0, y: 0, xPercent: 0, yPercent: 0, rotate: 0, skewX: 0, skewY: 0, scaleX: 1, scaleY: 1 };
  const toDeg = (text: string) => {
    const match = /^(-?\d*\.?\d+)(deg|rad|turn|grad)?$/.exec(text.trim());
    if (!match) return undefined;
    const amount = Number(match[1]);
    return match[2] === "rad" ? amount * 180 / Math.PI : match[2] === "turn" ? amount * 360 : match[2] === "grad" ? amount * 0.9 : amount;
  };
  const shift = (text: string, axis: "x" | "y") => {
    const amount = lengthPercentage(text, context);
    if (!amount) return false;
    out[axis] += amount[0];
    out[axis === "x" ? "xPercent" : "yPercent"] += amount[1];
    return true;
  };
  let phase = 0;
  const functions = [...value.matchAll(TRANSFORM_FUNCTION)];
  if (!functions.length || value.replace(TRANSFORM_FUNCTION, "").trim()) return undefined;
  for (const [, name, args] of functions) {
    const parts = transformArguments(args!);
    const order = /^translate/.test(name!) ? 0 : /^rotate/.test(name!) ? 1 : /^skew/.test(name!) ? 2 : /^scale/.test(name!) ? 3 : -1;
    if (order < phase) return undefined;
    phase = order;
    switch (name) {
      case "translate": case "translate3d": if (!shift(parts[0] ?? "0", "x") || !shift(parts[1] ?? "0", "y")) return undefined; break;
      case "translateX": if (!shift(parts[0] ?? "0", "x")) return undefined; break;
      case "translateY": if (!shift(parts[0] ?? "0", "y")) return undefined; break;
      case "rotate": case "rotateZ": { const angle = toDeg(parts[0] ?? "0"); if (angle === undefined) return undefined; out.rotate += angle; break; }
      case "skew": { const x = toDeg(parts[0] ?? "0"), y = toDeg(parts[1] ?? "0"); if (x === undefined || y === undefined) return undefined; out.skewX += x; out.skewY += y; break; }
      case "skewX": { const x = toDeg(parts[0] ?? "0"); if (x === undefined) return undefined; out.skewX += x; break; }
      case "skewY": { const y = toDeg(parts[0] ?? "0"); if (y === undefined) return undefined; out.skewY += y; break; }
      case "scale": { const x = Number(parts[0] ?? 1), y = Number(parts[1] ?? parts[0] ?? 1); out.scaleX *= x; out.scaleY *= y; break; }
      case "scaleX": out.scaleX *= Number(parts[0] ?? 1); break;
      case "scaleY": out.scaleY *= Number(parts[0] ?? 1); break;
      default: return undefined;
    }
  }
  if (![out.scaleX, out.scaleY].every(Number.isFinite)) return undefined;
  return transformRecord(out);
}

interface TransformFields { x: number; y: number; xPercent: number; yPercent: number; rotate: number; skewX: number; skewY: number; scaleX: number; scaleY: number; originX?: number; originY?: number }
/** Tarve's transform object of `out`, without the fields that leave the box as it is. */
function transformRecord(out: TransformFields): Record<string, number> {
  // `scale(0)` hides the box; native inverts the transform and takes no zero.
  out.scaleX ||= 1e-5;
  out.scaleY ||= 1e-5;
  const result: Record<string, number> = {};
  for (const key of ["x", "y", "xPercent", "yPercent", "rotate", "skewX", "skewY"] as const) if (out[key] !== 0) result[key] = out[key];
  if (out.scaleX === out.scaleY) { if (out.scaleX !== 1) result.scale = out.scaleX; }
  else { result.scaleX = out.scaleX; result.scaleY = out.scaleY; }
  if (out.originX !== undefined && out.originX !== 0.5) result.originX = out.originX;
  if (out.originY !== undefined && out.originY !== 0.5) result.originY = out.originY;
  return result;
}

/** `matrix` about the point (`x`, `y`) of the box, as `transform-origin` puts it. */
const about = (matrix: Matrix, x: number, y: number): Matrix => multiply(multiply([1, 0, 0, 1, x, y], matrix), [1, 0, 0, 1, -x, -y]);
const rotation = (degrees: number): Matrix => {
  const angle = degrees * Math.PI / 180;
  return [Math.cos(angle), Math.sin(angle), -Math.sin(angle), Math.cos(angle), 0, 0];
};

/** A CSS `transform` list as one matrix about the box's top left (Tarve's matrix origin); percentages are of `context.box`. */
function transformSteps(value: string, context: CssContext): Matrix | undefined {
  if (value.trim() === "none") return [1, 0, 0, 1, 0, 0];
  const { width = 0, height = 0 } = context.box ?? {};
  const toPx = (text: string, axis: number) => {
    const amount = lengthPercentage(text, context);
    return amount ? amount[0] + amount[1] * axis / 100 : 0;
  };
  const toRad = (text: string) => {
    const match = /^(-?\d*\.?\d+)(deg|rad|turn|grad)?$/.exec(text.trim());
    return match ? Number(match[1]) * ANGLES[match[2] ?? "deg"]! * Math.PI / 180 : 0;
  };
  let matrix: Matrix = [1, 0, 0, 1, 0, 0];
  for (const [, name, args] of value.matchAll(TRANSFORM_FUNCTION)) {
    const parts = transformArguments(args!);
    let step: Matrix;
    switch (name) {
      case "translate": step = [1, 0, 0, 1, toPx(parts[0] ?? "0", width), toPx(parts[1] ?? "0", height)]; break;
      case "translateX": step = [1, 0, 0, 1, toPx(parts[0] ?? "0", width), 0]; break;
      case "translateY": step = [1, 0, 0, 1, 0, toPx(parts[0] ?? "0", height)]; break;
      case "translate3d": step = [1, 0, 0, 1, toPx(parts[0] ?? "0", width), toPx(parts[1] ?? "0", height)]; break;
      case "scale": { const x = Number(parts[0] ?? 1), y = Number(parts[1] ?? parts[0] ?? 1); step = [x, 0, 0, y, 0, 0]; break; }
      case "scaleX": step = [Number(parts[0] ?? 1), 0, 0, 1, 0, 0]; break;
      case "scaleY": step = [1, 0, 0, Number(parts[0] ?? 1), 0, 0]; break;
      case "rotate": case "rotateZ": { const angle = toRad(parts[0] ?? "0"); step = [Math.cos(angle), Math.sin(angle), -Math.sin(angle), Math.cos(angle), 0, 0]; break; }
      case "skew": step = [1, Math.tan(toRad(parts[1] ?? "0")), Math.tan(toRad(parts[0] ?? "0")), 1, 0, 0]; break;
      case "skewX": step = [1, 0, Math.tan(toRad(parts[0] ?? "0")), 1, 0, 0]; break;
      case "skewY": step = [1, Math.tan(toRad(parts[0] ?? "0")), 0, 1, 0, 0]; break;
      case "matrix": step = parts.slice(0, 6).map(Number) as Matrix; break;
      default: return undefined;
    }
    matrix = multiply(matrix, step);
  }
  return matrix;
}

/** Tarve's transform object as a matrix about the box's top left (translate, rotate, skew, scale). */
function objectSteps(own: Record<string, number>, width: number, height: number): Matrix {
  const move: Matrix = [1, 0, 0, 1, (own.x ?? 0) + (own.xPercent ?? 0) * width / 100, (own.y ?? 0) + (own.yPercent ?? 0) * height / 100];
  const skew: Matrix = [1, Math.tan((own.skewY ?? 0) * Math.PI / 180), Math.tan((own.skewX ?? 0) * Math.PI / 180), 1, 0, 0];
  return multiply(multiply(multiply(move, rotation(own.rotate ?? 0)), skew), [own.scaleX ?? own.scale ?? 1, 0, 0, own.scaleY ?? own.scale ?? 1, 0, 0]);
}

/** What a box's transform was made of (`translate`, `rotate`, `scale`, `transform`, `transform-origin`), by the value made. */
interface TransformParts { translate?: string; rotate?: string; scale?: string; transform?: string | Record<string, number>; origin?: string }
const transformParts = new WeakMap<object, TransformParts>();
const NUMBER = /^-?\d*\.?\d+(?:e[+-]?\d+)?$/i;
const ANGLE = /^(-?\d*\.?\d+(?:e[+-]?\d+)?)(deg|rad|turn|grad)$/i;
const ORIGIN_KEYWORDS: Record<string, [axis: string, at: number]> = { left: ["x", 0], right: ["x", 1], top: ["y", 0], bottom: ["y", 1], center: ["", 0.5] };
/** A z length or factor: depth, which Tarve does not draw, but which must be valid. */
const depth = (part: string | undefined, valid: boolean) => part === undefined || valid;

/** `translate: 10px 50%`: px and a percentage of the box on each axis. */
function translateOf(value: string, context: CssContext): [x: [number, number], y: [number, number]] | undefined {
  if (value === "none") return [[0, 0], [0, 0]];
  const parts = words(value);
  const x = lengthPercentage(parts[0]!, context), y = parts[1] === undefined ? [0, 0] as [number, number] : lengthPercentage(parts[1], context);
  return x && y && parts.length <= 3 && depth(parts[2], length(parts[2] ?? "", "x", context) !== undefined) ? [x, y] : undefined;
}

/** `rotate: 45deg` (`z 45deg`, `0 0 1 45deg`) in deg; undefined about another axis, a turn in 3D. */
function rotateOf(value: string): number | undefined {
  if (value === "none") return 0;
  const parts = words(value);
  const at = parts.findIndex(part => ANGLE.test(part) || part === "0");
  if (at < 0) return undefined;
  const angle = ANGLE.exec(parts[at]!);
  const turn = angle ? Number(angle[1]) * ANGLES[angle[2]!.toLowerCase()]! : 0;
  const axis = parts.filter((_, index) => index !== at);
  if (!axis.length || (axis.length === 1 && axis[0] === "z")) return turn;
  if (axis.length !== 3 || !axis.every(part => NUMBER.test(part)) || Number(axis[0]) || Number(axis[1]) || !Number(axis[2])) return undefined;
  return Math.sign(Number(axis[2])) * turn;
}

/** `scale: 1.5` or `2 50%`: the x and y factors. */
function scaleOf(value: string): [number, number] | undefined {
  if (value === "none") return [1, 1];
  const factors = words(value).map(part => PERCENTAGE.test(part) ? Number(part.slice(0, -1)) / 100 : NUMBER.test(part) ? Number(part) : NaN);
  return factors.length <= 3 && !factors.some(Number.isNaN) ? [factors[0]!, factors[1] ?? factors[0]!] : undefined;
}

/** `transform-origin: right 10px`: on each axis a fraction of the box and px. */
function originOf(value: string, context: CssContext): [x: [number, number], y: [number, number]] | undefined {
  const parts = words(value);
  if (parts.length > 3 || !depth(parts[2], length(parts[2] ?? "", "x", context) !== undefined)) return undefined;
  let [first = "center", second = "center"] = parts;
  // A vertical keyword first (`top left`, `top`), or a horizontal one second, names the axes the other way.
  if (ORIGIN_KEYWORDS[first]?.[0] === "y" || ORIGIN_KEYWORDS[second]?.[0] === "x") [first, second] = [second, first];
  const axis = (text: string, which: string): [number, number] | undefined => {
    const keyword = ORIGIN_KEYWORDS[text];
    if (keyword) return keyword[0] === "" || keyword[0] === which ? [keyword[1], 0] : undefined;
    const amount = lengthPercentage(text, context);
    return amount && [amount[1] / 100, amount[0]];
  };
  const x = axis(first, "x"), y = axis(second, "y");
  return x && y ? [x, y] : undefined;
}

/**
 * The box's transform from its parts as CSS composes them, about its origin: `translate`, `rotate`,
 * `scale`, then `transform`. Tarve's object (translate, rotate, skew, scale) holds them while they
 * commute so; else the matrix of the element's box, as the `transform` list alone takes.
 */
function composeTransform(style: Record<string, unknown>, parts: TransformParts, context: CssContext): void {
  const [[x, xPercent], [y, yPercent]] = parts.translate ? translateOf(parts.translate, context)! : [[0, 0], [0, 0]];
  const rotate = parts.rotate ? rotateOf(parts.rotate)! : 0;
  const [scaleX, scaleY] = parts.scale ? scaleOf(parts.scale)! : [1, 1];
  const origin = parts.origin ? originOf(parts.origin, context) : undefined;
  const own = typeof parts.transform === "string" ? transformObject(parts.transform, context) : parts.transform ?? {};
  const box = context.box;
  let fields: TransformFields | undefined;
  if (own) {
    const [ownX = 0, ownY = 0, ownXPercent = 0, ownYPercent = 0, ownRotate = 0, skewX = 0, skewY = 0] = [own.x, own.y, own.xPercent, own.yPercent, own.rotate, own.skewX, own.skewY];
    const ownScaleX = own.scaleX ?? own.scale ?? 1, ownScaleY = own.scaleY ?? own.scale ?? 1;
    const moves = ownX || ownY || ownXPercent || ownYPercent;
    if (!moves && !ownRotate && !skewX && !skewY && ownScaleX === 1 && ownScaleY === 1) fields = { x, y, xPercent, yPercent, rotate, skewX, skewY, scaleX, scaleY };
    else if (!rotate && scaleX === 1 && scaleY === 1) fields = { x: x + ownX, y: y + ownY, xPercent: xPercent + ownXPercent, yPercent: yPercent + ownYPercent, rotate: ownRotate, skewX, skewY, scaleX: ownScaleX, scaleY: ownScaleY };
    // An even scale commutes with the rest.
    else if (!moves && scaleX === scaleY) fields = { x, y, xPercent, yPercent, rotate: rotate + ownRotate, skewX, skewY, scaleX: scaleX * ownScaleX, scaleY: scaleY * ownScaleY };
  }
  // A length in the origin is a fraction of the box only once its size is known; else it turns about its centre.
  const at = origin && (!(origin[0][1] || origin[1][1]) || (box?.width && box.height))
    ? [origin[0][0] + origin[0][1] / (box?.width || 1), origin[1][0] + origin[1][1] / (box?.height || 1)] : undefined;
  let value: object;
  if (fields) {
    if (at) [fields.originX, fields.originY] = at;
    value = style.transform = transformRecord(fields);
    if (style.transformMatrix !== undefined) style.transformMatrix = undefined;
  } else {
    const width = box?.width ?? 0, height = box?.height ?? 0;
    const steps = typeof parts.transform === "string" ? transformSteps(parts.transform, context) : own && objectSteps(own, width, height);
    if (!steps) return;
    let matrix = multiply([1, 0, 0, 1, x + xPercent * width / 100, y + yPercent * height / 100], rotation(rotate));
    matrix = multiply(multiply(matrix, [scaleX, 0, 0, scaleY, 0, 0]), steps);
    matrix = origin ? about(matrix, origin[0][0] * width + origin[0][1], origin[1][0] * height + origin[1][1]) : about(matrix, width / 2, height / 2);
    if (!matrix.every(Number.isFinite)) return;
    value = style.transformMatrix = matrix;
    if (style.transform !== undefined) style.transform = undefined;
  }
  transformParts.set(value, parts);
}

/** Substitutes `var(--name, fallback)` from `variables`. */
function substitute(value: string, variables: ReadonlyMap<string, string> | undefined): string {
  let out = value;
  for (let guard = 0; guard < 8 && out.includes("var("); guard++) {
    out = out.replace(/var\(\s*(--[\w-]+)\s*(?:,\s*((?:[^()]|\([^()]*\))*))?\)/g, (_, name: string, fallback: string | undefined) => variables?.get(name) ?? fallback?.trim() ?? "");
  }
  return out;
}

/** `value` with each `light-dark(a, b)` as the side that applies; empty (no declaration) when one is malformed. */
function pickScheme(value: string, dark: boolean): string {
  for (let start: number; (start = value.indexOf("light-dark(")) >= 0;) {
    const open = start + "light-dark(".length;
    let depth = 1, comma = -1, end = open;
    for (; end < value.length; end++) {
      const char = value[end];
      if (char === "(") depth++;
      else if (char === ")" && --depth === 0) break;
      else if (char === "," && depth === 1 && comma < 0) comma = end;
    }
    if (comma < 0 || end === value.length) return "";
    value = value.slice(0, start) + (dark ? value.slice(comma + 1, end) : value.slice(open, comma)).trim() + value.slice(end + 1);
  }
  return value;
}

/** A declared value as it computes: custom properties, the side of `light-dark()` and math resolved. */
function computedValue(value: string, context: CssContext, variables: ReadonlyMap<string, string> | undefined): string {
  if (deferred(value)) variablesRead = true;
  if (value.includes("var(")) value = substitute(value, variables);
  if (value.includes("light-dark(")) value = pickScheme(value, variables?.get(COLOR_SCHEME) === "dark");
  return resolveMath(value, context);
}

const CURRENT_COLOR = /currentcolor/gi;
/** Whether some `text-decoration` draws several lines, which native takes in a run of text only. */
export const decoration = { lines: false };
/** Whether a `filter` uses `currentColor` inside another colour; alone in `drop-shadow()`, native resolves it. */
export function mixesCurrentColor(value: string): boolean {
  for (const { index } of value.matchAll(CURRENT_COLOR)) {
    const before = value.slice(0, index);
    if (before.split("(").length - before.split(")").length > 1) return true;
  }
  return false;
}
/** By key, then value. */
const verdicts = new Map<string, Map<string, boolean>>();
/** A gradient's numbers but zero (which may go without a unit): none decides whether it holds, and a script may turn one every frame. */
const GRADIENT_NUMBER = /(?<![#\w.])(?:[1-9]\d*(?:\.\d+)?|0?\.\d+)/g;
// The percentages of `color-mix()` have a range.
const holdsGradient = (key: string, value: string) => holds(key, value.includes("color-mix(") ? value : value.replace(GRADIENT_NUMBER, "1"));
/** Whether a Tarve style can hold `value` for `key`; one it cannot would fail the whole render. */
function holds(key: string, value: string): boolean {
  let known = verdicts.get(key);
  if (!known) verdicts.set(key, known = new Map());
  let verdict = known.get(value);
  if (verdict === undefined) {
    const plain = value.replace(CURRENT_COLOR, "#000");
    if (plain !== value && (key !== "filter" || mixesCurrentColor(value))) styleDependencies.currentColor = true;
    verdict = acceptsStyleValue(key, plain);
    if (known.size >= 1024) known.clear();
    known.set(value, verdict);
  }
  return verdict;
}

/** The colours an animation or script writes, a new value every frame: known to hold without a lookup. */
const PLAIN_COLOR = /^(?:#(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})|(?:rgba?\(\d+(?:\.\d+)?(?:, ?| )\d+(?:\.\d+)?(?:, ?| )\d+(?:\.\d+)?|hsla?\(-?\d+(?:\.\d+)?(?:deg)?(?:, ?| )\d+(?:\.\d+)?%(?:, ?| )\d+(?:\.\d+)?%)(?:(?:, ?| ?\/ ?)\d*\.?\d+%?)?\))$/i;
const isColor = (value: string) => PLAIN_COLOR.test(value) || holds("color", value);
/** `border` and `outline` words with no native form: valid, and skipped. */
const UNDRAWN_LINE = /^(thin|medium|thick|groove|ridge|inset|outset|auto)$/;
const DECORATION_LINE = /^(none|underline|overline|line-through)$/;
const DECORATION_STYLE = /^(solid|double|dotted|dashed|wavy)$/;
/** What leaves a `background` with no image and no colour. */
const RESET = /^(none|initial|unset|revert|revert-layer)$/;

const SHADOW_LENGTH = /(-?\d*\.?\d+)(r?em|ex|ch|r?lh|[dsl]?v(?:w|h|i|b|min|max)|cm|mm|in|pt|pc|q)\b/gi;
// Far cheaper than SHADOW_LENGTH where no length needs converting, as in a shadow a script sets every frame.
const SHADOW_UNIT = /\d(?:r?em|ex|ch|r?lh|[dsl]?v(?:w|h|i|b|min|max)|cm|mm|in|pt|pc|q)\b/i;
/** A shadow with its lengths in px, which the style compiler reads (`0 0.1em 0.5em`). */
function shadowLengths(value: string, context: CssContext): string {
  return SHADOW_UNIT.test(value) ? value.replace(SHADOW_LENGTH, (_, number: string, unit: string) => `${Number(number) * unitLength(unit, context)!}px`) : value;
}

type Check = (value: string, context: CssContext) => boolean;
/** What a property's name says about how its declarations are read, worked out once per name. */
interface Trait {
  property: string;
  check: Check | undefined;
  /** Writes logical keys. */
  logical: boolean;
  /** `border`, `outline` or one side's shorthand, and that side. */
  line: boolean; lineSide?: string;
  /** `border-<side>-color`'s side. */
  colorSide?: string;
  /** `place-<which>`. */
  place?: string;
  /** A logical shorthand: its group, axis, and edge or `Width` or `Color`. */
  axis?: [group: string, axis: string, which: string | undefined];
  /** `padding-<side>` or `margin-<side>`. */
  edge?: [box: string, side: string];
  /** Stays CSS text, which the style compiler reads. */
  text: boolean;
  /** A grid's track list. */
  tracks: boolean;
  /** Read by a case of its own in `cssStyle`; `ignored` has no Tarve equivalent. */
  kind?: string;
  /** The side (`border-top-width`), corner (`border-top-left-radius`) or grid line (`grid-row-end`) it sets. */
  part?: string;
}
const traits = new Map<string, Trait>();
/** Properties read by a case of their own, and the part each sets. */
function kindOf(property: string): [kind: string, part?: string] | undefined {
  const corner = /^border(Top|Bottom)(Left|Right)Radius$/.exec(property);
  if (corner) return ["radius", corner[1]!.toLowerCase() + corner[2]];
  if (property === "borderRadius" || /^border(Start|End)(Start|End)Radius$/.test(property)) return ["radius"];
  const side = /^border(Top|Right|Bottom|Left)(Width|Style)$/.exec(property);
  if (side) return [side[2] === "Width" ? "sideWidth" : "sideStyle", side[1]!.toLowerCase()];
  const line = /^grid(Column|Row)(Start|End)$/.exec(property);
  if (line) return ["gridLine", line[1] + line[2]!];
  if (/^(translate|rotate|scale|transformOrigin)$/.test(property)) return ["transformPart"];
  if (/^transition(Property|Duration|Delay|TimingFunction)$/.test(property)) return ["transitionList", property.slice(10)];
  if (/^animation(Name|Duration|Delay|IterationCount|Direction|FillMode|TimingFunction)$/.test(property)) return ["animationList"];
  if (property === "animation") return ["animation"];
  if (/^(borderStyle|textDecorationLine|flexFlow|gridArea|backgroundSize|lineHeight|boxShadow|textShadow)$/.test(property)) return [property];
  // Painted as one image filling the box, with no marker, border image or other animation timeline.
  if (/^(backgroundPosition(X|Y)?|backgroundRepeat|backgroundAttachment|borderImage.*|listStyle.*|animation(PlayState|Composition|Timeline|Range.*)|transitionBehavior)$/.test(property)) return ["ignored"];
  return undefined;
}
/** Some declaration writes a logical key. */
let logicalNames = false;
function traitOf(name: string): Trait {
  let trait = traits.get(name);
  if (!trait) {
    const property = camelCase(name);
    const lineSide = /^border(Top|Right|Bottom|Left)$/.exec(property)?.[1]?.toLowerCase();
    // Logical shorthands (`margin-inline: 4px 8px`, `border-inline-start: 2px solid red`): their start
    // and end keys (the same value when one), which the reconciler maps to sides by `direction`.
    const axis = /^(margin|padding|inset|border)(Inline|Block)(Start|End|Width|Color)?$/.exec(property);
    const edge = /^(padding|margin)(Top|Right|Bottom|Left)$/.exec(property);
    trait = {
      property, check: checkOf(property), logical: LOGICAL_PROPERTY.test(property),
      line: property === "border" || property === "outline" || lineSide !== undefined, lineSide,
      colorSide: /^border(Top|Right|Bottom|Left)Color$/.exec(property)?.[1]?.toLowerCase(),
      place: /^place(Items|Content|Self)$/.exec(property)?.[1],
      axis: axis && (axis[1] === "border" || axis[3] === undefined) ? [axis[1]!, axis[2]!, axis[3]] : undefined,
      edge: edge ? [edge[1]!, edge[2]!.toLowerCase()] : undefined,
      text: /^(boxShadow|textShadow|maskImage|filter|backdropFilter)$/.test(property),
      tracks: /^grid(Template|Auto)(Columns|Rows)$/.test(property),
    };
    const kind = kindOf(property);
    if (kind) [trait.kind, trait.part] = kind;
    if (trait.logical) logicalNames = true;
    traits.set(name, trait);
  }
  return trait;
}

/** The values `property` takes, where Tarve would throw on another; undefined where it just ignores one. */
function checkOf(property: string): Check | undefined {
  if (property === "boxShadow" || property === "textShadow") return (value, context) => value === "inherit" || holds(property, value) || (SHADOW_UNIT.test(value) && holds(property, shadowLengths(value, context)));
  if (/^(filter|backdropFilter|maskImage|textAlign|userSelect)$/.test(property)) return value => value === "inherit" || holds(property, value);
  if (property === "textDecorationLine") return value => words(value).every(part => DECORATION_LINE.test(part));
  if (property === "textDecoration") {
    return (value, context) => value === "inherit" || words(value).every(part => DECORATION_LINE.test(part) || DECORATION_STYLE.test(part)
      || part === "auto" || part === "from-font" || length(part, property, context) !== undefined || isColor(part));
  }
  if (property === "background") {
    return value => value === "inherit" || RESET.test(value) || value.includes("url(") || (value.includes("gradient(") ? holdsGradient("background", value) : isColor(value));
  }
  if (property === "backgroundImage") return value => !value.includes("gradient(") || backgroundLayers(value).every(layer => !layer.includes("gradient(") || holdsGradient("background", layer));
  if (/^(border(Top|Right|Bottom|Left|(Inline|Block)(Start|End)?)?|outline)$/.test(property)) {
    return (value, context) => words(value).every(part => length(part, "borderWidth", context) !== undefined || /^(none|hidden|solid|dashed|dotted|double)$/.test(part) || UNDRAWN_LINE.test(part) || isColor(part));
  }
  if (/^border(Inline|Block)?Color$/.test(property)) return value => (property === "borderColor" && value === "inherit") || words(value).every(isColor);
  if (/^border.*Color$/.test(property)) return isColor;
  if (property === "scrollbarColor") return value => { const thumb = words(value)[0]; return thumb === undefined || thumb === "auto" || isColor(thumb); };
  // A range input's parts take a gradient too; its track paints as the slider's border.
  if (property === "thumbColor" || property === "trackColor") return value => PLAIN_COLOR.test(value) || holds(property === "trackColor" ? "borderColor" : property, value);
  // Native inherits `color: currentColor` itself.
  if (property === "color") return value => value === "inherit" || value.toLowerCase() === "currentcolor" || isColor(value);
  if (property.endsWith("Color")) return value => value === "inherit" || isColor(value);
  return undefined;
}

/** Values only the element settles: `cssStyle` checks them as it renders. */
const deferred = (value: string) => value.includes("var(") || value.includes("light-dark(");
// Inline styles and keyframes are checked once, as they are set; the frames between two keyframes mix values that hold.
setDeclarationCheck((name, value) => {
  // The scheme is inherited: elements then keep theirs, as with custom properties.
  if (value.includes("light-dark(")) customProperties = styleDependencies.descendants = true;
  else if (value.includes("var(")) customProperties = true;
  if (deferred(value)) return true;
  const { check } = traitOf(name);
  return !check || check(resolveMath(value, DEFAULT_CONTEXT).trim(), DEFAULT_CONTEXT);
});

/** Whether Tarve can hold a declaration's value; undefined where it would just ignore another. */
export function checkDeclaration(name: string, value: string): boolean | undefined {
  return traitOf(name).check?.(computedValue(value, DEFAULT_CONTEXT, undefined).trim(), DEFAULT_CONTEXT);
}

/** CSS property names as the Tarve style keys a transition animates. */
const TRANSITION_PROPERTIES: Record<string, string> = {
  "background-color": "background", background: "background", color: "foreground", "border-color": "borderColor",
  "border-radius": "radius", "box-shadow": "boxShadow", "text-shadow": "textShadow", "max-height": "maxHeight", "min-height": "minHeight",
  "max-width": "maxWidth", "min-width": "minWidth", fill: "foreground", stroke: "foreground",
  translate: "transform", rotate: "transform", scale: "transform",
};
// `layout`: how an element with the `layout` attribute moves to a new box.
const MOTION_PROPERTIES = new Set(["all", "width", "height", "top", "right", "bottom", "left", "opacity", "visibility", "radius", "background", "foreground", "borderColor", "boxShadow", "textShadow", "transform", "layout"]);
const TRANSITION_EASINGS: Record<string, string> = { ease: "ease", linear: "linear", "ease-in": "easeIn", "ease-out": "easeOut", "ease-in-out": "easeInOut", "step-start": "steps(1, jump-start)", "step-end": "steps(1, jump-end)" };

function seconds(text: string): number | undefined {
  const match = /^(-?\d*\.?\d+)(ms|s)$/.exec(text);
  return match ? Number(match[1]) * (match[2] === "s" ? 1000 : 1) : undefined;
}

/** A transition's longhands (`transition-property`, `-duration`, `-delay`, `-timing-function`) as the lists they hold. */
type TransitionLists = Record<"Property" | "Duration" | "Delay" | "TimingFunction", string[]>;
const INITIAL_TRANSITION: TransitionLists = { Property: ["all"], Duration: ["0s"], Delay: ["0s"], TimingFunction: ["ease"] };
/** The lists each `transition` value was made of, so a later longhand changes one of them. */
const transitionLists = new WeakMap<object, TransitionLists>();
/**
 * In a style, the lists of longhands that make no transition yet (`transition-property` before a later
 * rule's duration): a key, as rules fold by copying a style's own keys, that no style compiler reads.
 */
const PENDING_TRANSITION = Symbol("transition lists");
type PendingTransition = { [PENDING_TRANSITION]?: TransitionLists };
const EASING_FUNCTION = /^(cubic-bezier|steps|linear)\(.*\)$/;

/** The `transition` shorthand (`opacity 0.2s ease, transform 300ms`) as its longhands' lists. */
function transitionShorthand(value: string): TransitionLists {
  const lists: TransitionLists = { Property: [], Duration: [], Delay: [], TimingFunction: [] };
  for (const layer of backgroundLayers(value)) {
    let property = "all", easing = "ease";
    const times: string[] = [];
    for (const part of words(layer)) {
      if (seconds(part) !== undefined) times.push(part);
      else if (TRANSITION_EASINGS[part] || EASING_FUNCTION.test(part)) easing = part;
      else if (part !== "normal" && part !== "allow-discrete") property = part;
    }
    lists.Property.push(property);
    lists.Duration.push(times[0] ?? "0s");
    lists.Delay.push(times[1] ?? "0s");
    lists.TimingFunction.push(easing);
  }
  return lists;
}

/** Tarve's per-property transitions of the longhands' lists, each shorter list repeating as CSS cycles it. */
function transitionOf(lists: TransitionLists): Record<string, { duration: number; delay?: number; easing?: string }> | undefined {
  const out: Record<string, { duration: number; delay?: number; easing?: string }> = {};
  lists.Property.forEach((property, index) => {
    const at = (list: string[]) => list[index % list.length]!;
    const duration = seconds(at(lists.Duration)) ?? 0, delay = seconds(at(lists.Delay)) ?? 0, timing = at(lists.TimingFunction);
    // No duration after a delay still waits the delay out (`visibility 0s 0.3s`).
    if (property === "none" || duration < 0 || (duration === 0 && delay <= 0)) return;
    const key = property === "all" ? "all" : TRANSITION_PROPERTIES[property] ?? camelCase(property);
    // Properties Tarve does not animate (`filter`) just change.
    if (!MOTION_PROPERTIES.has(key)) return;
    // Native times a transition by a curve or steps: `linear()` runs as its default, `ease`.
    const easing = timing === "ease" || timing.startsWith("linear(") ? undefined : TRANSITION_EASINGS[timing] ?? timing;
    out[key] = { duration, ...(delay ? { delay } : {}), ...(easing ? { easing } : {}) };
  });
  return Object.keys(out).length ? out : undefined;
}

/** CSS `transition` (`opacity 0.2s ease, transform 300ms`) as Tarve's per-property transitions. */
export function cssTransition(value: string): Record<string, { duration: number; delay?: number; easing?: string }> | undefined {
  return transitionOf(transitionShorthand(value));
}

/** The layers of a `background` or `background-image` list, keeping functions whole. */
export function backgroundLayers(value: string): string[] {
  const out: string[] = [];
  let depth = 0, start = 0;
  for (let at = 0; at < value.length; at++) {
    const char = value[at];
    if (char === "(") depth++;
    else if (char === ")") depth--;
    else if (char === "," && depth === 0) { out.push(value.slice(start, at).trim()); start = at + 1; }
  }
  out.push(value.slice(start).trim());
  return out;
}

/** A value's space-separated parts, keeping functions whole (`1px solid rgba(0, 0, 0, 0.1)`). */
function words(value: string): string[] {
  const out: string[] = [];
  let depth = 0, current = "";
  for (const char of value.trim()) {
    if (char === "(") depth++;
    else if (char === ")") depth--;
    if (/\s/.test(char) && depth === 0) { if (current) out.push(current); current = ""; continue; }
    current += char;
  }
  if (current) out.push(current);
  return out;
}

/** One side's border colour; the other sides keep the colour the box had. */
function sideColor(style: Record<string, unknown>, side: string, value: string): void {
  const previous = style.borderColor;
  style.borderColors = { ...(style.borderColors as Record<string, string> | undefined ?? (typeof previous === "string" ? { top: previous, right: previous, bottom: previous, left: previous } : {})), [side]: value };
  if (style.borderColor === undefined) style.borderColor = value;
}

const SIDES_ORDER = ["top", "right", "bottom", "left"] as const;
const OFFSETS = [...SIDES_ORDER, "insetInlineStart", "insetInlineEnd", "insetBlockStart", "insetBlockEnd"];
/** Margins that hold what offsets of a percentage and a length add to them, by side, with the margin without it: a later rule setting either starts from that. */
const offsetMargins = new WeakMap<object, { by: Record<string, number>; own: unknown }>();
/** Adds `by` to the margin of `style`; a side that is a percentage or `auto` stays. */
function addToMargin(style: Record<string, unknown>, by: Record<string, number>): void {
  const own = style.margin, sides = { ...sidesOf(own, SIDES_ORDER) };
  for (const side in by) if (sides[side] === undefined || typeof sides[side] === "number") sides[side] = (sides[side] as number ?? 0) + by[side]!;
  style.margin = sides;
  offsetMargins.set(sides, { by, own });
}
/** A `position: static` style once its cascade ends: offsets do not move it, and Tarve's relative box without them stays where it is. */
function inFlow(style: Record<string, unknown>): Record<string, unknown> {
  const { position: _position, margin, ...rest } = style;
  for (const key of OFFSETS) delete rest[key];
  const own = margin !== null && typeof margin === "object" && offsetMargins.has(margin) ? offsetMargins.get(margin)!.own : margin;
  if (own !== undefined) rest.margin = own;
  return rest;
}
/** What a shorthand kept in one key resets. */
const LONGHANDS: Record<string, readonly string[]> = { gap: ["rowGap", "columnGap"], flex: ["grow", "shrink", "basis"], overflow: ["overflowX", "overflowY"] };
function dropLonghands(style: Record<string, unknown>, property: string): void {
  for (const key of LONGHANDS[property]!) if (style[key] !== undefined) delete style[key];
}
const ANIMATION_LONGHANDS = ["animationName", "animationDuration", "animationDelay", "animationIterationCount", "animationDirection", "animationFillMode", "animationTimingFunction"];
/** A per-side (or per-corner) value as an object of its `keys`: `margin: 10px` is 10 on each side. */
const sidesOf = (current: unknown, keys: readonly string[]): Record<string, unknown> =>
  typeof current === "object" && current ? current as Record<string, unknown> : current === undefined ? {} : Object.fromEntries(keys.map(key => [key, current]));
const BORDER_STYLE = /^(none|hidden|dotted|dashed|solid|double|groove|ridge|inset|outset)$/;
const FLEX_DIRECTION = /^(row|column)(-reverse)?$/;
const FLEX_WRAP = /^(nowrap|wrap|wrap-reverse)$/;
/** A grid line Tarve places by: a number, a span or `auto` (named lines and areas have no tracks to name). */
const GRID_LINE = /^(auto|-?\d+|span \d+)$/;
const gridPlacement = (start: string, end: string) => end === "auto" ? start : `${start} / ${end}`;

const radiusLength = (part: string, context: CssContext) => length(part, "radius", context) ?? (PERCENTAGE.test(part) ? part : undefined);
/**
 * Tarve rounds a corner as a circle: an elliptical one (`10px / 20px`) takes the smaller radius,
 * the circle inside its curve, so the corner cuts no more of the box than CSS does. Radii in two
 * units (px and %) keep the horizontal one.
 */
function circular(across: unknown, down: unknown): unknown {
  if (typeof across === "number" && typeof down === "number") return Math.min(across, down);
  return typeof across === "string" && typeof down === "string" ? (parseFloat(across) <= parseFloat(down) ? across : down) : across;
}
/** `border-radius: 4px 8px / 2px` as each corner's radius (one for every corner when it is one). */
function cornerRadii(value: string, context: CssContext): unknown[] | undefined {
  const [across = "", down, extra] = value.split("/");
  const corners = (text: string) => {
    const parts = words(text).map(part => radiusLength(part, context));
    if (!parts.length || parts.length > 4 || parts.includes(undefined)) return undefined;
    const [a, b = a, c = a, d = b] = parts;
    return [a, b, c, d];
  };
  const horizontal = corners(across), vertical = down === undefined ? horizontal : corners(down);
  if (!horizontal || !vertical || extra !== undefined) return undefined;
  const radii = horizontal.map((radius, index) => circular(radius, vertical[index]));
  return radii.every(radius => radius === radii[0]) ? [radii[0]] : radii;
}

/** `style.transition` from the longhands' lists, which a later declaration (or rule) changes one of. */
function setTransition(style: Record<string, unknown>, lists: TransitionLists): void {
  const transition = transitionOf(lists);
  if (transition) {
    transitionLists.set(transition, lists);
    if (PENDING_TRANSITION in style) delete (style as PendingTransition)[PENDING_TRANSITION];
  } else (style as PendingTransition)[PENDING_TRANSITION] = lists;
  if (transition || style.transition !== undefined) style.transition = transition;
}

/**
 * `width: min(92%, 34rem)` as a percentage with a cap (`max-width`), `max()` as one with a floor and
 * `clamp(10rem, 50%, 40rem)` with both, beside a cap or floor in px the element already has.
 */
function limitedSize(style: Record<string, unknown>, property: string, value: string, context: CssContext): boolean {
  const call = /^(min|max|clamp)\((.*)\)$/s.exec(value);
  if (!call) return false;
  const args = backgroundLayers(call[2]!).map(arg => parseMath(arg, 0, context, true)?.[0]);
  const box = args.filter(arg => arg && (arg.unit === "%" || arg.percent));
  const limits = args.filter(arg => arg && arg.unit === "px" && !arg.percent).map(arg => arg!.value);
  if (box.length !== 1 || !limits.length || box.length + limits.length !== args.length || (call[1] === "clamp" && (args.length !== 3 || args[1] !== box[0]))) return false;
  const suffix = property === "width" ? "Width" : "Height", floor = `min${suffix}`, cap = `max${suffix}`;
  const own = (key: string) => typeof style[key] === "number" ? [style[key]] : [];
  if (call[1] === "min") style[cap] = Math.min(...limits, ...own(cap));
  else {
    style[floor] = Math.max(call[1] === "max" ? Math.max(...limits) : limits[0]!, ...own(floor));
    if (call[1] === "clamp") style[cap] = Math.min(limits[1]!, ...own(cap));
  }
  // A percentage less a length has no native form: the box fills its container, up to the cap.
  style[property] = box[0]!.percent ? undefined : mathText(box[0]!);
  return true;
}

/** `font-size` keywords in px, and the steps of `smaller` and `larger`. */
const FONT_SIZES: Record<string, number> = { "xx-small": 9, "x-small": 10, small: 13, medium: 16, large: 18, "x-large": 24, "xx-large": 32, "xxx-large": 48, initial: 16 };
/** A `font-size` in px; `context` is the parent's, which `em`, `%`, `smaller` and `larger` are of. */
function fontSize(value: string, context: CssContext): number | undefined {
  if (FONT_UNIT.test(value) || FONT_RELATIVE.test(value)) {
    const inherited = context.inheritedFontSize ?? context.fontSize;
    const percent = /^(\d*\.?\d+)%$/.exec(value);
    if (percent) return Number(percent[1]) * inherited / 100;
    const mixed = MIXED_LENGTH.test(value) ? lengthPercentage(value, context) : undefined;
    if (mixed) return Math.max(0, mixed[0] + mixed[1] * inherited / 100);
    if (value === "smaller") return inherited / 1.2;
    if (value === "larger") return inherited * 1.2;
    context = { ...context, fontSize: inherited };
  }
  return FONT_SIZES[value] ?? length(value, "fontSize", context);
}

/**
 * CSS declarations as a Tarve style object, over `base` (what the rules before set). Custom
 * properties (`--x`) are skipped; `var()` reads `variables`.
 */
export function cssStyle(declarations: Map<string, string> | Iterable<[string, string]> | string, context: CssContext = DEFAULT_CONTEXT, variables?: ReadonlyMap<string, string>, base?: Record<string, unknown>): Record<string, unknown> {
  const entries = [...(typeof declarations === "string" ? declarationList(declarations) : declarations)];
  // `em` lengths are of the element's own font size when the rule sets one.
  const parent = context;
  const ownSize = entries.findLast(([name]) => name === "font-size");
  if (parent.ownFontSize !== undefined) context = { ...context, fontSize: parent.ownFontSize };
  else if (ownSize) {
    const size = fontSize(computedValue(ownSize[1], parent, variables).trim(), parent);
    if (size !== undefined) context = { ...context, fontSize: size };
  }
  const style: Record<string, unknown> = { ...base };
  let ownFont = ownSize ? style.fontSize : undefined;
  // Declarations apply in order: a physical side after a logical one wins where they meet.
  let cascade: LogicalCascade | undefined;
  let logicalWritten = base !== undefined && logicalNames && entries.some(([name]) => groupsOf(name) & SIDES);
  let transitions: TransitionLists | undefined;
  const moved = style.margin !== null && typeof style.margin === "object" ? offsetMargins.get(style.margin) : undefined;
  let offsets = moved && { ...moved.by };
  if (moved) style.margin = moved.own;
  for (const [name, rawValue] of entries) {
    if (name.startsWith("--")) continue;
    const raw = computedValue(rawValue, context, variables).trim();
    if (!raw) continue;
    const trait = traitOf(name);
    let { property } = trait;
    // A value Tarve cannot take leaves what an earlier declaration set, as an invalid one does in CSS.
    if (trait.check && (!context.checked || deferred(rawValue)) && !trait.check(raw, context)) continue;
    if (logicalWritten) { (cascade ??= new LogicalCascade()).take(style); logicalWritten = false; }
    if (cascade?.size) cascade.override(cssStyle([[name, rawValue]], context, variables));
    if (trait.logical) logicalWritten = true;
    // `em` lengths are of the element's own font size once the rule sets it.
    if (typeof style.fontSize === "number" && style.fontSize !== ownFont && parent.ownFontSize === undefined && FONT_UNIT.test(raw)) context = { ...context, fontSize: ownFont = style.fontSize };
    if (property === "fontSize") {
      const size = fontSize(raw, parent);
      if (size !== undefined) { style.fontSize = size; continue; }
    }
    if (trait.kind) switch (trait.kind) {
      case "ignored": continue;
      case "boxShadow": case "textShadow": style[property] = shadowLengths(raw, context); continue;
      case "radius": {
        if (raw === "inherit") { style[ALIASES[property] ?? property] = raw; continue; }
        if (property === "borderRadius") {
          const corners = cornerRadii(raw, context);
          if (corners) style.radius = corners.length === 1 ? corners[0] : Object.fromEntries(CORNERS.map((corner, index) => [corner, corners[index]]));
          continue;
        }
        const [across, down = across, extra] = words(raw).map(part => radiusLength(part, context));
        if (across === undefined || down === undefined || extra !== undefined) continue;
        if (trait.part) style.radius = { ...sidesOf(style.radius, CORNERS), [trait.part]: circular(across, down) };
        else style[property] = circular(across, down);
        continue;
      }
      case "sideWidth": {
        const width = length(raw, "borderWidth", context);
        if (width !== undefined) style.borderWidth = { ...sidesOf(style.borderWidth, SIDES_ORDER), [trait.part!]: width };
        continue;
      }
      case "sideStyle": case "borderStyle": {
        const parts = words(raw);
        if (!parts.length || parts.length > (trait.part ? 1 : 4) || !parts.every(part => BORDER_STYLE.test(part))) continue;
        if (!trait.part && parts.length === 1) { style.borderStyle = raw; continue; }
        const [top, right = top, bottom = top, left = right] = parts;
        const each: Record<string, string> = trait.part ? { [trait.part]: top! } : { top: top!, right: right!, bottom: bottom!, left: left! };
        // Tarve draws one style around the box; a side with none has no width, as in CSS.
        const drawn = Object.values(each).find(part => part !== "none" && part !== "hidden");
        if (drawn) style.borderStyle = drawn;
        else if (!trait.part) style.borderStyle = "none";
        const hidden = Object.keys(each).filter(side => each[side] === "none" || each[side] === "hidden");
        if (hidden.length) style.borderWidth = { ...sidesOf(style.borderWidth, SIDES_ORDER), ...Object.fromEntries(hidden.map(side => [side, 0])) };
        continue;
      }
      case "transformPart": {
        const valid = property === "translate" ? translateOf(raw, context) : property === "rotate" ? rotateOf(raw) : property === "scale" ? scaleOf(raw) : originOf(raw, context);
        if (valid === undefined) continue;
        const previous = style.transform ?? style.transformMatrix;
        const parts = typeof previous === "object" && previous ? transformParts.get(previous) ?? (Array.isArray(previous) ? {} : { transform: previous as Record<string, number> }) : {};
        composeTransform(style, { ...parts, [property === "transformOrigin" ? "origin" : property]: raw }, context);
        continue;
      }
      case "transitionList":
        setTransition(style, transitions = { ...(transitions ?? transitionLists.get(style.transition as object) ?? (style as PendingTransition)[PENDING_TRANSITION] ?? INITIAL_TRANSITION), [trait.part!]: backgroundLayers(raw) });
        continue;
      // Only an element's first animation runs: each longhand's first value is its.
      case "animationList": style[property] = backgroundLayers(raw)[0]; continue;
      // The shorthand sets every longhand.
      case "animation":
        for (const key of ANIMATION_LONGHANDS) if (style[key] !== undefined) style[key] = undefined;
        style.animation = raw;
        continue;
      case "textDecorationLine": {
        const lines = words(raw).filter(part => part !== "none");
        if (lines.length > 1) decoration.lines = true;
        style.textDecoration = lines.join(" ") || "none";
        continue;
      }
      case "flexFlow": {
        const parts = words(raw);
        const direction = parts.find(part => FLEX_DIRECTION.test(part)), wrap = parts.find(part => FLEX_WRAP.test(part));
        if (parts.length !== (direction ? 1 : 0) + (wrap ? 1 : 0)) continue;
        // The shorthand resets what it leaves out, which a box that never set it already has.
        if (direction || style.direction !== undefined) style.direction = direction ?? "row";
        if (wrap || style.wrap !== undefined) style.wrap = wrap === "wrap-reverse" ? "reverse" : wrap === "wrap";
        continue;
      }
      case "gridLine": {
        if (!GRID_LINE.test(raw)) continue;
        const key = trait.part!.startsWith("Column") ? "gridColumn" : "gridRow";
        const [start = "auto", end = "auto"] = style[key] === undefined ? [] : String(style[key]).split("/").map(line => line.trim());
        style[key] = gridPlacement(...(trait.part!.endsWith("Start") ? [raw, end] as const : [start, raw] as const));
        continue;
      }
      case "gridArea": {
        const lines = raw.split("/").map(line => line.trim());
        if (lines.length > 4 || !lines.every(line => GRID_LINE.test(line))) continue;
        const [rowStart, columnStart = "auto", rowEnd = "auto", columnEnd = "auto"] = lines;
        style.gridRow = gridPlacement(rowStart!, rowEnd);
        style.gridColumn = gridPlacement(columnStart, columnEnd);
        continue;
      }
      case "backgroundSize": if (!leavesMath(raw)) style.backgroundSize = raw; continue;
      case "lineHeight": {
        const value = cssValue(property, raw, context);
        if (value === undefined) continue;
        style.lineHeight = value;
        const px = typeof value === "number" ? value * context.fontSize : typeof value === "string" && value.endsWith("px") ? parseFloat(value) : undefined;
        if (px !== undefined) context = { ...context, lineHeight: px };
        continue;
      }
    }
    if (trait.line) {
      const side = trait.lineSide;
      const target = property === "outline" ? "outline" : "border";
      for (const part of words(raw)) {
        const width = length(part, "borderWidth", context);
        if (width !== undefined) {
          if (side) {
            const current = style.borderWidth;
            style.borderWidth = { ...(typeof current === "object" ? current : current === undefined ? {} : { top: current, right: current, bottom: current, left: current }), [side]: width };
          } else style[`${target}Width`] = width;
        } else if (part === "none" || part === "hidden") {
          if (side) style.borderWidth = { ...sidesOf(style.borderWidth, SIDES_ORDER), [side]: 0 };
          else style[`${target}Width`] = 0;
        } else if (/^(solid|dashed|dotted|double)$/.test(part)) style[`${target}Style`] = part;
        else if (UNDRAWN_LINE.test(part)) continue;
        else if (side) sideColor(style, side, part);
        else {
          style[`${target}Color`] = part;
          if (target === "border") delete style.borderColors;
        }
      }
      continue;
    }
    // `border-top-color` and a 2–4 value `border-color`: colours per side (`borderColors`).
    if (trait.colorSide) { sideColor(style, trait.colorSide, raw); continue; }
    if (property === "borderColor") {
      const parts = words(raw);
      if (parts.length > 1) {
        const [top, right = top, bottom = top, left = right] = parts;
        delete style.borderColors;
        style.borderColor = top;
        for (const [side, part] of Object.entries({ top, right, bottom, left })) sideColor(style, side, part!);
      } else { style.borderColor = raw.trim(); delete style.borderColors; }
      continue;
    }
    if (property === "background" && RESET.test(raw.trim())) {
      // The colour alone, so a later `background-color` still applies.
      style.background = style.backgroundImage = undefined;
      style.backgroundColor = "transparent";
      continue;
    }
    if (property === "background" && !raw.includes("url(")) {
      style.background = raw;
      if (style.backgroundImage !== undefined) style.backgroundImage = undefined;
      if (style.backgroundColor !== undefined) style.backgroundColor = undefined;
      continue;
    }
    // Over an earlier `background: red`; one with a gradient keeps its image.
    if (property === "backgroundColor" && typeof style.background === "string" && !style.background.includes("gradient(")) style.background = undefined;
    // `text-decoration: underline dotted red 2px`: the shorthand sets every part.
    if (property === "textDecoration" && raw !== "inherit") {
      const lines: string[] = [];
      style.textDecorationStyle = style.textDecorationColor = style.textDecorationThickness = undefined;
      for (const part of words(raw)) {
        const thickness = length(part, property, context);
        if (DECORATION_LINE.test(part)) lines.push(part);
        else if (DECORATION_STYLE.test(part)) style.textDecorationStyle = part;
        else if (thickness !== undefined) style.textDecorationThickness = thickness;
        else if (part !== "auto" && part !== "from-font") style.textDecorationColor = part;
      }
      if (lines.length > 1) decoration.lines = true;
      style.textDecoration = lines.join(" ") || "none";
      continue;
    }
    // `background: url(…) center / cover no-repeat, #000`: the image, its size and the colour.
    if (property === "background" && /url\(/.test(raw)) {
      if (style.background !== undefined) style.background = undefined;
      if (style.backgroundColor !== undefined) style.backgroundColor = undefined;
      const layers = backgroundLayers(raw);
      style.backgroundImage = layers.map(layer => words(layer).find(part => /^(url|[\w-]*gradient)\(/.test(part)))
        .filter(layer => layer && (layer.startsWith("url(") || holdsGradient("background", layer))).join(", ");
      const size = /\/\s*(cover|contain|[\d.]+%?(?:\s+[\d.]+%?)?)/.exec(raw)?.[1];
      if (size) style.backgroundSize = size;
      const colour = words(layers.at(-1)!).find(isColor);
      if (colour) style.backgroundColor = colour;
      continue;
    }
    // `place-items: center` (and -content, -self): the align-* value, then the justify-* one (the same when one).
    const { place } = trait;
    if (place) {
      const parts = words(raw);
      const align = parts[0] === "first" || parts[0] === "last" || parts[0] === "safe" || parts[0] === "unsafe" ? parts.slice(0, 2).join(" ") : parts[0];
      const rest = parts.slice(align?.includes(" ") ? 2 : 1).join(" ");
      if (align) {
        style[`align${place}`] = align;
        style[`justify${place}`] = rest || align;
      }
      continue;
    }
    // `inset: 0` (1–4 values, as margin) is top/right/bottom/left.
    if (property === "inset") {
      const parts = words(raw);
      const [top, right = top, bottom = top, left = right] = parts;
      for (const [side, part] of Object.entries({ top, right, bottom, left })) {
        if (part === undefined || part === "auto") continue;
        const mixed = part.includes("%") ? MIXED_LENGTH.exec(part) : null;
        const value = mixed ? `${mixed[1]}%` : cssValue(side, part, context);
        if (value === undefined) continue;
        style[side] = value;
        if (mixed) (offsets ??= {})[side] = Number(mixed[2]! + mixed[3]);
        else if (offsets) delete offsets[side];
      }
      continue;
    }
    if (property === "transition") { setTransition(style, transitions = transitionShorthand(raw)); continue; }
    // `top: calc(100% + 0.5rem)` (a dropdown under its trigger): the percentage places the box and
    // the length moves it by its margin on that side, which offsets an absolute box the same way.
    const offset = raw.includes("%") && (SIDES_ORDER as readonly string[]).includes(property) ? MIXED_LENGTH.exec(raw) : null;
    if (offset) {
      style[property] = `${offset[1]}%`;
      (offsets ??= {})[property] = Number(offset[2]! + offset[3]);
      continue;
    }
    if ((property === "width" || property === "height") && MATH_START.test(raw) && limitedSize(style, property, raw, context)) continue;
    // `fixed` is absolute to its positioned ancestor (the viewport while the page is not scrolled).
    if (property === "position") {
      const position = raw.trim();
      style.position = position === "fixed" ? "absolute" : position;
      continue;
    }
    // `scrollbar-color: <thumb> <track>`: Tarve paints the thumb over a clear track.
    if (property === "scrollbarColor") { const thumb = words(raw)[0]; if (thumb && thumb !== "auto") style.scrollbarColor = thumb; continue; }
    if (property === "transform") {
      // Over `translate`, `rotate`, `scale` or `transform-origin`, it composes with them.
      const previous = style.transform ?? style.transformMatrix;
      const parts = typeof previous === "object" && previous ? transformParts.get(previous) : undefined;
      if (parts) {
        if (transformObject(raw, context) ?? transformSteps(raw, context)) composeTransform(style, { ...parts, transform: raw }, context);
        continue;
      }
      const object = transformObject(raw, context);
      if (object) {
        style.transform = object;
        if (style.transformMatrix !== undefined) style.transformMatrix = undefined;
        continue;
      }
      const steps = transformSteps(raw, context);
      if (!steps?.every(Number.isFinite)) continue;
      const matrix = style.transformMatrix = about(steps, (context.box?.width ?? 0) / 2, (context.box?.height ?? 0) / 2);
      transformParts.set(matrix, { transform: raw });
      if (style.transform !== undefined) style.transform = undefined;
      continue;
    }
    if (property === "font") {
      // font: [style] [weight] size[/line-height] family
      const match = /^(?:(italic|oblique|normal)\s+)?(?:(bold|bolder|lighter|normal|\d{3})\s+)?(\S+?)(?:\/(\S+))?\s+(.+)$/.exec(raw.trim());
      if (match) {
        // The shorthand resets what it leaves out.
        style.fontStyle = match[1] ?? "normal";
        style.fontWeight = match[2] === "bold" ? 700 : !match[2] || match[2] === "normal" ? 400 : Number(match[2]) || match[2];
        if (style.lineHeight !== undefined) style.lineHeight = undefined;
        const size = length(match[3]!, "fontSize", context);
        if (size !== undefined) style.fontSize = size;
        const lineHeight = match[4] && cssValue("lineHeight", match[4], { ...context, fontSize: size ?? context.fontSize });
        if (lineHeight !== undefined) style.lineHeight = lineHeight;
        style.fontFamily = match[5]!.trim();
      }
      continue;
    }
    if (trait.axis) {
      const [group, axis, which] = trait.axis;
      const edges = which === "Start" || which === "End" ? [which] : ["Start", "End"];
      const parts = words(raw);
      if (group !== "border" || which === "Width" || which === "Color") {
        const suffix = group === "border" ? which! : "";
        if (suffix === "Width" && leavesMath(raw)) continue;
        for (const [index, edge] of edges.entries()) {
          const part = parts[Math.min(index, parts.length - 1)];
          if (part === undefined || (group === "inset" && part === "auto")) continue;
          const key = `${group}${axis}${edge}${suffix}`;
          const value = suffix === "Color" ? part : cssValue(suffix === "Width" ? "borderWidth" : key, part, context);
          if (value !== undefined) style[key] = value;
        }
        continue;
      }
      for (const part of parts) {
        const width = length(part, "borderWidth", context);
        if (/^(solid|dashed|dotted|double)$/.test(part)) { style.borderStyle = part; continue; }
        if (UNDRAWN_LINE.test(part)) continue;
        for (const edge of edges) {
          if (width !== undefined || part === "none" || part === "hidden") style[`border${axis}${edge}Width`] = width ?? 0;
          else style[`border${axis}${edge}Color`] = part;
        }
      }
      continue;
    }
    if (trait.edge) {
      const [key, side] = trait.edge;
      const value = cssValue(property, raw, context);
      if (value === undefined) continue;
      const current = style[key];
      const sides = typeof current === "object" && current ? { ...current } : current === undefined ? {} : { top: current, right: current, bottom: current, left: current };
      style[key] = { ...sides, [side]: value };
      continue;
    }
    // A shadow of lengths alone (`0 0 0 2px`, in the default colour) is still a shadow, not a list of numbers.
    if (trait.text) { style[property] = raw.trim(); continue; }
    if (property === "flexDirection") { style.direction = raw.trim(); continue; }
    // The legacy line-clamp box: `display: -webkit-box; -webkit-line-clamp: 2` clamps lines.
    if (property === "WebkitLineClamp" || property === "lineClamp") { const lines = Number(raw); if (Number.isFinite(lines) && lines > 0) style.lineClamp = lines; continue; }
    if (property === "WebkitBoxOrient") continue;
    if (property === "display" && /^-webkit-(inline-)?box$/.test(raw.trim())) continue;
    // CSS `direction` is the text direction, not Tarve's flex `direction`.
    if (property === "direction") {
      const direction = raw.trim().toLowerCase();
      // Inherited: `inherit`, `unset` and `revert` leave the parent's; an invalid value is ignored, as in CSS.
      if (direction === "ltr" || direction === "rtl" || direction === "initial") style.textDirection = direction === "initial" ? "ltr" : direction;
      else if (direction === "inherit" || direction === "unset" || direction === "revert") style.textDirection = undefined;
      continue;
    }
    if (property === "writingMode" || property === "WebkitAppearance") { style[property === "WebkitAppearance" ? "appearance" : property] = raw.trim(); continue; }
    // Track lists stay CSS text (`100px 100px`, `repeat(4, 1fr)`): a lone length is a track, not a count.
    if (trait.tracks) {
      const tracks = gridTracks(raw, context);
      if (tracks !== undefined) style[ALIASES[property]!] = tracks;
      continue;
    }
    // `aspect-ratio: 2 / 3` (or `16/9`, `1.5`); `auto` leaves the box to its content.
    if (property === "aspectRatio") {
      const ratio = /^(\d*\.?\d+)\s*(?:\/\s*(\d*\.?\d+))?$/.exec(raw.trim());
      if (ratio && Number(ratio[2] ?? 1) > 0) style.aspectRatio = Number(ratio[1]) / Number(ratio[2] ?? 1);
      continue;
    }
    if (property === "flexWrap") { const wrap = raw.trim(); style.wrap = wrap === "wrap-reverse" ? "reverse" : wrap !== "nowrap"; continue; }
    // `grid-auto-flow: dense column` is `column dense`; `dense` alone keeps rows.
    if (property === "gridAutoFlow") {
      const parts = words(raw);
      const axis = parts.find(part => part === "row" || part === "column");
      style.autoFlow = parts.includes("dense") ? (axis ? `${axis} dense` : "dense") : axis;
      continue;
    }
    if (property === "flex") {
      if (leavesMath(raw)) continue;
      dropLonghands(style, property);
      // Forms other than a number (`0 0 200px`, `1 1 auto`, `none`) pass as CSS text.
      style.flex = /^\d*\.?\d+$/.test(raw) ? Number(raw) : raw;
      continue;
    }
    // Inline-level boxes (`inline-block`, `inline-flex`) are as wide as their content: `inline` marks
    // them for the renderer, which knows whether their parent lays them out as a line or as flex items.
    if (property === "display" && /^inline-(flex|grid)$/.test(raw.trim())) { style.display = raw.trim().slice(7); style.inline = true; continue; }
    if (property === "display" && raw.trim() === "inline") { style.display = undefined; style.inline = true; continue; }
    // `inline-block` is a box of its own on the line: `inline: "block"` keeps it out of text runs.
    if (property === "display" && raw.trim() === "inline-block") { style.display = undefined; style.inline = "block"; continue; }
    if (property === "display") style.inline = undefined;
    property = ALIASES[property] ?? property;
    const value = cssValue(property, raw, context);
    if (value === undefined) continue;
    if (property in LONGHANDS) dropLonghands(style, property);
    style[property] = BOXES.has(property) ? box(value) : value;
    if (offsets) delete offsets[property];
  }
  if (offsets) for (const _ in offsets) { addToMargin(style, offsets); break; }
  if (logicalWritten) (cascade ??= new LogicalCascade()).take(style);
  cascade?.place(style);
  return style;
}

let followingAppearance = false;

/** The system's look is read from now on: its changes restyle the app. */
function followAppearance(): void {
  if (followingAppearance) return;
  followingAppearance = true;
  onSystemAppearanceChange(() => restyleAll(documentInstance));
}

function systemScheme(): "light" | "dark" {
  followAppearance();
  return systemAppearance().colorScheme;
}

function mediaMatches(entry: Entry): boolean {
  return !entry.media || entry.media.every(media => {
    if (media.look) followAppearance();
    return mediaHolds(media);
  });
}

/** Declarations whose style is worked out once, when an element first matches them. */
interface FixedStyle { declarations: [string, string][]; style?: Record<string, unknown> }

interface Entry {
  selector: Selector;
  state?: string;
  /** States the subject must not be in (`a:not(:hover)`). */
  unless?: string[];
  order: number;
  specificity: number;
  declarations: [string, string][];
  /** Set when no value depends on the element (`var()`, viewport units, `em`). */
  fixed?: FixedStyle;
  variables?: [string, string][];
  media?: Media[];
  important?: true;
  /** The place of its cascade layer; undefined outside any, which wins. */
  layer?: number[];
  /** The property groups its declarations write, and those they build on (`em` on the font size). */
  groups: number;
  reads: number;
  /** Matches by the element's own tag and classes alone: cacheable per tag + class list. */
  simple: boolean;
}

const byClass = new Map<string, Entry[]>();
const byTag = new Map<string, Entry[]>();
const byId = new Map<string, Entry[]>();
const universal: Entry[] = [];
/** `@keyframes` by name (Svelte scopes the names per component). */
const keyframeSets = new Map<string, { offset: number; declarations: [string, string][] }[]>();
/** `::before` / `::after` rules: they style generated content, not the element. */
const pseudoEntries: Entry[] = [];
/** Ancestors an `X:hover Y` rule watches: elements matching one are a native hover `group`. */
const groupAnchors: Selector[] = [];
/** Class names some component's CSS selects: they style through those rules, not as Tailwind utilities. */
const ruleClasses = new Set<string>();
let tailwindSheets = false;
let counter = 0;
let complex = 0;
let customProperties = false;
const simpleCache = new Map<string, Entry[]>();
/** Width/height thresholds of registered `@media` rules: crossing one restyles the app. */
const mediaThresholds = new Set<number>();
let viewportUnits = false;
/** Window proportions where a `@media` answer changes. */
const mediaRatios = new Set<number>();
/** Some rule has a layer or is `!important`: specificity no longer orders them alone. */
let ranked = false;
let sheets = 0;
interface Layer { index: number; inner: Map<string, Layer> }
const layers = new Map<string, Layer>();
/** Values of custom properties no element sets (`@property`). */
const initialVariables = new Map<string, string>();
/** Those of `inherits: false`: children start from the initial value. */
const ownVariables = new Map<string, string>();
/** A value being computed read a custom property or the colour scheme. */
let variablesRead = false;

/** The place of a cascade layer, one index per level; new ones come after those already named. */
function layerPlace(name: string): number[] {
  const out: number[] = [];
  let level = layers;
  for (const part of name.split(".")) {
    let layer = level.get(part);
    if (!layer) level.set(part, layer = { index: level.size, inner: new Map() });
    out.push(layer.index);
    level = layer.inner;
  }
  return out;
}

/** Properties that write one style key together or replace each other: a later rule's build on an earlier rule's. */
const GROUPS = [/^(margin|top$|right$|bottom$|left$|inset)/, /^padding/, /^border(?!.*radius$)/, /radius$/, /^background/, /^text-decoration/, /^transition/, /^animation/, /^(transform|translate|rotate|scale)/, /^font(-size)?$/,
  /^(font$|font-(weight|style|family)|line-height)/, /gap$/, /^(flex(?!-(direction|wrap|flow))|grow$|shrink$|basis$)/, /^overflow(-[xy])?$/];
const FONT_SIZE = 1 << 9;
/** Groups a logical property may share a side with. */
const SIDES = 0b1111;
const groupCache = new Map<string, number>();
function groupsOf(name: string): number {
  let groups = groupCache.get(name);
  if (groups === undefined) {
    groups = GROUPS.reduce((bits, pattern, index) => pattern.test(name) ? bits | 1 << index : bits, 0);
    groupCache.set(name, groups);
  }
  return groups;
}
/** Lengths of the font size, the element's or (in `font-size`) its parent's. */
const FONT_UNIT = /\d(?:em|ex|ch|cap|ic|lh)\b/;
const FONT_RELATIVE = /%|\b(?:smaller|larger)\b/;
/** Values that may depend on the element, the window or the root; the few that match are looked into. */
const LIVE = /\d(?:[dsl]?v(?:w|h|min|max)|r?em|ex|ch|cap|ic|lh)\b|var\(|light-dark\(/;

/** What a rule's declarations write and depend on, read once for all its selectors. */
function readDeclarations(declarations: [string, string][]) {
  const out = { groups: 0, reads: 0, dynamic: false, customProperties: false, viewportUnits: false, variables: [] as [string, string][] };
  for (const declaration of declarations) {
    const [name, value] = declaration;
    out.groups |= groupsOf(name);
    if (inherits(name)) {
      out.variables.push(declaration);
      if (name !== COLOR_SCHEME) out.dynamic = out.customProperties = true;
    }
    if (name === "font-size" && FONT_RELATIVE.test(value)) out.reads = FONT_SIZE;
    if (!LIVE.test(value)) continue;
    if (FONT_UNIT.test(value)) out.reads = FONT_SIZE;
    if (DYNAMIC.test(value) || (liveRem && REM.test(value))) out.dynamic = true;
    if (value.includes("var(") || value.includes("light-dark(")) out.customProperties = true;
    if (/\d[dsl]?v(?:w|h|min|max)\b/.test(value)) out.viewportUnits = true;
  }
  if (out.reads) out.dynamic = true;
  return out;
}

const mediaCache = new Map<string, Media>();
function mediaOf(text: string): Media {
  let media = mediaCache.get(text);
  if (!media) mediaCache.set(text, media = parseMedia(text));
  return media;
}

/** `rem`: the root's font size, 16 px unless a rule sets it. */
let rem = 16;
/** The root's font size depends on the window, a variable or an attribute: it is read as elements render. */
let liveRem = false;
const REM = /\drem\b/;
let liveRemCache: { version: number; width: number; height: number; size: number } | undefined;
function rootFontSize(): number {
  if (!liveRem) return rem;
  const root = documentInstance.documentElement, { innerWidth: width, innerHeight: height } = windowInstance;
  if (liveRemCache?.version !== root._attrVersion || liveRemCache.width !== width || liveRemCache.height !== height) {
    // The root's own `rem` and `em` are of the initial size.
    liveRemCache = { version: root._attrVersion, width, height, size: 16 };
    const size = elementStyle(root, classesOf(root))?.fontSize;
    if (typeof size === "number") liveRemCache.size = size;
  }
  return liveRemCache.size;
}
/** The rules that give the root a font size known now; the strongest's is `rem`. */
const rootFonts: Entry[] = [];
/** The rules read so far that use `rem` are read again. */
function rereadRem(): void {
  for (const list of [...byClass.values(), ...byTag.values(), ...byId.values(), universal, pseudoEntries]) for (const entry of list) {
    if (!entry.fixed || !entry.declarations.some(([, value]) => REM.test(value))) continue;
    if (liveRem) entry.fixed = undefined; else entry.fixed.style = undefined;
  }
}
function setRem(): void {
  const { declarations } = rootFonts.sort(compare).at(-1)!;
  const size = cssStyle(declarations.filter(([name]) => groupsOf(name) & FONT_SIZE)).fontSize;
  if (typeof size !== "number" || size === rem) return;
  rem = size;
  rereadRem();
}
function readRemLive(): void {
  if (liveRem) return;
  liveRem = styleDependencies.descendants = true;
  rereadRem();
  simpleCache.clear();
}
setPageFontHook((page, sized) => {
  if (page === documentInstance.documentElement) {
    const previous = liveRem ? liveRemCache?.size : rem;
    if (sized) readRemLive();
    if (liveRem && rootFontSize() !== previous) restyleAll(documentInstance);
  }
  const previous = page._fontSize?.size;
  return previous !== undefined && fontSizeBelow(page) !== previous;
});
const staticContext = (): CssContext => rem === 16 ? DEFAULT_CONTEXT : { ...DEFAULT_CONTEXT, rem };

const classesOf = (element: TElement) => (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean);
/** The sizes Tarve draws headings at, before any CSS. */
const HEADING_SIZE: Record<string, number> = { h1: 32, h2: 24, h3: 20, h4: 18, h5: 16, h6: 14 };

/** The font size `element` inherits. An element that asks is restyled when it changes (`followFontSize`). */
function inheritedFontSize(element: TElement): number {
  const { documentElement: root, body } = documentInstance;
  return element === root ? 16 : fontSizeBelow(element.parentElement ?? (element === body ? root : body));
}
/** The font size `parent`'s children and generated content inherit. */
function fontSizeBelow(parent: TElement): number {
  const cached = parent._fontSize;
  if (cached?.version === parent._attrVersion) return cached.size;
  const classes = classesOf(parent);
  const built = parent._renderCache;
  let size = (built?.version === parent._attrVersion ? built.props.style as Record<string, unknown> | undefined : elementStyle(parent, classes))?.fontSize;
  if (typeof size !== "number" && tailwindSheets && classes.length) {
    try { size = (tw(classes.join(" ")) as Record<string, unknown>).fontSize; } catch { size = undefined; }
  }
  if (typeof size !== "number") size = (tailwindSheets ? undefined : HEADING_SIZE[parent.localName]) ?? inheritedFontSize(parent);
  parent._fontSize = { version: parent._attrVersion, size: size as number };
  return size as number;
}

/** What `element`'s values resolve against; its inherited font size is looked up when a value asks. */
class ElementContext implements CssContext {
  readonly width = windowInstance.innerWidth;
  readonly height = windowInstance.innerHeight;
  readonly rem = rootFontSize();
  checked?: boolean;
  box?: { width: number; height: number };
  ownFontSize?: number;
  /** The font sizes, once asked for. */
  asked?: number;
  inherited?: number;
  /** `generated`: for the element's `::before` or `::after`, which inherits from it. */
  constructor(private readonly element: TElement, private readonly generated = false) {}
  get fontSize(): number {
    return this.asked ??= (this.generated || tailwindSheets ? undefined : HEADING_SIZE[this.element.localName]) ?? this.inheritedFontSize;
  }
  get inheritedFontSize(): number {
    if (this.inherited === undefined) {
      followFontSize(this.element);
      this.inherited = this.generated ? fontSizeBelow(this.element) : inheritedFontSize(this.element);
    }
    return this.inherited;
  }
}

/** The page imports Tailwind, whose preflight resets the browser's defaults (heading sizes, margins). */
export function usesPreflight(): boolean {
  return tailwindSheets;
}

/** Whether a class styles only through the component CSS. In a Tailwind app every class may be a utility too. */
export function isComponentClass(name: string): boolean {
  return !tailwindSheets && ruleClasses.has(name);
}

function bucket(map: Map<string, Entry[]>, key: string, entry: Entry): void {
  let list = map.get(key);
  if (!list) map.set(key, list = []);
  list.push(entry);
}

/** Registers a component's rules (the compiled module calls this once). */
export function registerCss(rules: readonly CssRule[]): void {
  // An unnamed layer is its sheet's own.
  const sheet = sheets++;
  const layerName = (name: string) => name.includes("(") ? name.replaceAll("(", `(${sheet}:`) : name;
  let rootFontsChanged = false;
  for (const rule of rules) {
    if (rule.keyframes) { keyframeSets.set(rule.keyframes.name, rule.keyframes.frames); continue; }
    if (rule.theme) { for (const [name, value] of rule.theme) themeTokens.set(name, value); continue; }
    if (rule.tailwind) { tailwindSheets = true; for (const layer of ["theme", "base", "components", "utilities"]) layerPlace(layer); continue; }
    if (rule.layers) { for (const layer of rule.layers) layerPlace(layerName(layer)); continue; }
    if (rule.initial) {
      initialVariables.set(rule.initial.name, rule.initial.value);
      if (rule.initial.inherits) ownVariables.delete(rule.initial.name); else ownVariables.set(rule.initial.name, rule.initial.value);
      customProperties = styleDependencies.descendants = true;
      continue;
    }
    if (rule.selector === ":root" || rule.selector === "html") {
      for (const [name, value] of rule.declarations) if (name.startsWith("--")) rootVariables.set(name, value);
    }
    const reading = readDeclarations(rule.declarations);
    const { groups, reads, dynamic, variables } = reading;
    const rootFont = groups & FONT_SIZE && /(^|[\s,(>])(:root|html)[^\s>+~]*$/.test(rule.selector);
    const plainRoot = rootFont && !rule.media && /^(:root|html)$/.test(rule.selector) && !rule.declarations.some(([name, value]) => groupsOf(name) & FONT_SIZE && DYNAMIC.test(value));
    if (rootFont && !plainRoot) readRemLive();
    const media = rule.media?.map(mediaOf);
    const layer = rule.layer ? layerPlace(layerName(rule.layer)) : undefined;
    if (layer || rule.important) ranked = true;
    const fixed: FixedStyle | undefined = dynamic ? undefined : { declarations: rule.declarations };
    for (const variant of stateVariants(parseSelectorList(rule.selector))) {
      const { selector, unless } = withoutNegatedStates(variant);
      const last = selector.compounds[selector.compounds.length - 1]!;
      if (usesHas(selector)) {
        styleDependencies.ancestors = true;
        const subject = stateAnchors(selector, "has", true).find(anchor => anchor.index === selector.compounds.length - 1);
        if (subject && rule.declarations.some(([name]) => name === "color" || inherits(name))) {
          styleDependencies.hasInherited.push({
            subject: subject.compounds[subject.index]!,
            siblings: last.pseudos.some(pseudo => pseudo.kind === "has" && pseudo.list.some(({ combinator }) => combinator === "+" || combinator === "~")),
          });
        }
      }
      const simple = selector.compounds.length === 1 && !last.id && last.attributes.length === 0
        && last.pseudos.every(pseudo => pseudo.kind === "state") && !media;
      // `.card:hover .title` and `.card:active .title`: the title's `groupHover` and `groupActive`
      // styles, shown while the card (a native `group`) is hovered or pressed. Script reads focus
      // (`.field:focus-within .label`); an ancestor's focus-visible has no form.
      const ancestor = ancestorState(selector);
      if (ancestor && (ancestor.state === "focusVisible" || (ancestor.state === "active" && !ancestor.inside))) continue;
      const generated = selector.pseudoElement === "before" || selector.pseudoElement === "after";
      const own = ruleState(selector);
      if (generated && own === "focusVisible" && !selector.pseudoElementState) continue;
      // Generated content shows its element's hover and press as a group's (`.x:hover::before`).
      const groupState = (of: State | undefined) => of === "hover" ? "groupHover" : of === "active" ? "groupActive" : undefined;
      for (const index of [ancestor?.index, generated && groupState(own) ? selector.compounds.length - 1 : undefined]) {
        if (index === undefined) continue;
        const anchor = selector.compounds[index]!;
        groupAnchors.push({ compounds: [{ ...anchor, pseudos: anchor.pseudos.filter(pseudo => pseudo.kind !== "state") }], combinators: [], specificity: 0 });
      }
      const state = generated ? selector.pseudoElementState ?? groupState(own) ?? groupState(ancestor?.state) : own ?? groupState(ancestor?.state);
      const needs = selectorReads(selector);
      if (needs.earlierSiblings) styleDependencies.earlierSiblings = true;
      if (needs.inherited) styleDependencies.descendants = true;
      if (needs.forms) styleDependencies.forms = true;
      if (needs.focusHas) styleDependencies.focusHas = true;
      styleDependencies.focus.push(...stateAnchors(selector, "focus", generated));
      styleDependencies.validity.push(...stateAnchors(selector, "validity", true));
      styleDependencies.has.push(...stateAnchors(selector, "has", false));
      const entry: Entry = {
        selector, order: counter++, specificity: selector.specificity + (rule.raise ?? 0), declarations: rule.declarations,
        ...(state ? { state } : unless ? { unless } : {}), ...(media ? { media } : {}), ...(variables.length ? { variables } : {}), simple, groups, reads,
        ...(layer ? { layer } : {}), ...(rule.important ? { important: true } : {}), ...(fixed ? { fixed } : {}),
      };
      if ((state || unless) && rule.declarations.some(([name]) => name === "position")) staticStates = true;
      if (plainRoot) { rootFonts.push(entry); rootFontsChanged = true; }
      for (const compound of selector.compounds) for (const name of compound.classes) ruleClasses.add(name);
      if (generated) { pseudoEntries.push(entry); entry.simple = false; complex++; continue; }
      if (selector.pseudoElement) {
        // `::placeholder`, `::selection` and the scrollbar parts style the element itself (its
        // placeholder, selection and scrollbar colours, the bar's thickness): the rule becomes one
        // on the element, in the element's state where the part's colour has one.
        const declarations = partDeclarations(selector.pseudoElement, rule.declarations);
        if (!declarations.length || selector.pseudoElementState
          || (state && !/^(placeholder|selection|-webkit-scrollbar-thumb|-webkit-slider-thumb|-moz-range-thumb)$/.test(selector.pseudoElement))) continue;
        entry.declarations = declarations;
        entry.selector = { ...selector, pseudoElement: undefined };
        if (fixed) entry.fixed = { declarations };
      }
      if (last.id) bucket(byId, last.id, entry);
      else if (last.classes[0]) bucket(byClass, last.classes[0], entry);
      else if (last.tag) bucket(byTag, last.tag, entry);
      else universal.push(entry);
      if (!simple) complex++;
      if (reading.customProperties) customProperties = true;
      if (reading.viewportUnits) viewportUnits = true;
      for (const query of media ?? []) {
        for (const size of query.sizes) mediaThresholds.add(size);
        for (const ratio of query.ratios) mediaRatios.add(ratio);
        if (query.look) colorScheme = true;
        if (query.displayMode) displayModeRules = true;
      }
      // Restyle what a change can affect: descendants for ancestor selectors and
      // inherited custom properties, siblings for `+`, `~` and :nth-child().
      if (selector.combinators.some(combinator => combinator === " " || combinator === ">") || customProperties) styleDependencies.descendants = true;
      if (selector.combinators.some(combinator => combinator === "+" || combinator === "~") || needs.siblings) styleDependencies.siblings = true;
    }
  }
  if (rootFontsChanged && !liveRem) setRem();
  simpleCache.clear();
  applyTheme();
}
/** Some rule with a state sets `position`. */
let staticStates = false;
let colorScheme = false;
let displayModeRules = false;
/** Whether a `display-mode` rule exists (entering or leaving full screen restyles the app). */
export function usesDisplayMode(): boolean {
  return displayModeRules;
}

/** `@theme` tokens, and the `:root` custom properties their values may read. */
const themeTokens = new Map<string, string>();
const rootVariables = new Map<string, string>();

/** `--color-<name>` tokens become Tailwind colours (`bg-<name>`), as Tailwind v4 builds them. */
function applyTheme(): void {
  const colors: Record<string, string> = {};
  for (const [name, value] of themeTokens) {
    if (!name.startsWith("--color-")) continue;
    const resolved = substitute(value, rootVariables).trim();
    if (resolved && !resolved.includes("var(")) colors[name.slice("--color-".length)] = resolved;
  }
  if (Object.keys(colors).length) extendTailwind({ colors });
}

/**
 * A pseudo-element rule as declarations on its element: `::placeholder { color }` is the
 * placeholder colour, `::selection { background }` the selection's, `::-webkit-scrollbar-thumb
 * { background }` the scrollbar's, and `::-webkit-scrollbar { width }` (or `height`) its thickness
 * (`thin` up to 8 px, `none` at 0). The track draws clear, as Tarve's always does; selected text
 * keeps its colour.
 */
function partDeclarations(part: PseudoElement, declarations: [string, string][]): [string, string][] {
  const out: [string, string][] = [];
  for (const [name, value] of declarations) {
    if (part === "placeholder" && name === "color") out.push(["placeholder-color", value]);
    else if (part === "selection" && (name === "background" || name === "background-color")) out.push(["selection-color", value]);
    else if (part === "-webkit-scrollbar-thumb" && (name === "background" || name === "background-color")) out.push(["scrollbar-thumb-color", value]);
    // A range input's parts: the thumb, the track and (Firefox) the filled part.
    else if ((part === "-webkit-slider-thumb" || part === "-moz-range-thumb") && (name === "background" || name === "background-color")) out.push(["thumb-color", value]);
    else if ((part === "-webkit-slider-runnable-track" || part === "-moz-range-track") && (name === "background" || name === "background-color")) out.push(["track-color", value]);
    else if (part === "-moz-range-progress" && (name === "background" || name === "background-color")) out.push(["accent-color", value]);
    else if (part === "-webkit-scrollbar" && (name === "width" || name === "height")) {
      const px = /^(\d*\.?\d+)(px)?$/.exec(value.trim());
      if (px) out.push(["scrollbar-width", Number(px[1]) === 0 ? "none" : Number(px[1]) <= 8 ? "thin" : "auto"]);
      if (value.trim() === "0") out.push(["scrollbar-width", "none"]);
    } else if (part === "-webkit-scrollbar" && name === "display" && value.trim() === "none") out.push(["scrollbar-width", "none"]);
  }
  return out;
}

/** Forgets every registered rule (tests). */
export function resetCss(): void {
  byClass.clear(); byTag.clear(); byId.clear(); universal.length = 0; pseudoEntries.length = 0; groupAnchors.length = 0;
  ruleClasses.clear(); simpleCache.clear(); mediaThresholds.clear(); mediaRatios.clear(); layers.clear(); initialVariables.clear(); ownVariables.clear(); rootFonts.length = 0;
  ranked = false; rem = 16; liveRem = false; liveRemCache = undefined;
  counter = 0; complex = 0; staticStates = false; tailwindSheets = false; customProperties = false; viewportUnits = false; colorScheme = false; displayModeRules = false;
  themeTokens.clear(); rootVariables.clear();
  styleDependencies.descendants = false; styleDependencies.siblings = false; styleDependencies.ancestors = false; styleDependencies.currentColor = false;
  styleDependencies.earlierSiblings = false; styleDependencies.forms = false; styleDependencies.focusHas = false; styleDependencies.hasInherited.length = 0; styleDependencies.focus.length = 0;
  styleDependencies.validity.length = 0; styleDependencies.has.length = 0;
}

/** Whether a window resize from `before` to `after` changes any rule's outcome. */
export function resizeRestyles(before: { width: number; height: number }, after: { width: number; height: number }): boolean {
  if (viewportUnits && (before.width !== after.width || before.height !== after.height)) return true;
  for (const threshold of mediaThresholds) {
    const side = (value: number) => Math.sign(value - threshold);
    if (side(before.width) !== side(after.width) || side(before.height) !== side(after.height)) return true;
  }
  for (const ratio of mediaRatios) {
    const side = (size: { width: number; height: number }) => Math.sign(size.width / size.height - ratio);
    if (side(before) !== side(after)) return true;
  }
  return false;
}

/** Whether a `prefers-color-scheme`, `prefers-contrast` or `forced-colors` rule exists (a change of the system's look restyles the app). */
export function usesColorScheme(): boolean {
  return colorScheme;
}

/** Cascade layers in order; what is in none (or directly in a layer, against its inner ones) comes last. */
function compareLayers(a: number[] | undefined, b: number[] | undefined): number {
  for (let level = 0; ; level++) {
    const x = a?.[level] ?? Infinity, y = b?.[level] ?? Infinity;
    if (x !== y) return x < y ? -1 : 1;
    if (x === Infinity) return 0;
  }
}

function compare(a: Entry, b: Entry): number {
  if (ranked) {
    if (a.important !== b.important) return a.important ? 1 : -1;
    const layer = compareLayers(a.layer, b.layer);
    // Among important declarations the first layer wins.
    if (layer) return a.important ? -layer : layer;
  }
  return a.specificity - b.specificity || a.order - b.order;
}

function candidates(element: TElement, classes: readonly string[]): Entry[] {
  const out = new Set<Entry>(universal);
  for (const entry of byTag.get(element.localName) ?? []) out.add(entry);
  for (const name of classes) for (const entry of byClass.get(name) ?? []) out.add(entry);
  const id = element.getAttribute("id");
  if (id) for (const entry of byId.get(id) ?? []) out.add(entry);
  return [...out];
}

/** A stand-in element with only a tag and classes, for the cached simple matches. */
function asSelectorElement(tag: string, classes: readonly string[]) {
  const className = classes.join(" ");
  return {
    localName: tag, parentElement: null, previousElementSibling: null, nextElementSibling: null,
    getAttribute: (name: string) => name === "class" ? className : null,
    hasAttribute: (name: string) => name === "class", _isChecked: false, _isDisabled: false,
  };
}

/** The rules matching an element of `tag` with `classes` that need nothing else; cached. */
function simpleMatches(tag: string, classes: readonly string[], all: Entry[]): Entry[] {
  const key = tag + "\0" + classes.join(" ");
  let matched = simpleCache.get(key);
  if (!matched) {
    const stand = asSelectorElement(tag, classes);
    matched = all.filter(entry => entry.simple && selectorMatches(stand, entry.selector, "any")).sort(compare);
    if (simpleCache.size > 4096) simpleCache.clear();
    simpleCache.set(key, matched);
  }
  return matched;
}

function matching(element: TElement, classes: readonly string[]): Entry[] {
  const all = candidates(element, classes);
  const simple = simpleMatches(element.localName, classes, all);
  if (!complex) return simple;
  const rest = all.filter(entry => !entry.simple && mediaMatches(entry) && selectorMatches(element, entry.selector, "any"));
  return rest.length ? [...simple, ...rest].sort(compare) : simple;
}

/** Custom properties the children of `parent` start from. */
function inheritedVariables(parent: TElement | null): Map<string, string> | undefined {
  const map = variablesOf(parent);
  if (!parent || !map || !ownVariables.size) return map;
  const cache = parent._cssVariables!;
  if (!cache.below) {
    cache.below = map;
    for (const [name, value] of ownVariables) if (map.get(name) !== value) {
      if (cache.below === map) cache.below = new Map(map);
      cache.below.set(name, value);
    }
  }
  return cache.below;
}

/** Custom properties an element sees: inherited from its ancestors, then its own rules and inline style. */
function variablesOf(element: TElement | null): Map<string, string> | undefined {
  if (!customProperties) return undefined;
  if (!element) return initialVariables.size ? initialVariables : undefined;
  const cached = element._cssVariables;
  if (cached && cached.version === element._attrVersion) return cached.map;
  const inherited = inheritedVariables(element.parentElement);
  let map = inherited;
  const classes = (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean);
  const own = matching(element, classes).filter(entry => entry.variables && !entry.state);
  const inline = element._style ? [...element._style._values].filter(([name]) => inherits(name)) : [];
  if (own.length || inline.length) {
    map = new Map(inherited);
    const set = ([name, value]: [string, string]) => {
      const text = substitute(value, map);
      if (name !== COLOR_SCHEME) map!.set(name, text);
      else if (text.trim() !== "inherit") map!.set(name, /\bdark\b/.test(text) && (!/\blight\b/.test(text) || systemScheme() === "dark") ? "dark" : "light");
    };
    for (const entry of own) entry.variables!.forEach(set);
    inline.forEach(set);
  }
  element._cssVariables = { version: element._attrVersion, map };
  return map;
}

/** What `entry` alone gives, not to be changed. */
function entryStyle(entry: Entry, context: CssContext, variables: ReadonlyMap<string, string> | undefined): Record<string, unknown> {
  const { fixed } = entry;
  return fixed ? fixed.style ??= cssStyle(fixed.declarations, staticContext()) : cssStyle(entry.declarations, context, variables);
}

const STATES = ["hover", "focus", "focusVisible", "active", "focusWithin", "groupHover", "groupActive"] as const;
const statesOf = (style: Record<string, unknown>): string[] => STATES.filter(state => style[state] !== undefined);
const sameValue = (a: unknown, b: unknown) => a === b || (typeof a === "object" && typeof b === "object" && a !== null && b !== null && JSON.stringify(a) === JSON.stringify(b));

/** The rules of `matched` in order, over `base`: a declaration builds on what the ones before it set. */
function foldRules(matched: Entry[], context: CssContext, variables: ReadonlyMap<string, string> | undefined, base?: Record<string, unknown>): Record<string, unknown> | undefined {
  let style = base && { ...base }, written = base ? -1 : 0;
  // `em` is of the font size the whole cascade gives, a later rule's included.
  const settled = context.ownFontSize;
  if (settled === undefined && matched.some(entry => entry.reads)) {
    const sizes = matched.filter(entry => entry.groups & FONT_SIZE).flatMap(entry => entry.declarations.filter(([name]) => groupsOf(name) & FONT_SIZE));
    const size = sizes.length ? cssStyle(sizes, context, variables).fontSize : undefined;
    if (typeof size === "number") context.ownFontSize = size;
  }
  for (const entry of matched) {
    if ((entry.groups | entry.reads) & written) style = cssStyle(entry.declarations, context, variables, style);
    else Object.assign(style ??= {}, entryStyle(entry, context, variables));
    written |= entry.groups;
  }
  context.ownFontSize = settled;
  return style;
}

/**
 * The rules of `matched` over `base`. The states they name (`:hover`, `:not(:focus)`) become state
 * styles: what the same cascade gives with that state's rules in their place, where it differs.
 */
function fold(matched: Entry[], context: CssContext, variables: ReadonlyMap<string, string> | undefined, base?: Record<string, unknown>): Record<string, unknown> | undefined {
  const states = new Set<string>(base && statesOf(base));
  for (const entry of matched) {
    if (entry.state) states.add(entry.state);
    if (entry.unless) for (const state of entry.unless) states.add(state);
  }
  if (!states.size) return foldRules(matched, context, variables, base);
  const plain = base && withoutStates(base);
  const style = foldRules(matched.filter(entry => !entry.state), context, variables, plain) ?? {};
  for (const state of states) {
    const rules = matched.filter(entry => entry.state ? entry.state === state : !entry.unless?.includes(state));
    const before = base?.[state] as Record<string, unknown> | undefined;
    const full = foldRules(rules, context, variables, before ? { ...plain, ...before } : plain) ?? {};
    // Beside another state, a value like the element's own still wins over that state's.
    const own = states.size > 1 ? new Set(rules.flatMap(entry => entry.state ? Object.keys(entryStyle(entry, context, variables)) : [])) : undefined;
    const only = difference(full, style, own);
    if (only) style[state] = only;
  }
  return style;
}

function withoutStates(style: Record<string, unknown>): Record<string, unknown> {
  const out = { ...style };
  for (const state of STATES) delete out[state];
  return out;
}

/** What a state says to take back a key the element's own style has: CSS's initial value, or the inherited one. */
const TAKEN_BACK: Record<string, unknown> = {
  opacity: 1, order: 0, transform: {}, filter: "none", backdropFilter: "none", boxShadow: "none", textShadow: "none", background: "transparent", backgroundColor: "transparent",
  borderWidth: 0, outlineWidth: 0, textDecoration: "none", margin: 0, padding: 0, radius: 0, gap: 0, rowGap: 0, columnGap: 0, position: "relative", overflow: "visible",
  width: "auto", height: "auto", minWidth: 0, minHeight: 0, maxWidth: "none", maxHeight: "none", top: "auto", right: "auto", bottom: "auto", left: "auto", zIndex: 0,
  grow: 0, shrink: 1, basis: "auto", cursor: "auto", pointerEvents: "auto", textOverflow: "clip",
  color: "inherit", fontSize: "inherit", fontWeight: "inherit", fontStyle: "inherit", fontFamily: "inherit", letterSpacing: "inherit", lineHeight: "inherit",
  textAlign: "inherit", textTransform: "inherit", whiteSpace: "inherit", visibility: "inherit",
};
/** The keys of `full` that `style` has otherwise, or `own` names, and those it has not; undefined when none. */
function difference(full: Record<string, unknown>, style: Record<string, unknown>, own?: ReadonlySet<string>): Record<string, unknown> | undefined {
  let out: Record<string, unknown> | undefined;
  for (const key in full) if (full[key] !== undefined && (!sameValue(full[key], style[key]) || own?.has(key))) (out ??= {})[key] = full[key];
  for (const key in style) if (style[key] !== undefined && full[key] === undefined && key in TAKEN_BACK && !sameValue(style[key], TAKEN_BACK[key])) (out ??= {})[key] = TAKEN_BACK[key];
  return out;
}

/** `style` once its cascade ended: `position: static` takes its offsets away, in the states that change either too. */
function settled(style: Record<string, unknown>): Record<string, unknown> {
  const still = style.position === "static";
  let out = still ? inFlow(style) : style;
  for (const name of STATES) {
    const state = style[name] as Record<string, unknown> | undefined;
    if (state === undefined || (!still && state.position !== "static")) continue;
    if (out === style) out = { ...style };
    const full = { ...withoutStates(style), ...state };
    const placed = full.position === "static" ? inFlow(full) : full;
    const only = difference(placed, withoutStates(out));
    if (only) out[name] = only; else delete out[name];
  }
  return out;
}

const stateGroups = new WeakMap<object, number>();
/** Whether a declaration of `name` may write a key of `state`. */
function writesState(name: string, value: string, state: Record<string, unknown>, context: CssContext, variables: ReadonlyMap<string, string> | undefined): boolean {
  let reach = reaches.get(name);
  if (!reach) {
    const { property } = traitOf(name), groups = groupsOf(name);
    reaches.set(name, reach = { groups, key: ALIASES[property] ?? property, compound: !groups && COMPOUND.test(property) });
  }
  const { groups } = reach;
  if (groups) {
    let of = stateGroups.get(state);
    if (of === undefined) stateGroups.set(state, of = Object.keys(state).reduce((bits, key) => bits | groupsOf(kebab(key)), 0));
    if (groups & of) return true;
  }
  return reach.key in state || (reach.compound && Object.keys(cssStyle([[name, value]], context, variables)).some(key => key in state));
}
const reaches = new Map<string, { groups: number; key: string; compound: boolean }>();
/** Properties outside `GROUPS` that write keys of other names. */
const COMPOUND = /^(place|outline|grid|align|justify|flexFlow|display|direction|inset|scrollbar)/;

/** Declarations over a cascaded `style` (inline ones, an animation's frame), which win over those of its states, if it is `stated`, too. */
function overrule(declarations: Map<string, string> | [string, string][], context: CssContext, variables: ReadonlyMap<string, string> | undefined, style: Record<string, unknown> | undefined, stated: boolean): Record<string, unknown> {
  const out = cssStyle(declarations, context, variables, style);
  if (!style || !stated) return out;
  for (const name of STATES) {
    const state = style[name] as Record<string, unknown> | undefined;
    if (state === undefined) continue;
    let writes = false;
    for (const [property, value] of declarations) if (writesState(property, value, state, context, variables)) { writes = true; break; }
    if (!writes) continue;
    const only = difference(cssStyle(declarations, context, variables, { ...withoutStates(style), ...state }), out);
    if (only) out[name] = only; else delete out[name];
  }
  return out;
}

const foldCache = new WeakMap<Entry[], Record<string, unknown> | undefined>();
/**
 * Rules with `var()` fold per custom-property set: elements that see the same variables (one shared
 * map, inherited unchanged) share the result, for the viewport and font sizes it was folded for.
 */
const NO_VARIABLES = new Map<string, string>();
interface Fold { variablesRead: boolean; inherited: number | undefined; width: number; height: number; rem: number; ownFontSize: number | undefined; fontSize: number | undefined; style: Record<string, unknown> | undefined }
const dynamicFoldCache = new WeakMap<Entry[], WeakMap<ReadonlyMap<string, string>, Fold>>();
function foldDynamic(matched: Entry[], context: ElementContext, variables: ReadonlyMap<string, string> | undefined): Record<string, unknown> | undefined {
  let byVariables = dynamicFoldCache.get(matched);
  if (!byVariables) dynamicFoldCache.set(matched, byVariables = new WeakMap());
  const key = variables ?? NO_VARIABLES;
  const cached = byVariables.get(key);
  if (cached && cached.width === context.width && cached.height === context.height && cached.rem === context.rem && cached.ownFontSize === context.ownFontSize
    && (cached.fontSize === undefined || cached.fontSize === context.fontSize)
    && (cached.inherited === undefined || cached.inherited === context.inheritedFontSize)) {
    if (cached.variablesRead) variablesRead = true;
    return cached.style;
  }
  const outer = variablesRead;
  variablesRead = false;
  const style = fold(matched, context, variables);
  byVariables.set(key, { variablesRead, inherited: context.inherited, width: context.width, height: context.height, rem: context.rem, ownFontSize: context.ownFontSize, fontSize: context.asked, style });
  if (outer) variablesRead = true;
  return style;
}

/** One folded object per matched set, shared by every element with it. */
function foldShared(matched: Entry[], context: ElementContext, variables: ReadonlyMap<string, string> | undefined): Record<string, unknown> | undefined {
  if (!matched.length) return undefined;
  if (!matched.every(entry => entry.fixed)) return foldDynamic(matched, context, variables);
  if (!foldCache.has(matched)) foldCache.set(matched, fold(matched, context, variables));
  return foldCache.get(matched);
}

/** `elementStyle`, restyling `element` when a custom property it reads changes above. */
export function elementStyle(element: TElement, classes: readonly string[]): Record<string, unknown> | undefined {
  if (!customProperties) return styleOfElement(element, classes);
  const outer = variablesRead;
  variablesRead = false;
  const style = styleOfElement(element, classes);
  if (variablesRead) followVariables(element);
  variablesRead = outer;
  return style;
}

/** The style the registered rules give `element`, plus its inline `style` (which wins over all but `!important`). */
function styleOfElement(element: TElement, classes: readonly string[]): Record<string, unknown> | undefined {
  const hasRules = byClass.size || byTag.size || byId.size || universal.length;
  const inlineValues = element._style?.length ? element._style._values : undefined;
  if (!hasRules && !inlineValues && !element._animations?.size) return undefined;
  const matched = hasRules ? matching(element, classes) : [];
  const context = new ElementContext(element);
  const variables = customProperties ? variablesOf(element) : undefined;
  const important = ranked && inlineValues && matched.at(-1)?.important ? matched.filter(entry => entry.important) : undefined;
  // An inline font size is the `em` of the rules too.
  if (inlineValues && matched.some(entry => entry.reads)) {
    const size = inlineValues.get("font-size");
    if (size !== undefined) context.ownFontSize = fontSize(computedValue(size, context, variables).trim(), context);
  }
  let style = foldShared(important ? matched.filter(entry => !entry.important) : matched, context, variables);
  if (groupAnchors.length && groupAnchors.some(anchor => selectorMatches(element, anchor, "any"))) style = { ...style, group: true };
  const frame = element._animationStyle;
  if (inlineValues || frame) {
    context.checked = true;
    if (element._size) context.box = element._size;
  }
  const stated = (inlineValues !== undefined || frame !== undefined) && matched.some(entry => entry.state !== undefined || entry.unless !== undefined);
  if (inlineValues) style = overrule(inlineValues, context, variables, style, stated);
  if (important) {
    context.checked = undefined;
    style = fold(important, context, variables, style);
    context.checked = true;
    const own = element._style?._important;
    if (own?.size) style = overrule([...inlineValues!].filter(([name]) => own.has(name)), context, variables, style, stated);
  }
  // CSS `display: grid` without `grid-template-columns` has one implicit column; Tarve's own default is two.
  if (style?.display === "grid" && style.columns === undefined) style = { ...style, columns: "none" };
  if (style && (style.animation !== undefined || style.animationName !== undefined)) style = applyCssAnimation(element, style);
  else if (element._cssAnimation) applyCssAnimation(element, {});
  // A running animation's frame (Svelte transitions, CSS animations) overrides both.
  if (frame) style = overrule(Object.entries(frame).map(([name, value]) => [kebab(name), value] as [string, string]), context, variables, style, stated);
  return style && (staticStates || style.position === "static") ? settled(style) : style;
}

/** The tag-and-class style of an element (rules that need nothing else). */
export function matchCss(tag: string, classes: readonly string[]): Record<string, unknown> | undefined {
  const all = new Set<Entry>(universal);
  for (const entry of byTag.get(tag) ?? []) all.add(entry);
  for (const name of classes) for (const entry of byClass.get(name) ?? []) all.add(entry);
  const matched = simpleMatches(tag, classes, [...all]);
  return matched.length ? fold(matched, DEFAULT_CONTEXT, undefined) : undefined;
}

export interface GeneratedContent { text: string; style: Record<string, unknown> }

/** The value of `content`: strings and `attr()` joined; undefined for none/normal. */
function contentText(value: string, element: TElement): string | undefined {
  const text = value.trim();
  if (text === "none" || text === "normal") return undefined;
  let out = "";
  for (const [, double, single, attribute] of text.matchAll(/"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|attr\(\s*([\w-]+)\s*\)/g)) {
    if (attribute) out += element.getAttribute(attribute) ?? "";
    else out += (double ?? single ?? "").replace(/\\([0-9a-fA-F]{1,6})\s?/g, (_, hex: string) => String.fromCodePoint(parseInt(hex, 16))).replace(/\\(.)/g, "$1");
  }
  return out;
}

/** `::before` and `::after` content generated for `element`. */
export function generatedContent(element: TElement): { before?: GeneratedContent; after?: GeneratedContent } | undefined {
  if (!pseudoEntries.length) return undefined;
  // The element's focus is read here; its hover and press are the content's group states.
  const matched = pseudoEntries.filter(entry => mediaMatches(entry) && selectorMatches(element, entry.selector, "context")).sort(compare);
  if (!matched.length) return undefined;
  if (customProperties && matched.some(entry => !entry.fixed)) followVariables(element);
  const context = new ElementContext(element, true);
  const variables = customProperties ? variablesOf(element) : undefined;
  const out: { before?: GeneratedContent; after?: GeneratedContent } = {};
  for (const side of ["before", "after"] as const) {
    let content: string | undefined;
    const own = matched.filter(entry => entry.selector.pseudoElement === side);
    for (const entry of own) if (!entry.state) for (const [name, value] of entry.declarations) if (name === "content") content = contentText(substitute(value, variables), element);
    if (content === undefined) continue;
    const style = { ...settled(fold(own, context, variables)!) };
    for (const values of [style, ...statesOf(style).map(state => style[state] as Record<string, unknown>)]) delete values.content;
    out[side] = { text: content, style };
  }
  return out.before || out.after ? out : undefined;
}

const TIME = /^(-?\d*\.?\d+)(ms|s)$/;
const DIRECTIONS = new Set(["normal", "reverse", "alternate", "alternate-reverse"]);
const FILLS = new Set(["none", "forwards", "backwards", "both"]);
const EASINGS = /^(linear|ease|ease-in|ease-out|ease-in-out|step-start|step-end|cubic-bezier\(.*\)|steps\(.*\)|linear\(.*\))$/;

/** The `animation` shorthand (first animation of a list) as Web Animations timing. */
function parseAnimation(style: Record<string, unknown>): { name: string; duration: number; delay: number; iterations: number; direction: string; fill: string; easing: string } | undefined {
  const shorthand = typeof style.animation === "string" ? style.animation : "";
  const parts = shorthand ? (shorthand.split(/,(?![^(]*\))/)[0] ?? "").match(/[\w-]+\([^)]*\)|\S+/g) ?? [] : [];
  let name = typeof style.animationName === "string" ? style.animationName : "";
  const times: number[] = [];
  let iterations = 1, direction = "normal", fill = "none", easing = "ease";
  for (const part of parts) {
    const time = TIME.exec(part);
    if (time) times.push(Number(time[1]) * (time[2] === "s" ? 1000 : 1));
    else if (part === "infinite") iterations = Infinity;
    else if (/^\d*\.?\d+$/.test(part)) iterations = Number(part);
    else if (DIRECTIONS.has(part)) direction = part;
    else if (FILLS.has(part)) fill = part;
    else if (EASINGS.test(part)) easing = part;
    else if (part !== "running" && part !== "paused" && part !== "none") name = part;
  }
  const read = (key: string) => typeof style[key] === "string" ? style[key] as string : typeof style[key] === "number" ? String(style[key]) : undefined;
  const duration = read("animationDuration"), delay = read("animationDelay");
  const parseTime = (value: string | undefined) => { const time = value ? TIME.exec(value) : null; return time ? Number(time[1]) * (time[2] === "s" ? 1000 : 1) : undefined; };
  const iterationCount = read("animationIterationCount");
  if (iterationCount) iterations = iterationCount === "infinite" ? Infinity : Number(iterationCount);
  if (read("animationDirection")) direction = read("animationDirection")!;
  if (read("animationFillMode")) fill = read("animationFillMode")!;
  if (read("animationTimingFunction")) easing = read("animationTimingFunction")!;
  if (!name || name === "none") return undefined;
  return { name, duration: parseTime(duration) ?? times[0] ?? 0, delay: parseTime(delay) ?? times[1] ?? 0, iterations, direction, fill, easing };
}

/** The value `element`'s own rules and inline style declare for `property` (kebab-case), last one winning. */
function declaredValue(element: TElement, property: string): string | undefined {
  const inline = element._style?._values.get(property);
  if (inline !== undefined) return inline;
  const classes = (element.getAttribute("class") ?? "").split(/\s+/).filter(Boolean);
  let value: string | undefined;
  for (const entry of matching(element, classes)) {
    if (entry.state) continue;
    for (const [name, declared] of entry.declarations) if (name === property) value = declared;
  }
  return value === undefined || value.includes("var(") ? value === undefined ? undefined : substitute(value, variablesOf(element)) : value;
}

/** Starts (or keeps, or stops) the CSS animation `style` asks for; returns the style without animation keys. */
function applyCssAnimation(element: TElement, style: Record<string, unknown>): Record<string, unknown> {
  const spec = parseAnimation(style);
  const rest = { ...style };
  for (const key of Object.keys(rest)) if (key === "animation" || key.startsWith("animation")) delete rest[key];
  const key = spec ? JSON.stringify(spec) : undefined;
  if (element._cssAnimation?.key === key) return rest;
  (element._cssAnimation?.animation as { cancel(): void } | undefined)?.cancel();
  element._cssAnimation = undefined;
  const frames = spec ? keyframeSets.get(spec.name) : undefined;
  if (!spec || !frames?.length) return rest;
  const keyframes = frames.map(frame => {
    const out: Record<string, string | number> = { offset: frame.offset };
    for (const [name, value] of frame.declarations) out[camelCase(name)] = value;
    return out;
  });
  // A missing 0% or 100% keyframe is implicit and takes the element's own value (`.shimmer {
  // transform: translateX(-100%) }` with only `100% { transform: translateX(100%) }`).
  const offsets = keyframes.map(frame => frame.offset as number);
  for (const offset of [0, 1]) {
    if (offsets.includes(offset)) continue;
    const implicit: Record<string, string | number> = { offset };
    for (const frame of frames) for (const [name] of frame.declarations) {
      const own = declaredValue(element, name);
      if (own !== undefined) implicit[camelCase(name)] = own;
    }
    if (Object.keys(implicit).length > 1) keyframes.push(implicit);
  }
  keyframes.sort((x, y) => (x.offset as number) - (y.offset as number));
  // Started after this render: `animate` restyles the element, which must not re-enter the render.
  const animation = { cancel() { started?.cancel(); cancelled = true; } } as { cancel(): void };
  let started: { cancel(): void } | undefined, cancelled = false;
  queueMicrotask(() => { if (!cancelled) started = element.animate(keyframes, { duration: spec.duration, delay: spec.delay, iterations: spec.iterations, direction: spec.direction, fill: spec.fill, easing: spec.easing }); });
  element._cssAnimation = { key: key!, animation };
  return rest;
}
