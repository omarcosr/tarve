import type { MotionProperty, NativeNode, ScrollInfo, ScrollPosition, SelectionDirection, VirtualListMeasurement } from "../protocol";
import type { SurfaceEvent } from "../surface";
import type { AccessibleActionEvent, CompositionEvent, DataDragEnterEvent, DataDropEvent, DragEndEvent, DragMoveEvent, DragPosition, DropEvent, ElementContextMenuEvent, ElementPointerEvent, ElementWheelEvent, FileDropEvent, FocusWithinEvent, PastePayload, PinchEvent, SizeEvent, TextCommandEvent, TextInputEvent, TextKeyEvent, TypeAheadEvent } from "../jsx-runtime";
import type { WindowCloseRequestEvent } from "../components";
import type { ImageErrorEvent, ImageLoadEvent } from "../components/image";
import type { ModelErrorEvent, ModelLoadEvent } from "../scene";
import type { RefProp } from "../refs";
import type { Owner } from "../signal";

/** The handler name the app dispatches each `on*` prop under. Most nodes have none: no object is made for them. */
const HANDLER_BY_PROP = new Map<string, keyof Handlers>([
  ["onClick", "onClick"], ["onMarkdownLink", "onMarkdownLink"], ["onToggleFile", "onDiffToggleFile"], ["onShowMore", "onDiffShowMore"], ["onLineClick", "onDiffLineClick"],
  ["onHighlight", "onHighlight"], ["onContextMenu", "onContextMenu"], ["onLongPress", "onLongPress"], ["onPinch", "onPinch"], ["onOutsideClick", "onOutsideClick"], ["onChange", "onChange"], ["onSubmit", "onSubmit"],
  ["onPaste", "onPaste"], ["onValueChange", "onValueChange"], ["onScroll", "onScroll"], ["onScrollPosition", "onScrollPosition"], ["onVirtualListLayout", "onVirtualListLayout"],
  ["onVirtualListScrollToItem", "onVirtualListScrollToItem"], ["onVirtualListFocus", "onVirtualListFocus"], ["onEscape", "onEscape"], ["onKeyDown", "onKeyDown"], ["onBlur", "onBlur"], ["onFocus", "onFocus"],
  ["onFocusEnter", "onFocusEnter"], ["onFocusLeave", "onFocusLeave"], ["onTypeAhead", "onTypeAhead"],
  ["onCloseRequest", "onCloseRequest"], ["onTransitionEnd", "onTransitionEnd"], ["onMotionSettled", "onMotionSettled"], ["onDragStart", "onDragStart"], ["onDragMove", "onDragMove"], ["onDragEnd", "onDragEnd"],
  ["onDragEnter", "onDragEnter"], ["onDragLeave", "onDragLeave"], ["onDrop", "onDrop"], ["onFileDragEnter", "onFileDragEnter"], ["onFileDragLeave", "onFileDragLeave"], ["onFileDrop", "onFileDrop"],
  ["onDataDragEnter", "onDataDragEnter"], ["onDataDragOver", "onDataDragOver"], ["onDataDragLeave", "onDataDragLeave"], ["onDataDrop", "onDataDrop"], ["onSize", "onSize"], ["onPointerMove", "onPointerMove"], ["onPointerLeave", "onPointerLeave"], ["onError", "onError"], ["onLoad", "onLoad"], ["onSurface", "onSurface"],
  ["onSceneLoad", "onSceneLoad"], ["onSceneError", "onSceneError"], ["onPointerDown", "onPointerDown"], ["onPointerUp", "onPointerUp"],
  ["onPointerCancel", "onPointerCancel"], ["onDoubleClick", "onDoubleClick"], ["onWheel", "onWheel"], ["onAccessibleAction", "onAccessibleAction"],
  ["onSelectionChange", "onSelectionChange"], ["onPasteText", "onPasteText"], ["onTextInput", "onTextInput"], ["onComposition", "onComposition"], ["onTextCommand", "onTextCommand"], ["onTextKey", "onTextKey"],
]);

/**
 * Sets what native must report for `handlers` on a node with any: `pointerHandlers`, the bits (`POINTER_HANDLERS`)
 * of the pointer events, `reportSelection` for `onSelectionChange`, `reportPaste` for `onPasteText` and an image's `reportLoad` for `onLoad`. Stored here, not in compileTree: a store
 * there grows the inline slots of every node it compiles (JSC sizes an object literal by the stores of the
 * function making it).
 */
