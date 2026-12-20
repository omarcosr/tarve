import type { AppHandle } from "../app";
import type { CompiledTree } from "../reconciler";
import type { LayoutBox, LayoutDetail, NativeEvent, NativeNode } from "../protocol";
import { ComponentTracer } from "./trace";
import { ancestorKeys, buildInspectorTree, expandToDepth, indexTree, hitTest, isGeneratedId, truncate, describeValue, type InspectorNode, type Rect } from "./tree";
import { applyStyleEdits, parseStyleValue, styleCode, styleEditError } from "./style-edit";
import { overlayNodes, type OverlaySubject, type OverlayToggles } from "./overlay";
import { renderedTheme } from "../theme";
import { InspectorView, type InspectorViewModel } from "./view";

export const INSPECTOR_WINDOW_ID = "tarve-inspector";
/** Every node the inspector adds to the app's tree has an id with this prefix. */
export const INSPECTOR_ID_PREFIX = "__tarve-inspector";
export const INSPECTOR_OVERLAY_ID = `${INSPECTOR_ID_PREFIX}-overlay`;
export const INSPECTOR_CAPTURE_ID = `${INSPECTOR_ID_PREFIX}-capture`;
export const INSPECTOR_HIGHLIGHT_ID = `${INSPECTOR_ID_PREFIX}-highlight`;
/** The overlays drawn over the selected node (box model, flex lines, grid) have ids starting with this. */
export const INSPECTOR_SELECTION_ID = "__tarve-inspector-selection";
/** The app handle's (non-enumerable) slot holding its inspector, for smoke tests. */
export const INSPECTOR_SLOT = Symbol.for("tarve.inspector");
export const isInspectorId = (id: string): boolean => id.startsWith(INSPECTOR_ID_PREFIX);

/** Development options: `true` turns dev mode on; `{ inspector: true }` also opens the inspector window. */
export interface DevOptions {
  /** Open the visual inspector in a window of its own (`tarve dev --inspect`, `TARVE_INSPECTOR=1`). */
  inspector?: boolean;
}

export interface LoggedEvent { seq: number; time: number; type: string; id?: string; detail: string }

export interface InspectorState {
  tree?: InspectorNode;
  index: ReturnType<typeof indexTree>;
  expanded: Set<string>;
  selected?: string;
  /** The native node the app window highlights. */
  highlight?: string;
  /** Picker mode: a transparent layer over the app window picks the node under the pointer. */
  picking: boolean;
  /** The native node under the pointer while picking. */
  pickHover?: string;
  /** The row the pointer is over in the inspector window. */
  rowHover?: string;
  /** Native boxes by id, window coordinates, from the last `inspect` snapshot. */
  boxes: Map<string, Rect>;
  layout?: { id: string; box: LayoutBox | Rect; source: "layout" | "inspect" };
  /** Native's layout detail (margin, border, padding, grid tracks) of the selected node and its children, by id. */
  detail?: { id: string; boxes: Record<string, LayoutBox> };
  /** Live style edits by native node id: applied to every render of the app, never saved. */
  edits: Map<string, Record<string, unknown>>;
  /** Why the last style edit was refused. */
  editError?: string;
  /** The last "copy as code" text, and why the clipboard did not take it. */
  copied?: { code: string; error?: string };
  /** Which overlays the selected node gets in the app window. */
  overlays: OverlayToggles;
  events: LoggedEvent[];
  eventsTotal: number;
  /** Renders of the app the inspector has seen. */
  commits: number;
}

