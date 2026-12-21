import type { ScrollInfo, Style } from "./protocol";
import { jsx, type BaseProps, type Child, type DragEndEvent, type DragMoveEvent, type DragPosition, type ElementPointerEvent, type TypeAheadEvent, type VNode } from "./jsx-runtime";
import { Icon, Input, Pressable, Row, Text, View, Column, type IconName } from "./components";
import { VirtualList, fixedListTypeAhead, revealFixedItem } from "./virtual-list";
import { theme } from "./theme";
import { componentPath, currentRenderScope, logicalArrow, renderDirection, requestFocus, requestRender, scopedState } from "./render-scope";
import { activeApp } from "./device";
import { viewport } from "./viewport";
import { textAdvance } from "./canvas";
import { typeAheadMatch, typeAheadNames } from "./typeahead";
import { clickGesture, keyGesture, nextSelection, selectionAnchors, type SelectionGesture } from "./collection-selection";

const c = theme.colors;

export interface TreeNode<T = unknown> {
  id: string;
  label: string;
  children?: readonly TreeNode<T>[];
  disabled?: boolean;
  icon?: IconName;
  data?: T;
}

export interface TreeViewProps<T = unknown> extends BaseProps {
  nodes: readonly TreeNode<T>[];
  expandedIds?: readonly string[];
  /** `selectionMode="single"` (the default): the selected node. */
  selectedId?: string;
  /**
   * `"multiple"` selects several nodes (`selectedIds`, `onSelectionChange`) as a desktop tree does:
   * a click selects the node alone, Ctrl/Cmd+click toggles it, Shift+click and Shift with the
   * arrows, Home, End and the page keys select from the anchor, Ctrl/Cmd+Space toggles the focused
   * node and Ctrl/Cmd+A selects every visible one.
   */
  selectionMode?: "single" | "multiple";
  /** `selectionMode="multiple"`: the selected nodes. */
  selectedIds?: readonly string[];
  indent?: number;
  rowHeight?: number;
  onExpandedChange?: (ids: string[]) => void;
  onSelectedChange?: (id: string, node: TreeNode<T>) => void;
  /** `selectionMode="multiple"`: the whole selection after a press or key changed it, in tree order. */
  onSelectionChange?: (ids: string[]) => void;
  /** A press on a node (a plain one in `"multiple"` mode). */
  onActivate?: (id: string, node: TreeNode<T>) => void;
}

interface FlatTreeNode<T> {
  node: TreeNode<T>;
  depth: number;
  parent?: TreeNode<T>;
}

/** Checks the nodes' ids, and returns them. */
function validateTree<T>(nodes: readonly TreeNode<T>[]): Set<string> {
  const ids = new Set<string>();
  const visit = (items: readonly TreeNode<T>[]) => {
    for (const item of items) {
      if (!item.id) throw new TypeError("TreeView node ids must not be empty");
      if (ids.has(item.id)) throw new TypeError(`TreeView node ids must be unique: ${item.id}`);
      ids.add(item.id);
      if (item.children) visit(item.children);
    }
  };
  visit(nodes);
  return ids;
}

function flattenTree<T>(nodes: readonly TreeNode<T>[], expanded: ReadonlySet<string>, depth = 0, out: FlatTreeNode<T>[] = [], parent?: TreeNode<T>): FlatTreeNode<T>[] {
  for (const node of nodes) {
    out.push({ node, depth, parent });
    if (node.children?.length && expanded.has(node.id)) flattenTree(node.children, expanded, depth + 1, out, node);
  }
  return out;
}

/** Controlled desktop tree with roving keyboard focus and explicit expansion/selection state. */
export function TreeView<T>({
  nodes,
  expandedIds = [],
  selectedId,
  selectionMode = "single",
  selectedIds = [],
  indent = 18,
  rowHeight = 32,
  onExpandedChange,
  onSelectedChange,
  onSelectionChange,
  onActivate,
  style,
  id,
  ...props
}: TreeViewProps<T>): VNode {
  const ids = validateTree(nodes);
  if (!Number.isFinite(indent) || indent < 0 || !Number.isFinite(rowHeight) || rowHeight <= 0) {
    throw new RangeError("TreeView indent must be nonnegative and rowHeight must be greater than zero");
  }
  const expanded = new Set(expandedIds);
  if (expanded.size !== expandedIds.length) throw new TypeError("TreeView expandedIds must be unique");
  const visible = flattenTree(nodes, expanded);
  if (selectedId !== undefined && !ids.has(selectedId)) throw new RangeError("TreeView selectedId must reference a node");
  const multiple = selectionMode === "multiple";
  const chosen = new Set(selectedIds);
  if (chosen.size !== selectedIds.length) throw new TypeError("TreeView selectedIds must be unique");
  if (selectedIds.some(selected => !ids.has(selected))) throw new RangeError("TreeView selectedIds must reference nodes");
  const setExpanded = (nodeId: string, next: boolean) => {
    const values = new Set(expanded);
    if (next) values.add(nodeId); else values.delete(nodeId);
    onExpandedChange?.([...values]);
  };
  const scope = currentRenderScope();
  const base = id ?? componentPath();
  const rowIdOf = (nodeId: string) => `${base}-node-${nodeId}`;
  const select = (nodeId: string, gesture: SelectionGesture) => {
    const anchors = selectionAnchors();
    const order = visible.filter(entry => !entry.node.disabled).map(entry => entry.node.id);
    const next = nextSelection(order, selectedIds, anchors.get(base) as string | undefined, nodeId, gesture);
    anchors.set(base, next.anchor);
    onSelectionChange?.(next.keys);
  };
  const direction = renderDirection(style?.textDirection);
  const rtl = direction === "rtl";
  return jsx(Column, {
    ...props,
    ...(id ? { id } : {}),
    control: { role: "tree", orientation: "vertical", label: "Tree", ...(multiple ? { multiselectable: true } : {}) },
    gap: 1,
    style: { width: "100%", ...style },
    // Typing moves focus to the next visible node the text names.
    onTypeAhead: ({ query, target }: TypeAheadEvent) => {
      const index = typeAheadMatch(query, visible.length, index => visible[index]!.node.disabled ? undefined : visible[index]!.node.label,
        visible.findIndex(entry => rowIdOf(entry.node.id) === target));
      if (index >= 0) requestFocus(scope, rowIdOf(visible[index]!.node.id));
    },
    children: visible.map(({ node, depth, parent }) => {
      const hasChildren = !!node.children?.length;
      const isExpanded = hasChildren && expanded.has(node.id);
      const selected = multiple ? chosen.has(node.id) : node.id === selectedId;
      const rowId = rowIdOf(node.id);
      return jsx(Pressable, {
        id: rowId,
        disabled: node.disabled,
        control: { role: "treeitem", label: node.label, selected, ...(hasChildren ? { expanded: isExpanded } : {}) },
        onClick: (event?: ElementPointerEvent) => {
          if (!multiple) {
            onSelectedChange?.(node.id, node);
            onActivate?.(node.id, node);
            return;
          }
          const gesture = clickGesture(event);
          select(node.id, gesture);
          if (gesture === "replace") onActivate?.(node.id, node);
        },
        // WAI-ARIA tree: Right opens a closed node, then goes to its first child; Left closes an
        // open node, else goes to its parent (the other way round right-to-left).
        onKeyDown: (pressed: string) => {
          const key = logicalArrow(pressed, direction);
          if (key === "ArrowRight" && hasChildren) {
            if (!isExpanded) setExpanded(node.id, true);
            else requestFocus(scope, rowIdOf(node.children![0]!.id));
          } else if (key === "ArrowLeft") {
            if (isExpanded) setExpanded(node.id, false);
            else if (parent) requestFocus(scope, rowIdOf(parent.id));
          } else if (multiple) {
            const gesture = keyGesture(key);
            if (gesture) select(node.id, gesture);
          }
        },
        style: {
          height: rowHeight,
          minHeight: rowHeight,
          shrink: 0,
          direction: "row",
          align: "center",
          gap: 6,
          padding: rtl ? { right: 6 + depth * indent, left: 8 } : { left: 6 + depth * indent, right: 8 },
          radius: theme.radius.sm,
          background: selected ? c.muted : "#00000000",
          hover: { background: c.muted },
          disabled: { foreground: c.disabledForeground },
        },
        children: [
          hasChildren
            ? jsx(Pressable, {
                id: `${rowId}-toggle`,
                focusable: false,
                control: { role: "button", label: `${isExpanded ? "Collapse" : "Expand"} ${node.label}` },
                onClick: () => setExpanded(node.id, !isExpanded),
                style: { width: 20, height: 20, align: "center", justify: "center", background: "#00000000" },
                children: jsx(Icon, { name: isExpanded ? "chevron-down" : rtl ? "chevron-left" : "chevron-right", size: 13 }),
              })
            : jsx(View, { style: { width: 20, height: 20, shrink: 0 } }),
          node.icon ? jsx(Icon, { name: node.icon, size: 15, color: node.disabled ? c.disabledForeground : c.foreground }) : null,
          jsx(Text, { size: 13, color: node.disabled ? c.disabledForeground : c.foreground, children: node.label }),
        ],
      }, node.id);
    }),
  });
}

