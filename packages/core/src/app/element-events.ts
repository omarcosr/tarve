import type { NativeEvent, NativePointerDetail } from "../protocol";
import type { DataDropEvent, ElementContextMenuEvent, ElementPointerEvent, ElementWheelEvent, PastePayload, TextCommandEvent, TextKeyEvent } from "../jsx-runtime";
import type { Handlers } from "../reconciler";
import { surfaceEvent } from "../surface";
import { eventBytes } from "../bridge/bytes";

/** Runs one user handler, reporting a throw; true when it returned normally. */
export type InvokeHandler = (event: string, targetId: string | undefined, handler: (...args: never[]) => void, ...args: never[]) => boolean;
export type ElementEvent = NativeEvent & { id: string };
export interface DispatchResult {
  /** A handler existed for the event. */
  handled: boolean;
  /** Every handler that ran returned normally. */
  succeeded: boolean;
  /** A `wheel` handler called `preventDefault()`: the turn must not scroll; a `context` one: the built-in edit menu stays shut. */
  consumed?: boolean;
}

/** No handler ran: shared, as most events (sizes, scrolls, pointer moves) reach nodes without handlers. */
const NOT_HANDLED: DispatchResult = { handled: false, succeeded: true };

/** A native event's pointer details as handlers get them; a click from the keyboard or assistive technology has none (`clickCount` 0, `pointerType` ""). */
function pointerEvent(event: Partial<NativePointerDetail>): ElementPointerEvent {
  const clickCount = event.clickCount ?? 0;
  return {
    x: event.x ?? 0, y: event.y ?? 0, windowX: event.windowX ?? 0, windowY: event.windowY ?? 0,
    button: event.button ?? 0, clickCount, detail: clickCount, pointerType: event.pointerType ?? "",
    pressure: event.pressure ?? 0, tiltX: event.tiltX ?? 0, tiltY: event.tiltY ?? 0, twist: event.twist ?? 0,
    ctrlKey: event.ctrlKey ?? false, altKey: event.altKey ?? false, shiftKey: event.shiftKey ?? false, metaKey: event.metaKey ?? false,
  };
}

/** A drop from another app as `onDataDrop` gets it: only what it carries. */
function dataDropEvent(event: Extract<NativeEvent, { type: "dataDrop" }>): DataDropEvent {
  return {
    x: event.x, y: event.y, effect: event.effect,
    ...(event.text !== undefined ? { text: event.text } : {}),
    ...(event.urls ? { urls: [...event.urls] } : {}),
    ...(event.paths ? { paths: [...event.paths] } : {}),
    ...(event.image ? { image: { width: event.image.width, height: event.image.height, rgba: eventBytes(event.image.rgba) } } : {}),
  };
}

/** A text client's command as `onTextCommand` gets it: what goes with it only where it has any. */
function textCommandEvent(event: Extract<NativeEvent, { type: "textCommand" }>): TextCommandEvent {
  return {
    command: event.command, extend: event.extend,
    ...(event.text !== undefined ? { text: event.text } : {}),
    ...(event.anchor !== undefined && event.focus !== undefined ? { selection: { anchor: event.anchor, focus: event.focus } } : {}),
  };
}

/** A raw key as `onTextKey` gets it: `text` only where the key types some. */
function textKeyEvent(event: Extract<NativeEvent, { type: "textKey" }>): TextKeyEvent {
  return {
    phase: event.phase, key: event.key, code: event.code,
    ...(event.text !== undefined ? { text: event.text } : {}),
    repeat: event.repeat, ctrlKey: event.ctrlKey, altKey: event.altKey, shiftKey: event.shiftKey, metaKey: event.metaKey,
  };
}

function pastePayload(event: Extract<NativeEvent, { type: "paste" }>): PastePayload | undefined {
  if (event.files?.length) return { kind: "files", files: [...event.files] };
  if (event.image) return { kind: "image", width: event.image.width, height: event.image.height, rgba: eventBytes(event.image.rgba) };
  return undefined;
}

