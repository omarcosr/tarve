import { Column, Pressable, Row, Text, View, renderDirection, theme, typeAheadMatch, type Style, type TypeAheadEvent, type VNode } from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import type { Handles } from "./state";

const c = theme.colors;

/** An entry of a command menu (a toolbar's overflow, a split or menu button's list). */
export type CommandMenuItem =
  | {
      type?: "item";
      value: string;
      label: string;
      /** Drawn before the label: an `<Icon>` or any small node. */
      icon?: Child;
      /** The shortcut shown after the label, as text (`formatShortcut`). */
      shortcut?: string;
      disabled?: boolean;
      /** A checkable item (`menuitemcheckbox`): its state. */
      checked?: boolean;
      onSelect?: () => void;
    }
  | { type: "separator" };

export type CommandMenuEntry = Extract<CommandMenuItem, { value: string }>;

export function isEntry(item: CommandMenuItem): item is CommandMenuEntry {
  return item.type !== "separator";
}

/** Separators where they divide entries: none leading, trailing or doubled. */
export function tidyMenu(items: readonly CommandMenuItem[]): CommandMenuItem[] {
  const out: CommandMenuItem[] = [];
  for (const item of items) {
    if (!isEntry(item) && (out.length === 0 || !isEntry(out[out.length - 1]!))) continue;
    out.push(item);
  }
  while (out.length && !isEntry(out[out.length - 1]!)) out.pop();
  return out;
}

export function assertMenuValues(what: string, items: readonly CommandMenuItem[]): void {
  const values = items.filter(isEntry).map(item => item.value);
  if (new Set(values).size !== values.length) throw new TypeError(`${what} menu values must be unique`);
}

/** Where a menu opens from its trigger: below (`bottom`) or beside (`end`), lined up with its `start` or `end` edge. */
export interface MenuPlacement {
  side: "bottom" | "end";
  align: "start" | "end";
}

export interface CommandMenuOptions {
  /** The menu's node id; its items are `${id}-${value}`. */
  id: string;
  label: string;
  items: readonly CommandMenuItem[];
  handles: Handles;
  /** The item that takes focus as it opens (ArrowUp opens on the last). */
  from: "first" | "last";
  placement: MenuPlacement;
  onSelect(item: CommandMenuEntry): void;
  /** Escape (`restoreFocus`: give the trigger focus back), a press outside it or Tab out of it (focus goes where it went). */
  onDismiss(restoreFocus: boolean): void;
}

/** Item keys in `handles`: the menu's own, apart from its trigger's. */
export const itemKey = (value: string) => `item:${value}`;

function menuPosition(placement: MenuPlacement): Style {
  const rtl = renderDirection() === "rtl";
  const start = rtl ? "right" : "left", end = rtl ? "left" : "right";
  if (placement.side === "end") return { top: 0, [start]: "100%", margin: { [start]: 4 } };
  return { top: "100%", [placement.align === "start" ? start : end]: 0, margin: { top: 4 } };
}

/**
 * A WAI-ARIA menu drawn over the page: its items rove with the arrows (Home/End, wrapping),
 * type-ahead moves to the next item a typed name starts, Enter and Space choose, Escape, a press
 * outside and Tab close it. Rendered inside a `position: relative` box holding its trigger.
 */
export function commandMenu({ id, label, items, handles, from, placement, onSelect, onDismiss }: CommandMenuOptions): VNode {
  const shown = tidyMenu(items);
  const entries = shown.filter(isEntry);
  const enabled = entries.filter(item => !item.disabled);
  const first = from === "last" ? enabled[enabled.length - 1] : enabled[0];
  return jsx(Column, {
    id,
    portal: true,
    dismissOnOutside: true,
    onOutsideClick: () => onDismiss(false),
    onEscape: () => onDismiss(true),
    // Tab moves on from an item and the menu closes behind it (WAI-ARIA menu); a press on a
    // disabled item, a separator or the padding leaves focus in it.
    onFocusLeave: () => onDismiss(false),
    keepFocus: true,
    role: "menu",
    "aria-label": label,
    control: { role: "navigation", orientation: "vertical" },
    onTypeAhead: ({ query, target }: TypeAheadEvent) => {
      const index = typeAheadMatch(query, entries.length, index => entries[index]!.disabled ? undefined : entries[index]!.label,
        entries.findIndex(item => `${id}-${item.value}` === target));
      if (index >= 0) handles.focus(itemKey(entries[index]!.value));
    },
    gap: 2,
    style: {
      position: "absolute",
      zIndex: 1001,
      minWidth: 180,
      padding: 4,
      background: c.card,
      borderWidth: 1,
      borderColor: c.border,
      radius: theme.radius.md,
      boxShadow: { y: 8, blur: 24, color: "#0f172a29" },
      pointerEvents: "block",
      positionTryFallbacks: "flip-block, flip-inline, flip-block flip-inline",
      ...menuPosition(placement),
    },
    children: shown.map((item, index) => isEntry(item)
      ? jsx(Pressable, {
          id: `${id}-${item.value}`,
          ref: handles.ref(itemKey(item.value)),
          rovingGroup: true,
          disabled: item.disabled,
          autoFocus: item === first,
          control: { role: "menuitem", label: item.label, ...(item.checked === undefined ? {} : { checked: item.checked }) },
          ...(item.shortcut ? { "aria-keyshortcuts": item.shortcut } : {}),
          onClick: () => onSelect(item),
          style: {
            minHeight: 32,
            pointerCoarse: { minHeight: 44 },
            padding: { left: 8, right: 8 },
            direction: "row",
            align: "center",
            gap: 8,
            radius: theme.radius.sm,
            background: "#00000000",
            hover: { background: c.muted },
            focus: { background: c.muted },
            disabled: { foreground: c.disabledForeground },
          },
          children: [
            jsx(View, { style: { width: 16, height: 16, align: "center", justify: "center", shrink: 0 },
              children: item.checked ? jsx(Text, { size: 13, children: "✓" }) : item.icon ?? null }),
            jsx(Text, { size: 13, style: { flex: 1 }, children: item.label }),
            item.shortcut ? jsx(Text, { size: 12, color: c.mutedForeground, children: item.shortcut }) : null,
          ],
        }, item.value)
      : jsx(View, { role: "separator", "aria-orientation": "horizontal", style: { height: 1, margin: { top: 3, bottom: 3 }, background: c.border } }, `separator-${index}`)),
  });
}

/** The box a trigger and its open menu share, raised over its siblings while the menu is open. */
export function menuAnchor(open: boolean, children: Child, props: Record<string, unknown> = {}, style?: Style): VNode {
  return jsx(Row, { ...props, style: { position: "relative", align: "stretch", zIndex: open ? 1000 : 0, ...style }, children });
}
