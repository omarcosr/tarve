import { systemAppearance, viewport } from "@tarve/core";
import { windowInstance } from "./dom";

/** A media query list: whether it holds now, and what its answer depends on. */
export interface Media {
  /** Constant when no feature it reads can change (`screen`, `print`). */
  holds: boolean | (() => boolean);
  /** Window widths and heights (CSS px), and width/height ratios, where the answer may change. */
  sizes: number[];
  ratios: number[];
  /** Reads the system's look (`prefers-color-scheme`, `prefers-contrast`, `forced-colors`). */
  look: boolean;
  /** Reads `display-mode`. */
  displayMode: boolean;
}

type Test = Media["holds"];
/** Undefined: a query this parser does not know, which never holds (nor does its `not`), as in CSS. */
export type Parsed = Test | undefined;

const LENGTH = /^(-?\d*\.?\d+)(px|em|rem|pt|in|cm|mm|q|pc)?$/i;
const LENGTH_UNITS: Record<string, number> = { px: 1, em: 16, rem: 16, pt: 4 / 3, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6, pc: 16 };

function pixels(text: string): number | undefined {
  const match = LENGTH.exec(text);
  if (!match || (!match[2] && Number(match[1]) !== 0)) return undefined;
  return Number(match[1]) * LENGTH_UNITS[(match[2] ?? "px").toLowerCase()]!;
}

function ratio(text: string): number | undefined {
  const match = /^(\d*\.?\d+)(?:\s*\/\s*(\d*\.?\d+))?$/.exec(text);
  return match ? Number(match[1]) / Number(match[2] ?? 1) : undefined;
}

function resolution(text: string): number | undefined {
  const match = /^(\d*\.?\d+)(dppx|x|dpi|dpcm)?$/i.exec(text);
  if (!match) return undefined;
  const unit = match[2]?.toLowerCase();
  return Number(match[1]) * (unit === "dpi" ? 1 / 96 : unit === "dpcm" ? 2.54 / 96 : 1);
}

/** Features measured on a scale: how to read them and their values. */
const RANGES: Record<string, { read: () => number; value: (text: string) => number | undefined; kind?: "sizes" | "ratios" }> = {
  width: { read: () => windowInstance.innerWidth, value: pixels, kind: "sizes" },
  height: { read: () => windowInstance.innerHeight, value: pixels, kind: "sizes" },
  "aspect-ratio": { read: () => windowInstance.innerWidth / windowInstance.innerHeight, value: ratio, kind: "ratios" },
  resolution: { read: () => windowInstance.devicePixelRatio, value: resolution },
  "device-pixel-ratio": { read: () => windowInstance.devicePixelRatio, value: resolution },
  color: { read: () => 8, value: Number },
  "color-index": { read: () => 0, value: Number },
  monochrome: { read: () => 0, value: Number },
};