export type DataGridKey = string | number;
export type DataGridSortDirection = "asc" | "desc";
export interface DataGridSort {
  column: string;
  direction: DataGridSortDirection;
}
/** How focus leaves a cell whose edit commits: Enter goes `down`, Shift+Enter `up`, Tab `next`, Shift+Tab `previous`. */
export type DataGridEditMove = "down" | "up" | "next" | "previous" | "stay";
/** What a column's `editor` renders from: the edit under way and what ends it. */
export interface DataGridEditor<T> {
  row: T;
  index: number;
  column: string;
  /** The value being edited: what typing started the edit with, else the column's `editValue`, else its value. */
  value: unknown;
  /** What `validate` said of the last commit, until the value changes. */
  error?: string;
  /** The id of the editor's field: the grid focuses it as the edit starts. */
  id: string;
  /** The field's accessible name: the column and the row. */
  label: string;
  onChange: (value: unknown) => void;
  /** Validates the value, hands it to `onCommit`, then moves focus (`stay`: back to the cell). An error keeps the edit open. */
  commit: (move?: DataGridEditMove) => void;
  /** Ends the edit, the cell as it was (Escape). */
  cancel: () => void;
}
/** An edit `onCommit` receives: the row (its source index and key), the column and the value. */
export interface DataGridCommit<T> {
  row: T;
  index: number;
  key: DataGridKey;
  column: string;
  value: unknown;
}
export interface DataGridColumn<T> {
  key: string;
  header: Child;
  value?: (row: T, index: number) => unknown;
  render?: (row: T, index: number) => Child;
  width?: Style["width"];
  align?: Style["align"];
  sortable?: boolean;
  searchable?: boolean;
  compare?: (a: T, b: T) => number;
  /**
   * Its width changes (`onColumnResize`) as its header's end edge is dragged, to fit its widest
   * text when the edge is double-clicked, or by 10 px with Ctrl+Left/Right (Option on macOS)
   * while its header has focus. Needs a numeric `width`; the grid then scrolls sideways.
   */
  resizable?: boolean;
  /** The narrowest a resize takes it, and, in a grid that scrolls sideways, a column without a numeric width (48 px by default). */
  minWidth?: number;
  /** The widest a resize takes it. */
  maxWidth?: number;
  /**
   * Keeps it at the grid's start (left, right to left on the right) or end edge while the other
   * columns scroll sideways under it; frozen columns show first and last. Needs a numeric `width`.
   */
  frozen?: "start" | "end";
  /** Its header drags onto another column's to move it there, or Shift+Left/Right moves it while its header has focus (`onColumnReorder`), among the columns frozen as it is. */
  reorderable?: boolean;
  /**
   * Its cells edit in place: F2, Enter, a double click or typing starts an edit, Escape cancels it,
   * Enter and Tab commit it (`onCommit`) and move on. Cells then take focus one by one, as a
   * spreadsheet's do: the arrows, Home/End and the page keys move between them.
   */
  editable?: boolean | ((row: T, index: number) => boolean);
  /** The value an edit starts from: the column's value by default. */
  editValue?: (row: T, index: number) => unknown;
  /**
   * Checks a value before it commits: a message refuses it, keeping the edit open with that error
   * shown; `undefined` or `""` takes it. Refused as focus leaves the field (a press elsewhere, Tab),
   * the edit ends as Escape ends it, the message said.
   */
  validate?: (value: unknown, row: T, index: number) => string | undefined;
  /** Renders the edit in place of the default text field (its field takes `editor.id`). */
  editor?: (editor: DataGridEditor<T>) => Child;
}
export interface DataGridProps<T> extends BaseProps {
  columns: readonly DataGridColumn<T>[];
  rows: readonly T[];
  rowKey: (row: T, index: number) => DataGridKey;
  height?: number;
  rowHeight?: number;
  offset?: number;
  overscan?: number;
  sort?: DataGridSort;
  sortMode?: "local" | "manual";
  filter?: string;
  filterMode?: "local" | "manual";
  selectionMode?: "none" | "single" | "multiple";
  selectedKeys?: readonly DataGridKey[];
  empty?: Child;
  onSortChange?: (sort: DataGridSort | undefined) => void;
  onSelectionChange?: (keys: DataGridKey[]) => void;
  onRowActivate?: (row: T, index: number) => void;
  onScroll?: (offset: number, max: number, info: ScrollInfo) => void;
  /** A `resizable` column's new width, rounded to a pixel within its `minWidth` and `maxWidth`. */
  onColumnResize?: (column: string, width: number) => void;
  /** Every column's key in its new order, after a `reorderable` one moved. */
  onColumnReorder?: (columns: string[]) => void;
  /** An `editable` column's cell committed a value `validate` took. */
  onCommit?: (commit: DataGridCommit<T>) => void;
}

interface GridEntry<T> {
  row: T;
  sourceIndex: number;
  key: DataGridKey;
}

function gridValue<T>(column: DataGridColumn<T>, row: T, index: number): unknown {
  if (column.value) return column.value(row, index);
  if (row && typeof row === "object" && column.key in (row as Record<string, unknown>)) {
    return (row as Record<string, unknown>)[column.key];
  }
  return undefined;
}

