// The app's jump list and the window's thumbnail toolbar (Windows): the commands they send and
// the thumbnail buttons' onClick handlers their `thumbnailButton` clicks run.
import { iconBytes } from "../app-metadata";
import { launchCommand } from "../associations";
import { NativeBytes } from "../bridge/bytes";
import type { NativeCommand, NativeEvent, NativeJumpListItem, NativeThumbnailButton } from "../protocol";
import type { TaskbarResult } from "./types";

/** A jump list link: starts the app again with `args`. */
export interface JumpListTask {
  title: string;
  /** Arguments the app starts with (after its script under a runtime); `process.argv` has them. */
  args?: readonly string[];
  /** The item's tooltip. */
  description?: string;
  /** An icon file (`.ico`, `.exe`, `.dll`) and the index of the icon in it; the app's executable's icon by default. */
  icon?: string;
  iconIndex?: number;
}
export type JumpListItem = JumpListTask | { separator: true };
export interface JumpListCategory { title: string; items: readonly JumpListTask[] }
export interface JumpList {
  /** Under "Tasks"; separators may go between them. */
  tasks?: readonly JumpListItem[];
  /** Custom categories, above the tasks; the user can remove their items. */
  categories?: readonly JumpListCategory[];
  /** The shell's categories of the app's recent and frequent documents. */
  recent?: boolean;
  frequent?: boolean;
}
/**
 * `supported: false` where there is no jump list (Linux, macOS, Android, headless). `removed`: the category
 * items the user removed from the list since the last one, left out of this one; leave them out from now on.
 * `categoriesHidden`: the user turned off "Show recently opened items" in Windows, which hides custom and known
 * categories; they were left out and only the tasks show.
 */
export interface JumpListResult { supported: boolean; removed: JumpListTask[]; categoriesHidden?: true }

export interface ThumbnailButton {
  /** Unique among the buttons; `onThumbnailButton` receives it. */
  id: string;
  tooltip?: string;
  /** PNG/JPEG/WebP/ICO path or data URL, drawn at the small icon size (16 px at 100%). */
  icon?: string;
  disabled?: boolean;
  hidden?: boolean;
  /** The thumbnail closes when the button is clicked. */
  dismissOnClick?: boolean;
  /** The icon without the button's frame. */
  noBackground?: boolean;
  onClick?: () => void;
}

export const MAX_THUMBNAIL_BUTTONS = 7;

/** Where jump lists and the thumbnail toolbar exist: Windows. */
export const thumbnailButtonsSupported = (): boolean => process.platform === "win32";

function task(item: JumpListTask, where: string): NativeJumpListItem {
  const { title, args = [], description, icon, iconIndex } = item;
  if (typeof title !== "string" || !title) throw new TypeError(`${where} needs a title`);
  if (!Array.isArray(args) || args.some(arg => typeof arg !== "string")) throw new TypeError(`${where} args must be strings`);
  if (iconIndex !== undefined && !Number.isInteger(iconIndex)) throw new TypeError(`${where} iconIndex must be a whole number`);
  return {
    title, args: [...args],
    ...description ? { description } : {},
    ...icon ? { icon } : {},
    ...iconIndex !== undefined ? { iconIndex } : {},
  };
}

/** The `jumpList` command for `list` (null removes the list), validated. */
export function jumpListCommand(list: JumpList | null, requestId: string, launch: string[] = launchCommand()): Extract<NativeCommand, { type: "jumpList" }> {
  const { tasks = [], categories = [], recent = false, frequent = false } = list ?? {};
  const known = [...recent ? ["recent" as const] : [], ...frequent ? ["frequent" as const] : []];
  return {
    type: "jumpList", requestId, launch,
    tasks: tasks.map((item, index) => "separator" in item && item.separator ? { separator: true } : task(item as JumpListTask, `jump list task ${index}`)),
    categories: categories.map((category, index) => {
      if (typeof category.title !== "string" || !category.title) throw new TypeError(`jump list category ${index} needs a title`);
      return { title: category.title, items: category.items.map((item, at) => task(item, `jump list category ${index} item ${at}`)) };
    }),
    known,
  };
}

/** The result a `jumpList` answer stands for, with the app's own items for the removed ones. */
export function jumpListResult(list: JumpList | null, event: Extract<NativeEvent, { type: "jumpList" }>): JumpListResult {
  const items = (list?.categories ?? []).flatMap(category => category.items);
  const same = (a: readonly string[] | undefined, b: readonly string[]) => (a ?? []).length === b.length && b.every((arg, index) => a![index] === arg);
  const removed = (event.removed ?? []).map(gone => items.find(item => item.title === gone.title && same(item.args, gone.args)) ?? { title: gone.title, args: gone.args });
  return { supported: event.supported, removed, ...event.categoriesHidden ? { categoriesHidden: true } : {} };
}

export interface ThumbnailButtons {
  /** Sends the buttons (Windows); `supported: false` elsewhere, where nothing is sent. */
  set(buttons: readonly ThumbnailButton[]): TaskbarResult;
  /** `onClick` of the button with this id. */
  handler(id: string): (() => void) | undefined;
  /** Every click, after the button's `onClick`. */
  listen(listener: (id: string) => void): () => void;
  listeners(): ((id: string) => void)[];
}

/** `supported`: whether the app's window has a thumbnail toolbar (a Windows window, not a headless one). */
export function createThumbnailButtons(send: (command: Extract<NativeCommand, { type: "thumbnailButtons" }>) => void, supported = thumbnailButtonsSupported): ThumbnailButtons {
  let handlers = new Map<string, () => void>();
  const listeners = new Set<(id: string) => void>();
  return {
    set(buttons) {
      if (!Array.isArray(buttons) || buttons.length > MAX_THUMBNAIL_BUTTONS) throw new RangeError(`setThumbnailButtons takes at most ${MAX_THUMBNAIL_BUTTONS} buttons`);
      const ids = new Set<string>();
      for (const button of buttons) {
        if (typeof button.id !== "string" || !button.id || ids.has(button.id)) throw new TypeError("thumbnail buttons need unique ids");
        ids.add(button.id);
        if (button.tooltip !== undefined && (typeof button.tooltip !== "string" || button.tooltip.length > 259)) throw new TypeError("a thumbnail button tooltip is a string of at most 259 characters");
      }
      handlers = new Map(buttons.flatMap(button => button.onClick ? [[button.id, button.onClick] as const] : []));
      if (!supported()) return { supported: false };
      const native: NativeThumbnailButton[] = buttons.map(button => {
        const bytes = button.icon ? iconBytes(button.icon) : undefined;
        return {
          id: button.id,
          ...button.tooltip ? { tooltip: button.tooltip } : {},
          ...bytes?.byteLength ? { iconData: new NativeBytes(bytes, undefined, true) } : {},
          ...button.disabled ? { disabled: true } : {},
          ...button.hidden ? { hidden: true } : {},
          ...button.dismissOnClick ? { dismissOnClick: true } : {},
          ...button.noBackground ? { noBackground: true } : {},
        };
      });
      send({ type: "thumbnailButtons", buttons: native });
      return { supported: true };
    },
    handler: id => handlers.get(id),
    listen(listener) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    listeners: () => [...listeners],
  };
}
