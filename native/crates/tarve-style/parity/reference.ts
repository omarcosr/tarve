/**
 * The TypeScript reference for tarve-style's parity test (tests/parity.rs): each case's input run
 * through the code the Rust port follows, printed as JSON for the test to compare with its own.
 *
 * - `css`: declarations as the Svelte renderer and the reconciler compile them for native:
 *   `cssStyle`, `canonicalizeIntrinsicStyle`, `foldVariants` for the window (viewport units,
 *   logical sides left-to-right), `resolveThemeStyle(…, lightTheme)`. Inputs
 *   are those of packages/svelte/src/css-values.test.ts and every rule of
 *   packages/svelte/css-parity/cases.ts (custom properties substituted, as the cascade does).
 * - `theme`: a style object of one schema key, `resolveThemeStyle(style, lightTheme)`.
 * - `classes`: a Tailwind class string, `resolveThemeStyle(tw(classes), lightTheme)`.
 * - `fold`: a class string folded for a window, a place, a direction and a theme
 *   (`foldVariants`, reconciler/variants.ts), then resolved in that theme.
 *
 *   bun native/crates/tarve-style/parity/reference.ts > cases.json
 */
import { cssStyle } from "../../../../packages/svelte/src/css.ts";
import { parseCss } from "../../../../packages/svelte/src/stylesheet.ts";
import { BASE_CSS, CASES, VISUAL_CASES, VISUAL_CSS, VIEWPORT, slug } from "../../../../packages/svelte/css-parity/cases.ts";
import { canonicalizeIntrinsicStyle } from "../../../../packages/core/src/intrinsic-style.ts";
import { acceptsStyle, acceptsStyleValue, darkTheme, lightTheme, resolveThemeStyle } from "../../../../packages/core/src/theme.ts";
import { STYLE_ENUMS, STYLE_KEY_KINDS } from "../../../../packages/protocol/src/generated/style-keys.ts";
import { tw } from "../../../../packages/core/src/tailwind.ts";
import { foldVariants } from "../../../../packages/core/src/reconciler/variants.ts";
import { CLASS_CASES, FOLD_CASES } from "./classes.ts";

interface Context { width: number; height: number; fontSize: number; box?: { width: number; height: number } }
interface Fold { width: number; height: number; position?: { index: number; count: number }; rtl: boolean; dark: boolean }
type Case =
  | { id: string; kind: "css"; css: string; context: Context; expected?: unknown; error?: string }
  | { id: string; kind: "theme"; style: Record<string, unknown>; expected?: unknown; error?: string }
  | { id: string; kind: "classes"; classes: string; expected?: unknown; error?: string }
  | { id: string; kind: "fold"; classes: string; fold: Fold; expected?: unknown; error?: string }
  | { id: string; kind: "accepts"; key: string; value: string; expected?: unknown; error?: string }
  | { id: string; kind: "supports"; style: Record<string, unknown>; expected?: unknown; error?: string };

const context: Context = { width: 1000, height: 800, fontSize: 16 };
const boxed: Context = { ...context, box: { width: 100, height: 100 } };

