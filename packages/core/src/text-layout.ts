import type { NativeTextClient, Style, TextRun } from "./protocol";
import { textLayoutSymbols, type TextLayoutSymbols } from "./bridge/binding";
import { layoutStyledText } from "./inline-text";
import { readEnvironment } from "./viewport";

/**
 * The text layout API: a paragraph, or styled runs over it, shaped and broken into lines on this
 * thread exactly as a `<Text>` with the same style and width lays it out (Parley, with the fonts
 * the window has: the app's own, and the system text size), for editors an app draws itself.
 * Offsets are UTF-16, as JavaScript strings count them. Nothing of it loads until the first
 * `layoutText`.
 */

/**
 * The text style keys a layout takes, as a `<Text>`'s style has them (its defaults where absent:
 * 14px, line height 1.5, the UI font, `whiteSpace: "normal"`, which collapses white space: an
 * editor lays its lines out with `"pre"` or `"pre-wrap"`).
 */
export type TextLayoutStyle = Pick<Style, "fontSize" | "fontWeight" | "fontFamily" | "fontStyle" | "lineHeight" | "letterSpacing" | "wordSpacing" | "tabSize"
  | "fontVariantNumeric" | "fontFeatureSettings" | "textAlign" | "textDirection" | "whiteSpace" | "wordBreak" | "overflowWrap" | "textIndent" | "textTransform">;
/**
 * A styled range of the text, in UTF-16 offsets: what a `<Text>`'s phrasing elements make
 * (weight, size, family, decoration, baseline shift, text transform…). A later run over an
 * earlier one wins.
 */
export interface TextLayoutRun { start: number; end: number; style: TextRun["style"] }
export interface TextLayoutOptions {
  style?: TextLayoutStyle;
  runs?: readonly TextLayoutRun[];
  /** The width lines break at; absent (or `Infinity`): only at line breaks. `whiteSpace: "pre" | "nowrap"` never wraps. */
  width?: number;
}
/** A box in the layout, px from its top left. */
export interface TextRect { x: number; y: number; width: number; height: number }
/**
 * A line: its text (`start` to `end`, the line break ending it included), where it starts and
 * how far it advances, its box (`top` to `bottom`), its baseline, and the ascent and descent of
 * the fonts on it.
 */
export interface TextLine { start: number; end: number; x: number; width: number; top: number; bottom: number; baseline: number; ascent: number; descent: number }
/**
 * Which side of an offset a caret is on where it has two places: at a soft wrap, the end of the
 * line before (`upstream`) or the start of the line after (`downstream`); at a direction change,
 * after the character before or before the character after.
 */
export type CaretAffinity = "upstream" | "downstream";
export interface TextPosition { offset: number; affinity: CaretAffinity }
export interface TextHit extends TextPosition { /** The index of the line under the point (the nearest one). */ line: number }

const OP = { new: 0, set: 1, width: 2, summary: 3, hit: 4, caret: 5, rects: 6, move: 7, free: 8, grapheme: 9, word: 10, font: 11 } as const;
/** Values per line in a summary, after its `[width, height, rtl, lines]`. */
const LINE_VALUES = 9;

/** The native side and the buffers calls share, made by the first call. */
interface Native {
  symbols: TextLayoutSymbols;
  encoder: TextEncoder;
  args: Float64Array;
  argBytes: Uint8Array;
  /** Where answers land, grown when one does not fit. */
  out: Uint8Array;
  values: Float64Array;
}
let native: Native | undefined;
/** The app's fonts (`createApp`'s `fontFaces`) before its window registered them: the first layout does. */
let appFonts: readonly Uint8Array[] | undefined;
/** App fonts registered through layouts: a summary read before one was is stale. */
let fontEpoch = 0;

function grow(count: number): void {
  native!.out = new Uint8Array(count * 8);
  native!.values = new Float64Array(native!.out.buffer);
}
function connect(): Native {
  if (native) return native;
  const args = new Float64Array(4);
  native = { symbols: textLayoutSymbols(), encoder: new TextEncoder(), args, argBytes: new Uint8Array(args.buffer), out: new Uint8Array(0), values: new Float64Array(0) };
  grow(1024);
  if (appFonts) registerFonts(appFonts);
  appFonts = undefined;
  return native;
}
function fail(): never {
  const message = new Uint8Array(4096);
  const length = native!.symbols.tarve_last_error(message, message.length);
  throw new Error(new TextDecoder().decode(message.subarray(0, Math.max(0, length))));
}
/** Runs `op` on `handle` with `input`; how many values it answered into `values` (`new`: the new handle). */
function call(op: number, handle: number, input: Uint8Array, length = input.length): number {
  const { symbols } = connect();
  let count = symbols.tarve_text_layout(op, handle, input, length, native!.out, native!.values.length);
  if (count < 0) fail();
  if (op !== OP.new && count > native!.values.length) {
    grow(count);
    count = symbols.tarve_text_layout(op, handle, input, length, native!.out, native!.values.length);
    if (count < 0) fail();
  }
  return count;
}
function ask(op: number, handle: number, ...numbers: number[]): Float64Array {
  const { args, argBytes } = connect();
  for (let index = 0; index < numbers.length; index++) args[index] = numbers[index]!;
  call(op, handle, argBytes, numbers.length * 8);
  return native!.values;
}
function registerFonts(fonts: readonly Uint8Array[]): void {
  for (const font of fonts) {
    call(OP.font, 0, font);
    if (native!.values[0]) fontEpoch++;
  }
}

