import { describe, expect, test } from "bun:test";
import { createServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { NATIVE_ABI_VERSION, type NativeCommand, type NativeEvent, type SceneDocument } from "./protocol";
import { createApp } from "./app";
import { BunFfiBridge, type NativeBridge } from "./bridge";
import { nativePath } from "./bridge/runtime";
import { View, Window } from "./components";
import { compileTree } from "./reconciler";

const hasNative = (() => { try { nativePath(); return true; } catch { return false; } })();

/**
 * The desktop library as BunFfiBridge drives it, standing in for the window: events it queues
 * come out of `tarve_poll_events` on its wake pipe, and the bytes native leaves for an event sit
 * in its byte store until the bridge takes them.
 */
async function desktopLibrary() {
  const name = `tarve-data-drop-test-${process.pid}`;
  const pipe = process.platform === "win32" ? `\\\\.\\pipe\\${name}` : join(tmpdir(), `${name}.sock`);
  let wake: Socket | undefined;
  let connected!: () => void;
  const connection = new Promise<void>(resolve => { connected = resolve; });
  const server = createServer(socket => {
    wake = socket;
    connected();
  });
  await new Promise<void>(resolve => server.listen(pipe, resolve));
  const encoder = new TextEncoder();
  const queue: object[] = [{ type: "ready" }];
  const held = new Map<number, Uint8Array>();
  let handles = 0;
  const library = {
    close() {},
    symbols: {
      tarve_abi_version: () => NATIVE_ABI_VERSION,
      tarve_start: () => 0,
      tarve_send: () => 0,
      tarve_event_pipe_name: (buffer: Uint8Array, capacity: number) => {
        const bytes = encoder.encode(pipe);
        if (bytes.length > capacity) return -bytes.length;
        buffer.set(bytes);
        return bytes.length;
      },
      // One event per batch: its length, whether it emptied the queue, then the event padded to 8.
      tarve_poll_events: (buffer: Uint8Array, capacity: number) => {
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
      tarve_bytes_put: (bytes: Uint8Array, length: number) => {
        held.set(++handles, bytes.slice(0, length));
        return handles;
      },
      tarve_bytes_take: (handle: number, out: Uint8Array, capacity: number) => {
        const bytes = held.get(handle);
        if (!bytes) return -1;
        if (bytes.length > capacity) return -bytes.length;
        out.set(bytes);
        held.delete(handle);
        return bytes.length;
      },
      tarve_bytes_release: (handle: number) => held.delete(handle) ? 1 : 0,
      tarve_open_external: () => 0,
      tarve_last_error: () => 0,
      tarve_join: () => 0,
      tarve_allow_foreground: () => 0,
    },
  };
  return {
    library,
    held,
    /** Bytes native keeps for an event: the handle the event names them by. */
    keep: (bytes: Uint8Array) => library.symbols.tarve_bytes_put(bytes, bytes.length),
    async emit(event: object) {
      await connection;
      queue.push(event);
      wake!.write(new Uint8Array([1]));
    },
    /** What native does once the app sent close: queues "closed" and keeps the pipe until the bridge lets go. */
    async close() {
      if (wake && !wake.destroyed) {
        const released = new Promise(resolve => wake!.once("close", resolve));
        queue.push({ type: "closed" });
        wake.write(new Uint8Array([1]));
        await released;
      }
      await new Promise<void>(resolve => server.close(() => resolve()));
    },
  };
}

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  private listener?: (event: NativeEvent) => void;
  start(_document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    this.listener = onEvent;
    onEvent({ type: "ready" });
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if (command.type === "startDrag") queueMicrotask(() => this.emit({ type: "dragOut", requestId: command.requestId, effect: "move", supported: true }));
  }
  join(): void {}
  emit(event: NativeEvent): void { this.listener?.(event); }
}

describe("drag and drop with other apps", () => {
  test("a data drop handler makes the node a data drop target with its drop effect", () => {
    const tree = compileTree(
      <Window>
        <View id="zone" dropEffect="move" onDataDrop={() => {}} />
        <View id="off" dataDropTarget={false} onDataDragEnter={() => {}} />
        <View id="plain" />
      </Window>,
    );
    expect(tree.nodes.get("zone")?.dataDropTarget).toBe(true);
    expect(tree.nodes.get("zone")?.dropEffect).toBe("move");
    expect(tree.nodes.get("off")?.dataDropTarget).toBe(false);
    expect(tree.nodes.get("plain")?.dataDropTarget).toBeUndefined();
  });

  test("enter, over, leave and the drop with its data reach the target's handlers", async () => {
    const bridge = new FakeBridge();
    const log: unknown[] = [];
    const app = createApp(() => (
      <Window>
        <View id="zone" onDataDragEnter={event => log.push(["enter", event])} onDataDragOver={point => log.push(["over", point])}
          onDataDragLeave={() => log.push(["leave"])} onDataDrop={event => log.push(["drop", event])} />
      </Window>
    ), { bridge });
    await app.ready;
    bridge.emit({ type: "dataDragEnter", id: "zone", x: 1, y: 2, types: ["text", "image"], effects: ["copy"] });
    bridge.emit({ type: "dataDragOver", id: "zone", x: 3, y: 4 });
    bridge.emit({ type: "dataDragLeave", id: "zone" });
    bridge.emit({ type: "dataDrop", id: "zone", x: 5, y: 6, effect: "copy", text: "hi", image: { width: 1, height: 1, rgba: "AQIDBA==" } });
    expect(log).toEqual([
      ["enter", { x: 1, y: 2, types: ["text", "image"], effects: ["copy"] }],
      ["over", { x: 3, y: 4 }],
      ["leave"],
      ["drop", { x: 5, y: 6, effect: "copy", text: "hi", image: { width: 1, height: 1, rgba: new Uint8Array([1, 2, 3, 4]) } }],
    ]);
    app.close();
  });

  test("a dropped image's pixels reach onDataDrop as bytes from the desktop bridge, which takes their handle", async () => {
    const native = await desktopLibrary();
    const bridge = new BunFfiBridge();
    // What prewarm leaves behind: start takes this library instead of loading one.
    (bridge as unknown as { prewarmed: unknown }).prewarmed = { library: native.library, path: hasNative ? nativePath() : "fake-native" };
    let dropped!: (event: unknown) => void;
    const drop = new Promise(resolve => { dropped = resolve; });
    const app = createApp(() => <Window><View id="zone" onDataDrop={dropped} /></Window>, { bridge });
    try {
      await app.ready;
      const rgba = new Uint8Array([255, 0, 0, 128]);
      await native.emit({ type: "dataDrop", id: "zone", x: 5, y: 6, effect: "copy", image: { width: 1, height: 1, rgba: { handle: native.keep(rgba), length: 4 } } });
      expect(await drop).toEqual({ x: 5, y: 6, effect: "copy", image: { width: 1, height: 1, rgba } });
      expect(native.held.size).toBe(0);
    } finally {
      app.close();
      await native.close();
    }
    await app.closed;
    expect(app.error).toBeUndefined();
  });

  test("startDrag sends what it drags out and resolves with the effect the target took", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window><View id="card" /></Window>, { bridge });
    await app.ready;
    const result = await app.startDrag("card", { text: "note", urls: ["https://a.test/"], paths: ["C:/n.txt"], image: { rgba: new Uint8Array([1, 2, 3, 4]), width: 1, height: 1 } }, { effects: ["copy", "move"] });
    expect(result).toEqual({ effect: "move", supported: true });
    const sent = bridge.commands.find(command => command.type === "startDrag") as Extract<NativeCommand, { type: "startDrag" }>;
    expect(sent.id).toBe("card");
    expect(sent.data.text).toBe("note");
    expect(sent.data.urls).toEqual(["https://a.test/"]);
    expect(sent.data.paths).toEqual(["C:/n.txt"]);
    expect(sent.data.image?.kind).toBe("rgba");
    expect(sent.effects).toEqual(["copy", "move"]);
    expect(app.startDrag("card", {})).rejects.toThrow("startDrag needs text, urls, paths or an image");
    app.close();
  });
});
