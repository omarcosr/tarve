// The exemptions: an instance of one of the style and class matrix's labels (EXEMPTIONS), or a node
// one covers wherever it shows or in the scenarios it names (NODE_EXEMPTIONS), may differ from TSX
// by one named difference and nothing else. rust/parity/compare.ts takes that difference out of both
// documents, node by node at the same tree position, before it compares them, so any other
// difference still fails; rust/parity/differences.ts lists them. An event scenario's steps
// (STEP_EXEMPTIONS) and a scenario TSX throws on (THROW_EXEMPTIONS) have their own.
import { tw } from "../../../packages/core/src/tailwind";
import { stableJson } from "./json";
import { hostSample, NESTED_SAMPLE } from "./matrix";

type Style = Record<string, unknown>;
type Node = { style?: Style; children?: unknown[] };

export interface Exemption {
  /** The matrix labels it covers (`style.writingMode`, `class object-none`). */
  labels: string[];
  /** The one difference allowed, as a sentence. */
  allowed: string;
  reason: string;
  /** Takes the allowed difference out of a TSX node and the Rust node at its position. */
  apply(ts: Style, rust: Style): void;
  /** Takes it out of the documents' window options (`window`), for an exemption of the window's. */
  window?(ts: Style, rust: Style): void;
}

/** One colour whatever its hex form (`#f00`, `#ff0000ff`), as lib/compare.ts takes colours. */
function same(a: unknown, b: unknown): boolean {
  const rgba = (v: unknown) => typeof v === "string" ? v.replace(/^#([0-9a-f]{3,4})$/i, (_, h: string) => "#" + [...h].map(d => d + d).join("")).replace(/^#([0-9a-f]{6})$/i, "#$1ff").toLowerCase() : JSON.stringify(v);
  return rgba(a) === rgba(b);
}

/**
 * Host keys TSX leaves unread on a node (and the classes that write them): native reads none. The
 * keys markup refuses have no instance (lib/matrix.ts MARKUP_REFUSALS).
 */
const HOST_UNREAD: [string, string[]][] = [
  ...["writingMode", "accentColor", "appearance", "trackColor"].map(key => [key, []] as [string, string[]]),
  ["objectFit", ["class object-none"]], ["overflowX", ["class overflow-x-auto"]], ["overflowY", ["class overflow-y-auto"]],
];

const hostKey = (key: string, classes: string[]): Exemption => {
  const values = [hostSample(key), ...classes.map(c => tw(c.replace(/^class /, ""))[key])];
  return {
    labels: [`style.${key}`, ...classes],
    allowed: `TSX's node keeps \`${key}: ${values.map(v => JSON.stringify(v)).join(" | ")}\`; Rust's node has no \`${key}\``,
    reason: "nothing honours it on that node: TSX leaves the key on the node unread, and native reads no host key for any node kind (native/src/protocol.rs NodeStyle::get and get_key read the schema's keys by name)",
    apply(ts, rust) {
      if (values.some(v => same(ts[key], v)) && rust[key] === undefined) delete ts[key];
    },
  };
};

const inline: Exemption = {
  labels: ["style.inline"],
  allowed: "TSX's node keeps `inline: true`; Rust's node has no `inline`, and `alignSelf: \"start\"` where TSX's has no `alignSelf`",
  reason: "`inline` is what CSS `display: inline | inline-block | inline-flex | inline-grid` writes (packages/svelte/src/css.ts, tarve-style css/apply.rs); Rust lays the box out as Chrome does, shrunk to its content at the start of a block parent's line (tarve-style host.rs `inline_level`, as packages/svelte/src/render.ts `inlineLevel`; Chrome's boxes in packages/svelte/css-parity/baseline.json: \"inline-block badge sizes to its text\", \"inline-flex shrinks to its content\", \"rtl: text-align start and end place inline boxes\"); TSX leaves the key unread",
  apply(ts, rust) {
    if (ts.inline !== true || rust.inline !== undefined) return;
    delete ts.inline;
    if (ts.alignSelf === undefined && rust.alignSelf === "start") delete rust.alignSelf;
  },
};

const variant = (name: string): Exemption => {
  const css = name.replace(/[A-Z]/g, c => "-" + c.toLowerCase());
  const classStyle = tw("bg-red-500");
  const samples: Style[] = [NESTED_SAMPLE, classStyle];
  return {
    labels: [`style.${name}`, `class ${css}:bg-red-500`],
    allowed: `Rust's node has the \`${name}\` style's own keys at its values (${samples.map(s => JSON.stringify(s)).join(" | ")}) where TSX's node has another value or none`,
    reason: "html-overflow showed Rust equals Chrome; TSX drops the child's position when it expands an HTML element (packages/core/src/reconciler.ts:937/942, 796/801/917)",
    apply(ts, rust) {
      for (const sample of samples) {
        if (!Object.entries(sample).every(([key, value]) => same(rust[key], value))) continue;
        for (const [key, value] of Object.entries(sample)) {
          if (same(ts[key], value)) continue;
          if (ts[key] === undefined) delete rust[key];
          else rust[key] = ts[key];
        }
      }
    },
  };
};

/** A variant the window's own background follows (a Window's matrix instance): its background in both forms. */
const windowVariant = (name: string): Exemption => {
  const css = name.replace(/[A-Z]/g, c => "-" + c.toLowerCase());
  const samples = [NESTED_SAMPLE.background, tw("bg-red-500").background];
  return {
    labels: [`style.${name}`, `class ${css}:bg-red-500`],
    allowed: `Rust's window options have the \`${name}\` style's background (${samples.map(s => JSON.stringify(s)).join(" | ")}) where TSX's have the Window's base background`,
    reason: "Rust applies the variant to the window's background, as Chrome does and as TSX does on its own root node; TSX's Window options take only the base background (packages/core/src/reconciler.ts:982)",
    apply() {},
    window(ts, rust) {
      if (samples.some(sample => same(rust.background, sample)) && !same(ts.background, rust.background)) rust.background = ts.background;
    },
  };
};

export const EXEMPTIONS: Exemption[] = [...HOST_UNREAD.map(([key, classes]) => hostKey(key, classes)), inline, ...["odd", "first", "last", "even"].map(variant),
  ...["landscape", "ltr", "motionSafe", "notForcedColors", "pointerFine"].map(windowVariant)];
const byLabel = new Map(EXEMPTIONS.flatMap(e => e.labels.map(label => [label, e] as const)));

/** The exemption of a matrix label, if any. */
export const exemptionOf = (label: string) => byLabel.get(label);

/** `ts` and `rust` (a node and the node at its position, with their subtrees) with `exemption`'s difference taken out. */
export function applyExemption(exemption: Exemption, ts: unknown, rust: unknown): void {
  const walk = (a: unknown, b: unknown) => {
    if (!a || !b || typeof a !== "object" || typeof b !== "object" || Array.isArray(a) !== Array.isArray(b)) return;
    if (Array.isArray(a)) { a.forEach((item, i) => walk(item, (b as unknown[])[i])); return; }
    const x = a as Node, y = b as Node;
    if (x.style || y.style) {
      // Copies: one style object may be shared by several nodes of a document.
      x.style = { ...x.style }; y.style = { ...y.style };
      exemption.apply(x.style, y.style);
    }
    walk(x.children, y.children);
  };
  walk(ts, rust);
}

/**
 * An exemption of a node (in any scenario, a fixture's, a matrix instance or an event step, or in
 * the scenarios it names): the TSX nodes it covers may differ from the Rust node at their position
 * by its one difference and nothing else.
 */
export interface NodeExemption {
  name: string;
  /** The nodes it covers, as a sentence. */
  nodes: string;
  allowed: string;
  reason: string;
  covers(node: Covered, scenario: string): boolean;
  /**
   * Takes the allowed difference out of copies of a covered TSX node and the Rust node at its
   * position, styles copied too (it replaces anything else it changes): whether it was there.
   */
  apply(ts: Covered, rust: Covered, scenario: string): boolean;
}
type Covered = Node & { id?: unknown; kind?: unknown; [key: string]: unknown };

const MENU_SHADOW = { x: 0, y: 6, blur: 18, color: "#0000002e" };
const menuShadow: NodeExemption = {
  name: "menu surface shadow",
  nodes: "AppMenuBar's menu surfaces `{id}-popup-{n}` and `{id}-submenu-{n}-{m}` (column; packages/core/src/menu-bar.ts:213, 232, 278)",
  allowed: `TSX's node has \`shadow: ${JSON.stringify(MENU_SHADOW)}\`; Rust's node has no \`shadow\``,
  reason: "`shadow` is not a style key: native's style table (native/src/protocol/style_table.rs) drops names that are not keys, so nothing draws it",
  covers: node => node.kind === "column" && typeof node.id === "string" && /-(popup-\d+|submenu-\d+-\d+)$/.test(node.id),
  apply(ts, rust) {
    const shadow = ts.style?.shadow as Style | undefined;
    if (rust.style?.shadow !== undefined || !shadow || typeof shadow !== "object" || Object.keys(shadow).length !== Object.keys(MENU_SHADOW).length) return false;
    if (!Object.entries(MENU_SHADOW).every(([key, value]) => key === "color" ? same(shadow[key], value) : shadow[key] === value)) return false;
    delete ts.style!.shadow;
    return true;
  },
};

/** Per scenario, its canvas (id), the index in Rust's `canvas.ops` of the op Rust adds, and that op. */
const GRADIENT_TEXT = new Map<string, { id: string; index: number; op: unknown }>([
  ["canvas/paint", { id: "paint", index: 12, op: { op: "textPaint", paint: { alpha: 1, coords: [0, 0, 64, 0], kind: "linear", stops: [[0, "#00ff0080"], [1, "#ffffffff"]] } } }],
  ["canvas/paint2", { id: "paint2", index: 7, op: { op: "textPaint", paint: { alpha: 1, coords: [10, 10, 1, 12, 12, 8], kind: "radial", stops: [[0, "#ff0000ff"], [1, "#0000ffff"]] } } }],
]);
const gradientText: NodeExemption = {
  name: "gradient text paint",
  nodes: "the canvas `paint` of canvas/paint and the canvas `paint2` of canvas/paint2 (rust/parity/fixtures/elements/canvas.tsx)",
  allowed: `Rust's \`canvas.ops\` has one op more, before the text drawn with a gradient: ${[...GRADIENT_TEXT].map(([scenario, { index, op }]) => `${scenario} ops[${index}] \`${JSON.stringify(op)}\``).join("; ")}`,
  reason: "Rust paints the glyphs with the gradient, as Chrome does (native's paint_text, native/src/canvas/pattern.rs:121, takes any paint); TSX draws the text in the gradient's first stop as one colour (packages/core/src/canvas.ts:1199-1200) and sends `textPaint` for a pattern only (canvas.ts:1207)",
  covers: (node, scenario) => node.kind === "canvas" && GRADIENT_TEXT.has(scenario) && node.id === GRADIENT_TEXT.get(scenario)!.id,
  apply(_ts, rust, scenario) {
    const { index, op } = GRADIENT_TEXT.get(scenario)!;
    const canvas = rust.canvas as { ops?: unknown } | undefined;
    const ops = canvas?.ops;
    if (!Array.isArray(ops) || index >= ops.length || stableJson(ops[index]) !== stableJson(op)) return false;
    rust.canvas = { ...canvas, ops: ops.filter((_, i) => i !== index) };
    return true;
  },
};
export const NODE_EXEMPTIONS: NodeExemption[] = [menuShadow, gradientText];

/**
 * An exemption of an event check scenario's steps (rust/parity/compare.ts): after each step it
 * names, a TSX row it names may be paired with the Rust nodes another TSX row was paired with before
 * (`moves`: the row and that other row, nodes matched by their path below the row), and a focus in
 * such a row may move with it; from the document `trade.from` on, the nodes at each pair of paths
 * (child indices from the root) trade everything but their ids in TSX's document before it is
 * compared. Any other difference, pairing or focus change still fails.
 */
export interface StepExemption {
  scenario: string;
  allowed: string;
  reason: string;
  moves: Record<number, [string, string][]>;
  trade: { from: number; pairs: [number[], number[]][] };
}

/** rows/ul li's rows (lib/rows.ts): `<li>` `i` under the list, and its Counter (`1`) or checkbox (`2`). */
const LI = (i: number) => `root/c/0/${i}`;
const LI_STATE = (i: number, cell: number) => [0, 0, i, 1, 0, cell];
const liKeyed: StepExemption = {
  scenario: "rows/ul li",
  allowed: "after step 8 (Reverse) TSX's first and last `<li>` hold the Rust nodes of each other's place, after step 10 (Delete first) TSX's first and second hold those of the second and third, the focused input moving with its row; from document 10 on the first two rows' Counter and checkbox trade their state (count, tick and its look) in TSX's document",
  reason: "Rust keeps a keyed `<li>` (its nodes and the state of the components in it) with its key, as the list of an app is keyed; TSX's reconciler keeps the children of an intrinsic element by their place whatever their `key`, so after the list reverses and drops its first item the counts and ticks stay at their places, with other items (a likely TypeScript defect the user is told about)",
  moves: { 8: [[LI(0), LI(2)], [LI(2), LI(0)]], 10: [[LI(0), LI(1)], [LI(1), LI(2)]] },
  trade: { from: 10, pairs: [[LI_STATE(0, 1), LI_STATE(1, 1)], [LI_STATE(0, 2), LI_STATE(1, 2)]] },
};
export const STEP_EXEMPTIONS: StepExemption[] = [liKeyed];

/** The row of `moves` holding the TSX node `ts`, as the path of the node it takes the Rust partner of. */
export function movedFrom(moves: [string, string][], ts: string): string | undefined {
  for (const [row, from] of moves) if (ts === row || ts.startsWith(row + "/")) return from + ts.slice(row.length);
  return undefined;
}

/** A TSX document of `exemption`'s scenario with its trades made (a copy), from its `trade.from` document on. */
export function tradeState(exemption: StepExemption, document: unknown): unknown {
  const copy = structuredClone(document) as { root?: Covered };
  const at = (path: number[]) => path.reduce<Covered | undefined>((node, i) => node?.children?.[i] as Covered | undefined, copy.root);
  const trade = (a: Covered, b: Covered) => {
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (key === "id" || key === "children") continue;
      const [x, y] = [a[key], b[key]];
      if (y === undefined) delete a[key]; else a[key] = y;
      if (x === undefined) delete b[key]; else b[key] = x;
    }
    const [as, bs] = [a.children ?? [], b.children ?? []];
    if (as.length === bs.length) as.forEach((child, i) => trade(child as Covered, bs[i] as Covered));
  };
  for (const [p, q] of exemption.trade.pairs) {
    const [a, b] = [at(p), at(q)];
    if (a && b) trade(a, b);
  }
  return copy;
}

/**
 * Scenarios TSX throws on and Rust renders (rust/parity/compare.ts): with no golden document there is
 * nothing to compare, so the Rust run of each is not reported as one the golden lacks. Once TSX
 * renders one, it is compared as any other.
 */
export interface ThrowExemption {
  scenarios: string[];
  /** What TSX throws. */
  throws: string;
  reason: string;
}

export const THROW_EXEMPTIONS: ThrowExemption[] = [];

/** The throw exemption of a scenario, if any. */
export const throwExemptionOf = (scenario: string) => THROW_EXEMPTIONS.find(e => e.scenarios.includes(scenario));

/**
 * `ts` and `rust` (documents of `scenario`) with each node exemption's difference taken out, node
 * by node at the same tree position: copies of the documents where one applies (the names of those
 * that did), else the documents themselves.
 */
export function applyNodeExemptions(ts: unknown, rust: unknown, scenario: string): { ts: unknown; rust: unknown; applied: string[] } {
  const applied = new Set<string>();
  // Copies: one style object may be shared by several nodes of a document.
  const copy = (node: Covered): Covered => node.style ? { ...node, style: { ...node.style } } : { ...node };
  const replace = (node: Covered, by: Covered) => {
    for (const key of Object.keys(node)) if (!(key in by)) delete node[key];
    Object.assign(node, by);
  };
  const walk = (a: unknown, b: unknown, write: boolean) => {
    if (!a || !b || typeof a !== "object" || typeof b !== "object" || Array.isArray(a) !== Array.isArray(b)) return;
    if (Array.isArray(a)) { a.forEach((item, i) => walk(item, (b as unknown[])[i], write)); return; }
    const x = a as Covered, y = b as Covered;
    for (const exemption of NODE_EXEMPTIONS) {
      if (!exemption.covers(x, scenario)) continue;
      const [tsNode, rustNode] = [copy(x), copy(y)];
      if (!exemption.apply(tsNode, rustNode, scenario)) continue;
      applied.add(exemption.name);
      if (write) { replace(x, tsNode); replace(y, rustNode); }
    }
    for (const [key, value] of Object.entries(x)) if (key !== "style" && value && typeof value === "object") walk(value, y[key], write);
  };
  walk(ts, rust, false);
  if (!applied.size) return { ts, rust, applied: [] };
  const [a, b] = [structuredClone(ts), structuredClone(rust)];
  walk(a, b, true);
  return { ts: a, rust: b, applied: [...applied] };
}
