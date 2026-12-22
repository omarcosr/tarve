import type { NativeNode, TreeMutation } from "../protocol";
import type { CompiledTree } from "../reconciler";
import { NativeBytes } from "../bridge/bytes";

/** Structural equality of plain data (styles, controls, memo props). */
// Plain loops: this runs for every style of every node on each update, where
// `every` and its closures cost about a third of the diff.
export function sameValue(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (!a || !b || typeof a !== "object" || typeof b !== "object") return false;
  const leftArray = Array.isArray(a), rightArray = Array.isArray(b);
  if (leftArray || rightArray) {
    if (!leftArray || !rightArray || a.length !== (b as unknown[]).length) return false;
    for (let index = 0; index < a.length; index++) {
      const left = a[index], right = (b as unknown[])[index];
      if (left !== right && !sameValue(left, right)) return false;
    }
    return true;
  }
  const left = a as Record<string, unknown>;
  const right = b as Record<string, unknown>;
  const keys = Object.keys(left);
  if (keys.length !== Object.keys(right).length) return false;
  for (let index = 0; index < keys.length; index++) {
    const key = keys[index]!;
    // Inline identity check: most leaves are equal primitives, and a call per leaf is costly on QuickJS.
    const leftValue = left[key], rightValue = right[key];
    if (leftValue !== rightValue && !sameValue(leftValue, rightValue)) return false;
  }
  return true;
}
function sameFields(a: object, b: object): boolean {
  return sameValue(a, b);
}
function sameStyle(a: NativeNode["style"], b: NativeNode["style"]): boolean {
  return sameValue(a, b);
}
/** Two image payloads of the same bytes: a new source object of the pixels already shown. */
function sameBytes(a: unknown, b: unknown): boolean {
  return a instanceof NativeBytes && b instanceof NativeBytes && a.equals(b);
}
export function sameCanvas(a: NativeNode["canvas"], b: NativeNode["canvas"]): boolean {
  if (!a || !b) return false;
  if (a.list !== b.list && !sameBytes(a.list, b.list)) return false;
  const left = a.images ?? [], right = b.images ?? [];
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index++) {
    const p = left[index]!, q = right[index]!;
    if (p === q) continue;
    if ("path" in p || "path" in q) {
      if (!("path" in p && "path" in q && p.path === q.path)) return false;
    } else if ("canvas" in p || "canvas" in q) {
      if (!("canvas" in p && "canvas" in q && p.canvas === q.canvas)) return false;
    } else if (!("image" in p && "image" in q)) {
      // Pixels by handle (an OffscreenCanvas, an ImageBitmap) are the same only as the same object.
      return false;
    } else if (p.image.key !== q.image.key || p.image.kind !== q.image.kind || (p.image.data !== q.image.data && !sameBytes(p.image.data, q.image.data))) {
      return false;
    }
  }
  return true;
}

function sameChildren(a: NativeNode, b: NativeNode): boolean {
  const left = a.children, right = b.children;
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index++) if (left[index]!.id !== right[index]!.id) return false;
  return true;
}

/** A text field's keyboard hints, `reportSelection` and `reportPaste`, which only text fields carry. */
function textFieldHintsChanged(old: NativeNode, node: NativeNode): boolean {
  return old.inputMode !== node.inputMode || old.enterKeyHint !== node.enterKeyHint || old.autoCapitalize !== node.autoCapitalize
    || old.autoCorrect !== node.autoCorrect || old.spellCheck !== node.spellCheck || old.reportSelection !== node.reportSelection
    || old.reportPaste !== node.reportPaste;
}

