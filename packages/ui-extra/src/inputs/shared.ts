import { Text, View, theme, type AccessibleAction, type AccessibleActionEvent, type Style, type VNode } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";

const c = theme.colors;

/** Out of sight, still read by screen readers (Tailwind's `sr-only`). */
export const SR_ONLY: Style = { position: "absolute", width: 1, height: 1, padding: 0, margin: -1, overflow: "hidden", whiteSpace: "nowrap" };

/** The ring a focused part draws from the keyboard: focusable views draw none of their own. */
export const FOCUS_RING: Style = { focusVisible: { outlineWidth: 2, outlineColor: c.ring, outlineOffset: 2 } };

/** WCAG 2.2's 24 px pointer target, 44 px under a finger (Apple's and Android's guidance). */
export const TARGET = 24;
export const TOUCH_TARGET = 44;

export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

/**
 * `value` without binary fraction noise: at 15 significant digits, as many as a double keeps (0.1 * 3 → 0.3).
 * Integers carry none, and at 15 digits a long one would change (Number.MAX_VALUE → Infinity).
 */
export function exact(value: number): number {
  return Number.isInteger(value) ? value : Number(value.toPrecision(15));
}

/** Decimal places of `value` without binary fraction noise (0.25 → 2, 1e-3 → 3, 0.1 * 3 → 1). */
export function decimals(value: number): number {
  if (!Number.isFinite(value) || Number.isInteger(value)) return 0;
  const text = String(exact(value));
  const exponent = /e-(\d+)$/.exec(text);
  if (exponent) return Number(exponent[1]) + (text.split("e")[0]!.split(".")[1]?.length ?? 0);
  return text.split(".")[1]?.length ?? 0;
}

/** `value`'s decimal digits moved `by` places, in decimal rather than binary arithmetic. */
function shifted(value: number, by: number): number {
  const [digits, exponent = "0"] = String(value).split("e");
  return Number(`${digits}e${Number(exponent) + by}`);
}

/**
 * `value` rounded to `places` decimals as Intl writes it: from its shortest decimal form, half away
 * from zero (1.005 → 1.01, where `toFixed` gives 1.00), and never -0.
 */
export function roundTo(value: number, places: number): number {
  if (!Number.isFinite(value)) return value;
  const rounded = Math.sign(value) * shifted(Math.round(shifted(Math.abs(value), places)), -places);
  return rounded === 0 ? 0 : rounded;
}

/** A polite live region: screen readers read `message` when it changes. */
export function LiveRegion({ id, message }: { id: string; message: string }): VNode {
  return jsx(View, { id, role: "status", style: SR_ONLY, children: jsx(Text, { children: message }) });
}

/** What screen readers may ask of a hand-drawn slider or spin button (`aria.actions`). */
export const RANGE_ACTIONS: AccessibleAction[] = ["increment", "decrement", "setValue"];

/** `onAccessibleAction` of a range: increment and decrement step it, setValue sets a number. */
export function rangeAction(step: (by: 1 | -1) => void, set: (value: number) => void): (event: AccessibleActionEvent) => void {
  return ({ action, value }) => {
    if (action === "increment") step(1);
    else if (action === "decrement") step(-1);
    else if (action === "setValue") {
      const number = typeof value === "number" ? value : typeof value === "string" && value.trim() !== "" ? Number(value) : NaN;
      if (Number.isFinite(number)) set(number);
    }
  };
}

/** The value a controlled prop holds, else the component's own. */
export function controlled<T>(prop: T | undefined, own: T): T {
  return prop === undefined ? own : prop;
}
