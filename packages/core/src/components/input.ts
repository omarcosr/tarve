import { _nativeJsx, type BaseProps, type ElementContextMenuEvent, type FocusProps, type VNode } from "../jsx-runtime";
import type { AutoCapitalize, EnterKeyHint, InputMode, SelectionDirection } from "../protocol";
import { theme } from "../theme";
import { glassControl, glassWash, resolveGlass, type GlassProp } from "./glass";

export type InputType = "text" | "password" | "email" | "number" | "search" | "tel" | "url";

/** Where a field's selection is, as DOM `selectionStart`, `selectionEnd` and `selectionDirection`: UTF-16 offsets into its value. */
export interface TextSelectionRange { start: number; end: number; direction: SelectionDirection }

/**
 * What an Input or TextArea asks of the platform's soft keyboard (Android's, Windows' touch
 * keyboard), and its selection events. A field that sets no hint keeps the keyboard every field gets.
 */
export interface TextEditingProps {
  /** HTML `inputmode`: the keyboard to show; `"none"` keeps a soft keyboard closed (a physical keyboard still types). */
  inputMode?: InputMode;
  /** HTML `enterkeyhint`: what the soft keyboard's Enter key shows. It still sends Enter: `onKeyDown("Enter")`, and `onSubmit` on an Input. */
  enterKeyHint?: EnterKeyHint;
  /** HTML `autocapitalize`: the soft keyboard's capitals. */
  autoCapitalize?: AutoCapitalize;
  /** HTML `autocorrect`: `false` (`"off"`) turns the soft keyboard's corrections and suggestions off. */
  autoCorrect?: boolean | "on" | "off";
  /** HTML `spellcheck`: `false` turns the soft keyboard's suggestions off. Tarve draws no spelling marks itself. */
  spellCheck?: boolean | "true" | "false";
  /**
   * The selection or caret moved while the field has focus (DOM `selectionchange`): typing, keys,
   * the pointer, `setSelectionRange`, focus. Once per input, with where it ended up.
   */
  onSelectionChange?: (selection: TextSelectionRange) => void;
  /**
   * Text pasted into the field (its shortcut, the edit menu, the touch toolbar, a Linux middle
   * press's PRIMARY selection), as the clipboard holds it: line breaks and tabs kept, which an Input leaves out. With it the paste puts nothing
   * in the field: the handler does (`textField(id).insertText`, or `value`), as a DOM `paste`
   * listener that calls `preventDefault()`.
   */
  onPasteText?: (text: string) => void;
}

/** `autoCorrect` and `spellCheck` as the booleans native takes; nothing when neither is set. */
function keyboardToggles(autoCorrect: TextEditingProps["autoCorrect"], spellCheck: TextEditingProps["spellCheck"]): { autoCorrect?: boolean; spellCheck?: boolean } | undefined {
  if (autoCorrect === undefined && spellCheck === undefined) return undefined;
  const toggles: { autoCorrect?: boolean; spellCheck?: boolean } = {};
  if (autoCorrect !== undefined) toggles.autoCorrect = autoCorrect === true || autoCorrect === "on";
  if (spellCheck !== undefined) toggles.spellCheck = spellCheck === true || spellCheck === "true";
  return toggles;
}

export interface InputProps extends BaseProps, FocusProps, TextEditingProps {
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

/**
 * The theme's selection turns `selectionInactive` while the window is not the active one, as a
 * field's default selection does on every system; a selection colour of the caller's stays.
 */
function inactiveSelection(style: BaseProps["style"]): { inactive?: { selectionColor: string } } {
  return style?.selectionColor === undefined ? { inactive: { selectionColor: theme.colors.selectionInactive } } : {};
}

/** The caller sized the field along a row: a width or a flex factor/basis. */
function sized(style: BaseProps["style"]): boolean {
  return style !== undefined && (style.width !== undefined || style.flex !== undefined || style.grow !== undefined || style.basis !== undefined);
}

export function Input({ type = "text", value, glass, style, autoCorrect, spellCheck, ...props }: InputProps): VNode {
  const resolved = resolveGlass(glass);
  const surface = resolved ? { ...resolved, tint: undefined } : undefined;
  if (!inputTypes.has(type)) throw new TypeError(`Unsupported Input type: ${String(type)}`);
  if (type === "number" && value !== undefined && !numberEditPattern.test(value)) {
    throw new TypeError("Input type=number value must be a valid numeric edit value");
  }
  return _nativeJsx("input", {
    ...props,
    ...keyboardToggles(autoCorrect, spellCheck),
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
      ...inactiveSelection(style),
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

export interface TextAreaProps extends BaseProps, FocusProps, TextEditingProps {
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

export function TextArea({ style, value, followTail, wrap, autoCorrect, spellCheck, ...props }: TextAreaProps): VNode {
  return _nativeJsx("textarea", {
    ...props,
    ...keyboardToggles(autoCorrect, spellCheck),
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
      ...inactiveSelection(style),
      caretColor: theme.colors.foreground,
      lineHeight: theme.font.lineHeight,
      fontSize: theme.font.size,
      userSelect: "text",
      ...(wrap === "off" ? { whiteSpace: "pre" } : {}),
      ...style,
    },
  });
}
