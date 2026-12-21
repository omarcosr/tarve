import type { StateStyle, Style } from "./protocol";
import type { IntrinsicStateStyle, IntrinsicStyle } from "./jsx-runtime";

function canonicalizeStateStyle(style: IntrinsicStateStyle | undefined): StateStyle | undefined {
  if (!style) return undefined;
  const result = { ...style } as IntrinsicStateStyle & Record<string, unknown>;
  if (result.background === undefined && result.backgroundColor !== undefined) result.background = result.backgroundColor;
  if (result.foreground === undefined && result.color !== undefined) result.foreground = result.color;
  delete result.backgroundColor;
  delete result.color;
  return result as StateStyle;
}

const STATES = ["hover", "focus", "focusVisible", "active", "disabled", "groupHover", "groupActive", "focusWithin", "inactive"] as const;
const edge = (value: unknown) => value === "space-between" ? "between" : value === "space-around" ? "around" : value === "space-evenly" ? "evenly" : value;

export function canonicalizeIntrinsicStyle(style: IntrinsicStyle | undefined): Style {
  // Callers own (and may write) the result: a new object each time.
  if (!style) return {};
  const result = { ...style } as IntrinsicStyle & Record<string, unknown>;
  if (result.direction === undefined && result.flexDirection !== undefined) result.direction = result.flexDirection;
  if (result.wrap === undefined && result.flexWrap !== undefined) result.wrap = result.flexWrap === "wrap-reverse" ? "reverse" : result.flexWrap === "wrap";
  if (result.autoFlow === undefined && result.gridAutoFlow !== undefined) result.autoFlow = result.gridAutoFlow;
  delete result.flexWrap;
  delete result.gridAutoFlow;
  if (result.background === undefined && result.backgroundColor !== undefined) result.background = result.backgroundColor;
  if (result.foreground === undefined && result.color !== undefined) result.foreground = result.color;
  if (result.radius === undefined && result.borderRadius !== undefined) result.radius = result.borderRadius;
  delete result.borderRadius;
  if (result.align === undefined && result.alignItems !== undefined) result.align = edge(result.alignItems) as Style["align"];
  if (result.justify === undefined && result.justifyContent !== undefined) result.justify = edge(result.justifyContent) as Style["justify"];
  if (typeof result.alignContent === "string") result.alignContent = edge(result.alignContent) as Style["alignContent"];
  if (typeof result.alignSelf === "string") result.alignSelf = edge(result.alignSelf) as Style["alignSelf"];
  delete result.alignItems;
  delete result.justifyContent;
  delete result.objectFit;
  delete result.flexDirection;
  delete result.backgroundColor;
  delete result.color;
  if (style) {
    for (let index = 0; index < STATES.length; index++) {
      const state = STATES[index]!;
      const canonical = canonicalizeStateStyle(style[state]);
      if (canonical) result[state] = canonical;
    }
  }
  if (style?.dark) result.dark = canonicalizeIntrinsicStyle(style.dark as IntrinsicStyle);
  if (style?.contrastMore) result.contrastMore = canonicalizeIntrinsicStyle(style.contrastMore);
  if (style?.forcedColors) result.forcedColors = canonicalizeIntrinsicStyle(style.forcedColors);
  if (style?.notForcedColors) result.notForcedColors = canonicalizeIntrinsicStyle(style.notForcedColors);
  return result as Style;
}
