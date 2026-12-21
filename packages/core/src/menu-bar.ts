import { jsx, type BaseProps, type Child, type TypeAheadEvent, type VNode } from "./jsx-runtime";
import { Column, Icon, Pressable, Row, Text, View } from "./components";
import { theme } from "./theme";
import { currentRenderScope, logicalArrow, renderDirection, requestRender, scopedState } from "./render-scope";
import { typeAheadMatch } from "./typeahead";
import type { EditMenuAction, Style } from "./protocol";

const c = theme.colors;
const POPUP_Z_INDEX = 1000;
const ACTIVE_APP_KEY = Symbol.for("tarve.activeApp");

/**
 * A menu item that runs an edit action on the focused text field as its shortcut does (`app.editAction`), or,
 * with `role: "edit"`, an Edit submenu of them all: Undo, Redo, Cut, Copy, Paste, Delete and Select All with
 * their shortcuts (in the system's language in a native Windows menu). `label` and `accelerator` (unless empty)
 * replace the system's; the field keeps its own shortcuts, so no hotkey is registered for them. The `never`
 * fields keep `item.id`, `item.items`… readable on any item that is not a separator.
 */
export interface MenuRoleItem {
  type?: undefined; role: EditMenuAction | "edit"; label?: string; accelerator?: string; disabled?: boolean;
  id?: never; checked?: never; onSelect?: never; items?: never;
}

/**
 * An item of a menu bar (`<AppMenuBar>` or `app.menuBar`) or popup menu (`app.popupMenu`). Top-level items
 * with `items` are the bar's menus (`&File`; `&` marks the Alt access key, `&&` a literal `&`).
 * `accelerator` (`Ctrl+S`) is shown next to the label; `app.menuBar` also registers it
 * as a hotkey that runs `onSelect`. A `radio` item shows a dot when `checked`: consecutive radio items of
 * one `group` are its choices, and the app keeps one of them checked.
 */
export type MenuBarItem =
  | { type: "separator" }
  | { type?: "item"; id?: string; label: string; accelerator?: string; checked?: boolean; disabled?: boolean; onSelect?: () => void; items?: MenuBarItem[] }
  | { type: "radio"; id?: string; label: string; group: string; checked?: boolean; accelerator?: string; disabled?: boolean; onSelect?: () => void; items?: never }
  | MenuRoleItem;

/** A menu item as the drawn menus show it: Edit roles turned into items that run `edit` (`expandMenuRoles`). */
type DrawnItem =
  | { type: "separator" }
  | { type?: "item" | "radio"; id?: string; label: string; group?: string; accelerator?: string; checked?: boolean; disabled?: boolean; onSelect?: () => void; items?: DrawnItem[]; edit?: EditMenuAction };
type Entry = Exclude<DrawnItem, { type: "separator" }>;

const EDIT_ROLES: readonly (readonly [EditMenuAction, string, string])[] = [
  ["undo", "Undo", "Ctrl+Z"],
  // No `process` in a browser (the WebAssembly playground).
  ["redo", "Redo", (globalThis as { process?: NodeJS.Process }).process?.platform === "win32" ? "Ctrl+Y" : "Ctrl+Shift+Z"],
  ["cut", "Cut", "Ctrl+X"],
  ["copy", "Copy", "Ctrl+C"],
  ["paste", "Paste", "Ctrl+V"],
  ["delete", "Delete", "Del"],
  ["selectAll", "Select All", "Ctrl+A"],
];

/** Whether `role` names an Edit role (`edit` or one of its actions). */
export function isMenuRole(role: unknown): role is MenuRoleItem["role"] {
  return role === "edit" || EDIT_ROLES.some(([action]) => action === role);
}

