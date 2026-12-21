import { jsx, type BaseProps, type Child, type SizeEvent, type TypeAheadEvent, type VNode } from "./jsx-runtime";
import type { ScrollInfo, VirtualListMeasurement } from "./protocol";
import { Column, Row, Scroll } from "./components";
import { componentPath, currentRenderScope, requestFocus, requestRender } from "./render-scope";
import { typeAheadFind, typeAheadNames } from "./typeahead";
import { forgetHeight, itemLayout, itemToken, layoutIndex, observeLogicalKey, pruneLogicalHeights, rememberHeight, variableState, variableStore, windowedOffsets } from "./variable-list-state";

export interface VirtualListProps<T> extends BaseProps {
  items: readonly T[];
  itemHeight: number;
  /**
   * Viewport height in px. Omit it (with an `id`) to fill the parent like
   * `flex: 1`: the list follows its real laid-out height, window resizes included.
   */
  height?: number;
  /**
   * Where the list opens (px). Keep it from `onScroll`: a later value moves the rows it mounts,
   * not the viewport, which `app.scrollTo(id, { y })` or a `ref`'s `scrollTo` scrolls.
   */
  offset: number;
  overscan?: number;
  keyForItem?: (item: T, index: number) => string | number;
  renderItem: (item: T, index: number) => Child;
  /** `info.source` tells the user's scrolling from a scrollToItem (and its smooth steps). */
  onScroll: (offset: number, max: number, info: ScrollInfo) => void;
  /** The viewport takes keyboard focus (a press inside it, Tab): the arrows, Page Up/Down, Space and Home/End scroll it. */
  focusable?: boolean;
  /**
   * Type-ahead over every item, mounted or not: an item's name, which typing while an item has
   * focus matches (`undefined` for one it skips, a disabled one). Needs `itemFocusId`. Read when
   * a key first needs it, then kept while `items` is the same array.
   */
  typeAheadLabel?: (item: T, index: number) => string | undefined;
  /** With `typeAheadLabel`: the id of the node in an item that takes its focus. */
  itemFocusId?: (item: T, index: number) => string;
  /**
   * A header above the rows, `headerHeight` px tall, that stays at the top of the viewport while
   * they scroll under it (`position: sticky`); give it a background.
   */
  header?: Child;
  headerHeight?: number;
  /**
   * Width of the rows (and the header) in px: the list scrolls sideways too while they are wider
   * than it, and they fill it while they are narrower. Rows that keep to the start or end side as
   * it scrolls (`position: sticky` with `left`/`right`) stay inside it. A sideways scroll alone
   * paints natively and calls no `onScroll`.
   */
  contentWidth?: number;
  /**
   * The index of an item kept mounted while it is out of view, parked out of sight: what it holds
   * (an edit under way, the focus) stays as the list scrolls.
   */
  keepMounted?: number;
}

/**
 * The `onTypeAhead` of a list of `count` items whose names `starts` matches (`typeAheadNames`):
 * focus goes to the next item the text names, after `reveal` mounted it when the list has not.
 * The item with focus is a mounted one: those from `start` to `end`, or `retained`, which the
 * list keeps mounted out of its window.
 */
function listTypeAhead(count: number, starts: (index: number, needle: string) => boolean, focusId: (index: number) => string,
  start: number, end: number, retained: number, reveal: (index: number) => void): (event: TypeAheadEvent) => void {
  const scope = currentRenderScope();
  return ({ query, target }) => {
    let from = retained >= 0 && focusId(retained) === target ? retained : -1;
    for (let index = start; from < 0 && index < end; index++) if (focusId(index) === target) from = index;
    const index = typeAheadFind(query, count, starts, from);
    if (index < 0) return;
    reveal(index);
    requestFocus(scope, focusId(index));
  };
}