/** css-values.test.ts's inputs; `a; b` stands for `over(a, b)` (a later rule over an earlier one, the cascade of one element). */
const VALUES: [id: string, css: string, at?: Context][] = [
  ["corner-radii", "border-radius: 6px; border-top-left-radius: 0; border-bottom-right-radius: 1rem"],
  ["elliptical-radius", "border-radius: 10px / 20px"],
  ["elliptical-radii", "border-radius: 10px 20px / 5px 30px"],
  ["corner-pair", "border-top-right-radius: 4px 2px"],
  ["corner-over-radius", "border-radius: 8px; border-top-left-radius: 50%"],
  ["side-widths", "border-top-width: 2px; border-left-width: 0.25rem"],
  ["three-widths", "border-width: 1px 2px 3px"],
  ["side-none", "border: 1px solid red; border-style: dashed none"],
  ["side-hidden", "border: 2px solid red; border-left-style: hidden"],
  ["border-right-none", "border: 1px solid red; border-right: none"],
  ["translate-rotate-scale", "translate: 10px 20%; rotate: 45deg; scale: 2"],
  ["rotate-z-scale-percent", "rotate: z 0.25turn; scale: 150% 50%"],
  ["translate-then-transform", "translate: 10px; transform: rotate(10deg)"],
  ["transform-then-scale", "transform: rotate(10deg); scale: 2"],
  ["translate-then-list", "translate: 10px; transform: translateX(5px) scale(2)"],
  ["rotate-before-translate", "rotate: 90deg; transform: translateX(10px)", boxed],
  ["rotate-3d", "rotate: x 45deg"],
  ["origin-keywords", "transform-origin: top left; rotate: 90deg"],
  ["origin-length-boxed", "transform-origin: right 10px; transform: scale(2)", boxed],
  ["origin-length-unboxed", "transform-origin: 10px 10px; rotate: 90deg"],
  ["origin-list-out-of-order", "transform-origin: 0 0; transform: scale(2) translateX(10px)", boxed],
  ["rotate-scale-properties", "rotate: 90deg; scale: 1.5"],
  ["rotate-scale-list", "transform: rotate(90deg) scale(1.5)"],
  ["transition-translate", "transition: translate 0.3s ease-out"],
  ["transition-longhands", "transition-property: opacity, transform, color; transition-duration: 1s, 2s; transition-delay: 50ms; transition-timing-function: ease-in"],
  ["transition-duration-over", "transition: opacity 1s ease-in; transition-duration: 2s"],
  ["transition-none-over", "transition: opacity 1s; transition: none"],
  ["transition-linear-function", "transition: opacity 1s linear(0, 0.25, 1)"],
  ["animation-longhands", "animation-name: spin, fade; animation-duration: 1s, 2s; animation-timing-function: cubic-bezier(0, 0, 1, 1), ease"],
  ["animation-shorthand-over", "animation-duration: 3s; animation: spin 1s"],
  ["clamp-width", "width: clamp(200px, 50%, 50rem)"],
  ["min-width-cap", "max-width: 300px; width: min(100% - 2rem, 600px)"],
  ["max-height-floor", "height: max(50%, 10rem)"],
  ["math-unknown-unit", "max-width: 9px; max-width: min(100% - 2wat, 6px)"],
  ["offset-calc", "margin: 4px 6px; top: calc(100% + 0.5rem); left: calc(50% - 10px)"],
  ["menu-offset-over", "position: absolute; top: calc(100% + 4px); margin: 2px; top: calc(100% + 8px)"],
  ["menu-margin-over", "position: absolute; top: calc(100% + 4px); margin: 2px; margin: 0"],
  ["menu-top-over", "position: absolute; top: calc(100% + 4px); margin: 2px; top: 0"],
  ["menu-inset-over", "position: absolute; top: calc(100% + 4px); margin: 2px; inset: calc(50% - 6px) 0 auto"],
  ["grid-min-track", "grid-template-columns: repeat(auto-fill, minmax(min(100%, 10rem), 1fr))"],
  ["grid-calc-track", "grid-template-columns: calc(50% - 4px) 1fr"],
  ["grid-max-track-over", "grid-template-columns: 1fr 2fr; grid-template-columns: max(50%, 80px) 1fr"],
  ["mixed-sizes-over", "width: 90%; padding: 4px; margin-top: 2px; margin-inline: 3px; flex-basis: 30%; max-height: 80%; gap: 4px; border-width: 1px; padding: 0 min(5%, 16px); margin: 0 max(1rem, 5%); gap: 1rem min(5%, 16px); border-width: 1px max(2px, 1%); width: calc(100% - 2rem); padding: 0 calc(50% - 1rem); margin-top: calc(10% + 2em); margin-inline: calc(50% - 1rem); flex-basis: calc(100% / 4 - 1rem); max-height: calc(100% - 4rem)"],
  ["flex-calc-over", "flex: 1; flex: 0 0 calc(50% - 4px)"],
  ["font-size-calc", "font-size: calc(50% + 1rem)", { ...context, fontSize: 20 }],
  ["gap-calc", "gap: calc(10% + 1rem)"],
  ["invalid-mixed-over", "gap: 4px; row-gap: 2px; border-width: 1px; border-inline-width: 3px; border-inline-start-width: 5px; text-indent: 3px; background-size: cover; line-height: 20px; gap: calc(10% + 1rem); row-gap: calc(5% - 2px); border-width: calc(10% + 1px); border-inline-width: calc(1% + 1px); border-inline-start-width: calc(1% + 1px); text-indent: calc(50% + 1em); background-size: calc(10% + 1rem) auto; line-height: calc(10% + 2px)"],
  ["ch-ex", "font-size: 20px; width: 10ch; height: 2ex"],
  ["lh", "line-height: 20px; margin-top: 2lh"],
  ["lh-number", "font-size: 10px; line-height: 2; padding-top: 1lh"],
  ["rlh", "margin-top: 1rlh"],
  ["absolute-units", "width: 2.54cm; height: 25.4mm; min-width: 101.6Q; max-width: 6pc; min-height: 72pt; max-height: 1in"],
  ["math-functions", "width: calc(sin(30deg) * 100px + cos(60deg) * 10px); height: calc(tan(45deg) * 1px + pow(2, 3) * 1px + sqrt(16) * 1px); min-width: hypot(3px, 4px); max-width: calc(log(8, 2) * 1px + exp(0) * 1px); min-height: round(2.5px, 1px); max-height: round(down, -2.5px, 1px); top: round(to-zero, -7px, 5px); left: mod(-7px, 3px); right: rem(-7px, 3px); bottom: calc(abs(-4px) * sign(-3)); opacity: calc(atan2(1, 1) / 1rad); z-index: calc(infinity); line-height: calc(e * pi / pi / e)"],
  ["rotate-inverse-trig", "rotate: calc(asin(1) - acos(1) + atan(0))"],
  ["decoration-lines", "text-decoration: underline red; text-decoration-line: line-through"],
  ["flex-flow", "flex-flow: column wrap"],
  ["flex-flow-over", "flex-direction: column; flex-wrap: wrap; flex-flow: row-reverse"],
  ["grid-lines", "grid-column-start: 2; grid-column-end: span 2; grid-row-end: 4"],
  ["grid-line-over", "grid-column: 1 / 3; grid-column-end: 5"],
  ["grid-area-four", "grid-area: 1 / 2 / 3 / 4"],
  ["grid-area-two", "grid-area: 2 / span 3"],
  ["grid-area-named", "grid-area: header"],
  ["background-size", "background-size: 100% 100%; background-position: center; background-repeat: no-repeat"],
  ["word-wrap", "word-wrap: break-word"],
  ["overflow-wrap", "overflow-wrap: anywhere"],
  ["no-equivalent", "border-image: none; list-style: none; list-style-type: disc"],
  ["shadows-em", "font-size: 20px; text-shadow: 0 0 0.5em red; box-shadow: 0 0.25rem 1em rgba(0, 0, 0, 0.5)"],
  ["shadows-colour-first", "box-shadow: red 0 0 4px, inset #000 1px 1px"],
  ["background-url", "background: url(data:image/png;base64,AAAA) center / cover; opacity: 0.5"],
];