// Object-valued properties are compared deeply only when not the same reference: on
// QuickJS a call per property costs more than the identity check that usually settles it.
function nodePropertiesChanged(old: NativeNode, node: NativeNode, nativeEdit = false): boolean {
  return old.text !== node.text || old.source !== node.source || old.language !== node.language || old.path !== node.path
    || old.showLineNumbers !== node.showLineNumbers || (old.syntaxTheme !== node.syntaxTheme && !sameValue(old.syntaxTheme, node.syntaxTheme))
    || old.wordDiff !== node.wordDiff || (old.collapsedPaths !== node.collapsedPaths && !sameValue(old.collapsedPaths, node.collapsedPaths)) || old.maxLines !== node.maxLines
    || old.oldText !== node.oldText || old.newText !== node.newText
    // Styled runs: the same text bolded, or a rich text area's formatting.
    || (old.runs !== node.runs && !sameValue(old.runs, node.runs))
    || old.src !== node.src || old.fit !== node.fit || old.paused !== node.paused || old.frames !== node.frames || (old.svg !== node.svg && !sameValue(old.svg, node.svg))
    // A canvas drawn again: the same list and images send nothing.
    || (old.canvas !== node.canvas && !sameCanvas(old.canvas, node.canvas))
    // Image bytes: base64 compares by value; a payload (one per source object) by identity, or by its bytes.
    || old.image?.key !== node.image?.key || old.image?.kind !== node.image?.kind || (old.image?.data !== node.image?.data && !sameBytes(old.image?.data, node.image?.data))
    // An omitted value leaves an uncontrolled field's native text in place.
    || (old.value !== node.value && (!nativeEdit || node.value !== undefined || (node.kind !== "input" && node.kind !== "textarea")))
    || old.placeholder !== node.placeholder || old.inputType !== node.inputType || old.submitOnEnter !== node.submitOnEnter || old.readOnly !== node.readOnly || old.maxLength !== node.maxLength || old.scrollSpeed !== node.scrollSpeed || old.scrollOrientation !== node.scrollOrientation || old.followTail !== node.followTail || (old.virtualList !== node.virtualList && !sameValue(old.virtualList, node.virtualList)) || old.disabled !== node.disabled
    || old.modal !== node.modal || old.rovingGroup !== node.rovingGroup || old.portal !== node.portal || old.dismissOnOutside !== node.dismissOnOutside || (old.labelledBy !== node.labelledBy && !sameValue(old.labelledBy, node.labelledBy)) || old.closeIntercept !== node.closeIntercept || old.focusable !== node.focusable
    || old.dragRegion !== node.dragRegion || old.draggable !== node.draggable || old.dropTarget !== node.dropTarget || old.fileDropTarget !== node.fileDropTarget || old.reportSize !== node.reportSize || old.longPress !== node.longPress || old.pinch !== node.pinch || old.reportPointer !== node.reportPointer || old.reportLoad !== node.reportLoad || old.pointerHandlers !== node.pointerHandlers || old.keepFocus !== node.keepFocus || old.focusTarget !== node.focusTarget || old.reportKeys !== node.reportKeys || old.inert !== node.inert || old.disableAutoDimming !== node.disableAutoDimming || old.reportFocusWithin !== node.reportFocusWithin || old.reportTypeAhead !== node.reportTypeAhead || old.dataDropTarget !== node.dataDropTarget || old.dropEffect !== node.dropEffect || old.layout !== node.layout || old.windowAction !== node.windowAction || (old.motionFrom !== node.motionFrom && !sameValue(old.motionFrom, node.motionFrom))
    || (old.motionWait !== node.motionWait && !sameValue(old.motionWait, node.motionWait))
    || (old.highlight !== node.highlight && !sameValue(old.highlight, node.highlight))
    || ((node.kind === "input" || node.kind === "textarea") && textFieldHintsChanged(old, node))
    || (old.scene3d !== node.scene3d && !sameValue(old.scene3d, node.scene3d))
    || (old.control !== node.control && !sameFields(old.control ?? {}, node.control ?? {}))
    || (old.aria !== node.aria && !sameValue(old.aria, node.aria))
    || (old.textClient !== node.textClient && !sameValue(old.textClient, node.textClient))
    || (old.style !== node.style && !sameStyle(old.style, node.style));
}

/**
 * Two text nodes that differ in their text alone (the reconciler's patched texts share every
 * other field with the node before): native can set the text in place.
 */
