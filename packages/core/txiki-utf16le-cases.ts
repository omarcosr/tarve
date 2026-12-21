/**
 * What Buffer's and TextDecoder's UTF-16LE give for strings Windows APIs hand over, so txiki-build.test.ts
 * can compare the txiki.js shims, run inside txiki.js and Node.js, with Bun's and Node's own.
 */
const ENCODINGS = ["utf16le", "utf-16le", "ucs2", "ucs-2"] as const;
type Encoding = typeof ENCODINGS[number];
interface Bytes extends Uint8Array {
  toString(encoding?: Encoding, start?: number, end?: number): string;
  write(value: string, offset?: number, encoding?: Encoding): number;
}
interface BufferClass {
  from(value: string, encoding?: Encoding): Bytes;
  from(value: ArrayBuffer, offset?: number, length?: number): Bytes;
  alloc(size: number, fill?: number): Bytes;
  byteLength(value: string, encoding?: Encoding): number;
}
type DecoderClass = new (label?: string, options?: { fatal?: boolean; ignoreBOM?: boolean }) => { decode(input?: ArrayBuffer | ArrayBufferView, options?: { stream?: boolean }): string };

const mixed = "héllo wörld ✓ € 😀 👍🏽 ".repeat(2800);
const STRINGS = [
  "", "a", "hello", "héllo wörld", "€✓½ ÿĀ", "😀 emoji 👍🏽", "\ud800", "\udc00", "x\ud800y", "\udbff\udbff\udfff", "a\udfff\ud800b",
  "a\u0000b\u0000", "\u0000", "\ufeffBOM", "\ufeff", "\ufeff\ufeffx", "\uffff\ufffe",
  // Past the 65535 arguments a QuickJS call takes, and surrogate pairs across 4096 and 32768 code units.
  `${mixed}\ud800${mixed.slice(0, 1001)}\udfff`, `${"a".repeat(0x7fff)}😀b`, `${"a".repeat(4095)}😀b`,
];

/** Bytes whose slice returns a view, as Node's Buffer's does. */
class ViewSlice extends Uint8Array {
  override slice(start?: number, end?: number): Uint8Array<ArrayBuffer> {
    return this.subarray(start, end) as Uint8Array<ArrayBuffer>;
  }
}

/** Code units or bytes in hex, or their count and FNV-1a hash when long. */
function show(value: string | Uint8Array): string {
  const length = value.length;
  const at = typeof value === "string" ? (index: number) => value.charCodeAt(index) : (index: number) => value[index]!;
  if (length <= 64) {
    let hex = "";
    for (let index = 0; index < length; index++) hex += `${at(index).toString(16)} `;
    return hex;
  }
  let hash = 0x811c9dc5;
  for (let index = 0; index < length; index++) hash = Math.imul(hash ^ at(index), 0x01000193) >>> 0;
  return `${length}:${hash.toString(16)}`;
}

function attempt(run: () => string): string {
  try {
    return run();
  } catch (error) {
    return (error as Error).name;
  }
}

/** Results by case name. */
export function utf16leResults(Buffer: BufferClass, Decoder: DecoderClass): Record<string, string | number> {
  const results: Record<string, string | number> = {};
  for (const [index, text] of STRINGS.entries()) {
    const name = `${index} `;
    for (const encoding of text.length > 64 ? ENCODINGS.slice(0, 1) : ENCODINGS) {
      results[`${name}from ${encoding}`] = show(Buffer.from(text, encoding));
      results[`${name}byteLength ${encoding}`] = Buffer.byteLength(text, encoding);
    }
    const bytes = Buffer.from(text, "utf16le");
    results[`${name}toString`] = show(bytes.toString("utf16le"));
    results[`${name}toString ucs2 3..`] = show(bytes.toString("ucs2", 3));
    const target = Buffer.alloc(Math.min(bytes.length + 3, 101), 0xaa);
    results[`${name}write at 1`] = `${target.write(text, 1, "utf16le")} ${show(target)}`;
    // The same bytes one byte in, and with one more byte.
    const padded = new Uint8Array(bytes.length + 3);
    padded.set(bytes, 1);
    results[`${name}toString odd offset`] = show(Buffer.from(padded.buffer, 1, bytes.length).toString("utf16le"));
    results[`${name}toString odd length`] = show(Buffer.from(padded.buffer, 1, bytes.length + 1).toString("utf16le"));
    results[`${name}toString start 1`] = show(Buffer.from(padded.buffer).toString("utf16le", 1, bytes.length + 1));
    for (const [label, input] of [["", bytes], [" odd offset", padded.subarray(1, bytes.length + 1)], [" odd length", padded.subarray(1, bytes.length + 2)], [" slice view", new ViewSlice(padded.buffer, 1, bytes.length)]] as const) {
      results[`${name}decode${label}`] = attempt(() => show(new Decoder("utf-16le").decode(input)));
      results[`${name}decode ignoreBOM${label}`] = attempt(() => show(new Decoder("utf-16", { ignoreBOM: true }).decode(input)));
      results[`${name}decode fatal${label}`] = attempt(() => show(new Decoder("utf-16le", { fatal: true }).decode(input)));
      results[`${name}decode ArrayBuffer${label}`] = attempt(() => show(new Decoder("utf-16le").decode(new Uint8Array(input).buffer)));
      results[`${name}decode DataView${label}`] = attempt(() => show(new Decoder("utf-16le").decode(new DataView(input.buffer, input.byteOffset, input.byteLength))));
      // Chunks of an odd size split code units and surrogate pairs.
      results[`${name}decode stream${label}`] = attempt(() => {
        const decoder = new Decoder("utf-16le");
        const size = input.length > 1000 ? 4097 : 3;
        let out = "";
        for (let at = 0; at < input.length; at += size) out += decoder.decode(input.subarray(at, at + size), { stream: true });
        return show(out + decoder.decode());
      });
    }
  }
  return results;
}
