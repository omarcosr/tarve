// Compares a document the TypeScript runtime compiled with one the Rust runtime built for the same
// markup, by tree position. What may legitimately differ is normalised first:
//  - node ids: the TypeScript ones made from tree paths ("root", anything with "/") may be any
//    string in Rust, as long as one TypeScript id is always the same Rust id and back; every string
//    elsewhere equal to such an id (aria controls/labelledBy/describedBy…, labelledBy, a run's id)
//    must name the Rust node at the same position. Ids the markup gives are compared as they are.
//  - numbers: equal within a relative 1e-6 (f32 against f64, 2 against 2.0, -0 against 0).
//  - defaults written out: a null, "", {} or [] value is no key (native decodes a missing string
//    as ""), and so is a key of a node, its `control`, `aria` or aria `nodes` holding what native
//    assumes when it is missing (lib/defaults.ts, read from native's decoder).
//  - another name native reads a node value by is the one it writes (`autoCapitalize: "off"` is
//    `"none"`; lib/defaults.ts `nativeAliases`).
//  - hex colours in a style (its colour keys, and the colours in its gradients, shadows and
//    borders) by their RGBA value: `#f00`, `#F00F`, `#ff0000` and `#ff0000ff` are one colour;
//    another alpha is another colour, and the rest of the string must be the same.
//  - a node's `scene3d` as native reads it: rust/parity/compare.ts takes what native reads each TSX
//    one as when its node arrives (tests/parity.rs `scene3d_read`), as Rust builds it in native's
//    types: `uniforms: { t: 1 }` is `[1]`, `workgroups: 2` is `[2, 1, 1]`, a texture binding
//    without `access` is `"sampled"`, a `dataType` without `data` or of `"f32"` is none.
import { nativeAliases, nativeNodeDefaults, nativeValueDefaults } from "./defaults";

export interface Difference {
  /** Where, e.g. `root/children[1](button#save).style.padding.left`. */
  path: string;
  why: string;
  ts?: unknown;
  rust?: unknown;
}

export const isPathId = (id: string) => id === "root" || id.includes("/");

const isNode = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === "object" && !Array.isArray(value) && typeof (value as { id?: unknown }).id === "string" && typeof (value as { kind?: unknown }).kind === "string";

function deepEqual(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== typeof b || a === null || b === null || typeof a !== "object") return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a)) return a.length === (b as unknown[]).length && a.every((item, i) => deepEqual(item, (b as unknown[])[i]));
  const ka = Object.keys(a as object), kb = Object.keys(b as object);
  return ka.length === kb.length && ka.every(key => deepEqual((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key]));
}

/** A copy without what means the same as no key (see the header); `key` holds `value`. */
export function normalize(value: unknown, key?: string): unknown {
  if (Array.isArray(value)) return value.map(item => normalize(item, key === "nodes" ? key : undefined));
  if (typeof value === "number") return Object.is(value, -0) ? 0 : value;
  if (!value || typeof value !== "object") return value;
  const node = isNode(value);
  const defaults = node ? nativeNodeDefaults() : key === undefined ? undefined : nativeValueDefaults(key);
  const out: Record<string, unknown> = {};
  for (const [key, raw] of Object.entries(value)) {
    let item = normalize(raw, key);
    if (node && typeof item === "string") item = nativeAliases().get(key)?.get(item) ?? item;
    if (item === null || item === undefined || item === "") continue;
    if (Array.isArray(item) && item.length === 0) continue;
    if (typeof item === "object" && !Array.isArray(item) && Object.keys(item).length === 0) continue;
    if (defaults?.has(key) && deepEqual(defaults.get(key), item)) continue;
    out[key] = item;
  }
  return out;
}

function numbersEqual(a: number, b: number): boolean {
  if (a === b) return true;
  return Math.abs(a - b) <= 1e-6 * Math.max(1, Math.abs(a), Math.abs(b));
}

/** `text` with each hex colour (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, any case) written as `#rrggbbaa`. */
function rgbaColours(text: string): string {
  return text.replace(/#([0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})(?![0-9a-z_])/gi, (_, hex: string) => {
    const full = hex.length <= 4 ? [...hex].map(digit => digit + digit).join("") : hex;
    return `#${full.length === 6 ? full + "ff" : full}`.toLowerCase();
  });
}

const label = (value: unknown) => isNode(value) ? `(${value.kind}#${value.id})` : "";

