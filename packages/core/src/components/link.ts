import type { Style } from "../protocol";
import type { BindableChild, IntrinsicStyle, VNode } from "../jsx-runtime";
import { openExternal } from "../bridge";
import { canonicalizeIntrinsicStyle } from "../intrinsic-style";
import { theme } from "../theme";
import { Pressable, type PressableProps } from "./pressable";
import { Text } from "./text";
import { markPure } from "../memo";
import { isSignal } from "../signal";

export interface LinkProps extends Omit<PressableProps, "control" | "style" | "children"> {
  href: string;
  /** The link's text; a signal in it (`{count}`) is text bound to it, updated without a render. */
  children?: BindableChild;
  style?: IntrinsicStyle;
  /** Accessible label override for icon-only or otherwise non-textual links. */
  label?: string;
}

function isPlainTextChild(child: BindableChild): boolean {
  if (child == null || typeof child === "boolean" || typeof child === "string" || typeof child === "number" || isSignal(child)) return true;
  return Array.isArray(child) && child.every(isPlainTextChild);
}

/**
 * The link's text: a string, or with signals in it its pieces, which the reconciler keeps bound
 * (`control.label`), so the label follows them without a render.
 */
function accessibleText(child: BindableChild): string | unknown[] {
  const parts: unknown[] = [];
  let bound = false;
  const collect = (item: BindableChild): void => {
    if (item == null || typeof item === "boolean") return;
    if (Array.isArray(item)) item.forEach(collect);
    else if (isSignal(item)) {
      parts.push(item);
      bound = true;
    } else if (typeof item === "string" || typeof item === "number") parts.push(item);
    else collect(item.props.children);
  };
  collect(child);
  return bound ? parts : parts.join("").trim();
}

/** Native hyperlink primitive. Opens `href` through the platform's registered URI handler. */
export function Link({ href, label, children, style, disabled, onClick, ...props }: LinkProps): VNode {
  if (typeof href !== "string" || href.trim().length === 0) {
    throw new Error("Link requires a non-empty href.");
  }

  const linkStyle: Style = {
    textDecoration: "underline",
    foreground: theme.colors.primary,
    ...canonicalizeIntrinsicStyle(style),
  };
  const textStyle: Style = {
    foreground: linkStyle.foreground ?? theme.colors.primary,
    ...(linkStyle.fontSize !== undefined ? { fontSize: linkStyle.fontSize } : {}),
    ...(linkStyle.fontWeight !== undefined ? { fontWeight: linkStyle.fontWeight } : {}),
    ...(linkStyle.fontFamily !== undefined ? { fontFamily: linkStyle.fontFamily } : {}),
    ...(linkStyle.lineHeight !== undefined ? { lineHeight: linkStyle.lineHeight } : {}),
    ...(linkStyle.textAlign !== undefined ? { textAlign: linkStyle.textAlign } : {}),
  };
  const renderedChildren = isPlainTextChild(children)
    ? Text({ children, style: textStyle })
    : children;
  // Pieces holding signals pass as the label: the reconciler binds them.
  const accessibleLabel = (label?.trim() ?? accessibleText(children)) as string;

  return Pressable({
    ...props,
    disabled,
    children: renderedChildren,
    style: linkStyle,
    control: accessibleLabel ? { role: "link", label: accessibleLabel } : { role: "link" },
    onClick: event => {
      if (disabled) return;
      onClick?.(event);
      openExternal(href);
    },
  });
}
// Its output is its props (see markPure); the click handler only reads them.
markPure(Link);
