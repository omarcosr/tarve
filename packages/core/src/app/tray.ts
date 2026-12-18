import type { NativeCommand, NativeEvent, NativeTrayMenuItem } from "../protocol";
import { iconBytes } from "../app-metadata";
import { NativeBytes } from "../bridge/bytes";
import { isMenuRole, type MenuRoleItem } from "../menu-bar";

/**
 * A tray menu entry: an item (`accelerator` is shown next to its label), a submenu (`items`), a `radio` item
 * (consecutive radio items of one `group` are its choices; the app keeps one `checked`), a separator, or an
 * Edit role (`MenuRoleItem`), run natively on the text field focused last in the app's first window. `&` in a
 * label marks its access key; `&&` is a literal `&`.
 */
export type TrayMenuItem =
  | { type: "separator" }
  | { type?: "item"; id: string; label: string; accelerator?: string; checked?: boolean; disabled?: boolean; onSelect?: () => void; items?: TrayMenuItem[] }
  | { type: "radio"; id: string; label: string; group: string; checked?: boolean; accelerator?: string; disabled?: boolean; onSelect?: () => void; items?: never }
  | MenuRoleItem;

/** Where a press on a tray icon was: the screen point in physical px (as `app.screens()` counts), where the system tells it. */
export interface TrayPointerEvent {
  /** The icon's id. */
  tray: string;
  x?: number;
  y?: number;
}

/** A tray icon's rectangle on the screen in physical px, to anchor a window to (`TrayHandle.rect`). */
export interface TrayIconRect {
  /** False where the system never tells where an icon is (Linux StatusNotifierItem hosts, macOS, Android). */
  supported: boolean;
  /** The rectangle; null with `reason` when it cannot be known now (or at all). */
  rect: { x: number; y: number; width: number; height: number } | null;
  reason?: string;
}

export interface TrayOptions {
  /**
   * Names the icon: icons with different ids show side by side, and `app.tray` with an id already shown replaces
   * that icon. Default `"tray"`.
   */
  id?: string;
  /** PNG/JPEG/WebP/ICO path or data URL (also `import icon from "./tray.png" with { type: "file" }` in compiled apps). Defaults to the app icon (`createApp({ icon })` or package.json `tarve.icon`), then the system application icon. */
  icon?: string;
  tooltip?: string;
  menu?: TrayMenuItem[];
  /** A primary click (Linux: the host's activation). */
  onClick?: () => void;
  /** Windows: a double click; Linux: the host's secondary activation (a middle click). */
  onDoubleClick?: () => void;
  /** `onClick` with the point where the press was; each handler given runs. */
  onClickAt?: (event: TrayPointerEvent) => void;
  /** `onDoubleClick` with the point where the press was; each handler given runs. */
  onDoubleClickAt?: (event: TrayPointerEvent) => void;
  /**
   * A secondary click (or Shift+F10 on the icon); the icon's menu, if it has one, opens with it as it was set.
   * Linux: the host opening the menu, which hosts do on a right click when the icon has a menu; without a menu
   * Linux reports none. Change no menu items here: a Linux host showing the menu has them renumbered under it
   * and can lose the click (labels and `checked` may change).
   */
  onRightClick?: (event: TrayPointerEvent) => void;
  /** Called with the selected item id, after the item's own onSelect. */
  onMenu?: (id: string) => void;
  /**
   * Called when the system answers whether the icon can be seen (shortly after `app.tray()`)
   * and on every change: a Linux tray host starting or stopping, Explorer restarting.
   */
  onAvailability?: (availability: TrayAvailability) => void;
}

/**
 * Whether the tray icon can be seen, the same shape on every OS and runtime. Like the device
 * APIs, `supported: false` where the platform has no system tray (macOS, Android). `supported`
 * with `available: false` means no tray host is running now: a Linux desktop without a
 * StatusNotifierItem host (GNOME without the AppIndicator extension, WSLg) or Windows before
 * Explorer started. The icon stays registered and shows (`available: true`) once a host starts.
 */
export interface TrayAvailability {
  supported: boolean;
  available: boolean;
  /** Why the icon cannot be seen, when `available` is false. */
  reason?: string;
}

