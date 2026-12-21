// WebSocket and fs.watch as the Android QuickJS app gets them (android/websocket.ts,
// android/shims/fs.ts), over a fake `__tarveHost` standing in for native/src/android/qjs.rs: the
// calls they make to native and what they do with the events native reports back.
import { describe, expect, test } from "bun:test";

const calls: unknown[][] = [];
let buffered = 0;
let watchFailure: Error | undefined;
let readAt = 0;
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
  open: (...args: unknown[]) => { calls.push(["open", ...args]); return 7; },
  close: (fd: number) => {
    calls.push(["close", fd]);
    if (fd !== 7) throw new Error("EBADF: Bad file descriptor (os error 9), close");
  },
  fsync: (...args: unknown[]) => { calls.push(["fsync", ...args]); },
  write: (fd: number, data: Uint8Array, position: number) => { calls.push(["write", fd, [...data], position]); return data.length; },
  // A file of bytes 1 to 10; position -1 reads where the descriptor is, and moves it.
  read: (fd: number, length: number, position: number) => {
    calls.push(["read", fd, length, position]);
    const start = position < 0 ? readAt : position;
    const bytes = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]).slice(start, start + length);
    if (position < 0) readAt += bytes.length;
    return bytes;
  },
  chmod: (...args: unknown[]) => { calls.push(["chmod", ...args]); },
  chown: (...args: unknown[]) => { calls.push(["chown", ...args]); },
  link: (existing: string, path: string) => {
    if (path === "/data/files/taken") throw new Error(`EEXIST: File exists (os error 17), link '${existing}'`);
    calls.push(["link", existing, path]);
  },
  access: (path: string, mode: number) => {
    calls.push(["access", path, mode]);
    if (mode & 2) throw new Error(`EACCES: Permission denied (os error 13), access '${path}'`);
  },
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