function gridCell<T>(column: DataGridColumn<T>, entry: GridEntry<T>): Child {
  const value = column.render?.(entry.row, entry.sourceIndex) ?? gridValue(column, entry.row, entry.sourceIndex);
  if (value == null) return jsx(Text, { size: 13, children: "" });
  if (typeof value === "string" || typeof value === "number") return jsx(Text, { size: 13, children: value });
  if (typeof value === "boolean") return jsx(Text, { size: 13, children: String(value) });
  if (typeof value === "object" && "type" in (value as object)) return value as Child;
  return jsx(Text, { size: 13, children: String(value) });
}

declare const TARVE_TXIKI_PLATFORM: "win32" | "linux" | undefined;

const gridTextSort = { numeric: true, sensitivity: "base" } as const;
let compareGridText: Intl.Collator["compare"] | null | undefined;

function compareGridValues(a: unknown, b: unknown): number {
  if (a == null && b == null) return 0;
  if (a == null) return -1;
  if (b == null) return 1;
  if (typeof a === "number" && typeof b === "number") return a - b;
  if (typeof a === "boolean" && typeof b === "boolean") return Number(a) - Number(b);
  // txiki.js's localeCompare ignores these options, unlike its Intl shim's Collator;
  // its grids keep the localeCompare order, as do Node builds without Intl.
  if (compareGridText === undefined) {
    compareGridText = typeof TARVE_TXIKI_PLATFORM === "undefined" && typeof Intl !== "undefined"
      ? new Intl.Collator(undefined, gridTextSort).compare
      : null;
  }
  const left = String(a), right = String(b);
  return compareGridText === null
    ? left.localeCompare(right, undefined, gridTextSort)
    : compareGridText(left, right);
}

/** Virtualized controlled data grid with local/manual sort, filtering and row selection. */
export function DataGrid<T>({
  columns,
  rows,
  rowKey,
  height = 360,
  rowHeight = 40,
  offset = 0,
  overscan = 3,
  sort,
  sortMode = "local",
  filter = "",
  filterMode = "local",
  selectionMode = "none",
  selectedKeys = [],
  empty = "No results.",
  onSortChange,
  onSelectionChange,
  onRowActivate,
  onScroll = () => {},
  onColumnResize,
  onColumnReorder,
  onCommit,
  style,
  id,
  ...props
}: DataGridProps<T>): VNode {
  if (columns.length === 0) throw new RangeError("DataGrid requires at least one column");
  if (new Set(columns.map(column => column.key)).size !== columns.length) throw new TypeError("DataGrid column keys must be unique");
  let wide = false, editing = false, reordering = false;
  for (const column of columns) {
    if (column.frozen !== undefined || column.resizable) {
      if (column.frozen !== undefined && column.frozen !== "start" && column.frozen !== "end") throw new TypeError(`DataGrid column ${column.key}: frozen must be "start" or "end"`);
      if (typeof column.width !== "number" || !Number.isFinite(column.width) || column.width < 0) {
        throw new RangeError(`DataGrid column ${column.key}: a frozen or resizable column needs a numeric width`);
      }
      wide = true;
    }
    if (column.minWidth !== undefined || column.maxWidth !== undefined) {
      const min = column.minWidth ?? 0, max = column.maxWidth ?? Infinity;
      if (!Number.isFinite(min) || min < 0 || Number.isNaN(max) || max < min) throw new RangeError(`DataGrid column ${column.key}: minWidth and maxWidth must be nonnegative, the min no wider`);
    }
    if (column.editable) editing = true;
    if (column.reorderable) reordering = true;
  }
  if (![height, rowHeight, offset, overscan].every(Number.isFinite) || height <= 0 || rowHeight <= 0 || offset < 0 || overscan < 0 || !Number.isInteger(overscan)) {
    throw new RangeError("DataGrid requires positive height/rowHeight, nonnegative offset and integer overscan");
  }
  if (sort && !columns.some(column => column.key === sort.column && column.sortable)) {
    throw new RangeError("DataGrid sort must reference a sortable column");
  }
  const selectedTokens = new Set(selectedKeys.map(key => `${typeof key}:${String(key)}`));
  if (selectedTokens.size !== selectedKeys.length) throw new TypeError("DataGrid selectedKeys must be unique");
  const entries: GridEntry<T>[] = rows.map((row, sourceIndex) => ({ row, sourceIndex, key: rowKey(row, sourceIndex) }));
  const rowTokens = new Set<string>();
  for (const entry of entries) {
    const token = `${typeof entry.key}:${String(entry.key)}`;
    if (rowTokens.has(token)) throw new TypeError(`DataGrid row keys must be unique: ${String(entry.key)}`);
    rowTokens.add(token);
  }
  let visible = entries;
  const needle = filter.trim().toLocaleLowerCase();
  if (needle && filterMode === "local") {
    const searchable = columns.filter(column => column.searchable !== false);
    visible = visible.filter(entry => searchable.some(column => String(gridValue(column, entry.row, entry.sourceIndex) ?? "").toLocaleLowerCase().includes(needle)));
  }
  if (sort && sortMode === "local") {
    const column = columns.find(candidate => candidate.key === sort.column)!;
    const direction = sort.direction === "asc" ? 1 : -1;
    if (column.compare) {
      visible = [...visible].sort((a, b) => direction * (column.compare?.(a.row, b.row)
        ?? compareGridValues(gridValue(column, a.row, a.sourceIndex), gridValue(column, b.row, b.sourceIndex))));
    } else {
      const shown = visible;
      const values = shown.map(entry => gridValue(column, entry.row, entry.sourceIndex));
      const order = shown.map((_, index) => index).sort((a, b) => direction * compareGridValues(values[a], values[b]));
      visible = order.map(index => shown[index]!);
    }
  }
  const multiple = selectionMode === "multiple";
  const base = id ?? componentPath();
  const select = (entry: GridEntry<T>, gesture: SelectionGesture) => {
    if (selectionMode === "none") return;
    if (!multiple) {
      onSelectionChange?.(selectedTokens.has(`${typeof entry.key}:${String(entry.key)}`) ? [] : [entry.key]);
      return;
    }
    const anchors = selectionAnchors();
    const next = nextSelection(visible.map(shown => shown.key), selectedKeys, anchors.get(base) as DataGridKey | undefined, entry.key, gesture);
    anchors.set(base, next.anchor);
    onSelectionChange?.(next.keys);
  };
  if (wide || editing || reordering) {
    return gridWithColumnFeatures({
      props, id, base, style, columns, rows, visible, selectedTokens, select, wide, editing, reordering,
      height, rowHeight, offset, overscan, sort, selectionMode, empty,
      onSortChange, onRowActivate, onScroll, onColumnResize, onColumnReorder, onCommit,
    });
  }
  const firstColumn = columns[0]!;
  const header = jsx(Row, {
    ...(id ? { id: `${id}-header` } : {}),
    style: { width: "100%", height: 38, shrink: 0, borderWidth: { bottom: 1 }, borderColor: c.border, background: "#00000000" },
    children: columns.map(column => {
      const active = sort?.column === column.key;
      const content: Child = [
        typeof column.header === "string" || typeof column.header === "number"
          ? jsx(Text, { size: 12, weight: 600, color: c.mutedForeground, children: column.header })
          : column.header,
        active ? jsx(Text, { size: 11, color: c.mutedForeground, children: sort!.direction === "asc" ? "↑" : "↓" }) : null,
      ];
      // The header cell lays its label out in a row, so the column's horizontal alignment is `justify` here
      // (body cells are columns, where it is `align`).
      const justify = column.align === "center" || column.align === "end" ? column.align : "start" as const;
      const common = { style: { width: column.width, flex: column.width === undefined ? 1 : undefined, minWidth: 0, height: "100%", padding: { left: 10, right: 10 }, direction: "row" as const, align: "center" as const, justify, gap: 5 } };
      if (!column.sortable) return jsx(Row, { ...common, children: content }, column.key);
      return jsx(Pressable, {
        ...(id ? { id: `${id}-sort-${column.key}` } : {}),
        control: {
          role: "button",
          label: `Sort by ${typeof column.header === "string" ? column.header : column.key}`,
          ...(active ? { sortDirection: sort!.direction === "asc" ? "ascending" as const : "descending" as const } : {}),
        },
        onClick: () => onSortChange?.(!active ? { column: column.key, direction: "asc" }
          : sort!.direction === "asc" ? { column: column.key, direction: "desc" } : undefined),
        ...common,
        style: {
          ...common.style,
          // Table cells are square: Pressable's default rounding reads as a button.
          radius: 0,
          background: "#00000000",
          hover: { background: c.muted },
          focus: { outlineWidth: 0, outlineStyle: "none" },
        },
        children: content,
      }, column.key);
    }),
  });
  const bodyHeight = Math.max(rowHeight, height - 38);
  const rowNames = typeAheadNames(rows, `${base}\0${firstColumn.key}`, index => String(gridValue(firstColumn, rows[index]!, index) ?? ""));
  const body = visible.length === 0
    ? jsx(View, { ...(id ? { id: `${id}-empty` } : {}), style: { height: bodyHeight, align: "center", justify: "center" },
        children: typeof empty === "string" || typeof empty === "number" ? jsx(Text, { size: 13, color: c.mutedForeground, children: empty }) : empty })
    : jsx(VirtualList<GridEntry<T>>, {
        ...(id ? { id: `${id}-body` } : {}),
        items: visible,
        itemHeight: rowHeight,
        height: bodyHeight,
        offset,
        overscan,
        keyForItem: (entry: GridEntry<T>) => entry.key,
        onScroll,
        // Typing moves focus to the next row whose first column the text names, read once per
        // `rows` array and first column key, in any order the grid shows them.
        ...{ onTypeAhead: fixedListTypeAhead(visible.length, (index, needle) => rowNames(visible[index]!.sourceIndex, needle),
          index => `${base}-row-${String(visible[index]!.key)}`, { itemHeight: rowHeight, height: bodyHeight, offset, overscan, onScroll }) },
        renderItem: (entry: GridEntry<T>) => {
          const token = `${typeof entry.key}:${String(entry.key)}`;
          const selected = selectedTokens.has(token);
          const selectable = selectionMode !== "none";
          return jsx(Pressable, {
            id: `${base}-row-${String(entry.key)}`,
            ...(selectable ? { rovingGroup: true } : {}),
            control: selectable
              ? { role: "option", label: `Row ${entry.sourceIndex + 1}`, selected }
              : { role: "row", label: `Row ${entry.sourceIndex + 1}` },
            onClick: (event?: ElementPointerEvent) => { select(entry, clickGesture(event)); onRowActivate?.(entry.row, entry.sourceIndex); },
            ...(multiple ? { onKeyDown: (key: string) => {
              const gesture = keyGesture(key);
              if (gesture) select(entry, gesture);
            } } : {}),
            style: { width: "100%", height: rowHeight, shrink: 0, direction: "row", radius: 0, background: selected ? c.muted : "#00000000", hover: { background: c.muted }, borderWidth: { bottom: 1 }, borderColor: c.border },
            children: columns.map(column => jsx(View, {
              style: { width: column.width, flex: column.width === undefined ? 1 : undefined, minWidth: 0, height: "100%", padding: { left: 10, right: 10 }, align: column.align ?? "start", justify: "center" },
              children: gridCell(column, entry),
            }, column.key)),
          });
        },
      });
  return jsx(Column, {
    ...props,
    ...(id ? { id } : {}),
    control: { role: "grid", orientation: "vertical", label: "Data grid", ...(multiple ? { multiselectable: true } : {}) },
    style: { width: "100%", height, borderWidth: 1, borderColor: c.border, radius: theme.radius.md, background: c.card, ...style },
    children: [header, body],
  });
}

