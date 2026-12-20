import {
  Row, Text, View, VirtualList, component, logicalArrow, renderDirection, theme,
  type ElementHandle, type ElementPointerEvent, type ScrollInfo, type SizeEvent, type Style, type VNode,
} from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import { Controllable } from "./state";

const c = theme.colors;

export type GridKey = string | number;

/** What `renderItem` draws an item as. */
export interface GridItemState {
  index: number;
  selected: boolean;
  /** The item the keyboard is on (`aria-activedescendant`). */
  active: boolean;
  /** The grid has keyboard focus. */
  focused: boolean;
}

export interface GridViewProps<T> {
  /** The grid's node id (it takes focus); items are `${id}-item-${key}`. */
  id: string;
  /** Its accessible name. */
  label: string;
  items: readonly T[];
  /** A stable key per item, the selection's unit. Default: its index. */
  itemKey?: (item: T, index: number) => GridKey;
  /** The item's accessible name. */
  itemLabel: (item: T, index: number) => string;
  renderItem: (item: T, state: GridItemState) => Child;
  /** The narrowest an item may be: the row holds as many as fit, stretched to fill it. */
  itemWidth: number;
  itemHeight: number;
  /** A fixed number of columns instead. */
  columns?: number;
  gap?: number;
  /** Viewport height; omit it to fill the parent (give the parent a height). */
  height?: number;
  /** Rows mounted past each edge of the viewport. Default 2. */
  overscan?: number;
  selectionMode?: "none" | "single" | "multiple";
  /** The selection: controlled with `onSelectionChange`, else kept inside from `defaultSelectedKeys`. */
  selectedKeys?: readonly GridKey[];
  defaultSelectedKeys?: readonly GridKey[];
  onSelectionChange?: (keys: GridKey[]) => void;
  /** The arrows select the item they reach. Default: in single selection mode. */
  selectionFollowsFocus?: boolean;
  /** The scroll offset: controlled with `onScroll`, else kept inside from `defaultOffset`. */
  offset?: number;
  defaultOffset?: number;
  onScroll?: (offset: number, max: number) => void;
  /** Enter or a double click on an item. */
  onItemActivate?: (item: T, index: number) => void;
  /** Shown when there are no items. */
  empty?: Child;
  style?: Style;
}

/** Where items sit: `columns` per row, each `cellWidth` wide, rows `rowHeight` apart. */
export interface GridLayout {
  columns: number;
  cellWidth: number;
  itemHeight: number;
  rowHeight: number;
  gap: number;
  rows: number;
  count: number;
}

export function gridLayout(width: number, count: number, options: { itemWidth: number; itemHeight: number; gap: number; columns?: number }): GridLayout {
  const { itemWidth, itemHeight, gap } = options;
  const columns = Math.max(1, Math.floor(options.columns ?? (width + gap) / (itemWidth + gap)));
  const cellWidth = Math.max(0, (width - gap * (columns - 1)) / columns);
  return { columns, cellWidth, itemHeight, rowHeight: itemHeight + gap, gap, rows: Math.ceil(count / columns), count };
}

/** The item at content point `x`, `y` (`y` from the first row's top), or -1 in a gap or past the last item. */
export function gridIndexAt(layout: GridLayout, x: number, y: number, rtl = false, width = layout.columns * (layout.cellWidth + layout.gap) - layout.gap): number {
  const along = rtl ? width - x : x;
  if (along < 0 || y < 0) return -1;
  const column = Math.floor(along / (layout.cellWidth + layout.gap));
  const row = Math.floor(y / layout.rowHeight);
  if (column >= layout.columns || along - column * (layout.cellWidth + layout.gap) > layout.cellWidth || y - row * layout.rowHeight > layout.itemHeight) return -1;
  const index = row * layout.columns + column;
  return index < layout.count ? index : -1;
}

/** The items a rectangle of content points touches, in order. */
export function gridItemsIn(layout: GridLayout, x0: number, y0: number, x1: number, y1: number, rtl = false, width = layout.columns * (layout.cellWidth + layout.gap) - layout.gap): number[] {
  const left = Math.min(x0, x1), right = Math.max(x0, x1), top = Math.max(0, Math.min(y0, y1)), bottom = Math.max(y0, y1);
  const span = layout.cellWidth + layout.gap;
  const columns: number[] = [];
  for (let column = 0; column < layout.columns; column++) {
    const start = rtl ? width - column * span - layout.cellWidth : column * span;
    if (start <= right && start + layout.cellWidth >= left) columns.push(column);
  }
  const out: number[] = [];
  const firstRow = Math.floor(top / layout.rowHeight), lastRow = Math.min(layout.rows - 1, Math.floor(bottom / layout.rowHeight));
  for (let row = firstRow; row <= lastRow; row++) {
    const rowTop = row * layout.rowHeight;
    if (rowTop > bottom || rowTop + layout.itemHeight < top) continue;
    for (const column of columns) {
      const index = row * layout.columns + column;
      if (index < layout.count) out.push(index);
    }
  }
  return out;
}

