// The brushes the plates are painted with: canvas calls on a plate of W×H px, its lake below the
// horizon. Lengths are fractions of the plate, or `k`, a thousandth of its width, so a plate paints
// the same picture at any size.
//
// Painting a large plate takes far longer than a frame, so a plate is painted as `Work`: its strokes
// are queued as small units (a brush that does much yields between parts of it), and the units run
// a few at a time, each drawn on its bitmaps before the next starts.
import { ImageData, OffscreenCanvas, type CanvasRenderingContext2D } from "@tarve/core";

export type Rgb = readonly [number, number, number];
export type Color = Rgb | string;

const parse = (hex: string): Rgb => [parseInt(hex.slice(1, 3), 16), parseInt(hex.slice(3, 5), 16), parseInt(hex.slice(5, 7), 16)];
const rgb = (color: Color): Rgb => (typeof color === "string" ? parse(color) : color);
const byte = (value: number) => Math.round(Math.max(0, Math.min(255, value))).toString(16).padStart(2, "0");
/** `#rrggbb`, or `#rrggbbaa` below full alpha. */
export const hex = (color: Color, alpha = 1): string => {
  const c = rgb(color);
  return `#${byte(c[0])}${byte(c[1])}${byte(c[2])}${alpha < 1 ? byte(Math.max(0, alpha) * 255) : ""}`;
};
export const mix = (a: Color, b: Color, t: number): Rgb => {
  const x = rgb(a), y = rgb(b);
  return [x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t, x[2] + (y[2] - x[2]) * t];
};
export const rgbOf = rgb;

export function random(seed: number): () => number {
  let state = seed * 0x9e3779b1;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let mixed = Math.imul(state ^ (state >>> 15), 1 | state);
    mixed = (mixed + Math.imul(mixed ^ (mixed >>> 7), 61 | mixed)) ^ mixed;
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
}

/** Smooth value noise along a line, -1 to 1. */
export function noise(seed: number): (x: number) => number {
  const rand = random(seed), table = Float32Array.from({ length: 512 }, () => rand() * 2 - 1);
  return x => {
    const i = Math.floor(x), f = x - i, s = f * f * (3 - 2 * f);
    const a = table[i & 511]!, b = table[(i + 1) & 511]!;
    return a + (b - a) * s;
  };
}

/** Octaves of `n`, about -1 to 1. */
export function fbm(n: (x: number) => number, x: number, octaves = 4): number {
  let sum = 0, amp = 0.5, f = 1, norm = 0;
  for (let o = 0; o < octaves; o++) { sum += amp * n(x * f + o * 17.31); norm += amp; amp *= 0.5; f *= 2.07; }
  return sum / norm;
}

const smooth = (a: number, b: number, x: number) => { const t = Math.max(0, Math.min(1, (x - a) / (b - a))); return t * t * (3 - 2 * t); };
const gauss = (rand: () => number) => (rand() + rand() + rand() - 1.5) / 1.5;

/** Where the lake begins, as a fraction of the plate's height. */
export const HORIZON = 0.62;

/** A rect in fractions of the plate; it may reach past it. */
export interface Box { x: number; y: number; w: number; h: number }
export const WHOLE: Box = { x: 0, y: 0, w: 1, h: 1 };

type Matrix = [number, number, number, number, number, number];

/**
 * Bitmaps of more px than this are painted as strips, each a bitmap of its own: each change to a
 * bitmap is rasterized over all of it, so a change to a strip costs a fraction of one to the whole.
 */
const STRIP_PX = 120_000;

/** A strip of a striped bitmap: its rows from `top`, the calls queued on it, and the state they last set. */
interface Strip { readonly ctx: CanvasRenderingContext2D; readonly top: number; calls: ((ctx: CanvasRenderingContext2D) => void)[]; readonly applied: Record<string, unknown> }
const stripsOf = new WeakMap<object, readonly Strip[]>();
/** Strips with calls queued, in the order they were first queued on. */
const queued = new Set<Strip>();

/** The state a striped bitmap keeps, as it starts. */
const STATE: Readonly<Record<string, unknown>> = {
  fillStyle: "#000000", strokeStyle: "#000000", globalAlpha: 1, globalCompositeOperation: "source-over", filter: "none",
  lineWidth: 1, lineCap: "butt", lineJoin: "miter", imageSmoothingEnabled: true,
};
/** Composite operations that also change what lies outside the shape drawn. */
const UNBOUNDED = new Set(["copy", "source-in", "source-out", "destination-in", "destination-atop"]);
const PATH = new Set(["moveTo", "lineTo", "quadraticCurveTo", "bezierCurveTo", "arc", "ellipse", "rect", "roundRect", "closePath"]);

function replay(strip: Strip): void {
  queued.delete(strip);
  const calls = strip.calls;
  strip.calls = [];
  for (const call of calls) call(strip.ctx);
}

/** `drawImage`'s arguments as a source rect and a destination rect. */
type Rects = [number, number, number, number, number, number, number, number];
function rects(src: CanvasRenderingContext2D, args: readonly number[]): Rects {
  if (args.length === 8) return [...args] as Rects;
  const [dx = 0, dy = 0, dw = src.width, dh = src.height] = args;
  return [0, 0, src.width, src.height, dx, dy, dw, dh];
}

/**
 * A cleared bitmap of `width`×`height` px to paint on, as a 2D context. A large one is painted as
 * strips: its calls are queued on the strips they reach and drawn later, a strip at a time, by
 * `Work.run`. It takes the calls the brushes make (state, transforms, paths, rects, images); an
 * image drawn on it is taken as it is at the call, and `paste` draws it on a bitmap of one piece.
 */
export function bitmap(width: number, height: number): CanvasRenderingContext2D {
  const count = Math.ceil((width * height) / STRIP_PX);
  if (count <= 1) return new OffscreenCanvas(width, height).getContext("2d")!;
  const tall = Math.ceil(height / count), strips: Strip[] = [];
  for (let top = 0; top < height; top += tall) strips.push({ ctx: new OffscreenCanvas(width, Math.min(tall, height - top)).getContext("2d")!, top, calls: [], applied: { ...STATE } });
  const first = strips[0]!.ctx;
  let state: Record<string, unknown> = { ...STATE }, matrix: Matrix = [1, 0, 0, 1, 0, 0];
  const saved: { state: Record<string, unknown>; matrix: Matrix }[] = [];
  let path: { matrix: Matrix; name: string; args: unknown[] }[] = [], low = Infinity, high = -Infinity;
  const reach = (x: number, y: number) => {
    const py = matrix[1] * x + matrix[3] * y + matrix[5];
    low = Math.min(low, py); high = Math.max(high, py);
  };
  const box = (x0: number, y0: number, x1: number, y1: number) => { reach(x0, y0); reach(x1, y0); reach(x0, y1); reach(x1, y1); };
  /** The rows a rect covers through the transform. */
  const rows = (x0: number, y0: number, x1: number, y1: number): [number, number] => {
    const ys = [[x0, y0], [x1, y0], [x0, y1], [x1, y1]].map(([x, y]) => matrix[1] * x! + matrix[3] * y! + matrix[5]);
    return [Math.min(...ys), Math.max(...ys)];
  };
  const transform = (a: number, b: number, c: number, d: number, e: number, f: number) => {
    const [A, B, C, D, E, F] = matrix;
    matrix = [A * a + C * b, B * a + D * b, A * c + C * d, B * c + D * d, A * e + C * f + E, B * e + D * f + F];
  };
  const place = (ctx: CanvasRenderingContext2D, at: Matrix, top: number) => ctx.setTransform(at[0], at[1], at[2], at[3], at[4], at[5] - top);
  /** Queues `call` on the strips rows `y0` to `y1` (px) reach, after the state it draws with (`extra` over it). */
  const draw = (y0: number, y1: number, call: (ctx: CanvasRenderingContext2D, top: number) => void, extra: Record<string, unknown> = {}) => {
    const now = { ...state, ...extra };
    const blur = /blur\(([\d.]+)px\)/.exec(String(now.filter));
    const margin = 1 + (blur ? 3 * Number(blur[1]) : 0), all = UNBOUNDED.has(String(now.globalCompositeOperation));
    for (const strip of strips) {
      if (!all && (y1 + margin <= strip.top || y0 - margin >= strip.top + strip.ctx.height)) continue;
      const changes = Object.entries(now).filter(([key, value]) => strip.applied[key] !== value);
      for (const [key, value] of changes) strip.applied[key] = value;
      strip.calls.push(ctx => {
        for (const [key, value] of changes) Reflect.set(ctx, key, value);
        call(ctx, strip.top);
      });
      queued.add(strip);
    }
  };
  const paint = (kind: "fill" | "stroke", args: unknown[]) => {
    const parts = path, at: Matrix = [...matrix];
    const width = kind === "stroke" ? (Number(state.lineWidth) * Math.hypot(at[0], at[1], at[2], at[3])) / 2 : 0;
    draw(low - width, high + width, (ctx, top) => {
      ctx.beginPath();
      for (const part of parts) {
        place(ctx, part.matrix, top);
        Reflect.apply(Reflect.get(ctx, part.name) as (...a: unknown[]) => void, ctx, part.args);
      }
      place(ctx, at, top);
      Reflect.apply(ctx[kind] as (...a: unknown[]) => void, ctx, args);
    });
  };
  const rect = (name: "fillRect" | "strokeRect" | "clearRect", x: number, y: number, w: number, h: number) => {
    const at: Matrix = [...matrix], width = name === "strokeRect" ? Number(state.lineWidth) * Math.hypot(at[0], at[1], at[2], at[3]) : 0;
    const [y0, y1] = rows(x, y, x + w, y + h);
    draw(y0 - width, y1 + width, (ctx, top) => { place(ctx, at, top); ctx[name](x, y, w, h); });
  };
  const methods: Record<string, (...args: never[]) => unknown> = {
    save: () => { saved.push({ state: { ...state }, matrix: [...matrix] }); },
    restore: () => { const last = saved.pop(); if (last) ({ state, matrix } = last); },
    setTransform: (a: number, b: number, c: number, d: number, e: number, f: number) => { matrix = [a, b, c, d, e, f]; },
    resetTransform: () => { matrix = [1, 0, 0, 1, 0, 0]; },
    transform,
    translate: (x: number, y: number) => transform(1, 0, 0, 1, x, y),
    scale: (x: number, y: number) => transform(x, 0, 0, y, 0, 0),
    rotate: (angle: number) => transform(Math.cos(angle), Math.sin(angle), -Math.sin(angle), Math.cos(angle), 0, 0),
    beginPath: () => { path = []; low = Infinity; high = -Infinity; },
    fill: (...args: unknown[]) => paint("fill", args),
    stroke: (...args: unknown[]) => paint("stroke", args),
    fillRect: (x: number, y: number, w: number, h: number) => rect("fillRect", x, y, w, h),
    strokeRect: (x: number, y: number, w: number, h: number) => rect("strokeRect", x, y, w, h),
    clearRect: (x: number, y: number, w: number, h: number) => rect("clearRect", x, y, w, h),
    createLinearGradient: first.createLinearGradient.bind(first),
    createRadialGradient: first.createRadialGradient.bind(first),
    createPattern: first.createPattern.bind(first),
    drawImage: (src: CanvasRenderingContext2D, ...args: number[]) => {
      const [sx, sy, sw, sh, dx, dy, dw, dh] = rects(src, args), kx = dw / sw, ky = dh / sh, at: Matrix = [...matrix];
      for (const piece of stripsOf.get(src) ?? [{ ctx: src, top: 0, calls: [] }]) {
        const a = Math.max(sy, piece.top), b = Math.min(sy + sh, piece.top + piece.ctx.height);
        if (b <= a) continue;
        if (piece.calls.length) replay(piece as Strip);
        // The image as it is now: a pattern holds its pixels.
        const pattern = first.createPattern(piece.ctx, "no-repeat")!;
        const ty = dy + (a - sy) * ky, th = (b - a) * ky;
        pattern.setTransform({ a: kx, d: ky, e: dx - sx * kx, f: ty - (a - piece.top) * ky });
        const [y0, y1] = rows(dx, ty, dx + dw, ty + th);
        draw(y0, y1, (ctx, top) => { place(ctx, at, top); ctx.fillRect(dx, ty, dw, th); }, { fillStyle: pattern });
      }
    },
    putImageData: (image: ImageData, dx: number, dy: number) => {
      for (const strip of strips) {
        if (dy + image.height <= strip.top || dy >= strip.top + strip.ctx.height) continue;
        strip.calls.push(ctx => ctx.putImageData(image, dx, dy - strip.top));
        queued.add(strip);
      }
    },
  };
  const ctx = new Proxy(first, {
    get(_, key) {
      if (key === "width") return width;
      if (key === "height") return height;
      if (typeof key !== "string") return undefined;
      const method = methods[key];
      if (method) return method;
      if (PATH.has(key)) {
        return (...args: number[]) => {
          path.push({ matrix: [...matrix], name: key, args });
          if (key === "arc" || key === "ellipse") {
            const r = key === "arc" ? args[2]! : Math.max(args[2]!, args[3]!);
            box(args[0]! - r, args[1]! - r, args[0]! + r, args[1]! + r);
          } else if (key === "rect" || key === "roundRect") box(args[0]!, args[1]!, args[0]! + args[2]!, args[1]! + args[3]!);
          else for (let i = 0; i + 1 < args.length; i += 2) reach(args[i]!, args[i + 1]!);
        };
      }
      if (key in STATE) return state[key];
      throw new TypeError(`A striped bitmap has no ${key}`);
    },
    set(_, key, value) {
      if (typeof key !== "string" || !(key in STATE)) throw new TypeError(`A striped bitmap does not keep ${String(key)}`);
      state[key] = value;
      return true;
    },
  });
  stripsOf.set(ctx, strips);
  return ctx;
}

