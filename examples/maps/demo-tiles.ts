// A tile server on this computer for the maps example and benchmark: 256 px PNG tiles drawn
// here (a grid, coloured by place, with the tile's coordinates as stripes), so the example
// needs no provider. Real apps give MapView their provider's URL and attribution instead.
import { createServer } from "node:http";
import { deflateSync } from "node:zlib";

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (const byte of bytes) c = CRC_TABLE[(c ^ byte) & 0xff]! ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type: string, data: Uint8Array): Uint8Array {
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, data.length);
  for (let index = 0; index < 4; index++) out[4 + index] = type.charCodeAt(index);
  out.set(data, 8);
  view.setUint32(8 + data.length, crc32(out.subarray(4, 8 + data.length)));
  return out;
}

/** A 256 px RGB tile of `z/x/y`: land coloured by its place, a road grid, and the tile's edges. */
export function tilePng(z: number, x: number, y: number): Uint8Array<ArrayBuffer> {
  const size = 256;
  const rows = new Uint8Array(size * (size * 3 + 1));
  const n = 2 ** z;
  for (let py = 0; py < size; py++) {
    const row = py * (size * 3 + 1);
    for (let px = 0; px < size; px++) {
      // Position in the world (0..1), so neighbouring tiles and levels line up.
      const wx = (x + px / size) / n;
      const wy = (y + py / size) / n;
      let r = 200 + 40 * Math.sin(wx * 40);
      let g = 222 + 25 * Math.cos(wy * 37);
      let b = 190 + 30 * Math.sin((wx + wy) * 23);
      const road = (value: number, every: number) => Math.abs(((value * every) % 1) - 0.5) > 0.494;
      if (road(wx, 64) || road(wy, 64)) [r, g, b] = [255, 255, 255];
      if (road(wx, 8) || road(wy, 8)) [r, g, b] = [250, 200, 120];
      if (px === 0 || py === 0) [r, g, b] = [r - 30, g - 30, b - 30];
      const at = row + 1 + px * 3;
      rows[at] = r;
      rows[at + 1] = g;
      rows[at + 2] = b;
    }
  }
  const header = new Uint8Array(13);
  const view = new DataView(header.buffer);
  view.setUint32(0, size);
  view.setUint32(4, size);
  header.set([8, 2, 0, 0, 0], 8);
  const parts = [Uint8Array.of(0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a), chunk("IHDR", header), chunk("IDAT", deflateSync(rows)), chunk("IEND", new Uint8Array())];
  const png = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    png.set(part, offset);
    offset += part.length;
  }
  return png;
}

export interface DemoTiles {
  /** The URL template to give MapView. */
  url: string;
  attribution: string;
  /** Tiles served so far. */
  readonly served: number;
  close(): Promise<void>;
}

/** Serves demo tiles on 127.0.0.1 (a free port), cacheable for an hour. */
export async function serveDemoTiles(): Promise<DemoTiles> {
  const cache = new Map<string, Uint8Array<ArrayBuffer>>();
  let served = 0;
  const server = createServer((request, response) => {
    const match = (request.url ?? "").match(/^\/(\d+)\/(\d+)\/(\d+)\.png$/);
    if (!match) {
      response.writeHead(404).end();
      return;
    }
    const [z, x, y] = [Number(match[1]), Number(match[2]), Number(match[3])];
    if (z > 22 || x >= 2 ** z || y >= 2 ** z) {
      response.writeHead(404).end();
      return;
    }
    const key = `${z}/${x}/${y}`;
    let png = cache.get(key);
    if (!png) cache.set(key, png = tilePng(z, x, y));
    served++;
    response.writeHead(200, { "content-type": "image/png", "cache-control": "public, max-age=3600", "content-length": png.length }).end(png);
  });
  await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as { port: number };
  return {
    url: `http://127.0.0.1:${port}/{z}/{x}/{y}.png`,
    attribution: "Demo tiles drawn on this computer",
    get served() { return served; },
    close: () => new Promise(resolve => { server.closeAllConnections(); server.close(() => resolve()); }),
  };
}
