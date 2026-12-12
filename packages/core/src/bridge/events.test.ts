import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { NativeEvent } from "../protocol";
import { NativeEventReader } from "./events";
import { drainNativeEvents } from "./index";

const fixtures = join(import.meta.dir, "../../../../tests/fixtures");

/** A fixture's records: a u32 LE length and that many bytes each (native/src/event/tests.rs). */
function records(path: string): Uint8Array[] {
  const data = new Uint8Array(readFileSync(path));
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  const out: Uint8Array[] = [];
  for (let at = 0; at < data.length; at += 4 + view.getUint32(at, true)) {
    out.push(data.subarray(at + 4, at + 4 + view.getUint32(at, true)));
  }
  return out;
}

/** A batch entry's size: its length, a flag, then the event padded to 8 (tarve_poll_events). */
const entry = (record: Uint8Array) => 8 + ((record.length + 7) & ~7);

/**
 * Every record of a file in batches as tarve_poll_events copies them out, read in order through
 * one reader, as BunFfiBridge does. A bridge buffer of `capacity` bytes: one smaller than most
 * records grows as a large event asks it to.
 */
function received(path: string, capacity: number): NativeEvent[] {
  const queued = records(path);
  const events: NativeEvent[] = [];
  let next = 0;
  drainNativeEvents(new Uint8Array(capacity), (buffer, room) => {
    const view = new DataView(buffer.buffer, buffer.byteOffset);
    let written = 0;
    for (; next < queued.length && entry(queued[next]!) <= room - written; next++) {
      const record = queued[next]!;
      view.setUint32(written, record.length, true);
      view.setUint32(written + 4, next === queued.length - 1 ? 1 : 0, true);
      buffer.set(record, written + 8);
      written += entry(record);
    }
    return written || (next < queued.length ? -entry(queued[next]!) : 0);
  }, () => new Error("poll failed"), event => events.push(event), new NativeEventReader());
  return events;
}

describe("native event records", () => {
  test("the golden records are the objects their JSON parses to: nulls, negative zero, windows, shared slots", () => {
    const json = received(join(fixtures, "events/golden.json.events"), 16);
    const binary = received(join(fixtures, "events/golden.binary.events"), 16);
    expect(json).toHaveLength(15);
    expect(binary).toStrictEqual(json);
    expect(received(join(fixtures, "events/golden.binary.events"), 64 * 1024)).toStrictEqual(json);
    // toStrictEqual compares numbers as Object.is does; these are the ones JSON writes oddly.
    expect(Object.is((binary[0] as { y: number }).y, -0)).toBe(true);
    expect(binary[1]).toMatchObject({ x: 1e21, y: 0.1 });
    expect(binary[10]).toMatchObject({ id: "row-8", offset: null, max: null, source: "layout" });
    expect(binary[11]).toMatchObject({ id: "row-134", window: "settings" });
    expect(binary[12]).toMatchObject({ id: "row-8" });
    expect(binary[13]).toMatchObject({ id: "größe/ключ/🎉", window: "ウィンドウ", y: null });
  });

  for (const type of ["pointerMove", "dragMove", "pointer", "pinch", "scroll", "size"]) {
    test(`${type} records decode to what its JSON does`, () => {
      const json = received(join(fixtures, `seam/events/${type}.json.events`), 16);
      expect(json.length).toBeGreaterThan(0);
      expect(json.every(event => event.type === type)).toBe(true);
      expect(received(join(fixtures, `seam/events/${type}.binary.events`), 16)).toStrictEqual(json);
      expect(received(join(fixtures, `seam/events/${type}.binary.events`), 64 * 1024)).toStrictEqual(json);
    });
  }

  test("a batch native copies out reads as its events one by one: records, then the app's closed", () => {
    // native/src/bridge/event_queue_tests.rs: the golden records and a closed, in one batch.
    const file = readFileSync(join(fixtures, "events/golden.batch.events"));
    let polls = 0;
    const events: NativeEvent[] = [];
    // The bridge's own buffer, which native fills in place.
    drainNativeEvents(new Uint8Array(file.length), buffer => {
      polls++;
      buffer.set(file);
      return file.length;
    }, () => new Error("poll failed"), event => events.push(event), new NativeEventReader());
    expect(events).toStrictEqual([...received(join(fixtures, "events/golden.json.events"), 16), { type: "closed" }]);
    // The batch emptied native's queue: no call to find that out.
    expect(polls).toBe(1);
  });

  test("JSON events read as they always did, and an unknown record is an error", () => {
    const reader = new NativeEventReader();
    const closed = new TextEncoder().encode('{"type":"closed"}');
    const buffer = new Uint8Array(64);
    buffer.set(closed, 8);
    expect(reader.read(buffer, 8, closed.length)).toStrictEqual({ type: "closed" });
    buffer[8] = 99;
    expect(() => reader.read(buffer, 8, 8)).toThrow("Unknown native event record 99");
  });
});
