// Reads what a photo's file says: its size and EXIF Orientation (JPEG APP1 Exif, PNG eXIf), and a
// PNG's pixels (8-bit RGB, the five PNG filters).
import { inflateSync } from "node:zlib";

/** The Orientation (tag 0x0112) of a TIFF block, either byte order. */
function tiffOrientation(tiff: Uint8Array): number | undefined {
  const view = new DataView(tiff.buffer, tiff.byteOffset, tiff.byteLength);
  const little = tiff[0] === 0x49;
  const ifd = view.getUint32(4, little);
  const count = view.getUint16(ifd, little);
  for (let index = 0; index < count; index++) {
    const entry = ifd + 2 + index * 12;
    if (view.getUint16(entry, little) === 0x0112) return view.getUint16(entry + 8, little);
  }
  return undefined;
}

export interface PhotoInfo {
  width: number;
  height: number;
  orientation: number | undefined;
}

export function jpegInfo(bytes: Uint8Array): PhotoInfo {
  if (bytes[0] !== 0xff || bytes[1] !== 0xd8) throw new Error("not a JPEG");
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let orientation: number | undefined;
  for (let at = 2; at + 4 <= bytes.length;) {
    if (bytes[at] !== 0xff) throw new Error(`JPEG marker expected at ${at}`);
    const marker = bytes[at + 1]!;
    const length = view.getUint16(at + 2);
    const segment = bytes.subarray(at + 4, at + 2 + length);
    if (marker === 0xe1 && new TextDecoder().decode(segment.subarray(0, 6)) === "Exif\0\0") orientation = tiffOrientation(segment.subarray(6));
    // SOF0-SOF15 (not DHT, JPG, DAC): precision, height, width.
    if (marker >= 0xc0 && marker <= 0xcf && marker !== 0xc4 && marker !== 0xc8 && marker !== 0xcc) {
      return { width: view.getUint16(at + 7), height: view.getUint16(at + 5), orientation };
    }
    at += 2 + length;
  }
  throw new Error("JPEG without a frame header");
}

interface Png extends PhotoInfo {
  /** Packed RGB rows. */
  rgb: Uint8Array;
}

function pngChunks(bytes: Uint8Array): PhotoInfo & { data: Uint8Array[] } {
  const signature = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  if (signature.some((byte, index) => bytes[index] !== byte)) throw new Error("not a PNG");
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let width = 0, height = 0, orientation: number | undefined;
  const data: Uint8Array[] = [];
  for (let at = 8; at + 8 <= bytes.length;) {
    const length = view.getUint32(at);
    const type = new TextDecoder().decode(bytes.subarray(at + 4, at + 8));
    const body = bytes.subarray(at + 8, at + 8 + length);
    if (type === "IHDR") {
      width = view.getUint32(at + 8);
      height = view.getUint32(at + 12);
      if (body[8] !== 8 || body[9] !== 2) throw new Error(`PNG of depth ${body[8]} and color type ${body[9]}, expected 8-bit RGB`);
    }
    if (type === "eXIf") orientation = tiffOrientation(body);
    if (type === "IDAT") data.push(body);
    at += 12 + length;
  }
  return { width, height, orientation, data };
}

export function pngInfo(bytes: Uint8Array): PhotoInfo {
  const { width, height, orientation } = pngChunks(bytes);
  return { width, height, orientation };
}

export function readPng(bytes: Uint8Array): Png {
  const { width, height, orientation, data } = pngChunks(bytes);
  const filtered = inflateSync(Buffer.concat(data));
  const row = width * 3;
  const rgb = new Uint8Array(row * height);
  for (let y = 0; y < height; y++) {
    const filter = filtered[y * (row + 1)]!;
    const line = filtered.subarray(y * (row + 1) + 1, (y + 1) * (row + 1));
    for (let x = 0; x < row; x++) {
      const a = x >= 3 ? rgb[y * row + x - 3]! : 0;
      const b = y > 0 ? rgb[(y - 1) * row + x]! : 0;
      const c = x >= 3 && y > 0 ? rgb[(y - 1) * row + x - 3]! : 0;
      const p = a + b - c;
      const paeth = Math.abs(p - a) <= Math.abs(p - b) && Math.abs(p - a) <= Math.abs(p - c) ? a : Math.abs(p - b) <= Math.abs(p - c) ? b : c;
      const predictor = [0, a, b, (a + b) >> 1, paeth][filter];
      if (predictor === undefined) throw new Error(`PNG filter ${filter}`);
      rgb[y * row + x] = (line[x]! + predictor) & 0xff;
    }
  }
  return { width, height, orientation, rgb };
}

/** RGB of a stored picture at (x, y) of its upright view under EXIF `orientation` (1, 3, 6 or 8). */
export function uprightPixel(png: Png, orientation: number, x: number, y: number): [number, number, number] {
  const [sx, sy] = orientation === 6 ? [y, png.height - 1 - x]
    : orientation === 8 ? [png.width - 1 - y, x]
    : orientation === 3 ? [png.width - 1 - x, png.height - 1 - y]
    : [x, y];
  const at = (sy * png.width + sx) * 3;
  return [png.rgb[at]!, png.rgb[at + 1]!, png.rgb[at + 2]!];
}