const fine = () => viewport().pointer === "fine";
/** Features of named values; the first is what `(feature)` alone excludes, when it has one. */
const NAMED: Record<string, { off?: string; values: Record<string, Test>; look?: boolean; displayMode?: boolean }> = {
  "prefers-color-scheme": { look: true, values: { dark: () => systemAppearance().colorScheme === "dark", light: () => systemAppearance().colorScheme !== "dark" } },
  "prefers-contrast": { off: "no-preference", look: true, values: { more: () => systemAppearance().highContrast, "no-preference": () => !systemAppearance().highContrast, less: false, custom: false } },
  "forced-colors": { off: "none", look: true, values: { active: () => systemAppearance().forcedColors !== undefined, none: () => systemAppearance().forcedColors === undefined } },
  "prefers-reduced-motion": { off: "no-preference", values: { reduce: () => viewport().reducedMotion, "no-preference": () => !viewport().reducedMotion } },
  "prefers-reduced-transparency": { off: "no-preference", values: { reduce: false, "no-preference": true } },
  // A Tarve window is an installed app: `standalone`, or `fullscreen` while it fills the screen.
  "display-mode": { displayMode: true, values: { fullscreen: () => windowInstance._fullscreen, standalone: () => !windowInstance._fullscreen, "minimal-ui": false, browser: false } },
  hover: { off: "none", values: { hover: fine, none: () => !fine() } },
  "any-hover": { off: "none", values: { hover: fine, none: () => !fine() } },
  pointer: { off: "none", values: { fine, coarse: () => !fine(), none: false } },
  "any-pointer": { off: "none", values: { fine, coarse: () => !fine(), none: false } },
  "color-gamut": { values: { srgb: true, p3: false, rec2020: false } },
  "dynamic-range": { values: { standard: true, high: false } },
  "inverted-colors": { off: "none", values: { none: true, inverted: false } },
  scripting: { off: "none", values: { enabled: true, "initial-only": false, none: false } },
  update: { off: "none", values: { fast: true, slow: false, none: false } },
  "overflow-block": { off: "none", values: { scroll: true, none: false, paged: false } },
  "overflow-inline": { off: "none", values: { scroll: true, none: false } },
  scan: { values: { progressive: true, interlace: false } },
  grid: { off: "0", values: { 0: true, 1: false } },
};

const not = (test: Test): Test => typeof test === "boolean" ? !test : () => !test();
function every(tests: Test[]): Test {
  if (tests.includes(false)) return false;
  const open = tests.filter(test => test !== true) as (() => boolean)[];
  return open.length === 0 ? true : open.length === 1 ? open[0]! : () => open.every(test => test());
}
const some = (tests: Test[]): Test => not(every(tests.map(not)));

const compare: Record<string, (a: number, b: number) => boolean> = { "<": (a, b) => a < b, "<=": (a, b) => a <= b, ">": (a, b) => a > b, ">=": (a, b) => a >= b, "=": (a, b) => a === b };
const FLIPPED: Record<string, string> = { "<": ">", "<=": ">=", ">": "<", ">=": "<=", "=": "=" };

/** `text` split where `separator` (a word or a comma) stands outside parentheses. */
function split(text: string, separator: "," | "and" | "or"): string[] {
  const out: string[] = [];
  let depth = 0, start = 0;
  for (let index = 0; index < text.length; index++) {
    const char = text[index]!;
    if (char === "(") depth++;
    else if (char === ")") depth--;
    else if (depth === 0 && text.startsWith(separator, index) && (separator === "," || (/[\s)]/.test(text[index - 1] ?? "") && /[\s(]/.test(text[index + separator.length] ?? "")))) {
      out.push(text.slice(start, index).trim());
      index += separator.length - 1;
      start = index + 1;
    }
  }
  out.push(text.slice(start).trim());
  return out;
}

/**
 * A condition of `@media` or `@supports`: `not`, `and` and `or` over parenthesized conditions and what
 * `leaf` reads, a parenthesis' contents or anything else as written (`selector(a > b)`).
 */
