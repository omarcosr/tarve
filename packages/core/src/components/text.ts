import { jsx, type BaseProps, type BindableChild, type IntrinsicStyle, type Reactive, type VNode } from "../jsx-runtime";
import { canonicalizeIntrinsicStyle } from "../intrinsic-style";
import { markPure, markTextSlot } from "../memo";

export interface TextProps extends Omit<BaseProps, "style" | "children"> {
  size?: number;
  weight?: number;
  color?: string;
  style?: Reactive<IntrinsicStyle>;
  children?: BindableChild;
}

export function Text({ size, weight, color, style, ...props }: TextProps): VNode {
  // Signal values pass through untouched: the reconciler binds them.
  const canonicalStyle = canonicalizeIntrinsicStyle(style as IntrinsicStyle | undefined);
  // Unset font and colour inherit from the parent, like CSS; the theme gives the root values.
  let textStyle: object = canonicalStyle;
  if (size !== undefined || weight !== undefined || color !== undefined) {
    const font: Record<string, unknown> = {};
    if (size !== undefined) font.fontSize = size;
    if (weight !== undefined) font.fontWeight = weight;
    if (color !== undefined) font.foreground = color;
    textStyle = { ...font, ...canonicalStyle };
  }
  // The rest of the props is this element's own object.
  (props as Record<string, unknown>).style = textStyle;
  return jsx("text", props);
}
// Its output is its props (see markPure).
markPure(Text);
// Its children become the native text's children and nothing else (see markTextSlot).
markTextSlot(Text);