class Comparison {
  /** TypeScript path id -> Rust id, and back. */
  readonly ids = new Map<string, string>();
  readonly back = new Map<string, string>();
  /** Path ids of TypeScript nodes, paired or not. */
  readonly tsIds = new Set<string>();
  conflict: Difference | undefined;
  /** Every conflict, when `pair` goes on past the first (`compareInstances`): the pairs made before each stand. */
  readonly conflicts: Difference[] = [];
  /** A relation to a node with no Rust counterpart: reported only when nothing else differs, since the missing node is. */
  unresolved: Difference | undefined;

  constructor(readonly pastConflicts = false) {}

  /** First pass: pairs every `id` at the same place in both trees. */
  pair(ts: unknown, rust: unknown, path: string): void {
    if (this.conflict && !this.pastConflicts) return;
    if (Array.isArray(ts)) {
      for (let i = 0; i < ts.length; i++) this.pair(ts[i], Array.isArray(rust) ? rust[i] : undefined, `${path}[${i}]${label(ts[i])}`);
      return;
    }
    if (!ts || typeof ts !== "object") return;
    const a = ts as Record<string, unknown>;
    if (typeof a.id === "string" && isPathId(a.id)) this.tsIds.add(a.id);
    if (!rust || typeof rust !== "object" || Array.isArray(rust)) {
      for (const key of Object.keys(a)) this.pair(a[key], undefined, `${path}.${key}`);
      return;
    }
    const b = rust as Record<string, unknown>;
    if (typeof a.id === "string" && typeof b.id === "string" && isPathId(a.id)) {
      const mapped = this.ids.get(a.id), owner = this.back.get(b.id);
      let conflict: Difference | undefined;
      if (mapped !== undefined && mapped !== b.id) conflict = { path: `${path}.id`, why: `TypeScript id ${a.id} is Rust ${mapped} elsewhere but ${b.id} here`, ts: a.id, rust: b.id };
      else if (owner !== undefined && owner !== a.id) conflict = { path: `${path}.id`, why: `Rust id ${b.id} stands for TypeScript ${owner} elsewhere but ${a.id} here`, ts: a.id, rust: b.id };
      if (conflict) { this.conflict ??= conflict; this.conflicts.push(conflict); }
      if (!conflict || !this.pastConflicts) {
        this.ids.set(a.id, b.id);
        this.back.set(b.id, a.id);
      }
    }
    for (const key of Object.keys(a)) this.pair(a[key], b[key], `${path}.${key}`);
  }

  /** Second pass: the first difference, depth first (`style`: inside a node's style). */
  diff(ts: unknown, rust: unknown, path: string, key: string, style = false): Difference | undefined {
    if (typeof ts === "number" && typeof rust === "number") return numbersEqual(ts, rust) ? undefined : { path, why: "numbers differ", ts, rust };
    if (typeof ts === "string" && typeof rust === "string") {
      if (key === "id" && !isPathId(ts)) return ts === rust ? undefined : { path, why: "the markup's id differs", ts, rust };
      const mapped = this.ids.get(ts);
      if (mapped !== undefined) return mapped === rust ? undefined : { path, why: key === "id" ? "the id stands for another node" : `names another node (TypeScript ${ts} is Rust ${mapped})`, ts, rust };
      if (this.tsIds.has(ts) && key !== "id") {
        this.unresolved ??= { path, why: `names TypeScript node ${ts}, which has no Rust node at its place`, ts, rust };
        return undefined;
      }
      return ts === rust || (style && rgbaColours(ts) === rgbaColours(rust)) ? undefined : { path, why: "strings differ", ts, rust };
    }
    if (Array.isArray(ts) && Array.isArray(rust)) {
      for (let i = 0; i < Math.min(ts.length, rust.length); i++) {
        const found = this.diff(ts[i], rust[i], `${path}[${i}]${label(ts[i])}`, key, style);
        if (found) return found;
      }
      if (ts.length !== rust.length) {
        const extra = ts.length > rust.length ? ts[rust.length] : rust[ts.length];
        return { path: `${path}[${Math.min(ts.length, rust.length)}]`, why: `${ts.length} items in TypeScript, ${rust.length} in Rust (first unmatched: ${preview(extra)})`, ts: ts.length, rust: rust.length };
      }
      return undefined;
    }
    if (ts && rust && typeof ts === "object" && typeof rust === "object" && !Array.isArray(ts) && !Array.isArray(rust)) {
      const a = ts as Record<string, unknown>, b = rust as Record<string, unknown>;
      // id and kind first: a node's identity before its fields.
      const keys = [...new Set(["id", "kind", ...Object.keys(a), ...Object.keys(b)])].filter(k => k in a || k in b);
      for (const k of keys) {
        if (k === "children") continue;
        if (!(k in b)) return { path: `${path}.${k}`, why: "only in TypeScript", ts: a[k] };
        if (!(k in a)) return { path: `${path}.${k}`, why: "only in Rust", rust: b[k] };
        const found = this.diff(a[k], b[k], `${path}.${k}`, k, style || (isNode(a) && k === "style"));
        if (found) return found;
      }
      if ("children" in a || "children" in b) return this.diff(a.children ?? [], b.children ?? [], `${path}/children`, "children");
      return undefined;
    }
    return deepEqual(ts, rust) ? undefined : { path, why: `${kind(ts)} in TypeScript, ${kind(rust)} in Rust`, ts, rust };
  }
}

