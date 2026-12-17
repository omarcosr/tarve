/** Memoized subtrees (`memo`, templates and automatic list-item memos): what each keeps between renders. */
import { _isNativeVNode, type Component, type VNode } from "../jsx-runtime";
import type { NativeNode } from "../protocol";
import type { ThemeDefinition } from "../theme";
import type { MemoInfo } from "../memo";
import type { MediaRequest } from "../media-element";
import type { FormContext, LabelActivation } from "../html-elements";
import type { Sectioning } from "./intrinsics";
import type { Handlers } from "./handlers";
import type { NodeBinding } from "./bindings";
import type { ComponentOwner } from "../lifecycle";
import type { Owner } from "../signal";

/** One memoized subtree: what produced it and everything compiling it registered. */
export interface MemoEntry {
  render: MemoInfo<object>["render"];
  props: object;
  group: string | undefined;
  theme: ThemeDefinition;
  font: Record<string, unknown>;
  form: FormContext | undefined;
  /** What it compiled inside (`IntrinsicContext.sectioned`). */
  sectioned: Sectioning | undefined;
  result: NativeNode[];
  /** The ids it claimed, when they are not just its nodes' ids in order. */
  ids: string[] | undefined;
  /** Its nodes; each is registered under its own id. */
  nodes: NativeNode[];
  /** `nodes`' ids, in order: a reuse registers them without reading each node. */
  nodeIds: string[];
  /** How many title bars it holds, when any. (Input and text area nodes are labelable: never in an entry.) */
  titleBars?: number;
  /** Its `autoFocus` controls' ids, in compile order, when any. */
  autoFocus?: string[];
  handlers: [string, Handlers][];
  media: [string, MediaRequest][];
  bindings: [string, NodeBinding[]][];
  /** Its labelable controls (`IntrinsicContext.control`): their native nodes and activations. */
  controls: [string, [string, LabelActivation]][];
  /** Memo entries inside this one, kept alive when it is reused. */
  nested: MemoEntry[];
  /** The compile that last kept it (`nextMemoEpoch`); entries not kept are retired (`retireMemos`). */
  seen: number;
  /** The compile that made it: shared objects changed in place since then make it stale (memo.ts `CompareContext`). */
  compiled: number;
  /** The breakpoint, orientation and environment the subtree was styled for, when it read them (currentBreakpoint). */
  breakpoint?: string;
  /** "index/count" of the list position a template's element was styled for (first/last/odd/even). */
  position?: string;
  /** Plain texts in the subtree (automatic memos only): what an item whose texts alone changed patches. */
  texts?: TextSlots;
  /** The component instances in the subtree, in tree order, when any: a reuse renders them again. */
  owners?: ComponentOwner[];
  /** The instance its top instances hang from (`reuseOwners`). */
  ownerParent?: Owner;
  /** A node in it has a `ref` (in its handlers). */
  refs?: true;
}

/** The plain text nodes of a compiled item and the VNodes whose children they show. */
export interface TextSlots {
  /** The text component VNode in the item, by slot. */
  owners: VNode[];
  /** Its compiled text node, by slot. */
  nodes: NativeNode[];
}
/** patchTexts' replaced nodes by id: a list row has a text or two, so two short arrays beat a Map. */
export interface Replaced { ids: string[]; nodes: NativeNode[]; map: Map<string, NativeNode> | undefined }
export const scratch: Replaced = { ids: [], nodes: [], map: undefined };
export function replacedNode(replaced: Replaced, id: string): NativeNode | undefined {
  if (replaced.map) return replaced.map.get(id);
  const index = replaced.ids.indexOf(id);
  return index < 0 ? undefined : replaced.nodes[index];
}
/** A node with the replaced descendants swapped in; copied (and itself replaced) only above a change. */
export function patchNode(node: NativeNode, replaced: Replaced): NativeNode {
  const own = replacedNode(replaced, node.id);
  if (own) return own;
  const children = node.children;
  if (!children || children.length === 0) return node;
  let next: NativeNode[] | undefined;
  for (let index = 0; index < children.length; index++) {
    const child = children[index]!;
    const patched = patchNode(child, replaced);
    if (patched !== child) (next ??= children.slice())[index] = patched;
  }
  if (!next) return node;
  const copy: NativeNode = { ...node, children: next };
  if (replaced.map) replaced.map.set(node.id, copy);
  else { replaced.ids.push(node.id); replaced.nodes.push(copy); }
  return copy;
}
/**
 * An entry's handler table with each old handler function replaced by the new one in its place
 * (`CompareContext.old`/`next`); undefined when an old function stands for two new ones, or when
 * it fills fewer handler slots than the props it was passed in: a wrapper holds it in the other
 * places, and the item compiles again.
 */
