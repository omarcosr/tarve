import type { Style } from "./protocol";
import { jsx, type AriaAttributes, type BaseProps, type Child, type VNode } from "./jsx-runtime";
import { accessibleProps } from "./reconciler/aria";
import { Column, Icon, Pressable, Row, Text, View, type ViewProps } from "./components";
import { theme } from "./theme";
import { markPure } from "./memo";
import { isSignal, type Bindable } from "./signal";
import { glassInk, glassWash, resolveGlass, type GlassProp } from "./components/glass";
import { renderDirection } from "./render-scope";

const c = theme.colors;

export interface CheckboxProps extends BaseProps {
  checked: boolean;
  label: string;
  disabled?: boolean;
  onCheckedChange?: (checked: boolean) => void;
}
export function Checkbox({ checked, label, disabled, onCheckedChange, style, ...props }: CheckboxProps): VNode {
  return jsx(Pressable, {
    ...props, disabled, control: { role: "checkbox", label, checked },
    onClick: () => onCheckedChange?.(!checked),
    style: { direction: "row", align: "center", gap: 9, minHeight: 28, ...style },
    children: [
      jsx(View, { style: { width: 18, height: 18, shrink: 0, radius: 4, borderWidth: 1,
        borderColor: checked ? c.primary : c.border, background: checked ? c.primary : c.input,
        justify: "center", align: "center" },
        children: jsx(Icon, { name: "check", size: 14, color: checked ? c.primaryForeground : "#00000000" }) }),
      jsx(Text, { color: disabled ? c.disabledForeground : typeof style?.foreground === "string" ? style.foreground : c.foreground, children: label }),
    ],
  });
}

export interface SwitchProps extends BaseProps {
  checked: boolean;
  label: string;
  disabled?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  /** The iOS 26 switch: a wide track (green, or the glass's tint, when on) under a glass knob. */
  glass?: GlassProp;
}
export function Switch({ checked, label, disabled, onCheckedChange, glass, style, ...props }: SwitchProps): VNode {
  const resolved = resolveGlass(glass);
  // The thumb sits at the track's start when off: its right edge right-to-left.
  const side = renderDirection(style?.textDirection) === "rtl" ? "right" : "left";
  if (resolved) {
    const surface = { ...resolved, tint: undefined };
    const ink = typeof style?.foreground === "string" ? style.foreground : glassInk(surface);
    return jsx(Pressable, {
      ...props, disabled, control: { role: "switch", label, checked },
      onClick: () => onCheckedChange?.(!checked),
      style: { direction: "row", align: "center", justify: "between", gap: 12, minHeight: 32, background: "#00000000",
        disabled: { opacity: 0.45 }, ...style },
      children: [
        jsx(Text, { color: ink, children: label }),
        jsx(View, { style: { position: "relative", width: 54, height: 26, shrink: 0, radius: 13,
          background: checked ? resolved.tint ?? "#34c759" : glassWash(surface, 16),
          transition: { background: { duration: 240, easing: "easeOut" } } },
          children: jsx(View, { style: { position: "absolute", top: 2, [side]: checked ? 22 : 2, width: 30, height: 22, radius: 11,
            background: "#fffffff2", glass: { blur: 0.5, saturate: 1, refraction: 10, highlight: 1, magnify: 0.12 },
            boxShadow: [{ y: 2, blur: 6, color: "#00000033" }, { y: 0, blur: 1, color: "#0000001a" }],
            transition: { [side]: { duration: 300, easing: "easeOut" } } } }) }),
      ],
    });
  }
  return jsx(Pressable, {
    ...props, disabled, control: { role: "switch", label, checked },
    onClick: () => onCheckedChange?.(!checked),
    style: { direction: "row", align: "center", gap: 9, minHeight: 28, ...style },
    children: [
      jsx(View, { style: { position: "relative", width: 36, height: 20, shrink: 0, radius: 10,
        background: disabled ? c.disabled : checked ? c.primary : c.border },
        children: jsx(View, { style: { position: "absolute", top: 2, [side]: checked ? 18 : 2,
          // On the checked track (`primary`) the thumb takes `primaryForeground`: the dark theme's
          // primary is near-white, the same as its thumb, which drew one white blob.
          width: 16, height: 16, radius: 8, background: checked && !disabled ? c.primaryForeground : c.sliderThumb } }) }),
      jsx(Text, { color: disabled ? c.disabledForeground : typeof style?.foreground === "string" ? style.foreground : c.foreground, children: label }),
    ],
  });
}

