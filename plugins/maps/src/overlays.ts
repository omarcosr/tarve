// What a MapView draws over its tiles: markers (any view, placed at a position) and shapes
// (polylines, polygons, circles), written as its children. They render nothing on their own:
// MapView reads them and places them.
import { Fragment, jsx, type Child, type VNode } from "@tarve/core/jsx-runtime";
import type { SvgNode } from "@tarve/core";
import { metersPerPixel, project, toLatLng, type LatLngInput, type Point } from "./projection";

export interface MarkerProps {
  position: LatLngInput;
  /** The point of the marker's box on its position, as fractions of its size: `[0.5, 1]` (bottom centre) by default. */
  anchor?: readonly [number, number];
  /** Its node id (a pin of its own gets one from MapView otherwise). */
  id?: string;
  /** The marker's accessible name ("Marker" for the default pin); a custom view without one names itself. */
  label?: string;
  /** A click or tap on it, or Enter or Space while it has focus (markers take focus with Tab). */
  onPress?: () => void;
  key?: string | number;
  /** The marker's view; a pin when there is none. */
  children?: Child;
}

export interface ShapeStyle {
  /** Stroke colour (CSS); `theme.colors.primary` by default. */
  color?: string;
  /** Stroke width in screen px (3 by default; 0 for none). */
  width?: number;
  opacity?: number;
  /** Fill colour of a polygon or circle; the stroke colour by default. */
  fill?: string;
  /** 0.2 by default; 0 leaves it unfilled. */
  fillOpacity?: number;
  /** Dash and gap lengths in screen px. */
  dash?: readonly number[];
  key?: string | number;
}

export interface PolylineProps extends ShapeStyle { positions: readonly LatLngInput[] }
/** A polygon: one ring, or an outer ring and its holes. */
export interface PolygonProps extends ShapeStyle { positions: readonly LatLngInput[] | readonly (readonly LatLngInput[])[] }
/** A circle on the ground: `radius` in metres. */
export interface CircleProps extends ShapeStyle { center: LatLngInput; radius: number }

const nothing = (): VNode => jsx(Fragment, {});

/** A view at a position on the map; a child of `MapView`. */
export function Marker(_props: MarkerProps): VNode { return nothing(); }
/** A line through positions; a child of `MapView`. */
export function Polyline(_props: PolylineProps): VNode { return nothing(); }
/** A filled area; a child of `MapView`. */
export function Polygon(_props: PolygonProps): VNode { return nothing(); }
/** A circle of `radius` metres; a child of `MapView`. */
export function Circle(_props: CircleProps): VNode { return nothing(); }

export type Overlay =
  | { kind: "marker"; props: MarkerProps; key: string }
  | { kind: "polyline"; props: PolylineProps; key: string }
  | { kind: "polygon"; props: PolygonProps; key: string }
  | { kind: "circle"; props: CircleProps; key: string };

const KINDS = new Map<unknown, Overlay["kind"]>([[Marker, "marker"], [Polyline, "polyline"], [Polygon, "polygon"], [Circle, "circle"]]);

/** The overlays among a MapView's children (inside arrays and fragments too), in order. */
export function collectOverlays(children: Child, out: Overlay[] = []): Overlay[] {
  if (children == null || typeof children === "boolean" || typeof children === "string" || typeof children === "number") return out;
  if (Array.isArray(children)) {
    for (const child of children) collectOverlays(child, out);
    return out;
  }
  const node = children as VNode;
  if (node.type === Fragment || node.type === "fragment") return collectOverlays(node.props.children, out);
  const kind = KINDS.get(node.type);
  if (!kind) throw new TypeError("MapView children must be Marker, Polyline, Polygon or Circle");
  const index = out.filter(overlay => overlay.kind === kind).length;
  out.push({ kind, props: node.props, key: node.key !== undefined ? String(node.key) : `${kind}-${index}` } as Overlay);
  return out;
}

function rings(positions: PolygonProps["positions"]): readonly (readonly LatLngInput[])[] {
  const first = positions[0];
  // A list of rings starts with a ring (a list); a ring starts with a position ([lat, lng] or an object).
  const nested = Array.isArray(first) && typeof first[0] !== "number";
  return nested ? positions as readonly (readonly LatLngInput[])[] : [positions as readonly LatLngInput[]];
}

const round = (value: number): number => Math.round(value * 100) / 100;

function pathOf(positions: readonly LatLngInput[], zoom: number, origin: Point, close: boolean): string {
  let d = "";
  for (let index = 0; index < positions.length; index++) {
    const point = project(toLatLng(positions[index]!), zoom);
    d += `${index ? "L" : "M"}${round(point.x - origin.x)} ${round(point.y - origin.y)}`;
  }
  return close && d ? `${d}Z` : d;
}

/**
 * The SVG of the shapes at `zoom`, in px from `origin` (world px at `zoom`); stroke widths and
 * dashes are screen px at that zoom.
 */
export function shapeNodes(overlays: readonly Overlay[], zoom: number, origin: Point, color: string): SvgNode[] {
  const nodes: SvgNode[] = [];
  for (const overlay of overlays) {
    if (overlay.kind === "marker") continue;
    const style = overlay.props;
    const stroke = style.color ?? color;
    const attributes: Record<string, string | number> = {
      stroke: style.width === 0 ? "none" : stroke,
      strokeWidth: style.width ?? 3,
      strokeLinecap: "round",
      strokeLinejoin: "round",
    };
    if (style.opacity !== undefined) attributes.opacity = style.opacity;
    if (style.dash?.length) attributes.strokeDasharray = style.dash.join(" ");
    if (overlay.kind === "polyline") {
      const d = pathOf(overlay.props.positions, zoom, origin, false);
      if (d) nodes.push(["path", { ...attributes, d, fill: "none" }]);
      continue;
    }
    attributes.fill = style.fillOpacity === 0 ? "none" : style.fill ?? stroke;
    attributes.fillOpacity = style.fillOpacity ?? 0.2;
    if (overlay.kind === "polygon") {
      const d = rings(overlay.props.positions).map(ring => pathOf(ring, zoom, origin, true)).join("");
      if (d) nodes.push(["path", { ...attributes, d, fillRule: "evenodd" }]);
      continue;
    }
    const center = toLatLng(overlay.props.center);
    if (!(overlay.props.radius >= 0)) throw new RangeError("Circle radius must be a non-negative number of metres");
    const point = project(center, zoom);
    nodes.push(["circle", {
      ...attributes,
      cx: round(point.x - origin.x),
      cy: round(point.y - origin.y),
      r: round(overlay.props.radius / metersPerPixel(center.lat, zoom)),
    }]);
  }
  return nodes;
}
