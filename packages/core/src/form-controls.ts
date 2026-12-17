import type { Style } from "./protocol";
import { jsx, type BaseProps, type BindableChild, type Child, type ElementPointerEvent, type VNode } from "./jsx-runtime";
import { Column, Pressable, Row, Text, TextArea, Input, View, type ButtonProps } from "./components";
import { Checkbox, RadioGroup, Slider, Switch } from "./controls";
import { Select, type SelectOption } from "./select";
import { scopedState } from "./render-scope";
import { labelText, textOf } from "./html-elements";
import { glassControl, glassInk, glassLens, hoverLens, over, resolveGlass, type GlassProp, type ResolvedGlass } from "./components/glass";
import { theme } from "./theme";

const c = theme.colors;
const transparent = "#00000000";

export type AlertVariant = "default" | "destructive" | "success";
export interface AlertProps extends BaseProps {
  title?: string;
  description?: string;
  variant?: AlertVariant;
  icon?: Child;
}
/** Gives an icon without an explicit colour the colour of the text beside it. */
function tintIcon(icon: Child, color: string): Child {
  if (!icon || typeof icon !== "object" || Array.isArray(icon) || icon.props.color !== undefined) return icon;
  return { ...icon, props: { ...icon.props, color } };
}

export function Alert({ title, description, variant = "default", icon, children, style, ...props }: AlertProps): VNode {
  const palette: Record<AlertVariant, { border: string; background: string; foreground: string }> = {
    default: { border: c.border, background: c.card, foreground: c.foreground },
    destructive: { border: c.destructive, background: c.card, foreground: c.destructiveText },
    success: { border: c.success, background: c.successMuted, foreground: c.success },
  };
  const selected = palette[variant];
  return jsx(Row, {
    ...props,
    control: { role: variant === "destructive" ? "alert" : "status", label: title ?? description },
    gap: 10,
    align: "start",
    style: { width: "100%", padding: 14, radius: theme.radius.md, borderWidth: 1, borderColor: selected.border,
      background: selected.background, ...style },
    children: [
      tintIcon(icon, selected.foreground),
      jsx(Column, { gap: 3, flex: 1, children: [
        title ? jsx(Text, { weight: 600, color: selected.foreground, children: title }) : null,
        description ? jsx(Text, { size: 13, color: variant === "default" ? c.mutedForeground : selected.foreground, children: description }) : null,
        children,
      ] }),
    ],
  });
}

export interface AspectRatioProps extends BaseProps {
  ratio: number;
  width?: Style["width"];
}
export function AspectRatio({ ratio, width = 320, style, children, ...props }: AspectRatioProps): VNode {
  if (!Number.isFinite(ratio) || ratio <= 0) throw new RangeError("AspectRatio ratio must be greater than zero");
  if (typeof width === "number" && (!Number.isFinite(width) || width <= 0)) throw new RangeError("AspectRatio width must be greater than zero");
  return jsx(View, { ...props, style: { position: "relative", ...style, width, height: undefined, aspectRatio: ratio }, children });
}

export interface ButtonGroupProps extends BaseProps {
  orientation?: "horizontal" | "vertical";
  gap?: number;
}
export function ButtonGroup({ orientation = "horizontal", gap = 0, style, children, ...props }: ButtonGroupProps): VNode {
  const Component = orientation === "horizontal" ? Row : Column;
  return jsx(Component, { ...props, control: { role: "group", orientation }, gap, style, children });
}

export interface EmptyProps extends BaseProps {
  title: string;
  description?: string;
  icon?: Child;
  action?: Child;
}
export function Empty({ title, description, icon, action, children, style, ...props }: EmptyProps): VNode {
  return jsx(Column, {
    ...props,
    gap: 10,
    align: "center",
    style: { width: "100%", minHeight: 180, padding: 24, justify: "center", borderWidth: 1, borderColor: c.border,
      radius: theme.radius.lg, background: c.card, ...style },
    children: [
      icon,
      jsx(Text, { size: 16, weight: 600, style: { textAlign: "center" }, children: title }),
      description ? jsx(Text, { size: 13, color: c.mutedForeground, style: { textAlign: "center" }, children: description }) : null,
      children,
      action,
    ],
  });
}