export function remapHandlers(entries: [string, Handlers][], old: Function[], next: Function[]): [string, Handlers][] | undefined {
  for (let index = 0; index < old.length; index++) {
    for (let other = 0; other < index; other++) if (old[other] === old[index] && next[other] !== next[index]) return undefined;
  }
  const slots = new Array<number>(old.length).fill(0);
  const out: [string, Handlers][] = new Array(entries.length);
  for (let index = 0; index < entries.length; index++) {
    const [id, handlers] = entries[index]!;
    let copy: Record<string, unknown> | undefined;
    for (const name in handlers) {
      const at = old.indexOf((handlers as Record<string, unknown>)[name] as Function);
      if (at < 0) continue;
      (copy ??= { ...handlers })[name] = next[at];
      slots[at]!++;
    }
    out[index] = copy ? [id, copy as Handlers] : entries[index]!;
  }
  for (let index = 0; index < old.length; index++) {
    const first = old.indexOf(old[index]!);
    if (first !== index) continue;
    let passed = 0;
    for (let same = index; same < old.length; same++) if (old[same] === old[index]) passed++;
    if (slots[index]! < passed) return undefined;
  }
  return out;
}
/** What autoMemoItem found when only some slots' texts changed: the new owners and children by slot. */
export interface TextPatch { owners: (VNode | undefined)[]; children: unknown[] }

export const memoStores = new WeakMap<object, Map<string, MemoEntry>>();
/** The most entries one compile of a render scope kept: the bound on the entries it retires. */
const memoPeaks = new WeakMap<object, number>();

/**
 * Ends a compile that kept `kept` entries (marked `epoch`): an entry it did not keep stays in the
 * store, retired, so a subtree that comes back (a cleared search, a filter or page switched back)
 * is compared against it instead of compiled again; the least recently kept go first once more
 * are retired than the scope ever kept at once. An entry with signal bindings or media is dropped:
 * native and signal flushes update only the mounted nodes, so its nodes may be stale. So is one
 * with component instances: they are removed with the subtree, and come back new.
 */
export function retireMemos(scope: object, store: Map<string, MemoEntry>, epoch: number, kept: number): void {
  const peak = Math.max(memoPeaks.get(scope) ?? 0, kept);
  memoPeaks.set(scope, peak);
  let retired = 0;
  store.forEach((entry, path) => {
    if (entry.seen === epoch) return;
    if (entry.bindings.length > 0 || entry.media.length > 0 || entry.owners !== undefined) store.delete(path);
    else retired++;
  });
  if (retired <= peak) return;
  const idle: [string, MemoEntry][] = [];
  for (const item of store) if (item[1].seen !== epoch) idle.push(item);
  idle.sort((a, b) => a[1].seen - b[1].seen);
  for (let index = 0; index < retired - peak; index++) store.delete(idle[index]![0]);
}
let memoEpoch = 0;
/** A number no earlier compile used: what a compile marks the memo entries it keeps with. */
export function nextMemoEpoch(): number {
  return ++memoEpoch;
}
export const unstoredItems = new WeakMap<object, Set<string>>();
export const EMPTY_ENTRIES: readonly [string, unknown][] = Object.freeze([]) as readonly [string, unknown][];
/** A leaf's children: shared and frozen (nothing writes a compiled node's children in place). */
export const NO_CHILDREN = Object.freeze([]) as unknown as NativeNode[];
/** A node's final style and the font its children inherit, by resolved style and inherited font. */
export interface FinalStyle { style: NativeNode["style"]; font: Record<string, unknown> }
export const finalStyleCache = new WeakMap<object, WeakMap<object, Map<string, FinalStyle>>>();