/** `dst.drawImage(src, ...args)`, `src` as it is now even when it is painted in strips. */
export function paste(dst: CanvasRenderingContext2D, src: CanvasRenderingContext2D, ...args: number[]): void {
  const strips = stripsOf.get(src);
  if (!strips || stripsOf.has(dst)) { dst.drawImage(src, ...args); return; }
  const [sx, sy, sw, sh, dx, dy, dw, dh] = rects(src, args), ky = dh / sh;
  for (const strip of strips) {
    const a = Math.max(sy, strip.top), b = Math.min(sy + sh, strip.top + strip.ctx.height);
    if (b <= a) continue;
    if (strip.calls.length) replay(strip);
    dst.drawImage(strip.ctx, sx, a - strip.top, sw, b - a, dx, dy + (a - sy) * ky, dw, (b - a) * ky);
  }
}

/** A part of a painting: a call that draws, or a brush that yields between the parts of its work. */
type Unit = () => unknown;
const isIterator = (value: unknown): value is Iterator<unknown> => typeof value === "object" && value !== null && typeof (value as Iterator<unknown>).next === "function";

/** A painting as units, run in order, as many as a time budget allows at a time. */
export class Work {
  private readonly units: Unit[] = [];
  private next = 0;
  private running: Iterator<unknown> | undefined;
  /** Its bitmaps of one piece: after each unit their calls are drawn, so a unit's cost falls in its own frame. */
  readonly canvases = new Set<CanvasRenderingContext2D>();
  /** About as long as the longest of the last units and strips took, in ms, over all paintings. */
  private static longest = 0;

  add(unit: Unit): void {
    this.units.push(unit);
  }

  /** Keeps `ctx` among the bitmaps drawn after each unit, unless it is painted in strips (which are drawn a strip at a time). */
  draws(ctx: CanvasRenderingContext2D): void {
    if (!stripsOf.has(ctx)) this.canvases.add(ctx);
  }

  get done(): boolean {
    return !this.running && this.next >= this.units.length && queued.size === 0;
  }

  /**
   * Runs units until all have run and their strips are drawn, or the next would likely end past
   * `budget` ms (one always runs); true when all are. Before a unit runs, the strips queued so far
   * are drawn, so it reads finished bitmaps.
   */
  run(budget = Infinity): boolean {
    const start = performance.now(), paced = Number.isFinite(budget);
    let ran = false;
    const over = () => ran && performance.now() - start + Work.longest > budget;
    const timed = (part: () => void) => {
      const at = performance.now();
      part();
      Work.longest = Math.max(performance.now() - at, Work.longest * 0.9);
      ran = true;
    };
    for (;;) {
      for (const strip of queued) {
        if (over()) return false;
        // Rasterized now, so that its cost falls in this frame.
        timed(() => { replay(strip); strip.ctx.getImageData(0, 0, 1, 1); });
      }
      if (this.done) return true;
      if (over()) return false;
      timed(() => {
        if (this.running) {
          if (this.running.next().done) this.running = undefined;
        } else {
          const result = this.units[this.next++]!();
          if (isIterator(result)) this.running = result;
        }
        if (paced) for (const ctx of this.canvases) ctx.getImageData(0, 0, 1, 1);
      });
    }
  }
}

/** The brushes a deferred painter queues instead of running. */
const BRUSHES = new Set([
  "sky", "glow", "disc", "sun", "moon", "stars", "milkyWay", "aurora", "meteor", "trails", "cloud", "bands", "rays", "ridge", "haze",
  "water", "road", "sparkles", "fog", "rain", "bolt", "rainbow", "bird", "murmuration", "lights", "fireflies", "sail", "reeds", "finish", "run",
]);

/** `painter` with its brushes queued on its work, to run later; everything else as it is. */
export function deferred(painter: Painter): Painter {
  return new Proxy(painter, {
    get(target, key) {
      const value: unknown = Reflect.get(target, key);
      if (typeof value !== "function") return value;
      const method = value as (...args: unknown[]) => unknown;
      if (typeof key === "string" && BRUSHES.has(key)) return (...args: unknown[]) => target.work.add(() => method.apply(target, args));
      return method.bind(target);
    },
  });
}

const pool = new Map<string, CanvasRenderingContext2D[]>();
/** Scratch bitmap `index` of `width`×`height` px, in strips if `striped` and large. */
function scratch(width: number, height: number, index: number, striped = false): CanvasRenderingContext2D {
  const key = `${width}x${height}${striped ? "s" : ""}`;
  let list = pool.get(key);
  if (!list) { list = []; pool.set(key, list); }
  while (list.length <= index) list.push(striped ? bitmap(width, height) : new OffscreenCanvas(width, height).getContext("2d")!);
  return list[index]!;
}

let grainTile: CanvasRenderingContext2D | undefined;
function grain(): CanvasRenderingContext2D {
  if (grainTile) return grainTile;
  const size = 160, rand = random(91), data = new ImageData(size, size);
  for (let i = 0; i < data.data.length; i += 4) {
    const v = 128 + gauss(rand) * 110;
    data.data[i] = v; data.data[i + 1] = v; data.data[i + 2] = v; data.data[i + 3] = 255;
  }
  grainTile = new OffscreenCanvas(size, size).getContext("2d")!;
  grainTile.putImageData(data, 0, 0);
  return grainTile;
}

type GlobalCompositeOperation = CanvasRenderingContext2D["globalCompositeOperation"];
export interface CompositeOptions { alpha?: number; op?: GlobalCompositeOperation; blur?: number }

export interface RidgeOptions {
  /** Where the range stands, its height, and how many swells cross the plate. */
  y: number; amp: number; freq: number; seed: number;
  /** 0 rounded hills to 1 sharp peaks. */
  sharp?: number;
  color: Color; foot: Color;
  /** Light along the crest. */
  rim?: { color: Color; alpha: number };
  trees?: { kind: "pine" | "round"; height: number; spacing: number; from?: number; to?: number };
  /** The range runs over this part of the shore and slopes down to the water at its ends. */
  from?: number; to?: number;
  /** Its rock faces lit from the side the light comes from (-1 left, 1 right) and shaded on the other. */
  relief?: { light: number; lit: Color; shade: Color; amount: number };
}

