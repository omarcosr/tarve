// <MapView>: a slippy map of the app's tile source. Tiles are `Image` nodes the runtime fetches
// (with the system's proxy and certificates, through its disk cache), one layer per zoom level
// moved by a transform signal: a frame of a pan or zoom sets a few styles and renders nothing,
// and the tree renders only when the tiles needed change. A new level fades in over the last.
import {
  Image, Link, Pressable, Svg, Text, View, batch, component, expose, onCleanup, onMount, signal, theme, viewport,
  type AppHandle, type ElementPointerEvent, type ElementWheelEvent, type ImageErrorEvent, type RefProp,
  type Signal, type Style, type Transform, type TypeAheadEvent, type VNode,
} from "@tarve/core";
import { jsx, type Child } from "@tarve/core/jsx-runtime";
import { Camera, type FrameClock, type View as CameraView } from "./camera";
import { collectOverlays, shapeNodes, type MarkerProps, type Overlay } from "./overlays";
import { fitBounds, project, toBounds, toLatLng, type LatLng, type LatLngBounds, type LatLngBoundsInput, type LatLngInput, type Point } from "./projection";
import { assertSupported, installedApp } from "./registry";
import { inRange, tileRange, tileZoomFor, validateSource, visibleTiles, type Tile, type TileRange, type TileSource } from "./tiles";

export interface MapViewState {
  center: LatLng;
  zoom: number;
  /** What the view shows. */
  bounds: LatLngBounds;
}

export interface MapClickEvent {
  position: LatLng;
  /** In the map, px. */
  x: number;
  y: number;
}

export interface TileEvent {
  url: string;
  z: number;
  /** The column wrapped into the world (0 to 2^z - 1). */
  x: number;
  y: number;
}

export interface TileErrorEvent extends TileEvent {
  message: string;
}

export interface MoveOptions {
  /** Ease there (the default); `false` jumps. Under reduced motion every move jumps. */
  animate?: boolean;
  /** ms */
  duration?: number;
}

/** What a MapView's `ref` gets. */
export interface MapController {
  readonly view: MapViewState;
  setView(view: { center?: LatLngInput; zoom?: number }, options?: MoveOptions): void;
  /** Moves the content by `x`, `y` px (positive: the map moves right and down). */
  panBy(x: number, y: number, options?: MoveOptions): void;
  zoomIn(levels?: number, options?: MoveOptions): void;
  zoomOut(levels?: number, options?: MoveOptions): void;
  /** Shows `bounds` whole, `padding` px inside each edge (24 by default). */
  fitBounds(bounds: LatLngBoundsInput, options?: MoveOptions & { padding?: number; maxZoom?: number }): void;
  /** Px from the map's top-left of a position, and back. */
  project(position: LatLngInput): Point;
  unproject(point: Point): LatLng;
  /** Asks again for the tiles that failed (done by itself when the system goes back online). */
  reloadFailedTiles(): void;
}

export interface MapViewProps {
  /** The tile source: its URL template and attribution, which the map always shows. */
  tiles: TileSource;
  /** Where the map starts; a later different value moves it there. */
  center?: LatLngInput;
  zoom?: number;
  /** Starts showing these bounds whole (instead of `center` and `zoom`). */
  bounds?: LatLngBoundsInput;
  /**
   * The map's zoom range: 0 to the source's `maxZoom` by default. Past the source's own, its tiles
   * scale; it zooms out at most one level below the source's `minZoom`.
   */
  minZoom?: number;
  maxZoom?: number;
  /** Its accessible name ("Map" by default). */
  label?: string;
  /** Zoom in and out buttons (default true). */
  controls?: boolean;
  /**
   * After a move made with the keyboard or the zoom buttons, screen readers hear the new view:
   * `true` (the default) says the zoom and centre, a function says what it returns, `false` nothing.
   */
  announce?: boolean | ((view: MapViewState) => string);
  /** The view after each move ends (a drag, a fling, a zoom, an animation) and after the map's size changed. */
  onViewChange?: (view: MapViewState) => void;
  /** Each frame while the view moves. */
  onMove?: (view: MapViewState) => void;
  /** A press and release on the map that did not drag it (not on a marker, a control or the attribution). */
  onClick?: (event: MapClickEvent) => void;
  /** A tile showed for the first time (from the network or the disk cache). */
  onTileLoad?: (event: TileEvent) => void;
  onTileError?: (event: TileErrorEvent) => void;
  /** The map's box; it fills its parent (`flex: 1`) by default. */
  style?: Style;
  /** Shown where no tile has loaded yet. */
  background?: string;
  id?: string;
  ref?: RefProp<MapController>;
  /** The app (or `openWindow` window) the map is in; the one the plugin is installed in by default. */
  app?: AppHandle;
  /** Marker, Polyline, Polygon and Circle. */
  children?: Child;
}