/**
 * Where a key moves from `index`: the arrows by one item (wrapping between rows) or one row,
 * Home/End to the row's ends, `ModHome`/`ModEnd` to the first or last item, the page keys by
 * `pageRows` rows. Left and Right as a left-to-right grid means them (mirror them first).
 */
export function gridMove(index: number, key: string, layout: GridLayout, pageRows: number): number {
  const { columns, count } = layout;
  if (count === 0) return -1;
  const from = Math.min(Math.max(index, 0), count - 1);
  const rowStart = from - (from % columns);
  const lastRow = layout.rows - 1;
  const down = (rows: number) => {
    const target = from + rows * columns;
    if (target < count) return target;
    return Math.floor(from / columns) < lastRow ? count - 1 : from;
  };
  switch (key) {
    case "ArrowLeft": return Math.max(0, from - 1);
    case "ArrowRight": return Math.min(count - 1, from + 1);
    case "ArrowUp": return from - columns >= 0 ? from - columns : from;
    case "ArrowDown": return down(1);
    case "Home": return rowStart;
    case "End": return Math.min(count - 1, rowStart + columns - 1);
    case "ModHome": return 0;
    case "ModEnd": return count - 1;
    case "PageUp": {
      const rows = Math.min(Math.floor(from / columns), Math.max(1, pageRows));
      return from - rows * columns;
    }
    case "PageDown": return down(Math.max(1, Math.min(pageRows, lastRow - Math.floor(from / columns))));
    default: return from;
  }
}

/** A key name native sends, read as a move: what it does, whether it extends the selection, whether it only moves focus. */
function readKey(name: string): { key: string; shift: boolean; focusOnly: boolean } {
  const shift = name.startsWith("Shift");
  let key = shift ? name.slice(5) : name;
  let focusOnly = false;
  if (key === "WordLeft" || key === "WordRight") {
    key = key === "WordLeft" ? "ArrowLeft" : "ArrowRight";
    focusOnly = true;
  }
  return { key, shift, focusOnly };
}

const selectionSets = new WeakMap<readonly GridKey[], Set<GridKey>>();
function selectionSet(keys: readonly GridKey[]): Set<GridKey> {
  let set = selectionSets.get(keys);
  if (!set) selectionSets.set(keys, set = new Set(keys));
  return set;
}

const DRAG_SLOP = 4;
/** How far a finger may move between press and release and still tap (Android's touch slop, 8 dp). */
const TAP_SLOP = 8;
const FALLBACK_WIDTH = 640;
const FALLBACK_HEIGHT = 400;

interface Drag {
  x: number;
  y: number;
  base: readonly GridKey[];
  moved: boolean;
  /** The rubber band's far corner, in content points (its near one is `x`, `y`). */
  to?: { x: number; y: number };
}

type AnyGridProps = GridViewProps<any>;

/**
 * A virtualized grid of items (WAI-ARIA grid, `aria-activedescendant`): one Tab stop; the arrows
 * move between items (right to left mirrored), Home/End to a row's ends, Ctrl/Cmd+Home/End to the
 * first and last, Page Up/Down by a page, Enter activates. Single or multiple selection by
 * pointer (Ctrl/Cmd toggles, Shift extends, dragging from a press draws a selection rectangle)
 * and keyboard (Space toggles, Shift with a move extends, Ctrl/Cmd+A selects all). Only the rows
 * in view are mounted, so a hundred thousand items cost what the visible ones do.
 */
