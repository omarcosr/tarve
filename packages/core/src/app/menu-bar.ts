import type { EditMenuAction, NativeCommand, NativeTrayMenuItem } from "../protocol";
import type { HotkeyHandler } from "../hotkeys";
import { accessKey, expandMenuRoles, isMenuRole, type MenuBarItem } from "../menu-bar";
import { TitleBar } from "../components/titlebar";
import { Window } from "../components/window";
import type { Child, VNode } from "../jsx-runtime";

export type { MenuBarItem, MenuRoleItem } from "../menu-bar";

export interface MenuBarOptions {
  /**
   * The system menu bar instead of the one drawn in the theme: a Win32 menu on Windows
   * (a framed window, light only). Other systems report an error for now.
   */
  native?: boolean;
}

/**
 * `items` with their ids filled in (`menu-<n>` from `nextId` for those without), each `onSelect` collected in
 * `handlers` and `each` called with every selectable item; Edit role items stay as they are. Throws on a
 * duplicate id, a radio item without a group or an unknown role.
 */
export function prepareMenu(
  items: readonly MenuBarItem[], handlers: Map<string, () => void>, nextId: () => string,
  each: (item: Exclude<MenuBarItem, { type: "separator" } | { role: unknown }>, id: string) => void = () => {},
  seen = new Set<string>(),
): MenuBarItem[] {
  return items.map(item => {
    if (item.type === "separator") return item;
    if ("role" in item) {
      if (!isMenuRole(item.role)) throw new TypeError(`unknown menu item role "${String(item.role)}"`);
      return item;
    }
    if (item.type !== "radio" && item.items?.length) {
      const { onSelect: _, ...rest } = item;
      return { ...rest, items: prepareMenu(item.items, handlers, nextId, each, seen) };
    }
    if (item.type === "radio" && (typeof item.group !== "string" || !item.group)) throw new TypeError(`radio menu item "${item.label}" needs a group`);
    const id = item.id ?? nextId();
    if (seen.has(id)) throw new TypeError(`duplicate menu id "${id}"`);
    seen.add(id);
    if (item.onSelect) handlers.set(id, item.onSelect);
    each(item, id);
    const { onSelect: _, ...rest } = item;
    return { ...rest, id };
  });
}

/** Prepared menu items (`prepareMenu`) as native menus take them. */
export function toNative(list: readonly MenuBarItem[]): NativeTrayMenuItem[] {
  return list.map((item): NativeTrayMenuItem => {
    if (item.type === "separator") return { separator: true };
    if ("role" in item) {
      return {
        role: item.role, ...(item.label ? { label: item.label } : {}),
        ...(item.accelerator ? { accelerator: item.accelerator } : {}), ...(item.disabled ? { disabled: true } : {}),
      };
    }
    if (item.type !== "radio" && item.items?.length) return { label: item.label, ...(item.disabled ? { disabled: true } : {}), items: toNative(item.items) };
    return {
      id: item.id, label: item.label,
      ...(item.type === "radio" ? { radio: item.group } : {}),
      ...(item.accelerator ? { accelerator: item.accelerator } : {}),
      ...(item.checked !== undefined ? { checked: item.checked } : {}),
      ...(item.disabled ? { disabled: true } : {}),
    };
  });
}

export interface MenuBarController {
  set(items: readonly MenuBarItem[] | null, options?: MenuBarOptions): void;
  /** `onSelect` of the item with this id. */
  handler(id: string): (() => void) | undefined;
  /** The items of the drawn menu bar (ids filled in, handlers kept here), or null. */
  drawn(): readonly MenuBarItem[] | null;
}

type MenuBarCommand = Extract<NativeCommand, { type: "menuBar" }>;

export interface MenuBarHost {
  send(command: MenuBarCommand): void;
  /** `menuKey`: F10 or an Alt access key, which open no menu while a text client takes raw keys. */
  registerHotkey(shortcut: string, handler: HotkeyHandler, menuKey?: boolean): () => void;
  /** Runs an Edit role of the drawn bar on the focused field (`app.editAction`). */
  editAction(action: EditMenuAction): void;
  /** Re-render the window (the drawn bar changed or a menu opened). */
  update(): void;
  /** Open top-level menu `index` of the drawn bar and focus its first item; null focuses the bar. */
  openMenu(index: number | null): void;
}

export function createMenuBarController(host: MenuBarHost): MenuBarController {
  const handlers = new Map<string, () => void>();
  let unregister: Array<() => void> = [];
  let generated = 0;
  let drawn: MenuBarItem[] | null = null;
  let nativeShown = false;
  return {
    set(items, options = {}) {
      for (const dispose of unregister) dispose();
      unregister = [];
      handlers.clear();
      // The drawn bar runs Edit roles here; native menus run them on their own.
      const list = items && !options.native ? expandMenuRoles(items, action => host.editAction(action)) as MenuBarItem[] : items;
      const prepared = list ? prepareMenu(list, handlers, () => `menu-${++generated}`, (item, id) => {
        const handler = handlers.get(id);
        // The field keeps its own shortcuts for an Edit role (`edit`): no hotkey for it.
        if (handler && item.accelerator && !item.disabled && !("edit" in item)) unregister.push(host.registerHotkey(item.accelerator, handler));
      }) : null;
      if (options.native) {
        drawn = null;
        nativeShown = !!prepared;
        host.send({ type: "menuBar", menu: prepared ? toNative(prepared) : null });
      } else {
        if (nativeShown) host.send({ type: "menuBar", menu: null });
        nativeShown = false;
        drawn = prepared;
        if (prepared) {
          // F10 and Alt+<access key> reach the drawn bar, as they reach a system one.
          unregister.push(host.registerHotkey("F10", () => host.openMenu(null), true));
          const used = new Set<string>();
          prepared.forEach((item, index) => {
            if (item.type === "separator" || "role" in item || item.disabled) return;
            const key = accessKey(item.label).key;
            if (!key || used.has(key) || !/^[A-Z0-9]$/.test(key)) return;
            used.add(key);
            unregister.push(host.registerHotkey(`Alt+${key}`, () => host.openMenu(index), true));
          });
        }
      }
      host.update();
    },
    handler: id => handlers.get(id),
    drawn: () => drawn,
  };
}

/** The view with the app's drawn menu bar at the top of its window, after a TitleBar. */
export function withMenuBar(view: VNode, bar: VNode): VNode {
  // The view is often a component that returns the Window (`() => <App />`): expand it.
  for (let depth = 0; typeof view.type === "function" && view.type !== Window && depth < 32; depth++) {
    const expanded = (view.type as (props: Record<string, unknown>) => unknown)(view.props);
    if (!expanded || typeof expanded !== "object" || Array.isArray(expanded)) return view;
    view = expanded as VNode;
  }
  if (view.type !== Window) return view;
  const raw = view.props.children;
  const children: Child[] = Array.isArray(raw) ? [...raw] : raw === undefined ? [] : [raw];
  const titleBar = children.findIndex(child => !!child && typeof child === "object" && !Array.isArray(child) && (child as VNode).type === TitleBar);
  children.splice(titleBar + 1, 0, bar);
  return { ...view, props: { ...view.props, children } };
}
