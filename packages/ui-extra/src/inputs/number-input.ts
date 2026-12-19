import { Icon, Input, Pressable, Row, Text, View, component, logicalArrow, renderDirection, store, theme, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { formatLocaleNumber, parseLocaleNumber } from "./locale";
import { FOCUS_RING, RANGE_ACTIONS, TARGET, TOUCH_TARGET, clamp, controlled, decimals, rangeAction, roundTo } from "./shared";

const c = theme.colors;

interface NumberRules { min?: number; max?: number; step: number; precision: number }

function rules(props: { min?: number; max?: number; step?: number; precision?: number }, component: string): NumberRules {
  const { min, max, step = 1 } = props;
  const precision = props.precision ?? decimals(step);
  if (!Number.isFinite(step) || step <= 0 || (min !== undefined && !Number.isFinite(min)) || (max !== undefined && !Number.isFinite(max))
    || (min !== undefined && max !== undefined && max < min) || !Number.isInteger(precision) || precision < 0 || precision > 20) {
    throw new RangeError(`${component} requires step > 0, finite min ≤ max and a precision of 0–20`);
  }
  return { min, max, step, precision };
}

/** `value` rounded to `precision` as Intl writes it, and kept within min/max. */
function settle(value: number, { min, max, precision }: NumberRules): number {
  return roundTo(clamp(value, min ?? -Infinity, max ?? Infinity), precision);
}

/** `from` moved `steps` steps along the step grid from `min` (0 without one), as a native spin button does. */
function stepFrom(from: number | null, steps: number, r: NumberRules): number {
  const base = r.min ?? 0;
  if (from === null) return settle(steps > 0 ? base : r.max ?? base, r);
  const index = (from - base) / r.step;
  // Off the grid, the first step lands on it (HTML's stepUp/stepDown).
  const onGrid = Math.abs(index - Math.round(index)) < 1e-9;
  const target = onGrid ? Math.round(index) + steps : steps > 0 ? Math.floor(index) + steps : Math.ceil(index) + steps;
  return settle(base + target * r.step, r);
}

function pageSteps(r: NumberRules): number {
  return r.min !== undefined && r.max !== undefined ? Math.max(1, Math.round((r.max - r.min) / r.step / 10)) : 10;
}

function stepButton(label: string, icon: "minus" | "plus", disabled: boolean, onPress: () => void, id: string): VNode {
  return jsx(Pressable, {
    id,
    focusable: false,
    keepFocus: true,
    disabled,
    role: "button",
    "aria-label": label,
    onClick: onPress,
    style: { width: 32, minWidth: TARGET, height: "100%", align: "center", justify: "center", shrink: 0,
      background: "#00000000", hover: { background: c.muted }, active: { background: c.secondaryActive },
      pointerCoarse: { width: TOUCH_TARGET } },
    children: jsx(Icon, { name: icon, size: 14, color: disabled ? c.disabledForeground : c.foreground }),
  });
}

export interface NumberInputProps {
  /** The field's node id; the buttons are `${id}-decrement` and `${id}-increment`. */
  id: string;
  /** Controlled: the number, or null for an empty field. */
  value?: number | null;
  /** Uncontrolled: the first value (empty without it). */
  defaultValue?: number | null;
  min?: number;
  max?: number;
  step?: number;
  /** Decimals shown and kept; the step's without it. */
  precision?: number;
  /** BCP 47 tag the value is written and read in ("de-DE" takes "1.234,5"); the runtime's default without it. */
  locale?: string;
  /** Group thousands while not editing (default true). */
  useGrouping?: boolean;
  label?: string;
  placeholder?: string;
  disabled?: boolean;
  readOnly?: boolean;
  /** The − and + buttons beside the field (default true). */
  stepper?: boolean;
  /** Names of the − and + buttons (default "Decrease", "Increase"). */
  stepLabels?: readonly [string, string];
  /** A typed value is committed (Enter, blur) or a step taken. */
  onValueChange?: (value: number | null) => void;
  style?: Style;
}

interface NumberInputState { own: number | null; draft: string | undefined }

/**
 * A number field (WAI-ARIA spin button): typed in the locale's own digits and separators,
 * committed on Enter or blur (rounded to `precision`, kept within min/max; text that is no number
 * goes back to the value), stepped by Arrow Up/Down, Page Up/Down and the − and + buttons.
 */
export const NumberInput = component<NumberInputProps>(initial => {
  const state = store<NumberInputState>({ own: initial.defaultValue ?? null, draft: undefined });
  return props => {
    const { id, locale, useGrouping = true, label, placeholder, disabled, readOnly, stepper = true, onValueChange, style } = props;
    const r = rules(props, "NumberInput");
    const value = controlled(props.value, state.own);
    const shown = value === null ? "" : formatLocaleNumber(value, locale, r.precision, useGrouping);
    const change = (next: number | null) => {
      state.draft = undefined;
      if (next === value) return;
      state.own = next;
      onValueChange?.(next);
    };
    const commit = () => {
      if (state.draft === undefined) return;
      const text = state.draft;
      if (text.trim() === "") return change(null);
      const parsed = parseLocaleNumber(text, locale);
      if (parsed === undefined) state.draft = undefined;
      else change(settle(parsed, r));
    };
    const current = () => {
      if (state.draft === undefined) return value;
      const parsed = parseLocaleNumber(state.draft, locale);
      return parsed === undefined ? value : parsed;
    };
    const step = (steps: number) => {
      if (disabled || readOnly) return;
      change(stepFrom(current(), steps, r));
    };
    const invalid = state.draft !== undefined && state.draft.trim() !== "" && parseLocaleNumber(state.draft, locale) === undefined;
    const field = jsx(Input, {
      id,
      value: state.draft ?? shown,
      placeholder,
      disabled,
      readOnly,
      role: "spinbutton",
      "aria-label": label,
      aria: { valueNow: value ?? undefined, valueMin: r.min, valueMax: r.max, valueText: value === null ? undefined : shown, invalid },
      inputMode: r.precision > 0 || (r.min ?? -1) < 0 ? "decimal" : "numeric",
      onChange: (text: string) => { state.draft = text; },
      onSubmit: commit,
      onBlur: commit,
      onEscape: () => { state.draft = undefined; },
      onKeyDown: (key: string) => {
        if (key === "ArrowUp") step(1);
        else if (key === "ArrowDown") step(-1);
        else if (key === "PageUp") step(pageSteps(r));
        else if (key === "PageDown") step(-pageSteps(r));
      },
      style: stepper
        ? { flex: 1, minWidth: 0, height: "100%", borderWidth: 0, radius: 0, background: "#00000000", textAlign: "end",
          focus: { outlineWidth: 0 }, focusVisible: { outlineWidth: 0 } }
        : { width: "100%", height: "100%", textAlign: "end" },
    });
    if (!stepper) {
      return jsx(View, { style: { width: 160, height: 38, pointerCoarse: { height: TOUCH_TARGET }, ...style }, children: field });
    }
    const [decrease, increase] = props.stepLabels ?? ["Decrease", "Increase"];
    const inert = disabled === true || readOnly === true;
    return jsx(Row, {
      style: {
        width: 176, height: 38, align: "stretch", radius: theme.radius.sm, borderWidth: 1, borderColor: invalid ? c.destructive : c.border,
        background: inert ? c.disabled : c.input, overflow: "hidden", focusWithin: { borderColor: c.ring },
        pointerCoarse: { height: TOUCH_TARGET }, ...style,
      },
      children: [
        stepButton(decrease, "minus", inert || (value !== null && r.min !== undefined && value <= r.min), () => step(-1), `${id}-decrement`),
        field,
        stepButton(increase, "plus", inert || (value !== null && r.max !== undefined && value >= r.max), () => step(1), `${id}-increment`),
      ],
    });
  };
}) as (props: NumberInputProps) => VNode;

export interface StepperProps {
  /** The spin button's node id; the buttons are `${id}-decrement` and `${id}-increment`. */
  id: string;
  value?: number;
  defaultValue?: number;
  min?: number;
  max?: number;
  step?: number;
  precision?: number;
  locale?: string;
  label?: string;
  /** What is shown and read for a value ("3 tickets"); the locale's number without it. */
  formatValue?: (value: number) => string;
  disabled?: boolean;
  stepLabels?: readonly [string, string];
  onValueChange?: (value: number) => void;
  style?: Style;
}

/**
 * A − value + control (WAI-ARIA spin button without a text field): the value takes focus and steps
 * by Arrow Up/Down (and the arrow toward + or −, mirrored right to left), Page Up/Down and
 * Home/End to min/max, or by a screen reader's increment, decrement and set value.
 */
export const Stepper = component<StepperProps>(initial => {
  const state = store({ own: initial.defaultValue ?? initial.min ?? 0 });
  return props => {
    const { id, locale, label, formatValue, disabled, onValueChange, style } = props;
    const r = rules(props, "Stepper");
    const value = settle(controlled(props.value, state.own), r);
    const text = formatValue ? formatValue(value) : formatLocaleNumber(value, locale, r.precision);
    const direction = renderDirection(style?.textDirection);
    const set = (next: number) => {
      if (disabled || next === value) return;
      state.own = next;
      onValueChange?.(next);
    };
    const step = (steps: number) => set(stepFrom(value, steps, r));
    const [decrease, increase] = props.stepLabels ?? ["Decrease", "Increase"];
    return jsx(Row, {
      gap: 4,
      disabled,
      style: { height: 36, align: "stretch", pointerCoarse: { height: TOUCH_TARGET }, ...style },
      children: [
        stepButton(decrease, "minus", disabled === true || (r.min !== undefined && value <= r.min), () => step(-1), `${id}-decrement`),
        jsx(View, {
          id,
          focusable: !disabled,
          role: "spinbutton",
          "aria-label": label,
          aria: { valueNow: value, valueMin: r.min, valueMax: r.max, valueText: text, actions: disabled ? undefined : RANGE_ACTIONS },
          onAccessibleAction: rangeAction(step, next => set(settle(next, r))),
          onKeyDown: (key: string) => {
            const logical = logicalArrow(key, direction);
            if (logical === "ArrowUp" || logical === "ArrowRight") step(1);
            else if (logical === "ArrowDown" || logical === "ArrowLeft") step(-1);
            else if (key === "PageUp") step(pageSteps(r));
            else if (key === "PageDown") step(-pageSteps(r));
            else if (key === "Home" && r.min !== undefined) set(r.min);
            else if (key === "End" && r.max !== undefined) set(r.max);
          },
          style: { minWidth: 48, padding: { left: 8, right: 8 }, align: "center", justify: "center", radius: theme.radius.sm,
            borderWidth: 1, borderColor: c.border, background: disabled ? c.disabled : c.input, ...FOCUS_RING },
          children: jsx(Text, { size: 14, weight: 500, color: disabled ? c.disabledForeground : c.foreground, children: text }),
        }),
        stepButton(increase, "plus", disabled === true || (r.max !== undefined && value >= r.max), () => step(1), `${id}-increment`),
      ],
    });
  };
}) as (props: StepperProps) => VNode;
