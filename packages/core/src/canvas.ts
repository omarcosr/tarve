import type { VNode } from "./jsx-runtime";
import { _nativeJsx } from "./jsx-runtime";
import { heldImageSource, loadImageSource, serializeImageSource, type ImageBytesSource, type ImageProps } from "./components/image";
import { canonicalizeIntrinsicStyle } from "./intrinsic-style";
import { accessibleProps } from "./reconciler/aria";
import { cssColor } from "./css-shadow";
import { NativeBytes, base64 } from "./bridge/bytes";
import { canvasMeasureSymbol } from "./bridge/binding";
import { nativeAssetPath } from "#tarve/assets";
import type { NativeCanvasList } from "./protocol";
import { BitmapPixels, canvasEngine, encodingFor, newBitmap, type CanvasEngine } from "./canvas-engine";
import { CLOSE, CanvasPath, LINE, MOVE, Path2D, Words, appendPlaced, fillContains, fillRule, invert, pathBounds, strokeContains, type CanvasFillRule, type Matrix } from "./canvas-path";

/**
 * `<canvas onDraw={ctx => …}>` and `app.canvas(id).getContext("2d")`: a CanvasRenderingContext2D
 * that records its calls as a compact binary list (native/src/canvas.rs documents the format).
 * As in HTML, a canvas is a `width`×`height` bitmap: native rasterizes each list onto it once,
 * with the same rasterizer whatever renderer shows the window, and shows it scaled to the
 * canvas's box. A canvas is as sharp as its bitmap: `width` = CSS width × device pixel ratio.
 */

type Align = "start" | "end" | "left" | "right" | "center";
type Baseline = "top" | "hanging" | "middle" | "alphabetic" | "ideographic" | "bottom";
type Direction = "ltr" | "rtl" | "inherit";
type FontKerning = "auto" | "normal" | "none";
type FontStretch = "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed" | "normal" | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded";
type FontVariantCaps = "normal" | "small-caps" | "all-small-caps" | "petite-caps" | "all-petite-caps" | "unicase" | "titling-caps";
type TextRendering = "auto" | "optimizeSpeed" | "optimizeLegibility" | "geometricPrecision";
/** `small-caps` and the width the `font` shorthand sets: `fontVariantCaps` and `fontStretch`. */
interface FontSpec { size: number; weight: number; italic: boolean; family: string; smallCaps: boolean; stretch: FontStretch }
/** A CSS length as `letterSpacing` and `wordSpacing` hold it: its number (an f32, as in Chromium) and lowercase unit. */
interface Length { value: number; unit: string }
type Paint = number | CanvasGradient | CanvasPattern;
type ImageSmoothingQuality = "low" | "medium" | "high";
interface CanvasState {
  fillStyle: string | CanvasGradient | CanvasPattern;
  fillPaint: Paint;
  strokeStyle: string | CanvasGradient | CanvasPattern;
  strokePaint: Paint;
  shadowColor: string;
  /** `shadowColor` as an RGBA word. */
  shadowRgba: number;
  shadowBlur: number;
  shadowOffsetX: number;
  shadowOffsetY: number;
  filter: string;
  /** `filter` as a `FILTER` op's payload; undefined when it filters nothing. */
  filterWords: Uint32Array | undefined;
  lineWidth: number;
  lineCap: "butt" | "round" | "square";
  lineJoin: "miter" | "round" | "bevel";
  miterLimit: number;
  globalAlpha: number;
  font: string;
  fontSpec: FontSpec;
  textAlign: Align;
  textBaseline: Baseline;
  direction: Direction;
  /** `letterSpacing` and `wordSpacing` as their getters give them, and as lengths. */
  letterSpacing: string;
  letterSpacingLength: Length;
  wordSpacing: string;
  wordSpacingLength: Length;
  fontKerning: FontKerning;
  fontStretch: FontStretch;
  fontVariantCaps: FontVariantCaps;
  textRendering: TextRendering;
  transform: Matrix;
  lineDash: number[];
  lineDashOffset: number;
  /** `globalCompositeOperation`, as its index in `COMPOSITES`. */
  composite: number;
  imageSmoothingEnabled: boolean;
  imageSmoothingQuality: ImageSmoothingQuality;
  /** The clip region: where all these paths hold. Never changed in place: a saved state keeps its own. */
  clip: readonly Clip[];
}
/** A `clip()` path in canvas space and its fill rule (0 nonzero, 1 evenodd). */
interface Clip { words: Uint32Array; rule: number }
const UNCLIPPED: readonly Clip[] = [];
/** How far a curve's flattening may stray for `isPointInStroke`, in canvas pixels. */
const HIT_TOLERANCE = 0.01;

const MAGIC = 0x4c435654; // "TVCL" read little-endian
const VERSION = 3;
/** Magic, version, the bitmap's width and height, flags. */
const HEADER_WORDS = 5;
/** Header flag: the list starts by clearing the bitmap. */
const CLEARS = 1;
/** Header flag: the canvas is opaque (`alpha: false`). */
const OPAQUE = 2;
const OP_FILL = 1, OP_STROKE = 2, OP_TEXT = 3, OP_IMAGE = 4, OP_PIXELS = 5, OP_CLEAR = 6, OP_TRANSFORM = 7;
/** Narrows the clip region to a path (`CLIP`); drops the last clips pushed (`UNCLIP`). */
const OP_CLIP = 16, OP_UNCLIP = 17;
/** Sets the text state the later texts shape with: flags and caps, letter and word spacing in px, stretch. */
const OP_TEXT_STYLE = 18;
/** `scrollPathIntoView`: the box to show, in bitmap pixels. */
const OP_REVEAL = 19;
const TEXT_STYLE_RTL = 1, TEXT_STYLE_NO_KERNING = 2, TEXT_STYLE_SPEED = 4;
/** Sets the compositing the later fills, strokes, texts and images draw with (its index in `COMPOSITES`). */
const OP_COMPOSITE = 48;
/** Set the shadow and the filter the later fills, strokes, texts and images draw with (native/src/canvas/effects.rs). */
const OP_SHADOW = 32, OP_FILTER = 33;
/** The next text's glyphs paint with this paint (a pattern) instead of its colour. */
const OP_TEXT_PAINT = 34;
/** Paint kinds: a solid colour, gradients, a pattern (native/src/canvas/pattern.rs). */
const PAINT_PATTERN = 3;
const GRADIENT_KINDS = { linear: 1, radial: 2, conic: 4 } as const;
/**
 * How an image or a pattern samples (native/src/canvas/sampling.rs): `imageSmoothingQuality`,
 * 3 unsmoothed, and `SAMPLING_DECODED` for an image decoded from a file.
 */