export interface WaterOptions { top: Color; deep: Color; reflect: number; lines?: number; light?: Color; shore?: Color }

/** Rows of cloudlets lit from below by a low sun: a mackerel sky at sunset. */
export interface BandOptions {
  /** The highest (nearest) row and the lowest, as fractions of the plate's height. */
  top: number; bottom: number; rows: number;
  /** Where the sun is, its light strongest on the cloudlets nearest it. */
  sun: readonly [number, number];
  /** Their tops far from the sun and near it; their undersides far from it and near it. */
  dark: Color; warm: Color; far: Color; near: Color;
  /** 0 to 1: how much of each row has cloud. */
  cover: number; seed: number;
  /** Only the burning undersides, for the light that swells and fades on them. */
  undersides?: boolean;
}

/**
 * Paints on `ctx`, whose bitmap shows `box` of a W×H plate: the whole plate, or the part a
 * sprite covers.
 */
export class Painter {
  readonly sx: number; readonly sy: number;
  readonly k: number;
  readonly hz: number;
  readonly pw: number; readonly ph: number;
  /** The hills, opaque, for what is painted behind them on a bitmap of its own. */
  land: CanvasRenderingContext2D | undefined;
  /** How far the reflections waver, in k. */
  ripple = 2;

  constructor(readonly ctx: CanvasRenderingContext2D, readonly W: number, readonly H: number, readonly box: Box = WHOLE, readonly work = new Work()) {
    this.pw = ctx.width; this.ph = ctx.height;
    this.sx = this.pw / (box.w * W); this.sy = this.ph / (box.h * H);
    this.k = W / 1000;
    this.hz = HORIZON * H;
    work.draws(ctx);
    this.base(ctx);
  }

  base(ctx: CanvasRenderingContext2D): void {
    ctx.setTransform(this.sx, 0, 0, this.sy, -this.box.x * this.W * this.sx, -this.box.y * this.H * this.sy);
  }

  /** Draws with `paint` on this painter, in its turn. */
  run(paint: (painter: Painter) => void): void {
    paint(this);
  }

  /** A cleared scratch bitmap of this one's size, drawn on in plate px. */
  layer(index: number): CanvasRenderingContext2D {
    const ctx = scratch(this.pw, this.ph, index, stripsOf.has(this.ctx));
    this.work.draws(ctx);
    ctx.resetTransform();
    ctx.globalAlpha = 1;
    ctx.globalCompositeOperation = "source-over";
    ctx.filter = "none";
    ctx.clearRect(0, 0, this.pw, this.ph);
    this.base(ctx);
    return ctx;
  }

  /** Draws the bitmap `src` (of this one's size) over `dst`, pixel for pixel. */
  blit(dst: CanvasRenderingContext2D, src: CanvasRenderingContext2D, options: Omit<CompositeOptions, "blur"> = {}): void {
    dst.save();
    dst.resetTransform();
    dst.globalAlpha = options.alpha ?? 1;
    dst.globalCompositeOperation = options.op ?? "source-over";
    paste(dst, src, 0, 0);
    dst.restore();
  }

  put(src: CanvasRenderingContext2D, options: Omit<CompositeOptions, "blur"> = {}): void {
    this.blit(this.ctx, src, options);
  }

  /**
   * Light that adds up over `ctx`, drawn by `draw` on a layer of its own and added at once: each
   * stroke that adds costs far more than one that covers, and few of these strokes overlap.
   */
  private *added(ctx: CanvasRenderingContext2D, draw: (p: Painter, layer: CanvasRenderingContext2D) => Generator<void>): Generator<void> {
    const sheet = this.layer(3);
    yield* draw(this, sheet);
    yield;
    this.blit(ctx, sheet, { op: "lighter" });
  }

  /** A painter on a cleared scratch bitmap `factor` this one's resolution, for soft things. */
  sub(index: number, factor: number): Painter {
    const ctx = scratch(Math.max(1, Math.round(this.pw * factor)), Math.max(1, Math.round(this.ph * factor)), index);
    ctx.resetTransform();
    ctx.globalAlpha = 1;
    ctx.globalCompositeOperation = "source-over";
    ctx.filter = "none";
    ctx.clearRect(0, 0, ctx.width, ctx.height);
    const painter = new Painter(ctx, this.W, this.H, this.box, this.work);
    painter.ripple = this.ripple;
    return painter;
  }

  /**
   * Draws what `low` painted, scaled up over this one's bitmap; `blur` (in k) softens it first. A
   * blur costs by the px it covers times its reach, so `low` is halved until that is small, blurred
   * by what is left of the reach there, and scaled up from that.
   */
  up(low: Painter, options: CompositeOptions = {}, dst = this.ctx): void {
    let src = low.ctx;
    let sigma = ((options.blur ?? 0) * (low.sx + low.sy)) / 2;
    if (sigma >= 0.75) {
      for (let level = 0; src.width > 48 && (sigma > 3 || src.width * src.height * (6 * sigma + 1) > 400_000); level++) {
        const half = scratch(Math.ceil(src.width / 2), Math.ceil(src.height / 2), 10 + level);
        half.resetTransform();
        half.globalAlpha = 1;
        half.globalCompositeOperation = "copy";
        half.filter = "none";
        half.drawImage(src, 0, 0, half.width, half.height);
        half.globalCompositeOperation = "source-over";
        src = half;
        sigma /= 2;
      }
      const soft = scratch(src.width, src.height, 9);
      soft.resetTransform();
      soft.globalAlpha = 1;
      soft.globalCompositeOperation = "copy";
      soft.filter = `blur(${sigma}px)`;
      soft.drawImage(src, 0, 0);
      soft.filter = "none";
      soft.globalCompositeOperation = "source-over";
      src = soft;
    }
    dst.save();
    dst.resetTransform();
    dst.globalAlpha = options.alpha ?? 1;
    dst.globalCompositeOperation = options.op ?? "source-over";
    paste(dst, src, 0, 0, this.pw, this.ph);
    dst.restore();
  }

  /** A vertical gradient over the plate, offsets in fractions of its height. */
  gradient(ctx: CanvasRenderingContext2D, stops: readonly (readonly [Color, number, number?])[], y0 = 0, y1 = this.H) {
    const g = ctx.createLinearGradient(0, y0, 0, y1);
    for (const [color, offset, alpha] of stops) g.addColorStop(Math.max(0, Math.min(1, offset)), hex(color, alpha ?? 1));
    return g;
  }

  /** How many of a fine thing fit, from 1 on a hero plate down to fewer on a card. */
  dense(): number {
    return Math.min(1, Math.max(0.25, (this.W * this.H) / (1200 * 760)));
  }

  sky(stops: readonly (readonly [Color, number])[]): void {
    const { ctx } = this;
    ctx.fillStyle = this.gradient(ctx, stops.map(([color, offset]) => [color, offset / HORIZON] as const), 0, this.hz);
    ctx.fillRect(-this.W, -this.H, this.W * 3, this.hz + this.H + 2);
  }

  /** A soft light: an ellipse of radii `rx`×`ry` (fractions of the width) fading out from `x`, `y`. */
  glow(x: number, y: number, rx: number, ry: number, color: Color, alpha: number, op: GlobalCompositeOperation = "lighter", ctx = this.ctx): void {
    const r = rx * this.W;
    ctx.save();
    ctx.globalCompositeOperation = op;
    ctx.translate(x * this.W, y * this.H);
    ctx.scale(1, ry / rx);
    const g = ctx.createRadialGradient(0, 0, 0, 0, 0, r);
    for (const [offset, a] of [[0, 1], [0.12, 0.72], [0.3, 0.38], [0.5, 0.16], [0.72, 0.05], [1, 0]] as const) g.addColorStop(offset, hex(color, alpha * a));
    ctx.fillStyle = g;
    ctx.fillRect(-r, -r, 2 * r, 2 * r);
    ctx.restore();
  }

  disc(x: number, y: number, r: number, color: Color, alpha = 1, ctx = this.ctx): void {
    ctx.fillStyle = hex(color, alpha);
    ctx.beginPath();
    ctx.arc(x * this.W, y * this.H, r * this.k, 0, Math.PI * 2);
    ctx.fill();
  }

  sun(x: number, y: number, r: number, core: Color, halo: Color, strength = 1): void {
    this.glow(x, y, r * 0.03, r * 0.03, halo, 0.5 * strength);
    this.glow(x, y, r * 0.009, r * 0.009, halo, 0.85 * strength);
    this.glow(x, y, r * 0.0035, r * 0.0035, core, 1);
    this.disc(x, y, r, core);
  }

  /** The moon, `lit` 1 full to 0.15 a thin crescent lit from the right. */
  *moon(x: number, y: number, r: number, color: Color, glow: Color, lit = 1, glowAlpha = 0.35): Generator<void> {
    this.glow(x, y, r * 0.016, r * 0.016, glow, glowAlpha);
    this.glow(x, y, r * 0.005, r * 0.005, glow, glowAlpha * 1.4);
    const disc = this.layer(4);
    this.disc(x, y, r, color, 1, disc);
    const rand = random(Math.round(x * 999 + y * 77));
    for (let i = 0; i < 7; i++) {
      const a = rand() * Math.PI * 2, d = rand() * r * 0.6;
      this.disc(x + (Math.cos(a) * d * this.k) / this.W, y + (Math.sin(a) * d * this.k) / this.H, r * (0.15 + rand() * 0.25), "#5a5f78", 0.13, disc);
    }
    if (lit < 1) {
      disc.globalCompositeOperation = "destination-out";
      this.disc(x - ((1.15 - lit) * 2 * r * this.k) / this.W, y - (r * 0.12 * this.k) / this.H, r * 1.02, "#000000", 0.94, disc);
    }
    yield;
    this.put(disc);
  }

