import type { TextRun } from "./protocol";
import { Fragment, type Child, type ElementPointerEvent, type VNode } from "./jsx-runtime";
import { canonicalizeIntrinsicStyle } from "./intrinsic-style";
import { isSignal, type Signal } from "./signal";

/**
 * Inline content of a text node, flattened the way a browser lays out a
 * paragraph: phrasing elements (`<strong>`, `<a>`, nested `<span>`…) become
 * styled runs over one string, and white space follows CSS `white-space`.
 */

/** User-agent styles of phrasing elements, as in Chromium's html.css. */
const INLINE_TAGS: Record<string, Record<string, unknown>> = {
  span: {}, strong: { fontWeight: "bolder" }, b: { fontWeight: "bolder" },
  em: { fontStyle: "italic" }, i: { fontStyle: "italic" }, cite: { fontStyle: "italic" }, var: { fontStyle: "italic" }, dfn: { fontStyle: "italic" },
  u: { textDecoration: "underline" }, ins: { textDecoration: "underline" },
  s: { textDecoration: "line-through" }, del: { textDecoration: "line-through" },
  code: { fontFamily: "monospace" }, kbd: { fontFamily: "monospace" }, samp: { fontFamily: "monospace" },
  mark: { background: "#ffff00", foreground: "#000000" },
  small: { fontSize: "smaller" },
  sub: { verticalAlign: "sub", fontSize: "smaller" },
  sup: { verticalAlign: "super", fontSize: "smaller" },
  a: { textDecoration: "underline" },
  abbr: {},
  label: {},
};
export const INLINE_TAG_NAMES = new Set([...Object.keys(INLINE_TAGS), "br"]);
/** Form controls are phrasing content too: each is a child of the text, an inline-block in its lines. */
const INLINE_CONTROLS = new Set(["input", "button", "select", "textarea", "meter", "progress"]);
/** Where a child of the text lies in its lines (native text layout puts an inline box there). */
const INLINE_OBJECT = "\uFFFC";

const RUN_KEYS = ["fontWeight", "fontStyle", "fontSize", "fontFamily", "foreground", "background", "textDecoration", "letterSpacing", "wordSpacing", "fontVariantNumeric", "fontFeatureSettings", "textTransform", "baselineShift", "textDecorationStyle", "textDecorationColor", "textDecorationThickness", "textUnderlineOffset", "padding", "radius", "visibility"] as const;
type RunStyle = Record<string, unknown>;
/** A run of text; `signal`'s value in place of `text` when it is bound to one; `object` when it holds children's places. */
type Piece = { text: string; style: RunStyle; id?: string; transform?: string; signal?: Signal<unknown>; object?: true } | { br: true };

/** Inline content holding signals: its pieces, laid out again with their values when one changes (`layoutInline`). */
export interface BoundInline {
  readonly pieces: readonly Piece[];
  readonly whiteSpace: string;
  readonly base: RunStyle;
  readonly signals: readonly Signal<unknown>[];
}

export interface InlineContext {
  /** Computed style of the text node itself: inheritance starts here. */
  base: RunStyle;
  linkColor: string;
  /** Resolves theme tokens in a run style. */
  resolve(style: RunStyle): RunStyle;
  /** Registers a click target for a run and returns its id. */
  register(id: string | undefined, onClick: (event?: ElementPointerEvent) => void): string;
  openExternal(href: string): void;
  /**
   * A `<label>` among the runs, in a text node that labels its control (`InlineLabel`): the
   * control `htmlFor` names or else the first one inside it. Its activation and its children (the
   * control given an id); undefined when it labels nothing.
   */
  label?(htmlFor: string | undefined, id: string | undefined, children: Child): { activate: (event?: ElementPointerEvent) => void; children: Child } | undefined;
  /** Compiles a form control among the runs as children of the text; returns how many nodes it made. */
  object(node: VNode): number;
}
/** A `<label htmlFor>` laid out as a run of a text node: what labels its control. */
export interface InlineLabel {
  htmlFor: string;
  id: string;
  children: Child;
}

function pick(style: Record<string, unknown> | undefined): RunStyle {
  const out: RunStyle = {};
  if (!style) return out;
  for (const key of RUN_KEYS) if (style[key] !== undefined) out[key] = style[key];
  return out;
}

