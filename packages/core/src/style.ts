import type { Style as ProtocolStyle } from "./protocol";

export type Style = ProtocolStyle;

function mergeStyles(styles: readonly (ProtocolStyle | null | undefined | false)[]): ProtocolStyle {
  const result: ProtocolStyle = {};
  for (const style of styles) {
    if (!style) continue;
    const { hover, focus, focusVisible, active, disabled } = result;
    Object.assign(result, style);
    if (style.hover) result.hover = { ...hover, ...style.hover };
    if (style.focus) result.focus = { ...focus, ...style.focus };
    if (style.focusVisible) result.focusVisible = { ...focusVisible, ...style.focusVisible };
    if (style.active) result.active = { ...active, ...style.active };
    if (style.disabled) result.disabled = { ...disabled, ...style.disabled };
  }
  return result;
}

/** Typed style helpers. `create` is allocation-free; `merge` deep-merges visual state objects. */
export const Style = {
  create<const T extends ProtocolStyle | Record<string, ProtocolStyle>>(value: T): T {
    return value;
  },
  merge(...styles: (ProtocolStyle | null | undefined | false)[]): ProtocolStyle {
    return mergeStyles(styles);
  },
} as const;