const SMOOTHING = new Map<string, number>([["low", 0], ["medium", 1], ["high", 2]]);
const SAMPLING_UNSMOOTHED = 3, SAMPLING_DECODED = 4;
/** `globalCompositeOperation` values by the index native/src/canvas.rs reads (`composite`). */
const COMPOSITES = ["source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out",
  "destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn",
  "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "clear"] as const;
/** The largest bitmap side, as native allows. */
const MAX_SIDE = 32768;
const TEXT_STROKE = 1, TEXT_MAX_WIDTH = 2, TEXT_ITALIC = 4;
const IMAGE_SOURCE = 1, IMAGE_SIZE = 2;
const CAPS = { butt: 0, round: 1, square: 2 } as const;
const JOINS = { miter: 0, round: 1, bevel: 2 } as const;
const ALIGNS: Record<Align, number> = { start: 0, end: 1, left: 2, right: 3, center: 4 };
const BASELINES: Record<Baseline, number> = { alphabetic: 0, top: 1, hanging: 2, middle: 3, ideographic: 4, bottom: 5 };
const DIRECTIONS: Record<Direction, true> = { ltr: true, rtl: true, inherit: true };
const KERNINGS: Record<FontKerning, true> = { auto: true, normal: true, none: true };
/** `fontStretch` values as shares of the normal width (CSS font-width keywords). */
const STRETCHES: Record<FontStretch, number> = {
  "ultra-condensed": 0.5, "extra-condensed": 0.625, condensed: 0.75, "semi-condensed": 0.875, normal: 1,
  "semi-expanded": 1.125, expanded: 1.25, "extra-expanded": 1.5, "ultra-expanded": 2,
};
/** `fontVariantCaps` values by the code `TEXT_STYLE` gives them. */
const VARIANT_CAPS: Record<FontVariantCaps, number> = {
  normal: 0, "small-caps": 1, "all-small-caps": 2, "petite-caps": 3, "all-petite-caps": 4, unicase: 5, "titling-caps": 6,
};
const RENDERINGS: Record<TextRendering, true> = { auto: true, optimizeSpeed: true, optimizeLegibility: true, geometricPrecision: true };
/** CSS px per unit of the absolute lengths. */
const ABSOLUTE_LENGTHS: Record<string, number> = { px: 1, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6, pt: 96 / 72, pc: 16 };
/**
 * The units of CSS <length> beyond the absolute ones. Chromium's canvas resolves the font-relative
 * ones against the canvas's font (`rem` and the other root-relative units too) and, with no
 * element to resolve them against, the line-height, viewport and container ones to 0.
 */
const RELATIVE_LENGTHS = new Set(["em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh",
  ...["", "s", "l", "d"].flatMap(prefix => ["vw", "vh", "vi", "vb", "vmin", "vmax"].map(unit => prefix + unit)),
  "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax"]);
/** One CSS dimension token: a number and its unit. */
const DIMENSION = /^([+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?)([a-zA-Z]+)$/;

const encoder = new TextEncoder();
const colours = new Map<string, number>();

/** A CSS colour as an RGBA word (R in the low byte, straight alpha); undefined when it is none. */
function rgbaOf(colour: string): number | undefined {
  let value = colours.get(colour);
  if (value !== undefined) return value;
  let hex: string;
  try { hex = cssColor(colour); } catch { return undefined; }
  if (!hex.startsWith("#")) return undefined;
  const rgb = Number.parseInt(hex.slice(1, 7), 16);
  const alpha = hex.length === 9 ? Number.parseInt(hex.slice(7, 9), 16) : 255;
  value = (((rgb >>> 16) & 255) | (rgb & 0xff00) | ((rgb & 255) << 16) | (alpha << 24)) >>> 0;
  if (colours.size >= 4096) colours.clear();
  colours.set(colour, value);
  return value;
}

function withAlpha(rgba: number, alpha: number): number {
  return alpha === 1 ? rgba : ((rgba & 0xffffff) | (Math.round((rgba >>> 24) * alpha) << 24)) >>> 0;
}

export class CanvasGradient {
  readonly stops: [number, string][] = [];
  /** Offsets and RGBA words, sorted by offset (equal offsets keep their order). */
  readonly colours: [number, number][] = [];
  /** Coordinates in the user space of the fill or stroke that paints with it (a conic's start angle first). */
  constructor(readonly kind: keyof typeof GRADIENT_KINDS, readonly coords: readonly number[]) {}
  addColorStop(offset: number, color: string): void {
    if (!(offset >= 0 && offset <= 1)) throw new RangeError("addColorStop offset must be between 0 and 1");
    const rgba = rgbaOf(color);
    if (rgba === undefined) throw new SyntaxError(`addColorStop: invalid colour ${JSON.stringify(color)}`);
    this.stops.push([offset, color]);
    let at = this.colours.length;
    while (at > 0 && this.colours[at - 1]![0] > offset) at--;
    this.colours.splice(at, 0, [offset, rgba]);
  }
}

/** A 2D matrix as `DOMMatrix2DInit` gives it: a…f, or m11, m12, m21, m22, m41, m42. */
export interface Matrix2DInit { a?: number; b?: number; c?: number; d?: number; e?: number; f?: number; m11?: number; m12?: number; m21?: number; m22?: number; m41?: number; m42?: number }

/** `createPattern` repetitions as the paint holds them: bit 0 repeats across, bit 1 down. */
const REPETITIONS: Record<string, number> = { "repeat": 3, "repeat-x": 1, "repeat-y": 2, "no-repeat": 0 };
const PATTERN = Symbol("CanvasPattern");

/**
 * `createPattern`'s paint: its image tiled (as its repetition says) in the user space of the
 * fill or stroke that paints with it, through the matrix `setTransform` gives.
 */
export class CanvasPattern {
  /** @internal Pattern space to user space. */
  matrix: Matrix = [...IDENTITY];
  /** @internal */
  constructor(token: typeof PATTERN, /** @internal */ readonly source: ImageSource, /** @internal */ readonly repetition: number) {
    if (token !== PATTERN) throw new TypeError("Illegal constructor");
  }
  /** The matrix from the pattern's space to the user space it paints in; the identity when omitted. */
  setTransform(transform: Matrix2DInit = {}): void {
    // DOMMatrix2DInit's "validate and fixup": each entry once, by either of its names.
    const entry = (short: keyof Matrix2DInit, long: keyof Matrix2DInit, fallback: number): number => {
      const a = transform[short], b = transform[long];
      if (a !== undefined && b !== undefined && !(a === b || (Number.isNaN(a) && Number.isNaN(b)))) throw new TypeError(`setTransform: ${short} and ${long} differ`);
      return Number(b ?? a ?? fallback);
    };
    const matrix: Matrix = [entry("a", "m11", 1), entry("b", "m12", 0), entry("c", "m21", 0), entry("d", "m22", 1), entry("e", "m41", 0), entry("f", "m42", 0)];
    if (matrix.every(Number.isFinite)) this.matrix = matrix;
  }
}

const FILTER_BLUR = 1, FILTER_HUE_ROTATE = 5, FILTER_DROP_SHADOW = 10;
/** The `filter` functions of an amount (a number or a percentage), by their kind in a `FILTER` op. */
const FILTER_AMOUNTS: Record<string, number> = { brightness: 2, contrast: 3, grayscale: 4, invert: 6, opacity: 7, saturate: 8, sepia: 9 };
/** CSS px per absolute length unit; font- and viewport-relative units are not `filter` lengths here. */
const LENGTHS: Record<string, number> = { "px": 1, "in": 96, "cm": 96 / 2.54, "mm": 96 / 25.4, "q": 96 / 101.6, "pt": 4 / 3, "pc": 16 };
const ANGLES: Record<string, number> = { deg: 1, rad: 180 / Math.PI, grad: 0.9, turn: 360 };
const NUMBER = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)([a-z%]*)$/i;
const filters = new Map<string, Uint32Array | undefined | null>();

/** A number with a unit from `units` (CSS px or degrees), a unitless 0, or undefined. */
function dimension(token: string, units: Record<string, number>): number | undefined {
  const match = NUMBER.exec(token);
  if (!match) return undefined;
  const value = Number(match[1]), unit = match[2]!.toLowerCase();
  if (!unit) return value === 0 ? 0 : undefined;
  return unit in units ? value * units[unit]! : undefined;
}

/** `s` split at the spaces outside parentheses. */
function tokens(s: string): string[] {
  const out: string[] = [];
  let depth = 0, start = -1;
  for (let i = 0; i <= s.length; i++) {
    const c = s[i];
    if (c === undefined || (depth === 0 && /\s/.test(c))) {
      if (start >= 0) out.push(s.slice(start, i));
      start = -1;
      continue;
    }
    if (start < 0) start = i;
    if (c === "(") depth++;
    else if (c === ")") depth--;
  }
  return out;
}

/**
 * A `filter` value as a `FILTER` op's payload (a function count, then each function's kind and
 * numbers): undefined when it filters nothing (`none`), null when it is not a filter. `url()`
 * filters are not drawn: they filter nothing here.
 */
function filterWords(value: string): Uint32Array | undefined | null {
  if (filters.has(value)) return filters.get(value);
  const words = new Words(8);
  let count = 0, rest = value.trim(), valid = rest !== "";
  if (/^none$/i.test(rest)) rest = "";
  while (valid && rest) {
    const open = /^([a-z-]+)\(/i.exec(rest);
    let end = -1;
    for (let i = open ? open[0].length : rest.length, depth = 1; i < rest.length; i++) {
      if (rest[i] === "(") depth++;
      else if (rest[i] === ")" && --depth === 0) { end = i; break; }
    }
    if (!open || end < 0) { valid = false; break; }
    const name = open[1]!.toLowerCase(), args = tokens(rest.slice(open[0].length, end));
    rest = rest.slice(end + 1).trimStart();
    words.ensure(5);
    const u32 = words.u32, f32 = words.f32;
    let n = words.length;
    if (name === "url") continue;
    if (name === "blur" || name === "hue-rotate") {
      const amount = args.length ? dimension(args[0]!, name === "blur" ? LENGTHS : ANGLES) : 0;
      if (args.length > 1 || amount === undefined || (name === "blur" && amount < 0)) { valid = false; break; }
      u32[n++] = name === "blur" ? FILTER_BLUR : FILTER_HUE_ROTATE;
      f32[n++] = amount;
    } else if (name in FILTER_AMOUNTS) {
      const match = args.length === 1 ? NUMBER.exec(args[0]!) : undefined;
      const unit = match?.[2];
      const amount = args.length === 0 ? 1 : match && (unit === "" || unit === "%") ? Number(match[1]) / (unit ? 100 : 1) : NaN;
      if (args.length > 1 || !(amount >= 0)) { valid = false; break; }
      u32[n++] = FILTER_AMOUNTS[name]!;
      f32[n++] = amount;
    } else if (name === "drop-shadow") {
      // `<color>? && <length>{2,3}`: the colour before or after the lengths; black without one.
      const lengths = args.map(token => dimension(token, LENGTHS));
      const colours = lengths.flatMap((length, index) => length === undefined ? [index] : []);
      const at = colours[0];
      const rgba = at === undefined ? 0xff000000 : rgbaOf(args[at]!);
      if (at !== undefined) lengths.splice(at, 1);
      if (colours.length > 1 || (at !== undefined && at !== 0 && at !== args.length - 1) || rgba === undefined
        || lengths.length < 2 || lengths.length > 3 || (lengths[2] ?? 0) < 0) { valid = false; break; }
      u32[n++] = FILTER_DROP_SHADOW;
      f32[n++] = lengths[0]!; f32[n++] = lengths[1]!;
      // The deviation itself (Filter Effects), not a blur radius as a shadow's is.
      f32[n++] = lengths[2] ?? 0;
      u32[n++] = rgba;
    } else { valid = false; break; }
    words.length = n;
    count++;
  }
  let parsed: Uint32Array | undefined | null = null;
  if (valid) {
    parsed = undefined;
    if (count) {
      parsed = new Uint32Array(1 + words.length);
      parsed[0] = count;
      parsed.set(words.u32.subarray(0, words.length), 1);
    }
  }
  if (filters.size >= 1024) filters.clear();
  filters.set(value, parsed);
  return parsed;
}

/**
 * Anything `<img src>` accepts (a path, an imported asset or RGBA pixels), a mounted canvas
 * (`app.canvas(id)` or its context), an `OffscreenCanvas` or an `ImageBitmap`: a canvas is drawn
 * from its bitmap as it is when `drawImage` is called.
 */
export type CanvasImageSource = ImageProps["src"] | { src: ImageProps["src"] } | CanvasController | CanvasRenderingContext2D | OffscreenCanvas | ImageBitmap;
type SerializedCanvasImage = NonNullable<NativeCanvasList["images"]>[number];
/**
 * A `drawImage` or `createPattern` source: `key` tells it apart among a list's images, `image`
 * is what native draws; `canvas` names a mounted canvas, drawn as its bitmap is when the list is.
 */
interface ImageSource { key: unknown; image: () => SerializedCanvasImage; canvas: string | undefined }

/**
 * Whether `source` is an image decoded from a file (a path, a URL or encoded bytes), which
 * Chromium draws through its decode cache, rather than pixels (a canvas, an ImageBitmap, RGBA).
 */
function decodedFromFile(source: ImageSource): boolean {
  const key = source.key;
  return source.canvas === undefined && (typeof key === "string" || key instanceof Uint8Array || (typeof key === "object" && key !== null && "bytes" in key));
}

/** An OffscreenCanvas's bitmap (canvas-engine.ts), and its pixels as `drawImage` took them last while it has not changed since. */
interface OwnBitmap { engine: CanvasEngine; handle: number; snapshot: BitmapPixels | undefined }
/** A list an OffscreenCanvas drew while remote images it names loaded: its bytes, images and their loads by index. */
interface WaitingList { bytes: Uint8Array; images: SerializedCanvasImage[]; loads: Map<number, Promise<ImageBytesSource | undefined>> }

/** Lets go of the pixels `images` held for native to read. */
function releaseHeld(images: readonly SerializedCanvasImage[]): void {
  for (const image of images) if (image instanceof BitmapPixels) image.release();
}

/** A URL native fetches for an image (image_decode.rs `is_remote_url`). */
const REMOTE_URL = /^https?:\/\//i;
/** Remote images OffscreenCanvases are loading, each loaded once at a time. */
const remoteLoads = new Map<string, Promise<ImageBytesSource | undefined>>();
/** Remote images that will not load for an OffscreenCanvas: they draw nothing, as a `<canvas>`'s do once their fetch failed. */
const failedRemote = new Set<string>();

/** Why the remote image `url` draws nothing on an OffscreenCanvas, said once. */
function undecoded(url: string, why: string): void {
  if (failedRemote.has(url)) return;
  failedRemote.add(url);
  console.warn(`[tarve] OffscreenCanvas: the image '${url}' draws nothing (${why}): as in HTML, an image not decoded draws nothing. Draw createImageBitmap(blob) of its bytes instead.`);
}

/** The bytes of the remote image `url`, loaded through `loadImageSource` (and its cache); undefined once it failed. */
function remoteImage(url: string): Promise<ImageBytesSource | undefined> {
  let load = remoteLoads.get(url);
  if (!load) {
    load = loadImageSource(url).then(source => source, (error: unknown) => {
      undecoded(url, error instanceof Error ? error.message : String(error));
      return undefined;
    }).finally(() => remoteLoads.delete(url));
    remoteLoads.set(url, load);
  }
  return load;
}

/** RGBA pixels, straight alpha, rows top to bottom (`createImageData`, `getImageData`, `putImageData`). */
export class ImageData {
  readonly data: Uint8ClampedArray;
  readonly colorSpace = "srgb";
  constructor(readonly width: number, readonly height: number, data?: Uint8ClampedArray) {
    if (!(Number.isInteger(width) && Number.isInteger(height) && width > 0 && height > 0)) throw new RangeError("ImageData needs a positive integer width and height");
    if (data && data.length !== width * height * 4) throw new RangeError(`ImageData: ${data.length} bytes for ${width}×${height}`);
    this.data = data ?? new Uint8ClampedArray(width * height * 4);
  }
}

/** What `measureText` reports, in CSS px from the text's alignment point and baseline. */
export interface TextMetrics {
  width: number;
  actualBoundingBoxLeft: number;
  actualBoundingBoxRight: number;
  actualBoundingBoxAscent: number;
  actualBoundingBoxDescent: number;
  fontBoundingBoxAscent: number;
  fontBoundingBoxDescent: number;
  emHeightAscent: number;
  emHeightDescent: number;
}

const measured = new Map<string, Float32Array>();

/** The text state a `TEXT_STYLE` op sets: its flags and caps (the op's header bytes 1 and 2), letter and word spacing in px, stretch. */
type TextStyle = readonly [number, number, number, number];
const PLAIN_TEXT: TextStyle = [0, 0, 0, 1];

/** Raw metrics from native: advance, ink left/right, ink ascent/descent, font ascent/descent. */
function measureNative(font: FontSpec, text: string, style: TextStyle = PLAIN_TEXT): Float32Array {
  const key = `${font.size}|${font.weight}|${font.italic ? 1 : 0}|${style.join()}|${font.family}|${text}`;
  const known = measured.get(key);
  if (known) return known;
  const metrics = measureUncached(font, text, style);
  if (measured.size >= 4096) measured.clear();
  measured.set(key, metrics);
  return metrics;
}

/**
 * How wide `text` lays out in `family` at `size` px and `weight`, as a `Text` of it does: its
 * advance, shaped natively. Not kept: a column's thousands of values would push out a canvas's.
 */
export function textAdvance(text: string, size: number, weight: number, family: string): number {
  return measureUncached({ size, weight, italic: false, family, smallCaps: false, stretch: "normal" }, text, PLAIN_TEXT)[0]!;
}

function measureUncached(font: FontSpec, text: string, style: TextStyle): Float32Array {
  const family = encoder.encode(font.family);
  const body = encoder.encode(text);
  const padded = (family.length + 3) & ~3;
  const input = new Uint8Array(32 + padded + body.length);
  const view = new DataView(input.buffer);
  view.setFloat32(0, font.size, true);
  view.setFloat32(4, font.weight, true);
  view.setUint32(8, font.italic ? 1 : 0, true);
  view.setUint32(12, style[0], true);
  view.setFloat32(16, style[1], true);
  view.setFloat32(20, style[2], true);
  view.setFloat32(24, style[3], true);
  view.setUint32(28, family.length, true);
  input.set(family, 32);
  input.set(body, 32 + padded);
  const out = new Uint8Array(28);
  if (canvasMeasureSymbol()(input, input.length, out) !== 0) throw new Error(`measureText failed for font ${JSON.stringify(font.family)}`);
  return new Float32Array(out.buffer);
}

/** The font's ascent and descent scaled to sum to its size: the em box `top`, `middle` and `bottom` sit on. */
function emBox(ascent: number, descent: number, size: number): [number, number] {
  const extent = ascent + descent;
  return extent > 0 ? [size * ascent / extent, size * descent / extent] : [size, 0];
}

/** How far below the alphabetic baseline the `textBaseline` line is (`baseline_shift` in native/src/canvas.rs). */
function baselineShift(baseline: Baseline, ascent: number, descent: number, size: number): number {
  const [emAscent, emDescent] = emBox(ascent, descent, size);
  switch (baseline) {
    case "top": return -emAscent;
    case "hanging": return -ascent * 0.8;
    case "middle": return -(emAscent - emDescent) / 2;
    case "ideographic": return descent;
    case "bottom": return emDescent;
    default: return 0;
  }
}

/** CSS `font` shorthand: style, variant, weight and width keywords in any order, size[/line-height], family. */
const FONT = /^\s*((?:[a-z0-9-]+\s+)*?)([\d.]+)px(?:\/[\d.]+\w*)?\s+(.+?)\s*$/i;

/** A `font` value's parts, its whole family list included; undefined when it is not a font. */
function fontParts(font: string): Omit<FontSpec, "weight"> & { weight: number | undefined } | undefined {
  const match = FONT.exec(font);
  if (!match) return undefined;
  const parts = { size: Number(match[2]), weight: undefined as number | undefined, italic: false, family: match[3]!, smallCaps: false, stretch: "normal" as FontStretch };
  const words = match[1]!.trim().split(/\s+/).filter(Boolean);
  const seen = new Set<string>();
  if (words.length > 4) return undefined;
  for (const word of words.map(word => word.toLowerCase())) {
    let kind: string;
    if (word === "normal") continue;
    if (word === "italic" || word === "oblique") { kind = "style"; parts.italic = true; }
    else if (word === "small-caps") { kind = "variant"; parts.smallCaps = true; }
    else if (word === "bold" || word === "bolder" || word === "lighter" || /^[1-9]00$/.test(word)) {
      kind = "weight";
      parts.weight = word === "bold" || word === "bolder" ? 700 : word === "lighter" ? 300 : Number(word);
    } else if (Object.hasOwn(STRETCHES, word)) { kind = "stretch"; parts.stretch = word as FontStretch; }
    else return undefined;
    if (seen.has(kind)) return undefined;
    seen.add(kind);
  }
  return parts;
}

export function parseCanvasFont(font: string): { fontStyle?: "italic"; fontWeight?: number; fontSize: number; fontFamily: string } {
  const parts = fontParts(font);
  if (!parts) return { fontSize: 10, fontFamily: "sans-serif" };
  return {
    ...(parts.italic ? { fontStyle: "italic" as const } : {}),
    ...(parts.weight !== undefined ? { fontWeight: parts.weight } : {}),
    fontSize: parts.size,
    fontFamily: parts.family.replace(/["']/g, "").split(",")[0]!.trim(),
  };
}

const fonts = new Map<string, FontSpec | null>();

/** The font a `font` value sets, with its whole family list; null when it is not a font. */
function fontSpec(font: string): FontSpec | null {
  let spec = fonts.get(font);
  if (spec !== undefined) return spec;
  const parts = fontParts(font);
  spec = parts && parts.size > 0 && parts.size <= 10_000 ? { ...parts, weight: parts.weight ?? 400 } : null;
  if (fonts.size >= 1024) fonts.clear();
  fonts.set(font, spec);
  return spec;
}

/** A `letterSpacing` or `wordSpacing` value as Chromium takes it: one CSS dimension token with a length unit. */
function parseLength(text: string): Length | undefined {
  const match = DIMENSION.exec(text);
  const unit = match?.[2]!.toLowerCase();
  if (!unit || !(Object.hasOwn(ABSOLUTE_LENGTHS, unit) || RELATIVE_LENGTHS.has(unit))) return undefined;
  const value = Math.fround(Number(match![1]));
  return Number.isFinite(value) ? { value, unit } : undefined;
}

/** A length as Chromium serializes it: six significant digits, trailing zeros dropped. */
function serializeLength({ value, unit }: Length): string {
  if (value === 0) return `0${unit}`;
  const digits = value.toPrecision(6);
  return `${digits.includes(".") && !digits.includes("e") ? digits.replace(/\.?0+$/, "") : digits}${unit}`;
}

/** A length in CSS px, font-relative units in `font`, as the text it spaces draws. */
function lengthPx({ value, unit }: Length, font: FontSpec): number {
  if (value === 0) return 0;
  let px: number;
  if (Object.hasOwn(ABSOLUTE_LENGTHS, unit)) px = value * ABSOLUTE_LENGTHS[unit]!;
  else if (unit === "em" || unit === "rem" || unit === "ic" || unit === "ric") px = value * font.size;
  // The x-height, the advance of "0" and the cap height, from the glyphs that show them.
  else if (unit === "ex" || unit === "rex") px = value * measureNative(font, "x")[3]!;
  else if (unit === "ch" || unit === "rch") px = value * measureNative(font, "0")[0]!;
  else if (unit === "cap" || unit === "rcap") px = value * measureNative(font, "H")[3]!;
  else px = 0;
  px = Math.fround(px);
  // The list holds finite numbers only.
  return Number.isFinite(px) ? px : 0;
}

const DEFAULT_FONT = "10px sans-serif";
const NO_SPACING: Length = { value: 0, unit: "px" };

/** The options `getContext("2d", settings)` takes (HTML's `CanvasRenderingContext2DSettings`). */
export interface CanvasRenderingContext2DSettings {
  /** False: the canvas is opaque, its bitmap opaque black where nothing drew. */
  alpha?: boolean;
  desynchronized?: boolean;
  colorSpace?: "srgb" | "display-p3";
  colorType?: "unorm8" | "float16";
  willReadFrequently?: boolean;
}

/** What `getContextAttributes` reports. */
export interface CanvasRenderingContext2DAttributes {
  alpha: boolean;
  colorSpace: "srgb";
  colorType: "unorm8";
  desynchronized: boolean;
  willReadFrequently: boolean;
}

/** `settings` as WebIDL converts the dictionary: booleans by truthiness, enum values checked. */
function contextAttributes(settings: CanvasRenderingContext2DSettings | null | undefined): CanvasRenderingContext2DAttributes {
  if (settings !== undefined && settings !== null && typeof settings !== "object" && typeof settings !== "function") {
    throw new TypeError("getContext settings must be an object");
  }
  const { alpha, desynchronized, colorSpace, colorType, willReadFrequently } = settings ?? {};
  if (colorSpace !== undefined && String(colorSpace) !== "srgb" && String(colorSpace) !== "display-p3") {
    throw new TypeError(`getContext: ${JSON.stringify(String(colorSpace))} is not a colorSpace`);
  }
  if (colorType !== undefined && String(colorType) !== "unorm8" && String(colorType) !== "float16") {
    throw new TypeError(`getContext: ${JSON.stringify(String(colorType))} is not a colorType`);
  }
  return { alpha: alpha === undefined || Boolean(alpha), colorSpace: "srgb", colorType: "unorm8", desynchronized: Boolean(desynchronized), willReadFrequently: Boolean(willReadFrequently) };
}
const IDENTITY: Matrix = [1, 0, 0, 1, 0, 0];

function defaultState(): CanvasState {
  return {
    fillStyle: "#000000", fillPaint: 0xff000000, strokeStyle: "#000000", strokePaint: 0xff000000,
    lineWidth: 1, lineCap: "butt", lineJoin: "miter", miterLimit: 10, globalAlpha: 1,
    font: DEFAULT_FONT, fontSpec: fontSpec(DEFAULT_FONT)!, textAlign: "start", textBaseline: "alphabetic",
    direction: "inherit", letterSpacing: "0px", letterSpacingLength: NO_SPACING, wordSpacing: "0px", wordSpacingLength: NO_SPACING,
    fontKerning: "auto", fontStretch: "normal", fontVariantCaps: "normal", textRendering: "auto",
    transform: [...IDENTITY], lineDash: [], lineDashOffset: 0, composite: 0, imageSmoothingEnabled: true, imageSmoothingQuality: "low",
    shadowColor: "rgba(0, 0, 0, 0)", shadowRgba: 0, shadowBlur: 0, shadowOffsetX: 0, shadowOffsetY: 0,
    filter: "none", filterWords: undefined, clip: UNCLIPPED,
  };
}

/** The 2D context. Its current path (`CanvasPath`) is in canvas space: points go through the transform as they are added. */
export class CanvasRenderingContext2D extends CanvasPath {
  private state = defaultState();
  private stack: CanvasState[] = [];
  /** The calls since the list was last taken: what native draws on the bitmap next. */
  private list = new Words(1024);
  /** The transform the list's last `TRANSFORM` op set. */
  private listTransform: Matrix = [...IDENTITY];
  /** The clip the list's `CLIP` and `UNCLIP` ops hold now. */
  private listClip: readonly Clip[] = UNCLIPPED;
  /** A `Path2D` in canvas space, as the transform places it. */
  private placedPath = new Words(256);
  /** The compositing the list's last `COMPOSITE` op set. */
  private listComposite = 0;
  /** The text state the list's last `TEXT_STYLE` op set. */
  private listTextStyle: TextStyle = PLAIN_TEXT;
  /** The shadow (RGBA, blur, x and y offsets; zeros for none) and filter the list's last `SHADOW` and `FILTER` ops set. */
  private listShadow = [0, 0, 0, 0];
  private listFilter: Uint32Array | undefined;
  /** The images the list names; it holds the `BitmapPixels` among them until native read them. */
  private images: SerializedCanvasImage[] = [];
  private imageIndex = new Map<unknown, number>();
  /** The pixels the list taken last names, held until the next take (it is sent once taken). */
  private sentPixels: BitmapPixels[] = [];
  /** An OffscreenCanvas's bitmap (canvas-engine.ts), and its pixels as `drawImage` took them last while it has not changed since. */
  private own: OwnBitmap | undefined;
  /** The remote images the list names that an OffscreenCanvas loads (`loadRemote`), by index: their bytes, undefined once failed. */
  private loads = new Map<number, Promise<ImageBytesSource | undefined>>();
  /** An OffscreenCanvas's lists waiting for remote images, oldest first, as a `<canvas>`'s lists wait for its app to fetch them. */
  private waiting: WaitingList[] = [];
  /** Whether `drawWaiting` runs, and what it settles once it drew the waiting lists. */
  private drawingWaiting = false;
  private waitingDrawn: Promise<void> = Promise.resolve();
  private scratch = new Words(16);
  /** Called once when the list changes after `takeChange` (`app.canvas` commits a frame). */
  onChange: (() => void) | undefined;
  private changed = false;
  /** The last clearing list taken, and its images: the same again draws the same pixels. */
  private committed: { bytes: Uint8Array; images: SerializedCanvasImage[] } | undefined;
  private size = { width: 0, height: 0 };
  /** The mounted canvas it draws (`app.canvas(id)`), and what its app does for it. */
  private canvasId: string | undefined;
  private host: CanvasHost | undefined;
  private attributes: CanvasRenderingContext2DAttributes;

  /** `settings`: the options `getContext("2d", settings)` takes (`getContextAttributes`). */
  constructor(width: number, height: number, settings?: CanvasRenderingContext2DSettings) {
    super();
    this.attributes = contextAttributes(settings);
    this.resize(width, height);
  }

  get width(): number { return this.size.width; }
  get height(): number { return this.size.height; }
  /** The mounted canvas it draws, as `app.canvas(id)` gives it, or its OffscreenCanvas (HTML's `ctx.canvas`, a `drawImage` source). */
  get canvas(): CanvasController | OffscreenCanvas | undefined {
    const offscreen = offscreens.get(this);
    if (offscreen) return offscreen;
    const id = this.canvasId;
    return id === undefined ? undefined : { id, getContext: () => this, ...canvasFiles(() => this) };
  }

  /**
   * The canvas's new `width` and `height` (whole pixels, as HTML truncates them): as in HTML,
   * the bitmap starts empty and the state (styles, transform, path, saved states) starts over.
   */
  resize(width: number, height: number): void {
    width = Math.trunc(width); height = Math.trunc(height);
    if (!(width >= 0 && height >= 0 && width <= MAX_SIDE && height <= MAX_SIDE)) throw new RangeError(`Invalid canvas size ${width}×${height}`);
    this.size = { width, height };
    this.state = defaultState();
    this.stack = [];
    this.beginPath();
    // An opaque canvas's bitmap starts over opaque black (once it has one: `attach`, `ownBitmap`).
    this.restart(!this.attributes.alpha);
    if (!this.attributes.alpha && (this.host || this.own)) this.markChanged();
  }

  /** HTML's `reset()`: the bitmap clears (to opaque black on an opaque canvas), and the state, saved states and path start over. */
  reset(): void {
    this.state = defaultState();
    this.stack = [];
    this.beginPath();
    this.restart(true);
    this.markChanged();
  }

  /** The settings the context was made with. Tarve's canvases are 8-bit sRGB whatever was asked. */
  getContextAttributes(): CanvasRenderingContext2DAttributes {
    return { ...this.attributes };
  }

  /** Always false: a Tarve canvas's bitmap lives in memory, apart from the GPU, and is never lost (no `contextlost` events). */
  isContextLost(): boolean {
    return false;
  }

  /**
   * HTML draws a focus ring around the path (the current one, or `path`) when `element` is
   * focused and a descendant of the canvas: its fallback content. A Tarve canvas has no fallback
   * content, so no element is one, and as the spec says for that case this draws nothing.
   */
  drawFocusIfNeeded(element: unknown): void;
  drawFocusIfNeeded(path: Path2D, element: unknown): void;
  drawFocusIfNeeded(...args: unknown[]): void {
    if (args.length === 0) throw new TypeError("drawFocusIfNeeded takes an element");
    if (args.length >= 2 && !(args[0] instanceof Path2D)) throw new TypeError("drawFocusIfNeeded: the path is not a Path2D");
    const element = args.length >= 2 ? args[1] : args[0];
    if (element === null || element === undefined || element instanceof Path2D) throw new TypeError("drawFocusIfNeeded: not an element");
  }

  /**
   * HTML's `scrollPathIntoView`: the scroll areas around the canvas scroll to show the box around
   * the path (the current one, or `path` under the transform), its top at the top of each and
   * moved sideways only as far as it takes, once native draws the calls before it. It needs no
   * fallback content: the box is a notional child of the canvas. An OffscreenCanvas, which no
   * element shows, has nothing to scroll.
   */
  scrollPathIntoView(path?: Path2D): void {
    if (path !== undefined && !(path instanceof Path2D)) throw new TypeError("scrollPathIntoView: the path is not a Path2D");
    if (offscreens.has(this)) return;
    const box = pathBounds(path === undefined ? this.path : this.placed(path), HIT_TOLERANCE);
    if (!box || !box.every(Number.isFinite)) return;
    const list = this.op(5);
    let n = list.length;
    list.u32[n++] = OP_REVEAL;
    for (const value of box) list.f32[n++] = value;
    list.length = n;
  }

  /** @internal `app.canvas(id)`: the context draws the mounted canvas `id`, through `host`. */
  attach(id: string, host: CanvasHost): void {
    this.canvasId = id;
    this.host = host;
    // An opaque canvas's bitmap is opaque black from the start.
    if (!this.attributes.alpha) this.markChanged();
  }

  get fillStyle() { return this.state.fillStyle; }
  set fillStyle(value) { const paint = paintOf(value); if (paint !== undefined) { this.state.fillStyle = value; this.state.fillPaint = paint; } }
  get strokeStyle() { return this.state.strokeStyle; }
  set strokeStyle(value) { const paint = paintOf(value); if (paint !== undefined) { this.state.strokeStyle = value; this.state.strokePaint = paint; } }
  get lineWidth() { return this.state.lineWidth; } set lineWidth(v) { if (v > 0 && Number.isFinite(v)) this.state.lineWidth = v; }
  get lineCap() { return this.state.lineCap; } set lineCap(v) { if (v in CAPS) this.state.lineCap = v; }
  get lineJoin() { return this.state.lineJoin; } set lineJoin(v) { if (v in JOINS) this.state.lineJoin = v; }
  get miterLimit() { return this.state.miterLimit; } set miterLimit(v) { if (v > 0 && Number.isFinite(v)) this.state.miterLimit = v; }
  get globalAlpha() { return this.state.globalAlpha; } set globalAlpha(v) { if (v >= 0 && v <= 1) this.state.globalAlpha = v; }
  get font() { return this.state.font; }
  /** As in Chromium, a font sets `fontVariantCaps` and `fontStretch` too, from its `small-caps` and width keywords. */
  set font(value) {
    const spec = fontSpec(value);
    if (!spec) return;
    this.state.font = value; this.state.fontSpec = spec;
    this.state.fontVariantCaps = spec.smallCaps ? "small-caps" : "normal"; this.state.fontStretch = spec.stretch;
  }
  get textAlign() { return this.state.textAlign; } set textAlign(v) { if (v in ALIGNS) this.state.textAlign = v; }
  get textBaseline() { return this.state.textBaseline; } set textBaseline(v) { if (v in BASELINES) this.state.textBaseline = v; }
  /**
   * The text's paragraph direction, which `textAlign` `start` and `end` follow. `inherit` is
   * `ltr`: a Tarve canvas has no element direction to inherit.
   */
  get direction(): Direction { return this.state.direction; } set direction(v: Direction) { if (Object.hasOwn(DIRECTIONS, v)) this.state.direction = v; }
  /**
   * Space after each character (`letterSpacing`) and each space (`wordSpacing`): a CSS length
   * (one dimension token, as Chromium takes it). Font-relative units follow the font as it is
   * when the text draws; line-height, viewport and container units are 0, as in Chromium.
   */
  get letterSpacing(): string { return this.state.letterSpacing; }
  set letterSpacing(value: string) {
    const length = parseLength(String(value));
    if (length) { this.state.letterSpacing = serializeLength(length); this.state.letterSpacingLength = length; }
  }
  get wordSpacing(): string { return this.state.wordSpacing; }
  set wordSpacing(value: string) {
    const length = parseLength(String(value));
    if (length) { this.state.wordSpacing = serializeLength(length); this.state.wordSpacingLength = length; }
  }
  /** `none` turns the font's kerning off; `auto` and `normal` keep it. */
  get fontKerning(): FontKerning { return this.state.fontKerning; } set fontKerning(v: FontKerning) { if (Object.hasOwn(KERNINGS, v)) this.state.fontKerning = v; }
  /** The font's width: a family's narrower or wider face, or a variable font's `wdth`. */
  get fontStretch(): FontStretch { return this.state.fontStretch; } set fontStretch(v: FontStretch) { if (Object.hasOwn(STRETCHES, v)) this.state.fontStretch = v; }
  /**
   * The font's caps features, or, as Blink does where the font has none, caps synthesized from
   * uppercase glyphs at 70% of the font size (titling caps are not synthesized).
   */
  get fontVariantCaps(): FontVariantCaps { return this.state.fontVariantCaps; }
  set fontVariantCaps(v: FontVariantCaps) { if (Object.hasOwn(VARIANT_CAPS, v)) this.state.fontVariantCaps = v; }
  /** `optimizeSpeed` turns common and contextual ligatures off, as in Blink; the others shape alike. */
  get textRendering(): TextRendering { return this.state.textRendering; }
  set textRendering(v: TextRendering) { if (Object.hasOwn(RENDERINGS, v)) this.state.textRendering = v; }
  get lineDashOffset() { return this.state.lineDashOffset; } set lineDashOffset(v) { if (Number.isFinite(v)) this.state.lineDashOffset = v; }
  /**
   * The shadow fills, strokes, texts and images cast: their alpha in `shadowColor`, offset and
   * blurred (a Gaussian of deviation `shadowBlur` / 2, at most 128 as in Chromium) in canvas
   * pixels, whatever the transform.
   * It shows when `shadowColor` is not transparent and it is blurred or offset.
   */
  get shadowColor() { return this.state.shadowColor; }
  set shadowColor(value: string) { const rgba = rgbaOf(String(value)); if (rgba !== undefined) { this.state.shadowColor = value; this.state.shadowRgba = rgba; } }
  get shadowBlur() { return this.state.shadowBlur; } set shadowBlur(v) { if (v >= 0 && Number.isFinite(v)) this.state.shadowBlur = v; }
  get shadowOffsetX() { return this.state.shadowOffsetX; } set shadowOffsetX(v) { if (Number.isFinite(v)) this.state.shadowOffsetX = v; }
  get shadowOffsetY() { return this.state.shadowOffsetY; } set shadowOffsetY(v) { if (Number.isFinite(v)) this.state.shadowOffsetY = v; }
  /**
   * CSS filter functions fills, strokes, texts and images draw through, each on its own, in
   * order: `blur`, `brightness`, `contrast`, `drop-shadow`, `grayscale`, `hue-rotate`, `invert`,
   * `opacity`, `saturate`, `sepia`, or `none`. Lengths are canvas pixels (absolute units, not
   * font- or viewport-relative ones); blurs stop at a deviation of 532, as in Chromium; `url()`
   * filters nothing. A value that is not a filter is ignored, as in HTML.
   */
  get filter() { return this.state.filter; }
  set filter(value: string) {
    const words = filterWords(String(value));
    if (words !== null) { this.state.filter = value; this.state.filterWords = words; }
  }
  /** How fills, strokes, texts and images combine with the bitmap; `putImageData` and `clearRect` ignore it. */
  get globalCompositeOperation(): string { return COMPOSITES[this.state.composite]!; }
  set globalCompositeOperation(value: string) {
    // "normal" is the blend mode that source-over composites with.
    const mode = value === "normal" ? 0 : COMPOSITES.indexOf(value as (typeof COMPOSITES)[number]);
    if (mode >= 0) this.state.composite = mode;
  }
  /**
   * Whether `drawImage` and patterns smooth their images (as Chromium's CPU canvas: an image
   * decoded from a file shown at half its size or less samples a smaller copy of itself,
   * whatever `imageSmoothingQuality`; a canvas or ImageBitmap shown smaller samples its mipmaps at
   * `medium` and `high`, and `high` shows it larger by a cubic); false: each takes the nearest pixel.
   */
  get imageSmoothingEnabled(): boolean { return this.state.imageSmoothingEnabled; }
  set imageSmoothingEnabled(value: boolean) { this.state.imageSmoothingEnabled = Boolean(value); }
  get imageSmoothingQuality(): ImageSmoothingQuality { return this.state.imageSmoothingQuality; }
  set imageSmoothingQuality(value: ImageSmoothingQuality) { if (SMOOTHING.has(value)) this.state.imageSmoothingQuality = value; }
  setLineDash(segments: number[]): void {
    if (segments.some(value => !(value >= 0 && Number.isFinite(value)))) return;
    this.state.lineDash = segments.length % 2 ? [...segments, ...segments] : [...segments];
  }
  getLineDash(): number[] { return [...this.state.lineDash]; }

  save(): void { this.stack.push({ ...this.state, transform: [...this.state.transform] as Matrix, lineDash: [...this.state.lineDash] }); }
  restore(): void { const state = this.stack.pop(); if (state) this.state = state; }

  setTransform(a: number, b: number, c: number, d: number, e: number, f: number): void {
    if ([a, b, c, d, e, f].every(Number.isFinite)) this.state.transform = [a, b, c, d, e, f];
  }
  resetTransform(): void { this.state.transform = [...IDENTITY]; }
  transform(a: number, b: number, c: number, d: number, e: number, f: number): void {
    if (![a, b, c, d, e, f].every(Number.isFinite)) return;
    const [A, B, C, D, E, F] = this.state.transform;
    this.state.transform = [A * a + C * b, B * a + D * b, A * c + C * d, B * c + D * d, A * e + C * f + E, B * e + D * f + F];
  }
  translate(x: number, y: number): void { this.transform(1, 0, 0, 1, x, y); }
  scale(x: number, y: number): void { this.transform(x, 0, 0, y, 0, 0); }
  rotate(angle: number): void { const c = Math.cos(angle), s = Math.sin(angle); this.transform(c, s, -s, c, 0, 0); }
  getTransform(): Matrix { return [...this.state.transform] as Matrix; }

  // Paths: points go through the transform as they are added, as in Canvas 2D.
  protected override pathMatrix(): Matrix { return this.state.transform; }
  beginPath(): void { this.path.length = 0; this.hasCurrent = false; this.pending = false; }

  createLinearGradient(x0: number, y0: number, x1: number, y1: number): CanvasGradient {
    if (![x0, y0, x1, y1].every(Number.isFinite)) throw new TypeError("createLinearGradient takes finite numbers");
    return new CanvasGradient("linear", [x0, y0, x1, y1]);
  }
  createRadialGradient(x0: number, y0: number, r0: number, x1: number, y1: number, r1: number): CanvasGradient {
    if (![x0, y0, r0, x1, y1, r1].every(Number.isFinite)) throw new TypeError("createRadialGradient takes finite numbers");
    if (r0 < 0 || r1 < 0) throw new RangeError("createRadialGradient radii must be non-negative");
    return new CanvasGradient("radial", [x0, y0, r0, x1, y1, r1]);
  }
  /** A gradient whose stops sweep clockwise around (x, y) from `startAngle` (radians from the x axis). */
  createConicGradient(startAngle: number, x: number, y: number): CanvasGradient {
    if (![startAngle, x, y].every(Number.isFinite)) throw new TypeError("createConicGradient takes finite numbers");
    return new CanvasGradient("conic", [startAngle, x, y]);
  }
  /**
   * A paint that tiles `image` (any `drawImage` source; ImageData goes through a canvas's
   * `putImageData`): `repeat` (or ""), `repeat-x`, `repeat-y` or `no-repeat`. As in HTML the
   * pattern holds the image as it is now: a mounted canvas is read back (an `onDraw` context,
   * which cannot read, draws it as it is when the list draws). An image still loading paints
   * once it is in.
   */
  createPattern(image: CanvasImageSource, repetition: string | null): CanvasPattern | null {
    let source = this.imageSource(image);
    const repeat = REPETITIONS[repetition === null || repetition === "" ? "repeat" : String(repetition)];
    if (repeat === undefined) throw new DOMException(`createPattern: invalid repetition ${JSON.stringify(repetition)}`, "SyntaxError");
    if (source.canvas !== undefined && this.host) {
      source = this.canvasPixels(image, source.canvas);
    } else {
      const serialized = source.image();
      // The pattern holds the pixels it took until nothing can name them.
      if (serialized instanceof BitmapPixels) serialized.hold();
      source = { ...source, image: () => serialized };
    }
    return new CanvasPattern(PATTERN, source, repeat);
  }

  /** Starts an op of `words` words; the list changed. */
  private op(words: number): Words {
    const list = this.list;
    list.ensure(words);
    this.markChanged();
    return list;
  }
  private markChanged(): void {
    if (this.changed) return;
    this.changed = true;
    this.onChange?.();
  }
  /** A `TRANSFORM` op when the transform differs from the one the list holds. */
  private syncTransform(): void {
    const now = this.state.transform, held = this.listTransform;
    if (now[0] === held[0] && now[1] === held[1] && now[2] === held[2] && now[3] === held[3] && now[4] === held[4] && now[5] === held[5]) return;
    const list = this.op(7);
    let n = list.length;
    list.u32[n++] = OP_TRANSFORM;
    for (let index = 0; index < 6; index++) list.f32[n++] = held[index] = now[index]!;
    list.length = n;
  }
  /** A `COMPOSITE` op when `globalCompositeOperation` differs from the one the list holds. */
  private syncComposite(): void {
    const mode = this.state.composite;
    if (mode === this.listComposite) return;
    const list = this.op(1);
    list.u32[list.length++] = OP_COMPOSITE | (mode << 8);
    this.listComposite = mode;
  }
  /** `SHADOW` and `FILTER` ops when the shadow or the filter differ from the ones the list holds. */
  private syncEffects(): void {
    const s = this.state, held = this.listShadow;
    const shows = s.shadowRgba >>> 24 !== 0 && (s.shadowBlur > 0 || s.shadowOffsetX !== 0 || s.shadowOffsetY !== 0);
    const rgba = shows ? s.shadowRgba : 0, blur = shows ? s.shadowBlur : 0;
    const x = shows ? s.shadowOffsetX : 0, y = shows ? s.shadowOffsetY : 0;
    if (held[0] !== rgba || held[1] !== blur || held[2] !== x || held[3] !== y) {
      const list = this.op(5);
      let n = list.length;
      list.u32[n++] = OP_SHADOW;
      list.u32[n++] = held[0] = rgba;
      list.f32[n++] = held[1] = blur;
      list.f32[n++] = held[2] = x;
      list.f32[n++] = held[3] = y;
      list.length = n;
    }
    const filter = s.filterWords;
    if (filter !== this.listFilter) {
      const list = this.op(2 + (filter?.length ?? 0));
      list.u32[list.length++] = OP_FILTER;
      if (filter) list.u32.set(filter, list.length);
      else list.u32[list.length] = 0;
      list.length += filter?.length ?? 1;
      this.listFilter = filter;
    }
  }
  /** How `source` samples now (native/src/canvas/sampling.rs). */
  private sampling(source: ImageSource): number {
    const s = this.state;
    return (s.imageSmoothingEnabled ? SMOOTHING.get(s.imageSmoothingQuality)! : SAMPLING_UNSMOOTHED) | (decodedFromFile(source) ? SAMPLING_DECODED : 0);
  }
  private paintWords(paint: Paint): number {
    if (paint instanceof CanvasPattern) return 10;
    return typeof paint === "number" ? 2 : 1 + paint.coords.length + 2 + paint.colours.length * 2;
  }
  private writePaint(list: Words, at: number, paint: Paint): number {
    const alpha = this.state.globalAlpha;
    if (typeof paint === "number") {
      list.u32[at] = 0;
      list.u32[at + 1] = withAlpha(paint, alpha);
      return at + 2;
    }
    if (paint instanceof CanvasPattern) {
      list.u32[at++] = PAINT_PATTERN;
      list.u32[at++] = this.imageIndexOf(paint.source);
      list.u32[at++] = paint.repetition | (this.sampling(paint.source) << 8);
      for (const value of paint.matrix) list.f32[at++] = value;
      list.f32[at++] = alpha;
      return at;
    }
    list.u32[at++] = GRADIENT_KINDS[paint.kind];
    for (const value of paint.coords) list.f32[at++] = value;
    list.f32[at++] = alpha;
    list.u32[at++] = paint.colours.length;
    for (const [offset, rgba] of paint.colours) {
      list.f32[at++] = offset;
      list.u32[at++] = rgba;
    }
    return at;
  }
  /** The path words `count` long from `words`, after their count. */
  private writePath(list: Words, at: number, words: Words): number {
    list.u32[at++] = words.length;
    list.u32.set(words.u32.subarray(0, words.length), at);
    return at + words.length;
  }
  private fillPath(words: Words, rule: number): void {
    const paint = this.state.fillPaint;
    if (words.length === 0) return;
    // An opaque fill over the whole canvas hides every pixel under it (and its shadow): the list
    // starts over from a cleared bitmap, as for a full clearRect. A filter may show them.
    if (this.state.composite === 0 && this.state.clip.length === 0 && !this.state.filterWords && this.list.length > HEADER_WORDS && typeof paint === "number" && withAlpha(paint, this.state.globalAlpha) >>> 24 === 255) {
      const quad = convexQuad(words);
      if (quad && this.holdsCanvas(quad)) this.restart(true);
    }
    if (typeof paint !== "number") this.syncTransform();
    this.syncComposite();
    this.syncClip();
    this.syncEffects();
    const list = this.op(1 + this.paintWords(paint) + 1 + words.length);
    let n = list.length;
    list.u32[n++] = OP_FILL | (rule << 8);
    n = this.writePaint(list, n, paint);
    list.length = this.writePath(list, n, words);
  }
  private strokePath(words: Words): void {
    const s = this.state, paint = s.strokePaint;
    if (words.length === 0) return;
    this.syncTransform();
    this.syncComposite();
    this.syncClip();
    this.syncEffects();
    const list = this.op(1 + this.paintWords(paint) + 4 + s.lineDash.length + 1 + words.length);
    let n = list.length;
    list.u32[n++] = OP_STROKE | (CAPS[s.lineCap] << 8) | (JOINS[s.lineJoin] << 16);
    n = this.writePaint(list, n, paint);
    list.f32[n++] = s.lineWidth;
    list.f32[n++] = s.miterLimit;
    list.f32[n++] = s.lineDashOffset;
    list.u32[n++] = s.lineDash.length;
    for (const dash of s.lineDash) list.f32[n++] = dash;
    list.length = this.writePath(list, n, words);
  }
  /** Fills the current path, or `path` through the transform. */
  fill(rule?: CanvasFillRule): void;
  fill(path: Path2D, rule?: CanvasFillRule): void;
  fill(path?: Path2D | CanvasFillRule, rule?: CanvasFillRule): void {
    if (path instanceof Path2D) this.fillPath(this.placed(path), fillRule(rule));
    else this.fillPath(this.path, fillRule(path));
  }
  /** Strokes the current path, or `path` through the transform. */
  stroke(path?: Path2D): void { this.strokePath(path ? this.placed(path) : this.path); }
  /**
   * Narrows the clip region to where the current path (or `path` through the transform) and the
   * clip so far both hold. Every drawing after it, `clearRect` included, paints inside it alone;
   * `putImageData` is not clipped. `save` and `restore` keep and give it back.
   */
  clip(rule?: CanvasFillRule): void;
  clip(path: Path2D, rule?: CanvasFillRule): void;
  clip(path?: Path2D | CanvasFillRule, rule?: CanvasFillRule): void {
    const [words, value] = path instanceof Path2D ? [this.placed(path), fillRule(rule)] : [this.path, fillRule(path)];
    if (!invert(this.state.transform)) return;
    this.state.clip = [...this.state.clip, { words: words.u32.slice(0, words.length), rule: value }];
  }
  /**
   * Whether the point (canvas space, whatever the transform) is in the area the current path (or
   * `path` through the transform) encloses under the rule; open subpaths count as closed and a
   * point on the path is in it.
   */
  isPointInPath(x: number, y: number, rule?: CanvasFillRule): boolean;
  isPointInPath(path: Path2D, x: number, y: number, rule?: CanvasFillRule): boolean;
  isPointInPath(first: Path2D | number, second: number, third?: number | CanvasFillRule, fourth?: CanvasFillRule): boolean {
    const path = first instanceof Path2D ? first : undefined;
    const [x, y, rule] = path ? [second, third as number, fourth] : [first as number, second, third];
    const value = fillRule(rule);
    const user = this.userPoint(x, y);
    if (!user) return false;
    // A path2D stays in user space and the point goes there, as Chromium tests it.
    return path ? fillContains(CanvasPath.wordsOf(path), undefined, user[0], user[1], value) : fillContains(this.path, undefined, Math.fround(x), Math.fround(y), value);
  }
  /**
   * Whether the point (canvas space) is in what `stroke` would paint of the current path (or
   * `path`) with the line style now: width, caps, joins, miter limit and dashes, in user space.
   */
  isPointInStroke(x: number, y: number): boolean;
  isPointInStroke(path: Path2D, x: number, y: number): boolean;
  isPointInStroke(first: Path2D | number, second: number, third?: number): boolean {
    const path = first instanceof Path2D ? first : undefined;
    const [x, y] = path ? [second, third as number] : [first as number, second];
    const user = this.userPoint(x, y);
    if (!user) return false;
    const s = this.state, [a, b, c, d] = s.transform;
    const pen = { width: s.lineWidth, cap: s.lineCap, join: s.lineJoin, miterLimit: s.miterLimit, dash: s.lineDash, dashOffset: s.lineDashOffset };
    // The pen is in user space: the current path goes back there.
    const words = path ? CanvasPath.wordsOf(path) : this.path, toUser = path ? undefined : invert(s.transform);
    return strokeContains(words, toUser, user[0], user[1], pen, HIT_TOLERANCE / Math.max(Math.hypot(a, b), Math.hypot(c, d)));
  }
  /** The canvas point (as f32, as Chromium takes it) in user space; undefined when it is not finite or the transform flattens the plane. */
  private userPoint(x: number, y: number): [number, number] | undefined {
    if (!Number.isFinite(x) || !Number.isFinite(y)) return undefined;
    const inverse = invert(this.state.transform);
    if (!inverse) return undefined;
    const [a, b, c, d, e, f] = inverse, px = Math.fround(x), py = Math.fround(y);
    return [a * px + c * py + e, b * px + d * py + f];
  }
  /** `path` in canvas space, as the transform places it (until the next call that places one). */
  private placed(path: Path2D): Words {
    this.placedPath.length = 0;
    return appendPlaced(CanvasPath.wordsOf(path), this.state.transform, this.placedPath);
  }
  /** `CLIP` and `UNCLIP` ops when the clip differs from the one the list holds: the clips they share stay. */
  private syncClip(): void {
    const now = this.state.clip, held = this.listClip;
    if (now === held) return;
    let kept = 0;
    while (kept < now.length && kept < held.length && now[kept] === held[kept]) kept++;
    if (held.length > kept) {
      const list = this.op(2);
      list.u32[list.length++] = OP_UNCLIP;
      list.u32[list.length++] = held.length - kept;
    }
    for (const { words, rule } of now.slice(kept)) {
      const list = this.op(2 + words.length);
      let n = list.length;
      list.u32[n++] = OP_CLIP | (rule << 8);
      list.u32[n++] = words.length;
      list.u32.set(words, n);
      list.length = n + words.length;
    }
    this.listClip = now;
  }
  /** A closed rectangle in canvas space, apart from the current path. */
  private rectWords(x: number, y: number, w: number, h: number): Words | undefined {
    if (![x, y, w, h].every(Number.isFinite)) return undefined;
    const [a, b, c, d, e, f] = this.state.transform;
    const words = this.scratch, u32 = words.u32, f32 = words.f32;
    const x1 = x + w, y1 = y + h;
    u32[0] = MOVE; f32[1] = a * x + c * y + e; f32[2] = b * x + d * y + f;
    u32[3] = LINE; f32[4] = a * x1 + c * y + e; f32[5] = b * x1 + d * y + f;
    u32[6] = LINE; f32[7] = a * x1 + c * y1 + e; f32[8] = b * x1 + d * y1 + f;
    u32[9] = LINE; f32[10] = a * x + c * y1 + e; f32[11] = b * x + d * y1 + f;
    u32[12] = CLOSE;
    words.length = 13;
    return words;
  }
  fillRect(x: number, y: number, w: number, h: number): void {
    if (w === 0 || h === 0) return;
    const words = this.rectWords(x, y, w, h);
    if (words) this.fillPath(words, 0);
  }
  strokeRect(x: number, y: number, w: number, h: number): void {
    const words = this.rectWords(x, y, w, h);
    if (words) this.strokePath(words);
  }
  /** Clears the bitmap's pixels in the rectangle (in any transform) to transparent black. */
  clearRect(x: number, y: number, w: number, h: number): void {
    if (![x, y, w, h].every(Number.isFinite) || w === 0 || h === 0) return;
    const [a, b, c, d, e, f] = this.state.transform;
    const quad = [x, y, x + w, y, x + w, y + h, x, y + h];
    for (let i = 0; i < 8; i += 2) {
      const px = quad[i]!, py = quad[i + 1]!;
      quad[i] = a * px + c * py + e;
      quad[i + 1] = b * px + d * py + f;
    }
    // A transform that flattens the plane clears nothing.
    if (!(Math.abs((quad[2]! - quad[0]!) * (quad[7]! - quad[1]!) - (quad[3]! - quad[1]!) * (quad[6]! - quad[0]!)) > 1e-12)) return;
    // All of it: what the list held is cleared too, so it starts over from a cleared bitmap.
    if (this.state.clip.length === 0 && this.holdsCanvas(quad)) {
      this.restart(true);
      this.markChanged();
      return;
    }
    this.syncClip();
    const list = this.op(9);
    let n = list.length;
    list.u32[n++] = OP_CLEAR;
    for (const value of quad) list.f32[n++] = value;
    list.length = n;
  }
  /** Whether the convex quad (canvas-space corners) holds the canvas: it holds its corners (just inside). */
  private holdsCanvas(quad: ArrayLike<number>): boolean {
    const eps = 1e-6, width = this.width, height = this.height;
    return quadHolds(quad, eps, eps, 0) && quadHolds(quad, width - eps, eps, 0) && quadHolds(quad, width - eps, height - eps, 0) && quadHolds(quad, eps, height - eps, 0);
  }
  /** The list holds no call: its header (`clears`: the list starts by clearing the bitmap), the identity transform, no images. */
  private restart(clears: boolean): void {
    const list = this.list;
    list.ensure(HEADER_WORDS);
    list.u32[0] = MAGIC; list.u32[1] = VERSION; list.u32[2] = this.width; list.u32[3] = this.height;
    list.u32[4] = (clears ? CLEARS : 0) | (this.attributes.alpha ? 0 : OPAQUE);
    list.length = HEADER_WORDS;
    this.listTransform = [...IDENTITY];
    this.listClip = UNCLIPPED;
    this.listTextStyle = PLAIN_TEXT;
    this.listComposite = 0;
    this.listShadow = [0, 0, 0, 0];
    this.listFilter = undefined;
    // Native will not read the calls dropped: the pixels they name go.
    releaseHeld(this.images);
    this.images = [];
    this.imageIndex.clear();
    this.loads.clear();
  }
  private text(text: string, x: number, y: number, maxWidth: number | undefined, stroke: boolean): void {
    if (!Number.isFinite(x) || !Number.isFinite(y) || (maxWidth !== undefined && !(maxWidth > 0 && Number.isFinite(maxWidth)))) return;
    const s = this.state;
    const style = stroke ? s.strokePaint : s.fillPaint;
    // Text takes a gradient's first stop; a pattern paints the glyphs (`TEXT_PAINT`).
    const colour = typeof style === "number" ? style : style instanceof CanvasGradient ? style.colours[0]?.[1] ?? 0 : 0xff000000;
    const content = String(text).replace(/[\t\n\f\r]/g, " ");
    if (!content) return;
    this.syncTransform();
    this.syncComposite();
    this.syncClip();
    this.syncEffects();
    if (style instanceof CanvasPattern) {
      const list = this.op(1 + this.paintWords(style));
      list.u32[list.length] = OP_TEXT_PAINT;
      list.length = this.writePaint(list, list.length + 1, style);
    }
    this.syncTextStyle();
    const font = s.fontSpec;
    const familyWords = (font.family.length * 3 + 3) >> 2, textWords = (content.length * 3 + 3) >> 2;
    const list = this.op(9 + 2 + familyWords + textWords);
    let n = list.length;
    list.u32[n++] = (OP_TEXT | (ALIGNS[s.textAlign] << 8) | (BASELINES[s.textBaseline] << 16) | ((stroke ? TEXT_STROKE : 0) | (maxWidth !== undefined ? TEXT_MAX_WIDTH : 0) | (font.italic ? TEXT_ITALIC : 0)) << 24) >>> 0;
    list.u32[n++] = withAlpha(colour, s.globalAlpha);
    list.f32[n++] = x; list.f32[n++] = y;
    list.f32[n++] = font.size; list.f32[n++] = font.weight;
    list.f32[n++] = maxWidth ?? 0; list.f32[n++] = s.lineWidth;
    n = writeString(list, n, font.family);
    list.length = writeString(list, n, content);
  }
  /** The text state as a `TEXT_STYLE` op sets it, spacing resolved in the current font. */
  private textStyle(): TextStyle {
    const s = this.state;
    const flags = (s.direction === "rtl" ? TEXT_STYLE_RTL : 0) | (s.fontKerning === "none" ? TEXT_STYLE_NO_KERNING : 0)
      | (s.textRendering === "optimizeSpeed" ? TEXT_STYLE_SPEED : 0);
    return [flags | (VARIANT_CAPS[s.fontVariantCaps] << 8), lengthPx(s.letterSpacingLength, s.fontSpec),
      lengthPx(s.wordSpacingLength, s.fontSpec), STRETCHES[s.fontStretch]];
  }
  /** A `TEXT_STYLE` op when the text state differs from the one the list holds. */
  private syncTextStyle(): void {
    const style = this.textStyle(), held = this.listTextStyle;
    if (style.every((value, index) => value === held[index])) return;
    const list = this.op(4);
    let n = list.length;
    list.u32[n++] = (OP_TEXT_STYLE | (style[0] << 8)) >>> 0;
    list.f32[n++] = style[1]; list.f32[n++] = style[2]; list.f32[n++] = style[3];
    list.length = n;
    this.listTextStyle = style;
  }
  fillText(text: string, x: number, y: number, maxWidth?: number): void { this.text(text, x, y, maxWidth, false); }
  strokeText(text: string, x: number, y: number, maxWidth?: number): void { this.text(text, x, y, maxWidth, true); }
  /** The text's advance and ink box in the current `font`, text state, `textAlign` and `textBaseline` (native shaping). */
  measureText(text: string): TextMetrics {
    const s = this.state;
    const [width, left, right, inkAscent, inkDescent, ascent, descent] = measureNative(s.fontSpec, String(text).replace(/[\t\n\f\r]/g, " "), this.textStyle());
    // `start` and `end` follow the direction.
    const rtl = s.direction === "rtl", align = s.textAlign;
    const alignX = align === "right" || (align === "end" && !rtl) || (align === "start" && rtl) ? -width! : align === "center" ? -width! / 2 : 0;
    const shift = baselineShift(s.textBaseline, ascent!, descent!, s.fontSpec.size);
    const [emAscent, emDescent] = emBox(ascent!, descent!, s.fontSpec.size);
    return {
      width: width!,
      actualBoundingBoxLeft: -(alignX + left!),
      actualBoundingBoxRight: alignX + right!,
      actualBoundingBoxAscent: inkAscent! + shift,
      actualBoundingBoxDescent: inkDescent! - shift,
      fontBoundingBoxAscent: ascent! + shift,
      fontBoundingBoxDescent: descent! - shift,
      emHeightAscent: emAscent + shift,
      emHeightDescent: emDescent - shift,
    };
  }
  /** drawImage(image, dx, dy[, dw, dh]) or drawImage(image, sx, sy, sw, sh, dx, dy, dw, dh). */
  drawImage(image: CanvasImageSource, ...args: number[]): void {
    if (args.length !== 2 && args.length !== 4 && args.length !== 8) throw new TypeError("drawImage takes 3, 5 or 9 arguments");
    if (!args.every(Number.isFinite)) return;
    const source = this.imageSource(image), canvas = source.canvas;
    // A canvas is drawn as its bitmap is now: its calls so far go first, and so do this list's
    // up to this one (it may be the source).
    if (canvas !== undefined) this.host?.commit(canvas);
    const index = this.imageIndexOf(source);
    this.syncTransform();
    this.syncComposite();
    this.syncClip();
    this.syncEffects();
    const list = this.op(11);
    let n = list.length;
    const flags = args.length === 8 ? IMAGE_SOURCE | IMAGE_SIZE : args.length === 4 ? IMAGE_SIZE : 0;
    list.u32[n++] = OP_IMAGE | (flags << 8) | (this.sampling(source) << 16);
    list.u32[n++] = index;
    list.f32[n++] = this.state.globalAlpha;
    const [dx, dy, dw, dh] = args.length === 8 ? args.slice(4) : args;
    list.f32[n++] = dx!; list.f32[n++] = dy!; list.f32[n++] = dw ?? 0; list.f32[n++] = dh ?? 0;
    for (let index = 0; index < 4; index++) list.f32[n++] = args.length === 8 ? args[index]! : 0;
    list.length = n;
    // Drawn before the source draws again.
    if (canvas !== undefined && this.canvasId !== undefined) this.host?.commit(this.canvasId);
  }
  createImageData(width: number | ImageData, height?: number): ImageData {
    if (width instanceof ImageData) return new ImageData(width.width, width.height);
    return new ImageData(Math.abs(Math.trunc(width)), Math.abs(Math.trunc(height ?? NaN)));
  }
  /** Replaces the pixels under `imageData` (or its dirty rect), untransformed and unblended. */
  putImageData(imageData: ImageData, dx: number, dy: number, dirtyX = 0, dirtyY = 0, dirtyWidth = imageData.width, dirtyHeight = imageData.height): void {
    if (![dx, dy, dirtyX, dirtyY, dirtyWidth, dirtyHeight].every(Number.isFinite)) return;
    dx = Math.trunc(dx); dy = Math.trunc(dy);
    let x0 = Math.trunc(dirtyX), y0 = Math.trunc(dirtyY), x1 = x0 + Math.trunc(dirtyWidth), y1 = y0 + Math.trunc(dirtyHeight);
    if (x1 < x0) [x0, x1] = [x1, x0];
    if (y1 < y0) [y0, y1] = [y1, y0];
    x0 = Math.max(x0, 0, -dx); y0 = Math.max(y0, 0, -dy);
    x1 = Math.min(x1, imageData.width, this.width - dx); y1 = Math.min(y1, imageData.height, this.height - dy);
    if (x1 <= x0 || y1 <= y0) return;
    const width = x1 - x0, height = y1 - y0;
    const left = dx + x0, top = dy + y0;
    const list = this.op(5 + width * height);
    let n = list.length;
    list.u32[n++] = OP_PIXELS;
    list.u32[n++] = left >>> 0; list.u32[n++] = top >>> 0;
    list.u32[n++] = width; list.u32[n++] = height;
    const bytes = new Uint8Array(list.u32.buffer, n * 4, width * height * 4);
    const data = imageData.data, rowBytes = width * 4;
    for (let row = 0; row < height; row++) {
      const from = ((y0 + row) * imageData.width + x0) * 4;
      bytes.set(data.subarray(from, from + rowBytes), row * rowBytes);
    }
    list.length = n + width * height;
  }
  /**
   * The bitmap's pixels in the rect (a negative width or height reaches left or up), straight
   * alpha, transparent black outside the bitmap; the calls made so far are drawn first. A mounted
   * canvas's context (`app.canvas(id).getContext("2d")`) and an OffscreenCanvas's have a bitmap
   * to read; an `onDraw` context has none.
   */
  getImageData(sx: number, sy: number, sw: number, sh: number): ImageData {
    if (![sx, sy, sw, sh].every(Number.isFinite)) throw new TypeError("getImageData takes finite numbers");
    let x = Math.trunc(sx), y = Math.trunc(sy), width = Math.trunc(sw), height = Math.trunc(sh);
    if (width === 0 || height === 0) throw new RangeError("getImageData: the width and height must not be zero");
    if (width < 0) { x += width; width = -width; }
    if (height < 0) { y += height; height = -height; }
    if (width > MAX_SIDE || height > MAX_SIDE) throw new RangeError(`getImageData: ${width}×${height} is too large`);
    let rgba: Uint8Array;
    if (this.own) {
      this.flush();
      rgba = this.own.engine.read(this.own.handle, x, y, width, height);
    } else {
      if (!this.host || this.canvasId === undefined) throw new Error("getImageData reads a mounted canvas or an OffscreenCanvas: draw through app.canvas(id).getContext(\"2d\")");
      rgba = this.host.read(this.canvasId, x, y, width, height);
    }
    return new ImageData(width, height, new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength));
  }

  /** The list so far (a view of the context's buffer until it draws again). */
  private listBytes(): Uint8Array {
    return new Uint8Array(this.list.u32.buffer, 0, this.list.length * 4);
  }
  private listOf(bytes: Uint8Array): NativeCanvasList {
    return { list: new NativeBytes(bytes, undefined, true), ...(this.images.length ? { images: [...this.images] } : {}) };
  }
  /** The calls so far as a node's `canvas` prop (a copy). */
  payload(): NativeCanvasList {
    return this.listOf(this.listBytes().slice());
  }
  /**
   * `app.canvas` at a frame: the calls since the last take, to draw on the bitmap, or undefined
   * when there are none, or when they clear it and draw what the last list taken did (a static
   * canvas redrawn each frame sends nothing). The next call starts a new list and calls
   * `onChange` again.
   */
  takeChange(): NativeCanvasList | undefined {
    if (!this.changed) return undefined;
    this.changed = false;
    const bytes = this.listBytes(), last = this.committed;
    const clears = (this.list.u32[4]! & CLEARS) !== 0;
    let sent: NativeCanvasList | undefined;
    if (!(clears && last && last.images.length === this.images.length && last.images.every((image, index) => image === this.images[index]) && sameBytes(last.bytes, bytes))) {
      const copy = bytes.slice();
      // Only a list that clears the bitmap draws the same pixels again from the same calls.
      this.committed = clears ? { bytes: copy, images: [...this.images] } : undefined;
      sent = this.listOf(copy);
    }
    // Native read the pixels the last list taken names when it was sent; this one's go with the
    // next take, as it is sent once taken.
    for (const pixels of this.sentPixels) pixels.release();
    this.sentPixels = this.images.filter((image): image is BitmapPixels => image instanceof BitmapPixels);
    this.images = [];
    this.restart(false);
    return sent;
  }
  /** Native drew another list on the bitmap (a render sent the element's own): the next clearing list goes even if it is the one taken last. */
  forgetTaken(): void {
    this.committed = undefined;
  }
  /**
   * @internal An OffscreenCanvas's context: it draws a native bitmap of its own (canvas-engine.ts),
   * on which its calls are rasterized once, when its pixels are read or by the end of the task.
   */
  ownBitmap(): void {
    this.own = { ...newBitmap(this, this.width, this.height), snapshot: undefined };
    this.onChange = () => queueMicrotask(() => this.flush());
    // An opaque canvas's bitmap is opaque black from the start.
    if (!this.attributes.alpha) this.markChanged();
  }
  /** @internal What encodes its pixels as a file: its own bitmap's engine, else the one bitmaps are drawn on. */
  engine(): CanvasEngine {
    return this.own?.engine ?? canvasEngine();
  }
  /**
   * @internal An OffscreenCanvas's calls so far, rasterized onto its bitmap: whether there were
   * any. A list naming a remote image still loading waits, and the lists after it, as on a
   * `<canvas>`: they are drawn in order once it is in (or failed); reads meanwhile see the bitmap
   * without them.
   */
  flush(): boolean {
    const own = this.own;
    if (!own || !this.changed) return false;
    this.changed = false;
    const waiting = this.waiting;
    // A list that clears the bitmap (a new size does) leaves nothing of what the lists waiting before it would draw.
    if (waiting.length && (this.list.u32[4]! & CLEARS) !== 0) for (const list of waiting.splice(0)) releaseHeld(list.images);
    if (this.loads.size || waiting.length) {
      waiting.push({ bytes: this.listBytes().slice(), images: this.images, loads: this.loads });
      this.images = [];
      this.loads = new Map();
      this.restart(false);
      if (!this.drawingWaiting) this.waitingDrawn = this.drawWaiting(own);
      return true;
    }
    try {
      this.drawList(own, this.listBytes(), this.images);
    } finally {
      this.restart(false);
    }
    return true;
  }
  private drawList(own: OwnBitmap, bytes: Uint8Array, images: SerializedCanvasImage[]): void {
    try {
      const warnings = own.engine.draw(own.handle, bytes, images.length ? encodingFor(own.engine, () => JSON.stringify(images)) : "[]");
      if (warnings) console.warn(`[tarve] OffscreenCanvas: ${warnings}`);
    } finally {
      own.snapshot?.release();
      own.snapshot = undefined;
    }
  }
  /** Draws the waiting lists in order, each once the remote images it names are in (or failed). */
  private async drawWaiting(own: OwnBitmap): Promise<void> {
    this.drawingWaiting = true;
    try {
      for (let list = this.waiting[0]; list; list = this.waiting[0]) {
        for (const [index, load] of list.loads) {
          const source = await load;
          if (source) list.images[index] = serializeImageSource(source) as SerializedCanvasImage;
        }
        list.loads.clear();
        // A clearing list dropped it meanwhile.
        if (this.waiting[0] !== list) continue;
        this.waiting.shift();
        try {
          this.drawList(own, list.bytes, list.images);
        } finally {
          releaseHeld(list.images);
        }
      }
    } finally {
      this.drawingWaiting = false;
    }
  }
  /** @internal Settles once the lists of an OffscreenCanvas waiting for remote images now are drawn. */
  loaded(): Promise<void> {
    this.flush();
    return this.waitingDrawn;
  }
  /** @internal An OffscreenCanvas's pixels now, as `drawImage` and `createPattern` take them: its calls so far go first. */
  bitmapPixels(): BitmapPixels {
    const own = this.own!;
    this.flush();
    return own.snapshot ??= new BitmapPixels(own.engine, own.engine.snapshot(own.handle), this.width, this.height);
  }
  /** @internal `transferToImageBitmap`: the pixels, its calls so far drawn first; the bitmap starts over transparent, the state stays. */
  transferPixels(): BitmapPixels {
    const own = this.own!;
    this.flush();
    own.snapshot?.release();
    own.snapshot = undefined;
    return new BitmapPixels(own.engine, own.engine.transfer(own.handle), this.width, this.height);
  }
  /** @internal An OffscreenCanvas resized: its bitmap starts over transparent. */
  clearBitmap(): void {
    this.restart(true);
    this.markChanged();
  }
  /** A `drawImage` or `createPattern` source as a list names it. */
  private imageSource(image: CanvasImageSource): ImageSource {
    const bitmap = bitmapSource(image);
    if (bitmap) return { key: bitmap, image: () => bitmap, canvas: undefined };
    const canvas = this.canvasSource(image);
    // An OffscreenCanvas draws a mounted canvas's pixels as they are now.
    if (canvas !== undefined && this.own) return this.canvasPixels(image, canvas);
    const key = canvas !== undefined ? `canvas:${canvas}` : typeof image === "object" && image !== null && "src" in image && !("rgba" in image) ? (image as { src: ImageProps["src"] }).src : image as ImageProps["src"];
    return { key, canvas, image: () => {
      const serialized = canvas !== undefined ? { canvas } : serializeImageSource(key as ImageProps["src"]);
      return "path" in serialized ? { path: nativeAssetPath(serialized.path) } : serialized;
    } };
  }
  /** The mounted canvas `id` (`image`, or its context) as an image of its pixels now, read back from its app. */
  private canvasPixels(image: CanvasImageSource, id: string): ImageSource {
    const canvas = image instanceof CanvasRenderingContext2D ? image : (image as CanvasController).getContext("2d");
    if (canvas.width === 0 || canvas.height === 0) throw new DOMException("The image is an empty canvas", "InvalidStateError");
    // A mounted canvas's context is its app's (`attach`).
    const rgba = canvas.host!.read(id, 0, 0, canvas.width, canvas.height);
    const snapshot = serializeImageSource({ rgba, width: canvas.width, height: canvas.height }) as SerializedCanvasImage;
    return { key: snapshot, image: () => snapshot, canvas: undefined };
  }
  /** The index of `source` in the list's images: each source is named once per list. */
  private imageIndexOf(source: ImageSource): number {
    let index = this.imageIndex.get(source.key);
    if (index === undefined) {
      const image = source.image();
      if (image instanceof BitmapPixels) image.hold();
      index = this.images.push(image) - 1;
      this.imageIndex.set(source.key, index);
      if (this.own && typeof source.key === "string" && REMOTE_URL.test(source.key)) this.loadRemote(source.key, index);
    }
    return index;
  }
  /**
   * A remote image an OffscreenCanvas draws, which no app's tree fetches for it: its bytes
   * `loadImageSource` holds, else the list waits for them (`flush`). Named by URL, as it stays
   * where nothing fetches or once it failed, it is an image not decoded: as in HTML, it draws nothing.
   */
  private loadRemote(url: string, index: number): void {
    const held = heldImageSource(url);
    if (held) this.images[index] = serializeImageSource(held) as SerializedCanvasImage;
    else if (typeof fetch !== "function") undecoded(url, "this runtime has no fetch to load it");
    else if (!failedRemote.has(url)) this.loads.set(index, remoteImage(url));
  }
  /** `drawImage` of a canvas: its id (a context only when mounted). */
  private canvasSource(image: unknown): string | undefined {
    if (image instanceof CanvasRenderingContext2D) {
      if (image.canvasId === undefined) throw new TypeError("drawImage draws a mounted canvas: its app.canvas(id) or that context");
      return image.canvasId;
    }
    if (typeof image === "object" && image !== null && "getContext" in image && typeof (image as CanvasController).id === "string") return (image as CanvasController).id;
    return undefined;
  }
}

/** The OffscreenCanvas each of their contexts draws (`ctx.canvas`). */
const offscreens = new WeakMap<CanvasRenderingContext2D, OffscreenCanvas>();

/** A canvas side as WebIDL's `[EnforceRange] unsigned long long` takes it. */
function canvasSide(value: number, name: string): number {
  const number = Number(value);
  if (!Number.isFinite(number) || number <= -1) throw new TypeError(`OffscreenCanvas ${name} must be a finite number of at least 0, not ${value}`);
  return Math.trunc(number);
}

/**
 * HTML's `OffscreenCanvas`: a `width`×`height` bitmap that no element shows, drawn by its "2d"
 * context. As a `<canvas>`'s, the bitmap is native pixels each call is drawn on once, with the
 * same rasterizer, whether or not an app runs: by Tarve's native library (with Bun on Android,
 * in the activity's process, over the bridge), or by @tarve/headless's runtime once loaded (its
 * trees then read the pixels by handle). `drawImage`, `createPattern` and `getImageData` take its
 * pixels as they are when called, its calls so far drawn first; `transferToImageBitmap` hands
 * them to an `ImageBitmap`. Its pixels go once nothing holds it or its context.
 *
 * An http(s) image URL it draws is loaded here, through `loadImageSource` and its cache: as on a
 * `<canvas>`, the calls from the one naming it wait until it is in, then draw in order. Where
 * nothing fetches (no `fetch`), or once it failed, it is an image not decoded and, as in HTML,
 * draws nothing (with a warning): draw `createImageBitmap(blob)` of its bytes instead.
 */
export class OffscreenCanvas {
  private context: CanvasRenderingContext2D | undefined;
  private size: { width: number; height: number };
  constructor(width: number, height: number) {
    this.size = { width: canvasSide(width, "width"), height: canvasSide(height, "height") };
  }
  get width(): number { return this.size.width; }
  /** As in HTML, a new size empties the bitmap and resets the context's state. */
  set width(value: number) {
    this.size.width = canvasSide(value, "width");
    this.resized();
  }
  get height(): number { return this.size.height; }
  set height(value: number) {
    this.size.height = canvasSide(value, "height");
    this.resized();
  }
  private resized(): void {
    this.context?.resize(this.size.width, this.size.height);
    this.context?.clearBitmap();
  }
  /**
   * Its "2d" context (the same one each time, made with the first call's `settings`); null for
   * the context types Tarve has not. Throws NotSupportedError with neither Tarve's native library
   * nor @tarve/headless's runtime loaded.
   */
  getContext(type: "2d", settings?: CanvasRenderingContext2DSettings): CanvasRenderingContext2D;
  getContext(type: string, settings?: CanvasRenderingContext2DSettings): CanvasRenderingContext2D | null;
  getContext(type: string, settings?: CanvasRenderingContext2DSettings): CanvasRenderingContext2D | null {
    if (type !== "2d") {
      if (type === "bitmaprenderer" || type === "webgl" || type === "webgl2" || type === "webgpu") return null;
      throw new TypeError(`OffscreenCanvas getContext: unknown context type ${JSON.stringify(type)}`);
    }
    if (!this.context) {
      const context = new CanvasRenderingContext2D(this.size.width, this.size.height, settings);
      context.ownBitmap();
      offscreens.set(context, this);
      this.context = context;
    }
    return this.context;
  }
  /** Its pixels as an ImageBitmap; its bitmap starts over, transparent (its context's state stays). */
  transferToImageBitmap(): ImageBitmap {
    if (!this.context) throw new DOMException("transferToImageBitmap: the OffscreenCanvas has no context", "InvalidStateError");
    return new ImageBitmap(IMAGE_BITMAP, this.context.transferPixels());
  }
  /**
   * HTML's `convertToBlob`: its pixels as they are now, as a Blob of the file `toDataURL` writes
   * for `type` and `quality` (see `CanvasController.toDataURL`). Rejects with IndexSizeError for a
   * bitmap of no pixels.
   */
  convertToBlob(options?: { type?: string; quality?: number } | null): Promise<Blob> {
    if (this.size.width === 0 || this.size.height === 0) return Promise.reject(new DOMException("convertToBlob: the OffscreenCanvas has no pixels", "IndexSizeError"));
    let file: () => { bytes: Uint8Array<ArrayBuffer>; type: string };
    try {
      file = bitmapFile(this.getContext("2d"), options?.type, options?.quality)!;
    } catch (error) {
      return Promise.reject(error);
    }
    return new Promise((resolve, reject) => setTimeout(() => {
      try {
        const { bytes, type } = file();
        resolve(new Blob([bytes], { type }));
      } catch (error) {
        reject(new DOMException(`convertToBlob: ${error instanceof Error ? error.message : String(error)}`, "EncodingError"));
      }
    }, 0));
  }
}

const IMAGE_BITMAP = Symbol("ImageBitmap");

/**
 * HTML's `ImageBitmap`, as `OffscreenCanvas.transferToImageBitmap` makes it: native pixels that
 * `drawImage` and `createPattern` take. `close()` lets them go at once; unclosed, they go once
 * nothing holds it.
 */
export class ImageBitmap {
  private held: BitmapPixels | undefined;
  /** @internal */
  constructor(token: typeof IMAGE_BITMAP, pixels: BitmapPixels) {
    if (token !== IMAGE_BITMAP) throw new TypeError("Illegal constructor");
    this.held = pixels;
  }
  /** 0 once closed. */
  get width(): number { return this.held?.width ?? 0; }
  get height(): number { return this.held?.height ?? 0; }
  /** Lets its pixels go (a drawing that took them keeps them): drawing it throws from then on. */
  close(): void {
    this.held?.release();
    this.held = undefined;
  }
  /** @internal Its pixels (`bitmapSource`); undefined once closed. */
  pixels(): BitmapPixels | undefined { return this.held; }
}

/**
 * The pixels of an OffscreenCanvas (or its context) or an ImageBitmap as an image source takes
 * them now; undefined for other sources. One without pixels to draw throws, as in HTML.
 */
function bitmapSource(image: unknown): BitmapPixels | undefined {
  const source = image instanceof CanvasRenderingContext2D ? offscreens.get(image) : image;
  if (!(source instanceof OffscreenCanvas || source instanceof ImageBitmap)) return undefined;
  if (source instanceof ImageBitmap && !source.pixels()) throw new DOMException("The image is a closed ImageBitmap", "InvalidStateError");
  if (source.width === 0 || source.height === 0) throw new DOMException(`The image is an empty ${source instanceof ImageBitmap ? "ImageBitmap" : "canvas"}`, "InvalidStateError");
  return source instanceof ImageBitmap ? source.pixels() : source.getContext("2d").bitmapPixels();
}

/** The file types `toDataURL`, `toBlob` and `convertToBlob` write: any other is written as PNG, as HTML allows. */
const FILE_TYPES = new Set(["image/png", "image/jpeg", "image/webp"]);

/**
 * The bitmap of `context` as it is now, to encode as the file `type` and `quality` ask for
 * (undefined for a bitmap of no pixels). Its calls so far are drawn first.
 */
function bitmapFile(context: CanvasRenderingContext2D, type: unknown, quality: unknown): (() => { bytes: Uint8Array<ArrayBuffer>; type: string }) | undefined {
  const { width, height } = context;
  if (width === 0 || height === 0) return undefined;
  const asked = type === undefined ? "image/png" : String(type).toLowerCase();
  const file = FILE_TYPES.has(asked) ? asked : "image/png";
  const level = typeof quality === "number" && quality >= 0 && quality <= 1 ? quality : NaN;
  const data = context.getImageData(0, 0, width, height).data, engine = context.engine();
  const rgba = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  return () => ({ bytes: engine.encode(rgba, width, height, file, level), type: file });
}

/** `toDataURL` and `toBlob` of the mounted canvas whose context `context` gives (`app.canvas(id)`, `ctx.canvas`). */
export function canvasFiles(context: () => CanvasRenderingContext2D): Pick<CanvasController, "toDataURL" | "toBlob"> {
  return {
    toDataURL(type, quality) {
      const file = bitmapFile(context(), type, quality)?.();
      return file ? `data:${file.type};base64,${base64(file.bytes)}` : "data:,";
    },
    toBlob(callback, type, quality) {
      if (typeof callback !== "function") throw new TypeError("toBlob takes a callback");
      const file = bitmapFile(context(), type, quality);
      setTimeout(() => {
        let blob: Blob | null = null;
        // As in HTML, a bitmap that cannot be encoded gives null.
        try {
          if (file) {
            const { bytes, type } = file();
            blob = new Blob([bytes], { type });
          }
        } catch {
          blob = null;
        }
        callback(blob);
      }, 0);
    },
  };
}

/** createImageBitmap's options, as HTML's `ImageBitmapOptions`. */
export interface ImageBitmapOptions {
  /**
   * An image file shows turned as its EXIF orientation says, the crop rect in the turned image;
   * `"flipY"` turns the result upside down. HTML's enum has no `"none"` (renamed `"from-image"`,
   * to come back meaning something else): it is a TypeError.
   */
  imageOrientation?: "from-image" | "flipY";
  /**
   * How it scales the pixels: `"none"` with straight alpha, the others premultiplied; an
   * ImageData's straight alpha whatever it says, as in Chromium. A canvas draws them
   * premultiplied either way.
   */
  premultiplyAlpha?: "none" | "premultiply" | "default";
  /** Tarve's pixels are sRGB: either converts nothing. */
  colorSpaceConversion?: "none" | "default";
  /** The size to scale to: one alone keeps the rect's proportions, rounding up. */
  resizeWidth?: number;
  resizeHeight?: number;
  /** `"pixelated"` takes the nearest pixel, `"low"` (default) and `"medium"` filter linearly, `"high"` with cubics. */
  resizeQuality?: "pixelated" | "low" | "medium" | "high";
}

/** What createImageBitmap takes: what `drawImage` does, an `ImageData`, or a `Blob` of an image file. */
export type ImageBitmapSource = CanvasImageSource | ImageData | Blob;

/**
 * An image createImageBitmap makes an ImageBitmap of, as native/src/tree/image_bitmaps.rs takes
 * it; `straight` when its pixels are straight alpha (an ImageData's), as Chromium scales them
 * whatever `premultiplyAlpha` says.
 */
interface BitmapInput { request: Record<string, unknown>; bytes: Uint8Array; engine?: CanvasEngine; straight?: boolean }
const NO_BYTES = new Uint8Array(0);

/** A WebIDL enum option: its value, undefined when absent. */
function choice(name: string, value: unknown, allowed: readonly string[]): string | undefined {
  if (value === undefined) return undefined;
  const text = String(value);
  if (!allowed.includes(text)) throw new TypeError(`createImageBitmap: ${name} is one of ${allowed.map(item => JSON.stringify(item)).join(", ")}, not ${JSON.stringify(text)}`);
  return text;
}

/** `resizeWidth` or `resizeHeight`, an `[EnforceRange] unsigned long`: undefined when absent. */
function resizeSide(name: string, value: unknown): number | undefined {
  if (value === undefined) return undefined;
  const number = Number(value);
  if (!Number.isFinite(number) || number <= -1 || number >= 2 ** 32) throw new TypeError(`createImageBitmap: ${name} is a whole number from 0, not ${String(value)}`);
  const side = Math.trunc(number);
  if (side === 0) throw new DOMException(`createImageBitmap: ${name} is 0`, "InvalidStateError");
  return side;
}

/**
 * What createImageBitmap makes an ImageBitmap of: pixels held by handle, read now; pixels read
 * now (an ImageData, a mounted canvas); an image file, by path or bytes, or once a Blob is read or
 * a URL fetched.
 */
function bitmapInput(image: unknown): BitmapInput | Promise<BitmapInput> {
  const pixels = bitmapSource(image);
  if (pixels) return { request: { bitmap: pixels.handle }, bytes: NO_BYTES, engine: pixels.engine };
  if (image instanceof ImageData) return { request: { pixels: [image.width, image.height] }, bytes: new Uint8Array(image.data.buffer, image.data.byteOffset, image.data.byteLength), straight: true };
  if (typeof Blob === "function" && image instanceof Blob) return image.arrayBuffer().then(buffer => ({ request: {}, bytes: new Uint8Array(buffer) }));
  const mounted = image instanceof CanvasRenderingContext2D ? image
    : typeof image === "object" && image !== null && "getContext" in image && typeof (image as CanvasController).id === "string" ? (image as CanvasController).getContext("2d") : undefined;
  if (mounted) {
    if (mounted.width === 0 || mounted.height === 0) throw new DOMException("createImageBitmap: the canvas has no pixels", "InvalidStateError");
    const data = mounted.getImageData(0, 0, mounted.width, mounted.height).data;
    return { request: { pixels: [mounted.width, mounted.height] }, bytes: new Uint8Array(data.buffer, data.byteOffset, data.byteLength) };
  }
  const src = typeof image === "object" && image !== null && "src" in image && !("rgba" in image) ? (image as { src: unknown }).src : image;
  if (typeof src === "string" && /^https?:\/\//i.test(src)) return loadImageSource(src).then(file => ({ request: {}, bytes: file.bytes }));
  if (!(typeof src === "string" || src instanceof Uint8Array || (typeof src === "object" && src !== null && ("bytes" in src || "rgba" in src)))) {
    throw new TypeError("createImageBitmap takes an image, a canvas, an OffscreenCanvas, an ImageBitmap, an ImageData or a Blob");
  }
  const serialized = serializeImageSource(src as ImageProps["src"]);
  return { request: { source: "path" in serialized ? { path: nativeAssetPath(serialized.path) } : serialized }, bytes: NO_BYTES };
}

/**
 * HTML's `createImageBitmap`: an ImageBitmap of `image`'s pixels as they are now (an image
 * file's at its own size), or of the `sx`, `sy`, `sw`, `sh` rect of them (transparent black where
 * it lies off them; a negative width or height reaches left or up), scaled and turned as
 * `options` ask. Rejects with InvalidStateError for an image that does not decode or has no
 * pixels (a closed ImageBitmap, a canvas of no size), or that would be larger than an image may
 * be (16384 pixels a side, 64 MiB).
 */
export function createImageBitmap(image: ImageBitmapSource, options?: ImageBitmapOptions): Promise<ImageBitmap>;
export function createImageBitmap(image: ImageBitmapSource, sx: number, sy: number, sw: number, sh: number, options?: ImageBitmapOptions): Promise<ImageBitmap>;
export function createImageBitmap(image: ImageBitmapSource, ...rest: unknown[]): Promise<ImageBitmap> {
  try {
    if ((rest.length > 1 && rest.length < 4) || rest.length > 5) throw new TypeError(`createImageBitmap takes 1, 2, 5 or 6 arguments, not ${rest.length + 1}`);
    // The rect's numbers are WebIDL `long`s.
    const rect = rest.length >= 4 ? rest.slice(0, 4).map(value => Number(value) | 0) : undefined;
    if (rect && (rect[2] === 0 || rect[3] === 0)) throw new RangeError("createImageBitmap: the rect's width and height must not be 0");
    const options = (rest.length >= 4 ? rest[4] : rest[0]) as ImageBitmapOptions | null | undefined;
    if (options !== undefined && options !== null && typeof options !== "object") throw new TypeError("createImageBitmap: its options are an object");
    const orientation = choice("imageOrientation", options?.imageOrientation, ["from-image", "flipY"]);
    const premultiply = choice("premultiplyAlpha", options?.premultiplyAlpha, ["none", "premultiply", "default"]);
    choice("colorSpaceConversion", options?.colorSpaceConversion, ["none", "default"]);
    const quality = choice("resizeQuality", options?.resizeQuality, ["pixelated", "low", "medium", "high"]);
    const width = resizeSide("resizeWidth", options?.resizeWidth), height = resizeSide("resizeHeight", options?.resizeHeight);
    const asked = {
      ...(rect ? { rect } : {}), ...(width !== undefined ? { width } : {}), ...(height !== undefined ? { height } : {}),
      ...(quality ? { quality } : {}), ...(orientation === "flipY" ? { flipY: true } : {}),
    };
    const make = ({ request, bytes, engine, straight }: BitmapInput): ImageBitmap => {
      const maker = engine ?? canvasEngine();
      let made: { handle: number; width: number; height: number };
      try {
        made = maker.imageBitmap(JSON.stringify({ ...request, ...asked, ...(straight || premultiply === "none" ? { straight: true } : {}) }), bytes);
      } catch (error) {
        throw new DOMException(`createImageBitmap: ${error instanceof Error ? error.message : String(error)}`, "InvalidStateError");
      }
      return new ImageBitmap(IMAGE_BITMAP, new BitmapPixels(maker, made.handle, made.width, made.height));
    };
    // A canvas's or an ImageBitmap's pixels are taken now; a Blob's and a URL's once read.
    const input = bitmapInput(image);
    return input instanceof Promise ? input.then(make) : Promise.resolve(make(input));
  } catch (error) {
    return Promise.reject(error);
  }
}

function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  const words = a.length >>> 2;
  const left = new Int32Array(a.buffer, a.byteOffset, words), right = new Int32Array(b.buffer, b.byteOffset, words);
  for (let index = 0; index < words; index++) if (left[index] !== right[index]) return false;
  return true;
}

/** Whether the convex quad (corners as x, y pairs) holds the point, or comes within `tolerance` px of it. */
function quadHolds(quad: ArrayLike<number>, px: number, py: number, tolerance: number): boolean {
  let sign = 0;
  for (let i = 0; i < 8; i += 2) {
    const ax = quad[i]!, ay = quad[i + 1]!, bx = quad[(i + 2) % 8]!, by = quad[(i + 3) % 8]!;
    const length = Math.hypot(bx - ax, by - ay);
    if (length === 0) continue;
    const side = ((bx - ax) * (py - ay) - (by - ay) * (px - ax)) / length;
    if (Math.abs(side) <= tolerance) continue;
    if (sign === 0) sign = Math.sign(side);
    else if (Math.sign(side) !== sign) return false;
  }
  return true;
}

/** The corners of a path that is one convex quad (moveTo, three lineTo, closePath), else undefined. */
function convexQuad(words: Words): number[] | undefined {
  const u32 = words.u32, f32 = words.f32;
  if (words.length !== 13 || u32[0] !== MOVE || u32[3] !== LINE || u32[6] !== LINE || u32[9] !== LINE || u32[12] !== CLOSE) return undefined;
  const quad = [f32[1]!, f32[2]!, f32[4]!, f32[5]!, f32[7]!, f32[8]!, f32[10]!, f32[11]!];
  let sign = 0;
  for (let i = 0; i < 8; i += 2) {
    const ax = quad[(i + 2) % 8]! - quad[i]!, ay = quad[(i + 3) % 8]! - quad[i + 1]!;
    const bx = quad[(i + 4) % 8]! - quad[(i + 2) % 8]!, by = quad[(i + 5) % 8]! - quad[(i + 3) % 8]!;
    const turn = Math.sign(ax * by - ay * bx);
    if (turn === 0 || (sign !== 0 && turn !== sign)) return undefined;
    sign = turn;
  }
  return quad;
}
function paintOf(value: unknown): Paint | undefined {
  if (value instanceof CanvasGradient || value instanceof CanvasPattern) return value;
  return typeof value === "string" ? rgbaOf(value) : undefined;
}

/** A string at word `at`: its UTF-8 length, then its bytes padded to a word. */
function writeString(list: Words, at: number, text: string): number {
  const bytes = new Uint8Array(list.u32.buffer, (at + 1) * 4);
  const written = encoder.encodeInto(text, bytes).written;
  list.u32[at] = written;
  // Zero padding: equal drawings make equal lists.
  bytes.fill(0, written, (written + 3) & ~3);
  return at + 1 + ((written + 3) >> 2);
}

/** The bitmap size a `canvas` prop's list holds (`app.canvas` sizes its context by it). */
export function canvasListSize(canvas: NativeCanvasList | undefined): { width: number; height: number } | undefined {
  const list = canvas?.list;
  const bytes = list instanceof NativeBytes ? list.bytes : typeof list === "string" ? Uint8Array.from(Buffer.from(list.slice(0, 24), "base64")) : undefined;
  if (!bytes || bytes.length < 16) return undefined;
  const view = new DataView(bytes.buffer, bytes.byteOffset, 16);
  return view.getUint32(0, true) === MAGIC ? { width: view.getUint32(8, true), height: view.getUint32(12, true) } : undefined;
}

/** @internal What an app does for the contexts of its mounted canvases. */
export interface CanvasHost {
  /** Sends the canvas `id`'s calls so far now, ahead of the frame. */
  commit(id: string): void;
  /** `getImageData`: the canvas `id`'s pixels in the rect (straight-alpha RGBA rows), after its calls so far. */
  read(id: string, x: number, y: number, width: number, height: number): Uint8Array;
}

/** `app.canvas(id)`: draws into a mounted `<canvas>` without rendering. */
export interface CanvasController {
  /** The canvas's id. */
  readonly id: string;
  /**
   * The canvas's persistent context. As in HTML the canvas is a `width`×`height` bitmap that
   * each call draws on once: the calls made in a frame go to it together, at the app's
   * `requestAnimationFrame` timing, and nothing re-renders. The bitmap keeps what was drawn
   * until `clearRect` clears it; a canvas that draws nothing costs nothing. `getImageData` reads
   * it back. A new `width` or `height` on the element resizes the same context, empty and with
   * its state reset as in HTML; the canvas mounted again gets a new context. The first call's
   * `settings` make it (`getContextAttributes`).
   */
  getContext(type: "2d", settings?: CanvasRenderingContext2DSettings): CanvasRenderingContext2D;
  /**
   * HTML's `toDataURL`: the bitmap, its calls so far drawn first, as a `data:` URL of a PNG file,
   * or of `type` `"image/jpeg"` or `"image/webp"` (any other type is PNG, as HTML allows);
   * `"data:,"` for a bitmap of no pixels. A JPEG shows the bitmap over opaque black at `quality`
   * 0–1 (0.92 when it is not a number in that range); a WebP is lossless whatever `quality` asks.
   */
  toDataURL(type?: string, quality?: unknown): string;
  /**
   * HTML's `toBlob`: the bitmap as it is now, as a Blob of the file `toDataURL` writes, handed to
   * `callback` in a later task; null for a bitmap of no pixels.
   */
  toBlob(callback: (blob: Blob | null) => void, type?: string, quality?: unknown): void;
}

/**
 * `<canvas width height onDraw>` — HTML's default size is 300×150. `width` and `height` are the
 * bitmap's pixels; it is shown scaled to the CSS box (`style` width and height, the bitmap size
 * by default): for a sharp canvas on a high-DPI screen, make the bitmap the box times the
 * window's device pixel ratio (`(await app.inspect()).scale`) and draw under a `scale` of it.
 */
export function expandCanvas(props: Record<string, any>, key: string): VNode {
  const width = Number(props.width ?? 300), height = Number(props.height ?? 150);
  const context = new CanvasRenderingContext2D(width, height);
  // The element's drawing is the whole bitmap: a render with another one replaces it.
  context.clearRect(0, 0, width, height);
  props.onDraw?.(context);
  const id = String(props.id ?? key);
  return _nativeJsx("canvas", { id, canvas: context.payload(), ...(props.ariaLabel ? { control: { role: "group", label: props.ariaLabel } } : {}),
    ...accessibleProps(props),
    style: { width, height, shrink: 0, position: "relative", overflow: "hidden", ...canonicalizeIntrinsicStyle(props.style) } });
}
