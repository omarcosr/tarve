import type { AccessibleAction, AriaRole, Control, DragDataType, DropEffect, MotionProperty, MotionValues, NativeAria, StateStyle, Style, SvgNode, TextCommand, TextHighlight } from "./protocol";
import type { TextClientState } from "./text-layout";
import type { ImageSource } from "./components/image";
import type { TextEditingProps } from "./components/input";
import { styleWithClassName } from "./tailwind";
import type { Signal } from "./signal";
import type { RefProp } from "./refs";

export type Child = VNode | string | number | boolean | null | undefined | Child[];
/** A child that may be a signal: text bound to it (`<Text>{count}</Text>`), updated without a render. */
export type BindableChild = Child | Signal<unknown> | BindableChild[];
/** A style whose values may be signals: setting one updates only that node's style. */
export type Reactive<S> = { [K in keyof S]: S[K] | Signal<Exclude<S[K], undefined>> };
/** Clipboard content delivered to the focused element when the clipboard holds no text. */
export type PastePayload =
  | { kind: "files"; files: string[] }
  | { kind: "image"; width: number; height: number; rgba: Uint8Array };
/** A pinch step: `scale` is cumulative (1 at "start"); `x`, `y` are the fingers' midpoint. */
/** `onSize`: the content box, and the border box (padding and border included). */
export interface SizeEvent { width: number; height: number; borderBox: { width: number; height: number } }
export interface PinchEvent {
  phase: "start" | "move" | "end";
  scale: number;
  x: number;
  y: number;
}
/**
 * Where and how the pointer pressed, released, clicked or turned the wheel on an element, as
 * a DOM `PointerEvent` tells it.
 */
export interface ElementPointerEvent {
  /** In the element (DOM `offsetX`/`offsetY`), logical px. */
  x: number;
  y: number;
  /** In the window (DOM `clientX`/`clientY`), logical px. */
  windowX: number;
  windowY: number;
  /** 0 primary (left), 1 middle, 2 secondary (right), 3 back, 4 forward. */
  button: number;
  /**
   * Presses in a row within the system's double-click time and distance: 1, 2 on a double
   * click, 3 on a triple click… 0 for a click from the keyboard or assistive technology.
   */
  clickCount: number;
  /** `clickCount`, by its DOM name. */
  detail: number;
  /** `""` for a click from the keyboard or assistive technology. */
  pointerType: "mouse" | "touch" | "pen" | "";
  /** 0–1 on a press (0.5 for a mouse button, which senses none); 0 on a release, click or wheel. */
  pressure: number;
  /** A pen's tilt from the screen's normal and its rotation, in degrees, where the platform reports them; else 0. */
  tiltX: number;
  tiltY: number;
  twist: number;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}
/** A mouse wheel or touchpad turn over an element. */
export interface ElementWheelEvent extends ElementPointerEvent {
  /** The scroll the turn asks for, in px: positive right and down. */
  deltaX: number;
  deltaY: number;
  /** Keeps every scroll area under the pointer from scrolling by this turn (DOM `preventDefault()`). */
  preventDefault(): void;
  readonly defaultPrevented: boolean;
}
/**
 * A context menu asked for on an element (DOM `contextmenu`): the secondary button, or the Menu
 * key or Shift+F10 while it has focus (with nothing focused, on the text the page's selection
 * ends in).
 */
export interface ElementContextMenuEvent {
  /** In the window, logical px: the pointer, or from the keyboard under a text field's caret (else the element's centre). */
  x: number;
  y: number;
  /** Keeps the built-in edit menu of a text field or selectable text shut: the app shows its own, or none. */
  preventDefault(): void;
  readonly defaultPrevented: boolean;
}
export interface DragPosition { x: number; y: number }
/** Pointer position while dragging and the drop target currently under it. */
export interface DragMoveEvent extends DragPosition { over: string | null }
/** Fired once per drag: `target` is the accepting drop target, or null. */
export interface DragEndEvent extends DragPosition { target: string | null; cancelled: boolean }
/** Delivered to the drop target; `source` is the dragged node id. */
export interface DropEvent extends DragPosition { source: string }
/** Makes a node a drop target. Any of the drop handlers implies `dropTarget`. */
export interface DropTargetProps {
  dropTarget?: boolean;
  onDragEnter?: (source: string) => void;
  onDragLeave?: (source: string) => void;
  onDrop?: (event: DropEvent) => void;
}
/** Files dropped on a node from the system (Explorer, Finder, a file manager), and where. */
export interface FileDropEvent extends DragPosition { paths: string[] }
/**
 * Makes a node take files dragged in from the system. Any of the handlers implies
 * `fileDropTarget`; the innermost target under the pointer gets them. `app.onEvent`
 * also sees a `fileDrop` without `id` for files dropped outside every target.
 */