  *stars(count: number, seed: number, top = 0, bottom = HORIZON, size = 1, tint = 0.3): Generator<void> {
    yield* this.added(this.ctx, function* (p, ctx) {
      const rand = random(seed);
      const n = Math.round(count);
      for (let i = 0; i < n; i++) {
        const bright = rand() ** 3;
        const x = rand() * p.W, y = (top + (bottom - top) * rand() ** 0.85) * p.H;
        const fade = 1 - smooth(p.hz * 0.82, p.hz, y);
        const r = Math.max(0.45 / p.sx, (0.45 + bright * 1.3) * size * p.k);
        const hue = rand();
        const color = hue < tint * 0.5 ? "#ffd9b0" : hue < tint ? "#b8ccff" : "#ffffff";
        ctx.fillStyle = hex(color, (0.25 + bright * 0.75) * fade);
        if (r * p.sx > 1.2) { ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill(); } else ctx.fillRect(x - r, y - r, 2 * r, 2 * r);
        if (bright > 0.55 && size >= 1) p.glow(x / p.W, y / p.H, r * 6 / p.W, r * 6 / p.W, color, 0.35 * fade, "source-over", ctx);
        if (i % 150 === 149) yield;
      }
    });
  }

  /** The galaxy's band along a curve from `a` through `c` to `b`, its core near `core` along it. */
  *milkyWay(a: readonly [number, number], c: readonly [number, number], b: readonly [number, number], width: number, core: number, seed: number): Generator<void> {
    const rand = random(seed);
    const at = (s: number) => {
      const u = 1 - s;
      return [(u * u * a[0] + 2 * u * s * c[0] + s * s * b[0]) * this.W, (u * u * a[1] + 2 * u * s * c[1] + s * s * b[1]) * this.H] as const;
    };
    const normal = (s: number) => {
      const p = at(Math.max(0, s - 0.01)), q = at(Math.min(1, s + 0.01));
      const len = Math.hypot(q[0] - p[0], q[1] - p[1]) || 1;
      return [-(q[1] - p[1]) / len, (q[0] - p[0]) / len] as const;
    };
    const w = width * this.W, dust = noise(seed + 3);
    const low = this.sub(8, 0.35), band = low.ctx;
    for (let i = 0; i < 420; i++) {
      const s = rand(), [px, py] = at(s), [nx, ny] = normal(s);
      const nearCore = Math.exp(-(((s - core) / 0.12) ** 2));
      const off = gauss(rand) * w * (0.5 + nearCore * 0.4);
      const r = w * (0.12 + rand() * 0.3) * (1 + nearCore * 0.8);
      band.fillStyle = hex(mix("#9fb2ff", "#ffd7a8", nearCore * (0.6 + rand() * 0.4)), 0.05 + nearCore * 0.06);
      band.beginPath();
      band.arc(px + nx * off, py + ny * off, r, 0, Math.PI * 2);
      band.fill();
      if (i % 60 === 59) yield;
    }
    band.globalCompositeOperation = "destination-out";
    for (let i = 0; i < 200; i++) {
      const s = rand(), [px, py] = at(s), [nx, ny] = normal(s);
      const off = (fbm(dust, s * 9) * 0.5 + gauss(rand) * 0.18) * w;
      band.fillStyle = hex("#000000", 0.18 + rand() * 0.25);
      band.beginPath();
      band.ellipse(px + nx * off, py + ny * off, w * (0.05 + rand() * 0.12), w * (0.03 + rand() * 0.05), Math.atan2(ny, nx) + Math.PI / 2, 0, Math.PI * 2);
      band.fill();
      if (i % 60 === 59) yield;
    }
    this.up(low, { op: "lighter", blur: w * 0.09 });
    yield;
    const { ctx } = this;
    const n = Math.round(2600 * this.dense());
    for (let i = 0; i < n; i++) {
      const s = rand(), [px, py] = at(s), [nx, ny] = normal(s);
      const off = gauss(rand) * w * 0.8;
      const y = py + ny * off;
      if (y > this.hz) continue;
      const r = Math.max(0.4 / this.sx, (0.3 + rand() ** 4 * 1.1) * this.k);
      ctx.fillStyle = hex("#f4f0ff", 0.2 + rand() * 0.6);
      ctx.fillRect(px + nx * off - r, y - r, 2 * r, 2 * r);
      if (i % 600 === 599) yield;
    }
  }

  /** Curtains of light along a wavy line `base`, rising `height`; `phase` moves their folds. */
  *aurora(o: { base: number; amp: number; height: number; from: number; to: number; seed: number; phase: number; low: Color; mid: Color; top: Color; alpha: number }): Generator<void> {
    const low = this.sub(8, 0.4), c = low.ctx, n = noise(o.seed), m = noise(o.seed + 5), rays = noise(o.seed + 9);
    const step = 1.5 / low.sx;
    let count = 0;
    for (let x = o.from * this.W; x < o.to * this.W; x += step) {
      const f = x / this.W;
      const yb = (o.base + o.amp * fbm(n, f * 3.2 + o.phase, 3)) * this.H;
      const edge = smooth(o.from, o.from + 0.1, f) * (1 - smooth(o.to - 0.1, o.to, f));
      const hc = o.height * this.H * (0.5 + 0.5 * fbm(m, f * 5 + o.phase * 0.6, 3));
      // The curtain folds: its foot sways sideways and the light gathers into vertical rays.
      const fold = Math.sin(f * 11 + o.phase * 1.7) * 0.014 * this.W;
      const ray = 0.25 + 0.75 * (0.5 + 0.5 * fbm(rays, f * 70 + o.phase * 4, 2)) ** 2;
      const g = c.createLinearGradient(0, yb, 0, yb - hc);
      g.addColorStop(0, hex(o.low, 0));
      g.addColorStop(0.03, hex(o.low, o.alpha));
      g.addColorStop(0.12, hex(mix(o.low, o.mid, 0.6), o.alpha * 0.75));
      g.addColorStop(0.45, hex(o.mid, o.alpha * 0.35));
      g.addColorStop(0.75, hex(mix(o.mid, o.top, 0.7), o.alpha * 0.18));
      g.addColorStop(1, hex(o.top, 0));
      c.globalAlpha = ray * edge;
      c.fillStyle = g;
      c.fillRect(x + fold, yb - hc, step * 1.2, hc + 0.004 * this.H);
      if (++count % 60 === 0) yield;
    }
    this.up(low, { op: "lighter" });
    yield;
    this.up(low, { op: "lighter", blur: 14 * this.k, alpha: 0.7 });
  }

  meteor(x: number, y: number, angle: number, length: number, width: number, alpha = 1, ctx = this.ctx): void {
    const hx = x * this.W, hy = y * this.H, a = (angle * Math.PI) / 180, l = length * this.W;
    const tx = hx - Math.cos(a) * l, ty = hy - Math.sin(a) * l;
    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    const g = ctx.createLinearGradient(tx, ty, hx, hy);
    g.addColorStop(0, "#9fd8ff00"); g.addColorStop(0.7, hex("#cfeaff", 0.45 * alpha)); g.addColorStop(1, hex("#ffffff", alpha));
    ctx.strokeStyle = g;
    ctx.lineCap = "round";
    ctx.lineWidth = width * this.k;
    ctx.beginPath(); ctx.moveTo(tx, ty); ctx.lineTo(hx, hy); ctx.stroke();
    ctx.lineWidth = width * this.k * 4;
    ctx.globalAlpha = 0.18;
    ctx.stroke();
    ctx.restore();
    this.glow(x, y, width * 0.006, width * 0.006, "#e8f4ff", 0.7 * alpha, "lighter", ctx);
  }

  /** Stars wheeling round the pole at `x`, `y` over a long exposure: arcs of `sweep` degrees. */
  *trails(x: number, y: number, count: number, sweep: number, seed: number): Generator<void> {
    yield* this.added(this.ctx, function* (p, ctx) {
      const rand = random(seed), cx = x * p.W, cy = y * p.H;
      ctx.lineCap = "round";
      const n = Math.round(count * (0.5 + 0.5 * p.dense()));
      for (let i = 0; i < n; i++) {
        const r = (rand() ** 0.7) * p.W * 1.25, start = rand() * Math.PI * 2, bright = rand() ** 3;
        const hue = rand();
        ctx.strokeStyle = hex(hue < 0.25 ? "#ffcf9a" : hue < 0.55 ? "#a9c4ff" : "#f2f4ff", 0.2 + bright * 0.7);
        ctx.lineWidth = Math.max(0.5 / p.sx, (0.4 + bright * 1.3) * p.k);
        ctx.beginPath();
        ctx.arc(cx, cy, r, start, start + (sweep * Math.PI) / 180);
        ctx.stroke();
        if (i % 120 === 119) yield;
      }
    });
  }