/** `var(--x[, fallback])` from `variables`, as the cascade substitutes it. */
function substitute(value: string, variables: Map<string, string>): string {
  let out = value;
  for (let guard = 0; guard < 8 && out.includes("var("); guard++) {
    out = out.replace(/var\(\s*(--[\w-]+)\s*(?:,\s*((?:[^()]|\([^()]*\))*))?\)/g, (_, name: string, fallback: string | undefined) => variables.get(name) ?? fallback?.trim() ?? "");
  }
  return out;
}

function compiled(css: string, at: Context): unknown {
  const style = canonicalizeIntrinsicStyle(cssStyle(css, at as never) as never) as Record<string, unknown>;
  const folded = foldVariants(style, lightTheme, { viewportWidth: at.width, viewportHeight: at.height, usedViewport() {} });
  return JSON.parse(JSON.stringify(resolveThemeStyle(folded as never, lightTheme)));
}

const cases: Case[] = [];
for (const [id, css, at = context] of VALUES) cases.push({ id: `values:${id}`, kind: "css", css, context: at });

const viewport = { width: VIEWPORT.width, height: VIEWPORT.height, fontSize: 16 };
for (const item of [...CASES, ...VISUAL_CASES]) {
  const css = `${BASE_CSS}\n${"maxMeanDelta" in item || VISUAL_CASES.includes(item as never) ? VISUAL_CSS : ""}\n${item.css}`;
  const rules = parseCss(css).filter(rule => rule.selector && rule.declarations.length);
  const variables = new Map<string, string>();
  for (const rule of rules) for (const [name, value] of rule.declarations) if (name.startsWith("--")) variables.set(name, value);
  const seen = new Map<string, number>();
  for (const rule of rules) {
    const declarations = rule.declarations.filter(([name]) => !name.startsWith("--")).map(([name, value]) => `${name}: ${substitute(value, variables)}`);
    if (!declarations.length) continue;
    const base = `parity:${slug(item.name)}:${rule.selector}${rule.media ? ` @media ${rule.media.join(" and ")}` : ""}`;
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    cases.push({ id: count ? `${base}#${count + 1}` : base, kind: "css", css: declarations.join("; "), context: viewport });
  }
}

