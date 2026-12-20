// Tile sources (the app's URL template) and which tiles a view needs.
import { WORLD_SIZE } from "./projection";

export interface TileSource {
  /**
   * The tile URL: `{z}`, `{x}`, `{y}` (`{-y}` for TMS rows, counted from the south), `{s}` one of
   * `subdomains`, `{r}` `"@2x"` on a high-density screen (else empty), and any `{name}` of `params`.
   */
  url: string;
  /** Shown over the map at all times (a provider's terms ask for it): text, and a link to the terms. */
  attribution: string | { text: string; href?: string };
  /** Zoom levels the server has tiles for (0 and 19 by default); the map zooms past them by scaling. */
  minZoom?: number;
  maxZoom?: number;
  /** Size of a tile in px at its zoom (256 by default; 512 for some vector-rendered sources). */
  tileSize?: number;
  /** For `{s}`: hosts tiles are spread over (`["a", "b", "c"]`), picked by the tile's x and y. */
  subdomains?: readonly string[];
  /** For `{r}`: `"auto"` (default) asks for high-density tiles when a screen px is 1.5 device px or more. */
  retina?: boolean | "auto";
  /** Other `{name}` placeholders: an API key, a style id. */
  params?: Readonly<Record<string, string | number>>;
}

export interface Tile {
  z: number;
  /** Column, not wrapped (the world repeats: x outside 0..2^z-1 shows the same tiles). */
  x: number;
  y: number;
  /** `z/x/y`, x not wrapped: where the tile shows (two copies of a tile are two keys). */
  key: string;
  url: string;
}

const PLACEHOLDER = /\{(-?[a-z]+)\}/gi;

/** Checks a source as `MapView` gets it: a template naming x, y and z, and an attribution. */
export function validateSource(source: TileSource): void {
  if (typeof source.url !== "string" || !/^https?:\/\//i.test(source.url)) throw new TypeError("tiles.url must be an http(s) URL template");
  for (const name of ["z", "x"]) if (!source.url.includes(`{${name}}`)) throw new TypeError(`tiles.url must contain {${name}}`);
  if (!source.url.includes("{y}") && !source.url.includes("{-y}")) throw new TypeError("tiles.url must contain {y} or {-y}");
  const text = typeof source.attribution === "string" ? source.attribution : source.attribution?.text;
  if (typeof text !== "string" || !text.trim()) throw new TypeError("tiles.attribution is required: the tile provider's terms ask for it to be shown");
  if (source.url.includes("{s}") && !source.subdomains?.length) throw new TypeError("tiles.url uses {s}: give tiles.subdomains");
}

export function tileUrl(source: TileSource, z: number, x: number, y: number, retina: boolean): string {
  const count = 2 ** z;
  const wrapped = ((x % count) + count) % count;
  return source.url.replace(PLACEHOLDER, (match, name: string) => {
    switch (name) {
      case "z": return String(z);
      case "x": return String(wrapped);
      case "y": return String(y);
      case "-y": return String(count - 1 - y);
      case "r": return retina ? "@2x" : "";
      case "s": {
        const hosts = source.subdomains!;
        return hosts[Math.abs(wrapped + y) % hosts.length]!;
      }
      default: {
        const value = source.params?.[name];
        return value === undefined ? match : encodeURIComponent(String(value));
      }
    }
  });
}

/** The zoom of the tiles shown at a fractional `zoom`: the nearest level the server has. */
export function tileZoomFor(zoom: number, source: TileSource): number {
  return Math.max(source.minZoom ?? 0, Math.min(source.maxZoom ?? 19, Math.round(zoom)));
}

/** Columns `x0` to `x1` and rows `y0` to `y1` of a level's tiles (inclusive). */
export interface TileRange { x0: number; x1: number; y0: number; y1: number }

/**
 * The tiles at level `z` covering the view: `center` in world px at `z`, the view `width`×`height`
 * screen px seen at `scale` (screen px per tile-level px), grown by `margin` tiles on each side.
 */
export function tileRange(
  source: TileSource,
  z: number,
  center: { x: number; y: number },
  width: number,
  height: number,
  scale: number,
  margin: number,
): TileRange {
  const size = source.tileSize ?? WORLD_SIZE;
  const halfW = width / 2 / scale;
  const halfH = height / 2 / scale;
  const count = 2 ** z;
  const x0 = Math.floor((center.x - halfW) / size) - margin;
  // Never more of one world than it has, nor too many copies of a small one.
  const x1 = x0 + Math.min(Math.floor((center.x + halfW) / size) + margin - x0, count * 3 - 1);
  const y0 = Math.max(0, Math.floor((center.y - halfH) / size) - margin);
  const y1 = Math.min(count - 1, Math.floor((center.y + halfH) / size) + margin);
  return { x0, x1, y0, y1 };
}

export function inRange(range: TileRange, tile: Tile): boolean {
  return tile.x >= range.x0 && tile.x <= range.x1 && tile.y >= range.y0 && tile.y <= range.y1;
}

/** `tileRange`'s tiles, nearest the centre first, so the fetches that matter most start first. */
export function visibleTiles(
  source: TileSource,
  z: number,
  center: { x: number; y: number },
  width: number,
  height: number,
  scale: number,
  margin: number,
  retina: boolean,
): Tile[] {
  const size = source.tileSize ?? WORLD_SIZE;
  const { x0, x1, y0, y1 } = tileRange(source, z, center, width, height, scale, margin);
  const tiles: Tile[] = [];
  for (let x = x0; x <= x1; x++) {
    for (let y = y0; y <= y1; y++) tiles.push({ z, x, y, key: `${z}/${x}/${y}`, url: tileUrl(source, z, x, y, retina) });
  }
  const cx = center.x / size - 0.5;
  const cy = center.y / size - 0.5;
  tiles.sort((a, b) => Math.hypot(a.x - cx, a.y - cy) - Math.hypot(b.x - cx, b.y - cy));
  return tiles;
}
