// Runs under Bun, as a Node.js executable and as a txiki.js executable (bench-seam.ts): the JS cost
// of the native boundary's current paths. Events: the records native queues (TARVE_SEAM_FIXTURES,
// written by native/src/tests/seam_bench.rs) drained by the app's receive path, with a stand-in for
// tarve_poll_events that copies them out as it does. Crossing: the same records queued in the
// library (native/src/bridge/seam_entry.rs, built with --features seam-bench) and taken through
// the FFI a call per event, as before batches, or in batches. Image sends: serializeImageSource
// and the wire frame, then tarve_send itself, which reads the whole frame (and the byte handle it
// names) before it finds no app started; once with the bytes as base64 in the frame
// (TARVE_WIRE=json, a host without byte handles), once put into native by handle, and again for
// the same source mounted again. Pastes: the event polled and dispatched to onPaste, its pixels as
// base64 in the event, or taken from the byte handle native left them under.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { NativeCommand, NativeEvent } from "../packages/core/src/protocol";
import type { PastePayload } from "../packages/core/src/jsx-runtime";
import type { Handlers } from "../packages/core/src/reconciler/handlers";
import { assertNativeAbiVersion, drainNativeEvents } from "../packages/core/src/bridge/index";
import { NativeEventReader, type PolledNativeEvent } from "../packages/core/src/bridge/events";
import { openLibrary, ownLibraryPath } from "../packages/core/src/bridge/binding";
import { encodeCommand, WireWriter } from "../packages/core/src/bridge/wire";
import { serializeImageSource, type ImageSource } from "../packages/core/src/components/image";
import { createElementDispatcher, type ElementEvent } from "../packages/core/src/app/element-events";
import { detectFfi } from "../packages/core/src/plugins/ffi";
import { setRawBytePayloads, type ByteHandles } from "../packages/core/src/bridge/bytes";
import { runtimeHost } from "../packages/core/src/host/index";

export interface Stat { best: number; median: number }
export interface SeamReport {
  runtime: string;
  /** ns per event. */
  events: { name: string; count: number; bytes: number; drain: Stat; copy: Stat }[];
  /**
   * ns per event through the library's FFI. burst: every record queued, then drained; single:
   * each queued alone and drained; queue: the queueing alone, which `single` includes.
   */
  crossing: { name: string; count: number; burstOne: Stat; burstBatch: Stat; singleOne: Stat; singleBatch: Stat; queue: Stat }[];
  /** ms per image; `frame` is the bytes tarve_send gets. */
  send: { name: string; frame: number; serialize: Stat; wire: Stat; js: Stat; send: Stat }[];
  /** ms per paste; `event` is the bytes tarve_poll_events copies out. */
  paste: { name: string; event: number; poll: Stat; dispatch: Stat; js: Stat; copy: Stat }[];
  /** ns per call. */
  ffi: { name: string; call: Stat }[];
}

type Receive = typeof drainNativeEvents;
/** The app's receive path for each record format native can queue: one reader takes both. */
const RECEIVE: Record<string, Receive> = { json: drainNativeEvents, binary: drainNativeEvents };

const ROUNDS = Number(process.env.TARVE_SEAM_ROUNDS) || 0;
const EVENT_ROUNDS = ROUNDS || 21;
const BYTE_ROUNDS = ROUNDS || 7;
const EVENTS_PER_ROUND = 8192;
const FFI_CALLS = 100_000;
const MB = 1024 * 1024;
/** What BunFfiBridge polls into before an event outgrows it. */
const POLL_BUFFER = 64 * 1024;
const NO_APP = "App not started";
const fixtures = process.env.TARVE_SEAM_FIXTURES ?? "tests/fixtures/seam";
const now = () => performance.now();

function stat(values: number[]): Stat {
  const sorted = [...values].sort((a, b) => a - b);
  return { best: sorted[0]!, median: sorted[sorted.length >> 1]! };
}

/** Each stage's best and median over `timed` rounds, after `warmup` untimed ones. */
function measure<K extends string>(timed: number, warmup: number, run: () => Record<K, number>): Record<K, Stat> {
  for (let round = 0; round < warmup; round++) run();
  const samples = {} as Record<K, number[]>;
  for (let round = 0; round < timed; round++) {
    const stages = run();
    for (const key in stages) (samples[key] ??= []).push(stages[key]);
  }
  const stats = {} as Record<K, Stat>;
  for (const key in samples) stats[key] = stat(samples[key]);
  return stats;
}