export interface FileDropTargetProps {
  fileDropTarget?: boolean;
  /** Files entered the node; `paths` are the dragged files. */
  onFileDragEnter?: (paths: string[]) => void;
  onFileDragLeave?: () => void;
  onFileDrop?: (event: FileDropEvent) => void;
}
/** A drag from another app entered a data drop target: what it carries and what its source allows. */
export interface DataDragEnterEvent extends DragPosition { types: DragDataType[]; effects: Exclude<DropEffect, "none">[] }
/** An image dropped from another app: straight (not premultiplied) RGBA rows. */
export interface DroppedImage { width: number; height: number; rgba: Uint8Array }
/** What another app dropped on a data drop target, where (window px), and the effect it took. */
export interface DataDropEvent extends DragPosition {
  effect: Exclude<DropEffect, "none">;
  text?: string;
  urls?: string[];
  paths?: string[];
  image?: DroppedImage;
}
/**
 * Makes a node take what other apps drag in (and this app's own drags out): text, URLs, files
 * and images. Any of the handlers implies `dataDropTarget`; the innermost target holding the
 * topmost element under the pointer gets them (none behind an overlay or an open modal).
 * `dropEffect` is what a drop does (`copy` by default): the system shows it
 * on the cursor, and `none` refuses the drop. Change it from `onDataDragEnter` to accept only some
 * `types`.
 */
export interface DataDropTargetProps {
  dataDropTarget?: boolean;
  dropEffect?: DropEffect;
  onDataDragEnter?: (event: DataDragEnterEvent) => void;
  onDataDragOver?: (position: DragPosition) => void;
  /** The drag left, was cancelled, or was dropped here and refused. */
  onDataDragLeave?: () => void;
  onDataDrop?: (event: DataDropEvent) => void;
}
/** Pointer drag on an interactive node. A press only becomes a drag after the
 * pointer travels 4px, so the node keeps its click; Escape or window blur cancels. */