export function textOnly(old: NativeNode, node: NativeNode): boolean {
  if (old.kind !== "text" || node.kind !== "text" || node.runs !== undefined || typeof node.text !== "string"
    || node.children.length !== 0 || old.children.length !== 0) return false;
  const a = old as unknown as Record<string, unknown>, b = node as unknown as Record<string, unknown>;
  let keys = 0;
  for (const key in b) {
    keys++;
    if (key !== "text" && key !== "children" && b[key] !== a[key]) return false;
  }
  // Same key count: no field `a` has that `b` lacks.
  for (const key in a) if (key !== "") keys--;
  return keys === 0;
}

/**
 * Every field but the children the same value (a row copy `{ ...old, children }`): no property
 * changed. A key `a` holds as undefined counts only when `a` has it, so the key sets match.
 */
function sameFieldsButChildren(a: NativeNode, b: NativeNode): boolean {
  if (a.style !== b.style) return false;
  const left = a as unknown as Record<string, unknown>, right = b as unknown as Record<string, unknown>;
  let keys = 0;
  for (const key in right) {
    keys++;
    if (key === "children") continue;
    const value = right[key];
    if (value !== left[key] || (value === undefined && !(key in left))) return false;
  }
  for (const key in left) if (key !== "") keys--;
  return keys === 0;
}

/** A node without its children; a leaf is one already (compiled nodes are never written once made). */
export function flatNode(node: NativeNode): NativeNode {
  return node.children.length === 0 ? node : { ...node, children: [] };
}

/** null requests a structural replacement; an empty list means no native work is needed. */
export function diffTrees(previous: CompiledTree, next: CompiledTree): NativeNode[] | null {
  if (previous.nodes.size !== next.nodes.size || previous.document.root.id !== next.document.root.id) return null;
  const changed: NativeNode[] = [];
  for (const [id, node] of next.nodes) {
    const old = previous.nodes.get(id);
    if (!old || old.kind !== node.kind || !sameChildren(old, node)) return null;
    if (nodePropertiesChanged(old, node)) changed.push(flatNode(node));
  }
  return changed;
}

/** A mutation batch by kind, the patches as their nodes: `treeMutations` joins them in order. */
export interface TreeDiff {
  creates: TreeMutation[];
  patches: NativeNode[];
  children: TreeMutation[];
  removes: TreeMutation[];
}

/** Takes the nodes whose text alone changed (`textOnly`) instead of their patches. */
export interface TextSink {
  text(id: string, text: string): void;
}

/** The batch's mutations: creates, patches, children lists, removes. */
export function treeMutations(diff: TreeDiff): TreeMutation[] {
  const mutations = diff.creates.slice();
  const { patches, children, removes } = diff;
  for (let index = 0; index < patches.length; index++) mutations.push({ type: "patch", node: patches[index]! });
  for (let index = 0; index < children.length; index++) mutations.push(children[index]!);
  for (let index = 0; index < removes.length; index++) mutations.push(removes[index]!);
  return mutations;
}

/**
 * Computes one atomic retained-tree mutation batch. A null result is reserved for
 * identity-incompatible replacements (root ID or an existing keyed node kind changed).
 * `unchanged`: whether a native edit still stands for the compiled node (asked of edits only).
 */
export function diffTreeMutations(
  previous: Pick<CompiledTree, "document" | "nodes">, next: CompiledTree,
  unchanged?: (old: NativeNode, node: NativeNode) => boolean,
  /** Collects nodes whose text alone changed (`textOnly`) instead of patching them. */
  texts?: { ids: string[]; texts: string[] },
  edited?: ReadonlyMap<string, NativeNode>,
): TreeMutation[] | null {
  const sink = texts && { text(id: string, text: string) { texts.ids.push(id); texts.texts.push(text); } };
  const diff = diffTree(previous, next, unchanged, sink, edited);
  return diff === null ? null : treeMutations(diff);
}

/** `compare`: the kind changed, the node was compared, or compared with the same children ids. */
const KIND_CHANGED = 0, COMPARED = 1, SAME_CHILD_IDS = 2;

/**
 * `diffTreeMutations` by kind. Walks the tree from the root and stops at a node object both
 * sides share: compiled nodes are never written once made, so the whole subtree under it is the
 * same (a memoized row costs one lookup, not one per node). A node map holds the objects its
 * tree's children lists do. Native edits override individual entries in the previous node index
 * and are also compared when the walk skips their reused ancestors.
 */
