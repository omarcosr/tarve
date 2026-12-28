import { PROTOCOL_VERSION, type NativeNode, type Renderer, type SceneDocument, type WindowOptions } from "./protocol";
import { Fragment, _isNativeVNode, type Child, type Component, type VNode } from "./jsx-runtime";
import { chooseTheme, cssBackgroundLayers, lightTheme, luminance, resolveStyleString, resolveThemeStyle, resolveThemeStyleShared, setRenderedTheme, STATE_KEYS, theme, type ThemeDefinition } from "./theme";
import { nativeAssetPath } from "#tarve/assets";
import type { ComponentAdapter } from "./component-adapter";
import { canonicalizeIntrinsicStyle } from "./intrinsic-style";
import { Text } from "./components/text";
import { serializeImageSource } from "./components/image";
import { GRADIENT, parseTransform } from "./css-shadow";
import { currentRenderScope, renderingComponent, requestFocus, withRenderScope } from "./render-scope";
import { comparedImpure, MEMO, noteSharedAt, noteSwapped, pureRoot, sameVNode, sameVNodeExceptText, TEXT_SLOT, type CompareContext, type MemoInfo } from "./memo";
import { isSignal, untrack, type Signal } from "./signal";
import {
  beginOwners, caughtWhileRendering, currentOwnerOf, enterOwner, exitOwner, markOwners, ownersAlive, ownersOf, ownersSince, reuseOwners, rollbackOwners,
  type ComponentOwner, type ErrorBoundaryProps, type OwnerInfo, type OwnerRegistry,
} from "./lifecycle";
import { openExternal } from "./bridge";
import { compileInline, type InlineContext, type InlineLabel } from "./inline-text";
import { nativeTextClient } from "./text-layout-link";
import type { MediaRequest } from "./media-element";
import { labelControl, labelText, textOf, type FormContext, type LabelActivation } from "./html-elements";
import { View } from "./components/layout";
import { windowColor } from "./components/window";
import { DIV_SHORTHANDS, expandIntrinsic, innerSectioning, noteCompiledNodes, SECTIONING_ROLES, textContent, type Sectioning } from "./reconciler/intrinsics";
import { compileSceneNode, SCENE_ENTITY_KINDS, SCENE_KINDS } from "./scene";
import { sameValue } from "./reconciler/diff";
import { ARIA_PROPS, setAria } from "./reconciler/aria";
import { environmentKey, initialViewport, safeAreaKey, setViewportHook } from "./viewport";
import { BREAKPOINTS, foldsAt, foldVariants, logicalSide, type Position, type VariantContext } from "./reconciler/variants";