/** CSS relative font-weight and font-size keywords against the parent value. */
function computeStyle(parent: RunStyle, own: RunStyle): RunStyle {
  const next = { ...parent, ...own };
  if (own.fontWeight === "bolder") {
    const weight = Number(parent.fontWeight ?? 400);
    next.fontWeight = weight < 350 ? 400 : weight < 550 ? 700 : 900;
  } else if (own.fontWeight === "lighter") {
    const weight = Number(parent.fontWeight ?? 400);
    next.fontWeight = weight < 550 ? 100 : weight < 750 ? 400 : 700;
  }
  // Chromium: super raises by the parent font size / 3 + 1px, sub lowers by / 5 + 1px;
  // nested shifts add up.
  if (own.verticalAlign === "super" || own.verticalAlign === "sub") {
    const size = Number(parent.fontSize ?? 14);
    const shift = own.verticalAlign === "super" ? size / 3 + 1 : -(size / 5 + 1);
    next.baselineShift = Math.round((Number(parent.baselineShift ?? 0) + shift) * 100) / 100;
  }
  delete next.verticalAlign;
  if (own.fontSize === "smaller") next.fontSize = Number(parent.fontSize ?? 14) / 1.2;
  else if (own.fontSize === "larger") next.fontSize = Number(parent.fontSize ?? 14) * 1.2;
  if (own.textDecoration !== undefined && parent.textDecoration && parent.textDecoration !== "none" && own.textDecoration !== "none") {
    const lines = new Set(`${parent.textDecoration} ${own.textDecoration}`.split(/\s+/));
    next.textDecoration = [...lines].join(" ");
  }
  return next;
}

function transformText(text: string, transform: unknown, wordStart: boolean): string {
  if (transform === "uppercase") return text.toUpperCase();
  if (transform === "lowercase") return text.toLowerCase();
  if (transform === "capitalize") {
    let start = wordStart;
    let out = "";
    for (const char of text) {
      out += start && /\p{L}/u.test(char) ? char.toUpperCase() : char;
      start = /\s/.test(char);
    }
    return out;
  }
  return text;
}

function utf8Length(text: string): number {
  let length = 0;
  for (let index = 0; index < text.length; index++) {
    const code = text.charCodeAt(index);
    if (code < 0x80) length += 1;
    else if (code < 0x800) length += 2;
    else if (code >= 0xd800 && code <= 0xdbff && (text.charCodeAt(index + 1) & 0xfc00) === 0xdc00) { length += 4; index++; }
    // A lone surrogate is encoded as U+FFFD, 3 bytes.
    else length += 3;
  }
  return length;
}

function collect(child: Child, style: RunStyle, id: string | undefined, ctx: InlineContext, out: Piece[]): void {
  if (child == null || typeof child === "boolean") return;
  if (Array.isArray(child)) {
    for (const item of child) collect(item, style, id, ctx, out);
    return;
  }
  if (typeof child === "string" || typeof child === "number") {
    out.push({ text: String(child), style, id });
    return;
  }
  if (isSignal(child)) {
    out.push({ text: "", style, id, signal: child });
    return;
  }
  const node = child as VNode;
  if (node.type === Fragment || node.type === "fragment") {
    collect(node.props.children, style, id, ctx, out);
    return;
  }
  if (typeof node.type === "function") {
    collect(node.type(node.props), style, id, ctx, out);
    return;
  }
  const props = node.props as Record<string, any>;
  if (node.type === "br") {
    out.push({ br: true });
    return;
  }
  if (node.type === "text") {
    // A nested Text component: its explicit style applies to the run.
    collect(props.children, computeStyle(style, pick(ctx.resolve(props.style ?? {}))), id, ctx, out);
    return;
  }
  if (typeof node.type === "string" && INLINE_CONTROLS.has(node.type)) {
    const count = ctx.object(node);
    if (count) out.push({ text: INLINE_OBJECT.repeat(count), style, id, object: true });
    return;
  }
  if (typeof node.type !== "string" || !(node.type in INLINE_TAGS) || (node.type === "code" && props.code !== undefined)) {
    throw new Error(`<${String(node.type)}> cannot be inside text; only phrasing elements (span, strong, em, a, code, br, input, button…) can.`);
  }
  const own: RunStyle = { ...INLINE_TAGS[node.type] };
  // Chromium: abbr[title] { text-decoration: underline dotted }.
  if (node.type === "abbr" && props.title) { own.textDecoration = "underline"; own.textDecorationStyle = "dotted"; }
  if (node.type === "a") own.foreground = ctx.linkColor;
  // Resolved before picking so a `dark:` override (folded by `resolve`) reaches the run.
  Object.assign(own, pick(ctx.resolve(canonicalizeIntrinsicStyle(props.style) as Record<string, unknown>)));
  if (props.size !== undefined) own.fontSize = props.size;
  if (props.weight !== undefined) own.fontWeight = props.weight;
  if (props.color !== undefined) own.foreground = props.color;
  let runId = id;
  const href = node.type === "a" && typeof props.href === "string" ? props.href : undefined;
  // A label's run activates its control; its id names the node the control is labelled by, not the run.
  const labelled = node.type === "label" ? ctx.label?.(props.htmlFor ? String(props.htmlFor) : undefined, props.id, props.children) : undefined;
  const activate = labelled?.activate;
  if (props.onClick || href || activate) {
    const onClick = props.onClick as ((event?: ElementPointerEvent) => void) | undefined;
    runId = ctx.register(activate ? undefined : props.id, event => {
      if (props.disabled) return;
      onClick?.(event);
      if (href) ctx.openExternal(href);
      activate?.(event);
    });
  }
  collect(labelled ? labelled.children : props.children, computeStyle(style, ctx.resolve(own)), runId, ctx, out);
}