/** Values that exercise the theme for each kind of key. */
function samples(name: string, kind: string): unknown[] {
  switch (kind) {
    case "color": return ["red", "var(--primary)", "var(--ring)/50", "rgb(0 0 0 / 50%)", "#ABC", "#12345678", "AccentColor", "transparent", "oklch(62.8% 0.2577 29.23)"];
    case "paint": return ["#123456", "var(--muted)", "linear-gradient(90deg, red, var(--primary))", "radial-gradient(circle at top, red, transparent 60%)", { type: "linear", angle: 45, stops: ["var(--primary)", { color: "red", offset: 0.5 }] }, ...(name === "foreground" ? ["currentColor"] : [])];
    case "shadow": return name === "textShadow"
      ? ["1px 2px 4px var(--ring)", { x: 1, y: 2, color: "var(--primary)" }]
      : ["0 1px 2px red, inset 0 0 0 1px var(--border)", { x: 0, y: 4, color: "var(--ring)" }, [{ x: 1, y: 1, blur: 2, color: "rgb(0 0 0 / 25%)" }]];
    case "transform": return ["translateY(-2px) scale(1.02)", { x: 1, rotate: 45 }];
    case "number": return [name === "backdropBlur" ? 12 : 1.5];
    case "length": return [4, "50%", "auto", "10vw"];
    case "enum": return [STYLE_ENUMS[name as keyof typeof STYLE_ENUMS]![0]];
    case "bool": return [true];
    case "string": return name === "backdropFilter" ? ["blur(8px) saturate(1.6)", "brightness(2) blur(4px) grayscale(1)"] : ["Inter, sans-serif"];
    case "insets": case "paddings": case "margins": return [4, { top: 1, left: 2 }];
    case "radius": return [6, { topLeft: 2, bottomRight: 4 }];
    case "array": return name === "backgroundLayers" ? [["linear-gradient(red, blue)", "var(--primary)"]] : [[1, 0, 0, 1, 0, 0]];
    case "object":
      if (name === "borderColors") return [{ top: "red", left: "var(--border)" }];
      if (name === "glass") return [{ blur: 12, saturate: 1.6 }];
      if (name === "transition") return [{ opacity: { duration: 200, easing: "easeOut" } }];
      if (name === "animation") return [{ from: { background: "red", opacity: 0 }, to: { background: "var(--primary)" }, duration: 300 }];
      return [{}];
    case "mixed":
      if (name === "filter") return ["blur(4px)", "drop-shadow(0 1px 2px var(--ring))", "grayscale(1) blur(2px)", { blur: 3 }];
      if (name === "lineHeight") return [1.5, "20px"];
      if (name === "wrap") return [true, "reverse"];
      return ["auto", 2];
    case "state": return [{ background: "var(--muted)", boxShadow: "0 0 0 1px red", foreground: "blue" }];
    case "style": return [{ background: "var(--muted)", padding: 4 }];
    default: return [];
  }
}

for (const [name, kind] of Object.entries(STYLE_KEY_KINDS)) {
  samples(name, kind).forEach((sample, index) => cases.push({ id: `theme:${name}#${index + 1}`, kind: "theme", style: { [name]: sample } }));
}
// Several keys in one style: a comma list of gradients in `background`, a backdrop blur with its filter.
cases.push({ id: "theme:background-layers-list", kind: "theme", style: { background: "linear-gradient(red, blue), radial-gradient(circle, #fff, #000)", backgroundLayers: ["var(--ring)"] } });
cases.push({ id: "theme:backdrop-blur-and-filter", kind: "theme", style: { backdropBlur: 10, backdropFilter: "saturate(2)" } });
cases.push({ id: "theme:glass-over-backdrop", kind: "theme", style: { backdropFilter: "blur(8px)", glass: { blur: 2, refraction: 4 } } });