export interface LabelProps extends Omit<BaseProps, "children"> {
  required?: boolean;
  disabled?: boolean;
  onClick?: (event: ElementPointerEvent) => void;
  /** The label's text; a signal in it (`Name {n}`) is text bound to it, and so is the label's accessible name. */
  children?: BindableChild;
}
export function Label({ required, disabled, onClick, children, style, ...props }: LabelProps): VNode {
  // One list of pieces, the marker beside them: strings and signals stay a text bound to the signals.
  const content = required ? [...(Array.isArray(children) ? children : [children]), " *"] : children;
  const color = disabled ? c.disabledForeground : c.foreground;
  // A control inside the label (`<label><input type="checkbox" /> Agree</label>`) lies in its text's line.
  const label = jsx(Text, { size: 13, weight: 500, color, children: content });
  // Pieces holding signals pass as the label: the reconciler binds them. A control's own text is not the label's.
  const control = { role: "label" as const, label: (textOf(labelText(children)) || undefined) as string | undefined };
  if (!onClick) return jsx(View, { ...props, control, style, children: label });
  return jsx(Pressable, { ...props, disabled, onClick, control,
    style: { background: transparent, ...style }, children: label });
}

export interface FieldProps extends BaseProps {
  label?: string;
  description?: string;
  error?: string;
  required?: boolean;
  disabled?: boolean;
}
function disableFormChild(child: Child, disabled: boolean | undefined): Child {
  if (!disabled) return child;
  if (Array.isArray(child)) return child.map(item => disableFormChild(item, true));
  if (!child || typeof child !== "object") return child;
  const disable = child.type === Input || child.type === TextArea || child.type === Select || child.type === NativeSelect
    || child.type === InputGroup || child.type === InputOTP || child.type === Toggle || child.type === ToggleGroup
    || child.type === Checkbox || child.type === Switch || child.type === RadioGroup || child.type === Slider;
  const nested = child.props.children === undefined ? undefined : disableFormChild(child.props.children, true);
  return { ...child, props: { ...child.props, ...(disable ? { disabled: true } : {}),
    ...(child.props.children === undefined ? {} : { children: nested }) } };
}
export function Field({ label, description, error, required, disabled, children, style, id, ...props }: FieldProps): VNode {
  const semanticGroup = label !== undefined || description !== undefined || error !== undefined || required === true;
  return jsx(Column, {
    ...props,
    ...(id ? { id } : {}),
    disabled,
    control: semanticGroup ? {
      role: "field",
      label: label ?? "",
      description: description ?? "",
      required: required === true,
    } : undefined,
    gap: 6,
    style,
    children: [
      label ? jsx(Label, { ...(id ? { id: `${id}-label` } : {}), required, disabled, children: label }) : null,
      disableFormChild(children, disabled),
      description
        ? jsx(Text, { ...(id ? { id: `${id}-description` } : {}), size: 12, color: c.mutedForeground, children: description })
        : null,
      error
        ? jsx(Text, { ...(id ? { id: `${id}-error` } : {}), control: { role: "alert", label: error }, size: 12, color: c.destructiveText, children: error })
        : null,
    ],
  });
}

export interface InputGroupProps extends BaseProps {
  prefix?: Child;
  suffix?: Child;
  disabled?: boolean;
}
/** The group draws the field's border and background; an Input inside it drops its own. */
function groupedInput(child: Child): Child {
  if (Array.isArray(child)) return child.map(groupedInput);
  if (!child || typeof child !== "object" || child.type !== Input) return child;
  return { ...child, props: { ...child.props, style: { borderWidth: 0, background: transparent, padding: { left: 0, right: 0 },
    minWidth: 0, focus: { outlineWidth: 0 }, focusVisible: { outlineWidth: 0 }, ...child.props.style } } };
}

export function InputGroup({ prefix, suffix, disabled, children, style, ...props }: InputGroupProps): VNode {
  return jsx(Row, {
    ...props,
    disabled,
    control: { role: "group" },
    gap: 8,
    style: { width: "100%", minHeight: 38, padding: { left: 10, right: 10 }, borderWidth: 1, borderColor: c.border,
      radius: theme.radius.sm, background: disabled ? c.disabled : c.input,
      // Presses on the prefix, suffix or padding reach the field, and the group shows its focus.
      pointerEvents: "delegate", focus: { borderColor: c.ring },
      focusVisible: { borderColor: c.ring, outlineColor: c.ring, outlineWidth: 2, outlineOffset: 2, outlineStyle: "solid" },
      ...style },
    children: [prefix, jsx(View, { flex: 1, children: disableFormChild(groupedInput(children), disabled) }), suffix],
  });
}

