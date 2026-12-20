import { Column, Input, Pressable, Text, component, textField, theme, type ElementHandle, type Style } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { Controllable, controlHeight } from "./state";

const c = theme.colors;

export interface EditableTextProps {
  /** The text's node id (a button while reading); the field is `${id}-input`, its error `${id}-error`. */
  id: string;
  /** What the text names, for screen readers ("Project name"). */
  label: string;
  /** The committed text: controlled with `onValueChange`, else kept inside from `defaultValue`. */
  value?: string;
  defaultValue?: string;
  /** A commit: Enter, or leaving the field (`commitOnBlur`), with a valid draft that differs. */
  onValueChange?: (value: string) => void;
  /** Whether the field is shown: controlled with `onEditingChange`, else kept inside from `defaultEditing`. */
  editing?: boolean;
  defaultEditing?: boolean;
  onEditingChange?: (editing: boolean) => void;
  /** The error a draft has, or nothing when it may be committed. */
  validate?: (draft: string) => string | null | undefined;
  /** Shown while the text is empty. */
  placeholder?: string;
  disabled?: boolean;
  /** Leaving the field commits a valid draft (default true); false cancels it. */
  commitOnBlur?: boolean;
  maxLength?: number;
  /** Font size of the text and the field. Default 14. */
  size?: number;
  style?: Style;
}

/**
 * Text that turns into a field in place: a press, Enter or Space edits it with its text
 * selected; Enter commits, Escape cancels (both give focus back to the text), leaving the field
 * commits. A draft `validate` rejects stays in the field, marked invalid and its error announced.
 */
export const EditableText = component<EditableTextProps>(initial => {
  const value = new Controllable(initial.defaultValue ?? "");
  const editing = new Controllable(initial.defaultEditing ?? false);
  let draft = "";
  let error: string | undefined;
  let wasEditing = false;
  let returnFocus = false;
  // Its text is selected as the field appears (that also focuses it).
  const selectAll = (handle: ElementHandle | null) => { if (handle) textField(handle.id).select(); };
  return props => {
    const current = value.get(props.value);
    const isEditing = editing.get(props.editing) && !props.disabled;
    if (isEditing && !wasEditing) {
      draft = current;
      error = undefined;
    }
    wasEditing = isEditing;
    const inputId = `${props.id}-input`, errorId = `${props.id}-error`;
    const fontSize = props.size ?? 14;
    const setEditing = (next: boolean) => {
      editing.set(props.editing, next);
      props.onEditingChange?.(next);
    };
    const check = (text: string) => props.validate?.(text) ?? undefined;
    const commit = (restore: boolean) => {
      error = check(draft);
      if (error !== undefined) return;
      if (draft !== current) {
        value.set(props.value, draft);
        props.onValueChange?.(draft);
      }
      returnFocus = restore;
      setEditing(false);
    };
    const cancel = (restore: boolean) => {
      error = undefined;
      returnFocus = restore;
      setEditing(false);
    };
    if (isEditing) {
      return jsx(Column, {
        gap: 4,
        style: props.style,
        children: [
          jsx(Input, {
            id: inputId,
            ref: selectAll,
            value: draft,
            maxLength: props.maxLength,
            "aria-label": props.label,
            "aria-invalid": error !== undefined,
            ...(error !== undefined ? { "aria-errormessage": errorId, "aria-describedby": errorId } : {}),
            onChange: (next: string) => {
              draft = next;
              if (error !== undefined) error = check(draft);
            },
            onSubmit: () => commit(true),
            onEscape: () => cancel(true),
            onBlur: () => {
              if (!editing.get(props.editing)) return;
              if (props.commitOnBlur === false) cancel(false);
              else commit(false);
            },
            style: {
              ...controlHeight("default"),
              fontSize,
              padding: { left: 6, right: 6 },
              ...(error !== undefined ? { borderColor: c.destructiveText, focus: { outlineColor: c.destructiveText } } : {}),
            },
          }),
          error !== undefined ? jsx(Text, { id: errorId, role: "alert", size: 12, color: c.destructiveText, children: error }) : null,
        ],
      });
    }
    const restore = returnFocus;
    returnFocus = false;
    const shown = current === "" ? props.placeholder ?? "" : current;
    return jsx(Pressable, {
      id: props.id,
      disabled: props.disabled,
      autoFocus: restore,
      control: { role: "button", label: `${props.label}: ${shown}` },
      "aria-description": "Press Enter to edit",
      onClick: () => setEditing(true),
      style: {
        ...controlHeight("default"),
        direction: "row",
        align: "center",
        padding: { left: 6, right: 6 },
        radius: theme.radius.sm,
        background: "#00000000",
        cursor: "text",
        hover: { background: c.muted },
        ...props.style,
      },
      children: jsx(Text, { size: fontSize, color: current === "" ? c.mutedForeground : undefined, children: shown }),
    });
  };
});