/** A radio of a `RadioGroup`; its `role` and ARIA attributes are the radio's. */
export interface RadioOption extends AriaAttributes, Pick<BaseProps, "role" | "aria"> {
  value: string; label: string; disabled?: boolean; /** The radio's node id. */ id?: string;
}
export interface RadioGroupProps extends BaseProps {
  value: string;
  options: RadioOption[];
  orientation?: "horizontal" | "vertical";
  disabled?: boolean;
  onValueChange?: (value: string) => void;
}
export function RadioGroup({ value, options, orientation = "vertical", disabled, onValueChange, style, ...props }: RadioGroupProps): VNode {
  return jsx(orientation === "horizontal" ? Row : Column, {
    ...props, control: { role: "radiogroup", orientation }, gap: 8, style,
    children: options.map(option => {
      const selected = option.value === value;
      const inactive = disabled || option.disabled;
      return jsx(Pressable, {
        ...accessibleProps(option),
        id: option.id,
        disabled: inactive,
        control: { role: "radio", label: option.label, checked: selected },
        onClick: () => onValueChange?.(option.value),
        style: { direction: "row", align: "center", gap: 9, minHeight: 28 },
        children: [
          jsx(View, { style: { width: 18, height: 18, shrink: 0, radius: 9, borderWidth: selected ? 5 : 1,
            borderColor: selected ? c.primary : c.border, background: c.input } }),
          jsx(Text, { color: inactive ? c.disabledForeground : c.foreground, children: option.label }),
        ],
      }, option.value);
    }),
  });
}

export interface SliderProps extends BaseProps {
  /** A signal moves the thumb as it changes, without a render (a seek bar bound to a media `time`). */
  value: Bindable<number>;
  min?: number;
  max?: number;
  step?: number;
  label?: string;
  orientation?: "horizontal" | "vertical";
  disabled?: boolean;
  onValueChange?: (value: number) => void;
}
export function Slider({ value, min = 0, max = 100, step = 1, label, orientation = "horizontal", disabled, onValueChange, style, ...props }: SliderProps): VNode {
  const bound = isSignal(value);
  const now = bound ? value.value : value;
  if (![now, min, max, step].every(Number.isFinite) || max <= min || step <= 0) {
    throw new RangeError("Slider requires finite values, max > min and step > 0");
  }
  return jsx("slider", { ...props, disabled, onValueChange,
    control: { role: "slider", label, orientation, value: bound ? value : Math.max(min, Math.min(now, max)), min, max, step } as never,
    style: { width: orientation === "horizontal" ? 160 : 24, height: orientation === "horizontal" ? 24 : 160,
      shrink: 0, foreground: disabled ? c.disabledForeground : c.primary,
      borderColor: c.border, thumbColor: c.sliderThumb,
      ...style },
  });
}

export interface CardProps extends ViewProps {
  title?: string;
  description?: string;
  footer?: Child;
}
export function Card({ title, description, footer, children, style, ...props }: CardProps): VNode {
  return jsx(Column, { ...props, gap: 18,
    style: { background: c.card, borderWidth: 1, borderColor: c.border, radius: theme.radius.lg,
      padding: 22, ...style },
    children: [title || description ? jsx(Column, { gap: 4, children: [
      title ? jsx(Text, { size: 17, weight: 600, children: title }) : null,
      description ? jsx(Text, { size: 13, color: c.mutedForeground, children: description }) : null,
    ] }) : null, children, footer ? jsx(Row, { gap: 8, justify: "end", children: footer }) : null],
  });
}