/** The items a fixed-height list mounts at `offset`, and the offset it shows. */
function fixedWindow(count: number, itemHeight: number, height: number, offset: number, overscan: number, headerHeight: number) {
  const total = headerHeight + count * itemHeight;
  const scroll = Math.min(offset, Math.max(0, total - height));
  // The header covers the top of the viewport: the rows in view are the ones below it.
  const start = Math.max(0, Math.floor(scroll / itemHeight) - overscan);
  const end = Math.min(count, Math.ceil((scroll + height - headerHeight) / itemHeight) + overscan);
  return { total, scroll, start, end };
}

/**
 * The `onTypeAhead` of a fixed-height list (`listTypeAhead`). An item out of view scrolls in, as
 * focus would scroll it: the least that shows it, which the offset the owner keeps takes before
 * the item is focused.
 */
export function fixedListTypeAhead(count: number, starts: (index: number, needle: string) => boolean, focusId: (index: number) => string,
  { itemHeight, height, offset, overscan, onScroll, headerHeight = 0 }: Pick<VirtualListProps<unknown>, "itemHeight" | "offset" | "onScroll" | "headerHeight"> & { height: number; overscan: number }): (event: TypeAheadEvent) => void {
  const { start, end } = fixedWindow(count, itemHeight, height, offset, overscan, headerHeight);
  return listTypeAhead(count, starts, focusId, start, end, -1, index => revealFixedItem(count, index, { itemHeight, height, offset, onScroll, headerHeight }));
}

/**
 * Scrolls item `index` of a fixed-height list of `count` into view as focus would: the least that
 * shows it below the header, which the offset the owner keeps takes before the item is focused.
 * Returns that offset.
 */
export function revealFixedItem(count: number, index: number,
  { itemHeight, height, offset, onScroll, headerHeight = 0 }: Pick<VirtualListProps<unknown>, "itemHeight" | "offset" | "onScroll" | "headerHeight"> & { height: number }): number {
  const total = headerHeight + count * itemHeight;
  const scroll = Math.min(offset, Math.max(0, total - height));
  const top = index * itemHeight;
  const next = Math.min(Math.max(scroll, headerHeight + top + itemHeight - height), top);
  if (next !== scroll) onScroll(next, Math.max(0, total - height), { source: "program" });
  return next;
}

export interface VariableVirtualListProps<T> extends Omit<VirtualListProps<T>, "itemHeight" | "keyForItem" | "header" | "headerHeight" | "contentWidth" | "keepMounted"> {
  /** Stable list id is required so measured heights survive rerenders. */
  id: string;
  itemHeight?: never;
  estimatedItemHeight: number;
  keyForItem: (item: T, index: number) => string | number;
  alignment?: "top" | "bottom";
  followTail?: boolean;
}

/** Its items are only the mounted window: type-ahead has no names for the rest. */
export interface WindowedVirtualListProps<T> extends Omit<VariableVirtualListProps<T>, "overscan" | "typeAheadLabel" | "itemFocusId"> {
  /** Total logical row count; `items` contains only the mounted window. */
  itemCount: number;
  /** Logical index represented by `items[0]`. */
  windowStart: number;
  overscan?: never;
}

const PARKED_ROW_TOP = -1_000_000;

function parkedRow(row: VNode): VNode {
  return {
    ...row,
    props: {
      ...row.props,
      style: {
        ...row.props.style,
        position: "absolute",
        top: PARKED_ROW_TOP,
        left: 0,
        width: "100%",
        shrink: 0,
      },
    },
  };
}

function upperBoundPrefix(prefix: ArrayLike<number>, offset: number): number {
  let low = 0;
  let high = prefix.length - 1;
  while (low < high) {
    const mid = Math.floor((low + high) / 2);
    if (prefix[mid + 1]! <= offset) low = mid + 1;
    else high = mid;
  }
  return Math.min(low, prefix.length - 2);
}

/** Height assumed for a filling list until its first layout reports the real one. */
const FILL_ESTIMATE = 800;
const filledHeights = new WeakMap<object, Map<string, number>>();
/** True while rendering a list that fills its parent instead of a fixed height. */
let filling = false;