/**
 * @internal `createApp`: the app's fonts, which layouts made before its window registered them
 * use too (`undefined` once the window has them).
 */
export function setAppFonts(fonts: readonly Uint8Array[] | undefined): void {
  if (native && fonts) registerFonts(fonts);
  else appFonts = fonts;
}

/** Layouts collected without `free()` give their handle back. */
let collected: FinalizationRegistry<number> | undefined;
let handleOf: (layout: TextLayout) => number;

/** A laid-out paragraph (see `layoutText`). */
export class TextLayout {
  static {
    handleOf = layout => layout.#handle;
  }
  #handle: number;
  /** The text as given; `#text` is it laid out. */
  #source: string;
  #text = "";
  #options: TextLayoutOptions;
  #width = 0;
  #height = 0;
  #rtl = false;
  #lines: TextLine[] = [];
  /** The app fonts and the system text size the summary was read with. */
  #fonts = 0;
  #scale = 1;

  /** @internal Use `layoutText`. */
  constructor(text: string, options: TextLayoutOptions) {
    this.#source = text;
    this.#options = { ...options };
    this.#handle = call(OP.new, 0, this.#spec());
    // A new layout answers its handle; its summary says how long it is, and is asked again when it did not fit.
    if (4 + native!.values[3]! * LINE_VALUES > native!.values.length) ask(OP.summary, this.#handle);
    this.#read();
    collected ??= new FinalizationRegistry<number>(handle => native!.symbols.tarve_text_layout(OP.free, handle, native!.argBytes, 0, native!.out, 0));
    collected.register(this, this.#handle, this);
  }

  /** The spec native lays out: the text as a `<Text>` lays it out (white space, text transform), with its runs in UTF-8 bytes. */
  #spec(): Uint8Array {
    const { encoder } = connect();
    const style = (this.#options.style ?? {}) as Record<string, unknown>;
    const laid = layoutStyledText(this.#source, this.#options.runs ?? [], String(style.whiteSpace ?? "normal"), style);
    this.#text = laid.text;
    const json = encoder.encode(JSON.stringify({ style, runs: laid.runs, width: this.#options.width ?? null }));
    const body = encoder.encode(laid.text);
    const input = new Uint8Array(4 + json.length + body.length);
    new DataView(input.buffer).setUint32(0, json.length, true);
    input.set(json, 4);
    input.set(body, 4 + json.length);
    return input;
  }
  #read(): void {
    const values = native!.values;
    this.#width = values[0]!;
    this.#height = values[1]!;
    this.#rtl = values[2] !== 0;
    const count = values[3]!;
    const lines: TextLine[] = new Array(count);
    for (let index = 0, at = 4; index < count; index++, at += LINE_VALUES) {
      lines[index] = { start: values[at]!, end: values[at + 1]!, x: values[at + 2]!, width: values[at + 3]!, top: values[at + 4]!, bottom: values[at + 5]!, baseline: values[at + 6]!, ascent: values[at + 7]!, descent: values[at + 8]! };
    }
    this.#lines = lines;
    this.#fonts = fontEpoch;
    this.#scale = readEnvironment().fontScale;
  }
  /**
   * The summary, read again once the app registered fonts or the system text size changed
   * (native shapes again with them). Read in a render, a text size change renders it again.
   */
  #current(): void {
    if ((this.#fonts !== fontEpoch || this.#scale !== readEnvironment().fontScale) && this.#handle !== 0) {
      ask(OP.summary, this.#handle);
      this.#read();
    }
  }
  #live(): number {
    if (this.#handle === 0) throw new Error("This text layout was freed");
    return this.#handle;
  }

  /** The text as laid out, which offsets count in: white space collapsed (unless `whiteSpace` keeps it) and `textTransform` applied, as a `<Text>` shows it. */
  get text(): string { return this.#text; }
  /** The widest line's advance, unrounded. */
  get width(): number { this.#current(); return this.#width; }
  /** From the first line's top to the last line's bottom, rounded up as a `<Text>`'s box is. */
  get height(): number { this.#current(); return this.#height; }
  /** Its paragraph runs right to left (its `textDirection`, else its first strong character). */
  get rtl(): boolean { this.#current(); return this.#rtl; }
  get lines(): readonly TextLine[] { this.#current(); return this.#lines; }

  /** Another text, with `runs` over it (none when absent), in the same style and width. */
  setText(text: string, runs?: readonly TextLayoutRun[]): void {
    this.#source = text;
    this.#options = { ...this.#options, runs: runs ?? [] };
    call(OP.set, this.#live(), this.#spec());
    this.#read();
  }
  setStyle(style: TextLayoutStyle): void {
    this.#options = { ...this.#options, style };
    call(OP.set, this.#live(), this.#spec());
    this.#read();
  }
  /** Breaks the lines again at `width` (absent: unwrapped), shaping nothing again. */
  setWidth(width?: number): void {
    this.#options = { ...this.#options, width };
    ask(OP.width, this.#live(), width ?? NaN);
    this.#read();
  }
  /** The caret position nearest to a point, and the line it is on. */
  hitTest(x: number, y: number): TextHit {
    const values = ask(OP.hit, this.#live(), x, y);
    return { offset: values[0]!, affinity: values[1] ? "upstream" : "downstream", line: values[2]! };
  }
  /** The caret's box at `offset` (a line's height, 1px wide; inside a surrogate pair, at its character's start). */
  caretRect(offset: number, affinity: CaretAffinity = "downstream"): TextRect {
    const values = ask(OP.caret, this.#live(), offset, affinity === "upstream" ? 1 : 0);
    return { x: values[0]!, y: values[1]!, width: values[2]!, height: values[3]! };
  }
  /** The boxes a selection of `start` to `end` paints: one per line part, a right-to-left run's apart. */
  selectionRects(start: number, end: number): TextRect[] {
    const { args, argBytes } = connect();
    args[0] = start;
    args[1] = end;
    const count = call(OP.rects, this.#live(), argBytes, 16);
    const values = native!.values;
    const rects: TextRect[] = [];
    for (let at = 0; at < count; at += 4) rects.push({ x: values[at]!, y: values[at + 1]!, width: values[at + 2]!, height: values[at + 3]! });
    return rects;
  }
  /** The caret one character (or word) left or right on screen of `position`: through right-to-left runs as they show. */
  moveVisually(position: TextPosition, direction: "left" | "right", unit: "character" | "word" = "character"): TextPosition {
    const values = ask(OP.move, this.#live(), position.offset, position.affinity === "upstream" ? 1 : 0, direction === "right" ? 1 : 0, unit === "word" ? 1 : 0);
    return { offset: values[0]!, affinity: values[1] ? "upstream" : "downstream" };
  }
  /** The offset after the grapheme (what a caret steps over whole: `é` as `e` and an accent, a flag, a family emoji) at `offset`: the text's length at its end. */
  nextGrapheme(offset: number): number {
    return ask(OP.grapheme, this.#live(), offset, 1)[0]!;
  }
  /** The offset before the grapheme that ends at (or holds) `offset`: 0 at the start. */
  previousGrapheme(offset: number): number {
    return ask(OP.grapheme, this.#live(), offset, 0)[0]!;
  }
  /** The word around `offset` (or the run of spaces or punctuation there), as Unicode cuts words: what a double click selects. At the end, the word before it. */
  wordAt(offset: number): { start: number; end: number } {
    const values = ask(OP.word, this.#live(), offset);
    return { start: values[0]!, end: values[1]! };
  }
  /**
   * Lets go of the layout at once. Its memory is native, which the garbage collector does not
   * count: one never freed is let go only once collected, which may be long after.
   */
  free(): void {
    if (this.#handle === 0) return;
    collected!.unregister(this);
    call(OP.free, this.#handle, native!.argBytes, 0);
    this.#handle = 0;
  }
}

/**
 * Lays `text` out as a `<Text>` with `style`, `runs` and `width` would be: its lines, baselines,
 * hit testing, carets and selection boxes. Bun, Node.js 26.10+ and txiki.js (not Bun on Android).
 * Free a layout (`free()`) once done with it: its memory is native.
 */
export function layoutText(text: string, options: TextLayoutOptions = {}): TextLayout {
  return new TextLayout(text, options);
}

/** @internal A layout's native handle (a text client's `lines`). */
export function textLayoutHandle(layout: TextLayout): number {
  return handleOf(layout);
}

/** A line of a text client's `value` as it shows: the layout it is drawn from, placed at `x`, `y` in the client. */
export interface TextClientLine { layout: TextLayout; x: number; y: number }
/** A text client's state (`textClient`), its `lines` as the layouts they are drawn from (`null` for a line that does not show). */
export type TextClientState = Omit<NativeTextClient, "lines"> & { lines?: readonly (TextClientLine | null)[] };

/** @internal The `textClient` a node carries: its lines' layouts as their handles. */
export function nativeTextClient(client: TextClientState): NativeTextClient {
  if (!client.lines) return client as NativeTextClient;
  return { ...client, lines: client.lines.map(line => line && { layout: handleOf(line.layout), x: line.x, y: line.y }) };
}
