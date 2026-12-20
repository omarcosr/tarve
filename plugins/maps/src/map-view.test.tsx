import { afterEach, describe, expect, test } from "bun:test";
import { Text, Window, createApp, createRef, type AppErrorEvent, type AppHandle, type NativeBridge } from "@tarve/core";
import type { NativeCommand, NativeEvent, NativeNode, NativePointerDetail, SceneDocument } from "@tarve/core/protocol";
import maps, { Circle, MapView, Marker, Polyline, project, type MapController, type MapViewProps, type MapViewState, type TileErrorEvent } from "./index";
import { MapsUnsupportedError, assertSupported } from "./registry";

/** A bridge that keeps the native tree as the app's commands build it. */
class TreeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  nodes = new Map<string, NativeNode>();
  kids = new Map<string, string[]>();
  root = "";
  private listener?: (event: NativeEvent) => void;
  constructor(private readonly initial: NativeEvent[] = []) {}
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    this.root = document.root.id;
    this.index(document.root);
    for (const event of this.initial) onEvent(event);
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if (command.type === "update") {
      this.nodes.clear();
      this.kids.clear();
      this.root = command.root.id;
      this.index(command.root);
    } else if (command.type === "patch") {
      for (const node of command.nodes) this.patch(node);
    } else if (command.type === "mutate") {
      for (const mutation of command.mutations) {
        if (mutation.type === "create") this.index(mutation.node);
        else if (mutation.type === "patch") this.patch(mutation.node);
        else if (mutation.type === "children") this.kids.set(mutation.id, [...mutation.children]);
        else this.forget(mutation.id);
      }
    } else if (command.type === "setNodes") {
      for (const set of command.nodes) {
        const node = this.nodes.get(set.id);
        if (!node) continue;
        this.nodes.set(set.id, { ...node, ...(set.text !== undefined ? { text: set.text } : {}), style: { ...node.style, ...set.style } });
      }
    }
  }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
  private index(node: NativeNode): void {
    this.nodes.set(node.id, node);
    if (node.children) {
      this.kids.set(node.id, node.children.map(child => child.id));
      for (const child of node.children) this.index(child);
    }
  }
  /** A patch carries the node's own fields: its children stay (a `children` mutation changes them). */
  private patch(node: NativeNode): void {
    this.nodes.set(node.id, node);
  }
  private forget(id: string): void {
    for (const child of this.kids.get(id) ?? []) this.forget(child);
    this.nodes.delete(id);
    this.kids.delete(id);
  }
  /** The nodes in the window now, in paint order. */
  shown(from = this.root, out: NativeNode[] = []): NativeNode[] {
    const node = this.nodes.get(from);
    if (!node) return out;
    out.push(node);
    for (const child of this.kids.get(from) ?? []) this.shown(child, out);
    return out;
  }
  node(id: string): NativeNode | undefined {
    return this.shown().find(node => node.id === id);
  }
  tiles(): NativeNode[] {
    return this.shown().filter(node => node.kind === "image");
  }
  sent<T extends NativeCommand["type"]>(type: T): Extract<NativeCommand, { type: T }>[] {
    return this.commands.filter((command): command is Extract<NativeCommand, { type: T }> => command.type === type);
  }
}

const turn = () => new Promise(resolve => setTimeout(resolve, 0));
const SOURCE = { url: "https://tiles.test/{z}/{x}/{y}.png", attribution: { text: "© Test Tiles", href: "https://tiles.test/terms" } };
const REDUCED: NativeEvent = { type: "environment", fontScale: 1, reducedMotion: true, pointer: "fine" };
const MOTION: NativeEvent = { type: "environment", fontScale: 1, reducedMotion: false, pointer: "fine" };
const pointer = (x: number, y: number, more: Partial<NativePointerDetail> = {}): NativePointerDetail => ({
  x, y, windowX: x, windowY: y, button: 0, clickCount: 1, pointerType: "mouse", pressure: 0.5, tiltX: 0, tiltY: 0, twist: 0,
  ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...more,
});

let open: AppHandle[] = [];
afterEach(() => {
  for (const app of open) app.close();
  open = [];
});

