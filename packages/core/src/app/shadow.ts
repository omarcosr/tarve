import type { NativeCommand, NativeNode, TreeMutation, WindowOptions } from "../protocol";
import { diffTreeMutations, type CompiledTree } from "../reconciler";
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
  const mutations = diffTreeMutations(previous, next, carried, undefined, previous.edits);
  return mutations === null ? { type: "update", root: next.document.root } : commandOf(mutations);
}

/**
 * `reconciliationCommand`, with the nodes whose text alone changed (a list rendered again with
 * new labels) split off as the `setNodes` op signals use: no node or style per text, and
 * native sets each text in place. Sent before `command`.
 */
export function reconciliationCommands(previous: ShadowTree, next: CompiledTree): { command: NativeCommand | undefined; texts: NodeSetsCommand | undefined } {
  const collected = { ids: [] as string[], texts: [] as string[] };
  const mutations = diffTreeMutations(previous, next, carried, collected, previous.edits);
  if (mutations === null) return { command: { type: "update", root: next.document.root }, texts: undefined };
  let texts: NodeSetsCommand | undefined;
  for (let index = 0; index < collected.ids.length; index++) (texts ??= new NodeSetsCommand()).add(collected.ids[index]!, undefined, collected.texts[index]);
  return { command: commandOf(mutations), texts };
}

const carried = (old: NativeNode, node: NativeNode): boolean => carriedFrom.get(old) === node;

function commandOf(mutations: TreeMutation[]): NativeCommand | undefined {
  if (mutations.length === 0) return undefined;
  if (mutations.every(mutation => mutation.type === "patch")) {
    return { type: "patch", nodes: mutations.map(mutation => mutation.node) };
  }
  return { type: "mutate", mutations };
}

/** The window options a render changed that native takes as commands (it set them at creation). */
export function windowOptionCommands(previous: WindowOptions, next: WindowOptions): NativeCommand[] {
  const commands: NativeCommand[] = [];
  if ((previous.level ?? "normal") !== (next.level ?? "normal")) commands.push({ type: "windowLevel", level: next.level ?? "normal" });
  if ((previous.opacity ?? 1) !== (next.opacity ?? 1)) commands.push({ type: "windowOpacity", opacity: next.opacity ?? 1 });
  if (previous.title !== next.title) commands.push({ type: "windowTitle", title: next.title });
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
