import { describe, expect, spyOn, test } from "bun:test";
import { NATIVE_ABI_VERSION, PROTOCOL_VERSION } from "../protocol";
import { assertNativeAbiVersion, BunFfiBridge, drainNativeEvents, documentJson } from "./index";
import { libraryCanvasEngine } from "../canvas-engine";
import { runtimeHost } from "../host";
import type { HostLibrary } from "../host/types";
import { NodeSetsCommand } from "../app/node-sets";
import { decodeWire } from "./wire";
import { NativeEventReader } from "./events";

/** A batch entry's size (tarve_poll_events): its length, a flag, then the event padded to 8. */
const entry = (event: Uint8Array) => 8 + ((event.length + 7) & ~7);

/** Writes `event` as a batch entry at `at`, flagged when it emptied the queue: where the next goes. */
function put(target: Uint8Array<ArrayBufferLike>, at: number, event: Uint8Array, emptied: boolean): number {
  const view = new DataView(target.buffer, target.byteOffset);
  view.setUint32(at, event.length, true);
  view.setUint32(at + 4, emptied ? 1 : 0, true);
  target.set(event, at + 8);
  return at + entry(event);
}

describe("a signal flush's sets on a library with tarve_send_sets (Android QuickJS)", () => {
  /** A bridge on a stand-in library whose tarve_send_sets answers `code`. */
  function bridgeOn(code: number) {
    const sets: unknown[][] = [];
    const frames: unknown[] = [];
    const bridge = new BunFfiBridge();
    (bridge as unknown as { library: unknown }).library = {
      close() {},
      symbols: {
        tarve_send: (buffer: Uint8Array, length: number) => { frames.push(decodeWire(buffer.slice(0, length))); return 0; },
        tarve_send_sets: (ids: string[], keys: unknown[], values: unknown[]) => { sets.push([[...ids], [...keys], [...values]]); return code; },
        tarve_last_error: (buffer: Uint8Array, capacity: number) => {
          const message = new TextEncoder().encode("bad sets").subarray(0, capacity);
          buffer.set(message);
          return message.length;
        },
      },
    };
    return { bridge, sets, frames };
  }
  const flush = () => {
    const command = new NodeSetsCommand();
    command.addValue("a", "left", 1);
    command.add("b", undefined, "t");
    return command;
  };

  test("go through it, with no wire frame", () => {
    const { bridge, sets, frames } = bridgeOn(0);
    bridge.send(flush() as never);
    expect(sets).toEqual([[["a", "b"], ["left", undefined], [1, { style: undefined, text: "t" }]]]);
    expect(frames).toEqual([]);
  });

  test("go as a wire frame when it leaves them to JS, and other commands always do", () => {
    const { bridge, sets, frames } = bridgeOn(1);
    bridge.send(flush() as never);
    bridge.send({ type: "windowTitle", title: "w" });
    expect(sets).toHaveLength(1);
    expect(frames).toEqual([
      { type: "setNodes", nodes: [{ id: "a", style: { left: 1 } }, { id: "b", text: "t" }] },
      { type: "windowTitle", title: "w" },
    ]);
  });

  test("throw native's error when it fails", () => {
    const { bridge, frames } = bridgeOn(-1);
    expect(() => bridge.send(flush() as never)).toThrow("bad sets");
    expect(frames).toEqual([]);
  });
});

describe("the activity's state before the first view (tarve_lifecycle)", () => {
  test("is the prewarmed library's answer, by number; nothing before a library loaded or without the entry point", () => {
    let answer: number | undefined = 1;
    const open = spyOn(runtimeHost().ffi, "open").mockImplementation((): HostLibrary => ({
      symbols: { tarve_abi_version: () => NATIVE_ABI_VERSION, ...(answer === undefined ? {} : { tarve_lifecycle: () => answer }) },
      close() {},
    }));
    try {
      const bridge = new BunFfiBridge({ libraryPath: "tarve_native stand-in" });
      expect(bridge.lifecycle()).toBeUndefined();
      bridge.prewarm("cpu");
      expect(bridge.lifecycle()).toBe("inactive");
      answer = 2;
      expect(bridge.lifecycle()).toBe("background");
      answer = 0;
      expect(bridge.lifecycle()).toBe("active");
      answer = undefined;
      const older = new BunFfiBridge({ libraryPath: "tarve_native stand-in" });
      older.prewarm("cpu");
      expect(older.lifecycle()).toBeUndefined();
    } finally {
      open.mockRestore();
    }
  });
});

