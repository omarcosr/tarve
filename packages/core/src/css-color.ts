/**
 * The CSS colour functions past `rgb()` and `hsl()`: `lab()`, `lch()`, `oklab()`, `oklch()`, `hwb()`, `color()`,
 * the relative forms of these and of `rgb()`/`hsl()`, `color-mix()` and `light-dark()`.
 */

type Triple = [number, number, number];
/** Straight sRGB and alpha, each 0..1. */
export type Rgba = [number, number, number, number];

/** A colour's components in `space`; NaN is a missing one (`none`, the hue of a grey). */
export interface Color { space: SpaceName; at: Triple; alpha: number }

/** What a colour function reads from the theme it is painted in. */
export interface ColorTheme {
  /** A theme token or system colour as the colour it stands for; anything else unchanged. */
  resolve(value: string): string;
  /** Which side of `light-dark()` applies. */
  dark(): boolean;
}

/** Splits at `separator` outside parentheses; empty parts are dropped. */
export function splitTopLevel(value: string, separator: RegExp): string[] {
  const parts: string[] = [];
  let depth = 0, start = 0;
  for (let index = 0; index <= value.length; index++) {
    if (index < value.length) {
      const code = value.charCodeAt(index);
      if (code === 40) depth++;
      else if (code === 41) depth--;
      // Letters and digits, nearly every character, separate nothing.
      if (depth !== 0 || (code > 44 && code < 128) || !separator.test(value[index]!)) continue;
    }
    const part = value.slice(start, index).trim();
    if (part) parts.push(part);
    start = index + 1;
  }
  return parts;
}

/** Hue in degrees, saturation and lightness in 0..1 → sRGB in 0..1. */
export function hslToRgb(h: number, s: number, l: number): Triple {
  const hue = ((h % 360) + 360) % 360;
  const k = (n: number) => (n + hue / 30) % 12;
  const a = s * Math.min(l, 1 - l);
  const f = (n: number) => l - a * Math.max(-1, Math.min(k(n) - 3, Math.min(9 - k(n), 1)));
  return [f(0), f(8), f(4)];
}

function rgbToHsl([r, g, b]: Triple): Triple {
  const max = Math.max(r, g, b), min = Math.min(r, g, b), range = max - min;
  const l = (max + min) / 2;
  if (range === 0) return [0, 0, l];
  const h = max === r ? (g - b) / range : max === g ? (b - r) / range + 2 : (r - g) / range + 4;
  return [(h * 60 + 360) % 360, range / (1 - Math.abs(2 * l - 1)), l];
}

function hwbToRgb([h, w, b]: Triple): Triple {
  if (w + b >= 1) {
    const grey = w / (w + b);
    return [grey, grey, grey];
  }
  return hslToRgb(h, 1, 0.5).map(value => value * (1 - w - b) + w) as Triple;
}

const rgbToHwb = (rgb: Triple): Triple => [rgbToHsl(rgb)[0], Math.min(...rgb), 1 - Math.max(...rgb)];

const encode = (c: number) => Math.abs(c) <= 0.0031308 ? 12.92 * c : Math.sign(c) * (1.055 * Math.abs(c) ** (1 / 2.4) - 0.055);
const decode = (c: number) => Math.abs(c) <= 0.04045 ? c / 12.92 : Math.sign(c) * ((Math.abs(c) + 0.055) / 1.055) ** 2.4;

/** OKLab → linear sRGB (Björn Ottosson's matrices). */
function oklabToLinear([L, a, b]: Triple): Triple {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
}