/**
 * Automatic memo for list items: an item made only of native kinds and pure components
 * (View, Row, Column, Text…) is compiled from its VNode alone, so an item equal to last
 * render's (`sameVNode`) reuses its compiled nodes, as `memo` would. A grid where one cell
 * of thousands changes compiles and diffs one cell. A keyed item of the app's own component
 * (which may read state) is rendered first and its output is the item compared: a sorted or
 * filtered list of such rows moves them instead of compiling them again.
 */
export const AUTO_MEMO: MemoInfo<{ vnode: VNode; same: boolean; owners?: (VNode | undefined)[]; patch?: TextPatch; handlers?: [string, Handlers][] }> = {
  render: props => props.vnode,
  // Compared once, before visitMemo (which counts on it).
  equal: (_previous, next) => next.same,
  template: true,
};
/** Native kinds and HTML elements that compile to plain boxes, text and pictures from their props alone. */
export const PURE_INTRINSICS = new Set(["view", "row", "column", "text", "image", "svg", "div", "span", "p", "section", "main", "header", "footer", "article", "nav", "aside", "h1", "h2", "h3", "h4", "h5", "h6", "strong", "em", "b", "i", "small"]);
/** A string-typed element whose compile depends on its props alone: a native kind, or a plain HTML box. */
/** A media picture: its `<video>`/`<audio>` element registers the media around it, which a reused item would replace with its old request. */
export const MEDIA_KINDS = new Set(["video", "audio", "surface"]);
export const pureElement = (vnode: VNode): boolean => !MEDIA_KINDS.has(vnode.type as string) && (_isNativeVNode(vnode) || PURE_INTRINSICS.has(vnode.type as string));
/**
 * Per list (its path) of a render scope: how its automatic memos fared, to stop trying in that
 * list when most of its items miss. `epoch`: the compile that last rendered the list.
 */
export interface AutoMemoState { tries: number; misses: number; off: number; on: boolean; epoch: number }
export const autoMemoStates = new WeakMap<object, Map<string, AutoMemoState>>();
/** Renders to skip after one where most items changed (an animation of every item), before trying again. */
export const AUTO_MEMO_BACKOFF = 16;

/** Devtools (devtools/trace.ts): wraps each function component's compile while the inspector traces a render. */
export type ComponentTrace = (type: Component, props: Record<string, any>, path: string, compile: () => NativeNode[]) => NativeNode[];
export let componentTrace: ComponentTrace | undefined;
/** Installs a component trace for the next compiles; returns the previous one to restore. */
export function setComponentTrace(trace: ComponentTrace | undefined): ComponentTrace | undefined {
  const previous = componentTrace;
  componentTrace = trace;
  return previous;
}

/** Forgets every memoized subtree holding component instance `owner`: an ErrorBoundary that caught or was reset renders again. */
export function invalidateOwnerMemos(renderScope: object, owner: ComponentOwner): void {
  const store = memoStores.get(renderScope);
  if (!store) return;
  store.forEach((entry, path) => {
    if (entry.owners?.includes(owner)) store.delete(path);
  });
}

/**
 * Forgets every memoized subtree containing `id`, so the next render compiles it
 * again. Called when a handler of that node runs: handlers update the state a
 * component reads (VirtualList's measured height, a row's own module state),
 * which its props alone do not show. An entry lists the handlers of every node in
 * it, so only those lists are searched (most entries have none).
 */
export function invalidateMemos(renderScope: object, id: string): void {
  const store = memoStores.get(renderScope);
  if (!store) return;
  store.forEach((entry, path) => {
    const handlers = entry.handlers;
    for (let index = 0; index < handlers.length; index++) {
      if (handlers[index]![0] === id) { store.delete(path); break; }
    }
  });
}
