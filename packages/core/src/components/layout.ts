import type { Style } from "../protocol";
import { markPure } from "../memo";
import { jsx, type BaseProps, type BindableChild, type DropTargetProps, type FileDropTargetProps, type FocusProps, type Reactive, type VNode } from "../jsx-runtime";

export interface ViewProps extends Omit<BaseProps, "style" | "children">, DropTargetProps, FileDropTargetProps, FocusProps {
  /** Values may be signals: setting one restyles this box without a render. */
  style?: Reactive<Style>;
  children?: BindableChild;
  gap?: number;
  padding?: Style["padding"];
  /** CSS `flex`: `1` is `1 1 0`; strings take any CSS value, e.g. `"1 1 176px"`. */
  flex?: number | string;
  align?: Style["align"];
  justify?: Style["justify"];
  portal?: boolean;
  /**
   * A press outside the box fires `onOutsideClick` instead of reaching what is under it
   * (light dismiss). Works on portals and in-flow boxes; an open portal wins.
   */
  dismissOnOutside?: boolean;
  /** With `dismissOnOutside`: a press (or right click) outside the box. */
  onOutsideClick?: () => void;
  dragRegion?: boolean;
  windowAction?: "minimize" | "toggleMaximize" | "toggleFullscreen" | "close";
  /** On a View, Row or Column: takes keyboard focus without click activation (see `Surface` `focusable`). */
  focusable?: boolean;
  /** Focus it when it first appears (HTML `autofocus`): a Pressable, or a View, Row or Column with `focusable`. */
  autoFocus?: boolean;
  /**
   * With `focusable`: Escape pressed while it has focus (it keeps focus; overlays' onEscape does not run).
   * Without it, an overlay's close: the topmost open node's `onEscape` runs on Escape (Modal, Combobox, Command).
   */
  onEscape?: () => void;
  /** With `focusable`: each named key pressed while it has focus, after Tarve handled it. */
  onKeyDown?: (key: string) => void;
}

/** Internal helper shared by the primitive container components. */
export function container(kind: string, props: ViewProps, defaults: Style = {}): VNode {
  const { gap, padding, flex, align, justify, style, ...rest } = props;
  // Assignments, not Object.entries/filter/fromEntries: this runs for every row and column.
  const merged: Reactive<Style> = { ...defaults };
  if (gap !== undefined) merged.gap = gap;
  if (padding !== undefined) merged.padding = padding;
  if (flex !== undefined) merged.flex = flex;
  if (align !== undefined) merged.align = align;
  if (justify !== undefined) merged.justify = justify;
  return jsx(kind, { ...rest, style: style ? { ...merged, ...style } : merged });
}

export function View(props: ViewProps): VNode {
  return container("view", props);
}

export function Row(props: ViewProps): VNode {
  return container("row", props, { direction: "row", align: "center" });
}

export function Column(props: ViewProps): VNode {
  return container("column", props, { direction: "column" });
}

// Their output is their props: unchanged list items made of them are reused as compiled.
markPure(View);
markPure(Row);
markPure(Column);

export type PortalProps = ViewProps;

export function Portal(props: PortalProps): VNode {
  return container("view", { ...props, portal: true });
}