export interface InputOTPProps extends BaseProps {
  value: string;
  length?: number;
  disabled?: boolean;
  mask?: boolean;
  pattern?: RegExp;
  onValueChange?: (value: string) => void;
  slotWidth?: number;
}
function matchesInputPattern(pattern: RegExp, char: string): boolean {
  pattern.lastIndex = 0;
  const matched = pattern.test(char);
  pattern.lastIndex = 0;
  return matched;
}
export function InputOTP({ value, length = 6, disabled, mask = false, pattern = /^[0-9]$/, onValueChange,
  slotWidth = 36, style, id, ...props }: InputOTPProps): VNode {
  if (!Number.isInteger(length) || length < 1 || length > 32) throw new RangeError("InputOTP length must be between 1 and 32");
  if (!(pattern instanceof RegExp)) throw new TypeError("InputOTP pattern must be a RegExp");
  if (!Number.isFinite(slotWidth) || slotWidth <= 0) throw new RangeError("InputOTP slotWidth must be greater than zero");
  const normalized = [...value];
  if (normalized.length > length) throw new RangeError("InputOTP value cannot be longer than length");
  if (normalized.some(char => !matchesInputPattern(pattern, char))) throw new TypeError("InputOTP value must match pattern");
  const slotGap = 8;
  const slotHeight = 42;
  const totalWidth = length * slotWidth + (length - 1) * slotGap;
  const update = (input: string) => {
    const accepted = [...input].filter(char => matchesInputPattern(pattern, char)).slice(0, length).join("");
    onValueChange?.(accepted);
  };
  return jsx(View, {
    ...props,
    ...(id ? { id } : {}),
    disabled,
    style: { position: "relative", width: totalWidth, height: slotHeight, ...style },
    children: [
      jsx(Input, {
        ...(id ? { id: `${id}-input` } : {}),
        disabled,
        value,
        onChange: update,
        style: { position: "absolute", top: 0, left: 0, width: totalWidth, minWidth: totalWidth, height: slotHeight,
          padding: 0, borderWidth: 0, background: transparent, foreground: transparent,
          caretColor: transparent, selectionColor: transparent,
          focus: { outlineWidth: 0, outlineOffset: 0 } },
      }),
      jsx(Row, { gap: slotGap, style: { width: totalWidth, height: slotHeight },
       children: Array.from({ length }, (_, index) => jsx(View, {
         ...(id ? { id: `${id}-slot-${index}` } : {}),
          ...(id ? { control: { role: "otpSlot", group: `${id}-input`, value: index, max: length - 1 } } : {}),
         style: { width: slotWidth, minWidth: slotWidth, height: slotHeight, align: "center", justify: "center",
            borderWidth: 1, borderColor: normalized[index] ? c.ringSoft : c.border, radius: theme.radius.sm,
           background: disabled ? c.disabled : c.input },
          children: jsx(Text, { size: 16, weight: 500, color: disabled ? c.disabledForeground : c.foreground,
            children: normalized[index] ? (mask ? "•" : normalized[index]) : "" }),
        }, index)),
      }),
    ],
  });
}

export interface ItemProps extends BaseProps {
  title: string;
  description?: string;
  leading?: Child;
  trailing?: Child;
  disabled?: boolean;
  selected?: boolean;
  onClick?: () => void;
}
export function Item({ title, description, leading, trailing, disabled, selected, onClick, style, ...props }: ItemProps): VNode {
  const body = jsx(Row, {
    gap: 10,
    style: { width: "100%" },
    children: [
      leading,
      jsx(Column, { gap: 2, flex: 1, children: [
        jsx(Text, { weight: 500, color: disabled ? c.disabledForeground : c.foreground, children: title }),
        description ? jsx(Text, { size: 12, color: c.mutedForeground, children: description }) : null,
      ] }),
      trailing,
    ],
  });
  const itemStyle: Style = { width: "100%", minHeight: 44, padding: { left: 10, right: 10, top: 8, bottom: 8 },
    background: selected ? c.muted : transparent, ...style };
  if (!onClick) return jsx(View, { ...props, style: itemStyle, children: body });
  return jsx(Pressable, { ...props, disabled, onClick,
    control: selected === undefined ? { role: "button", label: title } : { role: "option", label: title, selected },
    style: { ...itemStyle, hover: { background: c.muted } }, children: body });
}

