// Delta updates: a release can carry, beside each executable, binary diffs from earlier builds
// (`tarve release --delta-from`). A delta is gzip of: "TARVEDLT", format 1, the target size, then
// operations (1: copy <offset> <length> from the installed executable, 2: add <length> literal
// bytes, 0: end), numbers as unsigned LEB128, lengths above 0. Applying it is asynchronous and
// streams: the delta file through DecompressionStream, the installed executable and the output a
// chunk at a time, giving the event loop a turn every few milliseconds of work, so memory stays
// at a few chunks and the app's thread is never held for long. The caller checks the result
// against the release's SHA-256 and size.
import { createHash } from "node:crypto";
import { closeSync, openSync, readSync, statSync, writeSync } from "node:fs";
import { syncFileAsync } from "./update-trial";

export const DELTA_MAGIC = "TARVEDLT";
export const DELTA_FORMAT = 1;
export const DELTA_END = 0, DELTA_COPY = 1, DELTA_ADD = 2;
// 256 KiB, as a literal: esbuild keeps an unused `256 * 1024` in every bundle that imports the update API's modules.
const CHUNK = 262_144;
const TURN_MS = 4;

/** Once `TURN_MS` of work went by since the last one, a turn for whatever else the event loop has to do (input, frames). */
function pacer(): () => Promise<void> | undefined {
  let last = performance.now();
  return () => {
    if (performance.now() - last < TURN_MS) return undefined;
    return new Promise<void>(resolve => setImmediate(() => {
      last = performance.now();
      resolve();
    }));
  };
}

/** The gunzipped delta, a byte or a run at a time, refusing more than `limit` bytes in all. */
class DeltaReader {
  private chunk: Uint8Array = new Uint8Array(0);
  private at = 0;
  private total = 0;
  private readonly reader: ReadableStreamDefaultReader<Uint8Array>;

  constructor(path: string, private readonly limit: number) {
    const fd = openSync(path, "r");
    let position = 0;
    const source = new ReadableStream<Uint8Array>({
      pull(controller) {
        const buffer = new Uint8Array(CHUNK);
        const count = readSync(fd, buffer, 0, CHUNK, position);
        position += count;
        if (count > 0) controller.enqueue(buffer.subarray(0, count));
        else {
          closeSync(fd);
          controller.close();
        }
      },
      cancel() {
        closeSync(fd);
      },
    });
    this.reader = source.pipeThrough(new DecompressionStream("gzip") as unknown as TransformStream<Uint8Array, Uint8Array>).getReader();
  }

  private async fill(): Promise<boolean> {
    while (this.at >= this.chunk.length) {
      let result: Awaited<ReturnType<typeof this.reader.read>>;
      try {
        result = await this.reader.read();
      } catch {
        throw new Error("Update delta is not valid gzip");
      }
      if (result.done) return false;
      this.total += result.value.length;
      if (this.total > this.limit) throw new Error("Update delta unpacks to more than its target size allows");
      this.chunk = result.value;
      this.at = 0;
    }
    return true;
  }

  async byte(): Promise<number> {
    if (!await this.fill()) throw new Error("Update delta is truncated");
    return this.chunk[this.at++]!;
  }

  async number(): Promise<number> {
    let value = 0, scale = 1;
    for (;;) {
      const byte = this.at < this.chunk.length ? this.chunk[this.at++]! : await this.byte();
      value += (byte & 0x7f) * scale;
      if (byte < 0x80) return value;
      scale *= 128;
      if (scale > 2 ** 53) throw new Error("Update delta holds an invalid number");
    }
  }

  /** Up to `max` bytes, at least one. */
  async run(max: number): Promise<Uint8Array> {
    if (!await this.fill()) throw new Error("Update delta is truncated");
    const count = Math.min(max, this.chunk.length - this.at);
    this.at += count;
    return this.chunk.subarray(this.at - count, this.at);
  }

  /** Whether the delta ends here. */
  async ended(): Promise<boolean> {
    return !await this.fill();
  }

  async close(): Promise<void> {
    await this.reader.cancel().catch(() => {});
  }
}