export interface Inspector {
  readonly state: InspectorState;
  readonly tracer: ComponentTracer;
  /** The inspector's own window, once open. */
  readonly window: AppHandle | undefined;
  /** Runs the app's compile with the component trace installed. */
  compile<T>(compile: () => T): T;
  /** Records the compiled tree (compiled for `viewport`) and adds the style edits and the highlight and picker overlay to it. */
  decorate(tree: CompiledTree, viewport: { width: number; height: number }): void;
  open(): AppHandle | undefined;
  select(key: string | undefined): void;
  toggle(key: string): void;
  setPicking(on: boolean): void;
  /** Picker hover at a window point: highlights and returns the innermost node there. */
  hoverAt(x: number, y: number): string | undefined;
  /** Selects the node the picker hovers and leaves picker mode. */
  commitPick(): void;
  /** Re-reads the native boxes (inspect snapshot) used by the picker and the layout panel. */
  refreshBoxes(): Promise<void>;
  /** Re-reads native's layout detail of the selected node and its children (the overlays' insets and tracks). */
  refreshDetail(): Promise<void>;
  /**
   * Sets the style property `key` of native node `id` to the value `text` reads as (JSON, `{ top: 4 }`, else
   * the text; empty removes it), from the next render on. False, with `state.editError`, when native cannot take it.
   */
  editStyle(id: string, key: string, text: string): boolean;
  /** Drops the edit of `key` on node `id` (all of the node's edits without `key`). */
  revertStyle(id: string, key?: string): void;
  /** Drops every style edit. */
  revertAll(): void;
  /** The `style` prop node `id`'s source would need for its edits (its authored style with them), also copied to the clipboard. */
  copyStyle(id: string): string;
  setOverlay(name: keyof OverlayToggles, on: boolean): void;
  dispose(): void;
}

/** Request/response traffic and the inspector's own pointer tracking are not app events. */
const QUIET_EVENTS = new Set(["inspect", "layout", "stats", "selection", "captured", "motionAdvanced", "ready", "frame"]);

function eventDetail(event: NativeEvent): string {
  const { type: _type, id: _id, window: _window, ...rest } = event as Record<string, unknown>;
  return Object.keys(rest).length ? truncate(describeValue(rest, 1), 160) : "";
}

const borderLeftTop = (node: NativeNode): { left: number; top: number } => {
  const width = node.style.borderWidth;
  if (typeof width === "number") return { left: width, top: width };
  return { left: width?.left ?? 0, top: width?.top ?? 0 };
};

export interface InspectorOptions {
  /** Events kept in the log. Default 300. */
  eventLimit?: number;
  /** Open the window when the app is ready. Default true. */
  autoOpen?: boolean;
  /** A `layout` request with `detail` (the app's own): the overlays' margins, borders, paddings and grid tracks. */
  layoutDetail?: (ids: string[]) => Promise<Record<string, LayoutBox> | undefined>;
}

/** The style prop of the component that rendered a host node: what its source says. */
export function authoredStyle(index: InspectorState["index"], id: string): { owner: string; style: Record<string, unknown> } | undefined {
  const parent = index.get(`h:${id}`)?.parent;
  const owner = parent === undefined ? undefined : index.get(parent)?.node;
  const frame = owner?.kind === "component" ? owner.frame : undefined;
  if (!frame || !frame.roots.includes(id)) return undefined;
  const style = frame.props.style;
  return { owner: frame.name, style: style && typeof style === "object" && !Array.isArray(style) ? style as Record<string, unknown> : {} };
}

/**
 * The visual inspector of one app: traces its renders (component tree and render
 * counts), logs its events, highlights and picks nodes in its window through an
 * overlay node added to its tree, and shows all of it in a window of the same app.
 */