const HEADER_HEIGHT = 38;
/** The narrowest a resize takes a column, and a column without a numeric width in a grid that scrolls sideways. */
const DEFAULT_MIN_WIDTH = 48;
/** How far Ctrl/Option with Left or Right resizes a column. */
const RESIZE_STEP = 10;
/** How wide a column's resize handle takes presses, centred on its end edge. */
const RESIZE_HIT = 8;
/** Where focus goes from an editor's key as its edit commits. */
const EDIT_KEYS: Record<string, DataGridEditMove> = { Enter: "down", ShiftEnter: "up", Tab: "next", ShiftTab: "previous" };

/**
 * An open edit; `row` and `at` are where its cell last showed, its row's index among the rows
 * shown then (`order`) and its column's index.
 */
interface GridEdit { token: string; column: string; row: number; at: number; order: readonly { key: DataGridKey }[]; value: unknown; error?: string }
/**
 * A grid's own state between renders: the open edit, the edge being dragged, the header dragged
 * over another and the last type-ahead string typed on its cells.
 */
interface GridUi {
  edit?: GridEdit;
  resize?: { column: string; width: number; x: number; last: number };
  drag?: { column: string; over: string | null };
  typed?: string;
}

const GRID_UI = Symbol("tarve.dataGridUi");
function gridUi(base: string): GridUi {
  const grids = scopedState(GRID_UI, () => new Map<string, GridUi>());
  let ui = grids.get(base);
  if (!ui) grids.set(base, ui = {});
  return ui;
}

function columnName<T>(column: DataGridColumn<T>): string {
  return typeof column.header === "string" || typeof column.header === "number" ? String(column.header) : column.key;
}

/** `key` as a left-to-right grid takes it: right to left, Left and Right swap, alone and with Shift or the word modifier. */
function mirroredKey(key: string, rtl: boolean): string {
  if (!rtl) return key;
  if (key.endsWith("Left")) return `${key.slice(0, -4)}Right`;
  if (key.endsWith("Right")) return `${key.slice(0, -5)}Left`;
  return key;
}

/** Screen readers speak `text` (`app.announce`). */
function say(text: string, assertive = false): void {
  activeApp().announce(text, assertive ? { politeness: "assertive" } : undefined);
}