describe("node:fs descriptors and permissions on Android", () => {
  test("Node's string flags reach open(2) as Linux's numbers, with the mode; unknown flags are refused", () => {
    // Linux's O_WRONLY 1, O_RDWR 2, O_CREAT 0o100, O_EXCL 0o200, O_TRUNC 0o1000, O_APPEND 0o2000, O_SYNC 0o4010000.
    const cases: [string, number][] = [["r", 0], ["r+", 2], ["rs+", 0o4010002], ["w", 0o1101], ["wx", 0o1301], ["w+", 0o1102], ["a", 0o2101], ["ax+", 0o2302], ["as", 0o4012101]];
    for (const [flags, number] of cases) {
      expect(fs.openSync("/data/files/a.txt", flags)).toBe(7);
      expect(lastCall("open")).toEqual(["open", "/data/files/a.txt", number, 0o666]);
    }
    fs.openSync("/data/files/a.txt", fs.constants.O_RDWR | fs.constants.O_CREAT, "600");
    expect(lastCall("open")).toEqual(["open", "/data/files/a.txt", 0o102, 0o600]);
    expect(() => fs.openSync("/data/files/a.txt", "rw")).toThrow(expect.objectContaining({ code: "ERR_INVALID_ARG_VALUE" }));
  });

  test("write, read, fsync and close go to the descriptor; native's errors carry Node's code", () => {
    expect(fs.writeSync(7, new Uint8Array([9, 8, 7, 6]), 1, 2, 10)).toBe(2);
    expect(lastCall("write")).toEqual(["write", 7, [8, 7], 10]);
    expect(fs.writeSync(7, "hi")).toBe(2);
    expect(lastCall("write")).toEqual(["write", 7, [104, 105], -1]);
    const buffer = new Uint8Array(5);
    expect(fs.readSync(7, buffer, 1, 2, null)).toBe(2);
    expect(lastCall("read")).toEqual(["read", 7, 2, -1]);
    expect([...buffer]).toEqual([0, 1, 2, 0, 0]);
    fs.fsyncSync(7);
    expect(lastCall("fsync")).toEqual(["fsync", 7]);
    fs.closeSync(7);
    expect(() => fs.closeSync(8)).toThrow(expect.objectContaining({ code: "EBADF" }));
  });

  test("an offset or length outside the buffer throws Node's ERR_OUT_OF_RANGE, reading and writing nothing", () => {
    readAt = 0;
    const small = new Uint8Array(4);
    // Node's messages (lib/internal/fs/utils.js, validateOffsetLengthRead and validateOffsetLengthWrite).
    expect(() => fs.readSync(7, small, 0, 8, null)).toThrow(expect.objectContaining({ code: "ERR_OUT_OF_RANGE", message: 'The value of "length" is out of range. It must be <= 4. Received 8' }));
    expect(() => fs.readSync(7, small, 3, 2, null)).toThrow(expect.objectContaining({ code: "ERR_OUT_OF_RANGE", message: 'The value of "length" is out of range. It must be <= 1. Received 2' }));
    expect(() => fs.readSync(7, small, -1, 1, null)).toThrow(expect.objectContaining({ code: "ERR_OUT_OF_RANGE" }));
    // Nothing was taken from the file: the next read starts at its first byte.
    expect(fs.readSync(7, small, 0, 4, null)).toBe(4);
    expect([...small]).toEqual([1, 2, 3, 4]);
    const writes = calls.filter(call => call[0] === "write").length;
    expect(() => fs.writeSync(7, small, 2, 3)).toThrow(expect.objectContaining({ code: "ERR_OUT_OF_RANGE", message: 'The value of "length" is out of range. It must be <= 2. Received 3' }));
    expect(() => fs.writeSync(7, small, 5)).toThrow(expect.objectContaining({ code: "ERR_OUT_OF_RANGE", message: 'The value of "offset" is out of range. It must be <= 4. Received 5' }));
    expect(calls.filter(call => call[0] === "write").length).toBe(writes);
  });

  // The errors and messages Node 26 gives for the same calls.
  test("readSync refuses a position below -1, a non-integer position, offset or length, and a bad options argument as Node does, reading nothing", () => {
    const buffer = new Uint8Array(4);
    const refused: [unknown[], string, string][] = [
      [[buffer, 0, 4, -2], "ERR_OUT_OF_RANGE", 'The value of "position" is out of range. It must be >= -1 && <= 9007199254740991. Received -2'],
      [[buffer, 0, 0, -2], "ERR_OUT_OF_RANGE", 'The value of "position" is out of range. It must be >= -1 && <= 9007199254740991. Received -2'],
      [[buffer, 0, 4, 2.5], "ERR_OUT_OF_RANGE", 'The value of "position" is out of range. It must be an integer. Received 2.5'],
      [[buffer, 0, 2, -2n], "ERR_OUT_OF_RANGE", 'The value of "position" is out of range. It must be >= -1 && <= 9223372036854775805. Received -2n'],
      [[buffer, 0, 1, 2 ** 64], "ERR_OUT_OF_RANGE", 'The value of "position" is out of range. It must be >= -1 && <= 9007199254740991. Received 18_446_744_073_709_552_000'],
      [[buffer, 0, 2, "1"], "ERR_INVALID_ARG_TYPE", `The "position" argument must be of type bigint or integer. Received type string ('1')`],
      [[buffer, 1.5, 1, null], "ERR_OUT_OF_RANGE", 'The value of "offset" is out of range. It must be an integer. Received 1.5'],
      [[buffer, -1, 1, null], "ERR_OUT_OF_RANGE", 'The value of "offset" is out of range. It must be >= 0 && <= 9007199254740991. Received -1'],
      [[buffer, "1", 2, null], "ERR_INVALID_ARG_TYPE", `The "offset" argument must be of type number. Received type string ('1')`],
      [[buffer, 0, -1, null], "ERR_OUT_OF_RANGE", 'The value of "length" is out of range. It must be >= 0. Received -1'],
      [[buffer, 1], "ERR_INVALID_ARG_TYPE", 'The "options" argument must be of type object. Received type number (1)'],
      [[buffer, [1]], "ERR_INVALID_ARG_TYPE", 'The "options" argument must be of type object. Received an instance of Array'],
      [[buffer, { offset: null }], "ERR_INVALID_ARG_TYPE", 'The "offset" argument must be of type number. Received null'],
      [[new Uint8Array(0), 0, 1, null], "ERR_INVALID_ARG_VALUE", "The argument 'buffer' is empty and cannot be written. Received Uint8Array(0) []"],
      [[Buffer.alloc(0), 0, 1, null], "ERR_INVALID_ARG_VALUE", "The argument 'buffer' is empty and cannot be written. Received <Buffer >"],
      [["x", 0, 1, null], "ERR_INVALID_ARG_TYPE", `The "buffer" argument must be an instance of Buffer, TypedArray, or DataView. Received type string ('x')`],
    ];
    const reads = calls.filter(call => call[0] === "read").length;
    for (const [args, code, message] of refused) {
      expect(() => (fs.readSync as (...args: unknown[]) => number)(7, ...args)).toThrow(expect.objectContaining({ code, message }));
    }
    expect(calls.filter(call => call[0] === "read").length).toBe(reads);
  });

  test("readSync takes Node's options object, and a length cut to an integer", () => {
    readAt = 0;
    const buffer = new Uint8Array(4);
    expect(fs.readSync(7, buffer, { offset: 1, length: 2, position: 3 })).toBe(2);
    expect([lastCall("read"), [...buffer]]).toEqual([["read", 7, 2, 3], [0, 4, 5, 0]]);
    expect(fs.readSync(7, buffer)).toBe(4);
    expect([lastCall("read"), [...buffer]]).toEqual([["read", 7, 4, -1], [1, 2, 3, 4]]);
    expect(fs.readSync(7, buffer, null)).toBe(4);
    expect([lastCall("read"), [...buffer]]).toEqual([["read", 7, 4, -1], [5, 6, 7, 8]]);
    expect(fs.readSync(7, buffer, 0, 2.7, 2n)).toBe(2);
    expect([lastCall("read"), [...buffer]]).toEqual([["read", 7, 2, 2], [3, 4, 7, 8]]);
  });

  test("writeSync refuses a non-integer offset or length as Node does, writing nothing, and takes its options object", () => {
    const data = new Uint8Array([87, 88, 89, 90]);
    const refused: [unknown[], string, string][] = [
      [[data, 1.5, 1], "ERR_OUT_OF_RANGE", 'The value of "offset" is out of range. It must be an integer. Received 1.5'],
      [[data, 0, 1.5], "ERR_OUT_OF_RANGE", 'The value of "length" is out of range. It must be an integer. Received 1.5'],
      [[data, -1], "ERR_OUT_OF_RANGE", 'The value of "offset" is out of range. It must be >= 0 && <= 9007199254740991. Received -1'],
      [[data, "1", 2], "ERR_INVALID_ARG_TYPE", `The "offset" argument must be of type number. Received type string ('1')`],
      [[data, 0, 2 ** 40], "ERR_OUT_OF_RANGE", 'The value of "length" is out of range. It must be <= 4. Received 1_099_511_627_776'],
      [[data, { offset: "1" }], "ERR_INVALID_ARG_TYPE", `The "offset" argument must be of type number. Received type string ('1')`],
      [[5], "ERR_INVALID_ARG_TYPE", 'The "buffer" argument must be of type string or an instance of Buffer, TypedArray, or DataView. Received type number (5)'],
    ];
    const writes = calls.filter(call => call[0] === "write").length;
    for (const [args, code, message] of refused) {
      expect(() => (fs.writeSync as (...args: unknown[]) => number)(7, ...args)).toThrow(expect.objectContaining({ code, message }));
    }
    expect(calls.filter(call => call[0] === "write").length).toBe(writes);

    expect(fs.writeSync(7, data, { offset: 1, length: 2, position: 0 })).toBe(2);
    expect(lastCall("write")).toEqual(["write", 7, [88, 89], 0]);
    expect(fs.writeSync(7, data, { offset: 1 })).toBe(3);
    expect(lastCall("write")).toEqual(["write", 7, [88, 89, 90], -1]);
    // A null offset takes Node's defaults: the whole buffer, whatever length says.
    expect(fs.writeSync(7, data, null, 2)).toBe(4);
    expect(lastCall("write")).toEqual(["write", 7, [87, 88, 89, 90], -1]);
    // A position that is not a safe integer writes where the descriptor is, as Node's binding does.
    for (const position of [2.5, 1n, "1"]) {
      fs.writeSync(7, data, 0, 4, position as number);
      expect(lastCall("write")).toEqual(["write", 7, [87, 88, 89, 90], -1]);
      fs.writeSync(7, "hi", position as number);
      expect(lastCall("write")).toEqual(["write", 7, [104, 105], -1]);
    }
  });

  test("chmod and chown change the file, from node:fs and node:fs/promises; access checks the mode asked", async () => {
    fs.chmodSync("/data/files/a.txt", "640");
    expect(lastCall("chmod")).toEqual(["chmod", "/data/files/a.txt", 0o640]);
    await fsPromises.chmod("/data/files/b.txt", 0o600);
    expect(lastCall("chmod")).toEqual(["chmod", "/data/files/b.txt", 0o600]);
    await fsPromises.chown("/data/files/b.txt", 10123, -1);
    expect(lastCall("chown")).toEqual(["chown", "/data/files/b.txt", 10123, -1]);
    fs.accessSync("/data/files/a.txt");
    expect(lastCall("access")).toEqual(["access", "/data/files/a.txt", fs.constants.F_OK]);
    expect(() => fs.accessSync("/data/files/a.txt", fs.constants.W_OK)).toThrow(expect.objectContaining({ code: "EACCES" }));
    await expect(fsPromises.access("/data/files/a.txt", fs.constants.W_OK)).rejects.toMatchObject({ code: "EACCES" });
  });

  test("linkSync makes the hard link, through named and default imports; native's error carries Node's code", () => {
    fs.linkSync("/data/files/a.sock", "/data/files/b.sock");
    expect(lastCall("link")).toEqual(["link", "/data/files/a.sock", "/data/files/b.sock"]);
    fs.default.linkSync("/data/files/a.txt", "/data/files/c.txt");
    expect(lastCall("link")).toEqual(["link", "/data/files/a.txt", "/data/files/c.txt"]);
    expect(() => fs.linkSync("/data/files/a.sock", "/data/files/taken")).toThrow(expect.objectContaining({ code: "EEXIST" }));
  });
});