export function createInspector(app: AppHandle, options: InspectorOptions = {}): Inspector {
  const eventLimit = options.eventLimit ?? 300;
  const tracer = new ComponentTracer();
  const state: InspectorState = {
    index: new Map(), expanded: new Set(), picking: false, boxes: new Map(), events: [], eventsTotal: 0, commits: 0,
    edits: new Map(), overlays: { boxModel: true, flex: true, grid: true },
  };
  let expandedOnce = false;
  let appRoot: NativeNode | undefined;
  /** The nodes of the last render as sent (style edits applied). */
  let appNodes: ReadonlyMap<string, NativeNode> = new Map();
  let window: AppHandle | undefined;
  let disposed = false;
  /** The next app render is the inspector's own (a highlight move): it does not count as a component render. */
  let quiet = false;
  let windowTimer: ReturnType<typeof setTimeout> | undefined;
  let boxesPending: Promise<void> | undefined;
  let boxesAgain = false;
  let boxesRead = 0;
  let detailPending: Promise<void> | undefined;
  let detailAgain = false;
  /** The overlay nodes the app window has (JSON): drawn again only when they change. */
  let drawnOverlay = "";
  /** A style edit renders the app: the selected node's boxes are read again after it. */
  let measureNext = false;
  /** Whether the last compile was the app's own render (counted), not a highlight move. */
  let lastCounted = true;

  function renderApp(): void {
    quiet = true;
    app.update();
  }
  function renderWindow(): void {
    if (!window || windowTimer || disposed) return;
    windowTimer = setTimeout(() => { windowTimer = undefined; window?.update(); }, 40);
  }
  function selectedNode(): InspectorNode | undefined {
    return state.selected === undefined ? undefined : state.index.get(state.selected)?.node;
  }
  function updateHighlight(): void {
    const next = state.picking ? state.pickHover : state.rowHover ?? selectedNode()?.id;
    if (next === state.highlight) return;
    state.highlight = next;
    renderApp();
  }
  function readLayout(): void {
    const id = selectedNode()?.id;
    if (id === undefined) { state.layout = undefined; return; }
    const boxes = app.layout([id]);
    const box = boxes?.[id];
    if (box) { state.layout = { id, box, source: "layout" }; return; }
    const rect = state.boxes.get(id);
    state.layout = rect ? { id, box: rect, source: "inspect" } : undefined;
  }

  async function refreshBoxes(): Promise<void> {
    if (boxesPending) { boxesAgain = true; return boxesPending; }
    boxesPending = (async () => {
      try {
        do {
          boxesAgain = false;
          boxesRead = Date.now();
          const snapshot = await app.inspect();
          state.boxes = new Map(snapshot.nodes.map(node => [node.id, { x: node.x, y: node.y, width: node.width, height: node.height }]));
          // The highlight and the overlays move with their nodes.
          redrawOverlay();
        } while (boxesAgain && !disposed);
        if (state.layout?.source !== "layout") readLayout();
        renderWindow();
      } catch {
        // The app closed while the snapshot was pending.
      } finally {
        boxesPending = undefined;
      }
    })();
    return boxesPending;
  }

  /** The selected node's native id and its children's, as the app has them now. */
  function detailIds(): string[] | undefined {
    const id = selectedNode()?.id;
    const node = id === undefined ? undefined : appNodes.get(id);
    return node && [node.id, ...node.children.map(child => child.id).filter(child => !isInspectorId(child))];
  }

  async function refreshDetail(): Promise<void> {
    if (detailPending) { detailAgain = true; return detailPending; }
    let settled = false;
    const pending = (async () => {
      try {
        do {
          detailAgain = false;
          const ids = detailIds();
          const boxes = ids && options.layoutDetail ? await options.layoutDetail(ids) : undefined;
          state.detail = ids && boxes?.[ids[0]!]?.detail ? { id: ids[0]!, boxes } : undefined;
        } while (detailAgain && !disposed);
        redrawOverlay();
        renderWindow();
      } catch {
        // The app closed while the request was pending.
      } finally {
        settled = true;
        detailPending = undefined;
      }
    })();
    // With nothing to request it settles before returning: no later call may wait on it.
    if (!settled) detailPending = pending;
    return pending;
  }

  /** Inherited `textDirection` at native node `id` (its own, else its nearest ancestor's). */
  function rightToLeft(id: string): boolean {
    for (let key: string | undefined = `h:${id}`; key !== undefined;) {
      const entry = state.index.get(key);
      if (!entry) break;
      const direction = entry.node.id !== undefined && entry.node.kind === "host" ? appNodes.get(entry.node.id)?.style.textDirection : undefined;
      if (direction) return direction === "rtl";
      key = entry.parent;
    }
    return false;
  }

  /** The selected node for its overlays: its box, its layout detail and its children's. */
  function overlaySubject(): OverlaySubject | undefined {
    const id = selectedNode()?.id;
    const node = id === undefined ? undefined : appNodes.get(id);
    const box = id === undefined ? undefined : state.boxes.get(id);
    const boxes = state.detail?.id === id ? state.detail?.boxes : undefined;
    const detail: LayoutDetail | undefined = id === undefined ? undefined : boxes?.[id]?.detail;
    if (!node || !box || !detail || !boxes) return undefined;
    const children = node.children.flatMap(child => {
      const childBox = state.boxes.get(child.id), margin = boxes[child.id]?.detail?.margin;
      return childBox && margin && !isInspectorId(child.id) ? [{ node: child, box: childBox, margin }] : [];
    });
    const name = state.index.get(`h:${node.id}`)?.node.name ?? node.kind;
    return { id: node.id, node, box, detail, children, rtl: rightToLeft(node.id), label: `${name}${isGeneratedId(node.id) ? "" : ` #${node.id}`}` };
  }

  /** What the overlay layer holds: the selected node's overlays (not while picking) and the highlight. */
  function overlayChildren(): NativeNode[] {
    const subject = state.picking ? undefined : overlaySubject();
    const out = subject ? overlayNodes(INSPECTOR_SELECTION_ID, subject, state.overlays, overlayOrigin()) : [];
    // The box model outlines the selected node already.
    const highlight = subject && state.overlays.boxModel && state.highlight === subject.id ? undefined : highlightNode();
    if (highlight) out.push(highlight);
    return out;
  }

  /** Renders the app again (quietly) when the overlay layer would change. */
  function redrawOverlay(): void {
    if (JSON.stringify(overlayChildren()) !== drawnOverlay) renderApp();
  }

  function overlayOrigin(): { x: number; y: number } {
    const own = state.boxes.get(INSPECTOR_CAPTURE_ID) ?? state.boxes.get(INSPECTOR_OVERLAY_ID);
    if (own) return own;
    const root = appRoot && state.boxes.get(appRoot.id);
    const border = appRoot ? borderLeftTop(appRoot) : { left: 0, top: 0 };
    return { x: (root?.x ?? 0) + border.left, y: (root?.y ?? 0) + border.top };
  }

  function highlightNode(): NativeNode | undefined {
    const id = state.highlight;
    const box = id === undefined ? undefined : state.boxes.get(id);
    if (!id || !box) return undefined;
    const origin = overlayOrigin();
    const name = state.index.get(`h:${id}`)?.node.name ?? "";
    const left = box.x - origin.x, top = box.y - origin.y;
    const label: NativeNode = {
      id: `${INSPECTOR_HIGHLIGHT_ID}-label`, kind: "text", children: [],
      text: `${name}${id.includes("/") ? "" : ` #${id}`}  ${Math.round(box.width)}×${Math.round(box.height)}`,
      style: {
        position: "absolute", left: 0, ...(top >= 18 ? { top: -18 } : { top: box.height }),
        background: "#1d4ed8", foreground: "#ffffff", fontSize: 11, whiteSpace: "nowrap", padding: { left: 4, right: 4, top: 1, bottom: 1 }, radius: 3,
      },
    };
    return {
      id: INSPECTOR_HIGHLIGHT_ID, kind: "view", children: [label],
      style: {
        position: "absolute", left, top, width: Math.max(0, box.width), height: Math.max(0, box.height),
        borderWidth: 2, borderColor: "#3b82f6", background: "#3b82f633", pointerEvents: "none",
      },
    };
  }

  function overlay(tree: CompiledTree): void {
    const children = overlayChildren();
    drawnOverlay = JSON.stringify(children);
    if (!children.length && !state.picking) return;
    // Drawn for the developer, not the app's users: assistive technology never reads it.
    const container: NativeNode = state.picking
      ? {
        id: INSPECTOR_CAPTURE_ID, kind: "pressable", focusable: false, keepFocus: true, reportPointer: true, aria: { hidden: true },
        style: { position: "absolute", left: 0, top: 0, right: 0, bottom: 0, zIndex: 2_000_000_000, cursor: "crosshair", background: "#3b82f60d" },
        children,
      }
      : {
        id: INSPECTOR_OVERLAY_ID, kind: "view", aria: { hidden: true },
        style: { position: "absolute", left: 0, top: 0, right: 0, bottom: 0, zIndex: 2_000_000_000, pointerEvents: "none" },
        children,
      };
    const root = tree.document.root;
    const decorated: NativeNode = { ...root, children: [...root.children, container] };
    tree.document.root = decorated;
    tree.nodes.set(root.id, decorated);
    const register = (node: NativeNode) => { tree.nodes.set(node.id, node); node.children.forEach(register); };
    register(container);
    if (state.picking) tree.handlers.set(INSPECTOR_CAPTURE_ID, { onClick: () => inspector.commitPick() });
  }

  function reveal(key: string): void {
    for (const ancestor of ancestorKeys(state.index, key) ?? []) state.expanded.add(ancestor);
  }

  function logEvent(event: NativeEvent): void {
    if (QUIET_EVENTS.has(event.type)) return;
    const id = "id" in event && typeof event.id === "string" ? event.id : undefined;
    if (id !== undefined && isInspectorId(id)) {
      if (event.type === "pointerMove" && id === INSPECTOR_CAPTURE_ID && state.picking) {
        const origin = overlayOrigin();
        inspector.hoverAt(origin.x + event.x, origin.y + event.y);
        // Scrolling and animation move nodes: re-read the boxes now and then while picking.
        if (Date.now() - boxesRead > 300) void refreshBoxes();
      } else if (event.type === "pointerLeave" && state.picking && state.pickHover !== undefined) {
        state.pickHover = undefined;
        updateHighlight();
      }
      return;
    }
    state.events.push({ seq: ++state.eventsTotal, time: Date.now(), type: event.type, ...(id !== undefined ? { id } : {}), detail: eventDetail(event) });
    if (state.events.length > eventLimit) state.events.splice(0, state.events.length - eventLimit);
    renderWindow();
  }

  /** The host node whose style the details panel edits: the selected one, or a component's first. */
  function styleTarget(): InspectorViewModel["style"] {
    const id = selectedNode()?.id;
    const node = id === undefined ? undefined : state.index.get(`h:${id}`)?.node.node;
    if (id === undefined || !node) return undefined;
    const detail = state.detail?.id === id ? state.detail.boxes[id]?.detail : undefined;
    const authored = authoredStyle(state.index, id);
    return {
      id, node, edits: state.edits.get(id) ?? {}, ...(authored ? { authored } : {}), ...(detail ? { detail } : {}),
      ...(state.editError !== undefined ? { error: state.editError } : {}), ...(state.copied ? { copied: state.copied } : {}),
    };
  }

  const view = () => InspectorView({
    title: "Tarve Inspector",
    ...(state.tree ? { tree: state.tree } : {}),
    expanded: state.expanded,
    ...(selectedNode() ? { selected: selectedNode()! } : {}),
    renders: tracer.renders,
    picking: state.picking,
    commits: state.commits,
    ...(state.layout ? { layout: state.layout } : {}),
    ...(styleTarget() ? { style: styleTarget()! } : {}),
    edited: state.edits,
    overlays: state.overlays,
    events: state.events,
    eventsTotal: state.eventsTotal,
    onPick: () => inspector.setPicking(!state.picking),
    onSelect: key => inspector.select(key),
    onToggle: key => inspector.toggle(key),
    onHoverRow: id => { state.rowHover = id; updateHighlight(); },
    onExpandAll: () => { if (state.tree) state.expanded = expandToDepth(state.tree, Infinity); },
    onCollapseAll: () => { if (state.tree) state.expanded = expandToDepth(state.tree, 1); },
    onClearEvents: () => { state.events = []; },
    onEditStyle: (id, key, text) => { inspector.editStyle(id, key, text); },
    onRevertStyle: (id, key) => inspector.revertStyle(id, key),
    onRevertAll: () => inspector.revertAll(),
    onCopyStyle: id => { inspector.copyStyle(id); },
    onToggleOverlay: name => inspector.setOverlay(name, !state.overlays[name]),
  });

  /** After a style edit: the app renders it, then the selected node's boxes are read again. */
  function renderEdit(): void {
    state.copied = undefined;
    measureNext = true;
    renderApp();
    renderWindow();
  }

  const unsubscribe = app.onEvent(logEvent);

  const inspector: Inspector = {
    state,
    tracer,
    get window() { return window; },
    compile<T>(compile: () => T): T {
      lastCounted = !quiet;
      quiet = false;
      return tracer.trace(compile, lastCounted);
    },
    decorate(tree: CompiledTree, viewport: { width: number; height: number }): void {
      // The tree shows what the app rendered; the app window gets it with the style edits.
      state.tree = buildInspectorTree(tree.document.root, tracer.frames, isInspectorId);
      state.index = indexTree(state.tree);
      if (!expandedOnce) { state.expanded = expandToDepth(state.tree, 8); expandedOnce = true; }
      if (state.selected !== undefined && !state.index.has(state.selected)) state.selected = undefined;
      // Called right after the app's own compile: the theme compiled last is the app's.
      applyStyleEdits(tree, state.edits, renderedTheme, viewport);
      appRoot = tree.document.root;
      appNodes = tree.nodes;
      state.commits++;
      overlay(tree);
      renderWindow();
      // The app changed (or a style edit did): the highlighted or selected node may have moved.
      if ((lastCounted || measureNext) && (state.highlight !== undefined || state.selected !== undefined)) {
        queueMicrotask(() => { readLayout(); void refreshBoxes(); void refreshDetail(); });
      }
      measureNext = false;
    },
    open(): AppHandle | undefined {
      if (window || disposed) return window;
      try {
        window = app.openWindow(view, { id: INSPECTOR_WINDOW_ID, dev: false });
      } catch (error) {
        console.error("[tarve] inspector window failed to open", error);
        return undefined;
      }
      void window.closed.then(() => { window = undefined; });
      return window;
    },
    select(key: string | undefined): void {
      state.selected = key !== undefined && state.index.has(key) ? key : undefined;
      if (state.selected !== undefined) reveal(state.selected);
      state.editError = undefined;
      state.copied = undefined;
      readLayout();
      updateHighlight();
      renderWindow();
      void refreshBoxes();
      void refreshDetail();
    },
    toggle(key: string): void {
      if (state.expanded.has(key)) state.expanded.delete(key); else state.expanded.add(key);
      renderWindow();
    },
    setPicking(on: boolean): void {
      if (state.picking === on) return;
      state.picking = on;
      state.pickHover = undefined;
      state.highlight = undefined;
      renderApp();
      renderWindow();
      if (on) void refreshBoxes();
    },
    hoverAt(x: number, y: number): string | undefined {
      if (!appRoot) return undefined;
      const id = hitTest(appRoot, state.boxes, x, y, isInspectorId);
      if (id !== state.pickHover) {
        state.pickHover = id;
        updateHighlight();
      }
      return id;
    },
    commitPick(): void {
      const id = state.pickHover;
      // The app re-renders after this click handler: that render is the inspector's own.
      quiet = true;
      state.picking = false;
      state.pickHover = undefined;
      if (id !== undefined) inspector.select(`h:${id}`);
      else { state.highlight = undefined; renderWindow(); }
    },
    refreshBoxes,
    refreshDetail,
    editStyle(id: string, key: string, text: string): boolean {
      const name = key.trim();
      const value = parseStyleValue(text);
      const error = styleEditError(name, value);
      state.editError = error;
      if (error !== undefined) { renderWindow(); return false; }
      // Removing a property the app never set is no edit.
      if (value === undefined && !(name in (state.index.get(`h:${id}`)?.node.node?.style ?? {}))) {
        inspector.revertStyle(id, name);
        return true;
      }
      state.edits.set(id, { ...state.edits.get(id), [name]: value });
      renderEdit();
      return true;
    },
    revertStyle(id: string, key?: string): void {
      const edits = state.edits.get(id);
      if (!edits) return;
      const rest = { ...edits };
      if (key !== undefined) delete rest[key];
      if (key !== undefined && Object.keys(rest).length) state.edits.set(id, rest); else state.edits.delete(id);
      renderEdit();
    },
    revertAll(): void {
      if (!state.edits.size) return;
      state.edits.clear();
      renderEdit();
    },
    copyStyle(id: string): string {
      const code = styleCode(authoredStyle(state.index, id)?.style, state.edits.get(id) ?? {}, rightToLeft(id));
      const copied: NonNullable<InspectorState["copied"]> = { code };
      state.copied = copied;
      renderWindow();
      app.clipboard.writeText(code).catch((error: unknown) => {
        copied.error = error instanceof Error ? error.message : String(error);
        renderWindow();
      });
      return code;
    },
    setOverlay(name: keyof OverlayToggles, on: boolean): void {
      state.overlays = { ...state.overlays, [name]: on };
      redrawOverlay();
      renderWindow();
    },
    dispose(): void {
      disposed = true;
      unsubscribe();
      if (windowTimer) clearTimeout(windowTimer);
      window?.close();
    },
  };

  if (options.autoOpen !== false) {
    void app.ready.then(() => { inspector.open(); void refreshBoxes(); }, () => {});
  }
  void app.closed.then(() => inspector.dispose());
  return inspector;
}