interface GridFeatures<T> {
  props: BaseProps;
  id: string | undefined;
  base: string;
  style: Style | undefined;
  columns: readonly DataGridColumn<T>[];
  rows: readonly T[];
  visible: GridEntry<T>[];
  selectedTokens: Set<string>;
  select: (entry: GridEntry<T>, gesture: SelectionGesture) => void;
  wide: boolean;
  editing: boolean;
  reordering: boolean;
  height: number;
  rowHeight: number;
  offset: number;
  overscan: number;
  sort: DataGridSort | undefined;
  selectionMode: NonNullable<DataGridProps<T>["selectionMode"]>;
  empty: Child;
  onSortChange: DataGridProps<T>["onSortChange"];
  onRowActivate: DataGridProps<T>["onRowActivate"];
  onScroll: NonNullable<DataGridProps<T>["onScroll"]>;
  onColumnResize: DataGridProps<T>["onColumnResize"];
  onColumnReorder: DataGridProps<T>["onColumnReorder"];
  onCommit: DataGridProps<T>["onCommit"];
}

/**
 * A DataGrid with resizable, frozen, reorderable or editable columns. Frozen or resizable ones
 * make it scroll sideways, its header sticking to the top inside the scroll and its frozen
 * columns to its sides; editable ones give each cell keyboard focus (WAI-ARIA grid).
 */