async function mount(props: Partial<MapViewProps> & { reduced?: boolean } = {}, children?: unknown) {
  const { reduced = true, ...rest } = props;
  const bridge = new TreeBridge([reduced ? REDUCED : MOTION]);
  const ref = createRef<MapController>();
  const views: MapViewState[] = [];
  const errors: AppErrorEvent[] = [];
  const app = createApp(() => (
    <Window title="map" width={512} height={256}>
      <MapView id="map" ref={ref} tiles={SOURCE} center={[0, 0]} zoom={1} onViewChange={view => views.push(view)} {...rest}>
        {children as never}
      </MapView>
    </Window>
  ), { bridge, plugins: [maps], onError: event => errors.push(event) });
  open.push(app);
  await app.ready;
  await turn();
  bridge.emit({ type: "size", id: "map", width: 512, height: 256 });
  await turn();
  return { app, bridge, map: ref, views, errors };
}

/** The tile URLs shown (the world repeats sideways: a tile may show twice). */
function urls(bridge: TreeBridge): string[] {
  return [...new Set(bridge.tiles().map(tile => String(tile.src)))].sort();
}

/** Runs the app's animation frames until it asks for none. */
async function frames(bridge: TreeBridge, app: AppHandle, limit = 50): Promise<void> {
  for (let index = 0; index < limit; index++) {
    const asked = bridge.sent("frameCallbacks").at(-1);
    if (!asked?.enabled) return;
    bridge.emit({ type: "frame", frames: index + 1 });
    await turn();
  }
  void app;
  throw new Error("still animating");
}

