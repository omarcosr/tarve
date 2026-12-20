import { Icon, Pressable, Text, buttonVariants, component, theme, type ElementPointerEvent, type Style, type VNode } from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import { assertMenuValues, commandMenu, menuAnchor, type CommandMenuEntry, type CommandMenuItem, type MenuPlacement } from "./menu";
import { Controllable, Handles, controlHeight, type CommandSize } from "./state";

const c = theme.colors;

export interface SplitButtonProps {
  /** The primary button's id; the menu button is `${id}-menu-button`, the menu `${id}-menu`. */
  id: string;
  /** The primary action's name and text. */
  label: string;
  icon?: Child;
  /** Show `label` next to `icon` (default true; an icon-only button keeps it as its accessible name). */
  showLabel?: boolean;
  /** The primary action: a press, Enter or Space. */
  onClick?: (event: ElementPointerEvent) => void;
  items: readonly CommandMenuItem[];
  /** A menu item was chosen (after its own `onSelect`). */
  onSelect?: (value: string) => void;
  /** The menu button's accessible name. Default `More options for <label>`. */
  menuLabel?: string;
  /** Whether the menu is open: controlled with `onOpenChange`, else kept inside from `defaultOpen`. */
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  variant?: "default" | "secondary" | "outline" | "ghost";
  size?: CommandSize;
  disabled?: boolean;
  style?: Style;
}

/** What draws a split button, standalone or as a toolbar item. */
export interface SplitParts {
  id: string;
  label: string;
  icon?: Child;
  showLabel: boolean;
  disabled?: boolean;
  shortcut?: string;
  onClick?: (event: ElementPointerEvent) => void;
  items: readonly CommandMenuItem[];
  menuLabel: string;
  open: boolean;
  from: "first" | "last";
  /** Opens (from the first or last item) or closes the menu; closing gives the menu button focus back unless `restoreFocus` is false. */
  setOpen(open: boolean, from?: "first" | "last", restoreFocus?: boolean): void;
  onSelect(item: CommandMenuEntry): void;
  handles: Handles;
  /** Its buttons rove with a toolbar's arrows. */
  roving: boolean;
  /** In a vertical toolbar: Up and Down move on instead of opening the menu (`menuButtonProps`). */
  vertical?: boolean;
  look: Style;
  size: CommandSize;
  placement: MenuPlacement;
}

export const triggerKey = (id: string) => `trigger:${id}`;

const chevron = (size: number) => jsx(Icon, { name: "chevron-down", size });

/** The menu button's keys: ArrowDown opens on the first item, ArrowUp on the last (WAI-ARIA menu button). */
export function menuButtonKeys(setOpen: (open: boolean, from?: "first" | "last", restoreFocus?: boolean) => void): (key: string) => void {
  return key => {
    if (key === "ArrowDown") setOpen(true, "first");
    else if (key === "ArrowUp") setOpen(true, "last");
  };
}

/**
 * A menu button's expanded state and keys. In a vertical toolbar Up and Down move between its
 * controls, so the state goes to assistive technology alone (`aria-expanded`): native gives a
 * control's `expanded` button those arrows to open it.
 */
export function menuButtonProps(label: string, open: boolean, setOpen: (open: boolean, from?: "first" | "last", restoreFocus?: boolean) => void, vertical: boolean): Record<string, unknown> {
  return vertical
    ? { control: { role: "button", label }, "aria-expanded": open }
    : { control: { role: "button", label, expanded: open }, onKeyDown: menuButtonKeys(setOpen) };
}

export function splitButtonView(parts: SplitParts, style?: Style): VNode {
  const { id, label, icon, showLabel, disabled, open, size, look } = parts;
  const radius = theme.radius.sm;
  const common: Style = {
    ...controlHeight(size),
    direction: "row",
    align: "center",
    justify: "center",
    gap: 6,
    radius: 0,
    ...look,
  };
  return menuAnchor(open, [
    jsx(Pressable, {
      id,
      disabled,
      ...(parts.roving ? { rovingGroup: true } : {}),
      control: { role: "button", label },
      ...(parts.shortcut ? { "aria-keyshortcuts": parts.shortcut } : {}),
      onClick: parts.onClick,
      style: { ...common, padding: { left: 10, right: 8 }, borderStartStartRadius: radius, borderEndStartRadius: radius },
      children: [icon ?? null, showLabel || !icon ? jsx(Text, { size: 13, children: label }) : null],
    }),
    jsx(Pressable, {
      id: `${id}-menu-button`,
      ref: parts.handles.ref(triggerKey(id)),
      disabled,
      ...(parts.roving ? { rovingGroup: true } : {}),
      ...menuButtonProps(parts.menuLabel, open, parts.setOpen, parts.vertical ?? false),
      "aria-haspopup": "menu",
      "aria-controls": open ? `${id}-menu` : undefined,
      onClick: () => parts.setOpen(!open),
      style: {
        ...common,
        minWidth: 24,
        padding: { left: 6, right: 6 },
        borderStartEndRadius: radius,
        borderEndEndRadius: radius,
        borderInlineStartWidth: 1,
        borderInlineStartColor: "#8080804d",
      },
      children: chevron(14),
    }),
    open && !disabled
      ? commandMenu({
          id: `${id}-menu`,
          label: parts.menuLabel,
          items: parts.items,
          handles: parts.handles,
          from: parts.from,
          placement: parts.placement,
          onSelect: parts.onSelect,
          onDismiss: restore => parts.setOpen(false, "first", restore),
        })
      : null,
  ], { role: "group", "aria-label": label }, { radius, ...style });
}

/** A variant's colours without its border: the group draws one border around both parts. */
function look(variant: NonNullable<SplitButtonProps["variant"]>): Style {
  const { borderWidth: _width, borderColor: _color, ...colors } = buttonVariants[variant];
  return colors;
}

/**
 * A primary action with a menu of related ones (WAI-ARIA button + menu button): the main part
 * runs the action, the arrow opens the menu (a press, Enter, Space, ArrowDown or ArrowUp), and
 * the menu gives focus back to the arrow as it closes.
 */
export const SplitButton = component<SplitButtonProps>(initial => {
  const open = new Controllable(initial.defaultOpen ?? false);
  const handles = new Handles();
  let from: "first" | "last" = "first";
  // The menu's state as last rendered or last asked for: a closing menu's focus leaving it, or a
  // handler of an older render, finds it already asked for.
  let known = false;
  return props => {
    assertMenuValues("SplitButton", props.items);
    const isOpen = open.get(props.open) && !props.disabled;
    known = open.get(props.open);
    const setOpen = (next: boolean, origin: "first" | "last" = "first", restore = true) => {
      if (next === known) return;
      known = next;
      from = origin;
      open.set(props.open, next);
      props.onOpenChange?.(next);
      if (!next && restore) handles.focus(triggerKey(props.id));
    };
    const variant = props.variant ?? "outline";
    return splitButtonView({
      id: props.id,
      label: props.label,
      icon: props.icon,
      showLabel: props.showLabel ?? true,
      disabled: props.disabled,
      onClick: props.onClick,
      items: props.items,
      menuLabel: props.menuLabel ?? `More options for ${props.label}`,
      open: isOpen,
      from,
      setOpen,
      onSelect: item => {
        item.onSelect?.();
        props.onSelect?.(item.value);
        setOpen(false);
      },
      handles,
      roving: false,
      look: look(variant),
      size: props.size ?? "default",
      placement: { side: "bottom", align: "end" },
    }, variant === "outline" ? { borderWidth: 1, borderColor: c.border, ...props.style } : props.style);
  };
});
