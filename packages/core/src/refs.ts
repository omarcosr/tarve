/**
 * Refs: a `ref` prop hands the app a handle to the native node an element compiles to, as a DOM
 * ref hands over the element. The handle is set once the node is on screen, cleared once it is
 * gone, and stays the same object while the node stays.
 */
import type { LayoutBox } from "./protocol";
import type { FocusOptions } from "./app/types";
import type { MediaController } from "./media-element";
import type { CanvasController } from "./canvas";
import type { SurfaceController } from "./surface";

/** An object ref (`createRef`): `current` holds the handle while the node is mounted, else null. */
export class Ref<T = ElementHandle> {
  current: T | null = null;
}

/**
 * A callback ref: called with the handle once the node is mounted, with null once it is removed.
 * A render passing another function is another ref, as in React: the old one is called with
 * null and the new one with the handle. An arrow written in the render is a new function each
 * render; make it once (in `component`'s setup, or outside the render) for a ref set once.
 */
export type RefCallback<T = ElementHandle> = (value: T | null) => void;

/** What a `ref` prop takes: an object ref or a callback ref. */
export type RefProp<T = ElementHandle> = Ref<T> | RefCallback<T>;

export function createRef<T = ElementHandle>(): Ref<T> {
  return new Ref<T>();
}

/** Gives `ref` its value: an object ref's `current`, or a call of a callback ref. */
export function attachRef<T>(ref: RefProp<T>, value: T): void {
  if (typeof ref === "function") ref(value);
  else ref.current = value;
}

/** Takes `value` back from `ref`: a callback ref is called with null, an object ref still holding it is cleared. */
export function detachRef<T>(ref: RefProp<T>, value: T): void {
  if (typeof ref === "function") ref(null);
  else if (ref.current === value) ref.current = null;
}

/** Where `scrollIntoView` puts the node in each scroll area around it (CSS `scrollIntoView` `block`/`inline`). */
export type ScrollAlignment = "start" | "center" | "end" | "nearest";

export interface ScrollIntoViewOptions {
  /** Vertically; `start` by default, as in the DOM. */
  block?: ScrollAlignment;
  /** Horizontally; `nearest` by default, as in the DOM. */
  inline?: ScrollAlignment;
  smooth?: boolean;
}

/** A mounted node, what `ref` hands over: the app's element calls bound to its id. */
export interface ElementHandle {
  /** The node's id (what `app.focus`, `app.layout`… take). */
  readonly id: string;
  /** Takes keyboard focus (`app.focus`). */
  focus(options?: FocusOptions): void;
  /** Gives keyboard focus up if it has it. */
  blur(): void;
  /** Scrolls the scroll areas around it until it shows (DOM `scrollIntoView`). */
  scrollIntoView(options?: ScrollIntoViewOptions): void;
  /** A Scroll's or a VirtualList's own offsets (`app.scrollTo`). */
  scrollTo(position: { x?: number | "start" | "end"; y?: number | "start" | "end"; smooth?: boolean }): void;
  /** A VirtualList's item (`app.scrollToItem`). */
  scrollToItem(index: number, offset?: number, options?: { smooth?: boolean }): void;
  /** Its laid-out box, read synchronously (`app.layout`); undefined when the app cannot answer. */
  measure(): LayoutBox | undefined;
  measureAsync(): Promise<LayoutBox | undefined>;
  /** A text field's selection (UTF-8 offsets) while it has focus, else undefined (`app.textSelection`). */
  selection(): { anchor: number; focus: number } | undefined;
  /** Pointer events go to it alone until `releasePointer` (`app.capturePointer`). */
  capturePointer(): void;
  releasePointer(): void;
  /** An `<audio>`/`<video>`'s controller (`app.media`). */
  media(): MediaController;
  /** A `<canvas>`'s controller (`app.canvas`). */
  canvas(): CanvasController;
  /** A `<surface>`'s controller (`app.surface`). */
  surface(): SurfaceController;
}

/** The app calls a handle makes. */
export interface ElementHost {
  focus(id: string, options?: FocusOptions): void;
  blur(id?: string): void;
  scrollIntoView(id: string, options: ScrollIntoViewOptions): void;
  scrollTo(id: string, position: { x?: number | "start" | "end"; y?: number | "start" | "end"; smooth?: boolean }): void;
  scrollToItem(id: string, index: number, offset?: number, options?: { smooth?: boolean }): void;
  layout(ids: string[]): Record<string, LayoutBox> | undefined;
  layoutAsync(ids: string[]): Promise<Record<string, LayoutBox> | undefined>;
  textSelection(): { id: string; anchor: number; focus: number } | undefined;
  capturePointer(id: string | null): void;
  media(id: string): MediaController;
  canvas(id: string): CanvasController;
  surface(id: string): SurfaceController;
}

export function elementHandle(id: string, host: ElementHost): ElementHandle {
  return {
    id,
    focus: options => host.focus(id, options),
    blur: () => host.blur(id),
    scrollIntoView: (options = {}) => host.scrollIntoView(id, options),
    scrollTo: position => host.scrollTo(id, position),
    scrollToItem: (index, offset, options) => host.scrollToItem(id, index, offset, options),
    measure: () => host.layout([id])?.[id],
    measureAsync: async () => (await host.layoutAsync([id]))?.[id],
    selection() {
      const selection = host.textSelection();
      return selection?.id === id ? { anchor: selection.anchor, focus: selection.focus } : undefined;
    },
    capturePointer: () => host.capturePointer(id),
    releasePointer: () => host.capturePointer(null),
    media: () => host.media(id),
    canvas: () => host.canvas(id),
    surface: () => host.surface(id),
  };
}

/** How far a box from `start` to `end` must move to sit at `align` in a viewport from `viewStart` to `viewEnd` (CSS scrollIntoView). */
export function alignDelta(start: number, end: number, viewStart: number, viewEnd: number, align: ScrollAlignment): number {
  if (align === "start") return start - viewStart;
  if (align === "end") return end - viewEnd;
  if (align === "center") return (start + end) / 2 - (viewStart + viewEnd) / 2;
  // Nearest: no move when it fits and shows; else the near edge, or the start for one bigger than the view.
  if (start >= viewStart && end <= viewEnd) return 0;
  if (start < viewStart || end - start > viewEnd - viewStart) return start - viewStart;
  return end - viewEnd;
}
