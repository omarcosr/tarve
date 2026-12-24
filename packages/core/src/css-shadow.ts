import type { BoxShadow, ConicGradient, ConicGradientStop, Gradient, GradientCentre, GradientLength, GradientSide, GradientStop, RadialExtent, SystemColors, TextShadow, Transform } from "./protocol";
import { gradientMixer, hslToRgb, interpolation, modernColor, rgbaHex, splitTopLevel, stopColor, type Color, type ColorTheme, type Interpolation, type Rgba } from "./css-color";

/** Every CSS named colour, packed as "name hex …" and expanded once. */
const NAMED: Record<string, string> = Object.fromEntries(
  "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32 transparent 00000000"
    .split(" ")
    .flatMap((word, index, words) => (index % 2 === 0 ? [[word, `#${words[index + 1]}`]] : [])),
);

/** CSS system colours by lowercase name; the theme resolves them (theme.ts `systemColor`). */
export const SYSTEM_COLOR_NAMES: ReadonlyMap<string, "accentColor" | "accentColorText" | keyof SystemColors> = new Map(([
  "accentColor", "accentColorText", "canvas", "canvasText", "highlight", "highlightText", "buttonFace", "buttonText", "grayText", "linkText",
] as const).map(name => [name.toLowerCase(), name]));

function hex2(value: number): string {
  return Math.round(Math.min(255, Math.max(0, value))).toString(16).padStart(2, "0");
}

function channel(token: string, scale: number): number {
  const value = token.endsWith("%") ? Number(token.slice(0, -1)) / 100 * scale : Number(token);
  if (!Number.isFinite(value)) throw new TypeError(`Invalid colour channel: ${token}`);
  return value;
}

function alpha(token: string | undefined): number {
  if (token === undefined) return 1;
  return Math.min(1, Math.max(0, channel(token, 1)));
}

/**
 * CSS colour → "#rrggbbaa". Hex, rgb()/rgba(), hsl()/hsla(), names, lab(), lch(), oklab(), oklch(), hwb(),
 * color(), relative colours, color-mix() and light-dark() are converted; theme tokens (`var(--…)`) and system colours (`AccentColor`) pass through
 * for theme resolution. `theme` resolves the ones inside a function and picks the side of light-dark().
 */
export function cssColor(value: string, theme?: ColorTheme): string {
  const input = value.trim().toLowerCase();
  if (input.startsWith("var(")) return value.trim();
  if (Object.hasOwn(NAMED, input)) return NAMED[input]!;
  if (SYSTEM_COLOR_NAMES.has(input)) return value.trim();
  if (/^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/.test(input)) {
    const digits = input.slice(1);
    return digits.length <= 4 ? `#${[...digits].map(d => d + d).join("")}` : input;
  }
  const fn = input.match(/^(rgba?|hsla?)\((.*)\)$/);
  const [body, slash] = fn ? fn[2]!.split("/").map(part => part.trim()) : [];
  const parts = body?.split(/[\s,]+/).filter(Boolean);
  if (!fn || !parts || parts[0] === "from") {
    const modern = modernColor(input, cssColor, theme);
    if (modern === undefined) throw new TypeError(`Unsupported colour: ${value}`);
    return modern;
  }
  const a = alpha(slash ?? parts[3]);
  if (parts.length < 3) throw new TypeError(`Unsupported colour: ${value}`);
  if (fn[1]!.startsWith("hsl")) {
    const [r, g, b] = hslToRgb(angle(parts[0]!) ?? channel(parts[0]!, 1), channel(parts[1]!, 1), channel(parts[2]!, 1));
    return `#${hex2(r * 255)}${hex2(g * 255)}${hex2(b * 255)}${hex2(a * 255)}`;
  }
  const r = channel(parts[0]!, 255), g = channel(parts[1]!, 255), b = channel(parts[2]!, 255);
  return `#${hex2(r)}${hex2(g)}${hex2(b)}${hex2(a * 255)}`;
}

/**
 * A length in px: `px`, or `rem` at the 16 px root size (`0 0.8rem 2rem`). `em` follows the
 * element's font size, which a style string doesn't know, so it stays an error.
 */
