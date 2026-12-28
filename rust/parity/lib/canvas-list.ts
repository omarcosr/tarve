// A `<canvas>`'s drawing as both documents compare it: one list of ops with their arguments. The
// TypeScript node carries the TVCL list native reads (native/src/canvas.rs has the format); this
// decodes it strictly, so an op, a code or a byte native's reader would not take is an error. The
// Rust side writes a typed `Command::CanvasDraw` in the same form (tests/canvas/mod.rs). Numbers
// are the list's f32s, colours `#rrggbbaa`, paths their verbs with their points.

const MAGIC = 0x4c435654; // "TVCL" read little-endian
const VERSION = 3;
const CLEARS = 1, OPAQUE = 2;
const RULES = ["nonzero", "evenodd"];
const CAPS = ["butt", "round", "square"];
const JOINS = ["miter", "round", "bevel"];
const ALIGNS = ["start", "end", "left", "right", "center"];
const BASELINES = ["alphabetic", "top", "hanging", "middle", "ideographic", "bottom"];
const COMPOSITES = [
  "source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out",
  "destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge",
  "color-burn", "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity", "clear",
];
/** `FILTER` functions by kind (10 is drop-shadow). */
const FILTERS = ["", "blur", "brightness", "contrast", "grayscale", "hue-rotate", "invert", "opacity", "saturate", "sepia"];
const VARIANT_CAPS = ["normal", "small-caps", "all-small-caps", "petite-caps", "all-petite-caps", "unicase", "titling-caps"];
/** Path verbs by code, with how many points follow each. */
const VERBS: [string, number][] = [["M", 1], ["L", 1], ["Q", 2], ["C", 3], ["Z", 0]];
const GRADIENTS: Record<number, [string, number]> = { 1: ["linear", 4], 2: ["radial", 6], 4: ["conic", 3] };

const utf8 = new TextDecoder("utf-8", { fatal: true });

class Reader {
  at = 0;
  private readonly view: DataView;
  constructor(private readonly bytes: Uint8Array) {
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }

  done(): boolean { return this.at >= this.bytes.length; }

  /** `length` bytes, the reader moved past them and their padding to a word. */
  take(length: number): Uint8Array {
    const end = this.at + ((length + 3) & ~3);
    if (end > this.bytes.length) throw new Error(`canvas list truncated at byte ${this.at} (${this.bytes.length - this.at} left, ${length} wanted)`);
    const slice = this.bytes.subarray(this.at, this.at + length);
    this.at = end;
    return slice;
  }

  word(): number {
    const at = this.at;
    this.take(4);
    return this.view.getUint32(at, true);
  }

  int(): number {
    const at = this.at;
    this.take(4);
    return this.view.getInt32(at, true);
  }

  number(): number {
    const at = this.at;
    this.take(4);
    const value = this.view.getFloat32(at, true);
    if (!Number.isFinite(value)) throw new Error(`canvas list holds a number that is not finite at byte ${at}`);
    return value;
  }

  numbers(count: number): number[] { return Array.from({ length: count }, () => this.number()); }

  string(): string { return utf8.decode(this.take(this.word())); }

  color(): string { return colour(this.word()); }
}

/** An RGBA word (R in its low byte) as `#rrggbbaa`. */
function colour(rgba: number): string {
  return "#" + [0, 8, 16, 24].map(shift => ((rgba >>> shift) & 0xff).toString(16).padStart(2, "0")).join("");
}

function named(names: string[], code: number, what: string): string {
  const name = names[code];
  if (!name) throw new Error(`unknown canvas ${what} ${code}`);
  return name;
}

function unused(bytes: number[], op: string): void {
  if (bytes.some(byte => byte !== 0)) throw new Error(`canvas ${op} op with header bytes ${bytes.join(", ")}`);
}

function paint(reader: Reader): Record<string, unknown> {
  const kind = reader.word();
  if (kind === 0) return { kind: "solid", color: reader.color() };
  if (kind === 3) {
    const image = reader.word();
    const [repeat, sampling, ...rest] = bytesOf(reader.word());
    if (repeat! > 3) throw new Error(`unknown canvas pattern repetition ${repeat}`);
    unused(rest, "pattern");
    return { kind: "pattern", image, repeat: [(repeat! & 1) !== 0, (repeat! & 2) !== 0], sampling: samplingOf(sampling!), matrix: reader.numbers(6), alpha: reader.number() };
  }
  const gradient = GRADIENTS[kind];
  if (!gradient) throw new Error(`unknown canvas paint ${kind}`);
  const coords = reader.numbers(gradient[1]);
  const alpha = reader.number();
  const stops = Array.from({ length: reader.word() }, () => [reader.number(), reader.color()]);
  return { kind: gradient[0], coords, alpha, stops };
}

function path(reader: Reader): unknown[] {
  const words = new Reader(reader.take(reader.word() * 4));
  const out: unknown[] = [];
  while (!words.done()) {
    const code = words.word();
    const verb = VERBS[code];
    if (!verb) throw new Error(`unknown canvas path verb ${code}`);
    out.push([verb[0], ...words.numbers(verb[1] * 2)]);
  }
  return out;
}

const bytesOf = (word: number) => [word & 0xff, (word >>> 8) & 0xff, (word >>> 16) & 0xff, (word >>> 24) & 0xff];

/** An `IMAGE` op's or a pattern's sampling: bits 0 and 1 the quality, bit 2 an image from a file. */
function samplingOf(code: number): number {
  if (code > 7) throw new Error(`unknown canvas image sampling ${code}`);
  return code;
}

