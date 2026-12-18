// `tarve release --delta-from`: the binary diff from an earlier build to the new one, in the
// format src/update-delta.ts applies. rsync-style: the earlier build is indexed by a rolling
// hash of each BLOCK-byte block; the new build is scanned byte by byte for blocks it shares
// (at any offset, so data shifted by an edit is still found), each match is grown both ways,
// and what matches nothing is stored literally. A Tarve executable keeps the JS runtime and
// the native library apart from the app's code, so an app-only release shares nearly all of it.
import { gzipSync } from "node:zlib";
import { DELTA_ADD, DELTA_COPY, DELTA_END, DELTA_FORMAT, DELTA_MAGIC } from "./src/update-delta";

const BLOCK = 512;
const BASE = 0x01000193;

function leb128(value: number): number[] {
  const out: number[] = [];
  for (;;) {
    const low = value % 128;
    value = Math.floor(value / 128);
    if (value === 0) { out.push(low); return out; }
    out.push(low | 0x80);
  }
}

/** BASE^(BLOCK-1) mod 2^32: the weight of the byte leaving the window. */
const OUTGOING = (() => {
  let power = 1;
  for (let index = 1; index < BLOCK; index++) power = Math.imul(power, BASE);
  return power;
})();

function blockHash(bytes: Uint8Array, at: number): number {
  let hash = 0;
  for (let index = 0; index < BLOCK; index++) hash = (Math.imul(hash, BASE) + bytes[at + index]!) | 0;
  return hash;
}

/** The gzipped delta that turns `base` into `target`. */
export function createUpdateDelta(base: Uint8Array, target: Uint8Array): Uint8Array {
  const index = new Map<number, number>();
  for (let at = 0; at + BLOCK <= base.length; at += BLOCK) {
    const hash = blockHash(base, at);
    if (!index.has(hash)) index.set(hash, at);
  }
  const parts: Uint8Array[] = [new TextEncoder().encode(DELTA_MAGIC), Uint8Array.of(DELTA_FORMAT), Uint8Array.from(leb128(target.length))];
  const literal = (from: number, to: number) => {
    if (to > from) parts.push(Uint8Array.from([DELTA_ADD, ...leb128(to - from)]), target.subarray(from, to));
  };
  let literalStart = 0;
  let at = 0;
  let hash = target.length >= BLOCK ? blockHash(target, 0) : 0;
  while (at + BLOCK <= target.length) {
    const candidate = index.get(hash);
    if (candidate !== undefined && base.subarray(candidate, candidate + BLOCK).every((byte, offset) => byte === target[at + offset])) {
      let from = at, source = candidate;
      while (from > literalStart && source > 0 && base[source - 1] === target[from - 1]) { from--; source--; }
      let end = at + BLOCK, sourceEnd = candidate + BLOCK;
      while (end < target.length && sourceEnd < base.length && base[sourceEnd] === target[end]) { end++; sourceEnd++; }
      literal(literalStart, from);
      parts.push(Uint8Array.from([DELTA_COPY, ...leb128(source), ...leb128(end - from)]));
      literalStart = at = end;
      if (at + BLOCK <= target.length) hash = blockHash(target, at);
      continue;
    }
    if (at + BLOCK < target.length) hash = (Math.imul(hash - Math.imul(target[at]!, OUTGOING), BASE) + target[at + BLOCK]!) | 0;
    at++;
  }
  literal(literalStart, target.length);
  parts.push(Uint8Array.of(DELTA_END));
  return new Uint8Array(gzipSync(Buffer.concat(parts), { level: 9 }));
}