export interface DraggableProps {
  draggable?: boolean;
  onDragStart?: (position: DragPosition) => void;
  onDragMove?: (event: DragMoveEvent) => void;
  onDragEnd?: (event: DragEndEvent) => void;
}
type AriaFlag = boolean | "true" | "false";
type AriaNumber = number | `${number}`;
/** HTML's `aria-*` attributes, the `aria` prop's keys by their HTML names; id lists are space-separated. */
export interface AriaAttributes {
  "aria-label"?: string; "aria-description"?: string; "aria-roledescription"?: string; "aria-keyshortcuts"?: string; "aria-placeholder"?: string;
  "aria-valuetext"?: string; "aria-live"?: "off" | "polite" | "assertive"; "aria-relevant"?: string; "aria-orientation"?: "horizontal" | "vertical";
  "aria-sort"?: "ascending" | "descending" | "other" | "none";
  "aria-checked"?: AriaFlag | "mixed"; "aria-pressed"?: AriaFlag | "mixed"; "aria-current"?: AriaFlag | "page" | "step" | "location" | "date" | "time";
  "aria-invalid"?: AriaFlag | "grammar" | "spelling"; "aria-haspopup"?: AriaFlag | "menu" | "listbox" | "tree" | "grid" | "dialog";
  "aria-selected"?: AriaFlag; "aria-expanded"?: AriaFlag; "aria-busy"?: AriaFlag; "aria-required"?: AriaFlag; "aria-readonly"?: AriaFlag;
  "aria-disabled"?: AriaFlag; "aria-hidden"?: AriaFlag; "aria-modal"?: AriaFlag; "aria-multiselectable"?: AriaFlag; "aria-multiline"?: AriaFlag; "aria-atomic"?: AriaFlag;
  "aria-level"?: AriaNumber; "aria-posinset"?: AriaNumber; "aria-setsize"?: AriaNumber; "aria-rowindex"?: AriaNumber; "aria-colindex"?: AriaNumber;
  "aria-rowcount"?: AriaNumber; "aria-colcount"?: AriaNumber; "aria-rowspan"?: AriaNumber; "aria-colspan"?: AriaNumber;
  "aria-valuenow"?: AriaNumber; "aria-valuemin"?: AriaNumber; "aria-valuemax"?: AriaNumber;
  "aria-labelledby"?: string; "aria-describedby"?: string; "aria-controls"?: string; "aria-owns"?: string; "aria-flowto"?: string; "aria-details"?: string;
  "aria-errormessage"?: string; "aria-activedescendant"?: string;
}
export interface BaseProps extends AriaAttributes {
  id?: string;
  key?: string | number;
  /** Receives a handle to the native node once it is mounted (focus, measure, scrollIntoView…), and null once it is removed. */
  ref?: RefProp;
  children?: Child;
  style?: Style;
  /** Tailwind utility classes, compiled to `style` at the call site; an explicit `style` wins. */
  className?: string;
  /** Same as `className`, HTML spelling. Both may be given; `className` comes last. */
  class?: string;
  rovingGroup?: boolean;
  highlight?: TextHighlight;
  onHighlight?: (event: { matchCount: number }) => void;
  /** Initial numeric values for a native enter transition. */
  motionFrom?: MotionValues;
  /** Animate moves to a new box between layouts with `style.transition.layout` (see `NativeNode.layout`). */
  layout?: boolean;
  onTransitionEnd?: (event: { property: MotionProperty | "layout" }) => void;
  /** @internal See `NativeNode.motionWait`; `heard` is set once a native node carries it. */
  motionWait?: { key: number; properties: string[]; heard?: boolean };
  /** @internal */
  onMotionSettled?: (event: { key: number }) => void;
  /** Receives non-text clipboard content (files or a bitmap) pasted while focused. */
  onPaste?: (payload: PastePayload) => void;
  /**
   * Size after layout, on mount and whenever it changes (a ResizeObserver): `width`/`height` the
   * content box (without padding and border, as `contentRect`), `borderBox` the whole box with them
   * (`borderBoxSize`).
   */
  onSize?: (size: SizeEvent) => void;
  /** Pointer position inside this node (like DOM `offsetX`/`offsetY`) while it is over it or its children. */
  onPointerMove?: (point: { x: number; y: number }) => void;
  /** The pointer left this node and its children (DOM `pointerleave`). */
  onPointerLeave?: () => void;
  /**
   * A button pressed over this node or its children (DOM `pointerdown`). Every node under the
   * pointer with the handler gets it, innermost first; only the node holding pointer capture
   * (`app.capturePointer`) while one does.
   */
  onPointerDown?: (event: ElementPointerEvent) => void;
  /** A button released over this node or its children (DOM `pointerup`), reached as `onPointerDown` is. */
  onPointerUp?: (event: ElementPointerEvent) => void;
  /** A press it had `onPointerDown` for ended without its release (another window took the pointer). */
  onPointerCancel?: (event: ElementPointerEvent) => void;
  /**
   * The primary button pressed twice in a row within the system's double-click time and distance,
   * both presses over this node or its children (DOM `dblclick`); comes after the second click.
   */
  onDoubleClick?: (event: ElementPointerEvent) => void;
  /**
   * A mouse wheel or touchpad turn over this node or its children (DOM `wheel`), reached as
   * `onPointerDown` is. `event.preventDefault()` keeps the scroll areas under the pointer from
   * scrolling by it; the turn scrolls once every handler of it has run.
   */
  onWheel?: (event: ElementWheelEvent) => void;
  /**
   * A press on this node, or on anything inside it that cannot take focus, leaves keyboard focus
   * where it is (DOM `preventDefault()` on `mousedown`): an editor toolbar that must not take the
   * caret away. Without it such a press clears focus, as in the DOM; title bars keep it anyway.
   */
  keepFocus?: boolean;
  /**
   * HTML `inert`: it and everything inside it take no press, hover, keyboard focus or activation
   * (Tab skips them), and are hidden from screen readers, search and copy. They look the same.
   */
  inert?: boolean;
  /**
   * WAI-ARIA role (HTML `role`): what assistive technology reads it as — a landmark, a dialog, a
   * live region, a widget drawn by hand. A built-in control (a button, an input) keeps its own.
   */
  role?: AriaRole;
  /**
   * WAI-ARIA states, relations and live region (HTML `aria-*`), read by assistive technology only.
   * Relations name node ids. `nodes` are the accessible parts of a custom-drawn node (a canvas, a
   * surface): their actions reach `onAccessibleAction`, as do the element's own `actions` (a
   * slider drawn from views: `["increment", "decrement", "setValue"]`).
   */
  aria?: Aria;
  /** Assistive technology asked an action of one of `aria.nodes`, or one of `aria.actions` (a screen reader's click, a slider step). */
  onAccessibleAction?: (event: AccessibleActionEvent) => void;
}
/** `aria`: a node's WAI-ARIA states, relations, live region and virtual accessible nodes. */
export type Aria = Omit<NativeAria, "role">;
/** An action assistive technology asked of a virtual accessible node (`aria.nodes`) or of the element (`aria.actions`). */
export interface AccessibleActionEvent {
  /** The virtual node's `id`, or the element's own for one of its `aria.actions`. */
  node: string;
  action: AccessibleAction;
  /** `setValue`: the value asked for. */
  value?: number | string;
}
/**
 * Keyboard focus came into or left a container's subtree (DOM `focusin`/`focusout` that
 * did not stay inside it): `target` took (enter) or lost (leave) focus, `relatedTarget` is the node on
 * the other side of the move, `null` when there is none.
 */
export interface FocusWithinEvent { target: string; relatedTarget: string | null }
/**
 * Text typed while `target` (a control that is no text field) has focus: `query` is everything
 * typed with no pause over 500 ms, a space inside it included. A collection moves focus or its
 * value to the next item `query` names (`typeAheadMatch`).
 */
export interface TypeAheadEvent { query: string; target: string }
/**
 * Interactivity of a container: `disabled` and focus coming into and leaving its subtree.
 */
