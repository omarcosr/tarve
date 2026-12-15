import type { Control, Gradient, Style } from "../protocol";
import { GRADIENT, parseGradient } from "../css-shadow";
import { _nativeJsx, jsx, type BaseProps, type BindableChild, type ElementPointerEvent, type VNode } from "../jsx-runtime";
import { buttonVariants, theme, type ButtonVariant } from "../theme";
import { Icon } from "./icon";
import { Text } from "./text";
import { glassControl, resolveGlass, type GlassProp } from "./glass";
import { markPure } from "../memo";
import { isSignal } from "../signal";

export interface ButtonProps extends Omit<BaseProps, "children"> {
  /** The label; a signal in it (`{count}`) is text bound to it, updated without a render. */
  children?: BindableChild;
  variant?: ButtonVariant;
  size?: "sm" | "default" | "lg";
  disabled?: boolean;
  control?: Control;
  onClick?: (event: ElementPointerEvent) => void;
  onHover?: (hovered: boolean) => void;
  /**
   * Liquid Glass capsule: `true`, a variant or options. `destructive` tints it red,
   * `ghost` is clear glass without a shadow, `glass={{ tint }}` makes a prominent coloured one.
   */
  glass?: GlassProp;
}

function textOnlyContent(child: BindableChild): boolean {
  if (Array.isArray(child)) return child.every(textOnlyContent);
  return child == null || typeof child === "boolean" || typeof child === "string" || typeof child === "number" || isSignal(child);
}

/** Collects the label's strings, numbers and signals into `parts`, in order. */
function accessibleText(child: BindableChild, parts: unknown[]): void {
  if (Array.isArray(child)) for (const item of child) accessibleText(item, parts);
  else if (typeof child === "string" || typeof child === "number" || isSignal(child)) parts.push(child);
  else if (child && typeof child === "object") accessibleText(child.props.children, parts);
}

/**
 * The label of `parts`, spaced and trimmed: a string, or with signals among them the pieces the
 * reconciler keeps bound (`control.label`), so the label follows them without a render.
 */
function accessibleLabel(parts: unknown[]): string | unknown[] {
  // Strings at even indices, the signals between them at odd ones.
  const label: unknown[] = [];
  let text = "";
  for (let index = 0; index < parts.length; index++) {
    const part = parts[index];
    if (index > 0) text += " ";
    if (isSignal(part)) {
      label.push(text, part);
      text = "";
    } else text += String(part);
  }
  label.push(text);
  const last = label.length - 1;
  for (let index = 0; index <= last; index += 2) {
    let piece = (label[index] as string).replace(/\s+/g, " ");
    if (index === 0) piece = piece.trimStart();
    if (index === last) piece = piece.trimEnd();
    label[index] = piece;
  }
  return last === 0 ? label[0] as string : label;
}

function firstStopColor(gradient: Gradient): string {
  const stop = gradient.stops[0];
  return typeof stop === "string" ? stop : stop?.color ?? theme.colors.foreground;
}

/**
 * A button's label in the button's ink. Strings take the label size and weight; an element that
 * sets its own colour keeps it for everything inside (the nearest ancestor wins, as CSS inherits),
 * and one that sets its own font keeps that font for the strings inside.
 */
function composedContent(child: BindableChild, foreground: string, fonts = true, font: { size: number; weight: number } = { size: 14, weight: 500 }): BindableChild {
  if (Array.isArray(child)) return child.map(item => composedContent(item, foreground, fonts, font));
  if (child == null || typeof child === "boolean") return child;
  if (typeof child === "string" || typeof child === "number" || isSignal(child)) {
    return jsx(Text, fonts ? { size: font.size, weight: font.weight, color: foreground, children: child } : { color: foreground, children: child });
  }

  const props = child.props;
  if (child.type === Text) {
    return {
      ...child,
      props: {
        ...props,
        size: props.size ?? font.size,
        weight: props.weight ?? font.weight,
        ...(props.color === undefined && props.style?.foreground === undefined ? { color: foreground } : {}),
      },
    };
  }
  if (child.type === "span" || child.type === "p") {
    return {
      ...child,
      type: Text,
      props: {
        ...props,
        ...(props.size === undefined && props.style?.fontSize === undefined ? { size: font.size } : {}),
        ...(props.weight === undefined && props.style?.fontWeight === undefined ? { weight: font.weight } : {}),
        ...(props.color === undefined && props.style?.foreground === undefined && props.style?.color === undefined
          ? { color: foreground }
          : {}),
      },
    };
  }
  if (child.type === Icon) {
    return {
      ...child,
      props: {
        ...props,
        ...(props.color === undefined && props.style?.foreground === undefined ? { color: foreground } : {}),
      },
    };
  }
  if (child.type === "text") {
    return {
      ...child,
      props: {
        ...props,
        style: {
          fontSize: font.size,
          lineHeight: theme.font.lineHeight,
          fontWeight: font.weight,
          foreground,
          ...props.style,
        },
      },
    };
  }
  const style = (props.style ?? {}) as Record<string, unknown>;
  if (style.foreground !== undefined || style.color !== undefined || props.color !== undefined) return child;
  const ownFont = style.fontSize !== undefined || style.fontWeight !== undefined || props.size !== undefined;
  const children = props.children === undefined ? undefined : composedContent(props.children, foreground, fonts && !ownFont, font);
  if (children === undefined) return child;
  return { ...child, props: { ...props, children } };
}

