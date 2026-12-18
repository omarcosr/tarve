// WebSocket and fs.watch as the Android QuickJS app gets them (android/websocket.ts,
// android/shims/fs.ts), over a fake `__tarveHost` standing in for native/src/android/qjs.rs: the
// calls they make to native and what they do with the events native reports back.
import { describe, expect, test } from "bun:test";

const calls: unknown[][] = [];
let buffered = 0;
let watchFailure: Error | undefined;
(globalThis as Record<string, unknown>).__tarveHost = {
  encode: (text: string) => new TextEncoder().encode(text),
  decode: (bytes: Uint8Array) => new TextDecoder().decode(bytes),
  wsOpen: (...args: unknown[]) => { calls.push(["wsOpen", ...args]); },
  wsSend: (id: number, text: boolean, data: Uint8Array) => { calls.push(["wsSend", id, text, [...data]]); return true; },
  wsClose: (...args: unknown[]) => { calls.push(["wsClose", ...args]); },
  wsBuffered: () => buffered,
  watch: (...args: unknown[]) => {
    if (watchFailure) throw watchFailure;
    calls.push(["watch", ...args]);
  },
  watchRef: (...args: unknown[]) => { calls.push(["watchRef", ...args]); },
  unwatch: (...args: unknown[]) => { calls.push(["unwatch", ...args]); },
};
const { WebSocket, TarveBlob } = await import("./websocket");
const fs = await import("./shims/fs");
const fsPromises = await import("./shims/fs-promises");
const { Buffer } = await import("../txiki/shims/buffer");

const native = (id: number, ...args: unknown[]) => (globalThis as unknown as { __tarveWebSocketEvent(...args: unknown[]): void }).__tarveWebSocketEvent(id, ...args);
const changed = (id: number, eventType: string, filename: string | null) => (globalThis as unknown as { __tarveWatchEvent(...args: unknown[]): void }).__tarveWatchEvent(id, eventType, filename);
const lastCall = (name: string) => calls.findLast(call => call[0] === name)!;
const tick = () => new Promise(resolve => setTimeout(resolve, 0));

