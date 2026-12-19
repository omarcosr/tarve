import { Icon, Overflow, Pressable, Row, Text, View, component, theme, type Style } from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import { commandMenu, menuAnchor, type CommandMenuEntry, type CommandMenuItem, type MenuPlacement } from "./menu";
import { menuButtonProps, splitButtonView, triggerKey } from "./split-button";
import { Controllable, Handles, controlHeight, type CommandSize } from "./state";

const c = theme.colors;

interface ToolbarCommand {
  /** Unique in the toolbar; the item's node id is `${toolbarId}-${key}`. */
  key: string;
  /** Its accessible name, and its text when `showLabel` (or when it has no `icon`). */
  label: string;
  icon?: Child;
  showLabel?: boolean;
  disabled?: boolean;
  /** Its keyboard shortcut, for screen readers (`aria-keyshortcuts`) and the overflow menu. */
  shortcut?: string;
}

export interface ToolbarButtonItem extends ToolbarCommand {
  type: "button";
  onClick?: () => void;
}

/** A toggle button (`aria-pressed`): controlled with `pressed`, else kept inside from `defaultPressed`. */
export interface ToolbarToggleItem extends ToolbarCommand {
  type: "toggle";
  pressed?: boolean;
  defaultPressed?: boolean;
  onPressedChange?: (pressed: boolean) => void;
}

/** A menu button: its menu opens on a press, Enter, Space, ArrowDown or ArrowUp (in a vertical toolbar, whose Up and Down move on, a press, Enter or Space). */
export interface ToolbarMenuButtonItem extends ToolbarCommand {
  type: "menu";
  items: readonly CommandMenuItem[];
  onSelect?: (value: string) => void;
}

/** A split button: `onClick` is the primary action, the arrow opens `items`. */
export interface ToolbarSplitItem extends ToolbarCommand {
  type: "split";
  onClick?: () => void;
  items: readonly CommandMenuItem[];
  onSelect?: (value: string) => void;
  menuLabel?: string;
}

export interface ToolbarSeparatorItem {
  type: "separator";
  key: string;
}

/** Items kept together (`role="group"`), overflowing as one. */
export interface ToolbarGroupItem {
  type: "group";
  key: string;
  label: string;
  items: readonly Exclude<ToolbarItem, ToolbarGroupItem>[];
}

export type ToolbarItem = ToolbarButtonItem | ToolbarToggleItem | ToolbarMenuButtonItem | ToolbarSplitItem | ToolbarSeparatorItem | ToolbarGroupItem;

export interface ToolbarProps {
  /** The toolbar's node id, also the key its measured item sizes are kept under. */
  id: string;
  /** Its accessible name (`aria-label`). */
  label: string;
  items: readonly ToolbarItem[];
  orientation?: "horizontal" | "vertical";
  size?: CommandSize;
  /** The accessible name of the button holding the items that do not fit. Default `More`. */
  overflowLabel?: string;
  disabled?: boolean;
  style?: Style;
}

const MORE = "\u0000more";

const ellipsis = jsx(Icon, { iconNode: [["circle", { cx: 5, cy: 12, r: 1 }], ["circle", { cx: 12, cy: 12, r: 1 }], ["circle", { cx: 19, cy: 12, r: 1 }]], size: 16, strokeWidth: 2.5 });

function checkKeys(items: readonly ToolbarItem[], keys = new Set<string>()): Set<string> {
  for (const item of items) {
    if (!item.key) throw new TypeError("Toolbar item keys must not be empty");
    if (item.key === "more") throw new TypeError("Toolbar item key \"more\" is the overflow button's");
    if (keys.has(item.key)) throw new TypeError(`Toolbar item keys must be unique: ${item.key}`);
    keys.add(item.key);
    if (item.type === "group") checkKeys(item.items, keys);
  }
  return keys;
}

/**
 * A WAI-ARIA toolbar: one Tab stop, the arrows (Home/End) rove between its controls and mirror
 * right to left. Items that do not fit move, in order, into a "More" menu at its end, and come
 * back as it grows. Buttons, toggle buttons, menu buttons, split buttons, separators and labelled
 * groups; every one has a touch size on a coarse pointer and the theme's colours.
 */