export interface TrayHandle {
  /** The icon's id (`TrayOptions.id`). */
  readonly id: string;
  /** Merges and re-applies options; the shell icon is modified in place, not recreated. */
  update(options: Partial<Omit<TrayOptions, "id">>): void;
  remove(): void;
  /** The system's last answer (see `onAvailability`); undefined until it answered. */
  availability(): TrayAvailability | undefined;
  /**
   * Where the icon is on the screen (physical px), to anchor a panel window to it: Windows asks the shell.
   * `supported: false` on Linux, whose tray hosts never tell (anchor to `onClickAt`'s `x`, `y` there), and where
   * there is no tray.
   */
  rect(): Promise<TrayIconRect>;
}

export interface TrayController {
  /**
   * Shows a system tray icon (Windows, Linux): another icon for a new `id`, a replacement of the icon with that id
   * (default `"tray"`) otherwise.
   */
  tray(initial: TrayOptions): TrayHandle;
  /** Options of tray icon `id` (default `"tray"`). */
  options(id?: string): TrayOptions | undefined;
  /** `onSelect` of the menu item `itemId` of tray icon `id` (default `"tray"`). */
  menuHandler(itemId: string, id?: string): (() => void) | undefined;
  /** Runs the handlers a tray event asks for through `run`; true when one ran. */
  dispatch(event: Extract<NativeEvent, { type: "tray" | "trayMenu" | "trayAvailability" }>, run: (name: string, handler: (() => void) | undefined) => boolean): boolean;
}

type TrayCommand = Extract<NativeCommand, { type: "tray" }>;
type TrayRectRequest = Extract<NativeCommand, { type: "trayRect" }>;

const DEFAULT_ID = "tray";

/** One icon's state; the native icon outlives a replaced TrayHandle (it is updated in place), so this does too. */
interface Icon {
  owner: object;
  options: TrayOptions;
  iconPath?: string;
  iconData?: NativeBytes;
  iconSent: boolean;
  availability?: TrayAvailability;
  handlers: Map<string, () => void>;
}

