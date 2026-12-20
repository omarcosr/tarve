// Web Mercator (EPSG:3857), as slippy-map tile servers cut it: the world is a square of
// 256 * 2^zoom px, x growing east from longitude -180, y growing south from latitude ~85.05.

/** A position: `[latitude, longitude]` in degrees, or `{ lat, lng }`. */
export type LatLngInput = readonly [number, number] | { lat: number; lng: number };
export interface LatLng { lat: number; lng: number }
export interface LatLngBounds { south: number; west: number; north: number; east: number }
/** Two opposite corners (south-west and north-east, or the other two), or `{ south, west, north, east }` (what `boundsOf` gives). */
export type LatLngBoundsInput = readonly [LatLngInput, LatLngInput] | LatLngBounds;
export interface Point { x: number; y: number }

/** The latitude Web Mercator reaches: the world's square ends there. */
export const MAX_LATITUDE = 85.0511287798066;
/** px of the whole world at zoom 0. */
export const WORLD_SIZE = 256;
const EARTH_RADIUS = 6_378_137;

export function toLatLng(input: LatLngInput): LatLng {
  const lat = Array.isArray(input) ? input[0] : (input as LatLng).lat;
  const lng = Array.isArray(input) ? input[1] : (input as LatLng).lng;
  if (!Number.isFinite(lat) || !Number.isFinite(lng)) throw new RangeError(`Invalid position: ${JSON.stringify(input)}`);
  return { lat, lng };
}

export function toBounds(input: LatLngBoundsInput): LatLngBounds {
  if (!Array.isArray(input)) {
    const box = input as LatLngBounds;
    return toBounds([[box.south, box.west], [box.north, box.east]]);
  }
  const a = toLatLng(input[0]);
  const b = toLatLng(input[1]);
  return { south: Math.min(a.lat, b.lat), west: Math.min(a.lng, b.lng), north: Math.max(a.lat, b.lat), east: Math.max(a.lng, b.lng) };
}

/** The bounds holding every position. */
export function boundsOf(positions: readonly LatLngInput[]): LatLngBounds {
  if (!positions.length) throw new RangeError("boundsOf needs at least one position");
  const bounds = { south: Infinity, west: Infinity, north: -Infinity, east: -Infinity };
  for (const input of positions) {
    const { lat, lng } = toLatLng(input);
    bounds.south = Math.min(bounds.south, lat);
    bounds.north = Math.max(bounds.north, lat);
    bounds.west = Math.min(bounds.west, lng);
    bounds.east = Math.max(bounds.east, lng);
  }
  return bounds;
}

export function scaleOf(zoom: number): number {
  return WORLD_SIZE * 2 ** zoom;
}

/** World px at `zoom` of a position. */
export function project(position: LatLng, zoom: number): Point {
  const size = scaleOf(zoom);
  const lat = Math.max(-MAX_LATITUDE, Math.min(MAX_LATITUDE, position.lat));
  const sin = Math.sin((lat * Math.PI) / 180);
  return {
    x: ((position.lng + 180) / 360) * size,
    y: (0.5 - Math.log((1 + sin) / (1 - sin)) / (4 * Math.PI)) * size,
  };
}

/** The position at world px `point` at `zoom`. */
export function unproject(point: Point, zoom: number): LatLng {
  const size = scaleOf(zoom);
  const n = Math.PI - (2 * Math.PI * point.y) / size;
  return {
    lat: (180 / Math.PI) * Math.atan(Math.sinh(n)),
    lng: (point.x / size) * 360 - 180,
  };
}

/** Ground metres one px covers at `latitude` and `zoom`. */
export function metersPerPixel(latitude: number, zoom: number): number {
  return (Math.cos((latitude * Math.PI) / 180) * 2 * Math.PI * EARTH_RADIUS) / scaleOf(zoom);
}

/** Longitude brought into -180..180. */
export function wrapLongitude(lng: number): number {
  const wrapped = ((((lng + 180) % 360) + 360) % 360) - 180;
  return wrapped === -180 && lng > 0 ? 180 : wrapped;
}

/**
 * The fractional zoom and centre that show `bounds` whole in a `width`×`height` view less
 * `padding` on each side, clamped to `minZoom`..`maxZoom`.
 */
export function fitBounds(
  bounds: LatLngBounds,
  width: number,
  height: number,
  padding: number,
  minZoom: number,
  maxZoom: number,
): { center: LatLng; zoom: number } {
  const sw = project({ lat: bounds.south, lng: bounds.west }, 0);
  const ne = project({ lat: bounds.north, lng: bounds.east }, 0);
  const spanX = Math.abs(ne.x - sw.x);
  const spanY = Math.abs(sw.y - ne.y);
  const room = (size: number) => Math.max(1, size - 2 * padding);
  const zoomX = spanX > 0 ? Math.log2(room(width) / spanX) : Infinity;
  const zoomY = spanY > 0 ? Math.log2(room(height) / spanY) : Infinity;
  const fit = Math.min(zoomX, zoomY);
  const zoom = Math.max(minZoom, Math.min(maxZoom, Number.isFinite(fit) ? fit : maxZoom));
  const center = unproject({ x: (sw.x + ne.x) / 2, y: (sw.y + ne.y) / 2 }, 0);
  return { center, zoom };
}