interface Records { data: Uint8Array; starts: number[]; lengths: number[] }

/** A fixture: records of a u32 LE length and that many bytes. */
function readRecords(path: string): Records {
  const data = new Uint8Array(readFileSync(path));
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const records: Records = { data, starts: [], lengths: [] };
  for (let at = 0; at < data.length;) {
    const length = view.getUint32(at, true);
    records.starts.push(at + 4);
    records.lengths.push(length);
    at += 4 + length;
    if (at > data.length) throw new Error(`bench:seam: ${path} ends inside a record`);
  }
  return records;
}

/**
 * tarve_poll_events over `records`: copies out the next ones that fit, as native lays a batch out
 * (each after its length and whether it emptied the queue, padded to 8 bytes), or asks for room
 * for one, or reports none left.
 */
function feeder(records: Records) {
  const starts = [0];
  for (const length of records.lengths) starts.push(starts[starts.length - 1]! + 8 + ((length + 7) & ~7));
  const data = new Uint8Array(starts[starts.length - 1]!);
  const view = new DataView(data.buffer);
  const count = records.lengths.length;
  records.lengths.forEach((length, index) => {
    view.setUint32(starts[index]!, length, true);
    view.setUint32(starts[index]! + 4, index === count - 1 ? 1 : 0, true);
    data.set(records.data.subarray(records.starts[index], records.starts[index]! + length), starts[index]! + 8);
  });
  let next = 0;
  return {
    reset() { next = 0; },
    poll(buffer: Uint8Array, capacity: number): number {
      if (next === count) return 0;
      const start = starts[next]!;
      let end = next;
      while (end < count && starts[end + 1]! - start <= capacity) end++;
      if (end === next) return -(starts[next + 1]! - start);
      buffer.set(data.subarray(start, starts[end]));
      next = end;
      return starts[end]! - start;
    },
  };
}

function same(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length
    && keys.every(key => same((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key]));
}

function pattern(length: number): Uint8Array {
  const bytes = new Uint8Array(length);
  for (let index = 0; index < length; index++) bytes[index] = (index * 31 + 7) & 255;
  return bytes;
}

const pollError = () => new Error("bench:seam: the stand-in poll cannot fail");

function events(): SeamReport["events"] {
  const directory = join(fixtures, "events");
  const files = readdirSync(directory).map(String).filter(name => name.endsWith(".events")).sort();
  if (!files.length) throw new Error(`bench:seam: no event fixtures in ${directory}`);
  const formats = new Map<string, string[]>();
  for (const file of files) {
    const [, type, format] = /^(\w+)\.(\w+)\.events$/.exec(file) ?? [];
    if (!type || !format) throw new Error(`bench:seam: ${file} is not <type>.<format>.events`);
    if (!RECEIVE[format]) throw new Error(`bench:seam: no receive path for the ${format} format of ${file} (RECEIVE in bench-seam-entry.ts)`);
    formats.set(type, [...formats.get(type) ?? [], format]);
  }
  const report: SeamReport["events"] = [];
  let sink = 0;
  const onEvent = (event: NativeEvent) => { sink += event.type.length; };
  for (const [type, names] of formats) {
    let decoded: NativeEvent[] | undefined;
    const cases = names.map(format => {
      const file = `${type}.${format}.events`;
      const receive = RECEIVE[format]!;
      const records = readRecords(join(directory, file));
      const count = records.lengths.length;
      const feed = feeder(records);
      // As BunFfiBridge keeps one: a pass starts from the first record, which defines its strings.
      const decoder = new NativeEventReader();
      let buffer: Uint8Array<ArrayBufferLike> = new Uint8Array(POLL_BUFFER);
      // What the app gets, checked against the type and against every other format's events.
      const received: NativeEvent[] = [];
      buffer = receive(buffer, feed.poll, pollError, event => received.push(event), decoder);
      if (received.length !== count || received.some(event => event.type !== type)) {
        throw new Error(`bench:seam: ${file} did not decode to ${count} ${type} events`);
      }
      if (decoded && !same(decoded, received)) throw new Error(`bench:seam: ${file} decodes to other events than another format of ${type}`);
      decoded = received;
      const passes = Math.ceil(EVENTS_PER_ROUND / count);
      const perEvent = 1e6 / (passes * count);
      return {
        format,
        count,
        bytes: records.lengths.reduce((sum, length) => sum + length, 0) / count,
        drain() {
          const start = now();
          for (let pass = 0; pass < passes; pass++) {
            feed.reset();
            buffer = receive(buffer, feed.poll, pollError, onEvent, decoder);
          }
          return (now() - start) * perEvent;
        },
        copy() {
          const start = now();
          for (let pass = 0; pass < passes; pass++) {
            feed.reset();
            while (feed.poll(buffer, buffer.length) > 0);
          }
          return (now() - start) * perEvent;
        },
      };
    });
    // A type's formats take turns within every round, first one rotating, so outside load hits them alike.
    let round = 0;
    const stats = measure(EVENT_ROUNDS, 5, () => {
      const times: Record<string, number> = {};
      for (let index = 0; index < cases.length; index++) {
        const item = cases[(index + round) % cases.length]!;
        times[`${item.format} drain`] = item.drain();
        times[`${item.format} copy`] = item.copy();
      }
      round++;
      return times;
    });
    for (const { format, count, bytes } of cases) {
      report.push({ name: `${type}.${format}`, count, bytes, drain: stats[`${format} drain`]!, copy: stats[`${format} copy`]! });
    }
  }
  if (sink === 0) throw new Error("bench:seam: no events received");
  return report;
}