describe("WebSocket on Android", () => {
  test("opens with the URL, subprotocols and headers Bun and Node take, and rejects what they reject", () => {
    const socket = new WebSocket("https://example.test/chat?room=1", { protocols: ["chat", "json"], headers: { Authorization: "Bearer t" } });
    expect(socket.url).toBe("wss://example.test/chat?room=1");
    expect(socket.readyState).toBe(WebSocket.CONNECTING);
    expect(socket.binaryType).toBe("nodebuffer");
    const [, id, url, protocols, headers] = lastCall("wsOpen");
    expect([url, protocols, headers]).toEqual(["wss://example.test/chat?room=1", ["chat", "json"], ["Authorization", "Bearer t"]]);
    new WebSocket("ws://example.test", "chat");
    expect(lastCall("wsOpen").slice(3)).toEqual([["chat"], []]);
    new WebSocket("ws://example.test", { headers: [["X-A", "1"]] });
    expect(lastCall("wsOpen")[4]).toEqual(["X-A", "1"]);
    expect(() => new WebSocket("ftp://example.test")).toThrow(SyntaxError);
    expect(() => new WebSocket("ws://example.test/#top")).toThrow(SyntaxError);
    expect(() => new WebSocket("ws://example.test", ["chat", "CHAT"])).toThrow(SyntaxError);
    expect(() => new WebSocket("ws://example.test", "bad protocol")).toThrow(SyntaxError);
    expect(() => socket.send("early")).toThrow(expect.objectContaining({ name: "InvalidStateError" }));
    socket.close();
    expect(typeof id).toBe("number");
  });

  test("a connection opens, delivers text and binary messages by binaryType, sends, and closes cleanly", async () => {
    const socket = new WebSocket("ws://example.test:8080/feed");
    const id = lastCall("wsOpen")[1] as number;
    const seen: unknown[] = [];
    socket.addEventListener("open", () => seen.push("listener open"));
    socket.onopen = () => seen.push("handler open");
    socket.onmessage = (event: { data: unknown; origin: string }) => seen.push(event.data, event.origin);
    native(id, "open", "chat");
    expect([socket.readyState, socket.protocol, socket.extensions]).toEqual([WebSocket.OPEN, "chat", ""]);
    // Listeners run in the order they were added; a handler takes its place when first set.
    expect(seen.splice(0)).toEqual(["listener open", "handler open"]);

    native(id, "text", "hello");
    expect(seen.splice(0)).toEqual(["hello", "http://example.test:8080"]);
    native(id, "binary", new Uint8Array([1, 2, 3]));
    expect(Buffer.isBuffer(seen[0])).toBe(true);
    expect([...(seen.splice(0)[0] as Uint8Array)]).toEqual([1, 2, 3]);
    socket.binaryType = "arraybuffer";
    native(id, "binary", new Uint8Array([4, 5]));
    expect(seen[0]).toBeInstanceOf(ArrayBuffer);
    expect([...new Uint8Array(seen.splice(0)[0] as ArrayBuffer)]).toEqual([4, 5]);
    socket.binaryType = "blob";
    native(id, "binary", new TextEncoder().encode("blob"));
    expect(seen[0]).toBeInstanceOf(TarveBlob);
    expect(await (seen.splice(0)[0] as InstanceType<typeof TarveBlob>).text()).toBe("blob");

    socket.send("é");
    expect(lastCall("wsSend")).toEqual(["wsSend", id, true, [0xc3, 0xa9]]);
    socket.send(new Uint16Array([0x0201]));
    expect(lastCall("wsSend")).toEqual(["wsSend", id, false, [1, 2]]);
    socket.send(new TarveBlob(["a", new Uint8Array([98])]));
    expect(lastCall("wsSend")).toEqual(["wsSend", id, false, [97, 98]]);
    buffered = 7;
    expect(socket.bufferedAmount).toBe(7);
    buffered = 0;

    expect(() => socket.close(1001)).toThrow(expect.objectContaining({ name: "InvalidAccessError" }));
    expect(() => socket.close(4000, "x".repeat(124))).toThrow(SyntaxError);
    socket.close(4000, "done");
    expect(lastCall("wsClose")).toEqual(["wsClose", id, false, 4000, "done"]);
    expect(socket.readyState).toBe(WebSocket.CLOSING);
    // Messages after close() are dropped; sends neither throw nor go out, but count.
    native(id, "text", "late");
    const sends = calls.filter(call => call[0] === "wsSend").length;
    socket.send("lost");
    expect(calls.filter(call => call[0] === "wsSend").length).toBe(sends);
    expect(socket.bufferedAmount).toBe(4);
    socket.onclose = (event: { code: number; reason: string; wasClean: boolean }) => seen.push([event.code, event.reason, event.wasClean]);
    native(id, "close", "bye", 4000, true);
    expect(socket.readyState).toBe(WebSocket.CLOSED);
    expect(seen).toEqual([[4000, "bye", true]]);
  });

  test("closing while connecting fails the connection: the late open is ignored, then error and close", () => {
    const socket = new WebSocket("ws://example.test");
    const id = lastCall("wsOpen")[1] as number;
    const seen: unknown[] = [];
    socket.onopen = () => seen.push("open");
    socket.addEventListener("error", (event: { message: string }) => seen.push(`error ${event.message}`), { once: true });
    socket.addEventListener("close", { handleEvent: (event: { code: number; wasClean: boolean }) => { seen.push(event.code, event.wasClean); } });
    socket.close();
    expect(lastCall("wsClose")).toEqual(["wsClose", id, true]);
    native(id, "open", "");
    native(id, "error", "WebSocket was closed before the connection was established");
    native(id, "close", "", 1006, false);
    expect(seen).toEqual(["error WebSocket was closed before the connection was established", 1006, false]);
    socket.close();
    expect(calls.filter(call => call[0] === "wsClose" && call[1] === id)).toHaveLength(1);
  });

  test("headers a request cannot carry, or the handshake sets, throw before anything opens", () => {
    const opened = calls.filter(call => call[0] === "wsOpen").length;
    for (const headers of [
      { "X-A": "1\r\nInjected: yes" } as Record<string, string>,
      { "X-A": "nul\0" },
      [["X A", "1"]] as [string, string][],
      { "Sec-WebSocket-Key": "AAAAAAAAAAAAAAAAAAAAAA==" },
      { "sec-websocket-protocol": "chat" },
    ]) {
      expect(() => new WebSocket("ws://example.test", { headers })).toThrow(TypeError);
    }
    expect(calls.filter(call => call[0] === "wsOpen").length).toBe(opened);
    new WebSocket("ws://example.test", { headers: { "X-Name": "Zoë\tok" } });
    expect(lastCall("wsOpen")[4]).toEqual(["X-Name", "Zoë\tok"]);
    // An app's Host goes to the handshake, which sends it in place of the URL's, as Node's `ws` does.
    new WebSocket("ws://example.test", { headers: { Host: "elsewhere.test" } });
    expect(lastCall("wsOpen")[4]).toEqual(["Host", "elsewhere.test"]);
  });

  test("send converts what is not a buffer, view or Blob to its string, as WHATWG does", () => {
    const socket = new WebSocket("ws://example.test");
    const id = lastCall("wsOpen")[1] as number;
    native(id, "open", "");
    socket.send(42 as unknown as string);
    expect(lastCall("wsSend")).toEqual(["wsSend", id, true, [0x34, 0x32]]);
    socket.send({} as unknown as string);
    expect(lastCall("wsSend")).toEqual(["wsSend", id, true, [...new TextEncoder().encode("[object Object]")]]);
    socket.send(new ArrayBuffer(2));
    expect(lastCall("wsSend")).toEqual(["wsSend", id, false, [0, 0]]);
  });

  test("bufferedAmount keeps what never went out once the connection closed, then only grows", () => {
    const socket = new WebSocket("ws://example.test");
    const id = lastCall("wsOpen")[1] as number;
    native(id, "open", "");
    buffered = 5;
    let atClose = -1;
    socket.onclose = () => { atClose = socket.bufferedAmount; };
    native(id, "close", "", 1006, false);
    buffered = 0;
    expect(atClose).toBe(5);
    expect(socket.bufferedAmount).toBe(5);
    socket.send("abc");
    expect(socket.bufferedAmount).toBe(8);
  });

  test("removed and once listeners stop hearing events; a null handler is removed", () => {
    const socket = new WebSocket("ws://example.test");
    const id = lastCall("wsOpen")[1] as number;
    const seen: string[] = [];
    const listener = () => seen.push("listener");
    socket.addEventListener("message", listener);
    socket.addEventListener("message", listener);
    socket.addEventListener("message", () => seen.push("once"), { once: true });
    socket.onmessage = () => seen.push("handler");
    native(id, "open", "");
    native(id, "text", "1");
    socket.removeEventListener("message", listener);
    socket.onmessage = null;
    native(id, "text", "2");
    expect(seen).toEqual(["listener", "once", "handler"]);
  });
});

