import type { NativeCommand, NativeNode, WindowOptions } from "../protocol";
import type { CompiledTree } from "../reconciler";
import { diffTree, treeMutations, type TextSink, type TreeDiff } from "../reconciler/diff";
import { NodeSetsCommand } from "./node-sets";

/** The committed tree plus the individual node values changed by native input. */
export interface ShadowTree extends Pick<CompiledTree, "document" | "nodes"> {
  edits?: Map<string, NativeNode>;
}

export function shadowNode(shadow: ShadowTree, id: string): NativeNode | undefined {
  return shadow.edits?.get(id) ?? shadow.nodes.get(id);
}
/** The compiled node a carried-value copy stands for: while that node is reused (memo), nothing changed. */
const carriedFrom = new WeakMap<NativeNode, NativeNode>();

/** A native edit (typing, a slider drag) changed a node: the shadow now holds that value. */
export function editShadowNode(shadow: ShadowTree, id: string, changes: Pick<NativeNode, "value"> | Pick<NativeNode, "control">): void {
  const node = shadowNode(shadow, id);
  if (!node) return;
  (shadow.edits ??= new Map()).set(id, { ...node, ...changes });
}

export function nativeShadow(tree: CompiledTree, previous?: ShadowTree): ShadowTree {
  const shadow: ShadowTree = { document: tree.document, nodes: tree.nodes };
  if (!previous) return shadow;
  const carry = (id: string, node: NativeNode) => {
    // An uncontrolled field (no `value` prop) keeps the text native has.
    if ((node.kind === "input" || node.kind === "textarea") && node.value === undefined) {
      const old = shadowNode(previous, id);
      if (old?.kind === node.kind && old.value !== undefined) {
        const carried = { ...node, value: old.value };
        carriedFrom.set(carried, node);
        (shadow.edits ??= new Map()).set(id, carried);
      }
    }
  };
  if (tree.fields) for (const id of tree.fields) carry(id, tree.nodes.get(id)!);
  else for (const [id, node] of tree.nodes) carry(id, node);
  return shadow;
}

/** The smallest native command that turns `previous` into `next`; undefined when nothing changed. */
export function reconciliationCommand(previous: ShadowTree, next: CompiledTree): NativeCommand | undefined {
  const diff = diffTree(previous, next, carried, undefined, previous.edits);
  return diff === null ? { type: "update", root: next.document.root } : commandOf(diff);
}

/** The `setNodes` of the texts a diff sets in place, made at the first one. */
class TextSets implements TextSink {
  command: NodeSetsCommand | undefined;
  text(id: string, text: string): void {
    (this.command ??= new NodeSetsCommand()).add(id, undefined, text);
  }
}

/**
 * `reconciliationCommand`, with the nodes whose text alone changed (a list rendered again with
 * new labels) split off as the `setNodes` op signals use: no node or style per text, and
 * native sets each text in place. Sent before `command`.
 */
export function reconciliationCommands(previous: ShadowTree, next: CompiledTree): { command: NativeCommand | undefined; texts: NodeSetsCommand | undefined } {
  const texts = new TextSets();
  const diff = diffTree(previous, next, carried, texts, previous.edits);
  if (diff === null) return { command: { type: "update", root: next.document.root }, texts: undefined };
  return { command: commandOf(diff), texts: texts.command };
}

const carried = (old: NativeNode, node: NativeNode): boolean => carriedFrom.get(old) === node;

function commandOf(diff: TreeDiff): NativeCommand | undefined {
  if (diff.creates.length === 0 && diff.children.length === 0 && diff.removes.length === 0) {
    return diff.patches.length === 0 ? undefined : { type: "patch", nodes: diff.patches };
  }
  return { type: "mutate", mutations: treeMutations(diff) };
}

/** The window options a render changed that native takes as commands (it set them at creation). */
export function windowOptionCommands(previous: WindowOptions, next: WindowOptions): NativeCommand[] {
  const commands: NativeCommand[] = [];
  if ((previous.level ?? "normal") !== (next.level ?? "normal")) commands.push({ type: "windowLevel", level: next.level ?? "normal" });
  if ((previous.opacity ?? 1) !== (next.opacity ?? 1)) commands.push({ type: "windowOpacity", opacity: next.opacity ?? 1 });
  if ((previous.colorScheme ?? "light") !== (next.colorScheme ?? "light")) commands.push({ type: "windowColorScheme", colorScheme: next.colorScheme ?? "light" });
  if (previous.title !== next.title) commands.push({ type: "windowTitle", title: next.title });
  if (previous.maxWidth !== next.maxWidth || previous.maxHeight !== next.maxHeight || previous.aspectRatio !== next.aspectRatio) {
    commands.push({
      type: "windowLimits",
      ...(next.maxWidth !== undefined ? { maxWidth: next.maxWidth } : {}),
      ...(next.maxHeight !== undefined ? { maxHeight: next.maxHeight } : {}),
      ...(next.aspectRatio !== undefined ? { aspectRatio: next.aspectRatio } : {}),
    });
  }
  if (!!previous.clickThrough !== !!next.clickThrough || !!previous.contentProtection !== !!next.contentProtection
    || !!previous.allWorkspaces !== !!next.allWorkspaces || !!previous.zoomShortcuts !== !!next.zoomShortcuts) {
    commands.push({
      type: "windowFeatures", clickThrough: !!next.clickThrough, contentProtection: !!next.contentProtection,
      allWorkspaces: !!next.allWorkspaces, zoomShortcuts: !!next.zoomShortcuts,
    });
  }
  if ((previous.zoom ?? 1) !== (next.zoom ?? 1)) commands.push({ type: "windowZoom", zoom: next.zoom ?? 1 });
  if ((previous.backdrop ?? "none") !== (next.backdrop ?? "none") || previous.backdropTint !== next.backdropTint
    || !!previous.backdropKeepInactive !== !!next.backdropKeepInactive) {
    commands.push({
      type: "windowBackdrop", backdrop: next.backdrop ?? "none",
      ...(next.backdropTint !== undefined ? { tint: next.backdropTint } : {}),
      ...(next.backdropKeepInactive ? { keepInactive: true } : {}),
    });
  }
  return commands;
}