/** Text every key takes, a few names no key has, and what each kind of key is strict about (`acceptsStyleValue`). */
const ACCEPT_TEXT = ["red", "bogus", "", "none", "currentColor", "AccentColor", "var(--primary)", "linear-gradient(red, blue)", "0 1px 2px red", "blur(4px)", "translateY(2px)", "rgb(from red r g b)"];
const ACCEPT_NAMES = ["color", "accentColor", "trackColor", "fooColor", "foo"];
const layers = (count: number) => Array.from({ length: count }, (_, index) => `0 ${index}px 2px red`).join(", ");
const ACCEPT_CASES: [key: string, value: string][] = [
  ...["#abc", "#abcd", "#abcde", "RED", "transparent", "rgb(1 2 3)", "rgb(1, 2, 3)", "rgb(1 2, 3)", "rgb(none 2 3)", "rgb(1, none, 3)", "hsl(120 50 50)",
    "hsl(120, 50, 50)", "rgb(calc(50%) 0 0)", "rgb(calc(1+2) 0 0)", "/**/red", "rgb(1 2 3", "rgb(1 2 3))", "color-mix(red, blue)",
    "color-mix(in srgb, red, blue, green)", "color-mix(in srgb, red 0%, blue 0%)", "rgb(from currentcolor r g b)", "light-dark(red, blue)",
    "oklch(0.7 0.4 200)", "color(display-p3 1 0 0)", "Canvas", "ButtonFace", "InactiveCaptionText", "currentcolor", "var(--nope)",
    "var(--primary)/50"].map(value => ["color", value] as [string, string]),
  ["background", "linear-gradient(in oklab, red, blue)"], ["background", "linear-gradient(red, blue), radial-gradient(circle, #fff, #000)"],
  ["background", "linear-gradient(red, blue), red"], ["background", "linear-gradient(red, bogus)"], ["background", "red linear-gradient(red, blue)"],
  ["background", "linear-gradient(currentcolor, red)"], ["background", "conic-gradient(red, blue)"], ["background", "url(a.png)"],
  ["foreground", "linear-gradient(red, blue)"],
  ["boxShadow", "inset 0 1px 2px rgba(0,0,0,.2), 0 8px 24px #0003"], ["boxShadow", "0 1px"], ["boxShadow", "0"], ["boxShadow", "0 1px 2px 3px 4px red"],
  ["boxShadow", "0 1px -2px red"], ["boxShadow", layers(8)], ["boxShadow", layers(9)], ["boxShadow", "0 1px 2px Canvas"],
  ["boxShadow", "0 1px 2px currentcolor"], ["boxShadow", "0 1px 2px red blue"], ["boxShadow", "0 1px 2px color-mix(in srgb, red, blue)"],
  ["boxShadow", "0 1px 2px var(--nope)"], ["boxShadow", "0 1px 2px rgb(from currentcolor r g b)"], ["color", "color-mix(in srgb, var(--nope), red)"],
  ["color", "color-mix(in srgb, Canvas, red)"], ["filter", "drop-shadow(0 1px color-mix(in srgb, currentcolor, red))"],
  ["background", "linear-gradient(red, color-mix(in srgb, currentcolor, red))"], ["background", "linear-gradient(red, var(--nope))"],
  ["textShadow", "1px 2px #0006"], ["textShadow", "1px 2px 200px red"], ["textShadow", "1px 2px 201px red"], ["textShadow", "1px 2px red, 0 0 blue"],
  ["thumbShadow", "0 1px 2px Canvas"],
  ["filter", "drop-shadow(0 1px 2px red) blur(2px)"], ["filter", "drop-shadow(0 1px currentcolor)"], ["filter", "drop-shadow(0 1px bogus)"],
  ["filter", "drop-shadow(0)"], ["filter", "hue-rotate(90deg) saturate(150%)"], ["filter", "saturate(-1)"], ["filter", "url(#f)"], ["filter", "blur(4)"],
  ["filter", "brightness()"],
  ["backdropFilter", "blur(8px) saturate(1.6)"], ["backdropFilter", "drop-shadow(0 1px red)"], ["backdropFilter", "sepia(2) blur(2rem)"],
  ["transform", "translateY(-2px) scale(1.02)"], ["transform", "scale(0)"], ["transform", "translate(10%, 2px)"], ["transform", "translateX(2rem)"],
  ["transform", "matrix(1, 0, 0, 1, 0, 0)"], ["transform", "bogus(1)"], ["transform", "scale(2) translateX(10px)"], ["transform", "scale(2, 3) translate(10%, 2px)"],
  ["transform", "rotate(45deg)"], ["transform", "translateX(2em)"], ["boxShadow", "0 1em 2px red"],
  ["maskImage", "linear-gradient(black, transparent)"], ["maskImage", "url(m.png)"], ["maskImage", "linear-gradient(black, bogus)"],
  ["borderStyle", "dashed"], ["borderStyle", "Dashed"], ["display", "inline"], ["scrollbarColor", "red blue"],
];
const accepted = new Set<string>();
const accept = (key: string, value: string) => {
  const id = `accepts:${key}=${value}`;
  if (!accepted.has(id)) cases.push({ id, kind: "accepts", key, value });
  accepted.add(id);
};
for (const name of [...Object.keys(STYLE_KEY_KINDS), ...ACCEPT_NAMES]) {
  for (const value of [...ACCEPT_TEXT, ...(STYLE_ENUMS[name as keyof typeof STYLE_ENUMS]?.slice(0, 1) ?? [])]) accept(name, value);
}
for (const [key, value] of ACCEPT_CASES) accept(key, value);