function length(token: string): number | undefined {
  const match = token.match(/^(-?(?:\d+\.?\d*|\.\d+))(px|rem)?$/);
  if (!match) return undefined;
  const number = Number(match[1]);
  if (match[2] === undefined && number !== 0) return undefined;
  return match[2] === "rem" ? number * 16 : number;
}

function parseLayer(layer: string, allowInset: boolean): { lengths: number[]; color: string; inset: boolean } {
  let inset = false;
  let color: string | undefined;
  const lengths: number[] = [];
  for (const token of splitTopLevel(layer, /\s/)) {
    if (token.toLowerCase() === "inset" && allowInset && !inset) { inset = true; continue; }
    const value = length(token);
    if (value !== undefined) { lengths.push(value); continue; }
    if (color !== undefined) throw new TypeError(`Unexpected token in shadow: ${token}`);
    // These read the theme, which the style compiler knows.
    color = /^(color-mix|light-dark)\(|^[a-z-]+\(\s*from\s/i.test(token) ? token : cssColor(token);
  }
  if (lengths.length < 2) throw new TypeError(`A shadow needs x and y offsets: ${layer}`);
  return { lengths, color: color ?? "#000000", inset };
}

/** CSS `box-shadow` syntax: "inset 0 1px 2px rgba(0,0,0,.2), 0 8px 24px #0003" or "none". */
export function parseBoxShadow(value: string): BoxShadow[] {
  if (value.trim().toLowerCase() === "none") return [];
  return splitTopLevel(value, /,/).map(layer => {
    const { lengths, color, inset } = parseLayer(layer, true);
    if (lengths.length > 4) throw new TypeError(`Too many lengths in box-shadow: ${layer}`);
    const [x, y, blur = 0, spread = 0] = lengths;
    if (blur < 0) throw new RangeError(`box-shadow blur must not be negative: ${layer}`);
    return { x, y, blur, spread, color, ...(inset ? { inset: true } : {}) } as BoxShadow;
  });
}

/** CSS `text-shadow` syntax for one solid shadow: "1px 2px #0006". Blur must be 0. */
export function parseTextShadow(value: string): TextShadow | undefined {
  if (value.trim().toLowerCase() === "none") return undefined;
  const layers = splitTopLevel(value, /,/);
  if (layers.length !== 1) throw new TypeError("textShadow supports a single shadow");
  const { lengths, color } = parseLayer(layers[0]!, false);
  if (lengths.length > 3) throw new TypeError(`Too many lengths in text-shadow: ${value}`);
  if ((lengths[2] ?? 0) < 0) throw new TypeError("textShadow blur must be >= 0");
  return { x: lengths[0], y: lengths[1], ...(lengths[2] ? { blur: lengths[2] } : {}), color };
}

/**
 * CSS `transform` syntax limited to translate/scale: "translateY(-2px) scale(1.02)".
 * Functions compose left to right as in CSS; "none" is the identity.
 */
export function parseTransform(value: string): Transform {
  let [x, y, xPercent, yPercent, scaleX, scaleY] = [0, 0, 0, 0, 1, 1];
  const input = value.trim();
  if (input.toLowerCase() === "none") return {};
  const pattern = /([a-zA-Z]+)\(([^)]*)\)/g;
  let consumed = "";
  for (const match of input.matchAll(pattern)) {
    consumed += match[0];
    const name = match[1]!;
    const args = match[2]!.split(/[\s,]+/).filter(Boolean);
    // A translation: px, or % of the box's own size (as in CSS).
    const shift = (token: string | undefined): [number, number] => {
      const percent = token?.match(/^(-?(?:\d+\.?\d*|\.\d+))%$/);
      if (percent) return [0, Number(percent[1])];
      const number = token === undefined ? 0 : length(token);
      if (number === undefined) throw new TypeError(`Unsupported transform length: ${token}`);
      return [number, 0];
    };
    const moveX = (token: string | undefined) => { const [px, pct] = shift(token); x += scaleX * px; xPercent += scaleX * pct; };
    const moveY = (token: string | undefined) => { const [px, pct] = shift(token); y += scaleY * px; yPercent += scaleY * pct; };
    const factor = (token: string | undefined) => {
      const number = Number(token);
      if (token === undefined || !Number.isFinite(number) || number === 0) throw new TypeError(`Invalid scale: ${token}`);
      return number;
    };
    switch (name) {
      case "translate": moveX(args[0]); moveY(args[1]); break;
      case "translateX": moveX(args[0]); break;
      case "translateY": moveY(args[0]); break;
      case "scale": { const sx = factor(args[0]); scaleX *= sx; scaleY *= args[1] === undefined ? sx : factor(args[1]); break; }
      case "scaleX": scaleX *= factor(args[0]); break;
      case "scaleY": scaleY *= factor(args[0]); break;
      default: throw new TypeError(`Unsupported transform function: ${name}() (translate and scale only)`);
    }
  }
  if (consumed.replace(/\s/g, "") !== input.replace(/\s/g, "")) throw new TypeError(`Invalid transform: ${value}`);
  return {
    ...(x !== 0 ? { x } : {}), ...(y !== 0 ? { y } : {}),
    ...(xPercent !== 0 ? { xPercent } : {}), ...(yPercent !== 0 ? { yPercent } : {}),
    ...(scaleX === scaleY ? (scaleX !== 1 ? { scale: scaleX } : {}) : { scaleX, scaleY }),
  };
}

export const GRADIENT = /^\s*(repeating-)?(linear|radial|conic)-gradient\(/i;

function angle(token: string): number | undefined {
  const match = token.match(/^(-?(?:\d+\.?\d*|\.\d+))(deg|rad|turn|grad)$/);
  if (!match) return undefined;
  const value = Number(match[1]);
  return { deg: value, rad: value * 180 / Math.PI, turn: value * 360, grad: value * 0.9 }[match[2] as "deg"];
}

const LENGTH_PERCENT = /^-?(?:\d+\.?\d*|\.\d+)(px|%)$/;

/** `N%` → fraction; `Npx` stays a px string; unitless 0 → 0. */
function position(token: string): number | `${number}px` {
  if (token === "0") return 0;
  const match = token.match(LENGTH_PERCENT);
  if (!match) throw new TypeError(`Gradient positions must be px or %: ${token}`);
  return match[1] === "%" ? Number(token.slice(0, -1)) / 100 : token as `${number}px`;
}

function parseStop(token: string): GradientStop[] {
  const [color, ...positions] = splitTopLevel(token, /\s/);
  if (!color || positions.length > 2) throw new TypeError(`Invalid colour stop: ${token}`);
  return positions.length === 0 ? [{ color }] : positions.map(value => ({ color, offset: position(value) }));
}

type Offset = NonNullable<GradientStop["offset"]>;

/** What a gradient string says past what native takes: how its colours interpolate, and its transition hints by the index of the stop after each. */
interface GradientExtras { interpolation?: Interpolation; hints?: Record<number, Offset> }

/** `parseGradient`'s result, which `normalizeGradient` makes native's. */
export type ParsedGradient = Gradient & GradientExtras;

/** The colour stops of `args`; a transition hint among them (a lone position: no colour starts with a digit, a dot or a sign) goes to `extras`. */
function stopsOf<T>(args: string[], read: (token: string) => T[], at: (token: string) => Offset, extras: GradientExtras): T[] {
  const stops: T[] = [];
  for (const arg of args) {
    const code = arg.charCodeAt(0);
    if (!((code >= 48 && code <= 57) || code === 46 || code === 45 || code === 43)) {
      for (const stop of read(arg)) stops.push(stop);
      continue;
    }
    const hints = extras.hints ??= {};
    if (stops.length === 0 || hints[stops.length] !== undefined) throw new TypeError(`A colour hint goes between two colour stops: ${arg}`);
    hints[stops.length] = at(arg);
  }
  if (extras.hints?.[stops.length] !== undefined) throw new TypeError(`A colour hint goes between two colour stops: ${extras.hints[stops.length]}`);
  return stops;
}

/** No channel of an inserted span strays further than one 8-bit level from the exact colour (premultiplied, at its quarter points). */
const TOLERANCE = 1 / 255;
/** The GPU ramp holds 512 samples for a whole gradient: a span is never split below this share of its segment. */
const SHORTEST = 1 / 512;

interface Stop { color: string; offset?: Offset }

/** Whether `exact` strays from what native paints at `share` from `a` to `b`: premultiplied, as CSS. */
function strays(exact: Rgba, a: Rgba, b: Rgba, share: number): boolean {
  if (Math.abs(a[3] * (1 - share) + b[3] * share - exact[3]) > TOLERANCE) return true;
  for (let index = 0; index < 3; index++) {
    if (Math.abs(a[index]! * a[3] * (1 - share) + b[index]! * b[3] * share - exact[index]! * exact[3]) > TOLERANCE) return true;
  }
  return false;
}

/**
 * Adds to `out` the shares within (`t0`, `t1`) where `curve` needs a stop, in order, `middle` being the colour
 * half-way; no span gets shorter than `shortest`.
 */
function split(curve: (share: number) => Rgba, t0: number, c0: Rgba, t1: number, c1: Rgba, middle: Rgba, shortest: number, out: [number, Rgba][]): void {
  const width = t1 - t0;
  if (width / 2 < shortest) return;
  const quarter = curve(t0 + width / 4), threeQuarters = curve(t0 + width * 3 / 4);
  if (!strays(middle, c0, c1, 0.5) && !strays(quarter, c0, c1, 0.25) && !strays(threeQuarters, c0, c1, 0.75)) return;
  split(curve, t0, c0, t0 + width / 2, middle, quarter, shortest, out);
  out.push([t0 + width / 2, middle]);
  split(curve, t0 + width / 2, middle, t1, c1, threeQuarters, shortest, out);
}

/** What each segment of the latest gradients came to: a script or animation that turns one keeps its colours. */
const segments = new Map<string, Segment>();
interface Segment { first: Rgba; last: Rgba; points: readonly [number, Rgba][] }
const evenSegments = new Map<string, Rgba[]>();
const colorKey = ({ space, at, alpha }: Color) => `${space} ${at.join()} ${alpha}`;
const segmentKey = (a: Color, b: Color, method: Interpolation | undefined) => `${colorKey(a)}|${colorKey(b)}|${method?.space} ${method?.hue}`;
/** The stops between `a` and `b`, the colour half-way at `share`; no span shorter than `shortest`. */
function segmentStops(a: Color, b: Color, method: Interpolation | undefined, share: number, shortest: number): Segment {
  const key = `${segmentKey(a, b, method)}|${share}|${shortest}`;
  let segment = segments.get(key);
  if (!segment) {
    const mix = gradientMixer(a, b, method), exponent = Math.log(0.5) / Math.log(share);
    const curve = (t: number) => mix(t ** exponent);
    const points: [number, Rgba][] = [];
    segment = { first: mix(0), last: mix(1), points };
    if (share > 0 && share < 1) split(curve, 0, segment.first, 1, segment.last, curve(0.5), shortest, points);
    if (segments.size >= 256) segments.clear();
    segments.set(key, segment);
  }
  return segment;
}

/**
 * The shortest span, in px, of a repeating gradient placed in px. Native draws every period over the box and
 * paints a flat colour past 20,000 stops, eight for each span whose alpha changes, or 4,096 for a radial one:
 * these keep within it across a 4K box.
 */
const finestRepeat = (radial: boolean, fades: boolean) => radial || fades ? 2 : 1;
/** The most spans of a segment whose length only the box tells. */
const MOST_SPANS = 32;

/** The colours at the ends of the fewest equal spans, doubling, that keep `curve` within the tolerance. */
function evenSpans(curve: (share: number) => Rgba): Rgba[] {
  // Each span's quarter points: doubling the spans keeps every colour already taken.
  let points = [0, 0.25, 0.5, 0.75, 1].map(curve);
  for (let spans = 1; ; spans *= 2) {
    let fits = true;
    for (let span = 0; fits && span < spans; span++) {
      const [c0, c1] = [points[4 * span]!, points[4 * span + 4]!];
      fits = !strays(points[4 * span + 1]!, c0, c1, 0.25) && !strays(points[4 * span + 2]!, c0, c1, 0.5) && !strays(points[4 * span + 3]!, c0, c1, 0.75);
    }
    if (fits) return points.filter((_, index) => index % 4 === 0);
    if (spans * 2 >= MOST_SPANS) return points.filter((_, index) => index % 2 === 0);
    const previous = points;
    points = Array.from({ length: 8 * spans + 1 }, (_, index) => index % 2 === 0 ? previous[index / 2]! : curve(index / (8 * spans)));
  }
}

/**
 * The stops' and hints' positions after CSS's fix-up (ends at 0 and 100%, none going back, the rest
 * spread evenly), in one unit: fractions, or px when every position is (the last one given).
 * Undefined when the units mix, which only the box resolves.
 */
function fixedPositions(stops: Stop[], hints: Record<number, Offset>): { at: number[]; hintAt: (number | undefined)[]; px: boolean } | undefined {
  const given = [...stops.map(stop => stop.offset), ...Object.values(hints)];
  const px = given.some(offset => typeof offset === "string");
  if (px && (stops.at(-1)!.offset === undefined || given.some(offset => typeof offset === "number" && offset !== 0))) return undefined;
  const value = (offset: Offset | undefined) => offset === undefined || typeof offset === "number" ? offset : Number.parseFloat(offset);
  const at = stops.map(stop => value(stop.offset));
  const hintAt = stops.map((_, index) => value(hints[index]));
  at[0] ??= 0;
  at[at.length - 1] ??= 1;
  let largest = -Infinity;
  for (let index = 0; index < at.length; index++) {
    if (hintAt[index] !== undefined) hintAt[index] = largest = Math.max(largest, hintAt[index]!);
    if (at[index] !== undefined) at[index] = largest = Math.max(largest, at[index]!);
  }
  for (let index = 1; index < at.length; index++) {
    if (at[index] !== undefined) continue;
    let end = index;
    while (at[end] === undefined) end++;
    const start = at[index - 1]!, step = (at[end]! - start) / (end - index + 1);
    for (let fill = index; fill < end; fill++) at[fill] = start + step * (fill - index + 1);
    index = end;
  }
  return { at: at as number[], hintAt, px };
}

/** `rgba` as hex: `hex` itself when that is the same colour. */
function hexOf(rgba: Rgba, hex: string): string {
  const exact = rgbaHex(rgba);
  return exact === (hex.length === 7 ? hex + "ff" : hex) ? hex : exact;
}

/**
 * Stops (hex colours) that native, interpolating premultiplied sRGB, paints as CSS paints `colors` by
 * `method` and the transition hints: each segment gets the stops its curve needs to stay within the tolerance.
 */
function interpolatedStops(stops: Stop[], colors: Color[], hints: Record<number, Offset>, method: Interpolation | undefined, repeats: "linear" | "radial" | undefined): Stop[] {
  const fixed = fixedPositions(stops, hints);
  if (!fixed) {
    if (Object.keys(hints).length > 0) throw new TypeError("Colour hints need the gradient's positions in one unit, px or %");
    const curves = stops.slice(1).map((_, index) => gradientMixer(colors[index]!, colors[index + 1]!, method));
    const ends = curves.map((curve, index) => {
      const key = segmentKey(colors[index]!, colors[index + 1]!, method);
      let spans = evenSegments.get(key);
      if (!spans) {
        if (evenSegments.size >= 256) evenSegments.clear();
        evenSegments.set(key, spans = evenSpans(curve));
      }
      return spans;
    });
    // Stops without a position spread evenly between those with one: the segments of each such run take as many, which keeps the given ones in place.
    for (let start = 0, end = 1; end < stops.length; end++) {
      if (stops[end]!.offset === undefined && end < stops.length - 1) continue;
      const spans = Math.max(...ends.slice(start, end).map(colours => colours.length - 1));
      for (let index = start; index < end; index++) {
        if (ends[index]!.length - 1 < spans) ends[index] = Array.from({ length: spans + 1 }, (_, step) => curves[index]!(step / spans));
      }
      start = end;
    }
    return stops.flatMap((stop, index) => {
      const before = ends[index - 1], after = ends[index];
      const inner = before?.slice(1, -1).map(rgba => ({ color: rgbaHex(rgba) })) ?? [];
      // A component one stop lacks is its neighbour's, so its colour can differ on either side of it.
      const sides = [before?.at(-1), after?.[0]].filter(rgba => rgba !== undefined).map(rgba => hexOf(rgba, stop.color));
      return [...inner, ...(sides[0] === sides[1] || stop.offset === undefined ? sides.slice(0, 1) : sides).map(color => ({ ...stop, color }))];
    });
  }
  const { at, hintAt, px } = fixed;
  const offset = (value: number): Offset => px ? `${value}px` : value;
  const finest = repeats ? finestRepeat(repeats === "radial", colors.some(color => color.alpha !== colors[0]!.alpha)) : 1;
  const out: Stop[] = [{ color: stops[0]!.color, offset: offset(at[0]!) }];
  for (let index = 1; index < stops.length; index++) {
    const start = at[index - 1]!, end = at[index]!, hint = hintAt[index];
    let { color } = stops[index]!;
    if (end > start && (hint !== undefined || method !== undefined)) {
      const share = hint === undefined ? 0.5 : (hint - start) / (end - start);
      // Pixels show no curve finer than a stop per px.
      const segment = segmentStops(colors[index - 1]!, colors[index]!, method, share, px ? Math.max(SHORTEST, finest / (end - start)) : SHORTEST);
      // A component one stop lacks is the other's, so its colour can differ on either side of it.
      const previous = out.at(-1)!, first = hexOf(segment.first, previous.color);
      color = hexOf(segment.last, color);
      if (index === 1) previous.color = first;
      else if (first !== previous.color) out.push({ color: first, offset: offset(start) });
      if (share <= 0) out.push({ color, offset: offset(start) });
      else if (share >= 1) out.push({ color: first, offset: offset(end) });
      else {
        for (const [t, rgba] of segment.points) out.push({ color: rgbaHex(rgba), offset: offset(start + t * (end - start)) });
      }
    }
    out.push({ color, offset: offset(end) });
  }
  return out;
}

type Coordinate = number | `${number}px`;

/** CSS <position> for radial centres: 1–2 values (keywords, %, px) or 3–4 with edge offsets. */
function centre(tokens: string[]): GradientCentre {
  const invalid = () => new TypeError(`Invalid radial-gradient position: at ${tokens.join(" ")}`);
  const HORIZONTAL = /^(left|right)$/;
  const VERTICAL = /^(top|bottom)$/;
  const KEYWORD = /^(left|right|top|bottom|center)$/;
  const edge = (keyword: string): number => (keyword === "left" || keyword === "top" ? 0 : keyword === "center" ? 0.5 : 1);
  const result: GradientCentre = {};
  if (tokens.length === 0 || tokens.length > 4) throw invalid();
  if (tokens.length <= 2) {
    const loose: Coordinate[] = [];
    for (const token of tokens) {
      if (HORIZONTAL.test(token)) { if (result.x !== undefined) throw invalid(); result.x = edge(token); }
      else if (VERTICAL.test(token)) { if (result.y !== undefined) throw invalid(); result.y = edge(token); }
      else if (token === "center") loose.push(0.5);
      else loose.push(position(token));
    }
    if (tokens.length === 2 && loose.length === 2) return { x: loose[0]!, y: loose[1]! };
    if (tokens.length === 2 && loose.length === 1 && !KEYWORD.test(tokens[1]!) && result.y !== undefined) throw invalid();
    result.x ??= loose.shift() ?? 0.5;
    result.y ??= loose.shift() ?? 0.5;
    return result;
  }
  let index = 0;
  while (index < tokens.length) {
    const keyword = tokens[index]!;
    if (!KEYWORD.test(keyword)) throw invalid();
    const next = tokens[index + 1];
    const offset = next !== undefined && !KEYWORD.test(next) ? position(next) : undefined;
    index += offset === undefined ? 1 : 2;
    if (keyword === "center") {
      if (offset !== undefined) throw invalid();
      if (result.x === undefined) result.x = 0.5;
      else if (result.y === undefined) result.y = 0.5;
      else throw invalid();
      continue;
    }
    const axis = HORIZONTAL.test(keyword) ? "x" : "y";
    if (result[axis] !== undefined) throw invalid();
    const fromEnd = keyword === "right" || keyword === "bottom";
    if (offset === undefined) result[axis] = edge(keyword);
    else if (typeof offset === "number") result[axis] = fromEnd ? 1 - offset : offset;
    else {
      result[axis] = offset;
      if (fromEnd) {
        if (axis === "x") result.xEdge = "right";
        else result.yEdge = "bottom";
      }
    }
  }
  result.x ??= 0.5;
  result.y ??= 0.5;
  return result;
}

const EXTENT = /^(closest|farthest)-(side|corner)$/;

/** A conic stop position: an angle or `N%` → fraction of a turn; unitless 0 → 0. */
function turn(token: string): number {
  if (token === "0") return 0;
  if (/^-?(?:\d+\.?\d*|\.\d+)%$/.test(token)) return Number(token.slice(0, -1)) / 100;
  const degrees = angle(token);
  if (degrees === undefined) throw new TypeError(`Conic gradient positions must be angles or %: ${token}`);
  return degrees / 360;
}

function parseConicStop(token: string): ConicGradientStop[] {
  const [color, ...positions] = splitTopLevel(token, /\s/);
  if (!color || positions.length > 2) throw new TypeError(`Invalid colour stop: ${token}`);
  return positions.length === 0 ? [{ color }] : positions.map(value => ({ color, offset: turn(value) }));
}

/** `[from <angle>] [at <position>]`, the optional first argument of `conic-gradient()`. */
function conicHeader(words: string[]): Pick<ConicGradient, "from" | "at"> | undefined {
  if (words[0] !== "from" && words[0] !== "at") return undefined;
  const at = words.indexOf("at");
  const before = at < 0 ? words : words.slice(0, at);
  const header: Pick<ConicGradient, "from" | "at"> = {};
  if (before.length > 0) {
    const degrees = before.length === 2 && before[0] === "from" ? (before[1] === "0" ? 0 : angle(before[1]!)) : undefined;
    if (degrees === undefined) throw new TypeError(`Invalid conic-gradient angle: ${words.join(" ")}`);
    if (degrees !== 0) header.from = degrees;
  }
  if (at >= 0) header.at = centre(words.slice(at + 1));
  return header;
}

/** CSS `linear-gradient(…)` / `radial-gradient(…)` and their `repeating-` forms → gradient object. */
export function parseGradient(value: string): ParsedGradient {
  const extras: GradientExtras = {};
  const gradient = gradientOf(value, extras);
  return extras.interpolation || extras.hints ? { ...gradient, ...extras } : gradient;
}

function gradientOf(value: string, extras: GradientExtras): Gradient {
  const match = value.trim().match(/^(repeating-)?(linear|radial|conic)-gradient\(([\s\S]*)\)$/i);
  if (!match) throw new TypeError(`Unsupported gradient: ${value}`);
  const repeating = match[1] ? { repeating: true } : {};
  let args = splitTopLevel(match[3]!, /,/);
  let first = splitTopLevel((args[0] ?? "").toLowerCase(), /\s/);
  const method = first.indexOf("in");
  if (method >= 0) {
    // `in <space> [<how> hue]` starts or ends the first argument.
    const end = first[method + 3] === "hue" ? method + 4 : method + 2;
    const read = end <= first.length && (method === 0 || end === first.length) ? interpolation(first.slice(method, end).join(" ")) : undefined;
    if (!read) throw new TypeError(`Invalid colour interpolation: ${args[0]}`);
    extras.interpolation = read;
    first = [...first.slice(0, method), ...first.slice(end)];
    if (first.length === 0) args = args.slice(1);
  }
  if (match[2]!.toLowerCase() === "conic") {
    const header = conicHeader(first);
    return { type: "conic", ...header, ...repeating, stops: stopsOf(header ? args.slice(1) : args, parseConicStop, turn, extras) };
  }
  if (match[2]!.toLowerCase() === "linear") {
    const degrees = first.length === 1 ? angle(first[0]!) : undefined;
    if (degrees !== undefined) return { type: "linear", angle: degrees, ...repeating, stops: stopsOf(args.slice(1), parseStop, position, extras) };
    if (first[0] === "to") {
      const sides = first.slice(1).sort((a, b) => Number(a === "left" || a === "right") - Number(b === "left" || b === "right"));
      const valid = sides.length >= 1 && sides.length <= 2 && sides.every(side => /^(top|bottom|left|right)$/.test(side))
        && new Set(sides.map(side => side === "top" || side === "bottom")).size === sides.length;
      if (!valid) throw new TypeError(`Invalid gradient direction: ${args[0]}`);
      return { type: "linear", to: sides.join(" ") as GradientSide, ...repeating, stops: stopsOf(args.slice(1), parseStop, position, extras) };
    }
    return { type: "linear", ...repeating, stops: stopsOf(args, parseStop, position, extras) };
  }
  const header = first.some(word => /^(circle|ellipse|at)$/.test(word) || EXTENT.test(word) || LENGTH_PERCENT.test(word));
  if (!header) return { type: "radial", ...repeating, stops: stopsOf(args, parseStop, position, extras) };
  const at = first.indexOf("at");
  let shape: "circle" | "ellipse" | undefined;
  let extent: RadialExtent | undefined;
  const lengths: GradientLength[] = [];
  for (const word of at < 0 ? first : first.slice(0, at)) {
    if (word === "circle" || word === "ellipse") shape = word;
    else if (EXTENT.test(word)) extent = word as RadialExtent;
    else if (LENGTH_PERCENT.test(word)) lengths.push(word as GradientLength);
    else throw new TypeError(`Unsupported radial-gradient size: ${word}`);
  }
  if (extent && lengths.length) throw new TypeError(`A radial gradient takes an extent keyword or lengths, not both: ${args[0]}`);
  if (lengths.length > 2) throw new TypeError(`Too many radial-gradient sizes: ${args[0]}`);
  shape ??= lengths.length === 1 ? "circle" : lengths.length === 2 ? "ellipse" : undefined;
  if (shape === "circle" && (lengths.length > 1 || lengths.some(length => String(length).endsWith("%")))) {
    throw new TypeError(`A circle takes one px radius: ${args[0]}`);
  }
  if (shape === "ellipse" && lengths.length === 1) throw new TypeError(`An ellipse takes two radii: ${args[0]}`);
  const size = extent ?? (lengths.length === 1 ? lengths[0] : lengths.length === 2 ? [lengths[0]!, lengths[1]!] as const : undefined);
  return {
    type: "radial",
    ...(shape ? { shape } : {}),
    ...(size ? { size } : {}),
    ...(at >= 0 ? { at: centre(first.slice(at + 1)) } : {}),
    ...repeating,
    stops: stopsOf(args.slice(1), parseStop, position, extras),
  };
}

/**
 * Resolves stop colours and converts `N%` offsets to fractions; px and omitted offsets resolve natively.
 * An interpolation method or transition hints become the sRGB stops that paint them.
 */
export function normalizeGradient(gradient: ParsedGradient, colour: (value: string) => string): Gradient {
  if (gradient.stops.length === 0) throw new TypeError("A gradient needs at least one colour stop");
  const conic = gradient.type === "conic";
  const stops = gradient.stops.map(stop => {
    const { color, offset } = typeof stop === "string" ? { color: stop, offset: undefined } : stop;
    let resolved: GradientStop["offset"] = offset as GradientStop["offset"];
    if (typeof offset === "string") {
      resolved = conic ? turn(offset.trim()) : position(offset.trim());
    } else if (offset !== undefined && !Number.isFinite(offset)) {
      throw new TypeError(`Invalid gradient offset: ${offset}`);
    }
    return resolved === undefined ? { color: colour(color) } : { color: colour(color), offset: resolved };
  });
  if (gradient.interpolation === undefined && gradient.hints === undefined) {
    return { ...gradient, stops: stops.length === 1 ? [stops[0]!, { color: stops[0]!.color }] : stops } as Gradient;
  }
  const { interpolation: method, hints, ...plain } = gradient;
  const colors = gradient.stops.map(stop => stopColor(typeof stop === "string" ? stop : stop.color, colour));
  if (stops.length === 1) {
    stops.push({ color: stops[0]!.color });
    colors.push(colors[0]!);
  }
  return { ...plain, stops: interpolatedStops(stops, colors, hints ?? {}, method, plain.repeating && plain.type !== "conic" ? plain.type : undefined) } as Gradient;
}
