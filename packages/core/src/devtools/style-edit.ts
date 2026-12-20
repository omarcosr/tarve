import type { NativeNode, Style } from "../protocol";
import type { CompiledTree } from "../reconciler";
import { STYLE_KEYS } from "../bridge/wire-keys";
import { GRADIENT } from "../css-shadow";
import { foldsAt, foldVariants, logicalSide, type VariantContext } from "../reconciler/variants";
import { STATE_KEYS, cssBackgroundLayers, lightTheme, resolveThemeStyle, type ThemeDefinition } from "../theme";

/**
 * The inspector's live style edits: per native node id, the style properties it sets over what
 * the app rendered (`undefined` removes one). Never written back to the source.
 */
export type StyleEdits = ReadonlyMap<string, Readonly<Record<string, unknown>>>;

let enumValues: Map<string, readonly string[] | undefined> | undefined;

/** A style key the reconciler folds away (a variant or a logical property): native never reads it. */
function isFolded(key: string): boolean {
  return foldsAt(key, undefined);
}

/** A style value as typed in the inspector: JSON, a JS-like object (`{ top: 4 }`), else the text as a string; empty removes it. */
export function parseStyleValue(text: string): unknown {
  const trimmed = text.trim();
  if (!trimmed) return undefined;
  try { return JSON.parse(trimmed); } catch {}
  if (/^[[{]/.test(trimmed)) {
    const json = trimmed.replace(/'/g, '"').replace(/([{,]\s*)([A-Za-z_$][\w$]*)\s*:/g, '$1"$2":').replace(/,\s*([}\]])/g, "$1");
    try { return JSON.parse(json); } catch {}
  }
  return /^(["']).*\1$/.test(trimmed) ? trimmed.slice(1, -1) : trimmed;
}

function finite(value: unknown): boolean {
  return typeof value === "number" && Number.isFinite(value);
}
function plain(value: unknown): boolean {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}
function string(value: unknown): boolean {
  return typeof value === "string";
}
function percent(value: unknown): boolean {
  return typeof value === "string" && value.length > 1 && value.endsWith("%") && value.trim() === value && Number.isFinite(Number(value.slice(0, -1)));
}
function length(value: unknown): boolean {
  return finite(value) || percent(value) || value === "auto";
}
/** `"Npx"`, N a number not below 0. */
function pixels(value: unknown): boolean {
  if (typeof value !== "string" || !value.endsWith("px") || !value.slice(0, -2).trim()) return false;
  const px = Number(value.slice(0, -2));
  return Number.isFinite(px) && px >= 0;
}
/** An object whose keys are among `names`, each value `side`'s. */
function sides(value: unknown, names: readonly string[], side: (value: unknown) => boolean): boolean {
  return plain(value) && Object.entries(value as object).every(([name, item]) => names.includes(name) && (item === undefined || side(item)));
}
/** An object whose every member is one of `tests`' and passes it. */
function members(value: unknown, tests: Readonly<Record<string, (item: unknown) => boolean>>): boolean {
  return plain(value) && Object.entries(value as object).every(([name, item]) => item === undefined || (Object.hasOwn(tests, name) && tests[name]!(item)));
}
function gradient(value: unknown): boolean {
  if (!plain(value)) return false;
  const { type, stops } = value as { type?: unknown; stops?: unknown };
  return (type === "linear" || type === "radial" || type === "conic") && Array.isArray(stops) && stops.length > 0
    && stops.every(stop => typeof stop === "string" || (plain(stop) && typeof (stop as { color?: unknown }).color === "string"));
}
/** Whether `value` is one shadow (`box`: a box shadow, which may also spread and be inset), or what it lacks. */
function shadow(value: unknown, box: boolean): boolean | string {
  const bool = (item: unknown) => typeof item === "boolean";
  if (!members(value, { x: finite, y: finite, blur: finite, color: string, ...(box ? { spread: finite, inset: bool } : {}) })) return false;
  return typeof (value as { color?: unknown }).color === "string" || "a shadow needs a colour";
}
/** A theme token left as written in `value` (one the theme has no colour for), if any. */
function themeToken(value: unknown): string | undefined {
  if (typeof value === "string") return value.startsWith("var(") ? value : undefined;
  if (value === null || typeof value !== "object") return undefined;
  for (const item of Object.values(value)) {
    const token = themeToken(item);
    if (token !== undefined) return token;
  }
  return undefined;
}

/**
 * What native reads for a style key, and how the panel says it: `test` is true for a value native
 * reads, else false or what is wrong with it.
 */
type Shape = readonly [text: string, test: (value: unknown) => boolean | string];
let keyShapes: Map<string, Shape | undefined> | undefined;
let stateKeys: ReadonlySet<string> | undefined;

/**
 * What native reads for style key `key` as the reconciler and the style compiler hand it over: its
 * kind in `STYLE_KEY_KINDS` (the protocol's value types), or the forms of a key that takes several.
 * Built on the first check: an app that never edits a style never builds it.
 */
function keyShape(key: string): Shape | undefined {
  if (!keyShapes) {
    const { STATE_STYLE_KEYS, STYLE_KEY_KINDS } = require("./style-kinds") as typeof import("./style-kinds");
    const box = ["top", "right", "bottom", "left"], corners = ["topLeft", "topRight", "bottomRight", "bottomLeft"];
    const padding = (value: unknown) => finite(value) || percent(value);
    const numberOr = (word: string) => (value: unknown) => finite(value) || value === word;
    const numberOrString = (value: unknown) => finite(value) || typeof value === "string";
    const transform = Object.fromEntries(["x", "y", "xPercent", "yPercent", "scale", "scaleX", "scaleY", "rotate", "skewX", "skewY", "originX", "originY"].map(name => [name, finite]));
    const byKind: Readonly<Record<string, Shape>> = {
      number: ["a number", finite],
      length: ['a number, a percentage, "auto" or a viewport unit ("50vh")', length],
      string: ["a string", string],
      color: ["a colour", string],
      paint: ["a colour or a gradient", value => typeof value === "string" || gradient(value)],
      bool: ["true or false", value => typeof value === "boolean"],
      insets: ["a number or { top, right, bottom, left } numbers", value => finite(value) || sides(value, box, finite)],
      paddings: ["a number, a percentage or { top, right, bottom, left } of them", value => padding(value) || sides(value, box, padding)],
      margins: ['a number, a percentage, "auto" or { top, right, bottom, left } of them', value => length(value) || sides(value, box, length)],
      radius: ["a number or { topLeft, topRight, bottomRight, bottomLeft } numbers", value => finite(value) || sides(value, corners, finite)],
      shadow: ["a shadow { x, y, blur, spread, color, inset }, a list of them or CSS box-shadow syntax", value => {
        for (const item of Array.isArray(value) ? value : [value]) {
          const verdict = shadow(item, true);
          if (verdict !== true) return verdict;
        }
        return true;
      }],
      transform: ["{ x, y, xPercent, yPercent, scale, scaleX, scaleY, rotate, skewX, skewY, originX, originY } numbers or CSS translate() and scale()", value => members(value, transform)],
      array: ["a list", Array.isArray],
      object: ["an object", plain],
    };
    const grid: Shape = ["a number or CSS grid syntax", numberOrString];
    // Keys of several forms, and keys native reads in fewer forms than their kind has.
    const own: Readonly<Record<string, Shape>> = {
      textShadow: ["a shadow { x, y, blur, color } or CSS text-shadow syntax", value => shadow(value, false)],
      maskImage: ['a gradient or "none"', gradient],
      backdropFilter: ["CSS backdrop-filter syntax: blur() and the colour functions", string],
      glass: ["{ blur, saturate, refraction, highlight, magnify, merge, blend, filter }", value => members(value, {
        blur: finite, saturate: finite, refraction: finite, highlight: finite, magnify: finite, merge: string, blend: finite, filter: Array.isArray,
      })],
      backgroundLayers: ["a list of colours and gradients", value => Array.isArray(value) && value.every(item => typeof item === "string" || gradient(item))],
      transformMatrix: ["six numbers [a, b, c, d, e, f]", value => Array.isArray(value) && value.length === 6 && value.every(finite)],
      borderColors: ["{ top, right, bottom, left } colours", value => sides(value, box, string)],
      filter: ["a filter object, a list of filter functions or CSS filter syntax", value => plain(value) || Array.isArray(value)],
      lineHeight: ['a number (times the font size) or "Npx"', value => finite(value) || pixels(value)],
      trackThickness: ['a number or "fill"', numberOr("fill")],
      textDecorationThickness: ['a number or "auto"', numberOr("auto")],
      textUnderlineOffset: ['a number or "auto"', numberOr("auto")],
      wrap: ['true, false or "reverse"', value => typeof value === "boolean" || value === "reverse"],
      flex: ["a number or a CSS flex value", numberOrString],
      columns: grid, rows: grid, autoRows: grid, autoColumns: grid, gridColumn: grid, gridRow: grid,
    };
    keyShapes = new Map(Object.entries(STYLE_KEY_KINDS).map(([name, kind]) => [name, own[name] ?? byKind[kind]]));
    stateKeys = new Set(STATE_STYLE_KEYS);
  }
  return keyShapes.get(key);
}

/** Whether native applies style key `name` in a state style (`hover`, …): a state key, or a logical key the reconciler lands on one. */
function stateProperty(name: string): boolean {
  keyShape(name);
  const logical = logicalSide(name);
  return stateKeys!.has(name) || (logical !== undefined && logical[0] !== "inset" && stateKeys!.has(logical[0]));
}

/**
 * The native keys an edit of style key `key` writes: the style compiler paints a `background`
 * list's upper layers as `backgroundLayers` and makes `backdropBlur` and `backdropFilter` a
 * `glass` (theme.ts `resolveCssLayers`); a logical key lands on its physical style.
 */
function nativeKeys(key: string): readonly string[] {
  if (key === "background") return ["background", "backgroundLayers"];
  if (key === "backdropBlur" || key === "backdropFilter") return ["glass"];
  const logical = logicalSide(key);
  return !logical ? [key] : logical[0] === "inset" ? [logical[1], logical[2]] : [logical[0]];
}

/**
 * What keeps native from reading `value` for style key `key` (in the state style `state`), in the
 * panel's words: the value as the reconciler folds it and the style compiler resolves it, as the
 * same value in the source would be. Never a compiler's error: its text differs between engines.
 */
function valueProblem(key: string, value: unknown, state?: string): string | undefined {
  const values = enumValues!.get(key);
  if (values) return typeof value === "string" && values.includes(value) ? undefined : `${key} takes ${values.map(item => JSON.stringify(item)).join(", ")}`;
  if ((STATE_KEYS as readonly string[]).includes(key)) {
    if (!plain(value)) return `${key} takes a style object`;
    for (const [name, item] of Object.entries(value as object)) {
      if (item === undefined) continue;
      if (!stateProperty(name)) return `${key} cannot set ${name}`;
      const problem = valueProblem(name, item, key);
      if (problem) return `${key}: ${problem}`;
    }
    return undefined;
  }
  const shape = keyShape(key);
  const says = `${key} takes ${shape?.[0] ?? "another value"}`;
  const nested = (style: Record<string, unknown>) => state ? { [state]: style } : style;
  const unnested = (style: Record<string, unknown>) => (state ? style[state] ?? {} : style) as Record<string, unknown>;
  const context: VariantContext = { viewportWidth: 1120, viewportHeight: 760, usedViewport: () => {} };
  let folded: Record<string, unknown>, compiled: Record<string, unknown>;
  try {
    folded = foldVariants(nested({ [key]: value }), lightTheme, context);
  } catch {
    return says;
  }
  // The style compiler reads the objects' members as given, and drops a maskImage string that is no gradient.
  const written = unnested(folded)[key];
  if (key === "maskImage" && typeof written === "string" && !/^\s*none\s*$/i.test(written) && !GRADIENT.test(written)) return says;
  if (shape && written !== null && typeof written === "object") {
    const verdict = shape[1](written);
    if (verdict !== true) return typeof verdict === "string" ? `${key}: ${verdict}` : says;
  }
  try {
    compiled = unnested(resolveThemeStyle(folded as Style, lightTheme) as Record<string, unknown>);
  } catch {
    return says;
  }
  // What the compile leaves out of the native keys did nothing: `none`, a zero blur.
  for (const name of nativeKeys(key)) {
    const item = compiled[name];
    if (item === undefined) continue;
    const verdict = (name === key ? shape : keyShape(name))?.[1](item) ?? true;
    if (verdict !== true) return typeof verdict === "string" && name === key ? `${key}: ${verdict}` : says;
    const token = themeToken(item);
    if (token !== undefined) return `${key}: the theme has no colour ${token}`;
  }
  return undefined;
}

/** Why native cannot take `value` for the style key `key`, or undefined when it can. */
export function styleEditError(key: string, value: unknown): string | undefined {
  enumValues ??= new Map(STYLE_KEYS.map(([name, values]) => [name, values]));
  if (!key) return 'Write "property: value"';
  if (!enumValues.has(key)) return `Unknown style property "${key}"`;
  if (isFolded(key)) return `"${key}" is folded by the reconciler before native sees it: edit the property it resolves to`;
  return value === undefined ? undefined : valueProblem(key, value);
}

/**
 * The edits as native takes them: the values set compiled as the same authored style would be
 * (viewport units and the state styles' logical keys folded for `context`, then theme tokens, CSS
 * colours, gradients, shadows, transforms and filters resolved by `theme`). Each native key an edit
 * writes that the compile leaves out is undefined: a removed key, `filter: "none"`, the layers
 * under a `background` that has none.
 */
export function resolveStyleEdits(edits: Readonly<Record<string, unknown>>, theme: ThemeDefinition, context: VariantContext): Record<string, unknown> {
  const set: Record<string, unknown> = {}, out: Record<string, unknown> = {};
  for (const key of Object.keys(edits)) {
    for (const name of nativeKeys(key)) out[name] = undefined;
    if (edits[key] !== undefined) set[key] = edits[key];
  }
  return Object.assign(out, resolveThemeStyle(foldVariants(set, theme, context) as Style, theme));
}

/** `style` with the edits applied: a key set to undefined is removed. */
export function editedStyle(style: NativeNode["style"], edits: Readonly<Record<string, unknown>>): NativeNode["style"] {
  const out: Record<string, unknown> = { ...style };
  for (const key of Object.keys(edits)) {
    if (edits[key] === undefined) delete out[key]; else out[key] = edits[key];
  }
  return out as NativeNode["style"];
}

/**
 * Applies the edits to a compiled tree before it is sent: each edited node, and every node above
 * it, is replaced by a copy (compiled nodes are never written once made, and memoized subtrees
 * share them), so the diff sends the edited styles and, once reverted, the app's own again.
 * `theme` and `viewport`: the ones the tree compiled for, which the edits' values resolve with; as
 * with the same value in the source, a viewport unit has the app render again on a resize.
 */
export function applyStyleEdits(tree: CompiledTree, edits: StyleEdits, theme: ThemeDefinition, viewport: { width: number; height: number }): void {
  if (!edits.size) return;
  let usesViewport = false;
  const context: VariantContext = { viewportWidth: viewport.width, viewportHeight: viewport.height, usedViewport: () => { usesViewport = true; } };
  // `inherited`: the text direction the node inherits, which its state styles' logical keys fold by unless it has its own.
  const rewrite = (node: NativeNode, inherited: unknown): NativeNode => {
    const direction = node.style.textDirection ?? inherited;
    let children = node.children;
    for (let index = 0; index < children.length; index++) {
      const child = children[index]!;
      const next = rewrite(child, direction);
      if (next === child) continue;
      if (children === node.children) children = children.slice();
      children[index] = next;
    }
    const own = edits.get(node.id);
    if (children === node.children && !own) return node;
    if (own) context.direction = direction;
    const out: NativeNode = { ...node, children, ...(own ? { style: editedStyle(node.style, resolveStyleEdits(own, theme, context)) } : {}) };
    tree.nodes.set(out.id, out);
    return out;
  };
  tree.document.root = rewrite(tree.document.root, undefined);
  // As compileTree does for a style that read the viewport.
  if (usesViewport) {
    tree.usesViewport = true;
    tree.document.root.reportSize = true;
  }
}

/** A value as TSX source: numbers and booleans bare, strings quoted, objects with bare keys. */
export function styleValueCode(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(styleValueCode).join(", ")}]`;
  if (value && typeof value === "object") {
    const identifier = /^[A-Za-z_$][\w$]*$/;
    const entries = Object.entries(value).filter(([, item]) => item !== undefined);
    return entries.length ? `{ ${entries.map(([key, item]) => `${identifier.test(key) ? key : JSON.stringify(key)}: ${styleValueCode(item)}`).join(", ")} }` : "{}";
  }
  return value === undefined ? "undefined" : JSON.stringify(value);
}

/** Whether folding the style key `name` writes the native key `key`: a logical key landing on it (`rtl`: the node's direction). */
function landsOn(name: string, key: string, rtl: boolean): boolean {
  const logical = logicalSide(name);
  if (!logical) return false;
  const [group, ltrSide, rtlSide] = logical;
  return group === "inset" ? (rtl ? rtlSide : ltrSide) === key : group === key;
}

/**
 * `style` less what folding and compiling it writes over the native keys in `written` (`rtl`: the
 * node's direction): the keys writing only those, in its variants too, and the logical keys landing
 * on them; a `background` list writing `backgroundLayers` keeps only its bottom layer. `edited`: the
 * top-level keys the edits replace where they stand.
 */
function withoutOverrides(style: Readonly<Record<string, unknown>>, written: ReadonlySet<string>, rtl: boolean, edited?: Readonly<Record<string, unknown>>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(style)) {
    if (edited && Object.hasOwn(edited, name)) {
      out[name] = value;
      continue;
    }
    if (isFolded(name) && value !== null && typeof value === "object") {
      const rest = withoutOverrides(value as Record<string, unknown>, written, rtl);
      if (Object.keys(rest).length) out[name] = rest;
      continue;
    }
    if (nativeKeys(name).every(key => written.has(key))) continue;
    let lands = false;
    for (const key of written) lands ||= landsOn(name, key, rtl);
    if (lands) continue;
    const layers = name === "background" && written.has("backgroundLayers") && typeof value === "string" ? cssBackgroundLayers(value) : undefined;
    out[name] = layers ? layers.at(-1) : value;
  }
  return out;
}

/**
 * "Copy as code": the `style` prop the source would need, `base` (the authored style) with the
 * edits applied, so it compiles to what the app shows: an edit replaces what the node shows for
 * the native keys it writes (`nativeKeys`), so what else writes them goes (`withoutOverrides`).
 */
export function styleCode(base: Readonly<Record<string, unknown>> | undefined, edits: Readonly<Record<string, unknown>>, rtl = false): string {
  const written = new Set(Object.keys(edits).flatMap(nativeKeys));
  return `style={${styleValueCode(editedStyle(withoutOverrides({ ...base }, written, rtl, edits) as NativeNode["style"], edits))}}`;
}