export function parseCondition(source: string, leaf: (text: string) => Parsed): Parsed {
  const part = (text: string): Parsed => {
    if (text[0] !== "(" || text.at(-1) !== ")") return leaf(text);
    const inner = text.slice(1, -1).trim();
    return inner[0] === "(" || /^not[\s(]/.test(inner) ? parseCondition(inner, leaf) : leaf(inner);
  };
  if (/^not[\s(]/.test(source)) {
    const inner = part(source.slice(3).trim());
    return inner === undefined ? undefined : not(inner);
  }
  const either = split(source, "or");
  if (either.length > 1) {
    const known = either.map(part).filter(test => test !== undefined);
    return known.length ? some(known) : undefined;
  }
  const tests = split(source, "and").map(part);
  return tests.includes(undefined) ? undefined : every(tests as Test[]);
}

/** Parses `(min-width: 600px) and (hover: hover), print`. A query it does not know never holds; `known` tells. */
export function parseMedia(text: string): Media & { known: boolean } {
  const media: Media & { known: boolean } = { holds: false, sizes: [], ratios: [], look: false, displayMode: false, known: true };

  const range = (name: string, operator: string, value: string): Parsed => {
    const feature = RANGES[name];
    const bound = feature?.value(value);
    if (!feature || bound === undefined || Number.isNaN(bound)) return undefined;
    if (feature.kind) media[feature.kind].push(bound);
    const test = compare[operator]!;
    return feature.kind || /resolution|ratio/.test(name) ? () => test(feature.read(), bound) : test(feature.read(), bound);
  };

  const feature = (content: string): Parsed => {
    const pair = /^(-webkit-|-moz-)?(min-|max-)?(-?[\w-]+?)\s*(?::\s*(.+))?$/.exec(content);
    if (pair && !/[<>=]/.test(content)) {
      const [, vendor, side] = pair;
      let name = pair[3]!;
      const value = pair[4]?.trim();
      // `-moz-device-pixel-ratio` spells its bounds `min--moz-device-pixel-ratio`.
      if (name.startsWith("-moz-")) name = name.slice(5);
      if ((vendor || name === "device-pixel-ratio") && name !== "device-pixel-ratio") return undefined;
      if (name in RANGES) {
        if (value !== undefined) return range(name, side === "min-" ? ">=" : side === "max-" ? "<=" : "=", value);
        return side ? undefined : name !== "color-index" && name !== "monochrome";
      }
      if (name === "orientation" && !side) {
        if (value === undefined) return true;
        if (value !== "portrait" && value !== "landscape") return undefined;
        media.ratios.push(1);
        return value === "portrait" ? () => windowInstance.innerHeight >= windowInstance.innerWidth : () => windowInstance.innerHeight < windowInstance.innerWidth;
      }
      const named = side ? undefined : NAMED[name];
      if (!named) return undefined;
      if (named.look) media.look = true;
      if (named.displayMode) media.displayMode = true;
      if (value !== undefined) return Object.hasOwn(named.values, value) ? named.values[value] : undefined;
      return named.off === undefined ? true : not(named.values[named.off]!);
    }
    // `width >= 600px`, `600px <= width`, `400px < width <= 700px`.
    const parts = content.split(/\s*(<=|>=|<|>|=)\s*/);
    if (parts.length === 3) return parts[0]! in RANGES ? range(parts[0]!, parts[1]!, parts[2]!) : range(parts[2]!, FLIPPED[parts[1]!]!, parts[0]!);
    if (parts.length === 5 && parts[1]![0] === parts[3]![0] && parts[1] !== "=") {
      const low = range(parts[2]!, FLIPPED[parts[1]!]!, parts[0]!), high = range(parts[2]!, parts[3]!, parts[4]!);
      return low === undefined || high === undefined ? undefined : every([low, high]);
    }
    return undefined;
  };

  const query = (source: string): Parsed => {
    if (!source) return undefined;
    const typed = /^(?:(not|only)\s+)?([a-z][\w-]*)(?:\s+and\s+(.+))?$/.exec(source);
    if (!typed || (typed[2] === "not" && !typed[1])) return parseCondition(source, feature);
    const type: Test = typed[2] === "all" || typed[2] === "screen";
    const rest = typed[3] === undefined ? true : parseCondition(typed[3], feature);
    if (rest === undefined) return undefined;
    const test = every([type, rest]);
    return typed[1] === "not" ? not(test) : test;
  };

  const text_ = text.trim().toLowerCase().replace(/\s+/g, " ");
  const queries = text_ ? split(text_, ",").map(query) : [true as Parsed];
  media.known = !queries.includes(undefined);
  media.holds = some(queries.filter(test => test !== undefined));
  return media;
}

export function mediaHolds(media: Media): boolean {
  return typeof media.holds === "boolean" ? media.holds : media.holds();
}