function viewportStyle(style: BaseProps["style"], height: number): BaseProps["style"] {
  return filling ? { flex: 1, minHeight: 0, ...style } : { ...style, height, shrink: 0 };
}

function fixedVirtualList<T>({
  items, itemHeight, height = FILL_ESTIMATE, offset, overscan = 2, keyForItem, renderItem, onScroll, typeAheadLabel, itemFocusId, header, headerHeight = 0, contentWidth, keepMounted, style, ...props
}: VirtualListProps<T>): VNode {
  if (![itemHeight, height, offset, overscan, headerHeight].every(Number.isFinite)
    || itemHeight <= 0 || height <= 0 || offset < 0 || overscan < 0 || !Number.isInteger(overscan) || headerHeight < 0) {
    throw new RangeError("VirtualList requires positive fixed heights, a nonnegative offset and headerHeight and integer overscan");
  }
  if (contentWidth !== undefined && !(Number.isFinite(contentWidth) && contentWidth >= 0)) {
    throw new RangeError("VirtualList contentWidth must be a nonnegative number");
  }
  const { scroll, start, end } = fixedWindow(items.length, itemHeight, height, offset, overscan, headerHeight);
  const row = (index: number) => jsx(Row, {
    style: { width: "100%", height: itemHeight, shrink: 0 },
    children: renderItem(items[index]!, index),
  }, keyForItem?.(items[index]!, index) ?? index);
  const rows: VNode[] = [];
  for (let index = start; index < end; index++) rows.push(row(index));
  const kept = keepMounted !== undefined && Number.isInteger(keepMounted) && keepMounted >= 0 && keepMounted < items.length
    && (keepMounted < start || keepMounted >= end) ? parkedRow(row(keepMounted)) : null;
  const onTypeAhead = typeAheadLabel && itemFocusId
    ? fixedListTypeAhead(items.length, typeAheadNames(items, componentPath(), index => typeAheadLabel(items[index]!, index)),
      index => itemFocusId(items[index]!, index), { itemHeight, height, offset, overscan, onScroll, headerHeight })
    : undefined;
  return jsx(Scroll, { ...props, onScroll, ...(onTypeAhead ? { onTypeAhead } : {}), ...(contentWidth === undefined ? {} : { orientation: "both" }),
    control: { role: "virtualList", value: scroll }, style: viewportStyle(style, height),
    children: jsx(Column, { style: contentWidth === undefined ? { width: "100%" } : { width: contentWidth, minWidth: "100%" }, children: [
      ...(header === undefined ? [] : [jsx(Row, { style: { position: "sticky", top: 0, width: "100%", height: headerHeight, shrink: 0 }, children: header }, "header")]),
      start > 0 ? jsx(Row, { style: { height: start * itemHeight, shrink: 0 } }, "before") : null,
      ...rows,
      end < items.length ? jsx(Row, { style: { height: (items.length - end) * itemHeight, shrink: 0 } }, "after") : null,
      kept,
    ] }),
  });
}