const library = openLibrary(ownLibraryPath("bench:seam"));
assertNativeAbiVersion(library.symbols.tarve_abi_version());

function lastError(): string {
  const bytes = new Uint8Array(4096);
  const length = library.symbols.tarve_last_error(bytes, bytes.length);
  return new TextDecoder().decode(bytes.subarray(0, Math.max(0, length)));
}

/**
 * The library's byte handles as BunFfiBridge binds them. `releaseAll` releases what was put since
 * the last call (a round's new sources), as the app's collector would once they are gone.
 */
function libraryHandles() {
  const symbols = library.symbols;
  const put: number[] = [];
  const handles: ByteHandles = {
    put(bytes) {
      const handle = symbols.tarve_bytes_put(bytes, bytes.byteLength) >>> 0;
      if (handle === 0) throw new Error(`bench:seam: tarve_bytes_put failed: ${lastError()}`);
      put.push(handle);
      return handle;
    },
    take(handle, length) {
      const bytes = new Uint8Array(length);
      if (symbols.tarve_bytes_take(handle, bytes, length) !== length) throw new Error(`bench:seam: tarve_bytes_take failed: ${lastError()}`);
      return bytes;
    },
    release: handle => { symbols.tarve_bytes_release(handle); },
  };
  return { handles, releaseAll: () => { for (const handle of put.splice(0)) symbols.tarve_bytes_release(handle); } };
}

/** RGBA sizes in MB with their dimensions. */
const RGBA = [[1, 512, 512], [8, 2048, 1024], [32, 4096, 2048]] as const;

