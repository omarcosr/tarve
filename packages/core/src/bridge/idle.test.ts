import { describe, expect, test } from "bun:test";
import { createServer, type Server, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { NATIVE_ABI_VERSION, type NativeEvent } from "../protocol";
import { pointerFunction } from "../plugins/pointer";
import { threadsafeCallback } from "../threadsafe";
import { BunFfiBridge } from "./index";
import { nativePath } from "./runtime";

// Event delivery from native is event-driven: JavaScript reads the wake pipe when it becomes
// readable and drains then, so an idle app arms no timer and polls nothing.

const realSetTimeout = globalThis.setTimeout;
const idle = (ms: number) => new Promise(resolve => realSetTimeout(resolve, ms));
const until = async (done: () => boolean) => {
  for (let tries = 0; tries < 300 && !done(); tries++) await idle(10);
};

/** Records every timer armed through the globals until `restore`. */
function spyTimers() {
  const armed: string[] = [];
  const saved = { setTimeout: globalThis.setTimeout, setInterval: globalThis.setInterval };
  globalThis.setTimeout = ((handler: () => void, ms?: number, ...args: unknown[]) => {
    armed.push(`setTimeout(${ms ?? 0})`);
    return saved.setTimeout(handler, ms, ...args);
  }) as typeof setTimeout;
  globalThis.setInterval = ((handler: () => void, ms?: number, ...args: unknown[]) => {
    armed.push(`setInterval(${ms ?? 0})`);
    return saved.setInterval(handler, ms, ...args);
  }) as typeof setInterval;
  return { armed, restore: () => Object.assign(globalThis, saved) };
}

const hasNative = (() => { try { nativePath(); return true; } catch { return false; } })();

let pipes = 0;
function pipePath(): string {
  const name = `tarve-idle-test-${process.pid}-${++pipes}`;
  return process.platform === "win32" ? `\\\\.\\pipe\\${name}` : join(tmpdir(), `${name}.sock`);
}

/** A stand-in for the native library: an event FIFO, a wake pipe it serves, call counts. */
function fakeNative(pipe: string) {
  const encoder = new TextEncoder();
  const queue: NativeEvent[] = [];
  const counts = { polls: 0, waits: 0 };
  let onWait: (ms: number) => number = () => 0;
  const write = (text: string, buffer: Uint8Array, capacity: number) => {
    const bytes = encoder.encode(text);
    if (bytes.length > capacity) return -bytes.length;
    buffer.set(bytes);
    return bytes.length;
  };
  const library = {
    close() {},
    symbols: {
      tarve_abi_version: () => NATIVE_ABI_VERSION,
      tarve_start: () => 0,
      tarve_send: () => 0,
      tarve_event_pipe_name: (buffer: Uint8Array, capacity: number) => write(pipe, buffer, capacity),
      // One event per batch: its length, whether it emptied the queue, then the event padded to 8.
      tarve_poll_events: (buffer: Uint8Array, capacity: number) => {
        counts.polls++;
        const next = queue[0];
        if (!next) return 0;
        const bytes = encoder.encode(JSON.stringify(next));
        const size = 8 + ((bytes.length + 7) & ~7);
        if (size > capacity) return -size;
        queue.shift();
        const view = new DataView(buffer.buffer, buffer.byteOffset);
        view.setUint32(0, bytes.length, true);
        view.setUint32(4, queue.length ? 0 : 1, true);
        buffer.set(bytes, 8);
        return size;
      },
      tarve_wait_event_ready: (ms: number) => {
        counts.waits++;
        return onWait(ms);
      },
      tarve_open_external: () => 0,
      tarve_last_error: () => 0,
      tarve_join: () => 0,
      tarve_allow_foreground: () => 0,
    },
  };
  return { library, queue, counts, setWait: (wait: (ms: number) => number) => { onWait = wait; } };
}

async function startBridge() {
  const pipe = pipePath();
  let wake: Socket | undefined;
  const server: Server = createServer(socket => { wake = socket; });
  await new Promise<void>(resolve => server.listen(pipe, resolve));
  const native = fakeNative(pipe);
  const bridge = new BunFfiBridge();
  // What prewarm leaves behind: start takes this library instead of loading one. Its path becomes
  // the one other modules (threadsafe.ts) load, so it names the real library when there is one.
  (bridge as unknown as { prewarmed: unknown }).prewarmed = { library: native.library, path: hasNative ? nativePath() : "fake-native" };
  const received: NativeEvent[] = [];
  bridge.start({ version: 1, renderer: "auto", window: { title: "t", width: 1, height: 1 }, root: { id: "root", kind: "window", style: {}, children: [] } } as never, event => received.push(event));
  await until(() => !!wake);
  await idle(20);
  const stop = async () => {
    bridge.join();
    wake?.destroy();
    await new Promise<void>(resolve => server.close(() => resolve()));
  };
  return { bridge, native, received, wake: () => wake!.write(new Uint8Array([1])), stop };
}

describe("native event delivery while idle", () => {
  test("arms no timer and polls nothing until the wake pipe becomes readable", async () => {
    const { native, received, wake, stop } = await startBridge();
    const timers = spyTimers();
    try {
      const polls = native.counts.polls;
      await idle(250);
      expect(native.counts.polls).toBe(polls);
      native.queue.push({ type: "ready" } as NativeEvent);
      wake();
      await until(() => received.length > 0);
      expect(received.map(event => event.type)).toEqual(["ready"]);
      await idle(100);
      expect(timers.armed).toEqual([]);
    } finally {
      timers.restore();
      await stop();
    }
  });

  test("a synchronous request blocks on the native wait instead of sleeping between polls", async () => {
    const { bridge, native, received, wake, stop } = await startBridge();
    const cell = new Int32Array(new SharedArrayBuffer(4));
    try {
      // Native blocks until its timeout when nothing arrives.
      native.setWait(ms => { Atomics.wait(cell, 0, 0, ms); return 0; });
      expect(bridge.requestSync({ type: "measure", requestId: "late" } as never, 60)).toBeUndefined();
      expect(native.counts.waits).toBeLessThanOrEqual(2);
      // An answer queued during the wait wakes it at once.
      native.counts.waits = 0;
      native.setWait(() => {
        native.queue.push({ type: "measured", requestId: "soon" } as unknown as NativeEvent);
        return 1;
      });
      expect(bridge.requestSync({ type: "measure", requestId: "soon" } as never, 1000)).toEqual({ type: "measured", requestId: "soon" } as never);
      expect(native.counts.waits).toBe(1);
      // The answer emptied native's queue; what native queues next still reaches the app on its wake.
      native.queue.push({ type: "ready" } as NativeEvent);
      wake();
      await until(() => received.length > 0);
      expect(received.map(event => event.type)).toEqual(["ready"]);
    } finally {
      await stop();
    }
  });

  test("an event queued after a synchronous answer emptied the queue arrives with the wake that delivers the request's backlog", async () => {
    const { bridge, native, received, wake, stop } = await startBridge();
    // The backlog's own timer is held, so the wake is what delivers it.
    const saved = globalThis.setTimeout;
    globalThis.setTimeout = (() => 0) as unknown as typeof setTimeout;
    try {
      native.queue.push({ type: "frame" } as unknown as NativeEvent, { type: "measured", requestId: "sync" } as unknown as NativeEvent);
      expect(bridge.requestSync({ type: "measure", requestId: "sync" } as never, 1000)).toEqual({ type: "measured", requestId: "sync" } as never);
      native.queue.push({ type: "ready" } as NativeEvent);
      wake();
      await until(() => received.length >= 2);
      expect(received.map(event => event.type)).toEqual(["frame", "ready"]);
    } finally {
      globalThis.setTimeout = saved;
      await stop();
    }
  });
});


describe.skipIf(!hasNative)("threadsafe callbacks while idle", () => {
  test("arm no timer until a call wakes the pipe, then run it", async () => {
    let calls = 0;
    const callback = threadsafeCallback(() => { calls++; }, { returns: 0 });
    await idle(50);
    const timers = spyTimers();
    try {
      await idle(250);
      expect(calls).toBe(0);
      pointerFunction(callback.pointer, { args: [], returns: "i32" })();
      await until(() => calls > 0);
      expect(calls).toBe(1);
      expect(timers.armed).toEqual([]);
    } finally {
      timers.restore();
      callback.close();
    }
  });
});