  /**
   * A cloud of puffs ([x, y, r] in plate px, `squash` flattening them): one soft shape, lit on the
   * side that faces `light` (a direction), each puff rounded by a little shade and light of its own.
   */
  *cloud(puffs: readonly (readonly [number, number, number])[], o: { dark: Color; lit: Color; light: readonly [number, number]; alpha?: number; soft?: number; squash?: number; base?: number; rim?: number }): Generator<void> {
    // The body, and its light and shade on a bitmap of their own, laid over it at once.
    const low = this.sub(8, 0.5), c = low.ctx, light = this.sub(7, 0.5).ctx, sq = o.squash ?? 1;
    const len = Math.hypot(o.light[0], o.light[1]) || 1, lx = o.light[0] / len, ly = o.light[1] / len;
    let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
    for (const [x, y, r] of puffs) { x0 = Math.min(x0, x - r); x1 = Math.max(x1, x + r); y0 = Math.min(y0, y - r * sq); y1 = Math.max(y1, y + r * sq); }
    const cx = (x0 + x1) / 2, cy = (y0 + y1) / 2, reach = Math.max(x1 - x0, y1 - y0) / 2;
    const ball = (x: number, y: number, r: number, color: Color, alpha: number, ox: number, oy: number) => {
      light.save();
      light.translate(x, y);
      light.scale(1, sq);
      const g = light.createRadialGradient(ox * r, oy * r, 0, ox * r, oy * r, r);
      g.addColorStop(0, hex(color, alpha));
      g.addColorStop(0.6, hex(color, alpha * 0.45));
      g.addColorStop(1, hex(color, 0));
      light.fillStyle = g;
      light.beginPath();
      light.arc(ox * r, oy * r, r, 0, Math.PI * 2);
      light.fill();
      light.restore();
    };
    // The body: every puff, one flat shape.
    c.fillStyle = hex(mix(o.dark, o.lit, 0.3));
    for (const [x, y, r] of puffs) {
      c.beginPath();
      c.ellipse(x, y, r, r * sq, 0, 0, Math.PI * 2);
      c.fill();
    }
    // The whole of it lit from one side and dark on the other.
    const g = light.createLinearGradient(cx + lx * reach, cy + ly * reach, cx - lx * reach, cy - ly * reach);
    g.addColorStop(0, hex(o.lit, 0.85)); g.addColorStop(0.5, hex(mix(o.dark, o.lit, 0.4), 0.5)); g.addColorStop(1, hex(o.dark, 0.9));
    light.fillStyle = g;
    light.fillRect(x0, y0 - reach, x1 - x0, y1 - y0 + 2 * reach);
    yield;
    for (const [index, [x, y, r]] of puffs.entries()) {
      ball(x, y, r * 0.95, o.dark, 0.32, -lx * 0.45, -ly * 0.45);
      if (index % 15 === 14) yield;
    }
    for (const [index, [x, y, r]] of puffs.entries()) {
      ball(x, y, r * 0.75, o.lit, 0.4 + (o.rim ?? 0) * 0.4, lx * 0.35, ly * 0.35);
      if (index % 15 === 14) yield;
    }
    yield;
    c.save();
    c.resetTransform();
    c.globalCompositeOperation = "source-atop";
    c.drawImage(light, 0, 0);
    c.restore();
    if (o.base !== undefined) {
      c.globalCompositeOperation = "destination-out";
      c.fillStyle = this.gradient(c, [["#000000", 0, 0], ["#000000", 1, 1]], o.base - 6 * this.k, o.base + 10 * this.k);
      c.fillRect(-this.W, o.base - 6 * this.k, this.W * 3, this.H);
    }
    yield;
    this.up(low, { alpha: o.alpha ?? 1, blur: (o.soft ?? 3) * this.k });
  }

  /** Puffs heaped into a cumulus `w` wide and `h` tall (fractions) on a flat base at `y`: big ones inside, small ones round its dome. */
  cumulus(x: number, y: number, w: number, h: number, seed: number): [number, number, number][] {
    const rand = random(seed), n = noise(seed), puffs: [number, number, number][] = [];
    const W = w * this.W, Hh = h * this.H, X = x * this.W, Y = y * this.H;
    const dome = (u: number) => Hh * Math.sqrt(Math.max(0, 1 - u * u)) * (0.75 + 0.25 * fbm(n, u * 3 + 5));
    for (let i = 0; i < 14; i++) {
      const u = rand() * 1.6 - 0.8;
      const r = dome(u) * (0.35 + rand() * 0.2);
      puffs.push([X + u * W * 0.5, Y - r * 0.9, r]);
    }
    const edge = 30 + Math.round(w * 120);
    for (let i = 0; i < edge; i++) {
      const u = (i / (edge - 1)) * 2 - 1, top = dome(u);
      const r = Math.max(Hh * 0.05, top * (0.12 + rand() * 0.14) + Hh * 0.04);
      puffs.push([X + u * W * 0.5, Y - Math.max(r, top - r * 0.8), r]);
    }
    return puffs;
  }

  /** Long, thin puffs in rows across a band: stratus, or streaks at sunset. */
  streaks(x: number, y: number, w: number, h: number, count: number, seed: number, size = 1, gaps = true): [number, number, number][] {
    const rand = random(seed), n = noise(seed), puffs: [number, number, number][] = [];
    const rows = Math.max(1, Math.round(h / 0.035));
    for (let i = 0; i < count; i++) {
      const row = Math.floor(rand() * rows), u = rand() * 2 - 1, fx = x + u * w * 0.5;
      const ry = y + (rows > 1 ? (row / (rows - 1) - 0.5) * h : 0) + fbm(n, fx * 4 + row * 3) * 0.02 + (rand() - 0.5) * 0.008;
      // Rows break up: some stretches have no cloud at all.
      if (gaps && fbm(n, fx * 3 + row * 7.7 + 40) < -0.15) continue;
      puffs.push([fx * this.W, ry * this.H, (0.018 + rand() * 0.03) * size * this.W * (1 - Math.abs(u) * 0.5)]);
    }
    return puffs;
  }

  /**
   * Rows of cloudlets lit from below: each a few lumps, dark on top, with an underside that burns
   * gold nearest the sun and rose further off. Rows higher up are nearer and larger; rows close to
   * the horizon thin out into lines of light.
   */
  *bands(o: BandOptions): Generator<void> {
    const rand = random(o.seed), n = noise(o.seed), sheet = this.layer(2);
    // The bodies that leave only the undersides' rims, a row at a time, cut out at once.
    const mask = o.undersides ? this.layer(1) : undefined;
    for (let row = o.rows - 1; row >= 0; row--) {
      const along = row / Math.max(1, o.rows - 1);
      const y0 = (o.top + (o.bottom - o.top) * along ** 0.75) * this.H;
      const scale = 1 - along * 0.72;
      for (let x = -0.08 + rand() * 0.04; x < 1.08; x += (0.035 + rand() * 0.05) * scale) {
        if (fbm(n, x * 4.5 + row * 9.3) * 0.5 + 0.5 > o.cover + 0.15 * (1 - along)) continue;
        const w = (0.03 + rand() * 0.07) * scale * this.W, h = w * (0.14 + rand() * 0.1);
        const y = y0 + fbm(n, x * 2 + row * 3.7 + 50) * 0.02 * this.H;
        const heat = Math.exp(-(((x - o.sun[0]) / 0.32) ** 2)) * (0.45 + 0.55 * along);
        const under = hex(mix(o.far, o.near, heat)), body = hex(mix(o.dark, o.warm, 0.15 + heat * 0.55 + along * 0.2));
        const lumps = 2 + Math.floor(rand() * 3);
        const parts = Array.from({ length: lumps }, (_, i) => {
          const u = (i + 0.5) / lumps - 0.5;
          return [x * this.W + u * w * 0.8 + (rand() - 0.5) * w * 0.1, y + (rand() - 0.5) * h * 0.4, (w / lumps) * (0.75 + rand() * 0.5), h * (0.7 + rand() * 0.5)] as const;
        });
        sheet.fillStyle = o.undersides ? hex(mix(under, "#fff2c0", 0.45), 0.85) : under;
        for (const [cx, cy, rx, ry] of parts) { sheet.beginPath(); sheet.ellipse(cx, cy + ry * 0.32, rx, ry * 0.6, 0, 0, Math.PI * 2); sheet.fill(); }
        // The body over it leaves the underside a crescent of light.
        const over = mask ?? sheet;
        over.fillStyle = mask ? "#000000" : body;
        for (const [cx, cy, rx, ry] of parts) { over.beginPath(); over.ellipse(cx, cy - ry * 0.08, rx * 0.97, ry * 0.55, 0, 0, Math.PI * 2); over.fill(); }
      }
      yield;
      if (!mask) continue;
      this.blit(sheet, mask, { op: "destination-out" });
      mask.resetTransform();
      mask.clearRect(0, 0, this.pw, this.ph);
      this.base(mask);
    }
    this.put(sheet);
    yield;
    // The light of the undersides spills into the air round them.
    const low = this.sub(8, 0.25);
    low.ctx.resetTransform();
    paste(low.ctx, sheet, 0, 0, low.pw, low.ph);
    this.up(low, { op: "lighter", blur: 7 * this.k, alpha: o.undersides ? 0.6 : 0.35 });
  }

  /** Light falling in shafts from `x`, `y` between `a0` and `a1` degrees (0 is right, 90 down). */
  *rays(x: number, y: number, a0: number, a1: number, count: number, length: number, color: Color, alpha: number, seed: number): Generator<void> {
    const low = this.sub(8, 0.5), shafts = low.ctx, rand = random(seed), cx = x * this.W, cy = y * this.H, l = length * this.W;
    const g = shafts.createRadialGradient(cx, cy, 0, cx, cy, l);
    g.addColorStop(0, hex(color, alpha)); g.addColorStop(0.35, hex(color, alpha * 0.5)); g.addColorStop(1, hex(color, 0));
    shafts.fillStyle = g;
    for (let i = 0; i < count; i++) {
      const a = ((a0 + (a1 - a0) * ((i + rand() * 0.8) / count)) * Math.PI) / 180, da = (0.4 + rand() * 1.6) * Math.PI / 180;
      shafts.beginPath();
      shafts.moveTo(cx, cy);
      shafts.lineTo(cx + Math.cos(a - da) * l, cy + Math.sin(a - da) * l);
      shafts.lineTo(cx + Math.cos(a + da) * l, cy + Math.sin(a + da) * l);
      shafts.closePath();
      shafts.globalAlpha = 0.4 + rand() * 0.6;
      shafts.fill();
    }
    yield;
    this.up(low, { op: "lighter", blur: 5 * this.k });
  }

