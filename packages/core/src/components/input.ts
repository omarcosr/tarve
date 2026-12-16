import { _nativeJsx, type BaseProps, type ElementContextMenuEvent, type FocusProps, type VNode } from "../jsx-runtime";
import { theme } from "../theme";
import { glassControl, glassWash, resolveGlass, type GlassProp } from "./glass";

export type InputType = "text" | "password" | "email" | "number" | "search" | "tel" | "url";

export interface InputProps extends BaseProps, FocusProps {
  type?: InputType;
  value?: string;
  placeholder?: string;
  disabled?: boolean;
  /** Focusable, selectable and copyable, but the user cannot edit it (HTML `readonly`). The app can still change `value`. */
  readOnly?: boolean;
  /** The most characters the user can bring the value to (HTML `maxlength`): typing past it is dropped, a paste is cut to fit. */
  maxLength?: number;
  onChange?: (value: string) => void;
  /** Enter (with or without modifiers) submits the current value. */
  onSubmit?: (value: string) => void;
  /** A context menu asked for on the field; `event.preventDefault()` keeps its built-in edit menu (Undo… Select All) shut. */
  onContextMenu?: (event: ElementContextMenuEvent) => void;
  /** A Liquid Glass capsule field. */
  glass?: GlassProp;
  /** Focus the field when it first appears (HTML `autofocus`), e.g. in a dialog that just opened. */
  autoFocus?: boolean;
}

const inputTypes = new Set<InputType>(["text", "password", "email", "number", "search", "tel", "url"]);
const numberEditPattern = /^[+-]?(?:\.?|(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d*)?)$/;

/** The caller sized the field along a row: a width or a flex factor/basis. */
function sized(style: BaseProps["style"]): boolean {
  return style !== undefined && (style.width !== undefined || style.flex !== undefined || style.grow !== undefined || style.basis !== undefined);
}

export function Input({ type = "text", value, glass, style, ...props }: InputProps): VNode {
  const resolved = resolveGlass(glass);
  const surface = resolved ? { ...resolved, tint: undefined } : undefined;
  if (!inputTypes.has(type)) throw new TypeError(`Unsupported Input type: ${String(type)}`);
  if (type === "number" && value !== undefined && !numberEditPattern.test(value)) {
    throw new TypeError("Input type=number value must be a valid numeric edit value");
  }
  return _nativeJsx("input", {
    ...props,
    value,
    inputType: type,
    style: {
      height: 38,
      // The intrinsic minimum of an unsized field; a given width or flex replaces it (the native
      // input then keeps its specified width, or shrinks to 0 with its row).
      ...(sized(style) ? {} : { minWidth: 120 }),
      padding: { left: 12, right: 12 },
      radius: theme.radius.sm,
      borderWidth: 1,
      borderColor: theme.colors.border,
      background: theme.colors.input,
      foreground: theme.colors.foreground,
      placeholderColor: theme.colors.placeholder,
      selectionColor: theme.colors.selection,
      caretColor: theme.colors.foreground,
      lineHeight: theme.font.lineHeight,
      fontSize: theme.font.size,
      userSelect: "text",
      ...(surface ? {
        ...glassControl(surface, 19, { press: false }),
        padding: { left: 16, right: 16 },
        placeholderColor: glassWash(surface, 50),
        caretColor: resolved!.tint ?? "#007aff",
        hover: {},
      } : {}),
      ...style,
    },
  });
}

export interface TextAreaProps extends BaseProps, FocusProps {
  value?: string;
  placeholder?: string;
  disabled?: boolean;
  /** Focusable, selectable, copyable and scrollable, but the user cannot edit it (HTML `readonly`): a log or a preview. The app can still change `value`. */
  readOnly?: boolean;
  /** The most characters the user can bring the value to (HTML `maxlength`): typing past it is dropped, a paste is cut to fit. */
  maxLength?: number;
  /** Keeps the end in view as `value` grows while the area is scrolled to its end, as `<Scroll followTail>`: scrolling up stops it, scrolling back to the end resumes it. */
  followTail?: boolean;
  /** Line breaks of `value` become `\n` (`\r\n` and `\r` too), as in an HTML textarea; `onChange` reports `\n`. A tab is drawn `style.tabSize` spaces wide (default 8). */
  /** When true, Enter submits and Shift+Enter inserts a newline. Ctrl/Cmd+Enter always submits. */
  submitOnEnter?: boolean;
  /** Focus the area when it first appears (HTML `autofocus`). */
  autoFocus?: boolean;
  /** HTML `wrap`: `off` keeps each line whole and scrolls sideways (`style.whiteSpace: "pre"`); `soft` (the default) wraps. */
  wrap?: "soft" | "off";
  onChange?: (value: string) => void;
  onSubmit?: (value: string) => void;
  /** A context menu asked for on the area; `event.preventDefault()` keeps its built-in edit menu (Undo… Select All) shut. */
  onContextMenu?: (event: ElementContextMenuEvent) => void;
}

export function TextArea({ style, value, followTail, wrap, ...props }: TextAreaProps): VNode {
  return _nativeJsx("textarea", {
    ...props,
    ...(followTail ? { followTail: true } : {}),
    // Line breaks are \n, as an HTML textarea's value: a Windows file's \r\n would
    // draw an empty line after every line and give the caret a stop in between.
    ...(value !== undefined ? { value: value.includes("\r") ? value.replace(/\r\n?/g, "\n") : value } : {}),
    style: {
      width: "100%",
      height: 120,
      minWidth: 180,
      minHeight: 72,
      padding: 12,
      radius: theme.radius.sm,
      borderWidth: 1,
      borderColor: theme.colors.border,
      background: theme.colors.input,
      foreground: theme.colors.foreground,
      placeholderColor: theme.colors.placeholder,
      selectionColor: theme.colors.selection,
      caretColor: theme.colors.foreground,
      lineHeight: theme.font.lineHeight,
      fontSize: theme.font.size,
      userSelect: "text",
      ...(wrap === "off" ? { whiteSpace: "pre" } : {}),
      ...style,
    },
  });
}
