/** Node values bound to signals: style keys, text pieces and control values, resolved as the node's own. */
import { resolveStyleString, resolveThemeStyle, type ThemeDefinition } from "../theme";
import { isSignal, type Signal } from "../signal";
import type { BoundInline } from "../inline-text";
import { foldVariants, logicalSide, writeLogical, type VariantContext } from "./variants";

/**
 * A node's value bound to a signal: a style key (resolved like the rest of the style when the
 * signal changes) or the text, made of the pieces it was written with (`Clicks: {count}`).
 */
export interface NodeBinding {
  signal: Signal<unknown>;
  /**
   * The style key, and the theme and viewport the node compiled with (`resolveBoundStyle`); for a
   * logical key (`paddingInlineStart`), whether the node is right to left, which picks its side.
   */
  style?: { key: string; theme: ThemeDefinition; viewport: [number, number]; rtl?: boolean };
  text?: unknown[];
  /**
   * A text node's white space and `textTransform`, which its pieces lay out with as they compiled
   * (`layoutPlain`); `collapse`: the node is `display: none` while that text is empty.
   */
  layout?: { whiteSpace: string; transform: unknown; collapse?: true };
  /** Computed the first time this text is sent. False for a text with one binding. */
  textBatch?: TextBindingBatch | false;
  /** A control field (a slider's `value`, an accessible `label`), set by a patch of the node. */
  control?: "value" | "label";
  /** A bound label's pieces (`control: "label"`), as `text` holds a text's. */
  label?: unknown[];
  /** A text whose signal sits among phrasing elements (`Total <strong>{n}</strong>`): its text and runs, set by a patch. */
  inline?: BoundInline;
}
interface TextBindingBatch {
  lastFlush: number;
}

/** A node's text bindings share its pieces and send the resulting text once per flush. */
export function textBindingBatch(binding: NodeBinding, bindings: NodeBinding[] | undefined): TextBindingBatch | false {
  let batch: TextBindingBatch | undefined;
  let first: NodeBinding | undefined;
  if (bindings && bindings.length > 1) {
    for (const other of bindings) {
      if (other.text !== binding.text) continue;
      if (other.textBatch) return binding.textBatch = other.textBatch;
      if (first) {
        batch ??= first.textBatch = { lastFlush: 0 };
        other.textBatch = batch;
      } else first = other;
    }
  }
  return binding.textBatch = batch ?? false;
}

/** A bound control value as the control takes it: a number within its `min` and `max`. */
export function boundControlValue(value: unknown, control: { min?: number; max?: number }): number {
  const number = Number(value);
  if (!Number.isFinite(number)) return control.min ?? 0;
  return Math.max(control.min ?? -Infinity, Math.min(number, control.max ?? Infinity));
}
const noop = (): void => {};
/**
 * Writes the style values a bound signal's `value` stands for into `out`, resolved like the rest
 * of the style; a logical key's lands on its side of `current`'s (the node's style now).
 */
export function resolveBoundStyle(binding: NonNullable<NodeBinding["style"]>, value: unknown, out: Map<string, unknown>, current: Readonly<Record<string, unknown>>): void {
  const { key, theme: bindingTheme } = binding;
  if (binding.rtl !== undefined) {
    const resolved = typeof value === "string" ? resolveStyleString(key, value, bindingTheme) : value;
    const group = logicalSide(key)![0];
    const physical: Record<string, unknown> = group === "inset" ? {} : { [group]: current[group] };
    writeLogical(physical, key, resolved, binding.rtl);
    for (const name in physical) out.set(name, physical[name]);
    return;
  }
  // Strings and numbers (a colour, an opacity) resolve on their own, as resolveThemeStyle
  // would; anything else (a gradient, a shadow) goes through the whole resolution.
  if (typeof value === "string") out.set(key, resolveStyleString(key, value, bindingTheme));
  else if (typeof value === "number") out.set(key, value);
  else {
    const context: VariantContext = { viewportWidth: binding.viewport[0], viewportHeight: binding.viewport[1], usedViewport: noop, usedPosition: noop };
    const resolved = resolveThemeStyle(foldVariants({ [key]: value } as never, bindingTheme, context), bindingTheme) as Record<string, unknown>;
    for (const name in resolved) out.set(name, resolved[name]);
  }
}
/** The text of bound pieces now: signals read, the rest as written. */
export function boundText(parts: readonly unknown[]): string {
  let text = "";
  for (let index = 0; index < parts.length; index++) {
    const part = parts[index];
    if (part == null || typeof part === "boolean") continue;
    text += isSignal(part) ? String(part.value ?? "") : String(part);
  }
  return text;
}
const LABEL_FALLBACK = Symbol("tarve.labelFallback");
type LabelPieces = unknown[] & { [LABEL_FALLBACK]?: string };
/** Label pieces holding signals that read as `fallback` while their text is empty (`<caption>{title}</caption>` names a table "Table"). */
export function labelOr(parts: unknown[], fallback: string): unknown[] {
  (parts as LabelPieces)[LABEL_FALLBACK] = fallback;
  return parts;
}
/** A bound label's text now: its pieces' (`boundText`), or their `labelOr` fallback while that is empty. */
export function boundLabel(parts: readonly unknown[]): string {
  return boundText(parts) || ((parts as LabelPieces)[LABEL_FALLBACK] ?? "");
}
/** Text pieces when they hold a signal: a signal, or a list of strings, numbers and signals. */
export function signalParts(children: unknown): unknown[] | undefined {
  if (isSignal(children)) return [children];
  if (!Array.isArray(children)) return undefined;
  let found = false;
  for (let index = 0; index < children.length; index++) {
    const child = children[index];
    if (isSignal(child)) found = true;
    else if (child != null && typeof child !== "string" && typeof child !== "number" && typeof child !== "boolean") return undefined;
  }
  return found ? children : undefined;
}