export function createTrayController(
  appIcon: () => string | undefined,
  send: (command: TrayCommand) => void,
  request: (command: TrayRectRequest) => Promise<NativeEvent> = () => Promise.reject(new Error("tray rect requests need a native bridge")),
): TrayController {
  const icons = new Map<string, Icon>();

  function convert(items: readonly TrayMenuItem[], handlers: Map<string, () => void>, seen: Set<string>): NativeTrayMenuItem[] {
    return items.map((item): NativeTrayMenuItem => {
      if (item.type === "separator") return { separator: true };
      if ("role" in item) {
        if (!isMenuRole(item.role)) throw new TypeError(`unknown tray menu item role "${String(item.role)}"`);
        return {
          role: item.role, ...(item.label ? { label: item.label } : {}),
          ...(item.accelerator ? { accelerator: item.accelerator } : {}), ...(item.disabled ? { disabled: true } : {}),
        };
      }
      if (!item.id) throw new TypeError("tray menu items need an id");
      if (item.type !== "radio" && item.items?.length) return { label: item.label, ...(item.disabled ? { disabled: true } : {}), items: convert(item.items, handlers, seen) };
      if (item.type === "radio" && (typeof item.group !== "string" || !item.group)) throw new TypeError(`radio tray menu item "${item.id}" needs a group`);
      if (seen.has(item.id)) throw new TypeError(`duplicate tray menu id "${item.id}"`);
      seen.add(item.id);
      if (item.onSelect) handlers.set(item.id, item.onSelect);
      return {
        id: item.id, label: item.label,
        ...(item.type === "radio" ? { radio: item.group } : {}),
        ...(item.accelerator ? { accelerator: item.accelerator } : {}),
        ...(item.checked !== undefined ? { checked: item.checked } : {}),
        ...(item.disabled ? { disabled: true } : {}),
      };
    });
  }

  function apply(id: string, icon: Icon): void {
    const handlers = new Map<string, () => void>();
    const menu = convert(icon.options.menu ?? [], handlers, new Set());
    icon.handlers = handlers;
    // Read here, not natively: `$bunfs` paths of compiled executables and imported
    // assets (`import icon from "./tray.png" with { type: "file" }`) only exist in JS.
    const path = icon.options.icon ?? appIcon();
    if (path !== icon.iconPath) {
      const bytes = path ? iconBytes(path) : undefined;
      icon.iconData = bytes?.byteLength ? new NativeBytes(bytes, undefined, true) : undefined;
      icon.iconPath = path;
      icon.iconSent = false;
    }
    const data = icon.iconSent ? undefined : icon.iconData;
    icon.iconSent = true;
    const options = icon.options;
    send({ type: "tray", ...(id === DEFAULT_ID ? {} : { id }), tray: { ...(data ? { iconData: data } : {}), ...(options.tooltip ? { tooltip: options.tooltip } : {}), menu } });
  }

  const point = (event: Extract<NativeEvent, { type: "tray" }>): TrayPointerEvent => ({
    tray: event.tray ?? DEFAULT_ID,
    ...(event.x !== undefined ? { x: event.x } : {}),
    ...(event.y !== undefined ? { y: event.y } : {}),
  });

  return {
    tray(initial) {
      // An empty id is the default one, as in Go, whose empty string is the unset value.
      const id = initial.id || DEFAULT_ID;
      if (typeof id !== "string") throw new TypeError("a tray id is a string");
      const token = {};
      const previous = icons.get(id);
      // The native icon is updated in place: it keeps the icon sent and the system's answer.
      const icon: Icon = previous
        ? { owner: token, options: { ...initial }, handlers: new Map(), iconPath: previous.iconPath, iconData: previous.iconData, iconSent: previous.iconSent, availability: previous.availability }
        : { owner: token, options: { ...initial }, iconSent: false, handlers: new Map() };
      // A menu it refuses throws before anything is sent: the shown icon stays.
      apply(id, icon);
      icons.set(id, icon);
      // A replacing tray has no new answer coming: tell it the current one.
      const known = icon.availability, onAvailability = initial.onAvailability;
      if (known && onAvailability) queueMicrotask(() => { if (icons.get(id)?.owner === token) onAvailability(known); });
      const mine = () => { const current = icons.get(id); return current?.owner === token ? current : undefined; };
      return {
        id,
        update(next) {
          const current = mine();
          if (!current) return;
          current.options = { ...current.options, ...next, id };
          apply(id, current);
        },
        remove() {
          if (!mine()) return;
          icons.delete(id);
          send({ type: "tray", ...(id === DEFAULT_ID ? {} : { id }), tray: null });
        },
        availability: () => mine()?.availability,
        async rect() {
          const event = await request({ type: "trayRect", requestId: crypto.randomUUID(), ...(id === DEFAULT_ID ? {} : { id }) });
          if (event.type !== "trayRect") throw new Error("Unexpected native tray rect response");
          if (event.error !== undefined || event.x === undefined || event.y === undefined || event.width === undefined || event.height === undefined) {
            return { supported: event.supported, rect: null, reason: event.error ?? "the system gave no rectangle" };
          }
          return { supported: true, rect: { x: event.x, y: event.y, width: event.width, height: event.height } };
        },
      };
    },
    options: (id = DEFAULT_ID) => icons.get(id)?.options,
    menuHandler: (itemId, id = DEFAULT_ID) => icons.get(id)?.handlers.get(itemId),
    dispatch(event, run) {
      const icon = icons.get(event.tray ?? DEFAULT_ID);
      if (!icon) return false;
      const options = icon.options;
      if (event.type === "tray") {
        const click = event.action === "click", double = event.action === "doubleClick";
        const name = click ? "trayClick" : double ? "trayDoubleClick" : "trayRightClick";
        const located = click ? options.onClickAt : double ? options.onDoubleClickAt : options.onRightClick;
        const at = point(event);
        const ran = run(name, click ? options.onClick : double ? options.onDoubleClick : undefined);
        return (located ? run(name, () => located(at)) : false) || ran;
      }
      if (event.type === "trayAvailability") {
        const next: TrayAvailability = { supported: event.supported, available: event.available, ...(event.reason ? { reason: event.reason } : {}) };
        if (icon.availability && JSON.stringify(icon.availability) === JSON.stringify(next)) return false;
        icon.availability = next;
        const onAvailability = options.onAvailability;
        return run("trayAvailability", onAvailability && (() => onAvailability(next)));
      }
      const onMenu = options.onMenu;
      const ran = run("trayMenu", icon.handlers.get(event.id));
      return (onMenu ? run("trayMenu", () => onMenu(event.id)) : false) || ran;
    },
  };
}