function send(): SeamReport["send"] {
  const report: SeamReport["send"] = [];
  const store = libraryHandles();
  for (const path of ["base64", "handle"] as const) {
    // One writer for every send, as BunFfiBridge keeps; with TARVE_WIRE=json it writes no frames
    // at all, but its JSON carries the same base64.
    const writer = new WireWriter();
    if (path === "handle") writer.byteHandles = store.handles;
    // As BunFfiBridge sets it for its wire.
    setRawBytePayloads(path === "handle");
    for (const kind of ["rgba", "encoded"] as const) {
      for (const [size, width, height] of RGBA) {
        const bytes = pattern(size * MB);
        const newSource = (): ImageSource => kind === "rgba" ? { rgba: bytes, width, height } : { bytes, mediaType: "image/png" };
        let frame = 0;
        const sendOnce = (source: ImageSource) => {
          const start = now();
          const serialized = serializeImageSource(source);
          const serializedAt = now();
          if (!("image" in serialized)) throw new Error("bench:seam: image bytes serialized as a path");
          const command: NativeCommand = { type: "mutate", mutations: [{ type: "create", node: {
            id: "gallery/k:photo", kind: "image", style: { width: 320, height: 240 }, children: [], image: serialized.image, fit: "cover",
          } }] };
          // BunFfiBridge.send: the frame, tarve_send, then the grown buffer dropped.
          const wireStart = now();
          const out = encodeCommand(command, writer);
          const encoded = now();
          const code = library.symbols.tarve_send(out.bytes, out.length);
          const sent = now();
          frame = out.length;
          out.release();
          out.releaseSent();
          const released = now();
          if (code !== -1) throw new Error(`bench:seam: tarve_send returned ${code} with no app started`);
          const wire = encoded - wireStart + released - sent;
          return { serialize: serializedAt - start, wire, js: serializedAt - start + wire, send: sent - encoded };
        };
        // A new source object each time: serializeImageSource remembers the last one's result.
        const stats = measure(BYTE_ROUNDS, 1, () => {
          const stages = sendOnce(newSource());
          store.releaseAll();
          return stages;
        });
        // tarve_send read the frame and the handle it names, then found no app started.
        let error = lastError();
        if (error !== NO_APP) throw new Error(`bench:seam: tarve_send stopped before the host: ${error}`);
        report.push({ name: `${kind} ${size} MB ${path}`, frame, ...stats });
        // The same source mounted again: its payload is cached, and its handle already in native.
        const source = newSource();
        const remount = measure(BYTE_ROUNDS, 1, () => sendOnce(source));
        store.releaseAll();
        error = lastError();
        if (error !== NO_APP) throw new Error(`bench:seam: tarve_send stopped before the host: ${error}`);
        report.push({ name: `${kind} ${size} MB ${path} remount`, frame, ...remount });
      }
    }
  }
  return report;
}

/**
 * The paste event as serde_json writes it (keys sorted), checked against the ones native queued:
 * `rgba` is base64, or the handle native left the pixels under and their length.
 */
function pasteJson(id: string, width: number, height: number, rgba: string | { handle: number; length: number }): string {
  const value = typeof rgba === "string" ? `"${rgba}"` : `{"handle":${rgba.handle},"length":${rgba.length}}`;
  return `{"id":${JSON.stringify(id)},"image":{"height":${height},"rgba":${value},"width":${width}},"type":"paste"}`;
}

function paste(): SeamReport["paste"] {
  let id = "";
  for (const format of ["json", "handle"]) {
    const reference = readRecords(join(fixtures, `paste.${format}.events`));
    const referenceText = new TextDecoder().decode(reference.data.subarray(reference.starts[0], reference.starts[0]! + reference.lengths[0]!));
    const event = JSON.parse(referenceText) as { id: string; image: { width: number; height: number; rgba: string | { handle: number; length: number } } };
    if (pasteJson(event.id, event.image.width, event.image.height, event.image.rgba) !== referenceText) {
      throw new Error(`bench:seam: native lays the ${format} paste event out differently than pasteJson`);
    }
    id = event.id;
  }
  const store = libraryHandles();
  const dispatch = createElementDispatcher((_event, _id, handler, ...args) => { handler(...args); return true; }, () => undefined, () => {});
  let payload: PastePayload | undefined;
  const handlers: Handlers = { onPaste: received => { payload = received; } };
  const decoder = new NativeEventReader();
  const report: SeamReport["paste"] = [];
  const encoder = new TextEncoder();
  for (const path of ["base64", "handle"] as const) {
    for (const [size, width, height] of RGBA.slice(1)) {
      const pixels = pattern(size * MB);
      const base64 = path === "base64" ? Buffer.from(pixels.buffer, pixels.byteOffset, pixels.byteLength).toString("base64") : "";
      /** The event native queues: the pixels in it, or under a handle it left them under (put here, untimed). */
      const queued = () => encoder.encode(pasteJson(id, width, height, path === "base64" ? base64 : { handle: store.handles.put(pixels), length: pixels.length }));
      let length = 0;
      const stats = measure(BYTE_ROUNDS, 1, () => {
        let event: NativeEvent | undefined;
        payload = undefined;
        const data = queued();
        length = data.length;
        const feed = feeder({ data, starts: [0], lengths: [data.length] });
        // A bridge that has polled nothing this large yet.
        const buffer = new Uint8Array(POLL_BUFFER);
        const start = now();
        drainNativeEvents(buffer, feed.poll, pollError, received => { event = received; }, decoder, path === "handle" ? store.handles : undefined);
        const polled = now();
        dispatch(event as ElementEvent, handlers);
        const dispatched = now();
        // The copy alone: the event's out of the stand-in, or the pixels' out of their handle.
        let copyStart: number, copyEnd: number;
        if (path === "base64") {
          feed.reset();
          copyStart = now();
          let copied = new Uint8Array(POLL_BUFFER);
          const needed = feed.poll(copied, copied.length);
          copied = new Uint8Array(-needed);
          feed.poll(copied, copied.length);
          copyEnd = now();
        } else {
          const handle = store.handles.put(pixels);
          copyStart = now();
          store.handles.take(handle, pixels.length);
          copyEnd = now();
        }
        const got = payload as PastePayload | undefined;
        if (got?.kind !== "image" || got.rgba.byteLength !== pixels.length || [0, pixels.length >> 1, pixels.length - 1].some(at => got.rgba[at] !== pixels[at])) {
          throw new Error("bench:seam: onPaste did not get the pasted pixels");
        }
        return { poll: polled - start, dispatch: dispatched - polled, js: dispatched - start, copy: copyEnd - copyStart };
      });
      store.releaseAll();
      report.push({ name: `paste ${size} MB ${path}`, event: length, ...stats });
    }
  }
  return report;
}