const kind = (value: unknown) => value === null ? "null" : Array.isArray(value) ? "an array" : typeof value === "object" ? "an object" : `a ${typeof value}`;
export function preview(value: unknown, length = 160): string {
  const text = JSON.stringify(value) ?? String(value);
  return text.length > length ? text.slice(0, length) + "…" : text;
}

/** The first difference between two documents, or undefined when they mean the same. */
export function compareDocuments(ts: unknown, rust: unknown): Difference | undefined {
  const a = normalize(ts), b = normalize(rust);
  const comparison = new Comparison();
  comparison.pair(a, b, "");
  return comparison.conflict ?? comparison.diff(a, b, "", "") ?? comparison.unresolved;
}

/** Each TypeScript path id of a document and the Rust id at its place, as `compareDocuments` pairs them. */
export function pairedIds(ts: unknown, rust: unknown): Map<string, string> {
  const comparison = new Comparison(true);
  comparison.pair(normalize(ts), normalize(rust), "");
  return comparison.ids;
}

/**
 * A sweep's document (a window whose children are the sweep target, then one node per instance)
 * compared instance by instance: the first difference of each instance's node, and of the window
 * around them (`index` -1). Ids are paired over the whole document first, as `compareDocuments`
 * pairs them, going on past a conflict (an id paired twice keeps its first pair) so that one
 * instance's does not show in the next; each conflict, and a relation to a node with no Rust
 * counterpart, is reported at the instance its path is in. Undefined when the TypeScript window
 * does not hold one node per instance (an instance that renders nothing, a closed dialog):
 * `compareDocuments` then.
 */
export function compareInstances(ts: unknown, rust: unknown, instances: number): { index: number; difference: Difference }[] | undefined {
  const a = normalize(ts) as { root?: { children?: unknown[] } }, b = normalize(rust) as { root?: { children?: unknown[] } };
  const tsChildren = a?.root?.children, rustChildren = b?.root?.children;
  if (!Array.isArray(tsChildren) || tsChildren.length !== instances + 1) return undefined;
  const comparison = new Comparison(true);
  comparison.pair(a, b, "");
  const out: { index: number; difference: Difference }[] = [];
  const at = (difference: Difference) => {
    const child = /^\.root(?:\/|\.)children\[(\d+)\]/.exec(difference.path);
    return child ? Number(child[1]) - 1 : -1;
  };
  for (const conflict of comparison.conflicts) if (!out.some(o => o.index === at(conflict))) out.push({ index: at(conflict), difference: conflict });
  if (!Array.isArray(rustChildren) || rustChildren.length !== tsChildren.length) {
    const whole = comparison.diff(a, b, "", "");
    if (whole && !out.some(o => o.difference === whole)) out.push({ index: at(whole), difference: whole });
    return out;
  }
  const window = comparison.diff({ ...a, root: { ...a.root, children: [] } }, { ...b, root: { ...b.root, children: [] } }, "", "");
  if (window) out.push({ index: -1, difference: window });
  for (let i = 0; i < tsChildren.length; i++) {
    const path = `.root/children[${i}]${label(tsChildren[i])}`;
    const found = comparison.diff(tsChildren[i], rustChildren[i], path, "children");
    if (found && !out.some(o => o.index === i - 1)) out.push({ index: i - 1, difference: found });
  }
  if (!out.length && comparison.unresolved) out.push({ index: at(comparison.unresolved), difference: comparison.unresolved });
  return out;
}

export function formatDifference(where: string, difference: Difference): string {
  const lines = [`${where}: ${difference.path || "(document)"}: ${difference.why}`];
  if ("ts" in difference) lines.push(`    ts:   ${preview(difference.ts)}`);
  if ("rust" in difference) lines.push(`    rust: ${preview(difference.rust)}`);
  return lines.join("\n");
}