export interface ContainerInteractivityProps {
  /**
   * Disables everything inside it (HTML `<fieldset disabled>`): no presses, hover or keyboard
   * activation, Tab skips it, screen readers read it disabled, and controls inside take their
   * `disabled` look (dimmed). Setting it back to `false` restores all of it.
   */
  disabled?: boolean;
  /** With `disabled`: what it holds keeps its own look (style it yourself), input stays off. */
  disableAutoDimming?: boolean;
  /** Keyboard focus came into the subtree from outside it (or from nowhere); moves inside it do not fire. */
  onFocusEnter?: (event: FocusWithinEvent) => void;
  /** Keyboard focus left the subtree (to `relatedTarget`, or nowhere); moves inside it do not fire. */
  onFocusLeave?: (event: FocusWithinEvent) => void;
  /**
   * Text typed while it, or a control inside it that is no text field, has focus (the nearest
   * node with the handler gets it): a list, tree, grid, menu or select's type-ahead.
   */
  onTypeAhead?: (event: TypeAheadEvent) => void;
}
/**
 * Text typed into a text client, or committed by the IME: it replaces `range` (document UTF-16
 * offsets) when it has one, else the open composition (which ends), else the selection. Desktop
 * input methods send no `range`; a mobile keyboard's corrections will.
 */
export interface TextInputEvent { text: string; range?: { start: number; end: number } }
/**
 * The IME's composition in a text client, shown where the caret is: `text` empty once it ended
 * (cancelled, or committed by the `onTextInput` that follows). `cursor` is the IME's caret or
 * selection in `text` (UTF-16 offsets), `null` when it shows none. `range`, when it has one, is
 * the text (document UTF-16 offsets) it composes over in place of the selection.
 */
export interface CompositionEvent { text: string; cursor: { start: number; end: number } | null; range?: { start: number; end: number } }
/**
 * An editing command for a text client, from a key (with the platform's bindings), the edit menu
 * or assistive technology. `extend`: Shift held, the selection's end moves instead of the caret.
 * `text`: what `paste` pastes (the clipboard's text, line breaks as `\n`). `selection`: where
 * `setSelection` puts the selection (the document's UTF-16 offsets).
 */
export interface TextCommandEvent { command: TextCommand; extend: boolean; text?: string; selection?: { anchor: number; focus: number } }
/**
 * A key going down or up in a text client taking raw keys (`keys: "raw"`), named as the app's
 * `keyboard` events name it (DOM `key` and `code`). `text`: what a key going down types (none with
 * Ctrl or Meta held, or for a key that types no character).
 */
export interface TextKeyEvent { phase: "down" | "up"; key: string; code: string; text?: string; repeat: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean }
/**
 * A View, Row, Column or Scroll an editor the app draws types into (a code or rich text editor):
 * it takes keyboard focus, and typing, the IME's composition, editing keys and the clipboard reach
 * it as events instead of editing a value. Nothing of it exists on nodes without `textClient`.
 */
