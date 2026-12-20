import type { Style } from "../protocol";
import { markPure } from "../memo";
import { jsx, type BaseProps, type BindableChild, type ContainerInteractivityProps, type DataDropTargetProps, type DropTargetProps, type FileDropTargetProps, type FocusProps, type Reactive, type TextClientProps, type VNode } from "../jsx-runtime";

export interface ViewProps extends Omit<BaseProps, "style" | "children">, DropTargetProps, FileDropTargetProps, DataDropTargetProps, FocusProps, ContainerInteractivityProps, TextClientProps {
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
  /**
   * On a View, Row, Column or Scroll: takes keyboard focus without click activation (see `Surface`
   * `focusable`). A focused Scroll scrolls with the arrows, Page Up/Down, Space and Home/End.
   */
  focusable?: boolean;
  /** Focus it when it first appears (HTML `autofocus`): a Pressable, or a View, Row, Column or Scroll with `focusable`. */
  autoFocus?: boolean;
  /**
   * With `focusable`: Escape pressed while it has focus (it keeps focus; overlays' onEscape does not run).
   * Without it, an overlay's close: the topmost open node's `onEscape` runs on Escape (Modal, Combobox, Command).
   */
  onEscape?: () => void;
  /**
   * With `focusable`: each named key pressed while it has focus, after Tarve handled it. The keys are
   * then its own: they do not scroll the Scroll around it (as a DOM keydown calling `preventDefault`).
   */
  onKeyDown?: (key: string) => void;
}

const NO_DEFAULTS: Style = Object.freeze({});
const ROW_DEFAULTS: Style = Object.freeze({ direction: "row", align: "center" });
const COLUMN_DEFAULTS: Style = Object.freeze({ direction: "column" });

/** Internal helper shared by the primitive container components. */
export function container(kind: string, props: ViewProps, defaults: Style = NO_DEFAULTS): VNode {
  const { gap, padding, flex, align, justify, style, ...rest } = props;
  let merged: Reactive<Style>;
  if (gap === undefined && padding === undefined && flex === undefined && align === undefined && justify === undefined) {
    merged = style ? { ...defaults, ...style } : { ...defaults };
  } else {
    // Assignments, not Object.entries/filter/fromEntries: this runs for every row and column.
    merged = { ...defaults };
    if (gap !== undefined) merged.gap = gap;
    if (padding !== undefined) merged.padding = padding;
    if (flex !== undefined) merged.flex = flex;
    if (align !== undefined) merged.align = align;
    if (justify !== undefined) merged.justify = justify;
    if (style) merged = { ...merged, ...style };
  }
  // The rest of the props is this element's own object.
  (rest as Record<string, unknown>).style = merged;
  return jsx(kind, rest);
}

export function View(props: ViewProps): VNode {
  return container("view", props);
}

export function Row(props: ViewProps): VNode {
  return container("row", props, ROW_DEFAULTS);
}

export function Column(props: ViewProps): VNode {
  return container("column", props, COLUMN_DEFAULTS);
}

// Their output is their props: unchanged list items made of them are reused as compiled.
markPure(View);
markPure(Row);
markPure(Column);

export type PortalProps = ViewProps;

export function Portal(props: PortalProps): VNode {
  return container("view", { ...props, portal: true });
}