function gridWithColumnFeatures<T>(g: GridFeatures<T>): VNode {
  const { columns, visible, rows, base, id, wide, rowHeight, height, sort, selectedTokens, select } = g;
  const cellFocus = g.editing;
  const scope = currentRenderScope();
  const ui = gridUi(base);
  const rtl = renderDirection(g.style?.textDirection) === "rtl";
  const multiple = g.selectionMode === "multiple";
  const selectable = g.selectionMode !== "none";
  const startSide = rtl ? "right" : "left", endSide = rtl ? "left" : "right";
  // Frozen columns show first and last, each group in the order `columns` gives.
  const shown = [...columns.filter(column => column.frozen === "start"), ...columns.filter(column => column.frozen === undefined), ...columns.filter(column => column.frozen === "end")];
  // Where each frozen column sticks: its side, how far in from it, and the side a border parts it from the scrolling ones.
  const stuck = new Map<string, { side: "left" | "right"; inset: number; edge?: "left" | "right" }>();
  let inset = 0;
  for (let index = 0; index < shown.length && shown[index]!.frozen === "start"; index++) {
    const column = shown[index]!;
    stuck.set(column.key, { side: startSide, inset, ...(shown[index + 1]?.frozen === "start" ? {} : { edge: endSide }) });
    inset += column.width as number;
  }
  inset = 0;
  for (let index = shown.length - 1; index >= 0 && shown[index]!.frozen === "end"; index--) {
    const column = shown[index]!;
    stuck.set(column.key, { side: endSide, inset, ...(shown[index - 1]?.frozen === "end" ? {} : { edge: startSide }) });
    inset += column.width as number;
  }
  let contentWidth = 0;
  for (const column of shown) contentWidth += typeof column.width === "number" ? column.width : column.minWidth ?? DEFAULT_MIN_WIDTH;
  const sizeOf = (column: DataGridColumn<T>): Style => !wide
    ? { width: column.width, flex: column.width === undefined ? 1 : undefined, minWidth: 0 }
    : typeof column.width === "number" ? { width: column.width, shrink: 0, minWidth: 0 }
    : { width: column.width, flex: column.width === undefined ? 1 : undefined, minWidth: column.minWidth ?? DEFAULT_MIN_WIDTH };
  // A frozen cell is opaque: the cells scrolling under it do not show through, nor what they raise
  // (`zIndex`: a resize handle, an edit's error) over their neighbours.
  const pinned = (column: DataGridColumn<T>, background: string, zIndex?: number): Style => {
    const at = stuck.get(column.key);
    if (!at) return {};
    return {
      position: "sticky", ...(at.side === "left" ? { left: at.inset } : { right: at.inset }), background,
      ...(at.edge ? { borderWidth: at.edge === "left" ? { left: 1 } : { right: 1 }, borderColor: c.border } : {}),
      ...(zIndex === undefined ? {} : { zIndex }),
    };
  };

  const headId = (key: string) => `${base}-head-${key}`;
  const rowId = (entry: GridEntry<T>) => `${base}-row-${String(entry.key)}`;
  const cellId = (entry: GridEntry<T>, column: DataGridColumn<T>) => `${base}-cell-${String(entry.key)}-${column.key}`;
  const tokenOf = (entry: { key: DataGridKey }) => `${typeof entry.key}:${String(entry.key)}`;
  const editorId = `${base}-editor`;
  const headerHeight = wide ? HEADER_HEIGHT : 0;
  const bodyHeight = Math.max(rowHeight, height - HEADER_HEIGHT);
  const listHeight = wide ? bodyHeight + HEADER_HEIGHT : bodyHeight;
  const page = Math.max(1, Math.floor(bodyHeight / rowHeight));
  const list = { itemHeight: rowHeight, height: listHeight, offset: g.offset, overscan: g.overscan, onScroll: g.onScroll, headerHeight };
  /** The offset the list shows: `offset`, within how far its rows scroll. */
  const scrolled = Math.min(g.offset, Math.max(0, headerHeight + visible.length * rowHeight - listHeight));

  const headerFocus = (column: DataGridColumn<T>) => cellFocus || column.sortable === true || column.reorderable === true || column.resizable === true;
  /** Focuses the first header from `index` on, `step` by `step`, that takes focus. */
  const focusHeader = (index: number, step: 1 | -1) => {
    for (let at = index; at >= 0 && at < shown.length; at += step) {
      if (headerFocus(shown[at]!)) return requestFocus(scope, headId(shown[at]!.key));
    }
  };
  const focusRow = (index: number) => {
    revealFixedItem(visible.length, index, list);
    requestFocus(scope, rowId(visible[index]!));
  };
  /**
   * Focuses column `at`'s cell in row `index` (the nearest row there is), scrolling it into view.
   * Returns the offset that shows it (`offset` without one).
   */
  const focusCell = (index: number, at: number): number => {
    const column = shown[at];
    if (!column || visible.length === 0) return g.offset;
    const row = Math.max(0, Math.min(visible.length - 1, index));
    const shows = revealFixedItem(visible.length, row, list);
    requestFocus(scope, cellId(visible[row]!, column));
    return shows;
  };

  const resize = (column: DataGridColumn<T>, width: number): number => {
    const next = Math.round(Math.min(column.maxWidth ?? Infinity, Math.max(column.minWidth ?? DEFAULT_MIN_WIDTH, width)));
    if (next !== column.width) g.onColumnResize?.(column.key, next);
    return next;
  };
  const sayWidth = (column: DataGridColumn<T>, width: number) => say(`${columnName(column)} column, ${width} pixels wide`);
  /**
   * The width that shows the column's widest text whole, as its cells lay it out (at the system's
   * text size): its header's, or a value of the rows in view (as a browser's grid fits a column:
   * measuring every row of a long one would take seconds).
   */
  const fit = (column: DataGridColumn<T>): number => {
    const family = theme.font.family;
    const scale = viewport().fontScale;
    let widest = typeof column.header === "string" || typeof column.header === "number" ? textAdvance(String(column.header), 12 * scale, 600, family) : 0;
    if (column.sortable) widest += 5 + textAdvance("↓", 11 * scale, 400, family);
    const first = Math.floor(scrolled / rowHeight), last = Math.min(visible.length, Math.ceil((scrolled + listHeight - headerHeight) / rowHeight));
    const seen = new Set<string>();
    for (let index = first; index < last; index++) {
      const entry = visible[index]!;
      const value = gridValue(column, entry.row, entry.sourceIndex);
      if (value == null) continue;
      const text = String(value);
      if (seen.has(text)) continue;
      seen.add(text);
      widest = Math.max(widest, textAdvance(text, 13 * scale, 400, family));
    }
    return Math.ceil(widest) + 20;
  };
  const moveColumn = (column: DataGridColumn<T>, to: number) => {
    const from = shown.indexOf(column);
    const target = shown[to];
    if (!target || to === from || target.frozen !== column.frozen) return;
    const order = shown.map(other => other.key);
    order.splice(from, 1);
    order.splice(to, 0, column.key);
    g.onColumnReorder?.(order);
    say(`${columnName(column)} column moved to position ${to + 1} of ${order.length}`);
  };

  const resizeHandle = (column: DataGridColumn<T>) => jsx(Pressable, {
    id: `${base}-resize-${column.key}`,
    focusable: false,
    draggable: true,
    "aria-hidden": true,
    onDragStart: ({ x }: DragPosition) => { ui.resize = { column: column.key, width: column.width as number, x, last: column.width as number }; },
    onDragMove: ({ x }: DragMoveEvent) => {
      const held = ui.resize;
      if (held?.column === column.key) held.last = resize(column, held.width + (rtl ? held.x - x : x - held.x));
    },
    // Escape puts it back as it was.
    onDragEnd: ({ cancelled }: DragEndEvent) => {
      const held = ui.resize;
      if (held?.column !== column.key) return;
      ui.resize = undefined;
      sayWidth(column, cancelled ? resize(column, held.width) : held.last);
    },
    onDoubleClick: () => sayWidth(column, resize(column, fit(column))),
    // Centred on the column's end edge, over the next column's header too (raised over it), so
    // a press either side of the edge resizes rather than takes the header.
    style: {
      position: "absolute", top: 0, ...(endSide === "right" ? { right: -RESIZE_HIT / 2 } : { left: -RESIZE_HIT / 2 }), width: RESIZE_HIT, height: "100%",
      zIndex: 1, radius: 0, cursor: "col-resize", background: "#00000000", hover: { background: c.border },
    },
  }, "resize");

  const headerKey = (column: DataGridColumn<T>, at: number, pressed: string) => {
    const key = mirroredKey(pressed, rtl);
    switch (key) {
      case "ArrowLeft": return focusHeader(at - 1, -1);
      case "ArrowRight": return focusHeader(at + 1, 1);
      case "Home": return focusHeader(0, 1);
      case "End": return focusHeader(shown.length - 1, -1);
      case "ArrowDown":
        if (visible.length === 0) return;
        return cellFocus ? focusCell(0, at) : focusRow(0);
      case "ShiftArrowLeft": case "ShiftArrowRight":
        if (column.reorderable) moveColumn(column, at + (key === "ShiftArrowRight" ? 1 : -1));
        return;
      case "WordLeft": case "WordRight":
        if (column.resizable) sayWidth(column, resize(column, (column.width as number) + (key === "WordRight" ? RESIZE_STEP : -RESIZE_STEP)));
        return;
    }
  };

  const dragFrom = ui.drag ? shown.findIndex(column => column.key === ui.drag!.column) : -1;
  const headerCell = (column: DataGridColumn<T>, at: number): VNode => {
    const active = sort?.column === column.key;
    // The header cell lays its label out in a row, so the column's horizontal alignment is `justify` here.
    const justify = column.align === "center" || column.align === "end" ? column.align : "start" as const;
    // A header dragged over this one goes to its place: a bar on the side it lands.
    const over = dragFrom >= 0 && dragFrom !== at && ui.drag!.over === headId(column.key) && shown[dragFrom]!.frozen === column.frozen;
    const marker: Style = over ? { borderWidth: (at > dragFrom) === rtl ? { left: 2 } : { right: 2 }, borderColor: c.primary } : {};
    const control = {
      role: "columnheader" as const,
      label: columnName(column),
      ...(active ? { sortDirection: sort!.direction === "asc" ? "ascending" as const : "descending" as const } : {}),
    };
    const content: Child = [
      typeof column.header === "string" || typeof column.header === "number"
        ? jsx(Text, { size: 12, weight: 600, color: c.mutedForeground, children: column.header })
        : column.header,
      active ? jsx(Text, { size: 11, color: c.mutedForeground, children: sort!.direction === "asc" ? "↑" : "↓" }) : null,
      column.resizable ? resizeHandle(column) : null,
    ];
    const style: Style = {
      ...sizeOf(column), height: "100%", padding: { left: 10, right: 10 }, direction: "row", align: "center", justify, gap: 5,
      ...pinned(column, c.card, 2), ...marker,
    };
    const common = {
      id: headId(column.key),
      control,
      ...(cellFocus ? { aria: { colIndex: at + 1 } } : {}),
      ...(g.reordering ? { dropTarget: true } : {}),
    };
    if (!headerFocus(column)) return jsx(View, { ...common, style, children: content }, column.key);
    // The headers that take focus are one Tab stop, the arrows moving between them.
    return jsx(Pressable, {
      ...common,
      rovingGroup: true,
      ...(column.sortable ? {
        onClick: () => g.onSortChange?.(!active ? { column: column.key, direction: "asc" }
          : sort!.direction === "asc" ? { column: column.key, direction: "desc" } : undefined),
      } : {}),
      ...(column.reorderable ? {
        draggable: true,
        onDragMove: ({ over: target }: DragMoveEvent) => {
          if (ui.drag?.column === column.key && ui.drag.over === target) return;
          ui.drag = { column: column.key, over: target };
          requestRender(scope);
        },
        onDragEnd: ({ target, cancelled }: DragEndEvent) => {
          ui.drag = undefined;
          requestRender(scope);
          if (cancelled || !target) return;
          const to = shown.findIndex(other => headId(other.key) === target);
          if (to >= 0) moveColumn(column, to);
        },
      } : {}),
      onKeyDown: (key: string) => headerKey(column, at, key),
      style: { ...style, radius: 0, background: stuck.has(column.key) ? c.card : "#00000000", hover: { background: c.muted } },
      children: content,
    }, column.key);
  };
  // Raised over the rows scrolling under it, and what they raise.
  const header = jsx(Row, {
    ...(id ? { id: `${id}-header` } : {}),
    control: { role: "row" },
    ...(cellFocus ? { aria: { rowIndex: 1 } } : {}),
    style: { width: "100%", height: HEADER_HEIGHT, shrink: 0, borderWidth: { bottom: 1 }, borderColor: c.border, background: wide ? c.card : "#00000000",
      ...(wide ? { zIndex: 3 } : {}) },
    children: shown.map(headerCell),
  });

  const editable = (column: DataGridColumn<T>, entry: GridEntry<T>) =>
    typeof column.editable === "function" ? column.editable(entry.row, entry.sourceIndex) : column.editable === true;
  const editOf = (entry: GridEntry<T>, column: DataGridColumn<T>) => {
    const edit = ui.edit;
    return edit !== undefined && edit.token === tokenOf(entry) && edit.column === column.key ? edit : undefined;
  };
  const startEdit = (entry: GridEntry<T>, index: number, column: DataGridColumn<T>, at: number, typed?: string) => {
    ui.edit = {
      token: tokenOf(entry), column: column.key, row: index, at, order: visible,
      value: typed ?? (column.editValue ? column.editValue(entry.row, entry.sourceIndex) : gridValue(column, entry.row, entry.sourceIndex)),
    };
    requestFocus(scope, editorId);
  };
  /** Commits the cell's open edit, if `validate` takes it, then moves focus (`blur`: leaves it where it went). */
  const commit = (entry: GridEntry<T>, index: number, column: DataGridColumn<T>, at: number, move: DataGridEditMove | "blur") => {
    const edit = editOf(entry, column);
    if (edit) {
      const error = column.validate?.(edit.value, entry.row, entry.sourceIndex);
      if (error) {
        // Focus went elsewhere: the edit ends rather than stay open in a field without it.
        if (move === "blur") {
          ui.edit = undefined;
          requestRender(scope);
          say(`${error}. Edit cancelled`, true);
          return;
        }
        if (error !== edit.error) say(error, true);
        edit.error = error;
        requestFocus(scope, editorId);
        return;
      }
      ui.edit = undefined;
      requestRender(scope);
      g.onCommit?.({ row: entry.row, index: entry.sourceIndex, key: entry.key, column: column.key, value: edit.value });
      say(`${columnName(column)} changed to ${String(edit.value ?? "")}`);
    }
    const last = shown.length - 1;
    switch (move) {
      case "blur": return;
      case "down": return focusCell(index + 1, at);
      case "up": return focusCell(index - 1, at);
      case "next": return at < last ? focusCell(index, at + 1) : focusCell(index + 1, index + 1 < visible.length ? 0 : at);
      case "previous": return at > 0 ? focusCell(index, at - 1) : focusCell(index - 1, index > 0 ? last : at);
      case "stay": return focusCell(index, at);
    }
  };
  const cancel = (entry: GridEntry<T>, index: number, column: DataGridColumn<T>, at: number) => {
    if (editOf(entry, column)) {
      ui.edit = undefined;
      requestRender(scope);
      say("Edit cancelled");
    }
    focusCell(index, at);
  };
  const editor = (entry: GridEntry<T>, index: number, column: DataGridColumn<T>, at: number, edit: GridEdit): Child => {
    const label = `${columnName(column)}, row ${entry.sourceIndex + 1}`;
    const onChange = (value: unknown) => {
      if (ui.edit !== edit) return;
      edit.value = value;
      edit.error = undefined;
      requestRender(scope);
    };
    const done = (move: DataGridEditMove = "stay") => commit(entry, index, column, at, move);
    const stop = () => cancel(entry, index, column, at);
    if (column.editor) {
      return column.editor({ row: entry.row, index: entry.sourceIndex, column: column.key, value: edit.value,
        ...(edit.error === undefined ? {} : { error: edit.error }), id: editorId, label, onChange, commit: done, cancel: stop });
    }
    const field = jsx(Input, {
      id: editorId,
      value: String(edit.value ?? ""),
      "aria-label": label,
      ...(edit.error === undefined ? {} : { "aria-invalid": true, "aria-description": edit.error }),
      onChange,
      onEscape: stop,
      // Focus went elsewhere (a press on another cell): the edit commits there.
      onBlur: () => commit(entry, index, column, at, "blur"),
      onKeyDown: (key: string) => {
        const move = EDIT_KEYS[key];
        if (move) done(move);
      },
      style: { width: "100%", minWidth: 0, height: Math.min(32, rowHeight - 4), padding: { left: 6, right: 6 }, fontSize: 13,
        ...(edit.error === undefined ? {} : { borderColor: c.destructive }) },
    });
    if (edit.error === undefined) return [field, null];
    // The error shows under the cell, over the row below, or over the row above when no row
    // below is in view; the field already gives it to screen readers.
    const below = headerHeight + (index + 2) * rowHeight - scrolled <= listHeight;
    return [field, jsx(View, {
      id: `${editorId}-error`,
      "aria-hidden": true,
      style: {
        position: "absolute", ...(startSide === "left" ? { left: 0 } : { right: 0 }), ...(below ? { top: rowHeight - 2 } : { bottom: rowHeight - 2 }), zIndex: 1,
        padding: { left: 6, right: 6, top: 3, bottom: 3 }, radius: 4, background: c.destructive,
      },
      children: jsx(Text, { size: 12, color: c.destructiveForeground, children: edit.error }),
    })];
  };
  const cellKey = (entry: GridEntry<T>, index: number, column: DataGridColumn<T>, at: number, pressed: string) => {
    // Shift with a moving key moves to the row as the key alone does, and selects from the anchor to it.
    const extend = (to: number) => {
      const row = Math.max(0, Math.min(visible.length - 1, to));
      focusCell(row, at);
      if (multiple) select(visible[row]!, "extend");
    };
    switch (mirroredKey(pressed, rtl)) {
      case "ArrowLeft": return focusCell(index, at - 1);
      case "ArrowRight": return focusCell(index, at + 1);
      case "ArrowUp": return index === 0 ? requestFocus(scope, headId(column.key)) : focusCell(index - 1, at);
      case "ArrowDown": return focusCell(index + 1, at);
      case "Home": return focusCell(index, 0);
      case "End": return focusCell(index, shown.length - 1);
      case "ModHome": return focusCell(0, 0);
      case "ModEnd": return focusCell(visible.length - 1, shown.length - 1);
      case "PageUp": return focusCell(index - page, at);
      case "PageDown": return focusCell(index + page, at);
      case "ShiftArrowUp": return extend(index - 1);
      case "ShiftArrowDown": return extend(index + 1);
      case "ShiftPageUp": return extend(index - page);
      case "ShiftPageDown": return extend(index + page);
      case "ShiftHome": return extend(0);
      case "ShiftEnd": return extend(visible.length - 1);
      case "F2": if (editable(column, entry)) startEdit(entry, index, column, at); return;
      case "ModSpace": return select(entry, "toggle");
      case "SelectAll": return select(entry, "all");
    }
  };

  const cells = new Map<string, { entry: GridEntry<T>; index: number; column: DataGridColumn<T>; at: number }>();
  const bodyCell = (entry: GridEntry<T>, index: number, column: DataGridColumn<T>, at: number, selected: boolean, raised: boolean): VNode => {
    const background = selected ? c.muted : c.card;
    const style: Style = {
      ...sizeOf(column), height: "100%", padding: { left: 10, right: 10 }, align: column.align ?? "start", justify: "center",
      ...pinned(column, background, raised ? 2 : undefined),
    };
    if (!cellFocus) return jsx(View, { style, children: gridCell(column, entry) }, column.key);
    const own = cellId(entry, column);
    cells.set(own, { entry, index, column, at });
    const canEdit = editable(column, entry);
    const edit = editOf(entry, column);
    return jsx(Pressable, {
      id: own,
      control: { role: "gridcell", ...(selectable ? { selected } : {}) },
      aria: { colIndex: at + 1, ...(canEdit ? {} : { readOnly: true }) },
      // Enter or Space (a click from the keyboard) edits an editable cell; a press selects the row.
      onClick: (event?: ElementPointerEvent) => {
        if (canEdit && event?.clickCount === 0) return startEdit(entry, index, column, at);
        select(entry, clickGesture(event));
        g.onRowActivate?.(entry.row, entry.sourceIndex);
      },
      ...(canEdit ? { onDoubleClick: () => startEdit(entry, index, column, at) } : {}),
      onKeyDown: (key: string) => cellKey(entry, index, column, at, key),
      style: { ...style, radius: 0, background: stuck.has(column.key) ? background : "#00000000" },
      children: edit ? editor(entry, index, column, at, edit) : gridCell(column, entry),
    }, column.key);
  };

  const firstColumn = shown[0]!;
  const rowNames = typeAheadNames(rows, `${base}\0${firstColumn.key}`, index => String(gridValue(firstColumn, rows[index]!, index) ?? ""));
  const names = (index: number, needle: string) => rowNames(visible[index]!.sourceIndex, needle);
  // Typing on an editable cell starts its edit with the text; elsewhere it goes to the next row
  // whose first column the text names, in the same column.
  const onTypeAhead = cellFocus
    ? (event: TypeAheadEvent) => {
        // Typed quickly the string runs on from the last one: what this key typed is what it added.
        const before = ui.typed;
        ui.typed = event.query;
        const cell = cells.get(event.target);
        if (!cell) return;
        if (editable(cell.column, cell.entry)) {
          const text = before !== undefined && event.query.length > before.length && event.query.startsWith(before) ? event.query.slice(before.length) : event.query;
          const edit = editOf(cell.entry, cell.column);
          if (!edit) return startEdit(cell.entry, cell.index, cell.column, cell.at, text);
          edit.value = String(edit.value ?? "") + text;
          edit.error = undefined;
          requestRender(scope);
          return;
        }
        fixedListTypeAhead(visible.length, names, index => cellId(visible[index]!, cell.column), list)(event);
      }
    : fixedListTypeAhead(visible.length, names, index => rowId(visible[index]!), list);
  // The row being edited stays mounted out of view, its field keeping the focus and the draft. An
  // edit whose row or column the grid no longer shows ends as Escape ends it, the focus its field
  // had going to the same column's cell in the nearest row left (the column's header without
  // rows). This render shows that row in place: native scrolls to a focused cell only there, and
  // the offset the owner takes from onScroll comes a render later.
  let edited = -1, kept = -1, offset = g.offset;
  const open = ui.edit;
  if (open) {
    const at = shown.findIndex(column => column.key === open.column);
    edited = at < 0 ? -1 : visible.findIndex(entry => tokenOf(entry) === open.token);
    if (edited >= 0) {
      kept = open.row = edited;
      open.at = at;
      open.order = visible;
    } else {
      ui.edit = undefined;
      say("Edit cancelled");
      const column = at < 0 ? Math.min(open.at, shown.length - 1) : at;
      // Nearest among the rows shown with it (itself when its column went), the one after it first.
      const shownAt = new Map(visible.map((entry, position) => [tokenOf(entry), position]));
      for (let distance = 0; kept < 0 && distance < open.order.length; distance++) {
        for (const from of [open.row + distance, open.row - distance]) {
          const entry = open.order[from];
          kept = entry === undefined ? -1 : shownAt.get(tokenOf(entry)) ?? -1;
          if (kept >= 0) break;
        }
      }
      if (kept >= 0) offset = focusCell(kept, column);
      else requestFocus(scope, headId(shown[column]!.key));
    }
  }
  const rowsList = (listViewport: number) => jsx(VirtualList<GridEntry<T>>, {
    ...(id ? { id: `${id}-body` } : {}),
    items: visible,
    itemHeight: rowHeight,
    height: listViewport,
    offset,
    overscan: g.overscan,
    keyForItem: (entry: GridEntry<T>) => entry.key,
    onScroll: g.onScroll,
    ...(wide ? { header, headerHeight: HEADER_HEIGHT, contentWidth } : {}),
    ...(kept >= 0 ? { keepMounted: kept } : {}),
    ...{ onTypeAhead },
    renderItem: (entry: GridEntry<T>, index: number) => {
      const selected = selectedTokens.has(tokenOf(entry));
      const rowStyle: Style = { width: "100%", height: rowHeight, shrink: 0, direction: "row", radius: 0, background: selected ? c.muted : "#00000000",
        hover: { background: c.muted }, borderWidth: { bottom: 1 }, borderColor: c.border };
      const label = `Row ${entry.sourceIndex + 1}`;
      // An edit's error, shown over the rows around it, stays under the frozen cells beside it.
      const raised = index === edited && ui.edit?.error !== undefined;
      const children = shown.map((column, at) => bodyCell(entry, index, column, at, selected, raised));
      if (cellFocus) {
        return jsx(View, { id: rowId(entry), control: { role: "row", label, ...(selectable ? { selected } : {}) }, aria: { rowIndex: index + 2 }, style: rowStyle, children });
      }
      return jsx(Pressable, {
        id: rowId(entry),
        ...(selectable ? { rovingGroup: true } : {}),
        control: selectable ? { role: "option", label, selected } : { role: "row", label },
        onClick: (event?: ElementPointerEvent) => { select(entry, clickGesture(event)); g.onRowActivate?.(entry.row, entry.sourceIndex); },
        ...(multiple ? { onKeyDown: (key: string) => {
          const gesture = keyGesture(key);
          if (gesture) select(entry, gesture);
        } } : {}),
        style: rowStyle,
        children,
      });
    },
  });
  const empty = () => jsx(View, { ...(id ? { id: `${id}-empty` } : {}), style: { height: bodyHeight, align: "center", justify: "center" },
    children: typeof g.empty === "string" || typeof g.empty === "number" ? jsx(Text, { size: 13, color: c.mutedForeground, children: g.empty }) : g.empty });
  // Without rows a grid that scrolls sideways keeps its header in a list of none, which clips it
  // and scrolls it as its rows would.
  const children = visible.length > 0 ? (wide ? [rowsList(listHeight)] : [header, rowsList(listHeight)])
    : wide ? [rowsList(HEADER_HEIGHT), empty()] : [header, empty()];
  return jsx(Column, {
    ...g.props,
    ...(id ? { id } : {}),
    control: { role: "grid", orientation: "vertical", label: "Data grid", ...(multiple ? { multiselectable: true } : {}) },
    ...(cellFocus ? { aria: { ...g.props.aria, rowCount: visible.length + 1, colCount: shown.length } } : {}),
    style: { width: "100%", height, borderWidth: 1, borderColor: c.border, radius: theme.radius.md, background: c.card, ...g.style },
    children,
  });
}