const isPrimitive = (child: Child): child is string | number => typeof child === "string" || typeof child === "number";
const isVNodeChild = (child: Child): child is VNode => typeof child === "object" && child !== null && !Array.isArray(child) && !isSignal(child);
/** A `<button>` (or `Button`): a native button, or a pressable in the button role. */
const isButtonNode = (node: NativeNode | undefined): node is NativeNode => node !== undefined && (node.kind === "button" || node.control?.role === "button");
/** A text's controls as they compile (`inlineContext`): their nodes, and the font and roving group they take from it. */
interface InlineObjects { nodes: NativeNode[]; font: Record<string, unknown>; group: string | undefined }
const KEY_ESCAPES = /[%/#]/g;
const KEY_ESCAPE: Record<string, string> = { "%": "%25", "/": "%2F", "#": "%23" };
/**
 * A keyed item's id segment: `k:` and the key with `/` (between segments) and `#` (a repeated
 * key's copy) escaped, so no key reads as more of the path: any key gives its own id.
 */
function keySegment(key: string | number): string {
  const text = String(key);
  return "k:" + (typeof key === "number" || (text.indexOf("%") < 0 && text.indexOf("/") < 0 && text.indexOf("#") < 0)
    ? text : text.replace(KEY_ESCAPES, ch => KEY_ESCAPE[ch]!));
}
/** Children paths whose repeated `key` was already reported (warned once, not every render). */
const warnedDuplicateKeys = new Set<string>();
import { handlersOf, markEventFlags, type Handlers } from "./reconciler/handlers";
import { boundControlValue, boundLabel, boundText, signalParts, type NodeBinding } from "./reconciler/bindings";
import { finishStyle, INHERITING_TEXT, TEXT_KINDS } from "./reconciler/fonts";
import {
  AUTO_MEMO, AUTO_MEMO_BACKOFF, autoMemoStates, componentTrace, EMPTY_ENTRIES, finalStyleCache, invalidateMemos, memoStores, nextMemoEpoch,
  NO_CHILDREN, patchNode, pureElement, remapHandlers, replacedNode, retireMemos, scratch, unstoredItems, type AutoMemoState, type FinalStyle, type MemoEntry, type TextPatch,
} from "./reconciler/memo-entries";
export { boundControlValue, boundLabel, boundText, resolveBoundStyle, type NodeBinding } from "./reconciler/bindings";
export { matchParentTextAlign } from "./reconciler/fonts";
export { invalidateMemos, setComponentTrace, type ComponentTrace } from "./reconciler/memo-entries";

export { diffTrees, diffTreeMutations } from "./reconciler/diff";
export type { Handlers } from "./reconciler/handlers";

let schemeBackground: string | undefined;
let schemeDark = false;
/**
 * As the `dark:` variant: a dark theme is what `prefers-color-scheme` in SVGs reads. Worked out
 * again only when the theme's background changes, not on every compile.
 */
function darkScheme(background: string): boolean {
  if (background !== schemeBackground) {
    schemeBackground = background;
    schemeDark = (luminance(background) ?? 1) < 0.5;
  }
  return schemeDark;
}

function windowBorder(background: string, selected: ThemeDefinition): string {
  const own = luminance(background), themed = luminance(selected.colors.background);
  if (own === null || themed === null || (own < 0.5) === (themed < 0.5)) return selected.colors.border;
  return own < 0.5 ? "#ffffff1f" : "#0000001f";
}

export interface CompiledTree {
  document: SceneDocument; handlers: Map<string, Handlers>; nodes: Map<string, NativeNode>; media?: Map<string, MediaRequest>;
  /** Ids of the input and text area nodes. */
  fields?: string[];
  /** Signal bindings by node id (`signal.ts`). */
  bindings?: Map<string, NodeBinding[]>;
  /** Some style carried a window-width breakpoint: the app re-renders when the width changes. */
  usesViewport?: boolean;
  /** `viewport()` read the exact size: any resize re-renders (set by the app). */
  readsViewportSize?: boolean;
  /** The environment key the render read (viewport.ts), when it read one: a change re-renders. */
  environment?: string;
  /** The safe area `viewport()` gave the render (`safeAreaKey`), when it read one: a change re-renders. */
  safeArea?: string;
  /** Ids of controls rendered with `autoFocus`: the app focuses each once, when it first appears. */
  autoFocus?: string[];
  /** The handlers of each node that has a `ref` (it, and the instance it renders in). */
  refs?: Map<string, Handlers>;
}
const kinds = new Set(["window", "titlebar", "view", "row", "column", "text", "markdown", "code", "diff", "button", "image", "svg", "scroll", "input", "textarea", "pressable", "slider", "splitter", "video", "surface", "canvas"]);
for (const kind of SCENE_KINDS) kinds.add(kind);
const interactiveKinds = new Set(["button", "input", "textarea", "pressable", "slider", "splitter"]);
/** Kinds `focusable` turns into a focus target. */
const FOCUS_TARGET_KINDS = new Set(["view", "row", "column", "scroll", "surface"]);

function focusOutlineOverrides(style: NonNullable<NativeNode["style"]["focus"]> | undefined) {
  if (!style) return {};
  const { outlineWidth, outlineColor, outlineOffset, outlineRadius, outlineStyle } = style;
  return Object.fromEntries(
    Object.entries({ outlineWidth, outlineColor, outlineOffset, outlineRadius, outlineStyle })
      .filter(([, value]) => value !== undefined),
  );
}
/** Props copied to the native node unchanged when they are set. */
const COPIED_PROPS = [
  "value", "placeholder", "inputType", "scrollSpeed", "scrollOrientation", "followTail", "maxLength", "virtualList", "disabled", "modal",
  "portal", "dismissOnOutside", "focusable", "dragRegion", "draggable", "dropTarget", "fileDropTarget", "windowAction", "inert", "disableAutoDimming",
  "inputMode", "enterKeyHint", "autoCapitalize", "autoCorrect", "spellCheck",
  "dataDropTarget", "dropEffect", "paused", "layout",
] as const;
/** Handlers and the node flag each turns on (unless the flag is a prop given): native sends those events only to nodes with it. */
const HANDLER_FLAGS = [
  ["onFocusEnter", "reportFocusWithin"], ["onFocusLeave", "reportFocusWithin"], ["onTypeAhead", "reportTypeAhead"],
  ["onDataDragEnter", "dataDropTarget"], ["onDataDragOver", "dataDropTarget"], ["onDataDragLeave", "dataDropTarget"], ["onDataDrop", "dataDropTarget"],
] as const;
/** `NODE_KEYS`' mark of a prop `setAria` writes to the node's `aria`. */
const ARIA = "\0aria";
/** `NODE_KEYS`' mark of `textClient`, written as `nativeTextClient` gives it. */
const TEXT_CLIENT = "\0textClient";
/** `NODE_KEYS`' mark of a `<surface>` opt-in (`native`, `frames`): set on a surface only, by `true` only. */
const SURFACE_FLAG = "\0surface";

/**
 * The node key each prop above writes. Written by key, not `node.name = …`: JavaScriptCore gives
 * every node a compile creates a slot per property name written to it by name, set or not, so a
 * prop few nodes carry would make them all bigger.
 */
const NODE_KEYS: ReadonlyMap<string, string> = new Map([...COPIED_PROPS.map(key => [key, key] as const), ...HANDLER_FLAGS, ...ARIA_PROPS.map(key => [key, ARIA] as const), ["textClient", TEXT_CLIENT] as const,
  ["native", SURFACE_FLAG] as const, ["frames", SURFACE_FLAG] as const]);
/** Deletes the entries of `map` past its first `size` (the ones set since it had that many). */
function trimMap(map: Map<string, unknown>, size: number): void {
  if (map.size <= size) return;
  let index = 0;
  for (const key of map.keys()) if (index++ >= size) map.delete(key);
}
/** The memo entry lists of `ids` registered in `map`, or one shared empty list. */
function claimedEntries<T>(map: Map<string, T>, ids: readonly string[]): [string, T][] {
  if (map.size === 0) return EMPTY_ENTRIES as [string, T][];
  let out: [string, T][] | undefined;
  for (let index = 0; index < ids.length; index++) {
    const id = ids[index]!;
    const value = map.get(id);
    if (value !== undefined) (out ??= []).push([id, value]);
  }
  return out ?? EMPTY_ENTRIES as [string, T][];
}


export function compileTree(
  element: VNode,
  debug = false,
  renderer: Renderer = "auto",
  componentAdapters: readonly ComponentAdapter[] = [],
  renderScope?: object,
  visible = true,
  viewport?: { width: number; height: number },
): CompiledTree {
  let usesViewport = false;
  /** `viewport()` was read: a memoized subtree keys on the exact size, not just the breakpoint. */
  let exactViewport = false;
  const outerViewportHook = setViewportHook(() => { usesViewport = true; exactViewport = true; });
  const startViewport = viewport ?? initialViewport();
  const viewportWidth = () => startViewport?.width ?? windowOptions?.width ?? 1120;
  const viewportHeight = () => startViewport?.height ?? windowOptions?.height ?? 760;
  const handlers = new Map<string, Handlers>();
  const bindings = new Map<string, NodeBinding[]>();
  const ids = new Set<string>();
  /** Every id in the order it was claimed: memo entries slice their own span. */
  const idLog: string[] = [];
  /** Memo entries and error boundaries compiling around the current node: the ones that read idLog. */
  let compiling = 0;
  const nodes = new Map<string, NativeNode>();
  /** Input and text area ids (nativeShadow carries their typed values) and how many title bars. */
  const fields: string[] = [];
  let titleBars = 0;
  const labelAssociations = new Map<string, string[]>();
  const labelableTargets = new Map<string, string>();
  /** What activating a label does to each labelable id (`labelableTargets`) that has an activation. */
  const labelActivations = new Map<string, LabelActivation>();
  /** `IntrinsicContext.control`'s controls by id: native node and activation, restored with a reused memo. */
  const labelControls = new Map<string, [string, LabelActivation]>();
  let windowOptions: WindowOptions | undefined;
  let selectedTheme: ThemeDefinition = lightTheme;
  let inheritedFont: Record<string, unknown> = {};
  let currentForm: FormContext | undefined;
  /** What compiles inside sectioning (`IntrinsicContext.sectioned`). */
  let sectioned: Sectioning | undefined;
  /** Compiling inside a `<scene>`: where its entity kinds may be. */
  let inScene = false;
  const media = new Map<string, MediaRequest>();
  const autoFocus: string[] = [];
  /** The component instances of the scope (lifecycle.ts), once one renders. */
  let owners: OwnerRegistry | undefined;
  /** A node of this compile has a `ref` (in its handlers): the tree lists them. */
  let anyRefs = false;
  let memoStore: Map<string, MemoEntry> | undefined;
  if (renderScope) {
    memoStore = memoStores.get(renderScope);
    if (!memoStore) memoStores.set(renderScope, memoStore = new Map());
  }
  /** This compile's mark on the memo entries it kept (`MemoEntry.seen`); the others are dropped at the end. */
  const epoch = nextMemoEpoch();
  /** The entries kept, in order: a memo entry's nested entries are a slice, not a walk of the store. */
  const memoOrder: MemoEntry[] = [];
  function keepEntry(entry: MemoEntry): void {
    entry.seen = epoch;
    memoOrder.push(entry);
  }
  /** Automatic memo items rendered without an entry (`unstored`), kept while they are rendered. */
  let unstoredSeen: Set<string> | undefined;
  /**
   * The plain texts compiled while an automatic memo's item compiles (TextSlots), in order: an
   * item's own are the ones added since it started. `collecting` counts the items compiling.
   */
  const slotOwners: VNode[] = [];
  const slotNodes: NativeNode[] = [];
  let collecting = 0;
  /**
   * The item compiling (an automatic memo's) changed last time too: its few children keep
   * memo entries of their own after all, so a part that changes every render (a stateful
   * component) does not recompile its unchanged siblings each time.
   */
  let nestedMemo = false;
  /** Automatic memo items of this scope that could not be kept (`selfContained`), by path. */
  let unstored = renderScope ? unstoredItems.get(renderScope) : undefined;
  /** The text component being expanded while items collect: the owner of the text it compiles. */
  let textOwner: VNode | undefined;
  let autoMemoLists: Map<string, AutoMemoState> | undefined;
  if (renderScope && memoStore && (typeof process === "undefined" || process.env?.TARVE_AUTO_MEMO !== "0")) {
    autoMemoLists = autoMemoStates.get(renderScope);
    if (!autoMemoLists) autoMemoStates.set(renderScope, autoMemoLists = new Map());
  }
  /** The automatic memo state of the list at `path` for this compile; off while that list backs off. */
  function listMemo(path: string): AutoMemoState | undefined {
    let state = autoMemoLists!.get(path);
    if (!state) autoMemoLists!.set(path, state = { tries: 0, misses: 0, off: 0, on: true, epoch: 0 });
    if (state.epoch !== epoch) {
      state.epoch = epoch;
      // Most of its items changed last time: compile them plainly for a while, then try again.
      if (state.off > 0) { state.off--; state.on = false; }
      else { state.on = true; state.tries = 0; state.misses = 0; }
    }
    return state.on ? state : undefined;
  }
  /** Writes into `entry` what compiling its subtree registered: the ids claimed since `mark` and their nodes, handlers and media. */
  function claimSince(entry: MemoEntry, mark: number): void {
    // An id can be logged twice: anonymous text under adapters (claimed, released, claimed again by
    // its Text), or an inline run beside a reused memo's node (one kept in `ids`, the other in `nodes`). Keep one.
    const unique = idLog.length - mark > 1 ? new Set<string>() : undefined;
    const own: string[] = [];
    for (let index = mark; index < idLog.length; index++) {
      const id = idLog[index]!;
      if (unique) {
        const size = unique.size;
        if (unique.add(id).size === size) continue;
      }
      if (ids.has(id) || nodes.has(id)) own.push(id);
    }
    let ownNodes: NativeNode[] | undefined;
    let ownTitleBars = 0;
    for (let index = 0; index < own.length; index++) {
      const node = nodes.get(own[index]!);
      if (node === undefined) continue;
      (ownNodes ??= []).push(node);
      if (node.kind === "titlebar") ownTitleBars++;
    }
    // Copies of the lists grown by push: kept for the entry's life, they hold no spare capacity.
    const list = ownNodes ? ownNodes.slice() : EMPTY_ENTRIES as unknown as NativeNode[];
    // Most subtrees claim exactly their nodes' ids: those are not kept twice.
    let same = list.length === own.length;
    for (let index = 0; same && index < own.length; index++) same = list[index]!.id === own[index];
    entry.ids = same ? undefined : own;
    entry.nodes = list;
    entry.nodeIds = same ? own.slice() : list.map(node => node.id);
    // Nothing registered (most subtrees have no handlers, media or bindings): one shared empty list.
    entry.handlers = claimedEntries(handlers, own);
    entry.media = claimedEntries(media, own);
    entry.bindings = claimedEntries(bindings, own);
    entry.controls = claimedEntries(labelControls, own);
    if (ownTitleBars) entry.titleBars = ownTitleBars;
    if (anyRefs) {
      const claimed = entry.handlers;
      for (let index = 0; index < claimed.length; index++) if (claimed[index]![1].ref !== undefined) { entry.refs = true; break; }
    }
  }

  /**
   * An adapter may compile anonymous text as something else: its id is claimed, then released for
   * its Text. Without adapters the Text claims it at once, failing on a duplicate the same way.
   */
  function claimAnonymous(id: string): void {
    if (ids.has(id)) throw new Error(`Duplicate node id: ${id}`);
    ids.add(id);
    if (compiling > 0) idLog.push(id);
    ids.delete(id);
  }
  function restore<T>(map: Map<string, T>, entries: [string, T][]): void {
    for (let index = 0; index < entries.length; index++) {
      const entry = entries[index]!;
      map.set(entry[0], entry[1]);
    }
  }
  /** A function component that visit would just call: no memo, adapter, fragment or text slot to honour. */
  function plainComponent(vnode: VNode): boolean {
    const type = vnode.type as unknown as Record<symbol, unknown>;
    return typeof type === "function" && type !== (Fragment as unknown) && componentAdapters.length === 0
      && type[MEMO] === undefined && !(collecting > 0 && type[TEXT_SLOT] === true);
  }
  /** An automatic memo item that keeps no entry (`unstored`): compiled plainly, its children keeping entries of their own. */
  function visitUnstored(item: VNode, path: string, group: string | undefined, at: Position | undefined): NativeNode[] {
    (unstoredSeen ??= new Set()).add(path);
    const outerNested = nestedMemo;
    nestedMemo = true;
    try {
      return visit(item, path, group, false, at);
    } finally {
      nestedMemo = outerNested;
    }
  }
  /** What comparing an item against its entry needs and finds (reused item after item). */
  const comparing: CompareContext = { now: epoch, compiledAt: 0, old: [], next: [], firstShared: false, swapped: [] };
  function autoMemoItem(item: VNode, path: string, group: string | undefined, at: Position | undefined, state: AutoMemoState): NativeNode[] {
    if (!pureRoot(item, pureElement)) {
      // Only a keyed item (a list row): a component that wraps a whole section mostly changes,
      // and keeping its entry costs a walk of everything in it each time.
      if (item.key == null || !plainComponent(item)) return visit(item, path, group, false, at);
      // A component that may read state renders now, as visitComponent would; its output is the
      // item compared, so an unchanged row of a plain function component is reused, not compiled.
      // The output keeps no list position: visitComponent passes none.
      let output: Child = item;
      renderingComponent.path = path;
      renderingComponent.direction = inheritedFont.textDirection;
      do output = ((output as VNode).type as Component)((output as VNode).props);
      while (isVNodeChild(output) && plainComponent(output) && !pureRoot(output, pureElement));
      if (!isVNodeChild(output) || !pureRoot(output, pureElement)) return visit(output, path, group, false, undefined);
      item = output;
      at = undefined;
    }
    if (unstored?.has(path)) return visitUnstored(item, path, group, at);
    const previous = memoStore!.get(path);
    state.tries++;
    // visitMemo reuses it when equal; count the misses to know when this does not pay.
    const known = previous !== undefined && previous.render === AUTO_MEMO.render;
    let same = false;
    let owners: (VNode | undefined)[] | undefined;
    let patch: TextPatch | undefined;
    const context = comparing;
    context.old.length = 0;
    context.next.length = 0;
    context.firstShared = false;
    context.swapped.length = 0;
    if (known) context.compiledAt = previous.compiled;
    let liveHandlers: [string, Handlers][] | undefined;
    // Data the comparison cannot read (a getter that throws, a cycle): the item cannot be compared.
    let unreadable = false;
    try {
      if (known && previous.texts) {
        // One walk tells equal, texts-only changes (patched in place) and anything else apart.
        const slots = previous.texts;
        const found: (VNode | undefined)[] = new Array(slots.owners.length);
        const children: unknown[] = new Array(slots.owners.length);
        if (sameVNodeExceptText(previous.props as VNode, item, pureElement, slots.owners, found, children, context)) {
          let changed = false;
          for (let slot = 0; slot < children.length; slot++) if (children[slot] !== undefined) { changed = true; break; }
          if (changed) patch = { owners: found, children };
          else { same = true; owners = found; }
        }
      } else if (known) same = sameVNode(previous.props as VNode, item, pureElement, context);
      // New handler closures (`onClick={() => select(item.id)}`) take their old ones' places in the
      // entry's handler table; one that is not a node's handler itself compiles the item again.
      if ((same || patch) && context.old.length > 0) {
        liveHandlers = remapHandlers(previous!.handlers, context.old, context.next);
        if (!liveHandlers) { same = false; patch = undefined; owners = undefined; }
      }
      // The entry takes this item's objects in place of the ones it compiled with.
      if ((same || patch) && context.swapped.length > 0) noteSwapped(context);
    } catch {
      same = false; patch = undefined; owners = undefined; liveHandlers = undefined;
      unreadable = true;
    }
    if (known && !same && !patch && (unreadable || comparedImpure())) {
      // It holds an element that is not pure (a section with state-reading components), or data
      // it cannot read: it is never the same, so it keeps no entry from now on.
      state.tries--;
      memoStore!.delete(path);
      (unstored ??= new Set()).add(path);
      return visitUnstored(item, path, group, at);
    }
    // An item seen for the first time, or holding an object first seen shared, is no evidence either way.
    if (!known || (!same && !patch && context.firstShared)) state.tries--;
    else if (!same && !patch) state.misses++;
    return visitMemo(memoStore!, AUTO_MEMO as MemoInfo<object>, { vnode: item, same, owners, patch, handlers: liveHandlers }, path, group, at, previous);
  }
  function visitMemo(
    store: Map<string, MemoEntry>, info: MemoInfo<object>, props: object, path: string, group?: string, position?: Position,
    previous = store.get(path),
  ): NativeNode[] {
    const sameContext = previous !== undefined && previous.render === info.render && previous.group === group && previous.theme === selectedTheme
      && previous.form === currentForm && previous.sectioned === sectioned && sameValue(previous.font, inheritedFont)
      // A subtree with breakpoint styles is reused only at the breakpoint it was styled for.
      && (previous.breakpoint === undefined || previous.breakpoint === currentBreakpoint(previous.breakpoint.includes("x")))
      && (previous.position === undefined || (position !== undefined && previous.position === position.index + "/" + position.count));
    // An automatic memo whose item changed only some texts: the same nodes, those texts patched.
    const autoProps = info === (AUTO_MEMO as MemoInfo<object>) ? props as { vnode: VNode; owners?: (VNode | undefined)[]; patch?: TextPatch; handlers?: [string, Handlers][] } : undefined;
    const patched = sameContext && autoProps?.patch && previous!.texts ? patchTexts(previous!, autoProps.patch) : undefined;
    if (previous && (patched || (sameContext && info.equal(previous.props, props))) && (previous.owners === undefined || ownersAlive(previous.owners))) {
      if (patched) previous.result = patched;
      else if (autoProps?.owners && previous.texts) previous.texts.owners = autoProps.owners as VNode[];
      // It still depends on the width: the root must keep reporting resizes.
      if (previous.breakpoint !== undefined) usesViewport = true;
      // Indexed loops without destructuring: this is the whole cost of a reused subtree.
      const previousIds = previous.ids, previousNodes = previous.nodes, nodeIds = previous.nodeIds;
      // The id log is read only by the memo entries compiling around this one.
      const logged = compiling > 0;
      // Ids that are not nodes (inline runs) are claimed in `ids`; nodes go to `nodes` alone,
      // where a repeat leaves the size unchanged (a node compiled later checks the same way).
      if (previousIds) {
        for (let index = 0; index < previousIds.length; index++) {
          const id = previousIds[index]!;
          const size = ids.size;
          if (ids.add(id).size === size) throw new Error(`Duplicate node id: ${id}`);
          if (logged) idLog.push(id);
        }
      } else if (logged) {
        for (let index = 0; index < nodeIds.length; index++) idLog.push(nodeIds[index]!);
      }
      let size = nodes.size;
      for (let index = 0; index < nodeIds.length; index++) {
        if (nodes.set(nodeIds[index]!, previousNodes[index]!).size === size) throw new Error(`Duplicate node id: ${nodeIds[index]}`);
        size++;
      }
      if (previous.titleBars) titleBars += previous.titleBars;
      const previousFocus = previous.autoFocus;
      if (previousFocus) for (let index = 0; index < previousFocus.length; index++) autoFocus.push(previousFocus[index]!);
      if (autoProps?.handlers) previous.handlers = autoProps.handlers;
      restore(handlers, previous.handlers);
      restore(media, previous.media);
      restore(bindings, previous.bindings);
      restore(labelControls, previous.controls);
      const reusedOwners = previous.owners;
      if (reusedOwners !== undefined) previous.ownerParent = reuseOwners(owners ??= ownersOf(currentRenderScope()), reusedOwners, previous.ownerParent!);
      if (previous.refs) anyRefs = true;
      // Memoized components nested in a reused subtree stay cached too.
      keepEntry(previous);
      const nested = previous.nested;
      for (let index = 0; index < nested.length; index++) keepEntry(nested[index]!);
      // An automatic memo keeps only the item: the next render compares against it.
      // An automatic memo's props are its own object: the item is swapped in place.
      // An automatic memo keeps the item itself as its props.
      previous.props = autoProps ? autoProps.vnode : props;
      // An enclosing automatic memo's item contains these texts too.
      if (collecting > 0 && previous.texts) {
        for (let slot = 0; slot < previous.texts.owners.length; slot++) {
          slotOwners.push(previous.texts.owners[slot]!);
          slotNodes.push(previous.texts.nodes[slot]!);
        }
      }
      return previous.result;
    }
    const seenBefore = memoOrder.length;
    const ownersBefore = owners !== undefined ? owners.log.length : 0;
    const logBefore = idLog.length, labelsBefore = labelAssociations.size, labelableBefore = labelableTargets.size;
    const windowBefore = windowOptions, focusBefore = autoFocus.length;
    const font = inheritedFont;
    const theme = selectedTheme;
    const form = currentForm;
    const inSection = sectioned;
    // Track whether this subtree reads the viewport, apart from the rest of the tree.
    const outerViewport = usesViewport, outerExact = exactViewport;
    usesViewport = false;
    exactViewport = false;
    let result: NativeNode[];
    let readViewport: boolean;
    const outerCollecting = collecting;
    const outerNested = nestedMemo;
    const slotStart = slotOwners.length;
    // Plain memos hide their texts: they are compared by their own props, not as part of an item.
    collecting = autoProps ? collecting + 1 : 0;
    // A known item compiling again changed beyond its texts: its children may change apart from it.
    nestedMemo = autoProps ? previous !== undefined || unstored?.has(path) === true : false;
    let readExact = false;
    let readPosition = false;
    compiling++;
    try {
      // A template's element is the list item itself: it keeps the position (CSS :first-child).
      const outerPosition = positionRead;
      positionRead = false;
      try {
        renderingComponent.path = path;
        renderingComponent.direction = inheritedFont.textDirection;
        result = visit(info.render(props), path, group, false, info.template ? position : undefined);
      } finally {
        readPosition = positionRead;
        positionRead = outerPosition || positionRead;
      }
    } finally {
      compiling--;
      collecting = outerCollecting;
      nestedMemo = outerNested;
      readViewport = usesViewport;
      usesViewport = outerViewport || readViewport;
      readExact = exactViewport;
      exactViewport = outerExact || readExact;
    }
    // Labels and windows tie a subtree to nodes outside it; such subtrees always recompile.
    const selfContained = labelAssociations.size === labelsBefore && labelableTargets.size === labelableBefore && windowOptions === windowBefore;
    // Compared by content later: the copies of the shared objects in it are taken as of now. Data
    // that cannot be copied (a getter that throws, a cycle) leaves nothing to compare it by.
    let comparable = selfContained;
    if (comparable && autoProps) {
      try {
        noteSharedAt(autoProps.vnode, epoch, pureElement);
      } catch {
        comparable = false;
      }
    }
    if (comparable) {
      // Placeholders claimSince replaces.
      const noEntries = EMPTY_ENTRIES as unknown as never[];
      const entry: MemoEntry = {
        render: info.render, props: autoProps ? autoProps.vnode : props, group, theme, font, form, sectioned: inSection, result,
        ids: undefined, nodes: noEntries, nodeIds: noEntries, handlers: noEntries, media: noEntries, bindings: noEntries, controls: noEntries,
        // Only reached on a cache miss: what this subtree's compile kept first.
        nested: memoOrder.length > seenBefore ? memoOrder.slice(seenBefore) : EMPTY_ENTRIES as unknown as MemoEntry[],
        seen: epoch, compiled: epoch,
      };
      claimSince(entry, logBefore);
      if (readViewport) entry.breakpoint = currentBreakpoint(readExact);
      if (readPosition && position) entry.position = position.index + "/" + position.count;
      if (autoFocus.length > focusBefore) entry.autoFocus = autoFocus.slice(focusBefore);
      if (autoProps && slotOwners.length > slotStart) entry.texts = { owners: slotOwners.slice(slotStart), nodes: slotNodes.slice(slotStart) };
      const made = ownersSince(owners, ownersBefore);
      if (made !== undefined) {
        entry.owners = made;
        entry.ownerParent = currentOwnerOf(owners!);
      }
      store.set(path, entry);
      keepEntry(entry);
    } else {
      store.delete(path);
      // Not kept (it reaches outside itself, or holds data it cannot copy): it compiles every
      // time, so its children keep entries.
      if (autoProps) {
        (unstored ??= new Set()).add(path);
        (unstoredSeen ??= new Set()).add(path);
      }
    }
    // A plain memo's texts are its own: an enclosing item does not see them.
    if (!autoProps) { slotOwners.length = slotStart; slotNodes.length = slotStart; }
    return result;
  }
  /**
   * The previous result of an automatic memo with the patch's texts replaced and their ancestors
   * copied, the entry updated; undefined when a new text is not plain (runs): the item compiles.
   */
  function patchTexts(previous: MemoEntry, patch: TextPatch): NativeNode[] | undefined {
    const slots = previous.texts!;
    // Scratch lists, reused item after item (patchTexts does not nest).
    const replacedIds = scratch.ids, replacedNodes = scratch.nodes;
    replacedIds.length = 0;
    replacedNodes.length = 0;
    const nextNodes = slots.nodes.slice();
    for (let slot = 0; slot < patch.children.length; slot++) {
      const children = patch.children[slot];
      if (children === undefined) continue;
      const old = slots.nodes[slot]!;
      const style = old.style as Record<string, unknown>;
      const labels: InlineLabel[] = [];
      const inline = compileInline(children as Child, String(style.whiteSpace ?? "normal"), style, () => inlineContext(old.id, style, labels));
      if (inline.runs.length || inline.bound || inline.objects || labels.length) return undefined;
      const node: NativeNode = { ...old, text: inline.text };
      replacedIds.push(old.id);
      replacedNodes.push(node);
      nextNodes[slot] = node;
    }
    scratch.map = replacedIds.length > 8 ? new Map(replacedIds.map((id, index) => [id, replacedNodes[index]!])) : undefined;
    const replaced = scratch;
    const result: NativeNode[] = [];
    for (let index = 0; index < previous.result.length; index++) result.push(patchNode(previous.result[index]!, replaced));
    const entries = previous.nodes;
    for (let index = 0; index < entries.length; index++) {
      // The entry's own list (claimedSince made it): updated in place.
      const node = replacedNode(replaced, entries[index]!.id);
      if (node) entries[index] = node;
    }
    slots.owners = patch.owners as VNode[];
    slots.nodes = nextNodes;
    return result;
  }
  /**
   * The context of a text's phrasing content; its controls compile into `objects` (none compile
   * without it: a text patched in place holding one compiles again instead).
   */
  function inlineContext(textId: string, base: Record<string, unknown>, labels?: InlineLabel[], objects?: InlineObjects): InlineContext {
    let runs = 0;
    let controls = 0;
    return {
      base,
      label: labels && ((htmlFor, labelId, children) => {
        const id = labelId ?? `${textId}/label:${labels.length}`;
        // Without `htmlFor` a label labels the first control inside it (HTML).
        const nested = htmlFor === undefined ? labelControl(children, `${id}/control`) : undefined;
        const target = htmlFor ?? nested?.id;
        if (target === undefined) return undefined;
        labels.push({ htmlFor: target, id, children: labelText(children) as Child });
        return { activate: intrinsicContext.activateLabel(target), children: nested ? nested.children : children };
      }),
      object(node) {
        if (!objects) return 1;
        const outerFont = inheritedFont;
        inheritedFont = objects.font;
        try {
          const compiled = visit(node, `${textId}/${controls++}`, objects.group);
          for (let index = 0; index < compiled.length; index++) objects.nodes.push(compiled[index]!);
          return compiled.length;
        } finally {
          inheritedFont = outerFont;
        }
      },
      linkColor: resolveStyleString("foreground", theme.colors.primary, selectedTheme),
      resolve: style => resolveThemeStyle(foldVariants(style, selectedTheme, { viewportWidth: viewportWidth(), viewportHeight: viewportHeight(), usedViewport: () => { usesViewport = true; }, direction: base.textDirection }) as never, selectedTheme) as Record<string, unknown>,
      register(id, onClick) {
        const runId = id ?? `${textId}/run:${runs++}`;
        if (ids.has(runId)) throw new Error(`Duplicate node id: ${runId}`);
        ids.add(runId);
        if (compiling > 0) idLog.push(runId);
        handlers.set(runId, { onClick });
        return runId;
      },
      openExternal,
    };
  }
  // One context per compile instead of four closures per element (expandIntrinsic reads it synchronously).
  const intrinsicContext: Parameters<typeof expandIntrinsic>[2] = {
    form: undefined,
    sectioned: undefined,
    labelable: (id, nativeId, activate) => {
      labelableTargets.set(id, nativeId);
      if (activate) labelActivations.set(id, activate);
    },
    control: (id, nativeId, activate = "focus") => { labelControls.set(id, [nativeId, activate]); },
    label: (targetId, labelId) => {
      const labels = labelAssociations.get(targetId) ?? [];
      labels.push(labelId);
      labelAssociations.set(targetId, labels);
    },
    activateLabel: targetId => {
      // Read at the click, once this compile has found every control: the target may come after the label.
      const scope = currentRenderScope();
      return event => {
        const control = labelControls.get(targetId);
        const nativeId = labelableTargets.get(targetId) ?? control?.[0] ?? targetId;
        const node = nodes.get(nativeId);
        if (!node || node.disabled) return;
        const activate = labelActivations.get(targetId) ?? control?.[1];
        if (activate === "focus") requestFocus(scope, nativeId);
        else if (activate) activate();
        // A button is found here, not registered: a label clicks it.
        else if (isButtonNode(node)) handlers.get(nativeId)?.onClick?.(event);
      };
    },
    media: (id, request) => { media.set(id, request); },
  };
  const usedViewport = () => { usesViewport = true; };
  // Set while a template's own element compiles; true when its style read the list position.
  let positionRead = false;
  const usedPosition = () => { positionRead = true; };
  // Filled in for each node whose style folds (foldVariants reads it synchronously).
  const variants: VariantContext = { position: undefined, viewportWidth: 0, viewportHeight: 0, usedViewport, usedPosition };
  /** How many responsive breakpoints the viewport width passes, its orientation and the environment; the exact size too when `viewport()` was read. */
  const currentBreakpoint = (exact: boolean) => {
    const width = viewportWidth(), height = viewportHeight();
    let passed = 0;
    for (let index = 0; index < BREAKPOINTS.length; index++) if (width >= BREAKPOINTS[index]![1]) passed++;
    return `${passed}|${height > width ? "p" : "l"}|${environmentKey()}${exact ? `|${width}x${height}|${safeAreaKey()}` : ""}`;
  };
  // The theme focus ring most interactive nodes use, built once per theme; resolveThemeStyle copies it.
  let focusRingTheme: ThemeDefinition | undefined, focusRing: Record<string, unknown> = {};
  const defaultFocusRing = () => {
    if (focusRingTheme !== selectedTheme) {
      focusRingTheme = selectedTheme;
      focusRing = { outlineColor: theme.colors.ring, ...lightTheme.focusOutline, ...selectedTheme.focusOutline };
    }
    return focusRing;
  };
  // The CSS initial font values, per theme: built once instead of once per text node.
  let initialFontTheme: ThemeDefinition | undefined, initialFontValues: Record<string, unknown> = {};
  const initialFont = () => {
    if (initialFontTheme !== selectedTheme) {
      initialFontTheme = selectedTheme;
      initialFontValues = {
        fontFamily: theme.font.family, fontSize: theme.font.size, fontWeight: 400, lineHeight: theme.font.lineHeight,
        foreground: resolveStyleString("foreground", theme.colors.foreground, selectedTheme),
      };
    }
    return initialFontValues;
  };
  /** What an ErrorBoundary's children may register before they throw: `rollback` returns the compile to it. */
  function compileMark() {
    return {
      log: idLog.length, fields: fields.length, autoFocus: autoFocus.length, titleBars, window: windowOptions, theme: selectedTheme,
      memos: memoOrder.length, slots: slotOwners.length, labelables: labelableTargets.size, activations: labelActivations.size, labels: labelAssociations.size,
      labelLengths: labelAssociations.size > 0 ? Array.from(labelAssociations.values(), list => list.length) : undefined,
    };
  }
  /** Forgets what compiling the children since `mark` registered: their ids, nodes, handlers, bindings and media. */
  function rollback(mark: ReturnType<typeof compileMark>): void {
    for (let index = mark.log; index < idLog.length; index++) {
      const id = idLog[index]!;
      ids.delete(id);
      nodes.delete(id);
      handlers.delete(id);
      bindings.delete(id);
      media.delete(id);
      labelControls.delete(id);
    }
    idLog.length = mark.log;
    fields.length = mark.fields;
    autoFocus.length = mark.autoFocus;
    titleBars = mark.titleBars;
    windowOptions = mark.window;
    selectedTheme = mark.theme;
    memoOrder.length = mark.memos;
    slotOwners.length = mark.slots;
    slotNodes.length = mark.slots;
    trimMap(labelableTargets, mark.labelables);
    trimMap(labelActivations, mark.activations);
    trimMap(labelAssociations, mark.labels);
    if (mark.labelLengths) {
      let index = 0;
      for (const list of labelAssociations.values()) list.length = mark.labelLengths[index++]!;
    }
  }
  /** A component with an instance (lifecycle.ts): its subtree compiles with the instance current. */
  function visitOwned(child: VNode, info: OwnerInfo, path: string, group: string | undefined): NativeNode[] {
    const registry = owners ??= ownersOf(currentRenderScope());
    // A new instance's setup runs in `enterOwner`: it reads the direction it inherits too.
    renderingComponent.direction = inheritedFont.textDirection;
    const instance = enterOwner(registry, child.type as Function, info, path, child.props);
    try {
      if (info.boundary) return visitBoundary(registry, instance, path, group);
      renderingComponent.path = path;
      renderingComponent.direction = inheritedFont.textDirection;
      return visit(instance.render!(child.props), path, group);
    } finally {
      exitOwner(registry, instance);
    }
  }
  /**
   * An ErrorBoundary: its children, or its fallback once they threw (what they registered undone).
   * The fallback has a place of its own: its instances and nodes are never the children's.
   */
  function visitBoundary(registry: OwnerRegistry, instance: ComponentOwner, path: string, group: string | undefined): NativeNode[] {
    const props = instance.props as ErrorBoundaryProps;
    if (instance.failure === undefined) {
      const mark = compileMark(), ownersMark = markOwners(registry);
      // The id log is read by boundaries too: it lists what the children registered.
      compiling++;
      try {
        return visit(props.children, path, group);
      } catch (error) {
        rollback(mark);
        rollbackOwners(registry, ownersMark);
        caughtWhileRendering(registry, instance, error);
      } finally {
        compiling--;
      }
    }
    const fallback = props.fallback;
    instance.fallbackOf = instance.failure;
    return visit(typeof fallback === "function" ? fallback(instance.failure!.error, instance.reset) : fallback, path + "/fallback", group);
  }
  function visitComponent(child: VNode, path: string, group: string | undefined, position: Position | undefined): NativeNode[] {
    const type = child.type as Component;
    const info = (type as unknown as Record<symbol, MemoInfo<object> | undefined>)[MEMO];
    if (info !== undefined) {
      if (info.owner !== undefined) return visitOwned(child, info.owner, path, group);
      if (memoStore) return visitMemo(memoStore, info, child.props as object, path, group, position);
    }
    renderingComponent.path = path;
    renderingComponent.direction = inheritedFont.textDirection;
    if (collecting === 0 || (type as unknown as Record<symbol, unknown>)[TEXT_SLOT] !== true) {
      return visit(type(child.props), path, group, false, info?.template ? position : undefined);
    }
    const outerOwner = textOwner;
    textOwner = child;
    try {
      return visit(type(child.props), path, group, false, info?.template ? position : undefined);
    } finally {
      textOwner = outerOwner;
    }
  }
  function visit(child: Child, path: string, group?: string, adapterNative = false, position?: Position): NativeNode[] {
    if (child == null || typeof child === "boolean") return [];
    if (Array.isArray(child)) {
      // CSS `:first-child`/`:nth-child` count element children; text runs are not elements.
      let elements = 0;
      for (let index = 0; index < child.length; index++) {
        const item = child[index];
        if (typeof item === "object" && item !== null && !Array.isArray(item) && !isSignal(item)) elements++;
      }
      let seen = 0;
      let keysSeen: Set<string> | undefined;
      /** How many copies of a repeated key's path came after the first. */
      let keyCopies: Map<string, number> | undefined;
      /** This list's automatic memo state, fetched with its first memoized item (null: not yet). */
      let listState: AutoMemoState | undefined | null = null;
      const out: NativeNode[] = [];
      let afterText = false;
      for (let index = 0; index < child.length; index++) {
        const item = child[index];
        // Signals are text pieces too (`Clicks: {count}`).
        const primitive = isPrimitive(item) || isSignal(item);
        // CSS: a contiguous run of text children (`Mark {count} as read`) is one
        // anonymous box, not one per JSX expression; later pieces joined the first.
        const joined = primitive && afterText;
        afterText = primitive;
        if (joined) continue;
        const element = !primitive && typeof item === "object" && item !== null && !Array.isArray(item);
        const key = element ? (item as VNode).key : undefined;
        let piece: Child = item;
        if (primitive) {
          let end = index + 1;
          let signalRun = !isPrimitive(item);
          for (; end < child.length; end++) {
            const next = child[end];
            if (isPrimitive(next)) continue;
            if (!isSignal(next)) break;
            signalRun = true;
          }
          if (signalRun) {
            const runPath = path + "/" + index;
            if (end === index + 1) {
              const nodes = visit(item, runPath, group);
              for (let n = 0; n < nodes.length; n++) out.push(nodes[n]!);
              continue;
            }
            // A run with a signal: one anonymous text bound to it.
            if (componentAdapters.length > 0) claimAnonymous(runPath);
            const bound = visit(Text({ id: runPath, children: child.slice(index, end) as never }), runPath, group);
            for (let n = 0; n < bound.length; n++) out.push(bound[n]!);
            continue;
          }
          let text = String(item);
          for (let next = index + 1; next < end; next++) text += String(child[next]);
          piece = text;
        }
        const at = element ? { index: seen++, count: elements } : undefined;
        let itemPath = path + "/" + (key != null ? keySegment(key) : index);
        if (key != null) {
          // React: a repeated key is a warning, not a crash. Later copies get their own id and
          // the warning is shown once per path, so a render loop does not fail every frame.
          const seenKeys = keysSeen ??= new Set();
          const size = seenKeys.size;
          if (seenKeys.add(itemPath).size === size) {
            const copies = ((keyCopies ??= new Map()).get(itemPath) ?? 0) + 1;
            keyCopies.set(itemPath, copies);
            if (!warnedDuplicateKeys.has(itemPath)) {
              warnedDuplicateKeys.add(itemPath);
              console.warn(`[tarve] Duplicate key "${String(key)}" among the children at ${path}: keys should be unique; the copies are told apart by position.`);
            }
            itemPath += "#" + copies;
          }
        }
        // Inside an item that is itself memoized, its fixed children are not memoized again: the
        // item already reuses or patches them, and an entry each (a list row's cells) multiplied
        // what a long list keeps. A keyed list inside it is (a grid's cells), and so is anything
        // in an item that keeps changing (`nestedMemo`).
        const memoized = element && autoMemoLists !== undefined && componentTrace === undefined && (collecting === 0 || nestedMemo || key != null)
          && !((item as VNode).type as unknown as Record<symbol, unknown>)[MEMO];
        if (memoized && listState === null) listState = listMemo(path);
        const nodes = memoized && listState
          ? autoMemoItem(item as VNode, itemPath, group, at, listState)
          : visit(piece, itemPath, group, false, at);
        for (let n = 0; n < nodes.length; n++) out.push(nodes[n]!);
      }
      return out;
    }
    if (typeof child === "string" || typeof child === "number") {
      // Anonymous text (a bare string child) inherits like any text node.
      if (componentAdapters.length > 0) claimAnonymous(path);
      return visit(Text({ id: path, children: String(child) }), path, group);
    }
    if (isSignal(child)) {
      // A bare signal child is anonymous text bound to it.
      if (componentAdapters.length > 0) claimAnonymous(path);
      return visit(Text({ id: path, children: child as never }), path, group);
    }
    if (child.type === Fragment || child.type === "fragment") return visit(child.props.children, path, group);
    if (!adapterNative && componentAdapters.length > 0) {
      for (const adapter of componentAdapters) {
        const adapted = adapter({ type: child.type, props: child.props, key: child.key });
        if (!adapted) continue;
        if (adapted === child) throw new Error("Component adapter returned the same VNode instance.");
        const adaptedIsNative = typeof adapted.type === "string" && kinds.has(adapted.type);
        return visit(adapted, path, group, adaptedIsNative);
      }
    }
    if (typeof child.type === "function") {
      if (componentTrace !== undefined) {
        const component = child;
        return componentTrace(child.type, child.props, path, () => visitComponent(component, path, group, position));
      }
      return visitComponent(child, path, group, position);
    }
    const isNativeVNode = adapterNative || _isNativeVNode(child);
    if (!isNativeVNode) {
      // HTML `dir` (its user-agent rule): the element's CSS `direction`, which its own style overrides.
      const dir = child.props.dir;
      if (dir !== undefined) {
        const { dir: _dir, ...rest } = child.props;
        const props = dir === "rtl" || dir === "ltr" ? { ...rest, style: { textDirection: dir, ...rest.style } } : rest;
        return visit({ ...child, props }, path, group, adapterNative, position);
      }
      intrinsicContext.form = currentForm;
      renderingComponent.direction = inheritedFont.textDirection;
      intrinsicContext.sectioned = sectioned;
      const expanded = expandIntrinsic(child, path, intrinsicContext);
      if (expanded) {
        // `inert` is global: the element an intrinsic expands to takes it.
        if (child.props.inert === true && expanded.element.props.inert === undefined) {
          expanded.element = { ...expanded.element, props: { ...expanded.element.props, inert: true } };
        }
        if (!expanded.form && !expanded.sectioning) return visit(expanded.element, path, group);
        const outerForm = currentForm, outerSectioned = sectioned;
        currentForm = expanded.form ?? currentForm;
        sectioned = innerSectioning(sectioned, expanded.sectioning);
        try {
          return visit(expanded.element, path, group);
        } finally {
          currentForm = outerForm;
          sectioned = outerSectioned;
        }
      }
    }
    const isIntrinsicDiv = child.type === "div";
    const p = isIntrinsicDiv && (child.props.onClick || child.props.onLongPress) && child.props.focusable === undefined
      // HTML: a div with a click handler is clickable but not in the tab order.
      ? { ...child.props, focusable: false }
      : child.props;
    // Only buttons and pressables receive native clicks: a div with `onClick` (or `onLongPress`) is one.
    const nativeType = isIntrinsicDiv ? (p.onClick || p.onLongPress ? "pressable" : "view") : child.type;
    if (!kinds.has(nativeType)) throw new Error(`Unknown native component: ${child.type}`);
    if (!inScene && SCENE_ENTITY_KINDS.has(nativeType)) throw new Error(`<${nativeType}> must be inside a <scene>.`);
    const id = p.id ?? path;
    if (ids.has(id)) throw new Error(`Duplicate node id: ${id}`);
    ids.add(id);
    if (compiling > 0) idLog.push(id);
    if (nativeType === "window") {
      if (windowOptions) throw new Error("This bootstrap supports one Window per app.");
      selectedTheme = chooseTheme(p.theme);
      setRenderedTheme(selectedTheme);
      const width = p.width ?? 1120, height = p.height ?? 820;
      const limit = (value: unknown, name: string, least: number, most: number): number | undefined => {
        if (value === undefined) return undefined;
        if (typeof value !== "number" || !(value >= least && value <= most)) throw new RangeError(`Window ${name} must be a number from ${least} to ${most}`);
        return value;
      };
      const maxWidth = limit(p.maxWidth, "maxWidth", 1, 32767), maxHeight = limit(p.maxHeight, "maxHeight", 1, 32767);
      // A gradient, or CSS layers over one, paints on the root over the Window's own colour (as below);
      // the bottom colour of CSS layers is the window's.
      const own = p.style?.background;
      const layers = typeof own === "string" && own.includes("gradient(") ? cssBackgroundLayers(own) ?? [own] : undefined;
      const bottom = layers ? layers.at(-1)! : own;
      const gradient = layers ? GRADIENT.test(bottom) : own?.stops !== undefined;
      // The default minimum never exceeds the requested size (a small widget stays small) or the maximum.
      windowOptions = { title: p.title ?? "Tarve", width, height,
        minWidth: p.minWidth ?? Math.min(780, width, maxWidth ?? Infinity), minHeight: p.minHeight ?? Math.min(580, height, maxHeight ?? Infinity),
        background: resolveStyleString("background", gradient ? windowColor(p.backdrop) : bottom ?? theme.colors.background, selectedTheme),
        decorations: !p.frameless, resizable: p.resizable ?? true, position: p.position ?? "center", debug,
          visible: visible && p.visible !== false };
        if (p.chrome === "none" || p.chrome === "roundSmall") windowOptions.chrome = p.chrome;
        if (darkScheme(selectedTheme.colors.background)) windowOptions.colorScheme = "dark";
        if (p.opacity !== undefined) {
          if (typeof p.opacity !== "number" || !Number.isFinite(p.opacity)) throw new RangeError("Window opacity must be a number from 0 to 1");
          if (p.opacity < 1) windowOptions.opacity = Math.max(0, p.opacity);
        }
      if (maxWidth !== undefined) {
        if (maxWidth < windowOptions.minWidth) throw new RangeError("Window maxWidth must not be below minWidth");
        windowOptions.maxWidth = maxWidth;
      }
      if (maxHeight !== undefined) {
        if (maxHeight < windowOptions.minHeight) throw new RangeError("Window maxHeight must not be below minHeight");
        windowOptions.maxHeight = maxHeight;
      }
      const aspectRatio = limit(p.aspectRatio, "aspectRatio", 0.01, 100);
      if (aspectRatio !== undefined) windowOptions.aspectRatio = aspectRatio;
      const zoom = limit(p.zoom, "zoom", 0.25, 5);
      if (zoom !== undefined && zoom !== 1) windowOptions.zoom = zoom;
      if (p.clickThrough) windowOptions.clickThrough = true;
      if (p.contentProtection) windowOptions.contentProtection = true;
      if (p.allWorkspaces) windowOptions.allWorkspaces = true;
      if (p.zoomShortcuts) windowOptions.zoomShortcuts = true;
      if (p.level && p.level !== "normal") windowOptions.level = p.level;
      if (p.maximized) windowOptions.maximized = true;
      if (p.skipTaskbar) windowOptions.skipTaskbar = true;
      if (p.activation === "never" || p.activation === "whileEditing") windowOptions.activation = p.activation;
      const backdrop = typeof p.backdrop === "object" && p.backdrop !== null ? p.backdrop : { material: p.backdrop };
      if (backdrop.material && backdrop.material !== "none") windowOptions.backdrop = backdrop.material;
      if (backdrop.keepWhenInactive) {
        if (backdrop.material !== "acrylic") throw new RangeError(`Window backdrop keepWhenInactive needs material "acrylic" (blur always stays; mica cannot)`);
        windowOptions.backdropKeepInactive = true;
      }
      if (backdrop.tint !== undefined) {
        if (!(backdrop.material === "acrylic" && backdrop.keepWhenInactive)) {
          throw new RangeError(`Window backdrop tint applies to "acrylic" with keepWhenInactive; tint "blur" with an alpha window background, and the system Mica and Acrylic choose their own`);
        }
        windowOptions.backdropTint = resolveStyleString("background", backdrop.tint, selectedTheme);
      }
      if (p.desktopWidget) {
        const { columns, rows } = p.desktopWidget;
        if (![columns, rows].every(n => Number.isInteger(n) && n >= 1 && n <= 16)) {
          throw new RangeError("desktopWidget columns and rows must be integers from 1 to 16");
        }
        Object.assign(windowOptions, { desktopWidget: { columns, rows }, decorations: false, resizable: false,
          level: p.level ?? "alwaysOnBottom", skipTaskbar: true });
      }
    }
    const hoverHandler = isIntrinsicDiv && (p.onMouseEnter || p.onMouseLeave)
      ? (entered: boolean) => {
          p.onHover?.(entered);
          if (entered) p.onMouseEnter?.();
          else p.onMouseLeave?.();
        }
      : p.onHover;
    const nodeHandlers = handlersOf(p, hoverHandler);
    if (nodeHandlers) {
      handlers.set(id, nodeHandlers);
      if (nodeHandlers.ref !== undefined) {
        anyRefs = true;
        // What its callback throws goes to the boundary around the instance it renders in.
        if (owners?.current !== undefined) nodeHandlers.refOwner = owners.current;
      }
    }
    const control = p.control ? { ...p.control } : undefined;
    const childGroup = control?.role === "radiogroup" || control?.role === "tablist" || control?.role === "navigation" || control?.role === "togglegroup"
      || control?.role === "tree" || control?.role === "grid" ? id : group;
    const semanticRoving = control && (control.role === "radio" || control.role === "tab" || control.role === "menuitem" || control.role === "toggle"
      || control.role === "treeitem" || control.role === "row" || control.role === "gridcell");
    if (control && (semanticRoving || p.rovingGroup === true)) control.group = group;
    const rovingGroup = group && (p.rovingGroup === true || semanticRoving) ? group : undefined;
    const isText = nativeType === "text" || nativeType === "button";
    const isRichLeaf = nativeType === "markdown" || nativeType === "code" || nativeType === "diff";
    if (isRichLeaf && p.children != null) throw new Error(`${nativeType} is a native leaf and cannot have children.`);
    let rawStyle: Record<string, unknown>;
    if (isIntrinsicDiv) {
      let divShorthands: Record<string, unknown> | undefined;
      for (let index = 0; index < DIV_SHORTHANDS.length; index++) {
        const key = DIV_SHORTHANDS[index]!;
        if (p[key] !== undefined) (divShorthands ??= {})[key] = p[key];
      }
      const canonical = canonicalizeIntrinsicStyle(p.style) as Record<string, unknown>;
      rawStyle = divShorthands ? { ...divShorthands, ...canonical } : canonical;
    } else rawStyle = { ...p.style };
    // Style values bound to signals: the current value now, and a binding that resolves the next ones.
    let nodeBindings: NodeBinding[] | undefined;
    let folds = false;
    for (const key in rawStyle) {
      let value = rawStyle[key];
      if (isSignal(value)) {
        // Plain data, no closure: thousands of bound nodes hold one each.
        (nodeBindings ??= []).push({ signal: value, style: { key, theme: selectedTheme, viewport: [viewportWidth(), viewportHeight()] } });
        value = rawStyle[key] = value.value;
      }
      if (!folds && foldsAt(key, value)) folds = true;
    }
    // CSS: `display: flex` lays a div's children in a row unless flex-direction says otherwise.
    if (isIntrinsicDiv && rawStyle.display === "flex" && rawStyle.direction === undefined) rawStyle.direction = "row";
    if (p.autoFocus === true && interactiveKinds.has(nativeType) && p.focusable !== false && !p.disabled) autoFocus.push(id);
    // A window's is the ring of a scroll area `navigateFocus` rests on, which styles none of its own.
    if ((interactiveKinds.has(nativeType) && p.focusable !== false) || control?.role === "otpSlot" || nativeType === "window") {
      rawStyle.focusVisible = p.style?.focus === undefined && p.style?.focusVisible === undefined
        ? defaultFocusRing()
        : {
            outlineColor: theme.colors.ring,
            ...lightTheme.focusOutline,
            ...selectedTheme.focusOutline,
            ...focusOutlineOverrides(p.style?.focus),
            ...p.style?.focusVisible,
          };
      // OTP slots mirror a hidden input's caret. Pointer focus never sets
      // focus-visible, so without a plain focus ring a clicked OTP shows no
      // active slot at all.
      if (control?.role === "otpSlot") rawStyle.focus = { ...rawStyle.focusVisible as object, ...p.style?.focus };
    }
    let folded = rawStyle;
    if (folds) {
      variants.position = position;
      variants.viewportWidth = viewportWidth();
      variants.viewportHeight = viewportHeight();
      variants.direction = inheritedFont.textDirection;
      folded = foldVariants(rawStyle, selectedTheme, variants);
      if (nodeBindings) {
        // A bound logical key lands on the side this node's direction gives it.
        for (const binding of nodeBindings) {
          if (binding.style && logicalSide(binding.style.key)) binding.style.rtl = (folded.textDirection ?? inheritedFont.textDirection) === "rtl";
        }
      }
    }
    const parentFont = inheritedFont;
    const uaMargin = p.uaMargin as { block: number; inline?: number } | undefined;
    // Equal styles under the same inherited font come out equal: nodes share one (a list's
    // rows hold a handful of styles, not one each). The window's is its own (written below), and
    // so is a style bound to signals (a flush writes the new values into it).
    const shared = uaMargin || nativeType === "window" || nodeBindings ? undefined : resolveThemeStyleShared(folded, selectedTheme);
    const fontClass = INHERITING_TEXT.has(nativeType) ? "inherit" : TEXT_KINDS.has(nativeType) ? "control" : "none";
    let finalStyles: Map<string, FinalStyle> | undefined;
    let known: FinalStyle | undefined;
    if (shared) {
      let byFont = finalStyleCache.get(shared);
      if (!byFont) finalStyleCache.set(shared, byFont = new WeakMap());
      finalStyles = byFont.get(parentFont);
      if (!finalStyles) byFont.set(parentFont, finalStyles = new Map());
      known = finalStyles.get(fontClass);
    }
    let style: NativeNode["style"];
    if (known) {
      style = known.style;
      inheritedFont = known.font;
    } else {
      style = shared ? { ...shared } : resolveThemeStyle(folded, selectedTheme);
      if (!shared) {
        // The uncached path holds the caller's own nested objects: copied, so later writes to them show.
        if (style.padding && typeof style.padding === "object") style.padding = { ...style.padding };
        if (style.margin && typeof style.margin === "object") style.margin = { ...style.margin };
      }
      inheritedFont = finishStyle(style as Record<string, unknown>, parentFont, fontClass, initialFont);
      // User-agent margins of HTML block elements (`uaMargin`: em vertically, px inline).
      if (uaMargin && style.margin === undefined) {
        const size = Number((style as Record<string, unknown>).fontSize ?? parentFont.fontSize ?? theme.font.size);
        const vertical = Math.round(uaMargin.block * size * 100) / 100;
        style.margin = { top: vertical, bottom: vertical, left: uaMargin.inline ?? 0, right: uaMargin.inline ?? 0 };
      }
      if (finalStyles) finalStyles.set(fontClass, { style, font: inheritedFont });
    }
    const imageSource = nativeType === "image" && p.src !== undefined
      ? serializeImageSource(p.src)
      : undefined;
    // Plain assignments instead of ~30 conditional object spreads per node:
    // on a 6,000-node first render the spreads alone cost ~10 ms.
    const ownFont = inheritedFont;
    const outerScene = inScene;
    if (nativeType === "scene") inScene = true;
    const outerSectioned = sectioned;
    if (sectioned === undefined && SECTIONING_ROLES.has(p.role)) sectioned = "landmark";
    let children: NativeNode[];
    try {
      // Anonymous descendants are named from the nearest node, not the root: stable ids that
      // survive the subtree moving (a scrolled list row, a reordered key). Kept short (native
      // copies each id several times): a list's items are `<id>/<index>` or `<id>/k:<key>`
      // (`keySegment`), a single child `<id>/c`.
      children = isText || isRichLeaf ? NO_CHILDREN : visit(p.children, Array.isArray(p.children) ? id : id + "/c", childGroup);
      // Most nodes are leaves: one shared, frozen empty list instead of one each.
      if (children.length === 0) children = NO_CHILDREN;
    } finally {
      inheritedFont = parentFont;
      inScene = outerScene;
      sectioned = outerSectioned;
    }
    const node: NativeNode = { id, kind: nativeType as NativeNode["kind"], style, children };
    const optional = node as unknown as Record<string, unknown>;
    // A text bound to signals: its pieces now, and a binding per signal that writes the text again.
    const parts = isText ? signalParts(p.children) : undefined;
    const textChildren = parts ? boundText(parts) : p.children;
    const layout = parts && nativeType === "text" ? { whiteSpace: String(style.whiteSpace ?? "normal"), transform: (style as Record<string, unknown>).textTransform,
      ...(p.collapseEmpty === true ? { collapse: true as const } : {}) } : undefined;
    if (parts) for (let index = 0; index < parts.length; index++) {
      const part = parts[index];
      if (isSignal(part)) (nodeBindings ??= []).push({ signal: part, text: parts, layout });
    }
    let labels: InlineLabel[] | undefined;
    if (nativeType === "text") {
      let objects: InlineObjects | undefined;
      const inline = compileInline(textChildren, String(style.whiteSpace ?? "normal"), style as Record<string, unknown>,
        () => inlineContext(id, style as Record<string, unknown>, labels = [], objects = { nodes: [], font: ownFont, group: childGroup }));
      node.text = inline.text;
      // Its controls (phrasing content): children it lays out in its lines.
      if (objects?.nodes.length) node.children = objects.nodes;
      // An anonymous block of no text has no line box (CSS): it takes no space.
      if (layout?.collapse) node.style = { ...style, display: node.text === "" ? "none" : "flex" };
      // Signals among phrasing elements: a binding per signal that lays the text and runs out again.
      if (inline.bound) for (const signal of inline.bound.signals) (nodeBindings ??= []).push({ signal, inline: inline.bound });
      if (inline.runs.length) node.runs = inline.runs;
      else if (collecting > 0 && !parts && !inline.bound && !inline.objects && !labels?.length && textOwner !== undefined && textOwner.props.children === p.children) {
        // A plain text from a text component's own children: a slot its item can patch.
        slotOwners.push(textOwner); slotNodes.push(node);
        textOwner = undefined;
      }
    } else if (isText) node.text = textContent(textChildren);
    if (nativeType === "textarea" && p.richText !== undefined) {
      // A rich text area: its value styled by phrasing children, as runs over the value's text.
      const inline = compileInline(p.richText, "pre-wrap", style as Record<string, unknown>, () => inlineContext(id, style as Record<string, unknown>));
      if (inline.runs.length) node.runs = inline.runs;
    }
    if (nativeType === "code") node.text = p.code;
    if (nativeType === "markdown" || nativeType === "diff") node.source = p.source;
    if (p.language !== undefined) node.language = p.language;
    if (p.path !== undefined) node.path = p.path;
    if (p.dropTarget === undefined && (p.onDrop || p.onDragEnter || p.onDragLeave)) node.dropTarget = true;
    if (p.fileDropTarget === undefined && (p.onFileDrop || p.onFileDragEnter || p.onFileDragLeave)) node.fileDropTarget = true;
    if (p.onSize) node.reportSize = true;
    if (p.onLongPress) node.longPress = true;
    if (p.onPinch) node.pinch = true;
    if (p.onPointerMove || p.onPointerLeave) node.reportPointer = true;
    if (nodeHandlers) markEventFlags(node, nodeHandlers);
    // `focusable` on a node that is no control (a surface, a view): it takes keyboard focus, keys reach
    // the app, and Enter/Space are no clicks. A text client takes it too.
    if ((p.focusable === true || p.textClient !== undefined) && FOCUS_TARGET_KINDS.has(nativeType)) {
      node.focusTarget = true;
      if (p.autoFocus === true && !p.disabled) autoFocus.push(id);
    }
    if (p.onKeyDown && (nativeType === "input" || nativeType === "textarea" || node.focusTarget)) node.reportKeys = true;
    if (p.keepFocus === true) node.keepFocus = true;
    if (p.showLineNumbers !== undefined) node.showLineNumbers = p.showLineNumbers;
    if (p.wordDiff !== undefined) node.wordDiff = p.wordDiff;
    if (p.collapsedPaths !== undefined) node.collapsedPaths = [...p.collapsedPaths];
    if (p.maxLines !== undefined) node.maxLines = p.maxLines;
    if (p.highlight !== undefined) node.highlight = p.highlight;
    if (isRichLeaf) node.syntaxTheme = { ...selectedTheme.syntax, ...p.syntaxTheme };
    if (p.oldText !== undefined) node.oldText = p.oldText;
    if (p.newText !== undefined) node.newText = p.newText;
    if (p.svg !== undefined) node.svg = p.svg;
    if (nativeType === "canvas" && p.canvas !== undefined) node.canvas = p.canvas;
    if (control) {
      if (isSignal(control.value)) {
        const signal = control.value as Signal<unknown>;
        (nodeBindings ??= []).push({ signal, control: "value" });
        control.value = boundControlValue(signal.value, control);
      }
      // A label of a signal or of pieces holding signals (`Step {n}`): its text now, and a binding per signal.
      const labelParts = signalParts(control.label);
      if (labelParts) {
        for (let index = 0; index < labelParts.length; index++) {
          const part = labelParts[index];
          if (isSignal(part)) (nodeBindings ??= []).push({ signal: part, control: "label", label: labelParts });
        }
        control.label = boundLabel(labelParts);
      }
      node.control = control;
    }
    // CSS object-fit: a video keeps its ratio inside its box by default.
    if (nativeType === "video") node.fit = p.fit ?? "contain";
    if (SCENE_KINDS.has(nativeType)) compileSceneNode(node, p);
    if (imageSource && "path" in imageSource) {
      node.src = nativeAssetPath(imageSource.path);
      node.fit = p.fit ?? "cover";
    } else if (imageSource) {
      node.image = imageSource.image;
      node.fit = p.fit ?? "cover";
    }
    // Props has a few keys; NODE_KEYS has dozens.
    for (const key in p) {
      const target = NODE_KEYS.get(key);
      if (target === undefined) continue;
      const value = p[key];
      if (target === key) { if (value !== undefined) optional[key] = value; }
      else if (target === ARIA) { if (value !== undefined) setAria(node, key, value); }
      else if (target === TEXT_CLIENT) { if (value !== undefined) optional[key] = nativeTextClient(value); }
      else if (target === SURFACE_FLAG) { if (value === true && nativeType === "surface") optional[key] = true; }
      else if (value && p[target] === undefined) optional[target] = true;
    }
    if (p.submitOnEnter !== undefined) node.submitOnEnter = p.submitOnEnter === true;
    if (p.readOnly !== undefined) node.readOnly = p.readOnly === true;
    if (rovingGroup) node.rovingGroup = rovingGroup;
    if (nativeType === "window" && p.onCloseRequest !== undefined) node.closeIntercept = true;
    if (p.motionFrom !== undefined) {
      node.motionFrom = typeof p.motionFrom.transform === "string"
        ? { ...p.motionFrom, transform: parseTransform(p.motionFrom.transform) }
        : { ...p.motionFrom };
    }
    if (p.motionWait !== undefined) {
      p.motionWait.heard = true;
      node.motionWait = { key: p.motionWait.key, properties: p.motionWait.properties };
    }
    if (nativeType === "input" || nativeType === "textarea") { labelableTargets.set(id, id); labelActivations.set(id, "focus"); }
    if (nodeBindings) bindings.set(id, nodeBindings);
    // A node of a reused memo entry is in `nodes` only: a repeat of its id leaves the size unchanged.
    const size = nodes.size;
    if (nodes.set(id, node).size === size) throw new Error(`Duplicate node id: ${id}`);
    if (nativeType === "input" || nativeType === "textarea") fields.push(id);
    else if (nativeType === "titlebar") titleBars++;
    if (!labels?.length) return [node];
    // A `<label htmlFor>` among phrasing is a run of this text; its control is labelled by a node
    // beside it that takes no space and holds the label's text as its name.
    const out = [node];
    for (const label of labels) {
      intrinsicContext.label(label.htmlFor, label.id);
      const name = textOf(label.children as Child);
      const hidden = visit(View({ id: label.id, control: { role: "label", label: name || undefined }, style: { display: "none" } } as never), label.id, group);
      for (let index = 0; index < hidden.length; index++) out.push(hidden[index]!);
    }
    return out;
  }
  // A render (`app.flush()` inside an effect) never makes what it reads a dependency of an effect.
  const roots = untrack(() => withRenderScope(renderScope, () => {
    noteCompiledNodes(nodes);
    owners = beginOwners(currentRenderScope());
    return visit(element, "root");
  }));
  if (memoStore) retireMemos(renderScope!, memoStore, epoch, memoOrder.length);
  if (unstored && renderScope) {
    // Kept only while their items are rendered.
    for (const path of unstored) if (!unstoredSeen?.has(path)) unstored.delete(path);
    unstoredItems.set(renderScope, unstored);
  }
  if (autoMemoLists) {
    for (const [path, state] of autoMemoLists) {
      if (state.epoch !== epoch) autoMemoLists.delete(path);
      else if (state.on && state.tries >= 64 && state.misses * 2 > state.tries) state.off = AUTO_MEMO_BACKOFF;
    }
  }
  for (const [targetId, labelIds] of labelAssociations) {
    let nativeTargetId = labelableTargets.get(targetId);
    const lazyTarget = nativeTargetId ? undefined : labelControls.get(targetId)?.[0] ?? (isButtonNode(nodes.get(targetId)) ? targetId : undefined);
    if (lazyTarget !== undefined) {
      // Buttons are found here and controls kept with their memo, instead of registered as
      // labelables: a registered labelable keeps its memo from being reused, and most have no
      // label. A labelled one's memo compiles again next time, so the relation is set on a node
      // of this compile, never on a reused one.
      nativeTargetId = lazyTarget;
      if (renderScope) invalidateMemos(renderScope, lazyTarget);
      if (!ids.has(lazyTarget)) continue;
    }
    if (!nativeTargetId) throw new Error(`label htmlFor references unknown or unsupported target: ${targetId}`);
    const target = nodes.get(nativeTargetId);
    if (!target) throw new Error(`label htmlFor target did not compile: ${targetId}`);
    target.labelledBy = [...new Set([...(target.labelledBy ?? []), ...labelIds])];
  }
  if (roots.length !== 1 || roots[0].kind !== "window" || !windowOptions) throw new Error("render() requires one Window root.");
  // A gradient on the window paints over its own colour, as one on the root over the canvas in
  // Chrome: native clears the window with the root's colour, which so follows the props.
  const rootStyle = roots[0].style;
  const base = rootStyle.background;
  if (base && typeof base === "object") {
    const own = resolveStyleString("background", windowColor(windowOptions.backdrop), selectedTheme);
    const above = rootStyle.backgroundLayers ?? [];
    rootStyle.backgroundLayers = [...above, base];
    rootStyle.background = own;
    // A state's background takes the gradient's place, as on a div (an empty list hides it); the
    // state objects may be shared by cached styles.
    for (const key of STATE_KEYS) {
      const state = rootStyle[key];
      if (!state || (state.background === undefined && state.backgroundLayers === undefined)) continue;
      const fill = state.background ?? base;
      rootStyle[key] = {
        ...state,
        backgroundLayers: [...(state.backgroundLayers ?? above), ...(typeof fill === "object" ? [fill] : [])],
        ...(typeof state.background === "object" ? { background: own } : {}),
      };
    }
  }
  if (titleBars > 1) throw new Error("Window can contain only one TitleBar.");
  if (titleBars === 1) {
    windowOptions.decorations = false;
    roots[0].style.borderWidth ??= 1;
    // A window painted darker or lighter than its theme (a dark app on the
    // default light theme) gets a hairline that reads on its own background.
    roots[0].style.borderColor ??= windowBorder(String(roots[0].style.background ?? ""), selectedTheme);
    roots[0].style.radius ??= theme.radius.md;
  } else if (!windowOptions.decorations) {
    // Frameless without a TitleBar (a desktop widget): the system edge still
    // draws, in a colour that suits the window instead of the light default.
    roots[0].style.borderColor ??= windowBorder(String(roots[0].style.background ?? ""), selectedTheme);
  }
  // The root reports its size so the app can re-render when the window crosses a breakpoint.
  if (usesViewport) roots[0].reportSize = true;
  setViewportHook(outerViewportHook);
  let refs: Map<string, Handlers> | undefined;
  if (anyRefs) for (const [id, nodeHandlers] of handlers) if (nodeHandlers.ref !== undefined) (refs ??= new Map()).set(id, nodeHandlers);
  return { document: { version: PROTOCOL_VERSION, renderer, window: windowOptions, root: roots[0] }, handlers, nodes, fields, media, usesViewport, ...bindings.size ? { bindings } : {}, ...autoFocus.length ? { autoFocus } : {}, ...refs ? { refs } : {} };
}