const WHITE_SPACE_RUN = /[\t\n\f]| {2}/;

/** The text of children that hold no elements (strings and numbers only); undefined otherwise. */
function plainText(children: Child): string | undefined {
  if (children == null || typeof children === "boolean") return "";
  // Line breaks normalize per piece, as the per-character walk does.
  if (typeof children === "string") return children.indexOf("\r") === -1 ? children : children.replace(/\r\n?/g, "\n");
  if (typeof children === "number") return String(children);
  if (!Array.isArray(children)) return undefined;
  let text = "";
  for (const child of children) {
    const piece = plainText(child);
    if (piece === undefined) return undefined;
    text += piece;
  }
  return text;
}

/** Inline content compiled: text and runs; `objects` when controls among it lie in the text. */
export interface CompiledInline {
  text: string;
  runs: TextRun[];
  bound?: BoundInline;
  objects?: true;
}

/**
 * Flattens inline children into text plus runs, applying CSS white-space.
 * `base` is the text node's computed style; `context` is built only when the
 * children hold phrasing elements. With signals among them, `bound` lays the
 * text out again once their values change.
 */
export function compileInline(children: Child, whiteSpace: string, base: RunStyle, context: () => InlineContext): CompiledInline {
  const plain = plainText(children);
  if (plain !== undefined) return { text: layoutPlain(plain, whiteSpace, base.textTransform), runs: [] };
  return compileInlineRuns(children, whiteSpace, context());
}

/**
 * Text without phrasing elements (`Record {index}: …`, a bound text's pieces now) as
 * `compileInline` lays it out: CSS white space and `textTransform`. It has one style, so no runs.
 */
export function layoutPlain(text: string, whiteSpace: string, transform: unknown): string {
  const plain = text.indexOf("\r") === -1 ? text : text.replace(/\r\n?/g, "\n");
  if (transform !== "uppercase" && transform !== "lowercase" && transform !== "capitalize") {
    // White space is the only work: two regexes instead of the per-character walk.
    if (whiteSpace === "normal" || whiteSpace === "nowrap") {
      // Most labels have no runs of white space: skip the replace (and its new string).
      const collapsed = WHITE_SPACE_RUN.test(plain) ? plain.replace(/[ \t\n\f]+/g, " ") : plain;
      return collapsed.slice(collapsed.startsWith(" ") ? 1 : 0, collapsed.endsWith(" ") && collapsed.length > 1 ? -1 : collapsed.length);
    }
    if (whiteSpace !== "pre-line") return plain;
  }
  const style: RunStyle = { textTransform: transform };
  return layoutPieces([{ text: plain, style }], whiteSpace, style).text;
}

/**
 * Text with styled runs over it (UTF-16 offsets; later runs over earlier ones) laid out as a
 * `<Text>` with `style` lays out its children (`layoutText`): CSS white space and the
 * `textTransform` of the style and of each run. The text, and its runs in UTF-8 bytes.
 */