export interface KbdProps extends BaseProps {}
export function Kbd({ children, style, ...props }: KbdProps): VNode {
  return jsx(View, { ...props, style: { minHeight: 22, padding: { left: 6, right: 6, top: 2, bottom: 2 },
    borderWidth: 1, borderColor: c.border, radius: 4, background: c.muted, shrink: 0, ...style },
    children: jsx(Text, { size: 11, weight: 600, children }) });
}

export interface NativeSelectProps extends Omit<BaseProps, "children"> {
  id: string;
  value?: string;
  options: readonly SelectOption[];
  placeholder?: string;
  disabled?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  onValueChange?: (value: string) => void;
}
export function NativeSelect(props: NativeSelectProps): VNode {
  return jsx(Select, props);
}

export interface ToggleProps extends BaseProps {
  pressed: boolean;
  label?: string;
  disabled?: boolean;
  variant?: "default" | "outline";
  size?: ButtonProps["size"];
  onPressedChange?: (pressed: boolean) => void;
  /** Liquid Glass capsule; pressed, it fills with the tint (default: the theme's primary). */
  glass?: GlassProp;
}

/** The pressed fill of glass toggles: the glass's tint, or the theme's primary. */
function pressedGlass(glass: ResolvedGlass): { background: string; foreground: string } {
  return glass.tint
    ? { background: glass.tint, foreground: "#ffffff" }
    : { background: `${c.primary}/88`, foreground: c.primaryForeground };
}

/** A glass toggle or toggle group item's label in the glass's ink. */
function glassLabel(content: Child, ink: string): Child {
  return typeof content === "string" || typeof content === "number"
    ? jsx(Text, { weight: 600, color: ink, style: { transition: { foreground: { duration: 260, easing: "easeOut" } } }, children: content })
    : content;
}

const LENS_POSITIONS = Symbol("tarve.glassLensPositions");
export function Toggle({ pressed, label, disabled, variant = "default", size = "default", onPressedChange, glass,
  children, style, ...props }: ToggleProps): VNode {
  const height = { sm: 32, default: 36, lg: 40 }[size ?? "default"];
  const resolved = resolveGlass(glass);
  if (resolved) {
    const fill = pressed ? pressedGlass(resolved) : undefined;
    return jsx(Pressable, {
      ...props,
      disabled,
      control: { role: "toggle", label, checked: pressed },
      onClick: () => onPressedChange?.(!pressed),
      // Off, plain glass: the tint is what pressing fills it with.
      style: { ...glassControl({ ...resolved, tint: undefined }, height / 2), height, minWidth: height, padding: { left: 12, right: 12 },
        direction: "row", gap: 6, align: "center", justify: "center", disabled: { opacity: 0.45 },
        ...(fill ? { background: fill.background, foreground: fill.foreground, hover: { transform: "scale(1.02)" } } : {}), ...style },
      children: glassLabel(children, fill?.foreground ?? glassInk(resolved)),
    });
  }
  return jsx(Pressable, {
    ...props,
    disabled,
    control: { role: "toggle", label, checked: pressed },
    onClick: () => onPressedChange?.(!pressed),
    style: { height, minWidth: height, padding: { left: 10, right: 10 }, align: "center", justify: "center",
      background: pressed ? c.secondary : transparent, borderWidth: variant === "outline" ? 1 : 0,
      borderColor: c.border, hover: { background: c.muted }, disabled: { background: c.disabled, foreground: c.disabledForeground }, ...style },
    children: typeof children === "string" || typeof children === "number"
      ? jsx(Text, { weight: 500, color: disabled ? c.disabledForeground : c.foreground, children })
      : children,
  });
}