  /** A range of hills or mountains, with trees along its crest if asked, on the lake's far shore. */
  *ridge(o: RidgeOptions): Generator<void> {
    const n = noise(o.seed), rand = random(o.seed + 1);
    const step = 1.5 / this.sx, cols = Math.ceil(this.W / step) + 1;
    const from = o.from ?? -0.1, to = o.to ?? 1.1;
    const top = new Float32Array(cols);
    for (let i = 0; i < cols; i++) {
      const f = (i * step) / this.W;
      const s = fbm(n, f * o.freq, 5);
      const shape = (0.5 + 0.5 * s) * (1 - (o.sharp ?? 0)) + (1 - Math.abs(s) * 1.6) * (o.sharp ?? 0);
      const ground = (o.y - o.amp * shape) * this.H;
      const e = smooth(from, from + 0.12, f) * (1 - smooth(to - 0.12, to, f));
      top[i] = this.hz + (ground - this.hz) * e;
    }
    if (o.trees) {
      const t = o.trees, tFrom = t.from ?? from, tTo = t.to ?? to, land = top.slice();
      for (let x = tFrom * this.W; x < tTo * this.W; x += t.spacing * this.k * (0.55 + rand() * 0.9)) {
        const f = x / this.W;
        const e = smooth(tFrom, tFrom + 0.04, f) * (1 - smooth(tTo - 0.04, tTo, f));
        const ht = t.height * this.H * (0.45 + rand() * 0.75) * e;
        if (ht < this.k * 0.5) continue;
        const hw = t.kind === "pine" ? ht * (0.16 + rand() * 0.1) : ht * (0.45 + rand() * 0.35);
        const i0 = Math.max(0, Math.floor((x - hw) / step)), i1 = Math.min(cols - 1, Math.ceil((x + hw) / step));
        const ground = land[Math.max(0, Math.min(cols - 1, Math.round(x / step)))]!;
        const jag = rand() * 10;
        for (let i = i0; i <= i1; i++) {
          const d = Math.abs(i * step - x) / hw;
          if (d >= 1) continue;
          let p: number;
          if (t.kind === "pine") {
            // Tiers of branches: the side steps in and out as it rises.
            const tier = 0.5 + 0.5 * Math.sin((1 - d) * 9 + jag);
            p = ht * (1 - d) * (0.9 + 0.1 * tier) + (d < 0.08 ? ht * 0.06 : 0);
          } else {
            p = ht * Math.sqrt(1 - d * d) * (0.9 + 0.1 * Math.sin(d * 13 + jag));
          }
          top[i] = Math.min(top[i]!, ground - p + ht * 0.25);
        }
      }
    }
    let peak = this.hz;
    for (const value of top) peak = Math.min(peak, value);
    const fillTo = (ctx: CanvasRenderingContext2D) => {
      ctx.beginPath();
      ctx.moveTo(-step, this.hz + 1.5 * this.k);
      for (let i = 0; i < cols; i++) ctx.lineTo(i * step, top[i]!);
      ctx.lineTo(this.W + step, this.hz + 1.5 * this.k);
      ctx.closePath();
    };
    const { ctx } = this;
    fillTo(ctx);
    ctx.fillStyle = this.gradient(ctx, [[o.color, 0], [o.foot, 1]], peak, this.hz);
    ctx.fill();
    if (this.land) {
      fillTo(this.land);
      this.land.fillStyle = "#000000";
      this.land.fill();
    }
    yield;
    if (o.relief) yield* this.rock(top, step, peak, fillTo, o.relief, o.seed);
    if (o.rim) {
      ctx.save();
      ctx.globalCompositeOperation = "lighter";
      ctx.strokeStyle = hex(o.rim.color, o.rim.alpha);
      ctx.lineWidth = 1.6 * this.k;
      ctx.beginPath();
      for (let i = 0; i < cols; i++) if (i === 0) ctx.moveTo(0, top[0]! + 0.8 * this.k); else ctx.lineTo(i * step, top[i]! + 0.8 * this.k);
      ctx.stroke();
      ctx.restore();
    }
  }

  /**
   * The rock of a range below its crest `top`: spurs and gullies that run down the fall line of
   * each flank, the sides turned to the light lit and the others in shade, the whole flank lit or
   * shaded with them, fading out towards the foot. Shaded pixel by pixel at half resolution.
   */
  private *rock(top: Float32Array, step: number, peak: number, fillTo: (ctx: CanvasRenderingContext2D) => void, relief: NonNullable<RidgeOptions["relief"]>, seed: number): Generator<void> {
    const low = this.sub(8, 0.5), { light, amount } = relief;
    const lit = rgb(relief.lit), shade = rgb(relief.shade);
    const crest = (x: number) => top[Math.max(0, Math.min(top.length - 1, Math.round(x / step)))]!;
    // The lean of the fall line under each column: down and away from the higher ground, from the
    // crest's slope smoothed wide, so neighbouring spurs run side by side and never cross.
    const columns = low.pw, reach = 0.035 * this.W;
    const slope = new Float32Array(columns);
    for (let px = 0; px < columns; px++) {
      const x = px / low.sx;
      slope[px] = (crest(x + reach) - crest(x - reach)) / (2 * reach);
    }
    const lean = new Float32Array(columns), wide = Math.max(1, Math.round(0.05 * this.W * low.sx));
    for (let px = 0; px < columns; px++) {
      let sum = 0, count = 0;
      for (let q = Math.max(0, px - wide); q <= Math.min(columns - 1, px + wide); q++) { sum += slope[q]!; count++; }
      lean[px] = Math.max(-1.1, Math.min(1.1, -(sum / count) * 1.4));
    }
    const spurs = noise(seed + 5), wander = noise(seed + 6), spacing = 30 * this.k;
    const y0 = Math.max(0, Math.floor((peak - this.box.y * this.H) * low.sy)), y1 = Math.min(low.ph, Math.ceil((this.hz - this.box.y * this.H) * low.sy));
    if (y1 <= y0) return;
    const image = new ImageData(columns, y1 - y0), data = image.data;
    for (let py = y0; py < y1; py++) {
      const y = py / low.sy + this.box.y * this.H;
      for (let px = 0; px < columns; px++) {
        const x = px / low.sx + this.box.x * this.W, c = crest(x);
        if (y < c) continue;
        const depth = y - c, t = depth / Math.max(1, this.hz - c);
        const fade = smooth(0, 0.04, t) * (1 - smooth(0.25, 0.95, t));
        if (fade <= 0) continue;
        // Along the fall line u stays the same: a spur is a line of constant u.
        const u = (x + lean[px]! * depth) / spacing + 0.5 * fbm(wander, depth / (45 * this.k) + x / (300 * this.k), 2);
        const rise = fbm(spurs, u + 0.06, 3) - fbm(spurs, u - 0.06, 3);
        const facing = rise * -light * 6 + slope[px]! * light * 2.5;
        const v = Math.max(-1, Math.min(1, facing)) * fade;
        const color = v > 0 ? lit : shade;
        const at = ((py - y0) * columns + px) * 4;
        data[at] = color[0]; data[at + 1] = color[1]; data[at + 2] = color[2];
        data[at + 3] = Math.abs(v) * amount * 255;
      }
      if ((py - y0) % 6 === 5) yield;
    }
    low.ctx.putImageData(image, 0, y0);
    yield;
    const faces = this.layer(1);
    this.up(low, {}, faces);
    faces.globalCompositeOperation = "destination-in";
    fillTo(faces);
    faces.fillStyle = "#000000";
    faces.fill();
    yield;
    this.put(faces);
  }

  /** Air between ranges: `color` thickening from nothing at `y` to `alpha` at the water. */
  haze(y: number, color: Color, alpha: number, y1 = HORIZON): void {
    const { ctx } = this;
    ctx.fillStyle = this.gradient(ctx, [[color, 0, 0], [color, 0.6, alpha * 0.55], [color, 1, alpha]], y * this.H, y1 * this.H);
    ctx.fillRect(-this.W, y * this.H, this.W * 3, (y1 - y) * this.H + 0.5);
  }

  /** How far the reflection of the row at depth `d` (0 at the shore, 1 at the bottom) shifts sideways, in plate px. */
  waver(y: number): number {
    const d = Math.max(0, (y - this.hz) / (this.H - this.hz));
    const u = y / this.k;
    return this.ripple * this.k * (0.15 + d * 1.6) * (Math.sin(u * 0.55) * 0.55 + Math.sin(u * 0.23 + 1.3) * 0.3 + Math.sin(u * 1.37 + 0.4) * 0.15);
  }

  /** Mirrors what `src` (a bitmap this one's size) holds above the shore onto the lake of `dst`. */
  *reflect(dst: CanvasRenderingContext2D, src: CanvasRenderingContext2D, strength: number, flat = false): Generator<void> {
    const top = this.box.y * this.H, rows = 2;
    const first = Math.max(0, Math.floor((this.hz - top) * this.sy));
    let count = 0;
    for (let r = first; r < this.ph; r += rows) {
      const y = r / this.sy + top;
      const d = (y - this.hz) / (this.H - this.hz);
      const sr = Math.round((2 * this.hz - y - top) * this.sy) - rows;
      if (sr + rows <= 0) continue;
      dst.save();
      dst.resetTransform();
      dst.globalAlpha = flat ? strength : strength * (0.95 - 0.45 * d);
      const dx = this.waver(y) * this.sx;
      paste(dst, src, 0, Math.max(0, sr), this.pw, rows, dx - 6, r, this.pw + 12, rows);
      dst.restore();
      if (++count % 25 === 0) yield;
    }
  }