export interface TextClientProps {
  /**
   * Makes it a text client: `caret` (its box in this node, px) is where the IME's candidate
   * window goes; `tab` takes Tab and Shift+Tab as `insertTab`/`insertBacktab` (Ctrl+Tab still
   * moves focus); `multiline`, `value` (with `valueOffset` and `documentLength` when it is part of
   * a document), `selection` and `lines` (the layouts its lines are drawn from) are what
   * assistive technology reads; `readOnly` takes moves and copy only. `keys: "raw"` gives it its
   * keys as they come (`onTextKey`) instead of commands (a terminal).
   */
  textClient?: TextClientState;
  /** Text typed or committed by the IME. */
  onTextInput?: (event: TextInputEvent) => void;
  /** The IME's composition changed or ended. */
  onComposition?: (event: CompositionEvent) => void;
  /** An editing command (moves, deletes, line breaks, undo, clipboard, select all). */
  onTextCommand?: (event: TextCommandEvent) => void;
  /** A key going down or up, with `keys: "raw"`. */
  onTextKey?: (event: TextKeyEvent) => void;
}
/** Focus and key callbacks of a node that can hold keyboard focus. */
export interface FocusProps {
  /** It took keyboard focus (a press, Tab, `app.focus`, or `autoFocus` where the component takes it). */
  onFocus?: () => void;
  /** It lost keyboard focus. */
  onBlur?: () => void;
  /** Escape pressed while it has focus; it keeps focus (call `app.blur()` to let go). Overlays' onEscape does not run. */
  onEscape?: () => void;
  /** Each named key (Enter, Escape, Tab, arrows, Backspace…) pressed while it has focus, after Tarve handled it. Typed text goes to onChange. */
  onKeyDown?: (key: string) => void;
}
export type IntrinsicStateStyle = StateStyle & {
  backgroundColor?: string;
  color?: string;
};
export type IntrinsicStyle = Omit<Style, "hover" | "focus" | "focusVisible" | "active" | "disabled" | "inactive" | "overflow" | "dark" | "contrastMore" | "forcedColors" | "notForcedColors" | "alignContent" | "alignSelf"> & {
  /** Overrides under a dark window theme (Tailwind's `dark:`). */
  dark?: Omit<IntrinsicStyle, "dark">;
  /** Overrides while the system asks for more contrast (CSS `prefers-contrast: more`, Tailwind's `contrast-more:`). */
  contrastMore?: Omit<IntrinsicStyle, "dark">;
  /** Overrides while the system forces its palette (CSS `forced-colors: active`, Tailwind's `forced-colors:`). */
  forcedColors?: Omit<IntrinsicStyle, "dark">;
  /** Overrides while the system forces no palette (CSS `not (forced-colors: active)`, Tailwind's `not-forced-colors:`). */
  notForcedColors?: Omit<IntrinsicStyle, "dark">;
  /** CSS `overflow`; on a `<div>`, `auto` or `scroll` makes it a scroll container. */
  overflow?: Style["overflow"] | "auto" | "scroll";
  overflowX?: Style["overflow"] | "auto" | "scroll";
  overflowY?: Style["overflow"] | "auto" | "scroll";
  /** CSS-like alias for Tarve's native `direction`. */
  flexDirection?: Style["direction"];
  /** CSS `flex-wrap` and `grid-auto-flow` (Tarve's `wrap` and `autoFlow`). */
  flexWrap?: "nowrap" | "wrap" | "wrap-reverse";
  gridAutoFlow?: Style["autoFlow"];
  /** CSS-like alias for Tarve's native `background`. */
  backgroundColor?: string;
  /** CSS-like alias for Tarve's native `foreground`. */
  color?: string;
  /** CSS-like alias for Tarve's native `radius`. */
  borderRadius?: Style["radius"];
  /** CSS `align-items` and `justify-content` (Tarve's `align` and `justify`). */
  alignItems?: "flex-start" | "start" | "center" | "flex-end" | "end" | "stretch";
  justifyContent?: "flex-start" | "start" | "center" | "flex-end" | "end" | "space-between" | "space-around" | "space-evenly";
  alignContent?: Style["alignContent"] | "flex-start" | "flex-end" | "space-between" | "space-around" | "space-evenly";
  alignSelf?: Style["alignSelf"] | "flex-start" | "flex-end";
  /** CSS `object-fit` on an `<img>` (its `fit` prop). */
  objectFit?: "fill" | "contain" | "cover" | "none" | "scale-down";
  hover?: IntrinsicStateStyle;
  focus?: IntrinsicStateStyle;
  focusVisible?: IntrinsicStateStyle;
  active?: IntrinsicStateStyle;
  disabled?: IntrinsicStateStyle;
  /** While the window is not the active one (Tailwind's `inactive:`). */
  inactive?: IntrinsicStateStyle;
  /** While a node in an ancestor marked `group` shows `active` (Tailwind's `group-active:`). */
  groupActive?: IntrinsicStateStyle;
};
export type DivStyle = IntrinsicStyle;
/** Attributes every HTML element takes. */
export interface HtmlGlobalProps {
  /** HTML `dir`: the element's `textDirection` (CSS `direction`), which its style's own overrides. */
  dir?: "ltr" | "rtl";
}
export interface DivProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps, DropTargetProps, FileDropTargetProps, DataDropTargetProps, ContainerInteractivityProps {
  style?: IntrinsicStyle;
  children?: BindableChild;
  gap?: number;
  padding?: Style["padding"];
  flex?: number | string;
  align?: Style["align"];
  justify?: Style["justify"];
  portal?: boolean;
  dismissOnOutside?: boolean;
  onOutsideClick?: () => void;
  dragRegion?: boolean;
  windowAction?: "minimize" | "toggleMaximize" | "toggleFullscreen" | "close";
  focusable?: boolean;
  onClick?: (event: ElementPointerEvent) => void;
  onContextMenu?: (event: ElementContextMenuEvent) => void;
  /** The press was held still for 500 ms (touch or mouse); its release sends no `onClick`. */
  onLongPress?: () => void;
  /** Two fingers pinching over this node (touch screen, macOS trackpad); `scale` is cumulative, 1 at "start". */
  onPinch?: (event: PinchEvent) => void;
  onHover?: (entered: boolean) => void;
  onMouseEnter?: () => void;
  onMouseLeave?: () => void;
  onKeyDown?: (key: string) => void;
  onBlur?: () => void;
  onEscape?: () => void;
}
export interface SpanProps extends Omit<BaseProps, "style">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  size?: number;
  weight?: number;
  color?: string;
  /** Inside a paragraph the span becomes a click target. */
  onClick?: (event: ElementPointerEvent) => void;
}
/** `<span>`, `<p>`, `<pre>`, headings and phrasing elements (`<strong>`, `<code>`…): text whose pieces may be signals, as a `<Text>`'s may. */
export interface TextElementProps extends Omit<SpanProps, "children"> { children?: BindableChild }
export type ParagraphProps = TextElementProps;
export type HeadingProps = TextElementProps;
export interface IntrinsicLabelProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  /** The label's text; a signal in it is text bound to it, and so is the label's accessible name. */
  children?: BindableChild;
  htmlFor?: string;
  required?: boolean;
  disabled?: boolean;
  onClick?: (event: ElementPointerEvent) => void;
}
export interface ImgProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  src: ImageSource;
  width?: number;
  height?: number;
  fit?: "cover" | "contain";
  /** Holds an animated GIF, APNG or WebP on the frame it shows (`Image`'s `paused`). */
  paused?: boolean;
}
export type IntrinsicInputType = "text" | "password" | "email" | "number" | "search" | "tel" | "url" | "checkbox" | "radio" | "range" | "date" | "file" | "color" | "time";
export interface IntrinsicInputProps extends Omit<BaseProps, "style" | "children">, TextEditingProps, HtmlGlobalProps {
  style?: IntrinsicStyle;
  type?: IntrinsicInputType;
  /** Form field name: `<form onSubmit>` receives values keyed by it. */
  name?: string;
  required?: boolean;
  /** Initial value of an uncontrolled field. */
  defaultValue?: string;
  /** checkbox and radio. */
  checked?: boolean;
  defaultChecked?: boolean;
  /** Visible label of a checkbox, radio or range. */
  label?: string;
  ariaLabel?: string;
  /** range and date. */
  min?: number | string;
  max?: number | string;
  step?: number;
  /** file: `.png,.jpg` filters and multiple selection; onFiles receives every path. */
  accept?: string;
  multiple?: boolean;
  onFiles?: (paths: string[]) => void;
  onCheckedChange?: (checked: boolean) => void;
  value?: string;
  placeholder?: string;
  disabled?: boolean;
  onChange?: (value: string) => void;
  onSubmit?: (value: string) => void;
  /** `event.preventDefault()` keeps the built-in edit menu shut, as on an HTML `contextmenu`. */
  onContextMenu?: (event: ElementContextMenuEvent) => void;
  /** Focusable and selectable but not editable, as HTML `readonly`. */
  readOnly?: boolean;
  /** The most characters the user can bring the value to, as HTML `maxlength`. */
  maxLength?: number;
}
export interface IntrinsicTextareaProps extends Omit<BaseProps, "style" | "children">, TextEditingProps, HtmlGlobalProps {
  style?: IntrinsicStyle;
  /** Form field name: `<form onSubmit>` receives the text keyed by it. */
  name?: string;
  required?: boolean;
  /** Initial text of an uncontrolled textarea. */
  defaultValue?: string;
  value?: string;
  placeholder?: string;
  disabled?: boolean;
  submitOnEnter?: boolean;
  /**
   * Styles the value like rich text: phrasing children (`<strong>`, `<em>`, `<span style>`…)
   * whose text is exactly `value`. Edits keep each style on its text.
   */
  richText?: Child;
  onChange?: (value: string) => void;
  onSubmit?: (value: string) => void;
  /** `event.preventDefault()` keeps the built-in edit menu shut, as on an HTML `contextmenu`. */
  onContextMenu?: (event: ElementContextMenuEvent) => void;
  /** Focusable, selectable and scrollable but not editable, as HTML `readonly`. */
  readOnly?: boolean;
  /** The most characters the user can bring the value to, as HTML `maxlength`. */
  maxLength?: number;
  /** Keeps the end in view as the value grows while scrolled to the end. */
  followTail?: boolean;
  /** As HTML `wrap`: `off` keeps each line whole and scrolls sideways. */
  wrap?: "soft" | "off";
}
export interface IntrinsicButtonProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  children?: BindableChild;
  variant?: "default" | "secondary" | "outline" | "ghost" | "destructive";
  size?: "sm" | "default" | "lg";
  disabled?: boolean;
  control?: Control;
  /** Inside a `<form>` a button submits unless `type="button"`. */
  type?: "submit" | "button" | "reset";
  onClick?: (event: ElementPointerEvent) => void;
  onHover?: (hovered: boolean) => void;
}
export interface IntrinsicAnchorProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  children?: BindableChild;
  href: string;
  ariaLabel?: string;
  disabled?: boolean;
  onClick?: (event: ElementPointerEvent) => void;
  onHover?: (hovered: boolean) => void;
}
export interface IntrinsicSvgProps extends Omit<BaseProps, "style">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  size?: number;
  width?: number;
  height?: number;
  viewBox?: string | readonly [number, number, number, number];
  color?: string;
  fill?: string;
  stroke?: string;
  strokeWidth?: number;
  strokeLinecap?: "butt" | "round" | "square";
  strokeLinejoin?: "miter" | "round" | "bevel";
  nodes?: readonly SvgNode[];
}
export interface IntrinsicSvgElementProps {
  key?: string | number;
  id?: string;
  fill?: string;
  fillRule?: "nonzero" | "evenodd";
  fillOpacity?: number | string;
  stroke?: string;
  strokeWidth?: number | string;
  strokeLinecap?: "butt" | "round" | "square";
  strokeLinejoin?: "miter" | "round" | "bevel";
  strokeOpacity?: number | string;
  strokeDasharray?: number | string;
  strokeDashoffset?: number | string;
  opacity?: number | string;
  transform?: string;
  vectorEffect?: string;
}
export interface IntrinsicSvgPathProps extends IntrinsicSvgElementProps { d: string }
export interface IntrinsicSvgCircleProps extends IntrinsicSvgElementProps { cx: number | string; cy: number | string; r: number | string }
export interface IntrinsicSvgEllipseProps extends IntrinsicSvgElementProps { cx: number | string; cy: number | string; rx: number | string; ry: number | string }
export interface IntrinsicSvgLineProps extends IntrinsicSvgElementProps { x1: number | string; y1: number | string; x2: number | string; y2: number | string }
export interface IntrinsicSvgPolylineProps extends IntrinsicSvgElementProps { points: string }
export interface IntrinsicSvgPolygonProps extends IntrinsicSvgElementProps { points: string }
export interface IntrinsicSvgRectProps extends IntrinsicSvgElementProps {
  x?: number | string;
  y?: number | string;
  width: number | string;
  height: number | string;
  rx?: number | string;
  ry?: number | string;
}
export interface IntrinsicSvgGroupProps extends IntrinsicSvgElementProps { children?: Child }
/** SVG `<text>` (and `<tspan>`, `<textPath>` inside it), drawn in the app's fonts. */
export interface IntrinsicSvgTextProps extends IntrinsicSvgElementProps {
  x?: number | string;
  y?: number | string;
  dx?: number | string;
  dy?: number | string;
  rotate?: number | string;
  textLength?: number | string;
  lengthAdjust?: "spacing" | "spacingAndGlyphs";
  fontFamily?: string;
  fontSize?: number | string;
  fontWeight?: number | string;
  fontStyle?: "normal" | "italic" | "oblique";
  fontStretch?: string;
  fontVariant?: string;
  textAnchor?: "start" | "middle" | "end";
  dominantBaseline?: string;
  alignmentBaseline?: string;
  baselineShift?: number | string;
  letterSpacing?: number | string;
  wordSpacing?: number | string;
  textDecoration?: string;
  writingMode?: string;
  paintOrder?: string;
  children?: Child;
}
export interface IntrinsicSvgTextPathProps extends IntrinsicSvgTextProps {
  href?: string;
  startOffset?: number | string;
  method?: "align" | "stretch";
  spacing?: "auto" | "exact";
  side?: "left" | "right";
}
export interface IntrinsicOptionProps {
  key?: string | number;
  value: string;
  disabled?: boolean;
  children?: Child;
}
export interface IntrinsicSelectProps extends Omit<BaseProps, "style">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  /** Form field name: `<form onSubmit>` receives the chosen value keyed by it. */
  name?: string;
  required?: boolean;
  /** Initial choice of an uncontrolled select; without it, the first enabled option. */
  defaultValue?: string;
  value?: string;
  placeholder?: string;
  disabled?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  onChange?: (value: string) => void;
  onValueChange?: (value: string) => void;
}
export interface IntrinsicProgressProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  value: number;
  max?: number;
  label?: string;
}
export interface IntrinsicHrProps extends Omit<BaseProps, "style" | "children">, HtmlGlobalProps {
  style?: IntrinsicStyle;
  orientation?: "horizontal" | "vertical";
}
export type Component<P = any> = (props: P) => VNode;
export interface VNode { type: Component | string; props: Record<string, any>; key?: string | number }
const NATIVE_VNODE = Symbol("tarve.native-vnode");
export function jsx(type: VNode["type"], props: Record<string, any> | null, key?: string | number): VNode {
  if (props !== null && (typeof props.className === "string" || typeof props.class === "string")) {
    const { className, class: plain, ...rest } = props;
    rest.style = styleWithClassName([plain, className].filter(value => typeof value === "string").join(" "), rest.style);
    props = rest;
  }
  return { type, props: props ?? {}, key };
}
export function _nativeJsx(type: string, props: Record<string, any> | null, key?: string | number): VNode {
  const vnode = jsx(type, props, key) as VNode & { [NATIVE_VNODE]?: true };
  vnode[NATIVE_VNODE] = true;
  return vnode;
}
export function _isNativeVNode(vnode: VNode): boolean {
  return (vnode as VNode & { [NATIVE_VNODE]?: true })[NATIVE_VNODE] === true;
}
export const jsxs = jsx;
export const jsxDEV = jsx;
export function Fragment(props: { children?: Child }): VNode { return jsx("fragment", props); }
export interface IntrinsicBlockProps extends Omit<BaseProps, "style">, HtmlGlobalProps { style?: IntrinsicStyle }
/** A block whose content may hold signals: text bound to them, updated without a render. */
export interface IntrinsicFlowProps extends Omit<IntrinsicBlockProps, "children"> { children?: BindableChild }
export interface IntrinsicFormProps extends IntrinsicFlowProps {
  /** Enter in a field or a submit button: named values, after `required` fields are filled. */
  onSubmit?: (values: Record<string, string | boolean | string[]>) => void;
  /** A required field was empty; receives its name. */
  onInvalid?: (name: string) => void;
  ariaLabel?: string;
}
export interface IntrinsicListProps extends IntrinsicFlowProps { start?: number }
/** `disabled` disables every control in it but those in its first `<legend>` (HTML). */
export interface IntrinsicFieldsetProps extends IntrinsicFlowProps, ContainerInteractivityProps {}
export interface IntrinsicDetailsProps extends IntrinsicFlowProps { open?: boolean; onToggle?: (open: boolean) => void }
/** Shown only while `open`, as in HTML. */
export interface IntrinsicDialogProps extends DivProps { open?: boolean }
export interface IntrinsicCellProps extends IntrinsicFlowProps { colSpan?: number; rowSpan?: number }
export interface IntrinsicCanvasProps extends IntrinsicBlockProps {
  /** CSS pixels; HTML's default canvas is 300×150. */
  width?: number;
  height?: number;
  /** Draws with the Canvas 2D API; replayed on every render. */
  onDraw?: (context: import("./canvas").CanvasRenderingContext2D) => void;
  ariaLabel?: string;
}
export interface IntrinsicMeterProps extends IntrinsicBlockProps { value: number; min?: number; max?: number; ariaLabel?: string; title?: string }
export namespace JSX {
  export type Element = VNode;
  export interface ElementChildrenAttribute { children: {} }
  export interface IntrinsicAttributes { key?: string | number }
  export interface IntrinsicElements {
    div: DivProps;
    /** Sectioning and landmark elements: a `div` with HTML's implicit ARIA role. */
    nav: DivProps; main: DivProps; header: DivProps; footer: DivProps; aside: DivProps; search: DivProps; article: DivProps;
    section: DivProps; dialog: IntrinsicDialogProps; figure: DivProps; figcaption: DivProps; address: DivProps; math: DivProps;
    form: IntrinsicFormProps;
    pre: TextElementProps;
    blockquote: IntrinsicFlowProps;
    meter: IntrinsicMeterProps;
    canvas: IntrinsicCanvasProps;
    audio: import("./media-element").MediaElementProps;
    video: import("./media-element").VideoElementProps;
    surface: import("./surface").SurfaceProps;
    scene: import("./scene").SceneProps;
    group: import("./scene").GroupProps;
    camera: import("./scene").CameraProps;
    light: import("./scene").LightProps;
    mesh: import("./scene").MeshProps;
    model: import("./scene").ModelProps;
    instances: import("./scene").InstancesProps;
    buffer: import("./scene").BufferProps;
    texture: import("./scene").TextureProps;
    compute: import("./scene").ComputeProps;
    abbr: TextElementProps & { title?: string };
    fieldset: IntrinsicFieldsetProps;
    legend: IntrinsicFlowProps;
    ul: IntrinsicListProps;
    ol: IntrinsicListProps;
    li: IntrinsicFlowProps;
    dl: IntrinsicFlowProps;
    dt: IntrinsicFlowProps;
    dd: IntrinsicFlowProps;
    /** Text directly in a table, row group or row renders before the table, as the HTML parser moves it there. */
    table: IntrinsicFlowProps;
    caption: IntrinsicFlowProps;
    thead: IntrinsicFlowProps;
    tbody: IntrinsicFlowProps;
    tfoot: IntrinsicFlowProps;
    tr: IntrinsicFlowProps;
    th: IntrinsicCellProps;
    td: IntrinsicCellProps;
    details: IntrinsicDetailsProps;
    summary: IntrinsicFlowProps;
    span: TextElementProps;
    strong: TextElementProps;
    b: TextElementProps;
    em: TextElementProps;
    i: TextElementProps;
    u: TextElementProps;
    s: TextElementProps;
    del: TextElementProps;
    ins: TextElementProps;
    code: TextElementProps;
    kbd: TextElementProps;
    samp: TextElementProps;
    var: TextElementProps;
    cite: TextElementProps;
    dfn: TextElementProps;
    mark: TextElementProps;
    small: TextElementProps;
    sub: TextElementProps;
    sup: TextElementProps;
    br: Omit<SpanProps, "children">;
    p: ParagraphProps;
    h1: HeadingProps;
    h2: HeadingProps;
    h3: HeadingProps;
    h4: HeadingProps;
    h5: HeadingProps;
    h6: HeadingProps;
    label: IntrinsicLabelProps;
    img: ImgProps;
    input: IntrinsicInputProps;
    textarea: IntrinsicTextareaProps;
    button: IntrinsicButtonProps;
    a: IntrinsicAnchorProps;
    svg: IntrinsicSvgProps;
    path: IntrinsicSvgPathProps;
    circle: IntrinsicSvgCircleProps;
    ellipse: IntrinsicSvgEllipseProps;
    line: IntrinsicSvgLineProps;
    polyline: IntrinsicSvgPolylineProps;
    polygon: IntrinsicSvgPolygonProps;
    rect: IntrinsicSvgRectProps;
    g: IntrinsicSvgGroupProps;
    text: IntrinsicSvgTextProps;
    tspan: IntrinsicSvgTextProps;
    textPath: IntrinsicSvgTextPathProps;
    select: IntrinsicSelectProps;
    option: IntrinsicOptionProps;
    progress: IntrinsicProgressProps;
    hr: IntrinsicHrProps;
  }
}