function linearToOklab([r, g, b]: Triple): Triple {
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

const polar = ([L, a, b]: Triple): Triple => [L, Math.hypot(a, b), (Math.atan2(b, a) * 180 / Math.PI + 360) % 360];
const cartesian = ([L, C, h]: Triple): Triple => [L, C * Math.cos(h * Math.PI / 180), C * Math.sin(h * Math.PI / 180)];

/** Row-major 3 × 3. */
type Matrix = number[];
const multiply = (m: Matrix, [x, y, z]: Triple): Triple =>
  [m[0]! * x + m[1]! * y + m[2]! * z, m[3]! * x + m[4]! * y + m[5]! * z, m[6]! * x + m[7]! * y + m[8]! * z];
const product = (a: Matrix, b: Matrix): Matrix => a.map((_, index) => {
  const row = index - index % 3, column = index % 3;
  return a[row]! * b[column]! + a[row + 1]! * b[column + 3]! + a[row + 2]! * b[column + 6]!;
});
function inverse([a, b, c, d, e, f, g, h, i]: Matrix): Matrix {
  const cofactors = [e! * i! - f! * h!, f! * g! - d! * i!, d! * h! - e! * g!];
  const determinant = a! * cofactors[0]! + b! * cofactors[1]! + c! * cofactors[2]!;
  return [cofactors[0]!, c! * h! - b! * i!, b! * f! - c! * e!, cofactors[1]!, a! * i! - c! * g!, c! * d! - a! * f!, cofactors[2]!, b! * g! - a! * h!, a! * e! - b! * d!]
    .map(value => value / determinant);
}
const lazy = <T>(make: () => T): (() => T) => {
  let made: T | undefined;
  return () => made ??= make();
};

// CSS Color 4's matrices from linear light to CIE XYZ (D65 white; D50 for ProPhoto), and its Bradford D50 → D65.
const SRGB_XYZ = [506752 / 1228815, 87881 / 245763, 12673 / 70218, 87098 / 409605, 175762 / 245763, 12673 / 175545, 7918 / 409605, 87881 / 737289, 1001167 / 1053270];
const P3_XYZ = [608311 / 1250200, 189793 / 714400, 198249 / 1000160, 35783 / 156275, 247089 / 357200, 198249 / 2500400, 0, 32229 / 714400, 5220557 / 5000800];
const A98_XYZ = [573536 / 994567, 263643 / 1420810, 187206 / 994567, 591459 / 1989134, 6239551 / 9945670, 374412 / 4972835, 53769 / 1989134, 351524 / 4972835, 4929758 / 4972835];
const PROPHOTO_XYZ = [0.7977666449006423, 0.13518129740053308, 0.0313477341283922, 0.2880748288194013, 0.711835234241873, 0.00008993693872564, 0, 0, 0.8251046025104602];
const REC2020_XYZ = [63426534 / 99577255, 20160776 / 139408157, 47086771 / 278816314, 26158966 / 99577255, 472592308 / 697040785, 8267143 / 139408157, 0, 19567812 / 697040785, 295819943 / 278816314];
const D50_D65 = [0.955473421488075, -0.02309845494876471, 0.06325924320057072, -0.0283697093338637, 1.0099953980813041, 0.021041441191917323, 0.012314014864481998, -0.020507649298898964, 1.330365926242124];
const IDENTITY = [1, 0, 0, 0, 1, 0, 0, 0, 1];
const XYZ_SRGB = lazy(() => inverse(SRGB_XYZ));
const D50_SRGB = lazy(() => product(XYZ_SRGB(), D50_D65));
const SRGB_D50 = lazy(() => inverse(D50_SRGB()));

const D50 = [0.3457 / 0.3585, 1, (1 - 0.3457 - 0.3585) / 0.3585];
const KAPPA = 24389 / 27, EPSILON = 216 / 24389;

/** CIE Lab → XYZ, both D50. */
function labToXyz([L, a, b]: Triple): Triple {
  const f1 = (L + 16) / 116, f0 = a / 500 + f1, f2 = f1 - b / 200;
  return [
    (f0 ** 3 > EPSILON ? f0 ** 3 : (116 * f0 - 16) / KAPPA) * D50[0]!,
    (L > KAPPA * EPSILON ? f1 ** 3 : L / KAPPA) * D50[1]!,
    (f2 ** 3 > EPSILON ? f2 ** 3 : (116 * f2 - 16) / KAPPA) * D50[2]!,
  ];
}

function xyzToLab(xyz: Triple): Triple {
  const [f0, f1, f2] = xyz.map((value, index) => {
    const ratio = value / D50[index]!;
    return ratio > EPSILON ? Math.cbrt(ratio) : (KAPPA * ratio + 16) / 116;
  }) as Triple;
  return [116 * f1 - 16, 500 * (f0 - f1), 200 * (f1 - f2)];
}

export type SpaceName = "srgb" | "srgb-linear" | "display-p3" | "a98-rgb" | "prophoto-rgb" | "rec2020" | "xyz-d65" | "xyz-d50"
  | "lab" | "lch" | "oklab" | "oklch" | "hsl" | "hwb";
/** A space colours are written and mixed in, by way of linear sRGB. `hue` indexes a polar space's hue, missing where `grey`. */
interface Space { linear(at: Triple): Triple; from(linear: Triple): Triple; hue?: number; grey?(at: Triple): boolean }

const identity = (c: number) => c;
const signed = (exponent: number) => (c: number) => Math.sign(c) * Math.abs(c) ** exponent;
/** RGB primaries through `toXyz` (D65, or D50 where `d50`), each channel through `toLinear` and back. */
function rgbSpace(toXyz: Matrix, toLinear: (c: number) => number, fromLinear: (c: number) => number, d50 = false): Space {
  const into = lazy(() => product(d50 ? D50_SRGB() : XYZ_SRGB(), toXyz)), back = lazy(() => inverse(into()));
  return {
    linear: at => multiply(into(), at.map(toLinear) as Triple),
    from: linear => multiply(back(), linear).map(fromLinear) as Triple,
  };
}

/** Below this chroma (or saturation) a hue says nothing: it is missing. */
const GREY = 1e-4;
const pale = (at: Triple) => !(at[1] > GREY);

const SPACES: Record<SpaceName, Space> = {
  srgb: { linear: at => at.map(decode) as Triple, from: linear => linear.map(encode) as Triple },
  "srgb-linear": { linear: at => at, from: linear => linear },
  "display-p3": rgbSpace(P3_XYZ, decode, encode),
  "a98-rgb": rgbSpace(A98_XYZ, signed(563 / 256), signed(256 / 563)),
  "prophoto-rgb": rgbSpace(
    PROPHOTO_XYZ,
    c => Math.abs(c) <= 16 / 512 ? c / 16 : Math.sign(c) * Math.abs(c) ** 1.8,
    c => Math.abs(c) >= 1 / 512 ? Math.sign(c) * Math.abs(c) ** (1 / 1.8) : 16 * c,
    true,
  ),
  // BT.1886's display curve, as CSS Color 4 now defines rec2020 (csswg-drafts#12574).
  rec2020: rgbSpace(REC2020_XYZ, signed(2.4), signed(1 / 2.4)),
  "xyz-d65": rgbSpace(IDENTITY, identity, identity),
  "xyz-d50": rgbSpace(IDENTITY, identity, identity, true),
  lab: { linear: at => multiply(D50_SRGB(), labToXyz(at)), from: linear => xyzToLab(multiply(SRGB_D50(), linear)) },
  lch: { linear: at => SPACES.lab.linear(cartesian(at)), from: linear => polar(SPACES.lab.from(linear)), hue: 2, grey: pale },
  oklab: { linear: oklabToLinear, from: linearToOklab },
  oklch: { linear: at => oklabToLinear(cartesian(at)), from: linear => polar(linearToOklab(linear)), hue: 2, grey: pale },
  hsl: { linear: ([h, s, l]) => hslToRgb(h, s, l).map(decode) as Triple, from: linear => rgbToHsl(linear.map(encode) as Triple), hue: 0, grey: pale },
  hwb: {
    linear: at => hwbToRgb(at).map(decode) as Triple,
    from: linear => rgbToHwb(linear.map(encode) as Triple),
    hue: 0,
    grey: at => at[1] + at[2] >= 1 - GREY,
  },
};

/** `color()`'s spaces by name. */
const COLOR_SPACES: Record<string, SpaceName> = {
  srgb: "srgb", "srgb-linear": "srgb-linear", "display-p3": "display-p3", "a98-rgb": "a98-rgb", "prophoto-rgb": "prophoto-rgb",
  rec2020: "rec2020", xyz: "xyz-d65", "xyz-d65": "xyz-d65", "xyz-d50": "xyz-d50",
};
/** The spaces colours interpolate in, by name. */
const MIX_SPACES: Record<string, SpaceName> = { ...COLOR_SPACES, lab: "lab", lch: "lch", oklab: "oklab", oklch: "oklch", hsl: "hsl", hwb: "hwb" };

const linearOf = (color: Color): Triple => SPACES[color.space].linear(color.at.map(value => value || 0) as Triple);

const clip = (rgb: Triple): Triple => rgb.map(value => Math.min(1, Math.max(0, value))) as Triple;
const inGamut = (rgb: Triple) => rgb.every(value => value >= -1e-6 && value <= 1 + 1e-6);

/**
 * CSS Color 4 gamut mapping: reduce chroma until the colour fits sRGB, accepting a clipped colour
 * once it is within a just-noticeable difference (ΔE OK < 0.02) of the target.
 */
function toGamut(linear: Triple): Triple {
  if (inGamut(linear)) return clip(linear);
  const [L, C, h] = polar(linearToOklab(linear));
  if (L >= 1) return [1, 1, 1];
  if (L <= 0) return [0, 0, 0];
  const JND = 0.02, EPSILON = 0.0001;
  let current = linear, min = 0, max = C, minInGamut = true;
  while (max - min > EPSILON) {
    const chroma = (min + max) / 2;
    current = oklabToLinear(cartesian([L, chroma, h]));
    if (minInGamut && inGamut(current)) { min = chroma; continue; }
    const clipped = clip(current);
    const [l1, a1, b1] = linearToOklab(clipped), [l2, a2, b2] = linearToOklab(current);
    const difference = Math.hypot(l1 - l2, a1 - a2, b1 - b2);
    if (difference < JND) {
      if (JND - difference < EPSILON) return clipped;
      minInGamut = false;
      min = chroma;
    } else max = chroma;
  }
  return clip(current);
}

const rgbaOf = (color: Color): Rgba => [...toGamut(linearOf(color)).map(encode), color.alpha] as Rgba;

/** Straight sRGB → "#rrggbbaa". */
export const rgbaHex = (rgba: Rgba): string => "#" + rgba.map(value => Math.round(value * 255).toString(16).padStart(2, "0")).join("");

const NUMBER = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(%|deg|rad|turn|grad)?$/;
const DEGREES: Record<string, number> = { deg: 1, rad: 180 / Math.PI, turn: 360, grad: 0.9 };

/**
 * How a channel is written: what 100% stands for and what a plain number is multiplied by, both in its
 * space's units, and the range it is clamped to. A hue has no percentage, and takes an angle.
 */
interface Channel { percent?: number; scale: number; min?: number; max?: number }

const clamp = (value: number, { min = -Infinity, max = Infinity }: Channel) => Math.min(max, Math.max(min, value));

/** `calc()` of numbers, angles (in degrees) and `keywords` with + - * / and parentheses; undefined for anything else. */
function calc(text: string, keywords: Record<string, number> | undefined): number | undefined {
  const tokens: (number | string)[] = [];
  const pattern = /\s*(?:((?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|turn|grad)?|(calc\(|[-+*/()])|([a-z]+))/y;
  while (pattern.lastIndex < text.length) {
    const match = pattern.exec(text);
    if (!match) return undefined;
    if (match[1] !== undefined) tokens.push(Number(match[1]) * (match[2] ? DEGREES[match[2]]! : 1));
    else if (match[3] !== undefined) tokens.push(match[3] === "calc(" ? "(" : match[3]);
    else if (keywords !== undefined && Object.hasOwn(keywords, match[4]!)) tokens.push(keywords[match[4]!]!);
    else return undefined;
  }
  let at = 0;
  const primary = (): number => {
    const token = tokens[at++];
    if (typeof token === "number") return token;
    if (token === "-") return -primary();
    if (token === "+") return primary();
    if (token !== "(") return NaN;
    const value = sum();
    return tokens[at++] === ")" ? value : NaN;
  };
  const productOf = (): number => {
    let value = primary();
    while (tokens[at] === "*" || tokens[at] === "/") value = tokens[at++] === "*" ? value * primary() : value / primary();
    return value;
  };
  const sum = (): number => {
    let value = productOf();
    while (tokens[at] === "+" || tokens[at] === "-") value = tokens[at++] === "+" ? value + productOf() : value - productOf();
    return value;
  };
  const value = sum();
  return at === tokens.length && Number.isFinite(value) ? value : undefined;
}

/** One channel: a number, a percentage, an angle for a hue, a keyword or `calc()`; `none` is NaN. Undefined for anything else. */
function channel(token: string, spec: Channel, keywords?: Record<string, number>): number | undefined {
  if (token === "none") return NaN;
  let value: number | undefined;
  if (keywords !== undefined && Object.hasOwn(keywords, token)) value = keywords[token]!;
  else if (token.startsWith("calc(")) value = calc(token, keywords);
  else {
    const match = NUMBER.exec(token);
    if (!match) return undefined;
    value = Number(match[1]);
    if (match[2] === "%") return spec.percent === undefined ? undefined : clamp(value / 100 * spec.percent, spec);
    if (match[2] !== undefined) {
      if (spec.percent !== undefined) return undefined;
      value *= DEGREES[match[2]]!;
    }
  }
  return value === undefined ? undefined : clamp(value * spec.scale, spec);
}

/** A colour function's space, the keywords that name its channels in relative syntax, and how each is written. */
interface Syntax { space: SpaceName; names: string; channels: readonly [Channel, Channel, Channel] }

const HUE: Channel = { scale: 1 };
const UNIT: Channel = { percent: 1, scale: 1 };
const ALPHA: Channel = { percent: 1, scale: 1, min: 0, max: 1 };
const AMOUNT: Channel = { percent: 100, scale: 1 };
const BYTE: Channel = { percent: 1, scale: 1 / 255, min: 0, max: 1 };
const HUNDREDTH: Channel = { percent: 1, scale: 0.01, min: 0, max: 1 };
const LIGHTNESS: Channel = { percent: 100, scale: 1, min: 0, max: 100 };
const OK_LIGHTNESS: Channel = { percent: 1, scale: 1, min: 0, max: 1 };
const RGB: Syntax = { space: "srgb", names: "rgb", channels: [BYTE, BYTE, BYTE] };
const HSL: Syntax = { space: "hsl", names: "hsl", channels: [HUE, HUNDREDTH, HUNDREDTH] };
const SYNTAX: Record<string, Syntax> = {
  rgb: RGB, rgba: RGB, hsl: HSL, hsla: HSL,
  hwb: { space: "hwb", names: "hwb", channels: [HUE, HUNDREDTH, HUNDREDTH] },
  lab: { space: "lab", names: "lab", channels: [LIGHTNESS, { percent: 125, scale: 1 }, { percent: 125, scale: 1 }] },
  lch: { space: "lch", names: "lch", channels: [LIGHTNESS, { percent: 150, scale: 1, min: 0 }, HUE] },
  oklab: { space: "oklab", names: "lab", channels: [OK_LIGHTNESS, { percent: 0.4, scale: 1 }, { percent: 0.4, scale: 1 }] },
  oklch: { space: "oklch", names: "lch", channels: [OK_LIGHTNESS, { percent: 0.4, scale: 1, min: 0 }, HUE] },
};

/** Words outside parentheses, a `/` one of its own. */
function words(body: string): string[] {
  const parts: string[] = [];
  let depth = 0, start = -1;
  for (let index = 0; index <= body.length; index++) {
    const code = index < body.length ? body.charCodeAt(index) : 32;
    if (code === 40) depth++;
    else if (code === 41) depth--;
    if (depth !== 0 || (code !== 32 && code !== 47 && (code < 9 || code > 13))) {
      if (start < 0) start = index;
      continue;
    }
    if (start >= 0) parts.push(body.slice(start, index));
    start = -1;
    if (code === 47) parts.push("/");
  }
  return parts;
}

/** `c1 c2 c3 [/ alpha]` in `syntax`; with an `origin`, its channels by name are keywords and its alpha the default. */
function channels(syntax: Syntax, parts: string[], origin: Color | undefined): Color | undefined {
  if (parts.length !== 3 && (parts.length !== 5 || parts[3] !== "/")) return undefined;
  let keywords: Record<string, number> | undefined;
  if (origin) {
    const at = convert(origin, syntax.space);
    keywords = { alpha: origin.alpha };
    for (let index = 0; index < 3; index++) keywords[syntax.names[index]!] = (at[index] || 0) / syntax.channels[index]!.scale;
  }
  const at: number[] = [];
  for (let index = 0; index < 3; index++) {
    const value = channel(parts[index]!, syntax.channels[index]!, keywords);
    if (value === undefined) return undefined;
    at.push(value);
  }
  const alpha = parts.length === 5 ? channel(parts[4]!, ALPHA, keywords) : keywords?.alpha ?? 1;
  return alpha === undefined ? undefined : { space: syntax.space, at: at as Triple, alpha: alpha || 0 };
}

/** `color` in `space`, the hue of a grey missing. */
function convert(color: Color, space: SpaceName): Triple {
  const { from, hue, grey } = SPACES[space];
  const at = color.space === space ? [...color.at] as Triple : from(linearOf(color));
  if (hue !== undefined && grey!(at)) at[hue] = NaN;
  return at;
}

/** A `<color-interpolation-method>`: the space, and for a polar one how its hue turns. */
export interface Interpolation { space: SpaceName; hue?: "shorter" | "longer" | "increasing" | "decreasing" }

const METHOD = /^in\s+([a-z\d-]+)(?:\s+(shorter|longer|increasing|decreasing)\s+hue)?$/;

/** `in <space> [<how> hue]`; undefined for anything else. */
export function interpolation(text: string): Interpolation | undefined {
  const method = METHOD.exec(text);
  if (!method || !Object.hasOwn(MIX_SPACES, method[1]!)) return undefined;
  const space = MIX_SPACES[method[1]!]!, hue = method[2] as Interpolation["hue"];
  if (hue === undefined) return { space };
  return SPACES[space].hue === undefined ? undefined : { space, hue };
}

/** The colours from `a` to `b` by `method`, premultiplied, the hue turning its own way: share of `b` → colour. */
function mixer(a: Color, b: Color, { space, hue: how }: Interpolation): (share: number) => Color {
  const { hue } = SPACES[space];
  const from = convert(a, space), to = convert(b, space);
  for (let index = 0; index < 3; index++) {
    // A component one side lacks is the other's.
    if (Number.isNaN(from[index])) from[index] = to[index]!;
    else if (Number.isNaN(to[index])) to[index] = from[index]!;
  }
  let turn = 0;
  if (hue !== undefined) {
    from[hue] = ((from[hue]! % 360) + 360) % 360;
    turn = ((to[hue]! % 360) + 360) % 360 - from[hue]!;
    switch (how) {
      case "longer": if (turn > 0 && turn < 180) turn -= 360; else if (turn > -180 && turn <= 0) turn += 360; break;
      case "increasing": if (turn < 0) turn += 360; break;
      case "decreasing": if (turn > 0) turn -= 360; break;
      default: if (turn > 180) turn -= 360; else if (turn < -180) turn += 360;
    }
  }
  return share => {
    const alpha = a.alpha * (1 - share) + b.alpha * share;
    const at = from.map((value, index) => index === hue ? value + turn * share
      : alpha === 0 ? 0 : (value * a.alpha * (1 - share) + to[index]! * b.alpha * share) / alpha) as Triple;
    return { space, at, alpha };
  };
}

/** `color-mix(in <space> [<how> hue], <colour> [N%], <colour> [N%])`, given its arguments. */
function colorMix(args: string[], colour: (value: string) => Color): Color | undefined {
  const method = args.length === 3 ? interpolation(args[0]!) : undefined;
  if (!method) return undefined;
  const amounts: (number | undefined)[] = [];
  const sides: Color[] = [];
  for (const arg of args.slice(1)) {
    const words = splitTopLevel(arg, /\s/);
    const at = words.findIndex(word => /^[\d.+-]\S*%$/.test(word));
    const amount = at < 0 ? undefined : channel(words.splice(at, 1)[0]!, AMOUNT);
    if (words.length !== 1 || (at >= 0 && !(amount! >= 0 && amount! <= 100))) return undefined;
    amounts.push(amount);
    sides.push(colour(words[0]!));
  }
  const first = amounts[0] ?? (amounts[1] === undefined ? 50 : 100 - amounts[1]);
  const second = amounts[1] ?? 100 - first;
  const total = first + second;
  if (total === 0) return undefined;
  const mixed = mixer(sides[0]!, sides[1]!, method)(second / total);
  // Percentages short of 100% leave the rest transparent.
  mixed.alpha *= Math.min(1, total / 100);
  return mixed;
}

function hexColor(hex: string): Color {
  const channel = (at: number) => parseInt(hex.slice(at, at + 2), 16) / 255;
  return { space: "srgb", at: [channel(1), channel(3), channel(5)], alpha: hex.length > 7 ? channel(7) : 1 };
}

/** `hex`, what `value` resolved to, as a colour; throws when it is no hex. */
function resolvedColor(hex: string, value: string): Color {
  if (!hex.startsWith("#")) throw new TypeError(`Unsupported colour: ${value}`);
  return hexColor(hex);
}

/**
 * A gradient stop's colour as CSS interpolates it: unclipped and with its missing components where one of
 * these functions writes it. `resolve` reads every other colour (theme tokens, light-dark()) as hex.
 */
export function stopColor(value: string, resolve: (value: string) => string): Color {
  return functionColor(value.trim().toLowerCase(), resolve, undefined, false) ?? resolvedColor(resolve(value), value);
}

/** The colours of a gradient from `a` to `b` by `method`, sRGB without one, mapped into sRGB: share of `b` → colour. */
export function gradientMixer(a: Color, b: Color, method: Interpolation | undefined): (share: number) => Rgba {
  const mix = mixer(a, b, method ?? { space: "srgb" });
  return share => rgbaOf(mix(share));
}

const FUNCTION = /^(oklch|oklab|lab|lch|hwb|color|color-mix|light-dark|rgba?|hsla?)\(([\s\S]*)\)$/;

/**
 * A colour written with one of these functions (lowercase) as "#rrggbbaa", mapped into sRGB.
 * Undefined when `input` is none of them or is malformed. `basic` reads every other colour as hex,
 * and throws for one it cannot.
 */
export function modernColor(input: string, basic: (value: string) => string, theme?: ColorTheme): string | undefined {
  const color = functionColor(input, basic, theme, true);
  return color && rgbaHex(rgbaOf(color));
}

/**
 * `input` read with one of these functions, unclipped; undefined when it is none of them or is malformed.
 * `basic` reads every other colour as hex, after `theme` resolves it; light-dark() takes `theme`'s side
 * where `sides`, else `basic` reads it whole.
 */
function functionColor(input: string, basic: (value: string) => string, theme: ColorTheme | undefined, sides: boolean): Color | undefined {
  const parse = (value: string): Color | undefined => {
    const call = FUNCTION.exec(value);
    if (!call) return undefined;
    const name = call[1]!, body = call[2]!;
    if (name === "color-mix") return colorMix(splitTopLevel(body, /,/), nested);
    if (name === "light-dark") {
      if (!sides) return resolvedColor(basic(value), value);
      const both = splitTopLevel(body, /,/);
      return both.length === 2 ? nested(both[theme?.dark() ? 1 : 0]!) : undefined;
    }
    let parts = words(body), origin: Color | undefined;
    if (parts[0] === "from") {
      if (parts.length < 2) return undefined;
      origin = nested(parts[1]!);
      parts = parts.slice(2);
    } else if (name.startsWith("rgb") || name.startsWith("hsl")) return undefined;
    if (name !== "color") return channels(SYNTAX[name]!, parts, origin);
    const space = parts.shift();
    if (space === undefined || !Object.hasOwn(COLOR_SPACES, space)) return undefined;
    const spaceName = COLOR_SPACES[space]!;
    return channels({ space: spaceName, names: spaceName.startsWith("xyz") ? "xyz" : "rgb", channels: [UNIT, UNIT, UNIT] }, parts, origin);
  };
  const nested = (value: string): Color => parse(value) ?? resolvedColor(basic(theme ? theme.resolve(value) : value), value);
  return parse(input);
}
