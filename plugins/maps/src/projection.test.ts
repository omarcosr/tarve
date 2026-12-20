import { describe, expect, test } from "bun:test";
import { MAX_LATITUDE, boundsOf, fitBounds, metersPerPixel, project, toBounds, unproject, wrapLongitude } from "./projection";

describe("Web Mercator", () => {
  test("the world is 256 px at zoom 0, doubling each level, with null island at its centre", () => {
    expect(project({ lat: 0, lng: 0 }, 0)).toEqual({ x: 128, y: 128 });
    expect(project({ lat: 0, lng: -180 }, 3)).toEqual({ x: 0, y: 1024 });
    const top = project({ lat: MAX_LATITUDE, lng: 180 }, 1);
    expect(top.x).toBe(512);
    expect(top.y).toBeCloseTo(0, 6);
    // Past the projection's edge a latitude stays at the edge.
    expect(project({ lat: 89.9, lng: 0 }, 0).y).toBeCloseTo(0, 6);
  });

  test("unproject undoes project at any zoom", () => {
    for (const [lat, lng, zoom] of [[38.7223, -9.1393, 12.4], [-33.8688, 151.2093, 3], [64.1466, -21.9426, 17.9]] as const) {
      const back = unproject(project({ lat, lng }, zoom), zoom);
      expect(back.lat).toBeCloseTo(lat, 9);
      expect(back.lng).toBeCloseTo(lng, 9);
    }
  });

  test("a tile's corner is the position OSM's slippy map formula gives", () => {
    // n = 2^z; lon = x / n * 360 - 180; lat = atan(sinh(pi * (1 - 2y / n))) (OSM wiki, Slippy map tilenames).
    const z = 12, x = 1944, y = 1572, n = 2 ** z;
    const corner = unproject({ x: x * 256, y: y * 256 }, z);
    expect(corner.lng).toBeCloseTo((x / n) * 360 - 180, 9);
    expect(corner.lat).toBeCloseTo((Math.atan(Math.sinh(Math.PI * (1 - (2 * y) / n))) * 180) / Math.PI, 9);
  });

  test("a px covers the earth's circumference over the world's width at the equator, less towards the poles", () => {
    expect(metersPerPixel(0, 0)).toBeCloseTo((2 * Math.PI * 6_378_137) / 256, 6);
    expect(metersPerPixel(60, 5)).toBeCloseTo(metersPerPixel(0, 5) / 2, 6);
  });

  test("longitudes wrap into -180..180", () => {
    expect(wrapLongitude(190)).toBe(-170);
    expect(wrapLongitude(-540)).toBe(180 - 360);
    expect(wrapLongitude(180)).toBe(180);
    expect(wrapLongitude(45)).toBe(45);
  });

  test("bounds take positions in any order and either form", () => {
    expect(toBounds([[40, 10], { lat: 30, lng: -5 }])).toEqual({ south: 30, west: -5, north: 40, east: 10 });
    expect(toBounds({ south: 30, west: -5, north: 40, east: 10 })).toEqual({ south: 30, west: -5, north: 40, east: 10 });
    expect(boundsOf([[1, 2], [3, -4], { lat: -1, lng: 0 }])).toEqual({ south: -1, west: -4, north: 3, east: 2 });
    expect(() => boundsOf([])).toThrow();
    expect(() => toBounds([[Number.NaN, 0], [0, 0]])).toThrow("Invalid position");
  });

  test("fitBounds picks the largest zoom whose view holds the bounds inside the padding, centred on them", () => {
    const bounds = { south: 38.69, west: -9.23, north: 38.8, east: -9.09 };
    const { center, zoom } = fitBounds(bounds, 800, 600, 20, 0, 19);
    const sw = project({ lat: bounds.south, lng: bounds.west }, zoom);
    const ne = project({ lat: bounds.north, lng: bounds.east }, zoom);
    const c = project(center, zoom);
    // Inside the padded view, and touching it on one axis.
    expect(c.x - sw.x).toBeLessThanOrEqual(400 - 20 + 1e-6);
    expect(sw.y - c.y).toBeLessThanOrEqual(300 - 20 + 1e-6);
    const touches = Math.abs((ne.x - sw.x) - 760) < 1e-6 || Math.abs((sw.y - ne.y) - 560) < 1e-6;
    expect(touches).toBe(true);
    expect((sw.x + ne.x) / 2).toBeCloseTo(c.x, 6);
    expect((sw.y + ne.y) / 2).toBeCloseTo(c.y, 6);
    // A single position goes to the largest zoom allowed.
    expect(fitBounds({ south: 1, west: 1, north: 1, east: 1 }, 800, 600, 20, 0, 16).zoom).toBe(16);
  });
});
