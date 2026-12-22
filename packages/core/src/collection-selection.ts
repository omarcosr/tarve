import type { ElementPointerEvent } from "./jsx-runtime";
import { scopedState } from "./render-scope";

/**
 * How a press or key changes a multiselectable collection's selection, as native list, tree and
 * grid controls do: the item alone (`replace`), the item in or out (`toggle`), the items from the
 * anchor to it instead of the selection (`extend`) or besides it (`add`), every item (`all`).
 */
export type SelectionGesture = "replace" | "toggle" | "extend" | "add" | "all";

/** A click's gesture: Shift extends from the anchor, Ctrl/Cmd toggles (both add the range); a plain click selects the item alone. */
export function clickGesture(event: ElementPointerEvent | undefined): SelectionGesture {
  const toggle = event !== undefined && (event.ctrlKey || event.metaKey);
  if (event?.shiftKey) return toggle ? "add" : "extend";
  return toggle ? "toggle" : "replace";
}

const EXTENDING_KEYS = new Set(["ShiftArrowUp", "ShiftArrowDown", "ShiftHome", "ShiftEnd", "ShiftPageUp", "ShiftPageDown"]);

/**
 * The gesture of a key a multiselectable collection's item gets (`Control.multiselectable`):
 * Ctrl/Cmd+Space toggles it, Select All takes every item, Shift with a moving key reaches the item
 * focus moved to and extends to it.
 */
export function keyGesture(key: string): SelectionGesture | undefined {
  if (key === "ModSpace") return "toggle";
  if (key === "SelectAll") return "all";
  return EXTENDING_KEYS.has(key) ? "extend" : undefined;
}

/**
 * The selection after `gesture` on `target`: `order` holds the items that can be selected, as
 * shown. Keys come in that order, then the selected ones it does not show (filtered out), which
 * only a toggle, an added range or select all keeps. A range runs from `anchor` while `order`
 * shows it, else from the first selected item shown, else from `target`. The anchor returned is
 * the item of a press or toggle, else the item a range runs from: a hidden anchor moves to it.
 */
export function nextSelection<K>(order: readonly K[], selected: readonly K[], anchor: K | undefined, target: K, gesture: SelectionGesture): { keys: K[]; anchor: K } {
  const chosen = new Set(gesture === "replace" || gesture === "extend" ? [] : selected);
  const from = anchor !== undefined && order.includes(anchor) ? anchor : order.find(key => selected.includes(key)) ?? target;
  const range = () => {
    const start = order.indexOf(from), end = order.indexOf(target);
    return start < 0 || end < 0 ? [target] : order.slice(Math.min(start, end), Math.max(start, end) + 1);
  };
  switch (gesture) {
    case "replace": chosen.add(target); break;
    case "toggle": if (!chosen.delete(target)) chosen.add(target); break;
    case "extend": case "add": for (const key of range()) chosen.add(key); break;
    case "all": for (const key of order) chosen.add(key); break;
  }
  const shown = new Set(order);
  const keys = order.filter(key => chosen.has(key));
  for (const key of selected) if (chosen.has(key) && !shown.has(key)) keys.push(key);
  return { keys, anchor: gesture === "replace" || gesture === "toggle" ? target : from };
}

const SELECTION_ANCHORS = Symbol("tarve.selectionAnchors");

/**
 * A multiselectable collection's anchor, kept per render scope under the collection's id: the one
 * {@link nextSelection} returned last.
 */
export function selectionAnchors(): Map<string, unknown> {
  return scopedState(SELECTION_ANCHORS, () => new Map<string, unknown>());
}