/** `items` with their Edit roles as plain items (the same ones native menus show) whose `onSelect` calls `run`. */
export function expandMenuRoles(items: readonly MenuBarItem[], run: (action: EditMenuAction) => void): DrawnItem[] {
  return items.map((item): DrawnItem => {
    if (!("role" in item)) {
      if (item.type === "separator" || item.type === "radio") return item;
      const { items: submenu, ...rest } = item;
      return submenu ? { ...rest, items: expandMenuRoles(submenu, run) } : rest;
    }
    if (!isMenuRole(item.role)) throw new TypeError(`unknown menu item role "${String(item.role)}"`);
    const entry = ([action, label, accelerator]: readonly [EditMenuAction, string, string], given?: MenuRoleItem): DrawnItem => ({
      label: given?.label || label, accelerator: given?.accelerator || accelerator, onSelect: () => run(action), edit: action,
      ...(given?.disabled ? { disabled: true } : {}),
    });
    if (item.role !== "edit") return entry(EDIT_ROLES.find(([action]) => action === item.role)!, item);
    const submenu: DrawnItem[] = [];
    for (const role of EDIT_ROLES) {
      if (role[0] === "cut" || role[0] === "selectAll") submenu.push({ type: "separator" });
      submenu.push(entry(role));
    }
    return { label: item.label || "&Edit", ...(item.disabled ? { disabled: true } : {}), items: submenu };
  });
}

/** Runs an Edit role through the app that renders now (`app.editAction`). */
function runEditAction(action: EditMenuAction): void {
  const app = (globalThis as Record<symbol, { editAction?(action: EditMenuAction): void } | undefined>)[ACTIVE_APP_KEY];
  app?.editAction?.(action);
}

export interface AppMenuBarProps extends BaseProps {
  items: readonly MenuBarItem[];
  /** After an item's own `onSelect`, with its id (`menu-<n>` when it has none). */
  onSelect?: (id: string) => void;
}

/** Which menu (and submenu) of a menu bar is open, per render scope. */
interface MenuBarState { open: number | null; sub: number | null }
const STATES = Symbol("tarve.menuBar");

export function menuBarState(id: string, scope: object = currentRenderScope()): MenuBarState {
  const states = scopedState(STATES, () => new Map<string, MenuBarState>(), scope);
  let state = states.get(id);
  if (!state) states.set(id, state = { open: null, sub: null });
  return state;
}

/** The label without its access-key marker, and the access key. */
export function accessKey(label: string): { text: string; key?: string } {
  let key: string | undefined;
  const text = label.replace(/&(&|.)/g, (_, next: string) => {
    if (next === "&") return "&";
    key ??= next.toUpperCase();
    return next;
  });
  return { text, ...(key ? { key } : {}) };
}

function focus(id: string): void {
  const app = (globalThis as Record<symbol, { focus?(id: string): void } | undefined>)[ACTIVE_APP_KEY];
  app?.focus?.(id);
}

function entries(items: readonly DrawnItem[]): Array<{ item: DrawnItem; index: number }> {
  return items.map((item, index) => ({ item, index }));
}

const itemStyle: Style = {
  minHeight: 30, padding: { left: 8, right: 10 }, direction: "row", align: "center", justify: "between", gap: 24,
  radius: theme.radius.sm, background: "#00000000", hover: { background: c.muted }, focus: { background: c.muted },
};

/**
 * A menu bar drawn by the app, in the theme: the same on every system, in a framed or
 * frameless window, or inside a `TitleBar`. Arrow keys move along the bar and through a
 * menu, Enter/Space choose, Escape closes; menus open on click and follow the pointer
 * while one is open, like a system menu bar. `app.menuBar(items)` places one at the top
 * of the window (after a `TitleBar`) and adds Alt access keys, F10 and accelerators.
 */