describe("fs.watch on Android", () => {
  test("watch reports native changes to its listener and its change event until closed", async () => {
    const seen: unknown[] = [];
    const watcher = fs.watch("/data/files/inbox", (eventType, filename) => seen.push([eventType, filename]));
    const [, id, path, recursive, persistent] = lastCall("watch");
    expect([path, recursive, persistent]).toEqual(["/data/files/inbox", false, true]);
    watcher.on("change", (eventType: string) => seen.push(eventType));
    changed(id as number, "rename", "a.txt");
    changed(id as number, "change", "a.txt");
    expect(seen.splice(0)).toEqual([["rename", "a.txt"], "rename", ["change", "a.txt"], "change"]);
    let closed = false;
    watcher.on("close", () => { closed = true; });
    watcher.close();
    expect(lastCall("unwatch")).toEqual(["unwatch", id]);
    changed(id as number, "change", "b.txt");
    expect(seen).toEqual([]);
    expect(closed).toBe(false);
    await tick();
    expect(closed).toBe(true);
  });

  test("options: recursive, persistent, a buffer encoding, ref/unref and an abort signal", () => {
    const controller = new AbortController();
    const seen: unknown[] = [];
    const watcher = fs.watch("/data/files", { recursive: true, persistent: false, encoding: "buffer", signal: controller.signal }, (_, filename) => seen.push(filename));
    const id = lastCall("watch")[1] as number;
    expect(lastCall("watch").slice(3)).toEqual([true, false]);
    changed(id, "rename", "sub/a.txt");
    expect(Buffer.isBuffer(seen[0])).toBe(true);
    expect(String(seen[0])).toBe("sub/a.txt");
    watcher.ref();
    expect(lastCall("watchRef")).toEqual(["watchRef", id, true]);
    watcher.unref();
    expect(lastCall("watchRef")).toEqual(["watchRef", id, false]);
    controller.abort();
    expect(lastCall("unwatch")).toEqual(["unwatch", id]);
  });

  test("a missing path throws as Node's does", () => {
    watchFailure = new Error("ENOENT: No such file or directory (os error 2), watch '/nope'");
    try {
      expect(() => fs.watch("/nope")).toThrow(expect.objectContaining({ code: "ENOENT", syscall: "watch", path: "/nope" }));
    } finally {
      watchFailure = undefined;
    }
  });

  test("fs/promises watch yields changes until its signal aborts, then closes the watch", async () => {
    const controller = new AbortController();
    const changes = fsPromises.watch("/data/files/notes", { signal: controller.signal });
    const first = changes.next();
    await tick();
    const id = lastCall("watch")[1] as number;
    changed(id, "change", "today.md");
    expect(await first).toEqual({ done: false, value: { eventType: "change", filename: "today.md" } });
    const second = changes.next();
    controller.abort();
    await expect(second).rejects.toMatchObject({ name: "AbortError", code: "ABORT_ERR" });
    expect(lastCall("unwatch")).toEqual(["unwatch", id]);
  });

  test("fs/promises watch holds maxQueue changes: past it 'ignore' drops them with a warning, 'error' throws next", async () => {
    const warnings: unknown[] = [];
    const emitWarning = process.emitWarning;
    process.emitWarning = ((warning: unknown) => { warnings.push(warning); }) as typeof process.emitWarning;
    try {
      const ignoring = fsPromises.watch("/data/files/a", { maxQueue: 2 });
      const first = ignoring.next();
      await tick();
      const id = lastCall("watch")[1] as number;
      changed(id, "change", "1");
      changed(id, "change", "2");
      expect(warnings).toEqual([]);
      changed(id, "change", "3");
      expect(warnings).toEqual(["fs.watch maxQueue exceeded"]);
      expect((await first).value).toEqual({ eventType: "change", filename: "1" });
      expect((await ignoring.next()).value).toEqual({ eventType: "change", filename: "2" });
      const fourth = ignoring.next();
      changed(id, "change", "4");
      expect((await fourth).value).toEqual({ eventType: "change", filename: "4" });
      await ignoring.return(undefined);
    } finally {
      process.emitWarning = emitWarning;
    }

    const erring = fsPromises.watch("/data/files/b", { maxQueue: 1, overflow: "error" });
    const first = erring.next();
    await tick();
    const id = lastCall("watch")[1] as number;
    changed(id, "change", "1");
    changed(id, "change", "2");
    changed(id, "change", "3");
    await expect(first).rejects.toMatchObject({ code: "ERR_FS_WATCH_QUEUE_OVERFLOW", message: "fs.watch() queued more than 1 events" });
    expect(lastCall("unwatch")).toEqual(["unwatch", id]);

    await expect(fsPromises.watch("/data/files/c", { overflow: "throw" as "error" }).next()).rejects.toMatchObject({ code: "ERR_INVALID_ARG_VALUE" });
    await expect(fsPromises.watch("/data/files/c", { maxQueue: 1.5 }).next()).rejects.toMatchObject({ code: "ERR_OUT_OF_RANGE" });
  });
});