interface PinchEvent { phase: "start" | "move" | "end"; scale: number; x: number; y: number }

/** Wheel px per zoom level: a mouse notch (100 px) zooms most of a level. */
const WHEEL_PX_PER_LEVEL = 120;
/** A press becomes a drag past this many px (a finger wobbles more). */
const DRAG_SLOP: Record<string, number> = { mouse: 4, pen: 4, touch: 8 };
const KEY_PAN = 80;
const FADE_MS = 180;
/** Past this many px from its origin a layer places its tiles again (keeps native's f32 positions exact). */
const REANCHOR_PX = 50_000;
/** Layers anchor on multiples of this many px, so where their tiles sit follows the view, not the way the camera came to it. */
const ANCHOR_GRID_PX = 16_384;
/** Levels kept under the current one while its tiles load. */
const BACKDROP_LEVELS = 2;

interface TileState {
  tile: Tile;
  left: number;
  top: number;
  opacity: Signal<number>;
  loaded: boolean;
  faded: boolean;
  failed: boolean;
  /** Left out of one render, so the runtime forgets its failure and asks for it again. */
  retrying: boolean;
}

interface Level {
  z: number;
  /** The map zoom its tiles show at their own size. */
  levelZoom: number;
  origin: Point;
  tiles: Map<string, TileState>;
  transform: Signal<Transform>;
}

let maps = 0;

function frameClock(app: () => AppHandle): FrameClock {
  return {
    request: callback => app().requestAnimationFrame(callback),
    cancel: handle => app().cancelAnimationFrame(handle),
  };
}

function tileEvent(tile: Tile): TileEvent {
  const count = 2 ** tile.z;
  return { url: tile.url, z: tile.z, x: ((tile.x % count) + count) % count, y: tile.y };
}

function describeView(view: MapViewState): string {
  const lat = `${Math.abs(view.center.lat).toFixed(4)}° ${view.center.lat >= 0 ? "N" : "S"}`;
  const lng = `${Math.abs(view.center.lng).toFixed(4)}° ${view.center.lng >= 0 ? "E" : "W"}`;
  return `Zoom ${Math.round(view.zoom * 10) / 10}, centre ${lat}, ${lng}`;
}

const PIN_NODES = [
  ["path", { d: "M12 1C7 1 3 5 3 10c0 7 9 13 9 13s9-6 9-13c0-5-4-9-9-9z", fill: "currentColor", stroke: "#ffffff", strokeWidth: 1.5 }],
  ["circle", { cx: 12, cy: 10, r: 3.2, fill: "#ffffff", stroke: "none" }],
] as const;

/**
 * An interactive slippy map: drag or fling it, zoom with the wheel, a trackpad, a pinch, a double
 * click, the buttons or the keyboard (focus it, then the arrows pan, Shift+arrows pan further, + and
 * - zoom). Its tile source's attribution always shows. Markers and shapes are its children.
 */