export function AppMenuBar({ id = "menubar", items: given, onSelect, style, ...props }: AppMenuBarProps): VNode {
  const items = expandMenuRoles(given, runEditAction);
  const scope = currentRenderScope();
  const state = menuBarState(id, scope);
  // Right-to-left, the bar runs from the right, menus hang from their item's right edge,
  // submenus open to the left and Left/Right swap.
  const direction = renderDirection(style?.textDirection);
  const rtl = direction === "rtl";
  const show = (open: number | null, sub: number | null) => {
    if (state.open === open && state.sub === sub) return;
    state.open = open;
    state.sub = sub;
    requestRender(scope);
  };
  const close = () => show(null, null);
  const tops = entries(items).filter(({ item }) => item.type !== "separator") as Array<{ item: Entry; index: number }>;
  const openAt = (position: number, focusFirst: boolean) => {
    const next = tops[(position + tops.length) % tops.length];
    if (!next) return;
    if (!next.item.items?.length) { close(); focus(`${id}-menu-${next.index}`); return; }
    show(next.index, null);
    if (focusFirst) {
      const first = entries(next.item.items).find(({ item }) => item.type !== "separator" && !item.disabled);
      if (first) setTimeout(() => focus(`${id}-item-${next.index}-${first.index}`), 0);
    } else focus(`${id}-menu-${next.index}`);
  };
  const choose = (item: Entry, fallback: string) => {
    close();
    item.onSelect?.();
    onSelect?.(item.id ?? fallback);
  };
  const menuEntries = (list: readonly DrawnItem[], path: string, top: number, nested: boolean): Child[] => entries(list).map(({ item, index }) => {
    if (item.type === "separator") {
      return jsx(View, { style: { height: 1, margin: { top: 4, bottom: 4, left: 6, right: 6 }, background: c.border } }, `sep-${index}`);
    }
    const itemId = `${id}-item-${path}-${index}`;
    const label = accessKey(item.label).text;
    const submenu = !!item.items?.length;
    const subOpen = submenu && !nested && state.sub === index;
    const position = tops.findIndex(entry => entry.index === top);
    return jsx(View, {
      style: { position: "relative" },
      children: [
        jsx(Pressable, {
          id: itemId,
          disabled: item.disabled,
          control: { role: "menuitem", label, ...(item.checked !== undefined ? { checked: item.checked } : {}), ...(submenu ? { expanded: subOpen } : {}) },
          onClick: item.disabled ? undefined : () => {
            if (submenu) { show(state.open, index); return; }
            choose(item, item.id ?? itemId);
          },
          onHover: (entered: boolean) => { if (entered && !nested) show(state.open, submenu ? index : null); },
          onKeyDown: (pressed: string) => {
            const key = logicalArrow(pressed, direction);
            if (key === "ArrowRight" && submenu && !nested) { show(state.open, index); return; }
            if (key === "ArrowLeft" && nested) { show(state.open, null); focus(`${id}-item-${top}-${path.split("-").at(-1)}`); return; }
            if (key === "ArrowRight") openAt(position + 1, true);
            else if (key === "ArrowLeft") openAt(position - 1, true);
          },
          style: { ...itemStyle, disabled: { foreground: c.disabledForeground } },
          children: [
            jsx(Row, {
              gap: 8,
              style: { align: "center" },
              children: [
                item.checked && item.type === "radio"
                  ? jsx(View, { style: { width: 14, height: 14, align: "center", justify: "center" }, children: jsx(View, { style: { width: 6, height: 6, radius: 3, background: c.foreground } }) })
                  : item.checked ? jsx(Icon, { name: "check", size: 14 }) : jsx(View, { style: { width: 14 } }),
                jsx(Text, { size: 13, color: item.disabled ? c.disabledForeground : c.foreground, children: label }),
              ],
            }),
            submenu
              ? jsx(Icon, { name: rtl ? "chevron-left" : "chevron-right", size: 13, color: c.mutedForeground })
              : item.accelerator ? jsx(Text, { size: 12, color: c.mutedForeground, children: item.accelerator }) : null,
          ],
        }),
        subOpen ? popup(`${id}-submenu-${top}-${index}`, { top: -5, ...(rtl ? { right: "100%" } : { left: "100%" }) }, item.items!, `${path}-${index}`, top, true, false) : null,
      ],
    }, `item-${index}`);
  });
  // The menu's surface: a portal over the window (a submenu is drawn inside its menu's).
  const popup = (popupId: string, at: Style, list: readonly DrawnItem[], path: string, top: number, nested: boolean, portal = true) => jsx(Column, {
    id: popupId,
    portal,
    control: { role: "navigation", orientation: "vertical" },
    // Typing moves focus to the next item the text names.
    onTypeAhead: ({ query, target }: TypeAheadEvent) => {
      const shown = entries(list).filter(({ item }) => item.type !== "separator") as Array<{ item: Entry; index: number }>;
      const next = typeAheadMatch(query, shown.length, i => shown[i]!.item.disabled ? undefined : accessKey(shown[i]!.item.label).text,
        shown.findIndex(({ index }) => `${id}-item-${path}-${index}` === target));
      if (next >= 0) focus(`${id}-item-${path}-${shown[next]!.index}`);
    },
    style: {
      position: "absolute", ...at, zIndex: POPUP_Z_INDEX + 1, minWidth: 200, padding: 4, background: c.card,
      borderWidth: 1, borderColor: c.border, radius: theme.radius.md, pointerEvents: "block",
      shadow: { x: 0, y: 6, blur: 18, color: "#0000002e" },
    },
    children: menuEntries(list, path, top, nested),
  });
  return jsx(Row, {
    ...props,
    id,
    control: { role: "navigation", orientation: "horizontal" },
    style: { height: 30, padding: { left: 4, right: 4 }, gap: 1, align: "center", shrink: 0, position: "relative", zIndex: state.open !== null ? POPUP_Z_INDEX : 0, ...style },
    children: tops.map(({ item, index }, position) => {
      const open = state.open === index;
      const label = accessKey(item.label).text;
      const menu = !!item.items?.length;
      return jsx(View, {
        style: { position: "relative" },
        children: [
          jsx(Pressable, {
            id: `${id}-menu-${index}`,
            rovingGroup: true,
            disabled: item.disabled,
            control: { role: menu ? "button" : "menuitem", label, ...(menu ? { expanded: open } : {}) },
            onClick: item.disabled ? undefined : () => {
              if (!menu) { choose(item, item.id ?? `${id}-menu-${index}`); return; }
              if (open) close(); else show(index, null);
            },
            onHover: (entered: boolean) => { if (entered && state.open !== null && state.open !== index && menu) show(index, null); },
            onKeyDown: (pressed: string) => {
              const key = logicalArrow(pressed, direction);
              if (menu && (key === "ArrowDown" || key === "Enter" || key === "Space")) openAt(position, true);
              else if (state.open !== null && (key === "ArrowRight" || key === "ArrowLeft")) openAt(position + (key === "ArrowRight" ? 1 : -1), true);
            },
            style: {
              height: 26, padding: { left: 9, right: 9 }, align: "center", justify: "center", radius: theme.radius.sm,
              background: open ? c.muted : "#00000000", hover: { background: c.muted }, focus: { background: c.muted },
              disabled: { foreground: c.disabledForeground },
            },
            children: jsx(Text, { size: 13, color: item.disabled ? c.disabledForeground : c.foreground, children: label }),
          }),
          open && menu
            ? jsx(View, {
                id: `${id}-content-${index}`,
                portal: true,
                dismissOnOutside: true,
                onOutsideClick: close,
                onEscape: () => { close(); focus(`${id}-menu-${index}`); },
                style: { position: "absolute", top: "100%", ...(rtl ? { right: 0 } : { left: 0 }), zIndex: POPUP_Z_INDEX + 1, positionTryFallbacks: "flip-block, flip-inline, flip-block flip-inline" },
                children: popup(`${id}-popup-${index}`, { top: 2, ...(rtl ? { right: 0 } : { left: 0 }) }, item.items!, String(index), index, false),
              })
            : null,
        ],
      }, `menu-${index}`);
    }),
  });
}