describe("MapView", () => {
  test("lays out the source's tiles for the view once it has a size, each reporting its load, with the attribution", async () => {
    const { bridge } = await mount();
    // Zoom 1 is a 512 px world: four tiles fill the 512x256 view around null island.
    expect(urls(bridge)).toEqual(["https://tiles.test/1/0/0.png", "https://tiles.test/1/0/1.png", "https://tiles.test/1/1/0.png", "https://tiles.test/1/1/1.png"]);
    expect(bridge.tiles().every(tile => tile.reportLoad === true)).toBe(true);
    const attribution = bridge.shown().filter(node => node.text === "© Test Tiles");
    expect(attribution.length).toBeGreaterThan(0);
    const map = bridge.node("map")!;
    expect(map.focusTarget).toBe(true);
    expect(map.reportKeys).toBe(true);
    expect(map.reportTypeAhead).toBe(true);
    expect(map.aria?.role).toBe("application");
  });

  test("a tile fades in once it loads, and a new level shows over the last until its tiles have faded in", async () => {
    const loaded: string[] = [];
    const { bridge, map } = await mount({ reduced: false, onTileLoad: event => loaded.push(`${event.z}/${event.x}/${event.y} ${event.url}`) });
    const opacity = (id: string) => bridge.nodes.get(id)?.style?.opacity;
    const level1 = bridge.tiles().map(tile => tile.id);
    expect(level1.map(opacity)).toEqual(level1.map(() => 0));
    for (const id of level1) bridge.emit({ type: "imageLoad", id, src: String(bridge.nodes.get(id)!.src), width: 256, height: 256 });
    await turn();
    expect(level1.map(opacity)).toEqual(level1.map(() => 1));
    // A copy of the world to the west names its tile by the column it repeats.
    expect(loaded).toContain("1/1/0 https://tiles.test/1/1/0.png");
    expect(loaded.every(line => /^1\/[01]\/[01] /.test(line))).toBe(true);
    for (const id of level1) bridge.emit({ type: "motionComplete", id, property: "opacity" });
    await turn();

    map.current!.setView({ zoom: 2 }, { animate: false });
    await turn();
    const level2 = bridge.tiles().filter(tile => String(tile.src).includes("/2/")).map(tile => tile.id);
    expect(level2.length).toBeGreaterThan(0);
    // The old level paints first, under the new one.
    const order = bridge.shown().map(node => node.id);
    expect(order.indexOf("map-level-1")).toBeLessThan(order.indexOf("map-level-2"));
    for (const id of level2) bridge.emit({ type: "imageLoad", id, src: String(bridge.nodes.get(id)!.src), width: 256, height: 256 });
    await turn();
    expect(bridge.node("map-level-1")).toBeDefined();
    for (const id of level2) bridge.emit({ type: "motionComplete", id, property: "opacity" });
    await turn();
    expect(bridge.node("map-level-1")).toBeUndefined();
    expect(bridge.node("map-level-2")).toBeDefined();
  });

  test("where the tiles sit follows the view, not the way the map came to it", async () => {
    const panned = await mount({ zoom: 3 });
    panned.map.current!.panBy(37, 11, { animate: false });
    await turn();
    const view = panned.map.current!.view;
    const direct = await mount({ zoom: 3, center: view.center });
    const layout = (bridge: TreeBridge) => Object.fromEntries(bridge.tiles().map(tile => [tile.id, [tile.style?.left, tile.style?.top]]));
    expect(Object.keys(layout(panned.bridge)).length).toBeGreaterThan(0);
    expect(layout(direct.bridge)).toEqual(layout(panned.bridge));
  });

  test("between levels the tiles scale by the fractional zoom", async () => {
    const { bridge, map } = await mount();
    map.current!.setView({ zoom: 1.4 }, { animate: false });
    await turn();
    const transform = bridge.nodes.get("map-level-1")?.style?.transform as { scale: number };
    expect(transform.scale).toBeCloseTo(2 ** 0.4, 9);
    map.current!.setView({ zoom: 1.6 }, { animate: false });
    await turn();
    expect(bridge.node("map-level-2")).toBeDefined();
    expect((bridge.nodes.get("map-level-2")?.style?.transform as { scale: number }).scale).toBeCloseTo(2 ** -0.4, 9);
  });

  test("arrow keys pan, + and - zoom, and screen readers hear the view after each", async () => {
    const { bridge, map, views } = await mount({ zoom: 3 });
    const before = map.current!.view;
    bridge.emit({ type: "key", id: "map", key: "ArrowRight" });
    await turn();
    const panned = map.current!.view;
    expect(panned.center.lng).toBeGreaterThan(before.center.lng);
    expect(panned.zoom).toBe(3);
    // 80 px at zoom 3 (a 2048 px world) is 80 / 2048 of 360 degrees.
    expect(panned.center.lng - before.center.lng).toBeCloseTo((80 / 2048) * 360, 9);
    expect(bridge.sent("announce").at(-1)?.text).toMatch(/^Zoom 3, centre 0\.0000° N, 14\.0625° E$/);
    expect(views.at(-1)).toEqual(panned);

    bridge.emit({ type: "typeAhead", id: "map", query: "+", target: "map" });
    await turn();
    expect(map.current!.view.zoom).toBe(4);
    // Typed again within half a second, the query grows: only its new end counts.
    bridge.emit({ type: "typeAhead", id: "map", query: "++", target: "map" });
    bridge.emit({ type: "typeAhead", id: "map", query: "++-", target: "map" });
    await turn();
    expect(map.current!.view.zoom).toBe(4);
    bridge.emit({ type: "typeAhead", id: "map", query: "-", target: "map" });
    await turn();
    expect(map.current!.view.zoom).toBe(3);
    expect(bridge.sent("announce").at(-1)?.text).toStartWith("Zoom 3,");
    // Level 3 paints on top of the levels kept under it until its tiles show.
    expect(bridge.shown().filter(node => node.id.startsWith("map-level-")).at(-1)?.id).toBe("map-level-3");
  });

  test("the wheel zooms around the pointer and keeps the page from scrolling", async () => {
    const { bridge, map } = await mount({ zoom: 3 });
    const under = map.current!.unproject({ x: 400, y: 60 });
    bridge.emit({ type: "wheel", id: "map", seq: 7, deltaX: 0, deltaY: -WHEEL_NOTCHES(1), ...pointer(400, 60) });
    await turn();
    expect(bridge.sent("wheelResult").at(-1)).toEqual({ type: "wheelResult", seq: 7, consumed: true });
    expect(map.current!.view.zoom).toBeCloseTo(4, 9);
    const at = map.current!.project(under);
    expect(at.x).toBeCloseTo(400, 6);
    expect(at.y).toBeCloseTo(60, 6);
  });

  test("a drag moves the map with the pointer, captured while it lasts; a press without a drag is a click", async () => {
    const clicks: unknown[] = [];
    const { app, bridge, map } = await mount({ zoom: 3, onClick: event => clicks.push(event) });
    const grabbed = map.current!.unproject({ x: 200, y: 100 });
    bridge.emit({ type: "pointerDown", id: "map", ...pointer(200, 100) });
    bridge.emit({ type: "pointerMove", id: "map", x: 240, y: 120 });
    bridge.emit({ type: "pointerMove", id: "map", x: 260, y: 130 });
    await turn();
    expect(bridge.sent("capturePointer").at(-1)).toEqual({ type: "capturePointer", id: "map" });
    await frames(bridge, app);
    bridge.emit({ type: "pointerUp", id: "map", ...pointer(260, 130) });
    await turn();
    expect(bridge.sent("capturePointer").at(-1)).toEqual({ type: "capturePointer", id: null });
    const at = map.current!.project(grabbed);
    expect(at.x).toBeCloseTo(260, 6);
    expect(at.y).toBeCloseTo(130, 6);
    expect(clicks).toEqual([]);

    bridge.emit({ type: "pointerDown", id: "map", ...pointer(300, 50) });
    bridge.emit({ type: "pointerUp", id: "map", ...pointer(301, 50) });
    await turn();
    expect(clicks).toEqual([{ position: map.current!.unproject({ x: 301, y: 50 }), x: 301, y: 50 }]);
  });

  test("a pinch zooms around the fingers", async () => {
    const { bridge, map } = await mount({ zoom: 3 });
    bridge.emit({ type: "pinch", id: "map", phase: "start", scale: 1, x: 100, y: 100 });
    bridge.emit({ type: "pinch", id: "map", phase: "move", scale: 2, x: 100, y: 100 });
    bridge.emit({ type: "pinch", id: "map", phase: "end", scale: 2, x: 100, y: 100 });
    await turn();
    expect(map.current!.view.zoom).toBeCloseTo(4, 9);
  });

  test("markers sit at their positions by their anchor, and move with the map", async () => {
    const lisbon: [number, number] = [38.7223, -9.1393];
    const { bridge, map } = await mount({ zoom: 5, center: lisbon }, [
      <Marker key="lisbon" position={lisbon} label="Lisbon" />,
      <Marker key="porto" position={[41.1579, -8.6291]} anchor={[0.5, 0.5]}><Text>Porto</Text></Marker>,
    ]);
    const screen = (key: string) => {
      const pan = bridge.nodes.get("map-markers")!.style!.transform as { x: number; y: number };
      const own = bridge.nodes.get(`map-marker-${key}`)!.style!.transform as { x: number; y: number; xPercent: number; yPercent: number };
      return { x: pan.x + own.x, y: pan.y + own.y, xPercent: own.xPercent, yPercent: own.yPercent };
    };
    expect(screen("lisbon")).toEqual({ x: 256, y: 128, xPercent: -50, yPercent: -100 });
    const porto = map.current!.project([41.1579, -8.6291]);
    expect(screen("porto").x).toBeCloseTo(porto.x, 6);
    expect(screen("porto").y).toBeCloseTo(porto.y, 6);
    expect(screen("porto").yPercent).toBe(-50);
    expect(bridge.shown().some(node => node.text === "Porto")).toBe(true);
    expect(bridge.node("map-marker-lisbon")?.aria?.label).toBe("Lisbon");

    map.current!.panBy(30, -20, { animate: false });
    await turn();
    expect(screen("lisbon").x).toBeCloseTo(286, 6);
    expect(screen("lisbon").y).toBeCloseTo(108, 6);
  });

  test("markers take focus, are named, and Enter or Space presses them", async () => {
    const pressed: string[] = [];
    const { bridge } = await mount({ zoom: 5 }, [
      <Marker key="lisbon" position={[38.7223, -9.1393]} label="Lisbon" onPress={() => pressed.push("lisbon")} />,
      <Marker key="pin" position={[41.1579, -8.6291]} />,
    ]);
    // A focusable pressable: Tab reaches it and the runtime turns Enter and Space into clicks.
    const lisbon = bridge.node("map-marker-lisbon")!;
    expect([lisbon.kind, lisbon.focusable, lisbon.aria?.role, lisbon.aria?.label]).toEqual(["pressable", true, "button", "Lisbon"]);
    const pin = bridge.node("map-marker-pin")!;
    expect([pin.kind, pin.focusable, pin.aria?.label]).toEqual(["pressable", true, "Marker"]);
    // Enter or Space on a focused pressable arrives as a click with no press count.
    bridge.emit({ type: "click", id: "map-marker-lisbon", ...pointer(0, 0, { clickCount: 0 }) });
    await turn();
    expect(pressed).toEqual(["lisbon"]);
  });

  test("a far zoom out keeps the old level under the new one without listing the old level's tiles the view now covers", async () => {
    // Each tile URL built reads the source's params once: what the map spends on tiles.
    let built = 0;
    const params = new Proxy({} as Record<string, string>, { get: () => { built++; return "k"; } });
    const { bridge, map } = await mount({ reduced: false, zoom: 16, center: [38.7223, -9.1393], tiles: { ...SOURCE, url: "https://tiles.test/{z}/{x}/{y}.png?key={key}", params } });
    expect(bridge.node("map-level-16")).toBeDefined();
    // A 512x256 view covers at most 3x2 tiles of a level, 5x4 with the margin around it.
    const perView = (Math.ceil(512 / 256) + 3) * (Math.ceil(256 / 256) + 3);
    built = 0;
    map.current!.setView({ zoom: 9 }, { animate: false });
    await turn();
    expect(built).toBeLessThanOrEqual(4 * perView);
    expect(bridge.node("map-level-9")).toBeDefined();
    expect(bridge.node("map-level-16")).toBeDefined();
    for (let frame = 0; frame < 10; frame++) {
      built = 0;
      map.current!.panBy(1, 0, { animate: false });
      expect(built).toBeLessThanOrEqual(2 * perView);
    }
  });

  test("the map zooms out at most one level below the source's coarsest tiles, which would otherwise multiply by 4 a level", async () => {
    const { bridge, map } = await mount({ zoom: 0, tiles: { ...SOURCE, minZoom: 3 } });
    expect(map.current!.view.zoom).toBe(2);
    map.current!.setView({ zoom: 1 }, { animate: false });
    await turn();
    expect(map.current!.view.zoom).toBe(2);
    // Level 3 at half size: a 512x256 view meets at most 5x3 of its tiles, 7x5 with the margin.
    expect(bridge.tiles().length).toBeLessThanOrEqual(7 * 5);
  });

  test("the old level goes once each new tile in view has faded in or failed, whatever the tiles around the view do", async () => {
    const { bridge, map } = await mount({ reduced: false, zoom: 3 });
    for (const tile of bridge.tiles()) bridge.emit({ type: "imageLoad", id: tile.id, src: String(tile.src), width: 256, height: 256 });
    for (const tile of bridge.tiles()) bridge.emit({ type: "motionComplete", id: tile.id, property: "opacity" });
    await turn();
    map.current!.panBy(37, 11, { animate: false });
    map.current!.setView({ zoom: 4 }, { animate: false });
    await turn();
    expect(bridge.node("map-level-3")).toBeDefined();
    // The tiles whose box meets the 512x256 view (its centre is off the tile grid).
    const center = project(map.current!.view.center, 4);
    const columns = [Math.floor((center.x - 256) / 256), Math.floor((center.x + 256) / 256)];
    const rows = [Math.floor((center.y - 128) / 256), Math.floor((center.y + 128) / 256)];
    const inView = bridge.tiles().filter(tile => {
      const [, z, x, y] = String(tile.src).match(/(\d+)\/(\d+)\/(\d+)\.png$/)!.map(Number);
      return z === 4 && x! >= columns[0]! && x! <= columns[1]! && y! >= rows[0]! && y! <= rows[1]!;
    });
    expect(inView.length).toBe((columns[1]! - columns[0]! + 1) * (rows[1]! - rows[0]! + 1));
    expect(bridge.tiles().filter(tile => String(tile.src).includes("/4/")).length).toBeGreaterThan(inView.length);
    const [broken, ...rest] = inView;
    bridge.emit({ type: "imageError", id: broken!.id, src: String(broken!.src), message: "http status: 503" });
    for (const tile of rest) bridge.emit({ type: "imageLoad", id: tile.id, src: String(tile.src), width: 256, height: 256 });
    for (const tile of rest.slice(0, -1)) bridge.emit({ type: "motionComplete", id: tile.id, property: "opacity" });
    await turn();
    expect(bridge.node("map-level-3")).toBeDefined();
    bridge.emit({ type: "motionComplete", id: rest.at(-1)!.id, property: "opacity" });
    await turn();
    expect(bridge.node("map-level-3")).toBeUndefined();
    expect(bridge.node("map-level-4")).toBeDefined();
  });

  test("tiles that leave the view and come back before the map renders keep showing", async () => {
    const { bridge, map } = await mount({ zoom: 3 });
    for (const tile of bridge.tiles()) bridge.emit({ type: "imageLoad", id: tile.id, src: String(tile.src), width: 256, height: 256 });
    await turn();
    const shown = bridge.tiles().map(tile => tile.id);
    expect(shown.every(id => bridge.nodes.get(id)?.style?.opacity === 1)).toBe(true);
    // Two moves in one task: the tiles go and come back as the same nodes, which load no more.
    map.current!.panBy(700, 0, { animate: false });
    map.current!.panBy(-700, 0, { animate: false });
    await turn();
    expect(shown.map(id => bridge.node(id)?.style?.opacity)).toEqual(shown.map(() => 1));
  });

  test("shapes are drawn in px of the view's zoom around its centre", async () => {
    const { bridge } = await mount({ zoom: 4 }, [
      <Polyline positions={[[0, 0], [10, 10]]} color="#ff0000" width={4} />,
      <Circle center={[0, 0]} radius={100_000} />,
    ]);
    const svg = bridge.shown().find(node => node.kind === "svg" && String(node.svg).includes("<path"))!;
    const origin = project({ lat: 0, lng: 0 }, 4);
    const end = project({ lat: 10, lng: 10 }, 4);
    const d = String(svg.svg).match(/ d="([^"]+)"/)![1]!;
    const [, x, y] = d.match(/L([-\d.]+) ([-\d.]+)/)!.map(Number);
    expect(x).toBeCloseTo(end.x - origin.x, 1);
    expect(y).toBeCloseTo(end.y - origin.y, 1);
    expect(String(svg.svg)).toContain('stroke="#ff0000"');
    // 100 km at the equator, zoom 4: 100000 / (40075016.69 / 4096) px.
    const r = Number(String(svg.svg).match(/ r="([\d.]+)"/)![1]);
    expect(r).toBeCloseTo(100_000 / ((2 * Math.PI * 6_378_137) / 4096), 1);
  });

  test("fitBounds shows the bounds whole", async () => {
    const { map } = await mount();
    map.current!.fitBounds([[38.69, -9.23], [38.8, -9.09]], { animate: false, padding: 16 });
    const view = map.current!.view;
    expect(view.bounds.south).toBeLessThanOrEqual(38.69);
    expect(view.bounds.north).toBeGreaterThanOrEqual(38.8);
    expect(view.bounds.west).toBeLessThanOrEqual(-9.23);
    expect(view.bounds.east).toBeGreaterThanOrEqual(-9.09);
    expect(view.zoom).toBeGreaterThan(10);
  });

  test("a failed tile is reported, and asked for again as a new node on reload", async () => {
    const failures: TileErrorEvent[] = [];
    const { app, bridge, map } = await mount({ onTileError: event => failures.push(event) });
    const broken = bridge.tiles()[0]!;
    bridge.emit({ type: "imageError", id: broken.id, src: String(broken.src), message: "http status: 503" });
    await turn();
    expect(failures).toEqual([{ url: String(broken.src), z: 1, x: expect.any(Number), y: expect.any(Number), message: "http status: 503" }]);
    map.current!.reloadFailedTiles();
    await turn();
    expect(bridge.node(broken.id)).toBeUndefined();
    await frames(bridge, app);
    await turn();
    expect(bridge.node(broken.id)?.src).toBe(broken.src);
  });

  test("the attribution shows also without controls, and a source without one is refused", async () => {
    const { bridge } = await mount({ controls: false });
    expect(bridge.node("map-zoom-in")).toBeUndefined();
    expect(bridge.shown().some(node => node.text === "© Test Tiles")).toBe(true);
    const errors: AppErrorEvent[] = [];
    const app = createApp(() => <Window><MapView tiles={{ url: SOURCE.url, attribution: "" }} /></Window>, { bridge: new TreeBridge(), plugins: [maps], onError: event => errors.push(event) });
    open.push(app);
    await app.ready.catch(() => {});
    await turn();
    expect(errors.some(event => event.error.message.includes("attribution is required"))).toBe(true);
  });
});

describe("platforms", () => {
  test("macOS is refused as unsupported, Windows, Linux and Android are not", () => {
    expect(() => assertSupported("darwin-arm64")).toThrow(MapsUnsupportedError);
    for (const target of ["win32-x64", "linux-x64", "linux-arm64", "android-arm64", "android-x64"] as const) expect(() => assertSupported(target)).not.toThrow();
  });
});

function WHEEL_NOTCHES(levels: number): number {
  return levels * 120;
}