/**
 * Rebuilds the new executable at `output` from the installed `base` and the gzipped delta file at
 * `delta`; resolves the SHA-256 (hex) of what it wrote and flushes it to disk. `targetSize` is the
 * size the signed release gives the executable: a delta building anything else, reading past the
 * end of `base`, holding an operation of no length or more than that size calls for, or malformed
 * is refused (and whatever was written is left for the caller to remove).
 */
export async function applyUpdateDelta(base: string, delta: string, output: string, targetSize: number): Promise<string> {
  const baseSize = statSync(base).size;
  const input = openSync(base, "r");
  let reader: DeltaReader | undefined;
  let out: number | undefined;
  try {
    // Literal bytes take one byte each and an operation a few more: twice the target and some
    // slack is more than any delta tarve release writes.
    reader = new DeltaReader(delta, targetSize * 2 + (1 << 20));
    const magic = new Uint8Array(9);
    for (let index = 0; index < 9; index++) magic[index] = await reader.byte();
    if (new TextDecoder().decode(magic.subarray(0, 8)) !== DELTA_MAGIC || magic[8] !== DELTA_FORMAT) throw new Error("Not a Tarve update delta");
    const declared = await reader.number();
    if (declared !== targetSize) throw new Error(`Update delta builds ${declared} bytes, the release's executable has ${targetSize}`);
    out = openSync(output, "w", 0o755);
    const hash = createHash("sha256");
    const buffer = new Uint8Array(CHUNK);
    const turn = pacer();
    let written = 0;
    const emit = (bytes: Uint8Array) => {
      for (let done = 0; done < bytes.length;) done += writeSync(out!, bytes, done, bytes.length - done, written + done);
      hash.update(bytes);
      written += bytes.length;
    };
    for (;;) {
      const op = await reader.number();
      if (op === DELTA_END) break;
      if (op !== DELTA_COPY && op !== DELTA_ADD) throw new Error(`Update delta has an unknown operation ${op}`);
      const offset = op === DELTA_COPY ? await reader.number() : 0;
      const length = await reader.number();
      if (length === 0) throw new Error("Update delta holds an operation of no length");
      if (length > targetSize - written) throw new Error("Update delta writes past the release's executable size");
      if (op === DELTA_COPY && (offset > baseSize || length > baseSize - offset)) throw new Error("Update delta reads past the installed executable");
      for (let left = length, position = offset; left > 0;) {
        const bytes = op === DELTA_COPY ? buffer.subarray(0, readSync(input, buffer, 0, Math.min(CHUNK, left), position)) : await reader.run(Math.min(CHUNK, left));
        if (bytes.length === 0) throw new Error("The installed executable is shorter than it was");
        emit(bytes);
        position += bytes.length;
        left -= bytes.length;
        await turn();
      }
    }
    if (!await reader.ended()) throw new Error("Update delta has data after its end");
    if (written !== targetSize) throw new Error("Update delta is incomplete");
    closeSync(out);
    out = undefined;
    await syncFileAsync(output);
    return hash.digest("hex");
  } finally {
    await reader?.close();
    closeSync(input);
    if (out !== undefined) closeSync(out);
  }
}

/** SHA-256 (hex) of the file at `path`, read a chunk at a time with turns for the event loop. */
export async function sha256File(path: string): Promise<string> {
  const hash = createHash("sha256");
  const fd = openSync(path, "r");
  try {
    const buffer = new Uint8Array(CHUNK);
    const turn = pacer();
    for (let position = 0; ;) {
      const count = readSync(fd, buffer, 0, CHUNK, position);
      if (count <= 0) break;
      hash.update(buffer.subarray(0, count));
      position += count;
      await turn();
    }
  } finally {
    closeSync(fd);
  }
  return hash.digest("hex");
}

/** SHA-256 (hex) of the file at `path`, synchronously: for a process about to exit. */
export function sha256FileSync(path: string): string {
  const hash = createHash("sha256");
  const fd = openSync(path, "r");
  try {
    const buffer = new Uint8Array(CHUNK * 4);
    for (let position = 0; ;) {
      const count = readSync(fd, buffer, 0, buffer.length, position);
      if (count <= 0) break;
      hash.update(buffer.subarray(0, count));
      position += count;
    }
  } finally {
    closeSync(fd);
  }
  return hash.digest("hex");
}