function variableVirtualList<T>({
  id, items, estimatedItemHeight, height = FILL_ESTIMATE, offset, overscan = 2, keyForItem, renderItem, onScroll,
  alignment = "top", followTail = false, typeAheadLabel, itemFocusId, style, ...props
}: VariableVirtualListProps<T>): VNode {
  if (![estimatedItemHeight, height, offset, overscan].every(Number.isFinite)
    || estimatedItemHeight <= 0 || height <= 0 || offset < 0 || overscan < 0 || !Number.isInteger(overscan)) {
    throw new RangeError("Variable VirtualList requires a positive estimatedItemHeight/height, nonnegative offset and integer overscan");
  }
  if (!id) throw new TypeError("Variable VirtualList requires a stable id");
  if (alignment !== "top" && alignment !== "bottom") throw new TypeError(`Unsupported VirtualList alignment: ${alignment}`);

  const store = variableStore();
  const state = variableState(store, id);
  const layout = itemLayout(state, items, keyForItem);
  const rawKeys = layout.rawKeys;
  if (layout.prunedVersion !== state.heightsVersion) {
    for (const key of state.heights.keys()) if (layoutIndex(layout, key) === undefined) forgetHeight(state, key);
    layout.prunedVersion = state.heightsVersion;
  }
  if (state.focusedKey && layoutIndex(layout, state.focusedKey) === undefined) {
    state.focusedKey = undefined;
    state.retainedRow = undefined;
  }

  if (layout.heightsVersion !== state.heightsVersion || layout.estimatedItemHeight !== estimatedItemHeight) {
    // Every measured key is in the layout once pruned: each height is placed by index, so the
    // sum takes no lookup per item.
    const prefix = new Float64Array(items.length + 1).fill(estimatedItemHeight, 1);
    for (const [key, size] of state.heights) prefix[layoutIndex(layout, key)! + 1] = size;
    let sum = 0;
    for (let index = 1; index <= items.length; index++) prefix[index] = sum += prefix[index]!;
    layout.prefix = prefix;
    layout.estimatedItemHeight = estimatedItemHeight;
    layout.heightsVersion = state.heightsVersion;
  }
  const prefix = layout.prefix;
  const total = prefix[items.length]!;
  const max = Math.max(0, total - height);

  const firstRender = state.lastExternalOffset === undefined;
  const externalChanged = firstRender || Math.abs(offset - state.lastExternalOffset!) > 1e-6;
  if (followTail && !state.lastFollowTail) state.followingTail = true;
  if (!followTail) state.followingTail = false;
  state.lastFollowTail = followTail;
  const requestedIndex = state.scrollRequest && items.length > 0
    ? Math.min(state.scrollRequest.index, items.length - 1)
    : undefined;
  const requestedOffset = requestedIndex !== undefined
    ? Math.max(0, Math.min(prefix[requestedIndex]! + state.scrollRequest!.offset, max))
    : undefined;
  // A smooth request leaves the window where the viewport is; the runtime's
  // scroll events move it as the list eases to the target.
  if (requestedOffset !== undefined && !state.scrollRequest!.smooth) {
    state.effectiveOffset = requestedOffset;
  } else if (followTail && state.followingTail) {
    state.effectiveOffset = max;
  } else if (firstRender && alignment === "bottom") {
    state.effectiveOffset = max;
  } else if (externalChanged) {
    state.effectiveOffset = offset;
  } else if (state.anchorKey !== undefined) {
    const anchorIndex = layoutIndex(layout, state.anchorKey);
    if (anchorIndex !== undefined) {
      state.effectiveOffset = state.anchorEdge === "bottom"
        ? prefix[anchorIndex + 1]! + state.anchorInset - height
        : prefix[anchorIndex]! + state.anchorInset;
    }
  }
  const scroll = Math.max(0, Math.min(state.effectiveOffset, max));
  state.effectiveOffset = scroll;

  const firstVisible = items.length === 0 ? 0 : upperBoundPrefix(prefix, scroll);
  let lastVisible = firstVisible;
  const viewportEnd = scroll + height;
  while (lastVisible < items.length && prefix[lastVisible]! < viewportEnd) lastVisible++;
  const start = Math.max(0, firstVisible - overscan);
  const end = Math.min(items.length, Math.max(firstVisible + 1, lastVisible) + overscan);

  if (items.length > 0) {
    const anchorIndex = alignment === "bottom"
      ? Math.max(firstVisible, lastVisible - 1)
      : firstVisible;
    state.anchorKey = itemToken(rawKeys[anchorIndex]!);
    state.anchorInset = alignment === "bottom"
      ? scroll + height - prefix[anchorIndex + 1]!
      : scroll - prefix[anchorIndex]!;
    state.anchorEdge = alignment;
  } else {
    state.anchorKey = undefined;
    state.anchorInset = 0;
    state.anchorEdge = alignment;
  }
  state.lastExternalOffset = offset;

  const rows: VNode[] = [];
  const renderedKeys: string[] = [];
  const rowIndexByKey = new Map<string, number>();
  for (let index = start; index < end; index++) {
    const item = items[index]!;
    rows.push(jsx(Row, {
      style: { width: "100%", shrink: 0 },
      children: renderItem(item, index),
    }, keyForItem(item, index)));
    const key = itemToken(rawKeys[index]!);
    renderedKeys.push(key);
    rowIndexByKey.set(key, index);
  }
  const retainedIndex = state.focusedKey === undefined ? -1 : layoutIndex(layout, state.focusedKey) ?? -1;
  if (retainedIndex >= start && retainedIndex < end) {
    state.retainedRow = { key: state.focusedKey!, index: retainedIndex, vnode: rows[retainedIndex - start]! };
  }
  const retainedKey = retainedIndex >= 0 && (retainedIndex < start || retainedIndex >= end)
    ? state.focusedKey
    : undefined;
  const retained = retainedKey === undefined ? undefined : parkedRow(jsx(Row, {
    style: { width: "100%", shrink: 0 },
    children: renderItem(items[retainedIndex]!, retainedIndex),
  }, keyForItem(items[retainedIndex]!, retainedIndex)));

  const scope = currentRenderScope();
  const onVariableScroll = (next: number, nextMax: number, info: ScrollInfo) => {
    if (next !== state.effectiveOffset || state.scrollRequest) requestRender(scope);
    state.effectiveOffset = next;
    state.lastExternalOffset = offset;
    state.followingTail = followTail && Math.abs(next - nextMax) <= 0.5;
    state.scrollRequest = undefined;
    onScroll(next, nextMax, info);
  };
  const onVirtualListLayout = (measurements: VirtualListMeasurement[]) => {
    const version = state.heightsVersion;
    for (const measurement of measurements) {
      if (layoutIndex(layout, measurement.key) === undefined || !Number.isFinite(measurement.height) || measurement.height <= 0) continue;
      rememberHeight(state, measurement.key, measurement.height);
    }
    if (state.heightsVersion !== version) requestRender(scope);
  };
  const onVirtualListScrollToItem = (index: number, itemOffset: number, smooth = false) => {
    if (!Number.isInteger(index) || index < 0 || !Number.isFinite(itemOffset)) return;
    state.followingTail = false;
    state.scrollRequest = {
      generation: ++store.nextScrollGeneration,
      index,
      offset: itemOffset,
      smooth,
    };
    requestRender(scope);
  };
  const onVirtualListFocus = (key: string | null) => {
    if ((key ?? undefined) !== state.focusedKey) requestRender(scope);
    state.focusedKey = key ?? undefined;
    if (key === null) {
      state.retainedRow = undefined;
      return;
    }
    const index = rowIndexByKey.get(key);
    if (index !== undefined) state.retainedRow = { key, index, vnode: rows[index - start]! };
  };
  // An item out of view scrolls to the top, as scrollToItem does, in the render that focuses it.
  const onTypeAhead = typeAheadLabel && itemFocusId
    ? listTypeAhead(items.length, typeAheadNames(items, componentPath(), index => typeAheadLabel(items[index]!, index)),
      index => itemFocusId(items[index]!, index), start, end, retainedIndex, index => {
        if (index >= firstVisible && index < lastVisible) return;
        onVirtualListScrollToItem(index, 0);
      })
    : undefined;

  return jsx(Scroll, {
    ...props,
    id,
    onScroll: onVariableScroll,
    onVirtualListLayout,
    onVirtualListScrollToItem,
    onVirtualListFocus,
    ...(onTypeAhead ? { onTypeAhead } : {}),
    control: { role: "virtualList", value: scroll },
    virtualList: {
      estimatedItemHeight,
      itemCount: items.length,
      windowStart: start,
      windowEnd: end,
      renderedKeys,
      ...(retainedKey === undefined ? {} : { retainedKey }),
      alignment,
      followTail,
      ...(requestedOffset !== undefined && state.scrollRequest
        ? { scrollRequest: { generation: state.scrollRequest.generation, offset: requestedOffset, ...(state.scrollRequest.smooth ? { smooth: true } : {}) } }
        : {}),
    },
    style: viewportStyle(style, height),
    children: jsx(Column, { style: { width: "100%" }, children: [
      start > 0 ? jsx(Row, { style: { height: prefix[start], shrink: 0 } }, "before") : null,
      ...rows,
      end < items.length ? jsx(Row, { style: { height: total - prefix[end]!, shrink: 0 } }, "after") : null,
      retained ?? null,
    ] }),
  });
}