  /** The lake: the plate so far mirrored in it, wavering, darker towards the viewer. */
  *water(o: WaterOptions): Generator<void> {
    const { ctx } = this;
    const copy = this.layer(0);
    this.blit(copy, ctx);
    ctx.fillStyle = this.gradient(ctx, [[o.top, 0], [o.deep, 1]], this.hz, this.H);
    ctx.fillRect(-this.W, this.hz, this.W * 3, this.H);
    yield;
    const mirror = this.layer(1);
    yield* this.reflect(mirror, copy, 1);
    this.put(mirror, { alpha: o.reflect });
    yield;
    ctx.fillStyle = this.gradient(ctx, [[o.deep, 0, 0.05], [o.deep, 0.5, 0.3], [o.deep, 1, 0.62]], this.hz, this.H);
    ctx.fillRect(-this.W, this.hz, this.W * 3, this.H);
    // Ripples: light from the sky on their far sides, shade on their near ones.
    const rand = random(17), light = o.light ?? mix(o.top, "#ffffff", 0.25);
    const lines = Math.round((o.lines ?? 1) * 260 * (0.4 + 0.6 * this.dense()));
    for (let i = 0; i < lines; i++) {
      const d = rand() ** 1.7, y = this.hz + d * (this.H - this.hz) + 2 * this.k;
      const len = (0.01 + d * 0.16 * rand()) * this.W, th = Math.max(0.5 / this.sy, (0.25 + d * 1.6) * this.k);
      const bright = rand() < 0.55;
      ctx.fillStyle = bright ? hex(light, 0.05 + rand() * 0.08) : hex("#000000", 0.08 + rand() * 0.1);
      ctx.fillRect(rand() * this.W * 1.1 - len / 2, y, len, th);
    }
    // Where the water meets the shore, a line of light.
    ctx.fillStyle = hex(o.shore ?? light, 0.35);
    ctx.fillRect(-this.W, this.hz, this.W * 3, Math.max(0.6 / this.sy, 0.9 * this.k));
  }

  /** The light of the sun or the moon on the water at `x`: short strokes, widening towards the viewer. */
  *road(x: number, width: number, color: Color, alpha: number, seed: number, count = 420, ctx = this.ctx): Generator<void> {
    yield* this.added(ctx, function* (p, sheet) {
      const rand = random(seed);
      const n = Math.round(count * (0.35 + 0.65 * p.dense()));
      for (let i = 0; i < n; i++) {
        const d = rand() ** 1.25, y = p.hz + (0.004 + d) * (p.H - p.hz);
        const spread = width * p.W * (0.25 + d * 1.5);
        const dx = gauss(rand) * spread;
        const len = (0.004 + d * 0.03) * p.W * (0.3 + rand());
        const th = Math.max(0.5 / p.sy, (0.3 + d * 2.2) * p.k);
        sheet.fillStyle = hex(color, alpha * (0.3 + rand() * 0.7) * (1 - Math.abs(dx) / (spread * 2.6)));
        sheet.fillRect(x * p.W + dx - len / 2, y, len, th);
        if (i % 250 === 249) yield;
      }
    });
  }

  /** Points of glare on choppy water around `x`, some of them crossed stars. */
  *sparkles(x: number, width: number, count: number, seed: number, ctx = this.ctx): Generator<void> {
    yield* this.added(ctx, function* (p, sheet) {
      const rand = random(seed);
      const n = Math.round(count * (0.4 + 0.6 * p.dense()));
      for (let i = 0; i < n; i++) {
        const d = rand() ** 1.3, y = p.hz + (0.01 + d * 0.98) * (p.H - p.hz);
        const px = x * p.W + gauss(rand) * width * p.W * (0.4 + d * 1.4);
        const bright = rand() ** 4, r = Math.max(0.5 / p.sx, (0.4 + d * 1.2 + bright * 1.5) * p.k);
        sheet.fillStyle = hex("#fffbea", 0.35 + bright * 0.65);
        sheet.fillRect(px - r, y - r * 0.6, 2 * r, r * 1.2);
        if (bright > 0.35) {
          const l = r * (5 + bright * 10);
          sheet.fillStyle = hex("#fff6dc", 0.25 + bright * 0.5);
          sheet.fillRect(px - l, y - 0.25 * r, 2 * l, 0.5 * r);
          sheet.fillRect(px - 0.25 * r, y - l * 0.6, 0.5 * r, l * 1.2);
        }
        if (i % 250 === 249) yield;
      }
    });
  }

  /** Banks of mist lying at `y`, `depth` thick. */
  *fog(y: number, depth: number, color: Color, alpha: number, seed: number, ctx: CanvasRenderingContext2D = this.ctx): Generator<void> {
    const low = this.sub(8, 0.25), bank = low.ctx, rand = random(seed);
    bank.fillStyle = hex(color, 1);
    for (let i = 0; i < 60; i++) {
      const cx = (rand() * 1.4 - 0.2) * this.W, cy = (y + (rand() - 0.5) * depth) * this.H;
      bank.globalAlpha = 0.08 + rand() * 0.16;
      bank.beginPath();
      bank.ellipse(cx, cy, (0.08 + rand() * 0.22) * this.W, depth * this.H * (0.2 + rand() * 0.35), 0, 0, Math.PI * 2);
      bank.fill();
    }
    yield;
    this.up(low, { alpha, blur: depth * this.H * 0.18 }, ctx);
  }

  /** Rain falling in streaks over `box`, thinning out at its foot; `period` repeats it downwards. */
  *rain(box: Box, slant: number, density: number, color: Color, alpha: number, seed: number, ctx: CanvasRenderingContext2D = this.ctx, period = 0): Generator<void> {
    const sheet = this.layer(1), rand = random(seed);
    sheet.strokeStyle = hex(color, 1);
    sheet.lineCap = "round";
    const n = Math.round(density * box.w * 1400 * (0.4 + 0.6 * this.dense()));
    const height = period > 0 ? period : box.h;
    for (let i = 0; i < n; i++) {
      const x = (box.x + rand() * box.w) * this.W, y = (box.y + rand() * height) * this.H, l = (0.02 + rand() * 0.05) * this.H;
      sheet.globalAlpha = 0.15 + rand() * 0.5;
      sheet.lineWidth = (0.4 + rand() * 0.9) * this.k;
      for (let copy = 0; copy * height < box.h + 0.1; copy++) {
        const oy = copy * height * this.H;
        sheet.beginPath();
        sheet.moveTo(x + slant * oy, y + oy);
        sheet.lineTo(x + slant * (oy + l), y + oy + l);
        sheet.stroke();
        if (period <= 0) break;
      }
      if (i % 120 === 119) yield;
    }
    if (period <= 0) {
      sheet.globalAlpha = 1;
      sheet.globalCompositeOperation = "destination-in";
      sheet.fillStyle = this.gradient(sheet, [["#000000", 0, 0.2], ["#000000", 0.25, 1], ["#000000", 0.75, 0.8], ["#000000", 1, 0]], box.y * this.H, (box.y + box.h) * this.H);
      sheet.fillRect(-this.W, -this.H, this.W * 3, this.H * 3);
    }
    yield;
    this.blit(ctx, sheet, { alpha });
  }

  /** A stroke of lightning from `x0`, `y0` to `x1`, `y1`, forking. */
  *bolt(x0: number, y0: number, x1: number, y1: number, seed: number, ctx: CanvasRenderingContext2D = this.ctx, alpha = 1): Generator<void> {
    const rand = random(seed), paths: [number, number][][] = [];
    const walk = (ax: number, ay: number, bx: number, by: number, rough: number, depth: number) => {
      let points: [number, number][] = [[ax, ay], [bx, by]];
      for (let pass = 0; pass < 7; pass++) {
        const next: [number, number][] = [points[0]!];
        for (let i = 1; i < points.length; i++) {
          const [px, py] = points[i - 1]!, [qx, qy] = points[i]!;
          const len = Math.hypot(qx - px, qy - py);
          next.push([(px + qx) / 2 + gauss(rand) * len * rough, (py + qy) / 2 + gauss(rand) * len * rough * 0.3], [qx, qy]);
        }
        points = next;
      }
      paths.push(points);
      if (depth < 2) {
        for (let b = 0; b < 3 - depth; b++) {
          const at = points[Math.floor(points.length * (0.15 + rand() * 0.5))]!;
          const len = Math.hypot(bx - ax, by - ay) * (0.25 + rand() * 0.3);
          const angle = Math.atan2(by - ay, bx - ax) + (rand() < 0.5 ? -1 : 1) * (0.4 + rand() * 0.6);
          walk(at[0], at[1], at[0] + Math.cos(angle) * len, at[1] + Math.sin(angle) * len, rough, depth + 1);
        }
      }
    };
    walk(x0 * this.W, y0 * this.H, x1 * this.W, y1 * this.H, 0.32, 0);
    const low = this.sub(8, 0.5), glow = low.ctx;
    const stroke = (target: CanvasRenderingContext2D, width: number, color: string) => {
      target.strokeStyle = color;
      target.lineJoin = "round";
      target.lineCap = "round";
      for (const [index, points] of paths.entries()) {
        target.lineWidth = width * (index === 0 ? 1 : 0.45);
        target.beginPath();
        for (const [i, [x, y]] of points.entries()) if (i === 0) target.moveTo(x, y); else target.lineTo(x, y);
        target.stroke();
      }
    };
    stroke(glow, 7 * this.k, hex("#b9a6ff", 0.9));
    yield;
    this.up(low, { op: "lighter", blur: 12 * this.k, alpha }, ctx);
    yield;
    const core = this.layer(1);
    stroke(core, 1.6 * this.k, "#ffffff");
    yield;
    this.blit(ctx, core, { op: "lighter", alpha });
  }