const BUTTON_HEIGHT = { sm: 32, default: 36, lg: 40 } as const;

/** The variant's look as glass: plain glass, red-tinted for `destructive`, clear for `ghost`. */
function glassButton(glass: GlassProp, variant: ButtonVariant, height: number): Style {
  const resolved = resolveGlass(glass)!;
  const tint = resolved.tint ?? (variant === "destructive" ? `${theme.colors.destructive}/85` : undefined);
  const ghost = variant === "ghost" && !tint;
  return {
    ...glassControl({ ...resolved, tint, ...(ghost ? { variant: "clear" as const } : {}) }, height / 2, { shadow: !ghost }),
    padding: { left: Math.round(height * 0.45), right: Math.round(height * 0.45) },
    disabled: { opacity: 0.45 },
  };
}

export function Button({ variant = "default", size = "default", style, disabled, control, glass, children, ...props }: ButtonProps): VNode {
  const height = BUTTON_HEIGHT[size];
  const buttonStyle: Style = glass ? {
    height,
    fontSize: 14,
    lineHeight: theme.font.lineHeight,
    fontWeight: 600,
    userSelect: "none",
    align: "center",
    justify: "center",
    shrink: 0,
    ...glassButton(glass, variant, height),
    ...style,
  } : {
    height,
    padding: { left: 14, right: 14 },
    radius: theme.radius.sm,
    fontSize: 14,
    lineHeight: theme.font.lineHeight,
    fontWeight: 500,
    userSelect: "none",
    align: "center",
    justify: "center",
    disabled: {
      background: theme.colors.disabled,
      foreground: theme.colors.disabledForeground,
    },
    shrink: 0,
    ...buttonVariants[variant],
    ...style,
  };

  if (textOnlyContent(children)) {
    return _nativeJsx("button", {
      ...props,
      children,
      control,
      disabled,
      style: buttonStyle,
    });
  }

  const parts: unknown[] = [];
  accessibleText(children, parts);
  // Pieces holding signals pass as the label: the reconciler binds them.
  const label = accessibleLabel(parts) as string;
  const semanticControl: Control = control
    ? { ...control, ...(control.label || !label ? {} : { label }) }
    : { role: "button", ...(label ? { label } : {}) };
  const paint = disabled
    ? buttonStyle.disabled?.foreground ?? buttonStyle.foreground ?? theme.colors.foreground
    : buttonStyle.foreground ?? theme.colors.foreground;
  // Composed labels and icons take a colour; a gradient foreground passes its
  // first stop (wrap the label in <Text style={{ foreground: gradient }}> for gradient text).
  const foreground = typeof paint !== "string" ? firstStopColor(paint)
    : GRADIENT.test(paint) ? firstStopColor(parseGradient(paint)) : paint;

  return _nativeJsx("pressable", {
    ...props,
    // Labels take the button's own font (its CSS `font-size`/`font-weight`, else 14 px medium).
    children: composedContent(children, foreground, true, {
      size: typeof buttonStyle.fontSize === "number" ? buttonStyle.fontSize : 14,
      weight: typeof buttonStyle.fontWeight === "number" ? buttonStyle.fontWeight : 500,
    }),
    control: semanticControl,
    disabled,
    style: {
      direction: "row",
      gap: 8,
      ...buttonStyle,
    },
  });
}
// Its output is its props and the theme's constant tokens (see markPure): an unchanged list
// item holding a button is reused instead of compiled again.
markPure(Button);