function ffi(): SeamReport["ffi"] {
  const buffer = new Uint8Array(POLL_BUFFER);
  const poll = library.symbols.tarve_poll_events;
  if (poll(buffer, buffer.length) !== -1 || lastError() !== NO_APP) throw new Error("bench:seam: tarve_poll_events did not report that no app started");
  const { call } = measure(BYTE_ROUNDS, 1, () => {
    const start = now();
    for (let index = 0; index < FFI_CALLS; index++) poll(buffer, buffer.length);
    return { call: (now() - start) * 1e6 / FFI_CALLS };
  });
  return [{ name: "tarve_poll_events, no app (-1)", call }];
}

type Poll = (buffer: Uint8Array<ArrayBufferLike>, capacity: number) => number;

/** The library's own event queue for this bench (native/src/bridge/seam_entry.rs). */
function seamQueue(): { queue: (records: Uint8Array) => number; pollEvent: Poll; pollEvents: Poll } {
  const path = ownLibraryPath("bench:seam");
  const definitions = {
    tarve_seam_queue: { args: ["buffer", "u32"], returns: "i32" },
    tarve_seam_poll_event: { args: ["buffer", "u32"], returns: "i32" },
    tarve_seam_poll_events: { args: ["buffer", "u32"], returns: "i32" },
  } as const;
  let symbols: Record<string, (buffer: Uint8Array<ArrayBufferLike>, length: number) => number>;
  try {
    symbols = runtimeHost().ffi.open(path, definitions).symbols as typeof symbols;
  } catch (error) {
    throw new Error(`bench:seam: ${path} has no seam-bench entry points; build it with cargo build --release --features seam-bench (${error instanceof Error ? error.message : String(error)})`);
  }
  // As BunFfiBridge passes its library's: a call per poll, each call site seeing one function.
  return {
    queue: records => symbols.tarve_seam_queue!(records, records.length),
    pollEvent: (buffer, capacity) => symbols.tarve_seam_poll_event!(buffer, capacity),
    pollEvents: (buffer, capacity) => symbols.tarve_seam_poll_events!(buffer, capacity),
  };
}

/** The receive path before batches: a tarve_poll_event call per event, read where it was copied. */
function pollOneEvent(initialBuffer: Uint8Array<ArrayBufferLike>, poll: Poll, error: () => Error, reader: NativeEventReader): PolledNativeEvent {
  let buffer = initialBuffer;
  for (;;) {
    const length = poll(buffer, buffer.length);
    if (length < -1) {
      buffer = new Uint8Array(-length);
      continue;
    }
    if (length === 0) return { buffer };
    if (length < 0) throw error();
    return { buffer, event: reader.read(buffer, 0, length) };
  }
}

function drainOneByOne(initialBuffer: Uint8Array<ArrayBufferLike>, poll: Poll, error: () => Error, onEvent: (event: NativeEvent) => void, reader: NativeEventReader): Uint8Array<ArrayBufferLike> {
  let buffer = initialBuffer;
  for (;;) {
    const result = pollOneEvent(buffer, poll, error, reader);
    buffer = result.buffer;
    if (!result.event) return buffer;
    onEvent(result.event);
  }
}