export function markEventFlags(node: NativeNode, handlers: Handlers): void {
  const bits = (handlers.onPointerDown || handlers.onPointerUp || handlers.onPointerCancel ? 1 : 0) | (handlers.onDoubleClick ? 2 : 0) | (handlers.onWheel ? 4 : 0) | (handlers.onContextMenu ? 8 : 0);
  if (bits) node.pointerHandlers = bits;
  if ((handlers.onSelectionChange || handlers.onPasteText) && (node.kind === "input" || node.kind === "textarea")) {
    if (handlers.onSelectionChange) node.reportSelection = true;
    if (handlers.onPasteText) node.reportPaste = true;
  }
  if (handlers.onLoad && node.kind === "image") node.reportLoad = true;
}

/** A node's `ref` travels with its handlers: kept and restored with them by memo entries, at no cost to nodes without one. */
export function handlersOf(p: Record<string, any>, onHover: ((entered: boolean) => void) | undefined): Handlers | undefined {
  let result: Handlers | undefined;
  for (const prop in p) {
    const first = prop.charCodeAt(0);
    if (first !== 111 /* o */ || prop.charCodeAt(1) !== 110 /* n */) {
      if (first === 114 /* r */ && prop === "ref" && p.ref != null) (result ??= {}).ref = p.ref;
      continue;
    }
    const name = HANDLER_BY_PROP.get(prop);
    if (name !== undefined && p[prop] !== undefined) (result ??= {})[name] = p[prop];
  }
  if (onHover !== undefined) (result ??= {}).onHover = onHover;
  return result;
}

/** A node's handlers. Event dispatch always gives `onClick` its event; a direct call (a test) may leave it out. */
export interface Handlers { onMotionSettled?: (event: { key: number }) => void; onTextInput?: (event: TextInputEvent) => void; onComposition?: (event: CompositionEvent) => void; onTextCommand?: (event: TextCommandEvent) => void; onTextKey?: (event: TextKeyEvent) => void; onAccessibleAction?: (event: AccessibleActionEvent) => void; ref?: RefProp; refOwner?: Owner; onSurface?: (event: SurfaceEvent) => void; onClick?: (event?: ElementPointerEvent) => void; onPointerDown?: (event: ElementPointerEvent) => void; onPointerUp?: (event: ElementPointerEvent) => void; onPointerCancel?: (event: ElementPointerEvent) => void; onDoubleClick?: (event: ElementPointerEvent) => void; onWheel?: (event: ElementWheelEvent) => void; onLongPress?: () => void; onPinch?: (event: PinchEvent) => void; onMarkdownLink?: (href: string) => void; onDiffToggleFile?: (path: string) => void; onDiffShowMore?: (hidden: number, path?: string) => void; onDiffLineClick?: (event: { text: string; path?: string; oldLine?: number; newLine?: number }) => void; onHighlight?: (event: { matchCount: number }) => void; onContextMenu?: (event: ElementContextMenuEvent) => void; onOutsideClick?: () => void; onHover?: (value: boolean) => void; onChange?: (value: string) => void; onSubmit?: (value: string) => void; onPaste?: (payload: PastePayload) => void; onValueChange?: (value: number) => void; onScroll?: (offset: number, max: number, info: ScrollInfo) => void; onScrollPosition?: (position: ScrollPosition) => void; onVirtualListLayout?: (items: VirtualListMeasurement[]) => void; onVirtualListScrollToItem?: (index: number, offset: number, smooth?: boolean) => void; onVirtualListFocus?: (key: string | null) => void; onEscape?: () => void; onKeyDown?: (key: string) => void; onSelectionChange?: (selection: { start: number; end: number; direction: SelectionDirection }) => void; onPasteText?: (text: string) => void; onBlur?: () => void; onFocus?: () => void; onFocusEnter?: (event: FocusWithinEvent) => void; onFocusLeave?: (event: FocusWithinEvent) => void; onTypeAhead?: (event: TypeAheadEvent) => void; onCloseRequest?: (event: WindowCloseRequestEvent) => void; onTransitionEnd?: (event: { property: MotionProperty }) => void; onDragStart?: (position: DragPosition) => void; onDragMove?: (event: DragMoveEvent) => void; onDragEnd?: (event: DragEndEvent) => void; onDragEnter?: (source: string) => void; onDragLeave?: (source: string) => void; onDrop?: (event: DropEvent) => void; onFileDragEnter?: (paths: string[]) => void; onFileDragLeave?: () => void; onFileDrop?: (event: FileDropEvent) => void; onDataDragEnter?: (event: DataDragEnterEvent) => void; onDataDragOver?: (position: DragPosition) => void; onDataDragLeave?: () => void; onDataDrop?: (event: DataDropEvent) => void; onSize?: (size: SizeEvent) => void; onPointerMove?: (point: { x: number; y: number }) => void; onPointerLeave?: () => void; onError?: (event: ImageErrorEvent) => void; onLoad?: (event: ImageLoadEvent) => void; onSceneLoad?: (event: ModelLoadEvent) => void; onSceneError?: (event: ModelErrorEvent) => void }