const GridViewComponent = component<AnyGridProps>(initial => {
  const selection = new Controllable<readonly GridKey[]>(initial.defaultSelectedKeys ?? []);
  const scroll = new Controllable<number>(initial.defaultOffset ?? 0);
  let active = -1;
  let anchor = -1;
  let focused = false;
  let width: number | undefined;
  let viewport: number | undefined;
  let drag: Drag | undefined;
  let touch: { x: number; y: number; offset: number } | undefined;
  let body: ElementHandle | null = null;
  const bodyRef = (handle: ElementHandle | null) => { body = handle; };
  let list: ElementHandle | null = null;
  const listRef = (handle: ElementHandle | null) => { list = handle; };
  // Every row's index, the items the virtual list windows over: made again only when the row count changes.
  let rowIndices: number[] = [];
  const rowsOf = (count: number) => {
    if (rowIndices.length !== count) rowIndices = Array.from({ length: count }, (_, index) => index);
    return rowIndices;
  };
  return props => {
    const { id, items } = props;
    const count = items.length;
    const gap = props.gap ?? 8;
    const mode = props.selectionMode ?? "single";
    const multiple = mode === "multiple";
    const follows = props.selectionFollowsFocus ?? mode === "single";
    const rtl = renderDirection(props.style?.textDirection) === "rtl";
    const overscan = props.overscan ?? 2;
    const layout = gridLayout(width ?? FALLBACK_WIDTH, count, { itemWidth: props.itemWidth, itemHeight: props.itemHeight, gap, columns: props.columns });
    // The rows' viewport, measured: the virtual list takes it as its height, so the two agree on the end.
    const viewHeight = viewport ?? props.height ?? FALLBACK_HEIGHT;
    const maxOffset = Math.max(0, layout.rows * layout.rowHeight - viewHeight);
    const offset = Math.min(scroll.get(props.offset), maxOffset);
    const selected = selection.get(props.selectedKeys);
    const chosen = selectionSet(selected);
    if (active >= count) active = count - 1;
    if (anchor >= count) anchor = -1;
    const keyOf = (index: number): GridKey => props.itemKey ? props.itemKey(items[index], index) : index;
    const cellId = (key: GridKey) => `${id}-item-${String(key)}`;
    const setSelection = (keys: GridKey[]) => {
      if (mode === "none") return;
      if (keys.length === selected.length && keys.every(key => chosen.has(key))) return;
      selection.set(props.selectedKeys, keys);
      props.onSelectionChange?.(keys);
    };
    const setOffset = (next: number) => {
      const clamped = Math.min(Math.max(0, next), maxOffset);
      if (clamped === scroll.get(props.offset)) return;
      scroll.set(props.offset, clamped);
      props.onScroll?.(clamped, maxOffset);
      // The list's `offset` moves its rows, not its viewport.
      list?.scrollTo({ y: clamped });
    };
    const reveal = (index: number) => {
      const top = Math.floor(index / layout.columns) * layout.rowHeight;
      setOffset(Math.min(Math.max(offset, top + layout.itemHeight - viewHeight), top));
    };
    const range = (from: number, to: number) => {
      const keys: GridKey[] = [];
      for (let index = Math.min(from, to); index <= Math.max(from, to); index++) keys.push(keyOf(index));
      return keys;
    };
    const toggle = (index: number) => {
      const key = keyOf(index);
      setSelection(chosen.has(key) ? selected.filter(each => each !== key) : [...selected, key]);
    };
    /** A press or key on `index`: `replace` selects it alone, `toggle` flips it, `extend` selects from the anchor to it, `add` adds that range. */
    const choose = (index: number, gesture: "replace" | "toggle" | "extend" | "add") => {
      if (mode === "none") return;
      if (!multiple) {
        setSelection([keyOf(index)]);
        anchor = index;
        return;
      }
      if (gesture === "toggle") toggle(index);
      else if (gesture === "replace") setSelection([keyOf(index)]);
      else {
        const from = anchor >= 0 ? anchor : Math.max(active, 0);
        const span = range(from, index);
        setSelection(gesture === "add" ? [...selected, ...span.filter(key => !chosen.has(key))] : span);
        return;
      }
      anchor = index;
    };
    const pageRows = Math.max(1, Math.floor(viewHeight / layout.rowHeight));
    const onKeyDown = (name: string) => {
      if (count === 0) return;
      if (name === "SelectAll") {
        if (multiple) setSelection(range(0, count - 1));
        return;
      }
      const current = active < 0 ? 0 : active;
      if (name === "Enter" || name === "ShiftEnter" || name === "ModEnter") {
        if (active >= 0) props.onItemActivate?.(items[active], active);
        return;
      }
      if (name === "Space" || name === "ShiftSpace") {
        active = current;
        choose(current, name === "ShiftSpace" ? "extend" : multiple ? "toggle" : "replace");
        return;
      }
      const { key, shift, focusOnly } = readKey(name);
      const target = gridMove(active < 0 ? -1 : active, logicalArrow(key, rtl ? "rtl" : "ltr"), layout, pageRows);
      if (target < 0) return;
      // At an edge the key keeps the active item, and still brings it back if the rows scrolled away.
      if (active >= 0 && target === active && !shift) {
        reveal(active);
        return;
      }
      const next = active < 0 ? 0 : target;
      if (shift && multiple) {
        if (anchor < 0) anchor = current;
        active = next;
        choose(next, "extend");
      } else {
        active = next;
        if (follows && !focusOnly) choose(next, "replace");
      }
      reveal(next);
    };
    const contentPoint = (x: number, y: number) => ({ x, y: y + offset });
    const onPointerDown = (event: ElementPointerEvent) => {
      if (event.button !== 0) return;
      // A finger scrolls the grid: it selects on a tap, at its release.
      if (event.pointerType === "touch") {
        touch = { x: event.windowX, y: event.windowY, offset };
        return;
      }
      const point = contentPoint(event.x, event.y);
      const index = gridIndexAt(layout, point.x, point.y, rtl, width ?? FALLBACK_WIDTH);
      const toggling = event.ctrlKey || event.metaKey;
      if (index >= 0) {
        active = index;
        choose(index, event.shiftKey ? (toggling ? "add" : "extend") : toggling ? "toggle" : "replace");
      } else if (!toggling && !event.shiftKey) {
        setSelection([]);
      }
      if (multiple) {
        drag = { x: point.x, y: point.y, base: toggling ? selection.get(props.selectedKeys) : index >= 0 && !event.shiftKey ? [keyOf(index)] : [], moved: false };
        body?.capturePointer();
      }
    };
    const onPointerUp = (event: ElementPointerEvent) => {
      const tap = touch;
      touch = undefined;
      if (event.pointerType === "touch" && tap && tap.offset === offset && Math.hypot(event.windowX - tap.x, event.windowY - tap.y) < TAP_SLOP) {
        const point = contentPoint(event.x, event.y);
        const index = gridIndexAt(layout, point.x, point.y, rtl, width ?? FALLBACK_WIDTH);
        if (index >= 0) {
          active = index;
          // Touch has no modifiers: once something is selected, taps add and remove items.
          choose(index, multiple && selected.length > 0 ? "toggle" : "replace");
        }
      }
      if (drag) {
        drag = undefined;
        body?.releasePointer();
      }
    };
    const onPointerMove = (point: { x: number; y: number }) => {
      if (!drag) return;
      const at = contentPoint(point.x, point.y);
      if (!drag.moved && Math.hypot(at.x - drag.x, at.y - drag.y) < DRAG_SLOP) return;
      drag.moved = true;
      if (point.y > viewHeight) setOffset(offset + point.y - viewHeight);
      else if (point.y < 0) setOffset(offset + point.y);
      const hit = gridItemsIn(layout, drag.x, drag.y, at.x, at.y, rtl, width ?? FALLBACK_WIDTH);
      const base = selectionSet(drag.base);
      setSelection([...drag.base, ...hit.map(keyOf).filter(key => !base.has(key))]);
      if (hit.length) active = hit[hit.length - 1]!;
      drag.to = at;
    };
    // The band in the viewport, cut off at its edges: its corners may have scrolled out of view.
    const band = (from: { x: number; y: number }, to: { x: number; y: number }): Style => {
      const viewWidth = width ?? FALLBACK_WIDTH;
      const left = Math.max(0, Math.min(from.x, to.x)), right = Math.min(viewWidth, Math.max(from.x, to.x));
      const top = Math.max(0, Math.min(from.y, to.y) - offset), bottom = Math.min(viewHeight, Math.max(from.y, to.y) - offset);
      return { left, top, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
    };
    const firstRow = Math.max(0, Math.floor(offset / layout.rowHeight) - overscan);
    const lastRow = Math.min(layout.rows, Math.ceil((offset + viewHeight) / layout.rowHeight) + overscan);
    const activeRow = active < 0 ? -1 : Math.floor(active / layout.columns);
    const activeMounted = activeRow >= firstRow && activeRow < lastRow;
    const selectable = mode !== "none";
    const renderRow = (row: number): VNode => {
      const cells: Child[] = [];
      const start = row * layout.columns;
      for (let index = start; index < Math.min(count, start + layout.columns); index++) {
        const item = items[index];
        const key = keyOf(index);
        const isSelected = chosen.has(key);
        const isActive = index === active;
        cells.push(jsx(View, {
          id: cellId(key),
          role: "gridcell",
          // One `aria` object per cell: each `aria-*` prop would copy it again.
          aria: selectable
            ? { label: props.itemLabel(item, index), colIndex: index - start + 1, selected: isSelected }
            : { label: props.itemLabel(item, index), colIndex: index - start + 1 },
          style: {
            width: layout.cellWidth,
            height: layout.itemHeight,
            shrink: 0,
            radius: theme.radius.md,
            background: isSelected ? c.selection : "#00000000",
            ...(isActive && focused ? { outlineWidth: 2, outlineColor: c.ring, outlineOffset: -2 } : {}),
          },
          children: props.renderItem(item, { index, selected: isSelected, active: isActive, focused }),
        }, key));
      }
      // A row takes its item height and the gap below it: its items sit where `gridIndexAt` finds them.
      return jsx(Row, { role: "row", aria: { rowIndex: row + 1 }, gap, style: { width: "100%", height: layout.rowHeight, padding: { bottom: gap }, align: "start" }, children: cells });
    };
    const fill = props.height === undefined;
    return jsx(View, {
      id,
      focusable: true,
      role: "grid",
      "aria-label": props.label,
      "aria-rowcount": layout.rows,
      "aria-colcount": layout.columns,
      ...(multiple ? { "aria-multiselectable": true } : {}),
      ...(activeMounted && active >= 0 ? { "aria-activedescendant": cellId(keyOf(active)) } : {}),
      onKeyDown,
      onFocus: () => {
        focused = true;
        if (active < 0 && count > 0) active = Math.min(count - 1, Math.max(0, firstRow * layout.columns));
      },
      onBlur: () => { focused = false; },
      style: {
        direction: "column",
        ...(fill ? { flex: 1, minHeight: 0 } : { height: props.height }),
        focusVisible: { outlineWidth: 2, outlineColor: c.ring, outlineOffset: 2 },
        radius: theme.radius.md,
        ...props.style,
      },
      // The rows' viewport, inside the grid's padding and border: pointer points are its own.
      children: jsx(View, {
        id: `${id}-viewport`,
        ref: bodyRef,
        onPointerDown,
        onPointerUp,
        onPointerCancel: () => {
          if (drag) body?.releasePointer();
          drag = undefined;
          touch = undefined;
        },
        ...(drag ? { onPointerMove } : {}),
        onDoubleClick: (event: ElementPointerEvent) => {
          const point = contentPoint(event.x, event.y);
          const index = gridIndexAt(layout, point.x, point.y, rtl, width ?? FALLBACK_WIDTH);
          if (index >= 0) props.onItemActivate?.(items[index], index);
        },
        onSize: (size: SizeEvent) => {
          width = size.width;
          // A virtual list needs a height: a collapsed grid keeps the last one.
          if (size.height > 0) viewport = size.height;
        },
        style: { position: "relative", direction: "column", flex: 1, minHeight: 0 },
        children: [
          count === 0
            ? jsx(View, { style: { flex: 1, align: "center", justify: "center" }, children: typeof props.empty === "string" || props.empty === undefined ? jsx(Text, { size: 13, color: c.mutedForeground, children: props.empty ?? "No items" }) : props.empty })
            : jsx(VirtualList<number>, {
                id: `${id}-rows`,
                ref: listRef,
                // grid > rowgroup > row > gridcell, as ARIA has a grid: not a list inside it.
                role: "rowgroup",
                items: rowsOf(layout.rows),
                itemHeight: layout.rowHeight,
                height: viewHeight,
                offset,
                overscan,
                keyForItem: (row: number) => row,
                onScroll: (next: number, _max: number, _info: ScrollInfo) => {
                  if (next === scroll.get(props.offset)) return;
                  scroll.set(props.offset, next);
                  props.onScroll?.(next, maxOffset);
                },
                renderItem: renderRow,
              }),
          drag?.to ? jsx(View, {
            id: `${id}-band`,
            style: {
              position: "absolute",
              ...band(drag, drag.to),
              background: "#3b82f626",
              borderWidth: 1,
              borderColor: c.ring,
              pointerEvents: "none",
            },
          }) : null,
        ],
      }),
    });
  };
});

/** See `GridViewComponent`. */
export const GridView = GridViewComponent as <T>(props: GridViewProps<T>) => VNode;
