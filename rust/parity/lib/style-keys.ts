// Which props of an element or component write a style key, as TSX renders them: the prop's value
// lands as is on one key of one node's style (`gap={4}` → `style.gap: 4`, Text's `color` →
// `style.foreground`) for at least two of its values. The reactive check pairs each such prop
// with a reactive `style` (rust/parity/generate.ts).
import { jsx } from "../../../packages/core/src/jsx-runtime";
import { Text, Window } from "../../../packages/core/src/index";
import { Headless } from "./headless";

interface VNodeLike { type: unknown; props: Record<string, unknown>; key?: unknown }
const isVNode = (value: unknown): value is VNodeLike => !!value && typeof value === "object" && "type" in value && "props" in value;
const nameOf = (type: unknown) => typeof type === "string" ? type : typeof type === "function" ? type.name : undefined;

/**
 * `root` with `props` given to the first node of `surface` (in the order the base's markup writes
 * them: a node, its props, its children), copied along the way; `undefined` when none is found.
 */
export function withProps(root: unknown, surface: string, props: Record<string, unknown>): unknown {
  let found = false;
  const visit = (value: unknown): unknown => {
    if (found) return value;
    if (Array.isArray(value)) {
      const items = value.map(visit);
      return found ? items : value;
    }
    if (!isVNode(value)) return value;
    if (nameOf(value.type) === surface) {
      found = true;
      return { ...value, props: { ...value.props, ...props } };
    }
    const next: Record<string, unknown> = {};
    for (const [name, prop] of Object.entries(value.props)) next[name] = visit(prop);
    return found ? { ...value, props: next } : value;
  };
  const out = visit(root);
  return found ? out : undefined;
}

/** Each node's style by its child-index path. */
function styles(node: any, path: string, out: Map<string, Record<string, unknown>>): Map<string, Record<string, unknown>> {
  if (node?.style && typeof node.style === "object") out.set(path, node.style);
  (node?.children ?? []).forEach((child: unknown, index: number) => styles(child, `${path}/${index}`, out));
  return out;
}

function render(tree: unknown): Map<string, Record<string, unknown>> {
  const root = isVNode(tree) && nameOf(tree.type) === "Window" ? tree
    : jsx(Window as never, { title: "style keys", width: 800, height: 600, children: [jsx(Text as never, { id: "sweep-target", children: "sweep target" }), tree] });
  return styles((new Headless(() => root).document as any).root, "", new Map());
}

/**
 * The style key `prop` writes on the first node of `surface` in `base` (a rendered fixture base),
 * and which of `values` (scalars, as TSX writes them) land on it as they are; `undefined` when
 * fewer than two of them do.
 */
export function styleKeyOf(base: unknown, surface: string, prop: string, values: unknown[]): { key: string; passing: number[] } | undefined {
  const passing = new Map<string, number[]>();
  for (let index = 0; index < values.length; index++) {
    const tree = withProps(base, surface, { [prop]: values[index] });
    if (tree === undefined) return undefined;
    let found: Map<string, Record<string, unknown>>;
    try { found = render(tree); } catch { continue; }
    for (const [path, style] of found) {
      for (const [key, value] of Object.entries(style)) {
        if (!Object.is(value, values[index])) continue;
        const at = `${path} ${key}`;
        passing.set(at, [...passing.get(at) ?? [], index]);
      }
    }
  }
  let best: [string, number[]] | undefined;
  for (const entry of passing) if (entry[1].length >= 2 && (!best || entry[1].length > best[1].length)) best = entry;
  return best && { key: best[0].slice(best[0].lastIndexOf(" ") + 1), passing: best[1] };
}