function crossing(): SeamReport["crossing"] {
  const seam = seamQueue();
  const directory = join(fixtures, "events");
  const files = readdirSync(directory).map(String).filter(name => name.endsWith(".events")).sort();
  const error = () => new Error(`bench:seam: ${lastError()}`);
  const report: SeamReport["crossing"] = [];
  let sink = 0;
  const onEvent = (event: NativeEvent) => { sink += event.type.length; };
  for (const file of files) {
    const records = readRecords(join(directory, file));
    const count = records.lengths.length;
    const queue = (bytes: Uint8Array) => { if (seam.queue(bytes) < 0) throw error(); };
    // Each record with its length, as the fixture holds it: what one queue call takes alone.
    const each = records.starts.map((start, index) => records.data.subarray(start - 4, start + records.lengths[index]!));
    // A reader and a buffer per path, as a bridge keeps them: each reads every pass in order.
    const one = { reader: new NativeEventReader(), buffer: new Uint8Array(POLL_BUFFER) as Uint8Array<ArrayBufferLike> };
    const batched = { reader: new NativeEventReader(), buffer: new Uint8Array(POLL_BUFFER) as Uint8Array<ArrayBufferLike> };
    const drainOne = (into = onEvent) => { one.buffer = drainOneByOne(one.buffer, seam.pollEvent, error, into, one.reader); };
    const drainBatched = (into = onEvent) => { batched.buffer = drainNativeEvents(batched.buffer, seam.pollEvents, error, into, batched.reader); };
    const oneEvents: NativeEvent[] = [];
    const batchedEvents: NativeEvent[] = [];
    queue(records.data);
    drainOne(event => oneEvents.push(event));
    queue(records.data);
    drainBatched(event => batchedEvents.push(event));
    if (oneEvents.length !== count || !same(oneEvents, batchedEvents)) throw new Error(`bench:seam: ${file} crossed as other events in batches`);
    const passes = Math.ceil(EVENTS_PER_ROUND / count);
    const perEvent = 1e6 / (passes * count);
    const burst = (drain: () => void) => {
      let total = 0;
      for (let pass = 0; pass < passes; pass++) {
        queue(records.data);
        const start = now();
        drain();
        total += now() - start;
      }
      return total * perEvent;
    };
    const single = (drain: () => void) => {
      const start = now();
      for (let pass = 0; pass < passes; pass++) {
        for (const record of each) {
          queue(record);
          drain();
        }
      }
      return (now() - start) * perEvent;
    };
    const queueAlone = () => {
      let total = 0;
      for (let pass = 0; pass < passes; pass++) {
        const start = now();
        for (const record of each) queue(record);
        total += now() - start;
        drainBatched();
      }
      return total * perEvent;
    };
    const stages: [keyof SeamReport["crossing"][number], () => number][] = [
      ["burstOne", () => burst(drainOne)],
      ["burstBatch", () => burst(drainBatched)],
      ["singleOne", () => single(drainOne)],
      ["singleBatch", () => single(drainBatched)],
      ["queue", queueAlone],
    ];
    // Every stage runs in every round, the first one rotating, so outside load hits them alike.
    let round = 0;
    const stats = measure(EVENT_ROUNDS, 5, () => {
      const times: Record<string, number> = {};
      for (let index = 0; index < stages.length; index++) {
        const [name, run] = stages[(index + round) % stages.length]!;
        times[name] = run();
      }
      round++;
      return times;
    });
    const [, type, format] = /^(\w+)\.(\w+)\.events$/.exec(file) ?? [];
    report.push({
      name: `${type}.${format}`, count,
      burstOne: stats.burstOne!, burstBatch: stats.burstBatch!, singleOne: stats.singleOne!, singleBatch: stats.singleBatch!, queue: stats.queue!,
    });
  }
  if (sink === 0) throw new Error("bench:seam: no events crossed");
  return report;
}

const backend = detectFfi().backend;
if (!backend) throw new Error("bench:seam: this runtime has no FFI");
const report: SeamReport = { runtime: backend, events: events(), crossing: crossing(), send: send(), paste: paste(), ffi: ffi() };
const out = process.argv[2];
if (out) writeFileSync(out, JSON.stringify(report));
else console.log(JSON.stringify(report, null, 2));
