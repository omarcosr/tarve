import { View, component, renderDirection, rerender, viewport, type Child, type MotionTransition, type MotionValues, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { DEFAULT_TIMING, movedBy, moves, restOf, transitionSide, type TransitionAxis, type TransitionDirection, type TransitionType } from "./presets";
import { SharedScope } from "./scope";

export interface ContentTransitionProps {
  /** The state shown: when it changes, `children` come in and what showed for the previous value goes out. */
  value: string | number;
  /** What shows for `value`. */
  children?: Child;
  /** Default `"crossfade"`. */
  type?: TransitionType;
  /** Which way this change goes (a slide comes from the end going forward). Default `"forward"`. */
  direction?: TransitionDirection;
  /** A slide's axis. Default `"horizontal"`, mirrored right to left. */
  axis?: TransitionAxis;
  /** Default `DEFAULT_TIMING`. */
  transition?: MotionTransition;
  id?: string;
  /** The box both children share (a grid cell they overlap in). */
  style?: Style;
}

interface Entry {
  key: string;
  child: Child;
  /** Where its node starts when it mounts (`motionFrom`); undefined for one that shows at once. */
  enter: MotionValues | undefined;
  /** What it rests at while shown. */
  rest: MotionValues;
  /** Where it goes while it leaves; undefined while it is shown. */
  exit: MotionValues | undefined;
  /** Its exit's `motionWait`: the key tells its end from an earlier exit's still on its way. */
  wait: { key: number; properties: string[] } | undefined;
}

/**
 * Shows `children` for `value` and animates changes of `value`: the new child enters as the
 * previous one leaves, kept (inert) until its exit ends. Changing back to a child still leaving
 * turns it around from where it is. Under reduced motion children change at once.
 */
export const ContentTransition = component<ContentTransitionProps>(() => {
  let entries: Entry[] = [];
  let mounted = false;
  // Under `renderAfterHandlers: false` the `onMotionSettled` handler renders nothing by itself.
  const renderAgain = rerender();
  let exits = 0;
  const settled = (entry: Entry, key: number) => {
    if (entry.exit === undefined || entry.wait?.key !== key) return;
    entries = entries.filter(other => other !== entry);
    renderAgain();
  };
  return ({ value, children, type = "crossfade", direction = "forward", axis = "horizontal", transition = DEFAULT_TIMING, id, style }) => {
    const key = String(value);
    const still = type === "none" || !moves(transition) || viewport().reducedMotion;
    const side = transitionSide(type, direction, { axis, rtl: renderDirection() === "rtl" });
    const rest = restOf(side);
    const shown = entries.find(entry => entry.exit === undefined);
    if (shown && shown.key !== key) {
      const awaited = still ? new Set<string>() : movedBy(side.exit, shown.rest);
      if (awaited.size === 0) {
        entries = entries.filter(entry => entry !== shown);
      } else {
        shown.exit = side.exit;
        shown.wait = { key: ++exits, properties: [...awaited] };
      }
    }
    let entry = entries.find(candidate => candidate.key === key);
    if (!entry) {
      entry = { key, child: children, enter: mounted && !still ? side.enter : undefined, rest, exit: undefined, wait: undefined };
      entries.push(entry);
    } else {
      entry.exit = undefined;
    }
    entry.child = children;
    entry.rest = rest;
    if (still) entries = [entry];
    mounted = true;
    const items: VNode[] = entries.map(item => {
      const leaving = item.exit !== undefined;
      return jsx(View, {
        ...(item.enter ? { motionFrom: item.enter } : {}),
        ...(leaving ? { inert: true, motionWait: item.wait, onMotionSettled: (event: { key: number }) => settled(item, event.key) } : {}),
        style: {
          gridRow: 1, gridColumn: 1, minWidth: 0, minHeight: 0, direction: "column",
          ...item.rest, ...item.exit, transition: { all: transition },
        },
        children: jsx(SharedScope, { active: !leaving, children: item.child }),
      }, item.key);
    });
    return jsx(View, {
      ...(id ? { id } : {}),
      style: { display: "grid", columns: "minmax(0, 1fr)", rows: "minmax(0, 1fr)", ...(type === "slide" ? { overflow: "hidden" } : {}), ...style },
      children: items,
    });
  };
});