function windowedVariableVirtualList<T>({
  id, items, itemCount, windowStart, estimatedItemHeight, height = FILL_ESTIMATE, offset, keyForItem, renderItem, onScroll,
  alignment = "top", followTail = false, style, ...props
}: WindowedVirtualListProps<T>): VNode {
  if (![estimatedItemHeight, height, offset].every(Number.isFinite)
    || estimatedItemHeight <= 0 || height <= 0 || offset < 0) {
    throw new RangeError("Windowed VirtualList requires a positive estimatedItemHeight/height and nonnegative offset");
  }
  if (!id) throw new TypeError("Windowed VirtualList requires a stable id");
  if (!Number.isInteger(itemCount) || itemCount < 0 || !Number.isInteger(windowStart) || windowStart < 0
    || windowStart + items.length > itemCount) {
    throw new RangeError("Windowed VirtualList requires a valid itemCount/windowStart window");
  }
  if (alignment !== "top" && alignment !== "bottom") throw new TypeError(`Unsupported VirtualList alignment: ${alignment}`);

  const keys = items.map((item, localIndex) => itemToken(keyForItem(item, windowStart + localIndex)));
  if (new Set(keys).size !== keys.length) throw new Error("Windowed VirtualList requires unique keyForItem values");
  const keySet = new Set(keys);
  const store = variableStore();
  const state = variableState(store, id);
  pruneLogicalHeights(state, itemCount);
  if (state.retainedRow && state.retainedRow.index >= itemCount) {
    if (state.focusedKey === state.retainedRow.key) state.focusedKey = undefined;
    state.retainedRow = undefined;
  }
  for (let localIndex = 0; localIndex < keys.length; localIndex++) {
    observeLogicalKey(state, keys[localIndex]!, windowStart + localIndex);
  }

  const localPrefix = new Array<number>(items.length + 1);
  localPrefix[0] = 0;
  for (let localIndex = 0; localIndex < items.length; localIndex++) {
    localPrefix[localIndex + 1] = localPrefix[localIndex]!
      + (state.heights.get(keys[localIndex]!) ?? estimatedItemHeight);
  }
  const windowEnd = windowStart + items.length;
  const { before, after } = windowedOffsets(state, windowStart, windowEnd, itemCount, estimatedItemHeight);
  const total = before + localPrefix[items.length]! + after;
  const max = Math.max(0, total - height);

  const firstRender = state.lastExternalOffset === undefined;
  const externalChanged = firstRender || Math.abs(offset - state.lastExternalOffset!) > 1e-6;
  if (followTail && !state.lastFollowTail) state.followingTail = true;
  if (!followTail) state.followingTail = false;
  state.lastFollowTail = followTail;

  let requestedOffset: number | undefined;
  if (state.scrollRequest && itemCount > 0) {
    const logicalIndex = Math.min(state.scrollRequest.index, itemCount - 1);
    let logicalTop = logicalIndex * estimatedItemHeight;
    for (const [key, measuredIndex] of state.logicalIndexByKey) {
      if (measuredIndex < 0 || measuredIndex >= logicalIndex || measuredIndex >= itemCount) continue;
      const measured = state.heights.get(key);
      if (measured !== undefined) logicalTop += measured - estimatedItemHeight;
    }
    requestedOffset = Math.max(0, Math.min(logicalTop + state.scrollRequest.offset, max));
  }
  if (requestedOffset !== undefined && !state.scrollRequest!.smooth) {
    state.effectiveOffset = requestedOffset;
  } else if (followTail && state.followingTail) {
    state.effectiveOffset = max;
  } else if (firstRender && alignment === "bottom") {
    state.effectiveOffset = max;
  } else if (externalChanged) {
    state.effectiveOffset = offset;
  } else if (state.anchorKey !== undefined) {
    const localAnchor = keys.indexOf(state.anchorKey);
    if (localAnchor >= 0) {
      state.effectiveOffset = state.anchorEdge === "bottom"
        ? before + localPrefix[localAnchor + 1]! + state.anchorInset - height
        : before + localPrefix[localAnchor]! + state.anchorInset;
    }
  }
  const scroll = Math.max(0, Math.min(state.effectiveOffset, max));
  state.effectiveOffset = scroll;

  const windowTop = before;
  const windowBottom = before + localPrefix[items.length]!;
  if (items.length > 0 && scroll + height > windowTop && scroll < windowBottom) {
    const relativeScroll = Math.max(0, scroll - before);
    const firstVisible = upperBoundPrefix(localPrefix, relativeScroll);
    let lastVisible = firstVisible;
    const relativeEnd = scroll + height - before;
    while (lastVisible < items.length && localPrefix[lastVisible]! < relativeEnd) lastVisible++;
    const anchorIndex = alignment === "bottom"
      ? Math.max(firstVisible, lastVisible - 1)
      : firstVisible;
    state.anchorKey = keys[anchorIndex];
    state.anchorInset = alignment === "bottom"
      ? scroll + height - (before + localPrefix[anchorIndex + 1]!)
      : scroll - (before + localPrefix[anchorIndex]!);
    state.anchorEdge = alignment;
  } else {
    state.anchorKey = undefined;
    state.anchorInset = 0;
    state.anchorEdge = alignment;
  }
  state.lastExternalOffset = offset;

  const rowByKey = new Map<string, VNode>();
  const rows = items.map((item, localIndex) => {
    const logicalIndex = windowStart + localIndex;
    const row = jsx(Row, {
      style: { width: "100%", shrink: 0 },
      children: renderItem(item, logicalIndex),
    }, keyForItem(item, logicalIndex));
    rowByKey.set(keys[localIndex]!, row);
    return row;
  });
  if (state.focusedKey && rowByKey.has(state.focusedKey)) {
    state.retainedRow = {
      key: state.focusedKey,
      index: windowStart + keys.indexOf(state.focusedKey),
      vnode: rowByKey.get(state.focusedKey)!,
    };
  }
  const retainedKey = state.focusedKey
    && !keySet.has(state.focusedKey)
    && state.retainedRow?.key === state.focusedKey
    && state.retainedRow.index < itemCount
    ? state.focusedKey
    : undefined;
  const retained = retainedKey === undefined ? undefined : parkedRow(state.retainedRow!.vnode);
  const scope = currentRenderScope();
  const onVariableScroll = (next: number, nextMax: number, info: ScrollInfo) => {
    if (next !== state.effectiveOffset || state.scrollRequest) requestRender(scope);
    state.effectiveOffset = next;
    state.lastExternalOffset = offset;
    state.followingTail = followTail && Math.abs(next - nextMax) <= 0.5;
    state.scrollRequest = undefined;
    onScroll(next, nextMax, info);
  };
  const onVirtualListLayout = (measurements: VirtualListMeasurement[]) => {
    const version = state.heightsVersion;
    for (const measurement of measurements) {
      if (!keySet.has(measurement.key) || !Number.isFinite(measurement.height) || measurement.height <= 0) continue;
      const localIndex = keys.indexOf(measurement.key);
      if (localIndex < 0) continue;
      rememberHeight(state, measurement.key, measurement.height, windowStart + localIndex);
    }
    if (state.heightsVersion !== version) requestRender(scope);
  };
  const onVirtualListScrollToItem = (index: number, itemOffset: number, smooth = false) => {
    if (!Number.isInteger(index) || index < 0 || !Number.isFinite(itemOffset)) return;
    state.followingTail = false;
    state.scrollRequest = {
      generation: ++store.nextScrollGeneration,
      index,
      offset: itemOffset,
      smooth,
    };
    requestRender(scope);
  };
  const onVirtualListFocus = (key: string | null) => {
    if ((key ?? undefined) !== state.focusedKey) requestRender(scope);
    state.focusedKey = key ?? undefined;
    if (key === null) {
      state.retainedRow = undefined;
      return;
    }
    const row = rowByKey.get(key);
    const localIndex = keys.indexOf(key);
    if (row && localIndex >= 0) {
      state.retainedRow = { key, index: windowStart + localIndex, vnode: row };
    }
  };

  return jsx(Scroll, {
    ...props,
    id,
    onScroll: onVariableScroll,
    onVirtualListLayout,
    onVirtualListScrollToItem,
    onVirtualListFocus,
    control: { role: "virtualList", value: scroll },
    virtualList: {
      estimatedItemHeight,
      itemCount,
      windowStart,
      windowEnd,
      renderedKeys: keys,
      ...(retainedKey === undefined ? {} : { retainedKey }),
      alignment,
      followTail,
      ...(requestedOffset !== undefined && state.scrollRequest
        ? { scrollRequest: { generation: state.scrollRequest.generation, offset: requestedOffset, ...(state.scrollRequest.smooth ? { smooth: true } : {}) } }
        : {}),
    },
    style: viewportStyle(style, height),
    children: jsx(Column, { style: { width: "100%" }, children: [
      windowStart > 0 ? jsx(Row, { style: { height: before, shrink: 0 } }, "before") : null,
      ...rows,
      windowEnd < itemCount ? jsx(Row, { style: { height: after, shrink: 0 } }, "after") : null,
      retained ?? null,
    ] }),
  });
}