  /** A rainbow round the point `x`, `y` (below the horizon, opposite the sun), `r` of the width. */
  *rainbow(x: number, y: number, r: number, alpha: number, below = HORIZON): Generator<void> {
    const { ctx } = this, cx = x * this.W, cy = y * this.H, R = r * this.W;
    // A square round the centre, cut off at `below`.
    const square = (r: number) => ctx.fillRect(cx - r, cy - r, r * 2, Math.max(0, Math.min(r * 2, below * this.H - (cy - r))));
    const bow = (inner: number, outer: number, colors: readonly string[], a: number) => {
      ctx.save();
      ctx.globalCompositeOperation = "lighter";
      const g = ctx.createRadialGradient(cx, cy, inner, cx, cy, outer);
      g.addColorStop(0, hex(colors[0]!, 0));
      colors.forEach((color, i) => g.addColorStop(0.1 + (0.8 * i) / (colors.length - 1), hex(color, a)));
      g.addColorStop(1, hex(colors[colors.length - 1]!, 0));
      ctx.fillStyle = g;
      square(outer);
      ctx.restore();
    };
    const spectrum = ["#6a3cff", "#2f6bff", "#22c46a", "#f2e33a", "#ff9a2a", "#ff3b2a"];
    bow(R * 0.86, R * 1.02, spectrum, alpha);
    yield;
    bow(R * 1.24, R * 1.42, [...spectrum].reverse(), alpha * 0.4);
    yield;
    // Inside the bow the sky is brighter; between the bows, darker (Alexander's band).
    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, R * 0.9);
    g.addColorStop(0, "#ffffff00"); g.addColorStop(0.8, hex("#ffffff", alpha * 0.1)); g.addColorStop(1, "#ffffff00");
    ctx.fillStyle = g;
    square(R);
    ctx.restore();
  }

  /** A bird in flight, wings up (`flap` 1) or level (0). */
  bird(x: number, y: number, size: number, flap: number, color: Color, ctx = this.ctx): void {
    const px = x * this.W, py = y * this.H, s = size * this.k;
    ctx.strokeStyle = hex(color);
    ctx.lineWidth = s * 0.22;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(px - s, py - s * 0.35 * flap);
    ctx.quadraticCurveTo(px - s * 0.45, py - s * 0.55 * flap - s * 0.1, px, py);
    ctx.quadraticCurveTo(px + s * 0.45, py - s * 0.55 * flap - s * 0.1, px + s, py - s * 0.35 * flap);
    ctx.stroke();
  }

  /** A flock of starlings: a ribbon of specks swooping along an S, thick in its middle. */
  *murmuration(x: number, y: number, w: number, h: number, count: number, seed: number, color: Color, ctx = this.ctx): Generator<void> {
    const rand = random(seed), n = noise(seed), phase = rand() * 6;
    ctx.fillStyle = hex(color, 0.85);
    const total = Math.round(count * (0.35 + 0.65 * this.dense()));
    for (let i = 0; i < total; i++) {
      const t = rand();
      const cx = x + w * (t - 0.5), cy = y + h * 0.42 * Math.sin(t * Math.PI * 1.6 + phase);
      const thick = h * (0.06 + 0.4 * Math.sin(Math.PI * t) ** 1.5 * (0.6 + 0.4 * fbm(n, t * 5)));
      const off = gauss(rand) * thick;
      const fx = cx + off * 0.35 * Math.cos(t * 5 + phase), fy = cy + off;
      const r = Math.max(0.45 / this.sx, (0.45 + rand() * 0.6) * this.k);
      ctx.fillRect(fx * this.W - r, fy * this.H - r * 0.7, r * 2, r * 1.4);
      if (i % 1500 === 1499) yield;
    }
  }

  /** The lights of a town along the far shore, `x0` to `x1`, and their pillars in the water. */
  *lights(x0: number, x1: number, y: number, count: number, seed: number, ctx = this.ctx, shimmer = seed): Generator<void> {
    yield* this.added(ctx, function* (p, sheet) {
      const rand = random(seed), flicker = random(shimmer);
      const palette = ["#ffcf7a", "#ffb35c", "#ffe6b0", "#bfe4ff", "#ff9a52"];
      for (let i = 0; i < count; i++) {
        const f = x0 + (x1 - x0) * (rand() + rand()) / 2;
        const px = f * p.W, py = (y - rand() ** 2 * 0.035) * p.H;
        const color = palette[Math.floor(rand() * rand() * palette.length)]!;
        const bright = rand() ** 2, r = Math.max(0.5 / p.sx, (0.6 + bright * 1.2) * p.k);
        sheet.fillStyle = hex(color, 0.6 + bright * 0.4);
        sheet.fillRect(px - r, py - r, r * 2, r * 2);
        p.glow(f, py / p.H, r * 5 / p.W, r * 5 / p.W, color, 0.3 + bright * 0.3, "source-over", sheet);
        // Its pillar: dashes down the water, wavering more the nearer they are.
        const reach = (0.12 + bright * 0.3) * (p.H - p.hz);
        for (let yy = p.hz + (p.hz - py) + p.k; yy < p.hz + reach; yy += (1 + flicker() * 2.5) * p.k) {
          const d = (yy - p.hz) / reach;
          sheet.fillStyle = hex(color, (0.5 + bright * 0.4) * (1 - d) * (0.3 + flicker() * 0.7));
          const w = r * (1 + flicker() * 2.5 + d * 3);
          sheet.fillRect(px + p.waver(yy) * 0.6 - w / 2, yy, w, Math.max(0.5 / p.sy, 0.9 * p.k));
        }
        if (i % 15 === 14) yield;
      }
    });
  }

  /** Fireflies over the shore and the shallows, with their glints in the water. */
  *fireflies(count: number, seed: number, ctx = this.ctx): Generator<void> {
    yield* this.added(ctx, function* (p, sheet) {
      const rand = random(seed);
      for (let i = 0; i < count; i++) {
        const x = rand(), y = HORIZON - 0.02 - rand() ** 1.5 * 0.2 + (rand() < 0.35 ? 0.04 + rand() * 0.1 : 0);
        const bright = rand(), r = (0.8 + bright * 1.4) * p.k;
        p.glow(x, y, r * 9 / p.W, r * 9 / p.W, "#d8ff6a", 0.25 + bright * 0.35, "source-over", sheet);
        sheet.fillStyle = hex("#f6ffc0", 0.6 + bright * 0.4);
        sheet.fillRect(x * p.W - r / 2, y * p.H - r / 2, r, r);
        if (y < HORIZON) p.glow(x, 2 * HORIZON - y, r * 7 / p.W, r * 3 / p.W, "#d8ff6a", (0.12 + bright * 0.18) * Math.max(0, 1 - (HORIZON - y) * 6), "source-over", sheet);
        if (i % 20 === 19) yield;
      }
    });
  }

  /** A sail on the water at `x`, its hull at the depth `d` into the lake, with its reflection. */
  sail(x: number, d: number, size: number, color: Color, shade: Color): void {
    const { ctx } = this, px = x * this.W, py = this.hz + d * (this.H - this.hz), s = size * this.k;
    const shape = (dir: 1 | -1, alpha: number) => {
      ctx.globalAlpha = alpha;
      ctx.fillStyle = hex(color);
      ctx.beginPath(); ctx.moveTo(px, py - dir * s * 0.15); ctx.lineTo(px, py - dir * s * 1.6); ctx.lineTo(px + s * 0.75, py - dir * s * 0.15); ctx.closePath(); ctx.fill();
      ctx.fillStyle = hex(shade);
      ctx.beginPath(); ctx.moveTo(px - s * 0.05, py - dir * s * 0.12); ctx.lineTo(px - s * 0.05, py - dir * s * 1.25); ctx.lineTo(px - s * 0.55, py - dir * s * 0.12); ctx.closePath(); ctx.fill();
      ctx.fillStyle = "#1a1d24";
      ctx.fillRect(px - s * 0.6, py - (dir > 0 ? s * 0.14 : 0), s * 1.45, s * 0.14);
    };
    ctx.save();
    shape(-1, 0.35);
    shape(1, 1);
    ctx.restore();
  }

  /** Grass and reeds against the light at the foot of the plate, `side` 0 left, 1 right. */
  *reeds(side: 0 | 1, reach: number, height: number, color: Color, seed: number): Generator<void> {
    const { ctx } = this, rand = random(seed);
    ctx.strokeStyle = hex(color);
    ctx.lineCap = "round";
    const count = Math.round(reach * 260);
    for (let i = 0; i < count; i++) {
      const f = rand() ** 1.6 * reach, x = (side === 0 ? f : 1 - f) * this.W;
      const h = height * this.H * (0.3 + rand() * 0.7) * (1 - (f / reach) * 0.7);
      const lean = (rand() - 0.5) * h * 0.5;
      ctx.lineWidth = (0.6 + rand() * 1.4) * this.k;
      ctx.beginPath();
      ctx.moveTo(x, this.H + 2);
      ctx.quadraticCurveTo(x + lean * 0.2, this.H - h * 0.5, x + lean, this.H - h);
      ctx.stroke();
      if (rand() < 0.12) {
        ctx.fillStyle = hex(color);
        ctx.beginPath();
        ctx.ellipse(x + lean, this.H - h, 1.2 * this.k, 4.5 * this.k, Math.atan2(lean, h), 0, Math.PI * 2);
        ctx.fill();
      }
      if (i % 80 === 79) yield;
    }
  }

  /** Film grain over everything, and the corners darkened. */
  *finish(grainAlpha: number, vignette: number): Generator<void> {
    const { ctx } = this;
    ctx.save();
    ctx.resetTransform();
    ctx.globalCompositeOperation = "overlay";
    ctx.globalAlpha = grainAlpha;
    const pattern = ctx.createPattern(grain(), "repeat");
    if (pattern) { ctx.fillStyle = pattern; ctx.fillRect(0, 0, this.pw, this.ph); }
    ctx.restore();
    yield;
    ctx.save();
    ctx.resetTransform();
    const r = Math.hypot(this.pw, this.ph) / 2;
    const g = ctx.createRadialGradient(this.pw / 2, this.ph * 0.45, r * 0.45, this.pw / 2, this.ph * 0.45, r * 1.05);
    g.addColorStop(0, "#00000000"); g.addColorStop(1, hex("#000000", vignette));
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, this.pw, this.ph);
    ctx.restore();
  }
}