export function diffTree(
  previous: Pick<CompiledTree, "document" | "nodes">, next: CompiledTree,
  unchanged?: (old: NativeNode, node: NativeNode) => boolean,
  texts?: TextSink,
  edited?: ReadonlyMap<string, NativeNode>,
): TreeDiff | null {
  if (previous.document.root.id !== next.document.root.id) return null;

  const creates: TreeMutation[] = [];
  const patches: NativeNode[] = [];
  const children: TreeMutation[] = [];
  const removes: TreeMutation[] = [];
  const before = previous.nodes, after = next.nodes;
  const edits = edited?.size ? edited : undefined;
  const compared = edits ? new Set<string>() : undefined;
  let incompatible = false;

  /** Compares one node present on both sides. */
  const compare = (id: string, node: NativeNode, old: NativeNode, nativeEdit: boolean): number => {
    // The same compiled node (a memoized subtree, or a shadow sharing it): nothing changed.
    if (old === node || (nativeEdit && unchanged !== undefined && unchanged(old, node))) return COMPARED;
    if (old.kind !== node.kind) return KIND_CHANGED;
    if (texts !== undefined && old.text !== node.text && textOnly(old, node)) {
      texts.text(id, node.text as string);
      return COMPARED;
    }
    if (!sameFieldsButChildren(old, node) && nodePropertiesChanged(old, node, nativeEdit)) patches.push(flatNode(node));
    if (sameChildren(old, node)) return SAME_CHILD_IDS;
    children.push({ type: "children", id, children: node.children.map(child => child.id) });
    return COMPARED;
  };
  /**
   * A node `before` lacks: true when it and all below it are new, for the caller's create to carry
   * whole. Otherwise (a child moved here) it goes as a flat create with its children list, each
   * new child under it carried by a create of its own and each moved one walked.
   */
  const created = (node: NativeNode): boolean => {
    const list = node.children;
    // Children up to `partial` are new with all below them; past it, `whole` says which are.
    let partial = -1;
    let whole: boolean[] | undefined;
    for (let index = 0; index < list.length; index++) {
      const child = list[index]!;
      const fresh = !before.has(child.id) && created(child);
      if (!fresh && partial < 0) partial = index;
      if (partial >= 0) (whole ??= [])[index] = fresh;
    }
    if (partial < 0) return true;
    creates.push({ type: "create", node: flatNode(node) });
    children.push({ type: "children", id: node.id, children: list.map(child => child.id) });
    for (let index = 0; index < list.length; index++) {
      const child = list[index]!;
      if (index < partial || whole![index]) creates.push({ type: "create", node: child });
      else if (before.has(child.id)) walk(child);
    }
    return false;
  };
  const walk = (node: NativeNode): void => {
    const id = node.id;
    const edit = edits?.get(id);
    const old = edit ?? before.get(id);
    if (!old) {
      if (created(node)) creates.push({ type: "create", node });
      return;
    }
    if (old === node) return;
    if (edit) compared!.add(id);
    const result = compare(id, node, old, edit !== undefined);
    if (result === KIND_CHANGED) { incompatible = true; return; }
    const oldList = old.children, list = node.children;
    // The same children list holds the same child nodes: nothing below changed.
    if (oldList === list) return;
    // A removed node takes all below it but the nodes a children list of the batch moves elsewhere.
    if (result !== SAME_CHILD_IDS) {
      for (let index = 0; index < oldList.length; index++) if (!after.has(oldList[index]!.id)) removes.push({ type: "remove", id: oldList[index]!.id });
    }
    for (let index = 0; index < list.length && !incompatible; index++) {
      const child = list[index]!;
      // The node `before` holds too (its own native edit aside): nothing at or below it changed.
      if (child === oldList[index] && (edits === undefined || !edits.has(child.id))) continue;
      walk(child);
    }
  };
  walk(after.get(next.document.root.id)!);
  if (incompatible) return null;
  if (edits) {
    for (const [id, old] of edits) {
      if (compared!.has(id)) continue;
      const node = after.get(id);
      if (node && compare(id, node, old, true) === KIND_CHANGED) return null;
    }
  }

  return { creates, patches, children, removes };
}