/** Fixed-height rows; the caller keeps `offset` and updates it from `onScroll`. */
export function VirtualList<T>(props: VirtualListProps<T>): VNode;
export function VirtualList<T>(props: VariableVirtualListProps<T>): VNode;
export function VirtualList<T>(props: WindowedVirtualListProps<T>): VNode;
export function VirtualList<T>(props: VirtualListProps<T> | VariableVirtualListProps<T> | WindowedVirtualListProps<T>): VNode {
  if (props.height === undefined) {
    if (!props.id) throw new TypeError("VirtualList without a height needs an id to remember its measured height");
    const scope = currentRenderScope();
    let heights = filledHeights.get(scope);
    if (!heights) filledHeights.set(scope, heights = new Map());
    const id = props.id;
    const store = heights;
    const onSize = props.onSize;
    const measured = { ...props, height: store.get(id) ?? FILL_ESTIMATE, onSize: (size: SizeEvent) => {
      if (size.height > 0 && store.get(id) !== size.height) {
        store.set(id, size.height);
        requestRender(scope);
      }
      onSize?.(size);
    } };
    filling = true;
    try {
      return (VirtualList as (next: typeof props) => VNode)(measured as typeof props);
    } finally {
      filling = false;
    }
  }
  if ("itemCount" in props) return windowedVariableVirtualList(props as WindowedVirtualListProps<T>);
  return "estimatedItemHeight" in props
    ? variableVirtualList(props as VariableVirtualListProps<T>)
    : fixedVirtualList(props as VirtualListProps<T>);
}
