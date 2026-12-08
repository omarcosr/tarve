import { mkdir } from "node:fs/promises";
import { join, resolve } from "node:path";
import { Readable } from "node:stream";
import { createDeflate } from "node:zlib";

const dir = resolve(process.argv[2] ?? "work/png-perf/fixtures");
await mkdir(dir, { recursive: true });

function chunk(kind: string, data: Uint8Array): Buffer {
  const body = Buffer.concat([Buffer.from(kind), data]);
  const head = Buffer.alloc(4);
  head.writeUInt32BE(data.length);
  const tail = Buffer.alloc(4);
  tail.writeUInt32BE(Bun.hash.crc32(body));
  return Buffer.concat([head, body, tail]);
}

for (const [scene, width, height, depth, channels] of [
  ["png8", 4096, 4096, 8, 4],
  ["png16", 4096, 4096, 16, 4],
  ["rgb8", 893, 685, 8, 3],
  ["rgb16", 1291, 733, 16, 3],
  ["odd8", 1131, 887, 8, 4],
] as const) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header[8] = depth;
  header[9] = channels === 4 ? 6 : 2;
  const bytes = depth / 8;
  const stride = channels * bytes;
  const patterns = Array.from({ length: 47 }, (_, y) => {
    const row = Buffer.alloc(1 + width * stride);
    for (let x = 0; x < width; x++) {
      const a = x * 73 + y * 219;
      const b = (x >> 4) * 311 + y * 59;
      const colors = [a, b + 4487, a + b * 103, 5504 + (a * 149 + b * 51) % 59999];
      for (let i = 0; i < channels; i++) {
        const offset = 1 + (x * channels + i) * bytes;
        if (depth === 16) row.writeUInt16BE(colors[i]! & 65535, offset);
        else row[offset] = (colors[i]! % 65536) >> 8;
      }
    }
    row[0] = 1;
    for (let byte = row.length - 1; byte > stride; byte--) {
      row[byte] = (row[byte]! - row[byte - stride]!) & 255;
    }
    return row;
  });
  function* rows() {
    for (let y = 0; y < height; y++) yield patterns[(y * 7 + (y >> 6)) % patterns.length]!;
  }
  const deflated: Uint8Array[] = [];
  for await (const bytes of Readable.from(rows()).pipe(createDeflate())) deflated.push(bytes);
  const png = Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", header),
    chunk("IDAT", Buffer.concat(deflated)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
  await Bun.write(join(dir, `${scene}.png`), png);
  console.log(`${scene}: ${width}×${height}, ${depth}-bit, ${png.length} encoded bytes`);
}