export interface BadgeProps extends BaseProps { variant?: "default" | "secondary" | "outline" | "destructive" }
export function Badge({ variant = "default", style, ...props }: BadgeProps): VNode {
  const variants: Record<NonNullable<BadgeProps["variant"]>, Style> = {
    default: { background: c.primary, foreground: c.primaryForeground },
    secondary: { background: c.secondary, foreground: c.secondaryForeground },
    outline: { background: c.card, foreground: c.foreground, borderWidth: 1, borderColor: c.border },
    destructive: { background: c.destructive, foreground: c.destructiveForeground },
  };
  return jsx(View, { ...props, style: { padding: { left: 8, right: 8, top: 3, bottom: 3 },
    radius: theme.radius.sm, shrink: 0, ...variants[variant], ...style },
    children: jsx(Text, { size: 12, weight: 500, color: style?.foreground ?? variants[variant].foreground,
      children: props.children }),
  });
}

export interface SeparatorProps extends BaseProps { orientation?: "horizontal" | "vertical" }
export function Separator({ orientation = "horizontal", style, ...props }: SeparatorProps): VNode {
  return jsx(View, { ...props, style: { width: orientation === "horizontal" ? "100%" : 1,
    height: orientation === "horizontal" ? 1 : "100%", shrink: 0, background: c.border, ...style } });
}

export interface ProgressProps extends BaseProps { value: number; max?: number; label?: string }
export function Progress({ value, max = 100, label, style, ...props }: ProgressProps): VNode {
  const ratio = Number.isFinite(value) && Number.isFinite(max) && max > 0 ? Math.max(0, Math.min(value / max, 1)) : 0;
  // `foreground` colours the filled part (the theme's primary colour by default).
  const { foreground, ...track } = (style ?? {}) as Record<string, unknown>;
  return jsx(View, { ...props, control: { role: "progress", label, value: ratio * max, min: 0, max },
    style: { width: "100%", height: 8, radius: 4, background: c.secondary, ...track },
    children: jsx(View, { style: { width: `${ratio * 100}%`, height: "100%", radius: track.radius ?? 4, background: foreground ?? c.primary } }),
  });
}
// Their output is their props and theme tokens (see markPure).
markPure(Badge);
markPure(Separator);
markPure(Progress);

export interface TabItem { value: string; label: string; content: Child; disabled?: boolean }
export interface TabsProps extends BaseProps {
  value: string;
  items: TabItem[];
  onValueChange?: (value: string) => void;
}
export function Tabs({ value, items, onValueChange, style, ...props }: TabsProps): VNode {
  const selected = items.find(item => item.value === value);
  return jsx(Column, { ...props, gap: 14, style,
    children: [jsx(Row, { gap: 4, control: { role: "tablist" },
      style: { padding: 4, background: c.muted, radius: theme.radius.md },
      children: items.map(item => jsx(Pressable, { disabled: item.disabled,
        control: { role: "tab", label: item.label, selected: value === item.value },
        onClick: () => onValueChange?.(item.value),
        style: { height: 32, padding: { left: 12, right: 12 }, align: "center", justify: "center",
          background: value === item.value ? c.card : "#00000000",
          hover: { background: value === item.value ? c.card : c.secondaryHover } },
        children: jsx(Text, { size: 13, weight: 500, color: item.disabled ? c.disabledForeground : c.foreground,
          children: item.label }),
      }, item.value)) }), selected?.content],
  });
}

export interface AccordionItem { value: string; title: string; content: Child; disabled?: boolean }
export interface AccordionProps extends BaseProps {
  value?: string;
  items: AccordionItem[];
  onValueChange?: (value: string | undefined) => void;
}
export function Accordion({ value, items, onValueChange, style, ...props }: AccordionProps): VNode {
  return jsx(Column, { ...props, style, children: items.map(item => {
    const open = value === item.value;
    return jsx(Column, { style: { borderWidth: { bottom: 1 }, borderColor: c.border },
      children: [jsx(Pressable, { disabled: item.disabled,
        control: { role: "button", label: item.title, expanded: open },
        onClick: () => onValueChange?.(open ? undefined : item.value),
        style: { direction: "row", minHeight: 44, align: "center", justify: "between",
          hover: { foreground: c.mutedForeground } },
        children: [jsx(Text, { weight: 500, children: item.title }),
          jsx(Icon, { name: open ? "chevron-up" : "chevron-down", size: 16 })],
      }), open ? jsx(Column, { style: { padding: { bottom: 16 } }, children: item.content }) : null],
    }, item.value);
  }) });
}
