import { Icon, Input, Pressable, Row, Text, View, component, createRef, logicalArrow, renderDirection, store, textField, theme, type Ref, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { FOCUS_RING, LiveRegion, TARGET, TOUCH_TARGET, controlled } from "./shared";

const c = theme.colors;
const SEPARATORS = [",", ";"] as const;
/** A one-line field holds neither: whatever the separators, each ends a token. */
const BREAKS = ["\n", "\t"];

export interface TokenFieldProps {
  /** The group's node id; the field is `${id}-input`, the tokens `${id}-token-<index>`. */
  id: string;
  /** Controlled: the tokens. */
  value?: readonly string[];
  /** Uncontrolled: the first tokens. */
  defaultValue?: readonly string[];
  label?: string;
  placeholder?: string;
  /** What ends a token as it is typed or pasted (default `,` `;`); Enter, a line break and a tab always end one too. */
  separators?: readonly string[];
  /** Turns a token down: `false`, or the reason screen readers hear. */
  validate?: (token: string) => boolean | string;
  /** Keep a token that is already there (default false: it is left out, and that is announced). */
  allowDuplicates?: boolean;
  maxTokens?: number;
  disabled?: boolean;
  /** The remove button's name for a token (default "Remove <token>"). */
  removeLabel?: (token: string) => string;
  onValueChange?: (tokens: string[]) => void;
  style?: Style;
}

interface TokenFieldState { own: string[]; text: string; message: string }

/**
 * Text that turns into chips: Enter or a separator ends a token, a paste splits on the separators,
 * Backspace in the empty field (or Arrow Left) goes to the last chip, and Backspace or Delete on a
 * chip removes it. The chips are a listbox's options; each change is announced.
 */
export const TokenField = component<TokenFieldProps>(initial => {
  const state = store<TokenFieldState>({ own: [...(initial.defaultValue ?? [])], text: "", message: "" });
  const input = createRef();
  const chips = new Map<number, Ref>();
  const chipRef = (index: number) => {
    let ref = chips.get(index);
    if (!ref) chips.set(index, ref = createRef());
    return ref;
  };

  return props => {
    const { id, label, placeholder, separators = SEPARATORS, validate, allowDuplicates, maxTokens, disabled, onValueChange, style } = props;
    const tokens = [...controlled(props.value, state.own)];
    const direction = renderDirection(style?.textDirection);
    const removeLabel = props.removeLabel ?? ((token: string) => `Remove ${token}`);
    const joiner = separators.find(separator => separator.trim() !== "") ?? " ";
    const ends = (char: string) => BREAKS.includes(char) || separators.includes(char);

    const set = (next: string[], message: string) => {
      state.own = next;
      state.message = message;
      onValueChange?.(next);
    };
    /** Adds the pieces it can, announcing what it turned down, and gives back the ones it did not add. */
    const add = (pieces: readonly string[]): string[] => {
      const next = [...tokens];
      const notes: string[] = [];
      const left: string[] = [];
      const words = pieces.map(piece => piece.trim()).filter(Boolean);
      for (const [index, token] of words.entries()) {
        if (maxTokens !== undefined && next.length >= maxTokens) { notes.push(`No more than ${maxTokens}`); left.push(...words.slice(index)); break; }
        if (!allowDuplicates && next.includes(token)) { notes.push(`${token} is already there`); left.push(token); continue; }
        const verdict = validate?.(token) ?? true;
        if (verdict !== true) { notes.push(typeof verdict === "string" ? verdict : `${token} is not valid`); left.push(token); continue; }
        next.push(token);
      }
      const added = next.slice(tokens.length);
      if (added.length > 0) set(next, [`Added ${added.join(", ")}`, ...notes].join(". "));
      else if (notes.length > 0) state.message = notes.join(". ");
      return left;
    };
    const split = (text: string) => {
      const pieces: string[] = [];
      let piece = "";
      for (const char of text) {
        if (ends(char)) { pieces.push(piece); piece = ""; }
        else piece += char;
      }
      return { pieces, rest: piece };
    };
    /** Makes tokens of what `text` ends with a separator; what was turned down stays in the field to be put right. */
    const take = (text: string, all: boolean) => {
      const { pieces, rest } = split(text);
      const left = add(all ? [...pieces, rest] : pieces);
      state.text = [...left, ...(all ? [] : [rest])].filter(Boolean).join(joiner);
    };
    const remove = (index: number, focusAfter: number | "input") => {
      const token = tokens[index]!;
      set(tokens.filter((_, at) => at !== index), `Removed ${token}`);
      if (focusAfter === "input" || focusAfter < 0 || focusAfter >= tokens.length - 1) input.current?.focus();
      else chipRef(focusAfter).current?.focus();
    };

    const chip = (token: string, index: number) => jsx(View, {
      key: index,
      id: `${id}-token-${index}`,
      ref: chipRef(index),
      focusable: !disabled,
      role: "option",
      "aria-label": token,
      aria: { posInSet: index + 1, setSize: tokens.length },
      onKeyDown: (key: string) => {
        if (disabled) return;
        switch (logicalArrow(key, direction)) {
          case "Backspace": remove(index, index > 0 ? index - 1 : 0); break;
          case "Delete": remove(index, index < tokens.length - 1 ? index : "input"); break;
          case "ArrowLeft": if (index > 0) chipRef(index - 1).current?.focus(); break;
          case "ArrowRight": if (index < tokens.length - 1) chipRef(index + 1).current?.focus(); else input.current?.focus(); break;
          case "Home": chipRef(0).current?.focus(); break;
          case "End": input.current?.focus(); break;
        }
      },
      style: { direction: "row", align: "center", gap: 2, height: 26, padding: { left: 8, right: 2 }, radius: theme.radius.sm,
        background: c.secondary, focus: { background: c.secondaryHover }, pointerCoarse: { height: 32 }, ...FOCUS_RING },
      children: [
        jsx(Text, { size: 13, color: c.secondaryForeground, children: token }),
        jsx(Pressable, {
          id: `${id}-token-${index}-remove`,
          focusable: false,
          disabled,
          role: "button",
          "aria-label": removeLabel(token),
          onClick: () => remove(index, "input"),
          style: { width: 22, height: 22, radius: 11, align: "center", justify: "center", background: "#00000000",
            hover: { background: c.secondaryActive }, pointerCoarse: { width: 28, height: 28, radius: 14 } },
          children: jsx(Icon, { name: "x", size: 12, color: c.secondaryForeground }),
        }),
      ],
    });

    return jsx(Row, {
      id,
      role: "group",
      "aria-label": label,
      disabled,
      gap: 4,
      style: { width: 320, minHeight: 38, wrap: true, align: "center", padding: 4, radius: theme.radius.sm, borderWidth: 1,
        borderColor: c.border, background: disabled ? c.disabled : c.input, focusWithin: { borderColor: c.ring },
        pointerCoarse: { minHeight: TOUCH_TARGET }, ...style },
      children: [
        tokens.length > 0 ? jsx(Row, {
          key: "tokens",
          id: `${id}-tokens`,
          role: "listbox",
          "aria-label": label,
          aria: { orientation: "horizontal" },
          gap: 4,
          style: { wrap: true, shrink: 1 },
          children: tokens.map(chip),
        }) : null,
        jsx(Input, {
          key: "input",
          id: `${id}-input`,
          ref: input,
          value: state.text,
          placeholder: tokens.length === 0 ? placeholder : undefined,
          disabled,
          "aria-label": label,
          onChange: (text: string) => take(text, false),
          onSubmit: () => take(state.text, true),
          // A paste reaches the app as the clipboard holds it: line breaks and tabs, which a
          // one-line field leaves out, end tokens too.
          onPasteText: (pasted: string) => {
            const text = pasted.replace(/\r\n?/g, "\n");
            const field = textField(`${id}-input`);
            if (![...text].some(ends)) return field.insertText(text);
            const selection = field.selection();
            const [start, end] = selection ? [selection.start, selection.end] : [state.text.length, state.text.length];
            take(state.text.slice(0, start) + text + state.text.slice(end), false);
          },
          onKeyDown: (key: string) => {
            if (state.text !== "" || tokens.length === 0) return;
            const logical = logicalArrow(key, direction);
            if (key === "Backspace" || logical === "ArrowLeft") chipRef(tokens.length - 1).current?.focus();
          },
          style: { flex: 1, minWidth: 96, height: 28, borderWidth: 0, background: "#00000000", padding: { left: 4, right: 4 },
            focus: { outlineWidth: 0 }, focusVisible: { outlineWidth: 0 }, pointerCoarse: { height: Math.max(TARGET, 32) } },
        }),
        LiveRegion({ id: `${id}-status`, message: state.message }),
      ],
    });
  };
}) as (props: TokenFieldProps) => VNode;