export function layoutStyledText(text: string, runs: readonly { start: number; end: number; style: Record<string, unknown> }[], whiteSpace: string, style: Record<string, unknown>): { text: string; runs: TextRun[] } {
  if (runs.length === 0) return { text: layoutPlain(text, whiteSpace, style.textTransform), runs: [] };
  const base = pick(style);
  // A cut never splits a surrogate pair: each piece's bytes are its characters'.
  const cut = (at: number) => {
    const offset = Math.max(0, Math.min(text.length, at));
    return offset > 0 && (text.charCodeAt(offset) & 0xfc00) === 0xdc00 && (text.charCodeAt(offset - 1) & 0xfc00) === 0xd800 ? offset - 1 : offset;
  };
  const cuts = new Set([0, text.length]);
  for (const run of runs) { cuts.add(cut(run.start)); cuts.add(cut(run.end)); }
  const points = [...cuts].sort((a, b) => a - b);
  const pieces: Piece[] = [];
  for (let index = 0; index + 1 < points.length; index++) {
    const start = points[index]!, end = points[index + 1]!;
    let pieceStyle: RunStyle = base;
    for (const run of runs) if (cut(run.start) <= start && cut(run.end) >= end) pieceStyle = { ...pieceStyle, ...run.style };
    pieces.push({ text: text.slice(start, end), style: pieceStyle });
  }
  return layoutPieces(pieces, whiteSpace, base);
}

function compileInlineRuns(children: Child, whiteSpace: string, ctx: InlineContext): CompiledInline {
  // The node's run keys as compiled: a style signal later writes the node's style, and a run laid
  // out again must still inherit that value, not hold the old one as its own.
  const base = pick(ctx.base);
  const pieces: Piece[] = [];
  collect(children, base, undefined, ctx, pieces);
  const inline: CompiledInline = layoutPieces(pieces, whiteSpace, base);
  const signals: Signal<unknown>[] = [];
  for (const piece of pieces) {
    if (!("text" in piece)) continue;
    if (piece.signal) signals.push(piece.signal);
    if (piece.object) inline.objects = true;
  }
  if (signals.length) inline.bound = { pieces, whiteSpace, base, signals };
  return inline;
}

/** The text and runs of bound inline content with its signals' values now. */
export function layoutInline(bound: BoundInline): { text: string; runs: TextRun[] } {
  return layoutPieces(bound.pieces, bound.whiteSpace, bound.base);
}

function layoutPieces(pieces: readonly Piece[], whiteSpace: string, base: RunStyle): { text: string; runs: TextRun[] } {
  const collapseSpaces = whiteSpace === "normal" || whiteSpace === "nowrap" || whiteSpace === "pre-line";
  const keepNewlines = whiteSpace !== "normal" && whiteSpace !== "nowrap";
  let text = "";
  let bytes = 0;
  const runs: TextRun[] = [];
  let pendingSpace = false;
  let lineStart = true;
  let wordStart = true;
  const append = (value: string) => {
    text += value;
    bytes += utf8Length(value);
  };
  // A collapsed space belongs to the element it came from (its font sizes the
  // gap); a space left at the end of a line is removed, as CSS does.
  const trimLineEnd = () => {
    if (!text.endsWith(" ") || !pendingSpace) return;
    text = text.slice(0, -1);
    bytes -= 1;
    for (const run of runs) if (run.end > bytes) run.end = bytes;
    while (runs.length && runs.at(-1)!.end <= runs.at(-1)!.start) runs.pop();
  };
  for (const piece of pieces) {
    if ("br" in piece) {
      trimLineEnd();
      append("\n");
      pendingSpace = false;
      lineStart = true;
      wordStart = true;
      continue;
    }
    const start = bytes;
    const source = (piece.signal ? String(piece.signal.value ?? "") : piece.text).replace(/\r\n?/g, "\n");
    if (!collapseSpaces) {
      append(transformText(source, piece.style.textTransform, wordStart));
      if (source) wordStart = /\s$/.test(source);
    } else {
      for (const char of source) {
        if (char === "\n" && keepNewlines) {
          trimLineEnd();
          append("\n");
          pendingSpace = false;
          lineStart = true;
          wordStart = true;
        } else if (char === " " || char === "\t" || char === "\n" || char === "\f") {
          if (!lineStart && !pendingSpace) {
            append(" ");
            pendingSpace = true;
            wordStart = true;
          }
        } else {
          pendingSpace = false;
          append(transformText(char, piece.style.textTransform, wordStart));
          wordStart = false;
          lineStart = false;
        }
      }
    }
    const style: RunStyle = {};
    for (const key of RUN_KEYS) {
      if (key === "textTransform") continue;
      if (piece.style[key] !== undefined && piece.style[key] !== base[key]) style[key] = piece.style[key];
    }
    if (bytes > start && (Object.keys(style).length > 0 || piece.id)) {
      const last = runs.at(-1);
      if (last && last.end === start && last.id === piece.id && JSON.stringify(last.style) === JSON.stringify(style)) last.end = bytes;
      else runs.push({ start, end: bytes, style, ...(piece.id ? { id: piece.id } : {}) });
    }
  }
  trimLineEnd();
  return { text, runs };
}
