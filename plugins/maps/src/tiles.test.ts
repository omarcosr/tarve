import { describe, expect, test } from "bun:test";
import { tileUrl, tileZoomFor, validateSource, visibleTiles, type TileSource } from "./tiles";

const osm: TileSource = { url: "https://tile.example/{z}/{x}/{y}.png", attribution: "© OpenStreetMap contributors" };

describe("tile sources", () => {
  test("a URL template fills its placeholders, wrapping x around the world", () => {
    expect(tileUrl(osm, 3, 9, 2, false)).toBe("https://tile.example/3/1/2.png");
    expect(tileUrl(osm, 3, -1, 2, false)).toBe("https://tile.example/3/7/2.png");
    const full: TileSource = {
      url: "https://{s}.tiles.example/{style}/{z}/{x}/{-y}{r}.png?key={key}",
      attribution: "x",
      subdomains: ["a", "b", "c"],
      params: { style: "dark", key: "k y" },
    };
    // TMS rows count from the south: 2^z - 1 - y.
    expect(tileUrl(full, 2, 1, 0, true)).toBe("https://b.tiles.example/dark/2/1/3@2x.png?key=k%20y");
    expect(tileUrl(full, 2, 1, 1, false)).toBe("https://c.tiles.example/dark/2/1/2.png?key=k%20y");
  });

  test("a source must name z, x and y and carry its attribution", () => {
    expect(() => validateSource(osm)).not.toThrow();
    expect(() => validateSource({ ...osm, attribution: " " })).toThrow("attribution is required");
    expect(() => validateSource({ ...osm, attribution: { text: "" } })).toThrow("attribution is required");
    expect(() => validateSource({ ...osm, url: "https://t/{z}/{x}.png" })).toThrow("{y}");
    expect(() => validateSource({ ...osm, url: "file:///tiles/{z}/{x}/{y}.png" })).toThrow("http(s)");
    expect(() => validateSource({ ...osm, url: "https://{s}.t/{z}/{x}/{y}.png" })).toThrow("subdomains");
  });

  test("the tile level is the nearest the server has", () => {
    expect(tileZoomFor(4.4, osm)).toBe(4);
    expect(tileZoomFor(4.6, osm)).toBe(5);
    expect(tileZoomFor(21, osm)).toBe(19);
    expect(tileZoomFor(1.2, { ...osm, minZoom: 3 })).toBe(3);
  });

  test("the visible tiles cover the view, nearest the centre first, and no rows past the poles", () => {
    const center = { x: 1000.5 * 256 + 37, y: 600 * 256 + 90 };
    const tiles = visibleTiles(osm, 11, center, 800, 600, 1, 0, false);
    const covered = (px: number, py: number) => tiles.some(tile =>
      tile.x * 256 <= px && px < (tile.x + 1) * 256 && tile.y * 256 <= py && py < (tile.y + 1) * 256);
    for (let x = -400; x <= 400; x += 50) for (let y = -300; y <= 300; y += 50) expect(covered(center.x + x - 0.01, center.y + y - 0.01)).toBe(true);
    expect(new Set(tiles.map(tile => tile.key)).size).toBe(tiles.length);
    const distance = (tile: { x: number; y: number }) => Math.hypot(tile.x + 0.5 - center.x / 256, tile.y + 0.5 - center.y / 256);
    for (let index = 1; index < tiles.length; index++) expect(distance(tiles[index]!)).toBeGreaterThanOrEqual(distance(tiles[index - 1]!) - 1e-9);

    // Drawn at half size (zooming out), the same view needs twice the span; at zoom 0 one row.
    expect(visibleTiles(osm, 11, center, 800, 600, 0.5, 0, false).length).toBeGreaterThan(tiles.length);
    const world = visibleTiles(osm, 0, { x: 128, y: 128 }, 800, 600, 1, 0, false);
    expect(world.every(tile => tile.y === 0)).toBe(true);
    expect(world.map(tile => tile.url)).toEqual(world.map(() => "https://tile.example/0/0/0.png"));
  });
});