/**
 * Routes a native event addressed to an element id to the handlers its node
 * declared. `handlersOf` resolves other nodes (drop targets); `invalidate` drops the memos
 * holding such a node before its handler runs, as the caller does for the event's own id.
 */
export function createElementDispatcher(invoke: InvokeHandler, handlersOf: (id: string) => Handlers | undefined, invalidate: (id: string) => void): (event: ElementEvent, handlers: Handlers | undefined) => DispatchResult {
  /**
   * Last known pointer position and drop target per in-flight drag source, and the source's
   * handlers at dragStart: a render that removes or re-keys the source mid-drag still gets its
   * onDragMove/onDragEnd (or the drag would never end for the app).
   */
  const drags = new Map<string, { x: number; y: number; over: string | null; handlers: Handlers | undefined }>();

  function dispatchDrag(event: Extract<NativeEvent, { type: "dragStart" | "dragMove" | "drop" | "dragCancel" }>, handlers: Handlers | undefined): DispatchResult {
    let handled = false;
    let succeeded = true;
    const call = (name: string, id: string, handler: ((...args: never[]) => void) | undefined, arg?: unknown) => {
      if (!handler) return;
      handled = true;
      if (id !== source) invalidate(id);
      succeeded = invoke(name, id, handler, arg as never) && succeeded;
    };
    const source = event.id;
    if (event.type === "dragStart") {
      drags.set(source, { x: event.x, y: event.y, over: null, handlers });
      call("dragStart", source, handlers?.onDragStart as never, { x: event.x, y: event.y });
      return { handled, succeeded };
    }
    const known = drags.get(source);
    const state = known ?? { x: 0, y: 0, over: null, handlers: undefined };
    if (handlers) state.handlers = handlers;
    else handlers = state.handlers;
    if (event.type === "dragMove") {
      const over = state.over;
      state.x = event.x;
      state.y = event.y;
      state.over = event.over;
      if (!known) drags.set(source, state);
      if (over !== event.over) {
        if (over) call("dragLeave", over, handlersOf(over)?.onDragLeave as never, source);
        if (event.over) call("dragEnter", event.over, handlersOf(event.over)?.onDragEnter as never, source);
      }
      call("dragMove", source, handlers?.onDragMove as never, { x: event.x, y: event.y, over: event.over });
      return { handled, succeeded };
    }
    drags.delete(source);
    const dropped = event.type === "drop" ? event.target : null;
    const x = event.type === "drop" ? event.x : state.x;
    const y = event.type === "drop" ? event.y : state.y;
    if (state.over && state.over !== dropped) call("dragLeave", state.over, handlersOf(state.over)?.onDragLeave as never, source);
    if (dropped) call("drop", dropped, handlersOf(dropped)?.onDrop as never, { source, x, y });
    call("dragEnd", source, handlers?.onDragEnd as never, { target: dropped, x, y, cancelled: event.type === "dragCancel" });
    return { handled, succeeded };
  }

  return (event, handlers) => {
    if (!handlers && event.type !== "dragStart" && event.type !== "dragMove" && event.type !== "drop" && event.type !== "dragCancel") return NOT_HANDLED;
    let handled = false;
    let succeeded = true;
    const run = (name: string, handler: ((...args: never[]) => void) | undefined, ...args: unknown[]): void => {
      if (!handler) return;
      handled = true;
      succeeded = invoke(name, event.id, handler, ...(args as never[])) && succeeded;
    };
    switch (event.type) {
      case "click":
        // A hit `<instances>` names its copy; other clicks give where and how they came.
        if (event.index !== undefined) run("click", handlers?.onClick as never, event.index);
        else if (handlers?.onClick) run("click", handlers.onClick as never, pointerEvent(event));
        break;
      case "pointerDown": if (handlers?.onPointerDown) run("pointerDown", handlers.onPointerDown as never, pointerEvent(event)); break;
      case "pointerUp": if (handlers?.onPointerUp) run("pointerUp", handlers.onPointerUp as never, pointerEvent(event)); break;
      case "pointerCancel": if (handlers?.onPointerCancel) run("pointerCancel", handlers.onPointerCancel as never, pointerEvent(event)); break;
      case "doubleClick": if (handlers?.onDoubleClick) run("doubleClick", handlers.onDoubleClick as never, pointerEvent(event)); break;
      case "wheel": {
        if (!handlers?.onWheel) break;
        let prevented = false;
        const wheel: ElementWheelEvent = {
          ...pointerEvent(event), deltaX: event.deltaX, deltaY: event.deltaY,
          get defaultPrevented() { return prevented; },
          preventDefault() { prevented = true; },
        };
        run("wheel", handlers.onWheel as never, wheel);
        return { handled, succeeded, consumed: prevented };
      }
      case "markdownLink": run("markdownLink", handlers?.onMarkdownLink as never, event.href); break;
      case "diffToggleFile": run("diffToggleFile", handlers?.onDiffToggleFile as never, event.path); break;
      case "diffShowMore": run("diffShowMore", handlers?.onDiffShowMore as never, event.hidden, event.path ?? undefined); break;
      case "diffLineClick": run("diffLineClick", handlers?.onDiffLineClick as never, { text: event.text, path: event.path ?? undefined, oldLine: event.oldLine ?? undefined, newLine: event.newLine ?? undefined }); break;
      case "highlight": run("highlight", handlers?.onHighlight as never, { matchCount: event.matchCount, query: event.query, caseSensitive: event.caseSensitive, wholeWord: event.wholeWord }); break;
      case "context": {
        if (!handlers?.onContextMenu) break;
        let prevented = false;
        const context: ElementContextMenuEvent = {
          x: event.x, y: event.y,
          get defaultPrevented() { return prevented; },
          preventDefault() { prevented = true; },
        };
        run("context", handlers.onContextMenu as never, context);
        return { handled, succeeded, consumed: prevented };
      }
      case "longPress": run("longPress", handlers?.onLongPress); break;
      case "pinch": run("pinch", handlers?.onPinch as never, { phase: event.phase, scale: event.scale, x: event.x, y: event.y }); break;
      case "outside": run("outside", handlers?.onOutsideClick); break;
      case "submit": run("submit", handlers?.onSubmit as never, event.value); break;
      case "paste": {
        if (event.text !== undefined) {
          run("paste", handlers?.onPasteText as never, event.text);
          break;
        }
        const payload = pastePayload(event);
        if (payload) run("paste", handlers?.onPaste as never, payload);
        break;
      }
      case "change": run("change", handlers?.onChange as never, event.value); break;
      case "valueChange": run("valueChange", handlers?.onValueChange as never, event.value); break;
      case "scroll":
        if (handlers?.onScroll) run("scroll", handlers.onScroll as never, event.offset, event.max, { source: event.source ?? "user" });
        if (handlers?.onScrollPosition) run("scrollPosition", handlers.onScrollPosition as never, {
          x: event.offsetX ?? 0,
          y: event.offsetY ?? event.offset,
          maxX: event.maxX ?? 0,
          maxY: event.maxY ?? event.max,
          source: event.source ?? "user",
        });
        break;
      case "virtualListLayout": run("virtualListLayout", handlers?.onVirtualListLayout as never, event.items); break;
      case "size": if (handlers?.onSize) run("size", handlers.onSize as never, {
        width: event.width, height: event.height,
        borderBox: { width: event.borderWidth ?? event.width, height: event.borderHeight ?? event.height },
      }); break;
      case "surface": run("surface", handlers?.onSurface as never, surfaceEvent(event)); break;
      case "scene":
        if (event.event === "loaded") run("sceneLoad", handlers?.onSceneLoad as never, { clips: event.clips ?? [], vertices: event.vertices ?? 0, triangles: event.triangles ?? 0 });
        else run("sceneError", handlers?.onSceneError as never, { message: event.message ?? "" });
        break;
      case "pointerMove": run("pointerMove", handlers?.onPointerMove as never, { x: event.x, y: event.y }); break;
      case "pointerLeave": run("pointerLeave", handlers?.onPointerLeave as never); break;
      case "virtualListScrollToItem": run("virtualListScrollToItem", handlers?.onVirtualListScrollToItem as never, event.index, event.offset, event.smooth === true); break;
      case "virtualListFocus": run("virtualListFocus", handlers?.onVirtualListFocus as never, event.key); break;
      case "dragStart": case "dragMove": case "drop": case "dragCancel": {
        const result = dispatchDrag(event, handlers);
        handled = result.handled;
        succeeded = result.succeeded && succeeded;
        break;
      }
      case "fileDragEnter": run("fileDragEnter", handlers?.onFileDragEnter as never, [...event.paths]); break;
      case "fileDragLeave": run("fileDragLeave", handlers?.onFileDragLeave); break;
      case "fileDrop": run("fileDrop", handlers?.onFileDrop as never, { paths: [...event.paths], x: event.x, y: event.y }); break;
      case "dataDragEnter": run("dataDragEnter", handlers?.onDataDragEnter as never, { x: event.x, y: event.y, types: [...event.types], effects: [...event.effects] }); break;
      case "dataDragOver": run("dataDragOver", handlers?.onDataDragOver as never, { x: event.x, y: event.y }); break;
      case "dataDragLeave": run("dataDragLeave", handlers?.onDataDragLeave); break;
      case "dataDrop": if (handlers?.onDataDrop) run("dataDrop", handlers.onDataDrop as never, dataDropEvent(event)); break;
      case "hover":
        if (event.index === undefined) run("hover", handlers?.onHover as never, event.entered);
        else run("hover", handlers?.onHover as never, event.entered, event.index);
        break;
      case "key": run("key", handlers?.onKeyDown as never, event.key); break;
      case "selectionChange": run("selectionChange", handlers?.onSelectionChange as never, { start: event.start, end: event.end, direction: event.direction }); break;
      case "textInput": run("textInput", handlers?.onTextInput as never, event.range ? { text: event.text, range: { start: event.range[0], end: event.range[1] } } : { text: event.text }); break;
      case "composition": run("composition", handlers?.onComposition as never, {
        text: event.text, cursor: event.cursor ? { start: event.cursor[0], end: event.cursor[1] } : null,
        ...(event.range ? { range: { start: event.range[0], end: event.range[1] } } : {}),
      }); break;
      case "textCommand": if (handlers?.onTextCommand) run("textCommand", handlers.onTextCommand as never, textCommandEvent(event)); break;
      case "textKey": if (handlers?.onTextKey) run("textKey", handlers.onTextKey as never, textKeyEvent(event)); break;
      case "blur": run("blur", handlers?.onBlur); break;
      case "focus": run("focus", handlers?.onFocus); break;
      case "focusEnter": run("focusEnter", handlers?.onFocusEnter as never, { target: event.target, relatedTarget: event.relatedTarget ?? null }); break;
      case "focusLeave": run("focusLeave", handlers?.onFocusLeave as never, { target: event.target, relatedTarget: event.relatedTarget ?? null }); break;
      case "typeAhead": run("typeAhead", handlers?.onTypeAhead as never, { query: event.query, target: event.target }); break;
      case "imageError": run("imageError", handlers?.onError as never, { src: event.src, message: event.message }); break;
      case "imageLoad": run("imageLoad", handlers?.onLoad as never, { src: event.src, width: event.width, height: event.height }); break;
      case "motionComplete": run("motionComplete", handlers?.onTransitionEnd as never, { property: event.property }); break;
      case "motionSettled": run("motionSettled", handlers?.onMotionSettled as never, { key: event.key }); break;
      case "accessibleAction": if (handlers?.onAccessibleAction) run("accessibleAction", handlers.onAccessibleAction as never,
        event.value === undefined ? { node: event.node, action: event.action } : { node: event.node, action: event.action, value: event.value }); break;
    }
    return handled ? { handled, succeeded } : NOT_HANDLED;
  };
}
