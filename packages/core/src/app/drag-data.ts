import type { DropEffect, NativeCommand, NativeDragData, NativeImageSource } from "../protocol";
import { serializeImageSource, type ImageSource, type SerializedImageSource } from "../components/image";

/** What a drag from another app carries, as tests and `app.startDrag` give it. */
export interface DragDataInput { text?: string; urls?: readonly string[]; paths?: readonly string[]; image?: Exclude<ImageSource, string> }

/**
 * The diagnostic `input` command (`app.debug`) for a drag from another app over the window, as
 * the system would report it: `dragOver` carrying `data` at `point` (window px), `drop` there, or
 * `dragLeave`. `effects`: what its source allows (all by default).
 */
export function systemDragInput(action: "dragOver" | "drop" | "dragLeave", point: { x: number; y: number }, data: DragDataInput = {}, effects?: readonly Exclude<DropEffect, "none">[]): Extract<NativeCommand, { type: "input" }> {
  if (![point.x, point.y].every(Number.isFinite)) throw new RangeError("drag coordinates must be finite");
  return { type: "input", action, x: point.x, y: point.y, data: nativeDragData(data), ...(effects ? { effects: [...effects] } : {}) };
}

/** An image given by bytes or pixels (no path or URL: the data is what is dragged), as `serialize` makes it. */
export function imageOnly(source: Exclude<ImageSource, string>, name: string, serialize: (source: ImageSource) => SerializedImageSource = serializeImageSource): NativeImageSource {
  if (typeof source === "string") throw new TypeError(`${name} takes image bytes or { width, height, rgba }, not a path`);
  const serialized = serialize(source);
  if (!("image" in serialized)) throw new TypeError(`${name} takes image bytes or { width, height, rgba }`);
  return serialized.image;
}

/** What a drag carries, as the native command takes it; checks each field's type. */
export function nativeDragData(data: DragDataInput): NativeDragData {
  if (!data || typeof data !== "object") throw new TypeError("drag data must be an object");
  const strings = (value: readonly string[] | undefined, name: string): string[] | undefined => {
    if (value === undefined) return undefined;
    if (!Array.isArray(value) || value.some(item => typeof item !== "string")) throw new TypeError(`drag data ${name} must be an array of strings`);
    return [...value];
  };
  if (data.text !== undefined && typeof data.text !== "string") throw new TypeError("drag data text must be a string");
  const urls = strings(data.urls, "urls");
  const paths = strings(data.paths, "paths");
  return {
    ...(data.text !== undefined ? { text: data.text } : {}),
    ...(urls?.length ? { urls } : {}),
    ...(paths?.length ? { paths } : {}),
    ...(data.image !== undefined ? { image: imageOnly(data.image, "drag data image") } : {}),
  };
}