/** Styles `@supports` asks about (`acceptsStyle`): every enum key with a keyword and with none of its own. */
const SUPPORT_CASES: Record<string, unknown>[] = [
  {}, { display: "flex" }, { padding: 4, hover: { background: "red" } }, { accentColor: "red" }, { fooBar: 1 }, { cursor: "pointer", userSelect: "none" },
  { textDecoration: "underline", position: "fixed" },
  ...Object.entries(STYLE_ENUMS).flatMap(([name, values]) => [{ [name]: values[0] }, { [name]: "bogus" }]),
];
SUPPORT_CASES.forEach((style, index) => cases.push({ id: `supports#${index + 1}:${JSON.stringify(style)}`, kind: "supports", style }));

for (const [id, classes] of CLASS_CASES) cases.push({ id: `classes:${id}`, kind: "classes", classes });

/** Windows, places, directions and themes the fold cases run in: each variant applies in one and not in another. */
const FOLDS: [name: string, fold: Fold][] = [
  ["tablet-first-ltr-light", { width: 800, height: 600, position: { index: 0, count: 3 }, rtl: false, dark: false }],
  ["wide-portrait-last-rtl-dark", { width: 1300, height: 1500, position: { index: 1, count: 2 }, rtl: true, dark: true }],
  ["phone-unplaced-rtl-light", { width: 500, height: 400, rtl: true, dark: false }],
];
for (const classes of FOLD_CASES) {
  for (const [name, fold] of FOLDS) cases.push({ id: `fold:${classes}@${name}`, kind: "fold", classes, fold });
}

for (const item of cases) {
  try {
    if (item.kind === "css") item.expected = compiled(item.css, item.context);
    else if (item.kind === "theme") item.expected = JSON.parse(JSON.stringify(resolveThemeStyle(item.style as never, lightTheme)));
    else if (item.kind === "classes") item.expected = JSON.parse(JSON.stringify(resolveThemeStyle(tw(item.classes), lightTheme)));
    else if (item.kind === "accepts") item.expected = acceptsStyleValue(item.key, item.value);
    else if (item.kind === "supports") item.expected = acceptsStyle(item.style);
    else {
      const { width, height, position, rtl, dark } = item.fold;
      const theme = dark ? darkTheme : lightTheme;
      const folded = foldVariants(tw(item.classes) as Record<string, unknown>, theme, {
        position, viewportWidth: width, viewportHeight: height, usedViewport() {}, usedPosition() {}, direction: rtl ? "rtl" : undefined,
      });
      item.expected = JSON.parse(JSON.stringify(resolveThemeStyle(folded as never, theme)));
    }
  } catch (error) {
    item.error = String((error as Error).message ?? error);
  }
}
process.stdout.write(JSON.stringify(cases));