function op(reader: Reader): Record<string, unknown> {
  const [code, a, b, c] = bytesOf(reader.word()) as [number, number, number, number];
  switch (code) {
    case 1: unused([b, c], "fill"); return { op: "fill", rule: named(RULES, a, "fill rule"), paint: paint(reader), path: path(reader) };
    case 2: {
      unused([c], "stroke");
      const with_ = paint(reader);
      const [width, miterLimit, dashOffset] = reader.numbers(3);
      const dashes = new Reader(reader.take(reader.word() * 4));
      const lengths: number[] = [];
      while (!dashes.done()) lengths.push(dashes.number());
      return { op: "stroke", paint: with_, cap: named(CAPS, a, "line cap"), join: named(JOINS, b, "line join"), width, miterLimit, dashOffset, dashes: lengths, path: path(reader) };
    }
    case 3: {
      if (c & ~7) throw new Error(`unknown canvas text flags ${c}`);
      const color = reader.color();
      const [x, y, size, weight, maxWidth, lineWidth] = reader.numbers(6);
      return {
        op: "text", align: named(ALIGNS, a, "text align"), baseline: named(BASELINES, b, "text baseline"), stroke: (c & 1) !== 0, italic: (c & 4) !== 0,
        maxWidth: c & 2 ? maxWidth : null, color, x, y, size, weight, lineWidth, family: reader.string(), text: reader.string(),
      };
    }
    case 4: {
      if (a & ~3) throw new Error(`unknown canvas image flags ${a}`);
      unused([c], "image");
      const image = reader.word();
      const alpha = reader.number();
      const [x, y, width, height, ...source] = reader.numbers(8);
      return { op: "image", image, sampling: samplingOf(b), alpha, x, y, size: a & 2 ? [width, height] : null, source: a & 1 ? source : null };
    }
    case 5: {
      unused([a, b, c], "pixels");
      const x = reader.int(), y = reader.int(), width = reader.word(), height = reader.word();
      return { op: "pixels", x, y, width, height, rgba: Buffer.from(reader.take(width * height * 4)).toString("hex") };
    }
    case 6: unused([a, b, c], "clear"); return { op: "clear", corners: reader.numbers(8) };
    case 7: unused([a, b, c], "transform"); return { op: "transform", matrix: reader.numbers(6) };
    case 16: unused([b, c], "clip"); return { op: "clip", rule: named(RULES, a, "fill rule"), path: path(reader) };
    case 17: unused([a, b, c], "unclip"); return { op: "unclip", count: reader.word() };
    case 18: {
      if (a & ~7) throw new Error(`unknown canvas text style flags ${a}`);
      unused([c], "text style");
      const [letterSpacing, wordSpacing, stretch] = reader.numbers(3);
      return { op: "textStyle", rtl: (a & 1) !== 0, kerning: (a & 2) === 0, speed: (a & 4) !== 0, caps: named(VARIANT_CAPS, b, "font variant caps"), letterSpacing, wordSpacing, stretch };
    }
    case 19: unused([a, b, c], "reveal"); return { op: "reveal", box: reader.numbers(4) };
    case 32: unused([a, b, c], "shadow"); return { op: "shadow", color: reader.color(), blur: reader.number(), x: reader.number(), y: reader.number() };
    case 33: {
      unused([a, b, c], "filter");
      const filters = Array.from({ length: reader.word() }, () => {
        const kind = reader.word();
        if (kind === 10) return { fn: "drop-shadow", x: reader.number(), y: reader.number(), sigma: reader.number(), color: reader.color() };
        return { fn: named(FILTERS, kind, "filter"), amount: reader.number() };
      });
      return { op: "filter", filters };
    }
    case 34: unused([a, b, c], "text paint"); return { op: "textPaint", paint: paint(reader) };
    case 48: unused([b, c], "composite"); return { op: "composite", mode: named(COMPOSITES, a, "composite") };
    default: throw new Error(`unknown canvas op ${code} at byte ${reader.at - 4}`);
  }
}

/** A node's `canvas` (`{ list: { bytes }, images }`) as its ops. */
export function canvasOps(payload: { list?: { bytes?: Uint8Array }; images?: unknown[] }): Record<string, unknown> {
  const bytes = payload.list?.bytes;
  if (!(bytes instanceof Uint8Array)) throw new Error("a canvas payload without its list's bytes");
  const reader = new Reader(bytes);
  if (reader.word() !== MAGIC) throw new Error("not a canvas list");
  const version = reader.word();
  if (version !== VERSION) throw new Error(`canvas list version ${version}, not ${VERSION}`);
  const [width, height, flags] = [reader.word(), reader.word(), reader.word()];
  if (flags & ~(CLEARS | OPAQUE)) throw new Error(`unknown canvas list flags ${flags}`);
  const ops: unknown[] = [];
  while (!reader.done()) ops.push(op(reader));
  return { width, height, clears: (flags & CLEARS) !== 0, opaque: (flags & OPAQUE) !== 0, ops, images: payload.images ?? [] };
}

/** `document` with each node's `canvas` list as its ops. */
export function withCanvasOps<T>(document: T): T {
  const visit = (node: Record<string, unknown>) => {
    if (node.canvas) node.canvas = canvasOps(node.canvas as Parameters<typeof canvasOps>[0]);
    for (const child of (node.children as Record<string, unknown>[] | undefined) ?? []) visit(child);
  };
  const root = (document as { root?: Record<string, unknown> }).root;
  if (root) visit(root);
  return document;
}