describe("native ABI compatibility", () => {
  test("is versioned independently from the JSON protocol", () => {
    expect(NATIVE_ABI_VERSION).not.toBe(PROTOCOL_VERSION);
    expect(() => assertNativeAbiVersion(NATIVE_ABI_VERSION)).not.toThrow();
    expect(() => assertNativeAbiVersion(NATIVE_ABI_VERSION + 1)).toThrow(
      `Native ABI mismatch; expected ${NATIVE_ABI_VERSION}, got ${NATIVE_ABI_VERSION + 1}. Rebuild the library.`,
    );
  });

  test("an OffscreenCanvas drawn before the app starts refuses an older library as the app does", () => {
    // A library of the ABI before: it lacks the OffscreenCanvas entry points.
    const older = NATIVE_ABI_VERSION - 1;
    let closed = 0;
    const open = spyOn(runtimeHost().ffi, "open").mockImplementation((path: string, symbols: object): HostLibrary => {
      const missing = Object.keys(symbols).find(name => name.startsWith("tarve_canvas_"));
      if (missing) throw new Error(`${path}: no symbol ${missing}`);
      return { symbols: { tarve_abi_version: () => older }, close: () => { closed++; } };
    });
    try {
      expect(() => libraryCanvasEngine("tarve_native of an older ABI").create(4, 4)).toThrow(
        `Native ABI mismatch; expected ${NATIVE_ABI_VERSION}, got ${older}. Rebuild the library.`,
      );
      expect(closed).toBe(1);
    } finally {
      open.mockRestore();
    }
  });

  test("drains a queued burst in FIFO order and grows the event buffer", () => {
    const encoded = [
      { type: "ready" },
      { type: "error", message: "second" },
      { type: "closed" },
    ].map(event => new TextEncoder().encode(JSON.stringify(event)));
    const received: string[] = [];
    let polls = 0;
    let buffer: Uint8Array<ArrayBufferLike> = new Uint8Array(4);
    // tarve_poll_events: the events that fit, each after its length and whether it emptied the
    // queue, padded to 8, else the room the first needs.
    const poll = (target: Uint8Array<ArrayBufferLike>, capacity: number) => {
      polls += 1;
      let written = 0;
      while (encoded[0] && entry(encoded[0]) <= capacity - written) {
        const event = encoded.shift()!;
        written = put(target, written, event, encoded.length === 0);
      }
      return written || (encoded[0] ? -entry(encoded[0]) : 0);
    };
    buffer = drainNativeEvents(buffer, poll, () => new Error("poll failed"), event => received.push(event.type), new NativeEventReader());
    expect(received).toEqual(["ready", "error", "closed"]);
    expect(buffer.length).toBeGreaterThan(4);
    // Room for "ready" (24 bytes), "ready", room for "error" (48), "error", then "closed" (32),
    // which emptied the queue: no call to find it empty.
    expect(polls).toBe(5);
  });

  test("events of one batch come one by one before native is polled again", () => {
    const [ready, closed] = [{ type: "ready" }, { type: "closed" }].map(event => new TextEncoder().encode(JSON.stringify(event)));
    const batch = new Uint8Array(64);
    const length = put(batch, put(batch, 0, ready!, false), closed!, false);
    let polls = 0;
    const poll = (target: Uint8Array<ArrayBufferLike>) => { polls += 1; target.set(batch.subarray(0, length)); return length; };
    const reader = new NativeEventReader();
    const buffer = new Uint8Array(64);
    expect(reader.poll(buffer, poll, () => new Error("poll failed"))).toEqual({ type: "ready" });
    expect(reader.poll(buffer, poll, () => new Error("poll failed"))).toEqual({ type: "closed" });
    expect(polls).toBe(1);
  });

  test("a batch that emptied native's queue ends a drain without a call, and the next drain asks native again", () => {
    const ready = new TextEncoder().encode(JSON.stringify({ type: "ready" }));
    let polls = 0;
    const poll = (target: Uint8Array<ArrayBufferLike>) => { polls += 1; return put(target, 0, ready, true); };
    const reader = new NativeEventReader();
    const received: string[] = [];
    drainNativeEvents(new Uint8Array(64), poll, () => new Error("poll failed"), event => received.push(event.type), reader);
    expect(received).toEqual(["ready"]);
    expect(polls).toBe(1);
    // What native queued after woke the bridge: that drain asks for it.
    drainNativeEvents(new Uint8Array(64), poll, () => new Error("poll failed"), event => received.push(event.type), reader);
    expect(received).toEqual(["ready", "ready"]);
    expect(polls).toBe(2);
  });

  test("empty polling returns immediately and native poll errors propagate", () => {
    let polls = 0;
    const buffer = new Uint8Array(16);
    const reader = new NativeEventReader();
    expect(reader.poll(buffer, () => { polls += 1; return 0; }, () => new Error("poll failed"))).toBeUndefined();
    expect(reader.buffer).toBe(buffer);
    expect(polls).toBe(1);
    expect(() => reader.poll(buffer, () => -1, () => new Error("poll failed"))).toThrow("poll failed");
  });
});

describe("documentJson", () => {
  test("writes each node style once, before the root, and nodes name it by index", () => {
    const shared = { flex: 1, fontSize: 14 };
    const document = {
      version: 1, renderer: "auto", window: { title: "w", width: 10, height: 10 },
      root: { id: "root", kind: "window", style: { background: "#fff" }, children: [
        { id: "a", kind: "text", style: shared, children: [], text: "a", runs: [{ start: 0, end: 1, style: { fontWeight: 700 } }] },
        { id: "b", kind: "text", style: shared, children: [], text: "b" },
      ] },
    } as never;
    const parsed = JSON.parse(documentJson(document));
    expect(Object.keys(parsed)[0]).toBe("styles");
    expect(parsed.styles).toEqual([{ background: "#fff" }, shared]);
    expect(parsed.root.style).toBe(0);
    expect(parsed.root.children.map((node: { style: number }) => node.style)).toEqual([1, 1]);
    // A text run's style stays inline.
    expect(parsed.root.children[0].runs[0].style).toEqual({ fontWeight: 700 });
    expect(parsed.window).toEqual({ title: "w", width: 10, height: 10 });
  });
});