export const Toolbar = component<ToolbarProps>(() => {
  const handles = new Handles();
  const toggles = new Map<string, Controllable<boolean>>();
  let open: { key: string; from: "first" | "last" } | undefined;
  return props => {
    checkKeys(props.items);
    const { id, label, size = "default" } = props;
    const vertical = props.orientation === "vertical";
    const overflowLabel = props.overflowLabel ?? "More";
    const placement: MenuPlacement = vertical ? { side: "end", align: "start" } : { side: "bottom", align: "start" };
    const nodeId = (key: string) => `${id}-${key}`;
    const toggle = (item: ToolbarToggleItem) => {
      let state = toggles.get(item.key);
      if (!state) toggles.set(item.key, state = new Controllable(item.defaultPressed ?? false));
      return state;
    };
    const pressed = (item: ToolbarToggleItem) => toggle(item).get(item.pressed);
    const flip = (item: ToolbarToggleItem) => {
      const next = !pressed(item);
      toggle(item).set(item.pressed, next);
      item.onPressedChange?.(next);
    };
    const setOpen = (key: string) => (next: boolean, from: "first" | "last" = "first", restore = true) => {
      if (next) open = { key, from };
      else if (open?.key === key) {
        open = undefined;
        if (restore) handles.focus(triggerKey(nodeId(key === MORE ? "more" : key)));
      }
    };
    const isOpen = (key: string) => open?.key === key && !props.disabled;
    const choose = (key: string, then?: (value: string) => void) => (entry: CommandMenuEntry) => {
      entry.onSelect?.();
      then?.(entry.value);
      setOpen(key)(false);
    };
    const buttonStyle = (on: boolean, icon: boolean): Style => ({
      ...controlHeight(size),
      direction: "row",
      align: "center",
      justify: "center",
      gap: 6,
      padding: icon ? { left: 6, right: 6 } : { left: 10, right: 10 },
      radius: theme.radius.sm,
      background: on ? c.muted : "#00000000",
      foreground: c.foreground,
      hover: { background: c.muted },
      active: { background: c.secondaryActive },
      disabled: { foreground: c.disabledForeground },
    });
    const content = (item: ToolbarCommand) => [
      item.icon ?? null,
      item.showLabel || !item.icon ? jsx(Text, { size: 13, children: item.label }) : null,
    ];
    const command = (item: Exclude<ToolbarItem, ToolbarGroupItem>): Child => {
      switch (item.type) {
        case "separator":
          return jsx(View, {
            role: "separator",
            "aria-orientation": vertical ? "horizontal" : "vertical",
            style: vertical ? { height: 1, width: "100%", margin: { top: 4, bottom: 4 }, background: c.border } : { width: 1, height: 20, margin: { left: 4, right: 4 }, background: c.border },
          });
        case "button":
        case "toggle": {
          const on = item.type === "toggle" && pressed(item);
          return jsx(Pressable, {
            id: nodeId(item.key),
            rovingGroup: true,
            disabled: item.disabled,
            control: { role: "button", label: item.label },
            ...(item.type === "toggle" ? { "aria-pressed": on } : {}),
            ...(item.shortcut ? { "aria-keyshortcuts": item.shortcut } : {}),
            onClick: item.type === "toggle" ? () => flip(item) : item.onClick,
            style: buttonStyle(on, item.icon !== undefined && !item.showLabel),
            children: content(item),
          });
        }
        case "menu": {
          const menuOpen = isOpen(item.key);
          const trigger = nodeId(item.key);
          return menuAnchor(menuOpen, [
            jsx(Pressable, {
              id: trigger,
              ref: handles.ref(triggerKey(trigger)),
              rovingGroup: true,
              disabled: item.disabled,
              ...menuButtonProps(item.label, menuOpen, setOpen(item.key), vertical),
              "aria-haspopup": "menu",
              onClick: () => setOpen(item.key)(!menuOpen),
              style: buttonStyle(menuOpen, item.icon !== undefined && !item.showLabel),
              children: [...content(item), jsx(Icon, { name: "chevron-down", size: 12 })],
            }),
            menuOpen ? commandMenu({
              id: `${trigger}-menu`, label: item.label, items: item.items, handles, from: open!.from, placement,
              onSelect: choose(item.key, item.onSelect), onDismiss: restore => setOpen(item.key)(false, "first", restore),
            }) : null,
          ]);
        }
        case "split":
          return splitButtonView({
            id: nodeId(item.key),
            label: item.label,
            icon: item.icon,
            showLabel: item.showLabel ?? false,
            disabled: item.disabled,
            shortcut: item.shortcut,
            onClick: item.onClick,
            items: item.items,
            menuLabel: item.menuLabel ?? `More options for ${item.label}`,
            open: isOpen(item.key),
            from: open?.from ?? "first",
            setOpen: setOpen(item.key),
            onSelect: choose(item.key, item.onSelect),
            handles,
            roving: true,
            vertical,
            look: { background: "#00000000", foreground: c.foreground, hover: { background: c.muted }, active: { background: c.secondaryActive } },
            size,
            placement,
          });
      }
    };
    const top = (item: ToolbarItem): Child => item.type === "group"
      ? jsx(vertical ? View : Row, {
          role: "group",
          "aria-label": item.label,
          gap: 2,
          style: vertical ? { direction: "column" } : undefined,
          children: item.items.map(inner => jsx(View, { style: { shrink: 0 }, children: command(inner) }, inner.key)),
        })
      : command(item);
    // The overflow menu stands for every hidden item: groups and menus flatten between separators.
    const overflowEntries = (items: readonly ToolbarItem[], prefix = ""): CommandMenuItem[] => items.flatMap((item): CommandMenuItem[] => {
      const value = prefix + item.key;
      switch (item.type) {
        case "separator":
          return [{ type: "separator" }];
        case "group":
          return [{ type: "separator" }, ...overflowEntries(item.items, `${value}/`), { type: "separator" }];
        case "button":
          return [{ value, label: item.label, icon: item.icon, shortcut: item.shortcut, disabled: item.disabled, onSelect: item.onClick }];
        case "toggle":
          return [{ value, label: item.label, icon: item.icon, shortcut: item.shortcut, disabled: item.disabled, checked: pressed(item), onSelect: () => flip(item) }];
        case "menu":
        case "split":
          return [
            { type: "separator" },
            ...(item.type === "split" ? [{ value, label: item.label, icon: item.icon, shortcut: item.shortcut, disabled: item.disabled, onSelect: item.onClick }] : []),
            ...item.items.map((entry): CommandMenuItem => entry.type === "separator" ? entry : {
              ...entry,
              value: `${value}/${entry.value}`,
              disabled: item.disabled || entry.disabled,
              onSelect: () => { entry.onSelect?.(); item.onSelect?.(entry.value); },
            }),
            { type: "separator" },
          ];
      }
    });
    const more = (hidden: ToolbarItem[]): Child => {
      const moreOpen = isOpen(MORE);
      const trigger = nodeId("more");
      return menuAnchor(moreOpen, [
        jsx(Pressable, {
          id: trigger,
          ref: handles.ref(triggerKey(trigger)),
          rovingGroup: true,
          ...menuButtonProps(overflowLabel, moreOpen, setOpen(MORE), vertical),
          "aria-haspopup": "menu",
          onClick: () => setOpen(MORE)(!moreOpen),
          style: buttonStyle(moreOpen, true),
          children: ellipsis,
        }),
        moreOpen ? commandMenu({
          id: `${trigger}-menu`, label: overflowLabel, items: overflowEntries(hidden), handles, from: open!.from,
          placement: vertical ? placement : { side: "bottom", align: "end" },
          onSelect: choose(MORE), onDismiss: restore => setOpen(MORE)(false, "first", restore),
        }) : null,
      ]);
    };
    return jsx(Overflow<ToolbarItem>, {
      id,
      items: props.items,
      itemKey: (item: ToolbarItem) => item.key,
      direction: vertical ? "column" : "row",
      gap: 2,
      renderItem: top,
      renderOverflow: more,
      role: "toolbar",
      "aria-label": label,
      "aria-orientation": vertical ? "vertical" : "horizontal",
      control: { role: "navigation", orientation: vertical ? "vertical" : "horizontal" },
      disabled: props.disabled,
      style: {
        padding: 4,
        radius: theme.radius.md,
        background: c.card,
        borderWidth: 1,
        borderColor: c.border,
        ...(vertical ? {} : { minHeight: 0 }),
        ...props.style,
      },
    });
  };
});