export interface ToggleGroupItem {
  value: string;
  label: string;
  content?: Child;
  disabled?: boolean;
}
export interface ToggleGroupProps extends BaseProps {
  type?: "single" | "multiple";
  value: string | string[];
  items: readonly ToggleGroupItem[];
  disabled?: boolean;
  onValueChange?: (value: string | string[]) => void;
  /** One Liquid Glass capsule holding the items; the chosen ones get a bright pill. */
  glass?: GlassProp;
}
export function ToggleGroup({ type = "single", value, items, disabled, onValueChange, style, id, glass, ...props }: ToggleGroupProps): VNode {
  if (new Set(items.map(item => item.value)).size !== items.length) throw new TypeError("ToggleGroup item values must be unique");
  if (type === "single" && Array.isArray(value)) throw new TypeError("ToggleGroup single value must be a string");
  if (type === "multiple" && !Array.isArray(value)) throw new TypeError("ToggleGroup multiple value must be an array");
  const selected = Array.isArray(value) ? value : value ? [value] : [];
  const allowed = new Set(items.map(item => item.value));
  if (selected.some(entry => !allowed.has(entry))) throw new RangeError("ToggleGroup value must reference an existing item");
  if (new Set(selected).size !== selected.length) throw new TypeError("ToggleGroup selected values must be unique");
  const choose = (item: ToggleGroupItem) => {
    if (type === "single") onValueChange?.(selected.includes(item.value) ? "" : item.value);
    else onValueChange?.(selected.includes(item.value) ? selected.filter(entry => entry !== item.value) : [...selected, item.value]);
  };
  const resolved = resolveGlass(glass);
  if (resolved) {
    const ink = glassInk({ ...resolved, tint: undefined });
    // As the iOS 26 tab bar: the chosen item is lifted into a drop of glass and takes the accent;
    // the pointer raises a fainter drop over the others.
    const accent = resolved.tint ?? (resolved.appearance === "dark" ? "#0a84ff" : "#007aff");
    // Every segment gets the same width, that of the widest label as laid out natively (a grid of
    // equal `1fr` columns), so the system text size and real glyph widths decide it, never a guess.
    // Every item is placed in its own column and the lens in the chosen one (explicit placements
    // may share a cell): it stretches over its item, so it always lines up with it.
    const at = items.findIndex(item => selected.includes(item.value));
    const sliding = type === "single";
    const surface = glassControl({ ...resolved, tint: undefined }, 20, { press: false });
    // Drops inside the capsule read the backdrop from under it: they take its frost and veil, lighter.
    const inside = { veil: surface.background as string, blur: (surface.glass as { blur: number }).blur };
    // On a change the lens is laid out in its new cell and starts from where the old one was, one
    // column width per step (`xPercent`, as columns are equal), stretched along the way: it springs
    // over and gathers again on arrival, like a drop of gel.
    const lenses = scopedState(LENS_POSITIONS, () => new Map<string, number>());
    const key = id ?? items.map(item => item.value).join("|");
    const from = lenses.get(key) ?? at;
    if (at >= 0) lenses.set(key, at);
    const step = at >= 0 ? from - at : 0;
    // The capsule's height (40 by default, taller for a tab bar with icon over label) sets the row,
    // and items, lens and hover drops are pills of the row's height, concentric with the capsule.
    const height = typeof style?.height === "number" ? style.height : 40;
    const pill = (height - 8) / 2;
    const lens = sliding && at >= 0 ? jsx(View, {
      ...(id ? { id: `${id}-lens-${at}` } : {}),
      ...(step !== 0 ? { motionFrom: { transform: { xPercent: step * 100, scaleX: 1 + Math.min(0.24, 0.12 * Math.abs(step)), originX: step > 0 ? 1 : 0 } } } : {}),
      // Stretched over its cell (the grid's default alignment), so it covers exactly its item.
      style: { gridColumn: String(at + 1), gridRow: "1", radius: pill,
        ...glassLens(resolved, "selected"), background: over(resolved.appearance === "dark" ? "#ffffff17" : "#ffffff59", inside.veil), pointerEvents: "none",
        transition: { transform: { duration: 620, easing: "spring" } } },
    }, `lens-${at}`) : null;
    return jsx(Row, { ...props, ...(id ? { id } : {}),
      control: type === "single" ? { role: "radiogroup", orientation: "horizontal" } : { role: "togglegroup", orientation: "horizontal" },
      style: { ...surface, position: "relative", display: "grid", columns: `repeat(${items.length}, 1fr)`, rows: `${height - 8}px`, padding: 4, align: "stretch", shrink: 0, ...style, height, radius: height / 2 },
      children: [lens, ...items.map((item, index) => {
        const pressed = selected.includes(item.value);
        const inactive = disabled || item.disabled;
        return jsx(Pressable, {
          ...(id ? { id: `${id}-item-${item.value}` } : {}),
          disabled: inactive,
          control: type === "single" ? { role: "radio", label: item.label, checked: pressed } : { role: "toggle", label: item.label, checked: pressed },
          onClick: () => choose(item),
          style: { position: "relative", gridColumn: String(index + 1), gridRow: "1", padding: { left: 16, right: 16 }, radius: pill, direction: "row", gap: 6, align: "center", justify: "center",
            ...(pressed && !sliding ? glassLens(resolved, "selected") : { background: "#00000000" }),
            group: !pressed && !inactive,
            transition: { background: { duration: 220, easing: "easeOut" }, transform: { duration: 480, easing: "spring" } },
            active: { transform: "scale(0.94)" },
            disabled: { opacity: 0.4 } },
          children: [pressed || inactive ? null : hoverLens(resolved, pill, inside), glassLabel(item.content ?? item.label, pressed ? accent : ink)],
        }, item.value);
      })],
    });
  }
  const children = items.map(item => {
    const pressed = selected.includes(item.value);
    const inactive = disabled || item.disabled;
    if (type === "multiple") return jsx(Toggle, {
      ...(id ? { id: `${id}-item-${item.value}` } : {}), pressed, label: item.label, disabled: inactive,
      onPressedChange: () => choose(item), children: item.content ?? item.label,
    }, item.value);
    return jsx(Pressable, {
      ...(id ? { id: `${id}-item-${item.value}` } : {}),
      disabled: inactive,
      control: { role: "radio", label: item.label, checked: pressed },
      onClick: () => choose(item),
      style: { height: 36, minWidth: 36, padding: { left: 10, right: 10 }, align: "center", justify: "center",
        background: pressed ? c.secondary : transparent, borderWidth: 0, borderColor: c.border,
        hover: { background: c.muted }, disabled: { background: c.disabled, foreground: c.disabledForeground } },
      children: typeof (item.content ?? item.label) === "string" || typeof (item.content ?? item.label) === "number"
        ? jsx(Text, { weight: 500, color: inactive ? c.disabledForeground : c.foreground, children: item.content ?? item.label })
        : item.content,
    }, item.value);
  });
  return jsx(Row, { ...props, ...(id ? { id } : {}),
    control: type === "single"
      ? { role: "radiogroup", orientation: "horizontal" }
      : { role: "togglegroup", orientation: "horizontal" },
    gap: 2, style, children });
}

