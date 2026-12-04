import { describe, expect, test } from "bun:test";
import { NATIVE_ABI_VERSION, PROTOCOL_VERSION } from "../protocol";
import { assertNativeAbiVersion, BunFfiBridge, drainNativeEvents, pollNativeEvent , documentJson } from "./index";
import { NodeSetsCommand } from "../app/node-sets";
import { decodeWire } from "./wire";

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

describe("native ABI compatibility", () => {
  test("is versioned independently from the JSON protocol", () => {
    expect(NATIVE_ABI_VERSION).not.toBe(PROTOCOL_VERSION);
    expect(() => assertNativeAbiVersion(NATIVE_ABI_VERSION)).not.toThrow();
    expect(() => assertNativeAbiVersion(NATIVE_ABI_VERSION + 1)).toThrow(
      `Native ABI mismatch; expected ${NATIVE_ABI_VERSION}, got ${NATIVE_ABI_VERSION + 1}. Rebuild the library.`,
    );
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
    const poll = (target: Uint8Array<ArrayBufferLike>, capacity: number) => {
        polls += 1;
        const event = encoded[0];
        if (!event) return 0;
        if (event.length > capacity) return -event.length;
        target.set(event);
        encoded.shift();
        return event.length;
    };
    buffer = drainNativeEvents(buffer, poll, () => new Error("poll failed"), event => received.push(event.type));
    expect(received).toEqual(["ready", "error", "closed"]);
    expect(buffer.length).toBeGreaterThan(4);
    expect(polls).toBe(6);
  });

  test("empty polling returns immediately and native poll errors propagate", () => {
    let polls = 0;
    const buffer = new Uint8Array(16);
    expect(pollNativeEvent(buffer, () => { polls += 1; return 0; }, () => new Error("poll failed"))).toEqual({ buffer });
    expect(polls).toBe(1);
    expect(() => pollNativeEvent(buffer, () => -1, () => new Error("poll failed"))).toThrow("poll failed");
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