export const MapView = component((initial: MapViewProps) => {
  const id = initial.id ?? `tarve-map-${++maps}`;
  let props = initial;
  const app = (): AppHandle => props.app ?? installedApp();
  assertSupported();
  validateSource(props.tiles);
  app();
  const sourceOffset = (): number => Math.log2((props.tiles.tileSize ?? 256) / 256);
  // Below the source's coarsest level its tiles scale down, 4 times as many per level: one level at most.
  const minZoom = (): number => Math.max(props.minZoom ?? 0, (props.tiles.minZoom ?? 0) + sourceOffset() - 1);
  const maxZoom = (): number => props.maxZoom ?? (props.tiles.maxZoom ?? 19) + sourceOffset();

  const camera = new Camera(
    { center: toLatLng(props.center ?? [0, 0]), zoom: props.zoom ?? 2 },
    { minZoom: minZoom(), maxZoom: maxZoom(), clock: frameClock(app), reducedMotion: () => viewport().reducedMotion, onChange: moving => apply(moving) },
  );
  let pendingBounds: { bounds: LatLngBounds; padding: number; maxZoom?: number; move?: MoveOptions } | undefined =
    props.bounds ? { bounds: toBounds(props.bounds), padding: 24 } : undefined;
  let lastCenter: LatLng | undefined = props.center === undefined ? undefined : toLatLng(props.center);
  let lastZoom = props.zoom;
  let settledKey = "";
  let announcePending = false;
  let applying = false;
  let rendering = false;
  let disposed = false;

  const levels = new Map<number, Level>();
  let current: Level | undefined;
  /** The tiles the last render drew, by key: a tile dropped and taken back before the next keeps its node, so its state. */
  let drawnTiles = new Map<string, TileState>();
  let retina = props.tiles.retina === true;
  let overlays: Overlay[] = [];
  const markerPan = signal<Transform>({ x: 0, y: 0 });
  const markerSignals = new Map<string, Signal<Transform>>();
  let markerOrigin: Point = { x: 0, y: 0 };
  let markerZoom = Number.NaN;
  const shapeTransform = signal<Transform>({ x: 0, y: 0, scale: 1, originX: 0, originY: 0 });
  /** Where the shapes were drawn: at which zoom, from which origin (world px), over which region (px from it). */
  let shapes: { zoom: number; origin: Point; region: [number, number, number, number] } | undefined;

  let press: { x: number; y: number; slop: number; dragging: boolean } | undefined;
  let pressOnOverlay = false;
  let pendingMove: Point | undefined;
  let moveFrame: number | undefined;
  let typed = "";

  function update(): void {
    if (!rendering && !disposed) app().update();
  }

  function state(): MapViewState {
    const sw = camera.toLatLng({ x: 0, y: camera.height });
    const ne = camera.toLatLng({ x: camera.width, y: 0 });
    return { center: camera.center, zoom: camera.zoom, bounds: { south: sw.lat, west: sw.lng, north: ne.lat, east: ne.lng } };
  }

  function newLevel(z: number): Level {
    const levelZoom = z + sourceOffset();
    const center = camera.centerAt(levelZoom);
    return { z, levelZoom, origin: anchor(center), tiles: new Map(), transform: signal<Transform>({ x: 0, y: 0 }) };
  }

  function anchor(center: Point): Point {
    return { x: Math.round(center.x / ANCHOR_GRID_PX) * ANCHOR_GRID_PX, y: Math.round(center.y / ANCHOR_GRID_PX) * ANCHOR_GRID_PX };
  }

  function placeTile(level: Level, tile: Tile, from?: TileState): TileState {
    const size = props.tiles.tileSize ?? 256;
    return {
      tile,
      left: tile.x * size - level.origin.x,
      top: tile.y * size - level.origin.y,
      opacity: from?.opacity ?? signal(0),
      loaded: from?.loaded ?? false,
      faded: from?.faded ?? false,
      failed: from?.failed ?? false,
      retrying: false,
    };
  }

  /** The transform that shows `level` (laid out in px from its origin) as the camera sees it now. */
  function levelTransform(level: Level): Transform {
    const scale = 2 ** (camera.zoom - level.levelZoom);
    const center = camera.centerAt(level.levelZoom);
    return {
      x: camera.width / 2 - (center.x - level.origin.x) * scale,
      y: camera.height / 2 - (center.y - level.origin.y) * scale,
      scale,
      originX: 0,
      originY: 0,
    };
  }

  /** The tiles of `level` in the view (grown by `margin` tiles). */
  function viewRange(level: Level, margin: number): TileRange {
    const scale = 2 ** (camera.zoom - level.levelZoom);
    return tileRange(props.tiles, level.z, camera.centerAt(level.levelZoom), camera.width, camera.height, scale, margin);
  }

  /** Brings the layers up to the view; true when the tree must render (tiles came or went). */
  function syncTiles(): boolean {
    if (!camera.width || !camera.height) return false;
    let structural = false;
    const z = tileZoomFor(camera.zoom - sourceOffset(), props.tiles);
    if (current?.z !== z) {
      const next = levels.get(z) ?? newLevel(z);
      levels.delete(z);
      // The newest levels stay under it while it loads (Map order: oldest first).
      const older = [...levels.keys()];
      for (const old of older.slice(0, Math.max(0, older.length - BACKDROP_LEVELS))) levels.delete(old);
      levels.set(z, next);
      current = next;
      structural = true;
    }
    for (const level of levels.values()) {
      const center = camera.centerAt(level.levelZoom);
      if (Math.abs(center.x - level.origin.x) > REANCHOR_PX || Math.abs(center.y - level.origin.y) > REANCHOR_PX) {
        level.origin = anchor(center);
        for (const [key, tile] of level.tiles) level.tiles.set(key, placeTile(level, tile.tile, tile));
        structural = true;
      }
      if (level !== current) {
        // A level under the current one only loses the tiles that left the view: its work is
        // the tiles it holds, however many of its own a zoomed-out view would cover.
        const range = viewRange(level, 0);
        for (const [key, tile] of level.tiles) {
          if (inRange(range, tile.tile)) continue;
          level.tiles.delete(key);
          structural = true;
        }
        if (!level.tiles.size) {
          levels.delete(level.z);
          structural = true;
        }
        continue;
      }
      const wanted = visibleTiles(props.tiles, level.z, center, camera.width, camera.height, 2 ** (camera.zoom - level.levelZoom), 1, retina);
      const keys = new Set(wanted.map(tile => tile.key));
      for (const key of level.tiles.keys()) {
        if (keys.has(key)) continue;
        level.tiles.delete(key);
        structural = true;
      }
      for (const tile of wanted) {
        if (level.tiles.has(tile.key)) continue;
        const shown = drawnTiles.get(tile.key);
        level.tiles.set(tile.key, placeTile(level, tile, shown?.tile.url === tile.url ? shown : undefined));
        structural = true;
      }
    }
    return structural;
  }

  /**
   * The levels under the current one go once each of its tiles in view has faded in or failed
   * (the map's background shows where one failed, until it is asked for again). A tile in view
   * is painted, so it loads or fails within the runtime's request timeout.
   */
  function pruneCovered(): boolean {
    if (!current || levels.size < 2) return false;
    const range = viewRange(current, 0);
    for (const tile of current.tiles.values()) if (!tile.faded && !tile.failed && inRange(range, tile.tile)) return false;
    for (const z of [...levels.keys()]) if (z !== current.z) levels.delete(z);
    return true;
  }

  function markerSignal(key: string): Signal<Transform> {
    let transform = markerSignals.get(key);
    if (!transform) markerSignals.set(key, transform = signal<Transform>({ x: 0, y: 0 }));
    return transform;
  }

  function markerTransform(marker: MarkerProps): Transform {
    const world = project(toLatLng(marker.position), markerZoom);
    const [ax, ay] = marker.anchor ?? [0.5, 1];
    return { x: world.x - markerOrigin.x, y: world.y - markerOrigin.y, xPercent: -ax * 100, yPercent: -ay * 100 };
  }

  /** Markers move with the map; each is placed again only when the zoom changed. */
  function placeMarkers(): void {
    if (markerZoom !== camera.zoom) {
      markerZoom = camera.zoom;
      const center = camera.centerAt(markerZoom);
      markerOrigin = { x: Math.round(center.x), y: Math.round(center.y) };
      for (const overlay of overlays) if (overlay.kind === "marker") markerSignal(overlay.key).value = markerTransform(overlay.props);
    }
    const center = camera.centerAt(camera.zoom);
    markerPan.value = { x: camera.width / 2 - (center.x - markerOrigin.x), y: camera.height / 2 - (center.y - markerOrigin.y) };
  }

  function shapesTransform(): Transform {
    const drawn = shapes!;
    const scale = 2 ** (camera.zoom - drawn.zoom);
    const center = camera.centerAt(drawn.zoom);
    return { x: camera.width / 2 - (center.x - drawn.origin.x) * scale, y: camera.height / 2 - (center.y - drawn.origin.y) * scale, scale, originX: 0, originY: 0 };
  }

  /** The shapes are drawn again at the new zoom once the view settles, or when it left their region. */
  function shapesStale(moving: boolean): boolean {
    if (!overlays.some(overlay => overlay.kind !== "marker")) return false;
    if (!shapes) return true;
    if (!moving && shapes.zoom !== camera.zoom) return true;
    const scale = 2 ** (camera.zoom - shapes.zoom);
    const center = camera.centerAt(shapes.zoom);
    const halfW = camera.width / 2 / scale;
    const halfH = camera.height / 2 / scale;
    const [rx, ry, rw, rh] = shapes.region;
    const x = center.x - shapes.origin.x;
    const y = center.y - shapes.origin.y;
    return x - halfW < rx || y - halfH < ry || x + halfW > rx + rw || y + halfH > ry + rh;
  }

  function apply(moving: boolean): void {
    if (applying || disposed) return;
    applying = true;
    try {
      let structural = syncTiles();
      // A move can take the tiles still loading out of the view.
      if (pruneCovered()) structural = true;
      batch(() => {
        for (const level of levels.values()) level.transform.value = levelTransform(level);
        placeMarkers();
        if (shapes) shapeTransform.value = shapesTransform();
      });
      if (shapesStale(moving)) structural = true;
      if (structural) update();
      const view = state();
      if (moving) props.onMove?.(view);
      else settle(view);
    } finally {
      applying = false;
    }
  }

  /** A move ended: the app hears the view once per view, screen readers when the keyboard or a button moved it. */
  function settle(view: MapViewState): void {
    if (!camera.width) return;
    const key = `${view.center.lat}|${view.center.lng}|${view.zoom}|${camera.width}|${camera.height}`;
    if (key === settledKey) return;
    settledKey = key;
    props.onViewChange?.(view);
    if (!announcePending) return;
    announcePending = false;
    const announce = props.announce ?? true;
    if (announce !== false) app().announce(typeof announce === "function" ? announce(view) : describeView(view));
  }

  function moveTo(target: Partial<CameraView>, options?: MoveOptions): void {
    if (options?.animate === false) camera.setView(target);
    else camera.flyTo(target, options?.duration);
  }

  function zoomStep(levels: number, options?: MoveOptions): void {
    camera.zoomTo(camera.zoom + levels, { x: camera.width / 2, y: camera.height / 2 }, options?.animate === false ? 0 : options?.duration);
  }

  function fit(bounds: LatLngBounds, padding: number, max: number | undefined, options?: MoveOptions): void {
    moveTo(fitBounds(bounds, camera.width, camera.height, padding, minZoom(), Math.min(maxZoom(), max ?? Infinity)), options);
  }

  function reloadFailedTiles(): void {
    let any = false;
    for (const level of levels.values()) {
      for (const tile of level.tiles.values()) {
        if (!tile.failed) continue;
        tile.retrying = true;
        any = true;
      }
    }
    if (!any) return;
    update();
    // Rendered once without them, they come back as new nodes: the runtime asks for them anew.
    app().requestAnimationFrame(() => {
      for (const level of levels.values()) {
        for (const tile of level.tiles.values()) {
          if (!tile.retrying) continue;
          tile.retrying = false;
          tile.failed = false;
        }
      }
      update();
    });
  }

  const controller: MapController = {
    get view() { return state(); },
    setView(view, options) {
      const target: Partial<CameraView> = {};
      if (view.center !== undefined) target.center = toLatLng(view.center);
      if (view.zoom !== undefined) target.zoom = view.zoom;
      moveTo(target, options);
    },
    panBy(x, y, options) {
      if (options?.animate === false) {
        camera.stop();
        camera.panBy(x, y);
        apply(false);
      } else {
        camera.panByAnimated(x, y, options?.duration);
      }
    },
    zoomIn(levels = 1, options) { zoomStep(levels, options); },
    zoomOut(levels = 1, options) { zoomStep(-levels, options); },
    fitBounds(bounds, options = {}) {
      const box = toBounds(bounds);
      const padding = options.padding ?? 24;
      if (!camera.width) pendingBounds = { bounds: box, padding, maxZoom: options.maxZoom, move: options };
      else fit(box, padding, options.maxZoom, options);
    },
    project: position => camera.toScreen(toLatLng(position)),
    unproject: point => camera.toLatLng(point),
    reloadFailedTiles,
  };
  expose(initial.ref, controller);

  // Input ------------------------------------------------------------------------------------

  function flushMove(time: number): void {
    moveFrame = undefined;
    const move = pendingMove;
    pendingMove = undefined;
    if (move) camera.moveDrag(move.x, move.y, time);
  }

  function dropPendingMove(): void {
    if (moveFrame !== undefined) app().cancelAnimationFrame(moveFrame);
    moveFrame = undefined;
    pendingMove = undefined;
  }

  function onPointerDown(event: ElementPointerEvent): void {
    // A marker, a control or the attribution took this press (their handlers run first).
    if (pressOnOverlay) {
      pressOnOverlay = false;
      press = undefined;
      return;
    }
    if (event.button !== 0) return;
    camera.stop();
    press = { x: event.x, y: event.y, slop: DRAG_SLOP[event.pointerType] ?? 4, dragging: false };
  }

  function onPointerMove(point: Point): void {
    if (!press) return;
    if (!press.dragging) {
      if (Math.hypot(point.x - press.x, point.y - press.y) < press.slop) return;
      press.dragging = true;
      app().capturePointer(id);
      camera.beginDrag(press.x, press.y, performance.now());
    }
    // Moves come faster than frames: the last one of a frame moves the map.
    pendingMove = point;
    moveFrame ??= app().requestAnimationFrame(flushMove);
  }

  function onPointerUp(event: ElementPointerEvent): void {
    const ended = press;
    press = undefined;
    pressOnOverlay = false;
    if (!ended) return;
    if (!ended.dragging) {
      props.onClick?.({ position: camera.toLatLng({ x: event.x, y: event.y }), x: event.x, y: event.y });
      return;
    }
    const last = pendingMove ?? { x: event.x, y: event.y };
    dropPendingMove();
    camera.moveDrag(last.x, last.y, performance.now());
    app().capturePointer(null);
    camera.endDrag(performance.now());
  }

  function onPointerCancel(): void {
    const ended = press;
    press = undefined;
    pressOnOverlay = false;
    dropPendingMove();
    if (!ended?.dragging) return;
    app().capturePointer(null);
    camera.cancelDrag();
  }

  /** The wheel and a trackpad's vertical scroll (or its pinch, Ctrl+wheel) zoom at the pointer; sideways scroll pans. */
  function onWheel(event: ElementWheelEvent): void {
    event.preventDefault();
    if (event.deltaY) camera.zoomBy(-event.deltaY / WHEEL_PX_PER_LEVEL, { x: event.x, y: event.y });
    else if (event.deltaX) {
      camera.panBy(-event.deltaX, 0);
      apply(false);
    }
  }

  function onDoubleClick(event: ElementPointerEvent): void {
    if (event.button !== 0) return;
    const target = event.shiftKey ? Math.ceil(camera.zoom) - 1 : Math.floor(camera.zoom) + 1;
    camera.zoomTo(target, { x: event.x, y: event.y });
  }

  function onPinch(event: PinchEvent): void {
    if (event.phase === "start") {
      if (press?.dragging) app().capturePointer(null);
      press = undefined;
      dropPendingMove();
      camera.beginPinch(event.x, event.y);
    } else if (event.phase === "move") {
      camera.movePinch(event.scale, event.x, event.y);
    } else {
      camera.endPinch();
    }
  }

  function onKeyDown(key: string): void {
    const shifted = key.startsWith("Shift");
    const name = shifted ? key.slice("Shift".length) : key;
    const step = shifted ? Math.max(KEY_PAN, Math.min(camera.width, camera.height) / 2) : KEY_PAN;
    const pans: Record<string, Point> = { ArrowLeft: { x: step, y: 0 }, ArrowRight: { x: -step, y: 0 }, ArrowUp: { x: 0, y: step }, ArrowDown: { x: 0, y: -step } };
    const pan = pans[name];
    if (!pan) return;
    announcePending = true;
    camera.panByAnimated(pan.x, pan.y);
  }

  /**
   * `+` (or `=`) zooms in and `-` out. Characters typed in quick succession arrive as one growing
   * string: only the new end counts.
   */
  function onTypeAhead(event: TypeAheadEvent): void {
    if (event.target !== id) return;
    const continued = event.query.length > typed.length && event.query.startsWith(typed);
    const fresh = continued ? event.query.slice(typed.length) : event.query;
    typed = event.query;
    let levels = 0;
    for (const character of fresh) {
      if (character === "+" || character === "=") levels++;
      else if (character === "-" || character === "_") levels--;
    }
    if (!levels) return;
    announcePending = true;
    camera.zoomBy(levels, { x: camera.width / 2, y: camera.height / 2 });
  }

  function onSize(size: { width: number; height: number }): void {
    const first = !camera.width;
    const fitting = pendingBounds && size.width && size.height ? pendingBounds : undefined;
    if (fitting) {
      pendingBounds = undefined;
      camera.width = size.width;
      camera.height = size.height;
      fit(fitting.bounds, fitting.padding, fitting.maxZoom, first ? { animate: false } : fitting.move);
    }
    camera.resize(size.width, size.height);
    if (first) apply(camera.moving);
  }

  onMount(() => {
    const stopWatching = app().onNetworkChange(status => {
      if (status.supported && status.online) reloadFailedTiles();
    });
    if (props.tiles.retina === "auto" || (props.tiles.retina === undefined && props.tiles.url.includes("{r}"))) {
      void app().inspect().then(snapshot => {
        const dense = snapshot.scale >= 1.5;
        if (dense === retina || disposed) return;
        retina = dense;
        levels.clear();
        current = undefined;
        apply(camera.moving);
      }, () => {});
    }
    return stopWatching;
  });
  onCleanup(() => {
    disposed = true;
    camera.stop();
    dropPendingMove();
  });

  // Render -----------------------------------------------------------------------------------

  function tileNode(level: Level, state: TileState): VNode | null {
    if (state.retrying) return null;
    const { tile } = state;
    const size = props.tiles.tileSize ?? 256;
    return jsx(Image, {
      id: `${id}-tile-${tile.z}-${tile.x}-${tile.y}`,
      src: tile.url,
      width: size,
      height: size,
      fit: "fill",
      style: {
        position: "absolute",
        left: state.left,
        top: state.top,
        radius: 0,
        placeholderBackground: "transparent",
        opacity: state.opacity,
        transition: { opacity: { duration: FADE_MS, easing: "linear" } },
      },
      onLoad: () => {
        state.loaded = true;
        state.failed = false;
        state.opacity.value = 1;
        props.onTileLoad?.(tileEvent(tile));
        // No transition runs under reduced motion: it shows at once.
        if (viewport().reducedMotion) {
          state.faded = true;
          if (level === current && pruneCovered()) update();
        }
      },
      onTransitionEnd: () => {
        if (!state.loaded) return;
        state.faded = true;
        if (level === current && pruneCovered()) update();
      },
      onError: (event: ImageErrorEvent) => {
        state.failed = true;
        props.onTileError?.({ ...tileEvent(tile), message: event.message });
        if (level === current && pruneCovered()) update();
      },
    }, tile.key);
  }

  function levelNode(level: Level, shown: Map<string, TileState>): VNode {
    const tiles: (VNode | null)[] = [];
    for (const tile of level.tiles.values()) {
      const node = tileNode(level, tile);
      tiles.push(node);
      if (node) shown.set(tile.tile.key, tile);
    }
    return jsx(View, {
      id: `${id}-level-${level.z}`,
      inert: true,
      style: { position: "absolute", left: 0, top: 0, right: 0, bottom: 0, transform: level.transform },
      children: tiles,
    }, `level-${level.z}`);
  }

  function shapesNode(): VNode | null {
    const drawn = overlays.filter(overlay => overlay.kind !== "marker");
    if (!drawn.length || !camera.width) {
      shapes = undefined;
      return null;
    }
    const zoom = camera.zoom;
    const center = camera.centerAt(zoom);
    const origin = { x: Math.round(center.x), y: Math.round(center.y) };
    // The view and as much again around it: a pan draws them again rarely.
    const region: [number, number, number, number] = [
      -Math.ceil(1.5 * camera.width), -Math.ceil(1.5 * camera.height), Math.ceil(3 * camera.width), Math.ceil(3 * camera.height),
    ];
    shapes = { zoom, origin, region };
    shapeTransform.value = shapesTransform();
    return jsx(View, {
      id: `${id}-shapes`,
      inert: true,
      style: { position: "absolute", left: 0, top: 0, width: 0, height: 0, transform: shapeTransform },
      children: jsx(Svg, {
        viewBox: region,
        width: region[2],
        height: region[3],
        fill: "none",
        stroke: "none",
        nodes: shapeNodes(drawn, zoom, origin, theme.colors.primary),
        style: { position: "absolute", left: region[0], top: region[1] },
      }),
    }, "shapes");
  }

  function markersNode(): VNode | null {
    const markers = overlays.filter((overlay): overlay is Extract<Overlay, { kind: "marker" }> => overlay.kind === "marker");
    for (const key of markerSignals.keys()) if (!markers.some(marker => marker.key === key)) markerSignals.delete(key);
    if (!markers.length) return null;
    return jsx(View, {
      id: `${id}-markers`,
      style: { position: "absolute", left: 0, top: 0, width: 0, height: 0, transform: markerPan },
      children: markers.map(marker => {
        const transform = markerSignal(marker.key);
        const { children, label, onPress } = marker.props;
        const content = children ?? jsx(Svg, {
          size: 32, viewBox: [0, 0, 24, 24], color: theme.colors.primary, fill: "none", stroke: "none", nodes: PIN_NODES,
        });
        return jsx(Pressable, {
          id: marker.props.id ?? `${id}-marker-${marker.key}`,
          focusable: true,
          role: onPress ? "button" : "img",
          "aria-label": label ?? (children ? undefined : "Marker"),
          onPointerDown: () => { pressOnOverlay = true; },
          onClick: () => onPress?.(),
          style: {
            position: "absolute", left: 0, top: 0, radius: 0, transform,
            focusVisible: { outlineWidth: 2, outlineColor: theme.colors.ring, outlineOffset: 1 },
          },
          children: content,
        }, marker.key);
      }),
    }, "markers");
  }

  function controlsNode(): VNode | null {
    if (props.controls === false) return null;
    const button = (label: string, text: string, levels: number, disabled: boolean): VNode => jsx(Pressable, {
      id: `${id}-${levels > 0 ? "zoom-in" : "zoom-out"}`,
      "aria-label": label,
      disabled,
      onPointerDown: () => { pressOnOverlay = true; },
      onClick: () => {
        announcePending = true;
        zoomStep(levels);
      },
      style: { width: 32, height: 32, align: "center", justify: "center", radius: 0, background: theme.colors.card, hover: { background: theme.colors.muted } },
      children: jsx(Text, { size: 18, weight: 600, children: text }),
    });
    return jsx(View, {
      id: `${id}-controls`,
      style: {
        position: "absolute", left: 10, top: 10, direction: "column", radius: 6, overflow: "hidden",
        borderWidth: 1, borderColor: theme.colors.border, boxShadow: { y: 1, blur: 4, color: "#0000002e" },
      },
      children: [
        button("Zoom in", "+", 1, camera.zoom >= maxZoom() - 1e-6),
        jsx(View, { style: { height: 1, background: theme.colors.border } }),
        button("Zoom out", "−", -1, camera.zoom <= minZoom() + 1e-6),
      ],
    }, "controls");
  }

  function attributionNode(): VNode {
    const attribution = typeof props.tiles.attribution === "string" ? { text: props.tiles.attribution } : props.tiles.attribution;
    return jsx(View, {
      id: `${id}-attribution`,
      onPointerDown: () => { pressOnOverlay = true; },
      style: { position: "absolute", right: 0, bottom: 0, padding: { top: 2, bottom: 2, left: 6, right: 6 }, background: "#ffffffd9", radius: { topLeft: 4 } },
      children: attribution.href
        ? jsx(Link, { href: attribution.href, style: { fontSize: 11, color: "#1f2937" }, children: attribution.text })
        : jsx(Text, { size: 11, color: "#1f2937", children: attribution.text }),
    }, "attribution");
  }

  return (next: MapViewProps): Child => {
    rendering = true;
    try {
      if (next.tiles !== props.tiles) {
        validateSource(next.tiles);
        if (next.tiles.url !== props.tiles.url || next.tiles.tileSize !== props.tiles.tileSize) {
          levels.clear();
          current = undefined;
        }
      }
      props = next;
      camera.minZoom = minZoom();
      camera.maxZoom = maxZoom();
      overlays = collectOverlays(next.children);
      // A prop moves the map when its value changes (a new array of the same position does not).
      const target: Partial<CameraView> = {};
      const center = next.center === undefined ? undefined : toLatLng(next.center);
      if (center && (center.lat !== lastCenter?.lat || center.lng !== lastCenter.lng)) target.center = center;
      if (next.zoom !== undefined && next.zoom !== lastZoom) target.zoom = next.zoom;
      lastCenter = center;
      lastZoom = next.zoom;
      if (target.center || target.zoom !== undefined) camera.flyTo(target);
      syncTiles();
      for (const level of levels.values()) level.transform.value = levelTransform(level);
      const layers: VNode[] = [];
      const shown = new Map<string, TileState>();
      // Older levels first: the current one paints over them.
      for (const level of levels.values()) if (level !== current) layers.push(levelNode(level, shown));
      if (current) layers.push(levelNode(current, shown));
      drawnTiles = shown;
      const drawn = shapesNode();
      markerZoom = Number.NaN;
      placeMarkers();
      return jsx(View, {
        id,
        focusable: true,
        role: "application",
        "aria-roledescription": "map",
        "aria-label": next.label ?? "Map",
        "aria-description": "Arrow keys move the map; plus and minus zoom.",
        onSize,
        onPointerDown,
        onPointerMove,
        onPointerUp,
        onPointerCancel,
        onWheel,
        onDoubleClick,
        onPinch,
        onKeyDown,
        onTypeAhead,
        style: {
          flex: 1,
          position: "relative",
          overflow: "hidden",
          background: next.background ?? "#e5e3df",
          userSelect: "none",
          focusVisible: { outlineWidth: 2, outlineColor: theme.colors.ring, outlineOffset: -2 },
          ...next.style,
        },
        children: [...layers, drawn, markersNode(), controlsNode(), attributionNode()],
      });
    } finally {
      rendering = false;
    }
  };
});