export type TypographyVariant = "h1" | "h2" | "h3" | "h4" | "p" | "lead" | "large" | "small" | "muted" | "code" | "blockquote";
export interface TypographyProps extends BaseProps {
  variant?: TypographyVariant;
}
export function Typography({ variant = "p", children, style, ...props }: TypographyProps): VNode {
  const variants: Record<TypographyVariant, Style> = {
    h1: { fontSize: 32, fontWeight: 700, lineHeight: 1.15 },
    h2: { fontSize: 26, fontWeight: 650, lineHeight: 1.2 },
    h3: { fontSize: 22, fontWeight: 600, lineHeight: 1.25 },
    h4: { fontSize: 18, fontWeight: 600, lineHeight: 1.3 },
    p: { fontSize: 14, fontWeight: 400, lineHeight: 1.6 },
    lead: { fontSize: 18, fontWeight: 400, foreground: c.mutedForeground },
    large: { fontSize: 16, fontWeight: 600 },
    small: { fontSize: 12, fontWeight: 500 },
    muted: { fontSize: 13, fontWeight: 400, foreground: c.mutedForeground },
    code: { fontSize: 12, fontWeight: 500, fontFamily: "monospace", background: c.muted },
    blockquote: { fontSize: 14, fontWeight: 400, foreground: c.mutedForeground, borderWidth: { left: 3 }, borderColor: c.border,
      padding: { left: 12 } },
  };
  const selected = variants[variant];
  if (variant === "code") return jsx(Text, { ...props, size: selected.fontSize, weight: selected.fontWeight,
    color: selected.foreground, style: { padding: { left: 6, right: 6, top: 3, bottom: 3 }, radius: 4,
      ...selected, ...style }, children });
  return jsx(Text, { ...props, size: selected.fontSize, weight: selected.fontWeight, color: selected.foreground,
    style: { ...selected, ...style }, children });
}

export interface DirectionProps extends BaseProps {
  dir?: "ltr" | "rtl";
  orientation?: "horizontal" | "vertical";
  gap?: number;
}
/**
 * A box with HTML `dir` (`textDirection`): `rtl` mirrors everything inside as a browser does (rows run
 * from the right, text starts at the right, controls mirror) while logical and focus order stay.
 * Without `dir` it keeps the direction it inherits.
 */
export function Direction({ dir, orientation = "horizontal", gap = 0, children, style, ...props }: DirectionProps): VNode {
  const Component = orientation === "horizontal" ? Row : Column;
  return jsx(Component, { ...props, gap, style: dir ? { ...style, textDirection: dir } : style, children });
}
