import { NATIVE_ABI_VERSION, type AppLifecycleState, type SceneDocument, type NativeCommand, type NativeEvent } from "../protocol";
import { assertNativeAbiVersion, openLibrary, setStartedLibrary } from "./binding";
import { nativePath } from "#tarve/runtime";
import { createConnection, type Socket } from "node:net";
import { WireWriter, encodeCommand, encodeDocument } from "./wire";
import { NativeEventReader } from "./events";
import { NodeSetsCommand } from "../app/node-sets";
import { setRawBytePayloads, type ByteHandles } from "./bytes";
import { encodingFor, libraryCanvasEngine, type CanvasEngine } from "../canvas-engine";
import type { SystemAppearanceAnswer, SystemContrast } from "../viewport";

export interface NativeBridge {
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void;
  send(command: NativeCommand): void;
  join(): void;
  /**
   * Sends a request and blocks until native answers it, or `timeoutMs` passes
   * (`undefined`). Events that arrive meanwhile are delivered afterwards, in order.
   * Optional: bridges without it cannot answer synchronous layout reads.
   */
  requestSync?(command: NativeCommand & { requestId: string }, timeoutMs: number): NativeEvent | undefined;
  /**
   * Loads the native library and starts what the first frame waits on (the text engine, the
   * GPU device) while the app compiles its first view. Optional and best effort: `start`
   * reports what fails.
   */
  prewarm?(renderer: "auto" | "gpu" | "cpu"): void;
  /**
   * Asks the system for its look (colour scheme, accent colour, contrast), synchronously, before
   * or after `start`; from then on native sends `systemAppearance` events when it changes.
   * Optional: without it the app sees a light system with no accent.
   */
  systemAppearance?(): SystemAppearanceAnswer | undefined;
  /**
   * The system's contrast settings, synchronously, after `prewarm` and the first view's compile
   * (they are read meanwhile): undefined while the system asks for neither more contrast nor a
   * palette. A forced palette compiles the first view again before the window opens. Optional:
   * without it the window's `environment` event brings them.
   */
  contrast?(): SystemContrast | undefined;
  /**
   * Whether the app is in front of the user (`app.lifecycle()`), synchronously, after `prewarm`
   * and before the first view compiles: an app started behind another one (Home during its
   * boot) renders as it is. Optional: without it the app starts "active"; either way `lifecycle`
   * events bring each change once it started.
   */
  lifecycle?(): AppLifecycleState | undefined;
  /**
   * Starts this program again with the arguments it was started with, from `cwd` (`app.relaunch()`),
   * once the app finished: after `join`. Throws when it cannot. Optional: without it there is no relaunch.
   */
  relaunch?(cwd: string): void;
  /** No system window behind the bridge (`@tarve/headless`): no taskbar thumbnail toolbar either. */
  readonly headless?: boolean;
}

export interface BunFfiBridgeOptions {
  libraryPath?: string;
  /** @deprecated Event delivery no longer uses a Bun Worker. */
  workerPath?: string | URL;
}

export { assertNativeAbiVersion };

/** `tarve_lifecycle`'s answers, by number. */
const LIFECYCLE_STATES: readonly AppLifecycleState[] = ["active", "inactive", "background"];

function nativeLibraryError(library: ReturnType<typeof openLibrary>): Error {
  const bytes = new Uint8Array(4096);
  const length = library.symbols.tarve_last_error(bytes, bytes.length);
  return new Error(new TextDecoder().decode(bytes.subarray(0, Math.max(0, length))));
}

/** Open an absolute URI with the operating system's registered handler. */
export function openExternal(target: string): void {
  if (typeof target !== "string" || target.trim().length === 0) {
    throw new TypeError("openExternal target must be a non-empty absolute URI");
  }
  const library = openLibrary(nativePath());
  try {
    assertNativeAbiVersion(library.symbols.tarve_abi_version());
    const payload = new TextEncoder().encode(target);
    if (library.symbols.tarve_open_external(payload, payload.length) !== 0) {
      throw nativeLibraryError(library);
    }
  } finally {
    library.close();
  }
}

/**
 * A document's JSON with each node style written once, in a `styles` table before the
 * root, and nodes naming theirs by index: equal styles are one object (the reconciler shares
 * them), so a 2,000-row list's 1.9 MB is 0.6 MB, written in half the time on QuickJS.
 */
export function documentJson(document: SceneDocument): string {
  const index = new Map<object, number>();
  const styles: object[] = [];
  const json = JSON.stringify(document, function (this: { kind?: unknown }, key: string, value: unknown) {
    // A node's own style only (text runs have styles too): nodes have a kind.
    if (key !== "style" || typeof this.kind !== "string" || value === null || typeof value !== "object" || Array.isArray(value)) return value;
    let at = index.get(value);
    if (at === undefined) {
      at = styles.length;
      styles.push(value);
      index.set(value, at);
    }
    return at;
  });
  return '{"styles":' + JSON.stringify(styles) + "," + json.slice(1);
}

/** Whether `TARVE_WIRE=json` asks the bridge for JSON instead of wire frames (native reads both). */
export function jsonWireRequested(): boolean {
  return (globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env?.TARVE_WIRE === "json";
}

/**
 * Hands `onEvent` what native queued, until a batch emptied the queue (native wakes the bridge
 * for what it queues after) or a poll finds none: the buffer, grown when an event needed it.
 */
export function drainNativeEvents(
  initialBuffer: Uint8Array<ArrayBufferLike>,
  poll: (buffer: Uint8Array<ArrayBufferLike>, capacity: number) => number,
  error: () => Error,
  onEvent: (event: NativeEvent) => void,
  reader: NativeEventReader,
  bytes?: ByteHandles,
): Uint8Array<ArrayBufferLike> {
  let buffer = initialBuffer;
  for (;;) {
    const event = reader.poll(buffer, poll, error, bytes);
    buffer = reader.buffer;
    if (!event) return buffer;
    onEvent(event);
    if (reader.drained) return buffer;
  }
}

const pauseCell = typeof SharedArrayBuffer === "function" ? new Int32Array(new SharedArrayBuffer(4)) : undefined;
let canPause = !!pauseCell;
/**
 * Sleeps ~0.2 ms between polls of a synchronous request, only where the library cannot block
 * until an event arrives (tarve_wait_event_ready: Android's remote bridge); spins where
 * Atomics.wait is unavailable. Bounded by the request's timeout; never runs while idle.
 */
function pause(): void {
  if (!canPause) return;
  try { Atomics.wait(pauseCell!, 0, 0, 0.2); } catch { canPause = false; }
}

export class BunFfiBridge implements NativeBridge {
  private library?: ReturnType<typeof openLibrary>;
  private eventSocket?: Socket;
  private eventBuffer: Uint8Array<ArrayBufferLike> = new Uint8Array(64 * 1024);
  private readonly decoder = new TextDecoder();
  private readonly events = new NativeEventReader();
  private readonly encoder = new TextEncoder();
  private sendBuffer = new Uint8Array(4096);
  private wire?: WireWriter;
  /** `TARVE_WIRE=json`: send JSON instead of wire frames (native reads both), for debugging. */
  private readonly json = jsonWireRequested();
  private closed = false;
  private eventTransportFailed = false;
  /** Events polled while a synchronous request waited: delivered before newer ones. */
  private backlog: NativeEvent[] = [];
  private onEvent?: (event: NativeEvent) => void;
  private backlogScheduled = false;
  /** The library `prewarm` loaded, with its path; `start` takes it. */
  private prewarmed?: { library: ReturnType<typeof openLibrary>; path: string };
  /** Byte payloads go to native raw, by handle (not with `TARVE_WIRE=json`: base64 there). */
  private byteHandles?: ByteHandles;
  /** tarve_join dropped every byte handle: none is released after it. */
  private joined = false;
  /** The library's OffscreenCanvas engine, whose images the tree reads by handle. */
  private canvasEngine?: CanvasEngine;

  constructor(private readonly options: BunFfiBridgeOptions = {}) {
    // Before the app compiles its first view: its image sources are serialized for this bridge.
    setRawBytePayloads(!this.json);
  }

  private error(): Error {
    return nativeLibraryError(this.library!);
  }

  private libraryByteHandles(library: ReturnType<typeof openLibrary>): ByteHandles {
    const symbols = library.symbols;
    return {
      put: bytes => {
        const handle = symbols.tarve_bytes_put(bytes, bytes.byteLength) >>> 0;
        if (handle === 0) throw this.error();
        return handle;
      },
      take: (handle, length) => {
        // An FFI may pass an empty buffer as no buffer: nothing to copy, the handle just goes.
        if (length === 0) {
          symbols.tarve_bytes_release(handle);
          return new Uint8Array(0);
        }
        const bytes = new Uint8Array(length);
        const taken = symbols.tarve_bytes_take(handle, bytes, length);
        if (taken === length) return bytes;
        throw taken === -1 ? this.error() : new Error(`Native byte handle ${handle} holds ${-taken} bytes, not ${length}`);
      },
      release: handle => {
        if (!this.joined) symbols.tarve_bytes_release(handle);
      },
    };
  }

  private readonly pollNative = (buffer: Uint8Array<ArrayBufferLike>, capacity: number): number => this.library!.symbols.tarve_poll_events(buffer, capacity);
  private readonly pollError = (): Error => this.error();

  private pollOne(): NativeEvent | undefined {
    const event = this.events.poll(this.eventBuffer, this.pollNative, this.pollError, this.byteHandles);
    this.eventBuffer = this.events.buffer;
    return event;
  }

  private drainEventQueue(onEvent: (event: NativeEvent) => void): void {
    if (!this.library) return;
    // The wake that began this drain can stand for events native queued after a batch requestSync
    // took emptied its queue: only a batch taken during this drain tells the queue is empty now.
    const batches = this.events.batches;
    for (;;) {
      // A handler may block on requestSync, which moves newer events to the backlog: those come first.
      const event = this.backlog.shift() ?? this.pollOne();
      if (!event) return;
      // Another window's "closed" (it carries `window`) leaves the app running.
        const appClosed = event.type === "closed" && !("window" in event);
        if (appClosed) {
          this.closed = true;
          this.closeEventSocket();
      }
      // macOS: a stop signal the native loop heard for the app's Worker (src/main-thread.ts), which
      // the process hears as it hears one elsewhere.
      if (event.type === "signal") process.emit(event.signal, event.signal);
      else onEvent(event);
      if (appClosed) return;
      // The last event read emptied native's queue: native wakes the bridge for what comes next.
      if (!this.backlog.length && this.events.drained && this.events.batches !== batches) return;
    }
  }

  private scheduleBacklog(): void {
    if (!this.backlog.length || this.backlogScheduled) return;
    this.backlogScheduled = true;
    setTimeout(() => {
      this.backlogScheduled = false;
      const onEvent = this.onEvent;
      if (!onEvent || !this.backlog.length) return;
      if (this.closed) {
        // The window closed while a request waited: its remaining events still go out.
        for (const event of this.backlog.splice(0)) onEvent(event);
        return;
      }
      this.pollEvents(onEvent);
    }, 0);
  }

  requestSync(command: NativeCommand & { requestId: string }, timeoutMs: number): NativeEvent | undefined {
    if (!this.library || this.closed) return undefined;
    this.send(command);
    const started = performance.now();
    const deadline = started + timeoutMs;
    try {
      for (;;) {
        const event = this.pollOne();
        if (event) {
          if ("requestId" in event && event.requestId === command.requestId) return event;
          this.backlog.push(event);
          if (event.type === "closed" && !("window" in event)) return undefined;
          continue;
        }
        const now = performance.now();
        if (now >= deadline) return undefined;
        // A layout answers within a few milliseconds: spin first, as a sleep can last a whole timer tick.
        if (now - started > 4) this.waitForEvent(deadline - now);
      }
    } finally {
      this.scheduleBacklog();
    }
  }

  /** Blocks until native queues an event (woken by the push itself) or `ms` passes. */
  private waitForEvent(ms: number): void {
    const symbols = this.library!.symbols;
    if (!symbols.tarve_wait_event_ready) return pause();
    if (symbols.tarve_wait_event_ready(Math.max(1, Math.ceil(ms))) < 0) throw this.error();
  }

  private eventPipeName(): string {
    if (!this.library) throw new Error("Bridge not started");
    let buffer = new Uint8Array(256);
    for (;;) {
      const length = this.library.symbols.tarve_event_pipe_name(buffer, buffer.length);
      if (length < -1) {
        buffer = new Uint8Array(-length);
        continue;
      }
      if (length < 0) throw this.error();
      if (length === 0) throw new Error("Native event wake pipe name is empty");
      return this.decoder.decode(buffer.subarray(0, length));
    }
  }

  private closeEventSocket(): void {
    const socket = this.eventSocket;
    this.eventSocket = undefined;
    if (socket && !socket.destroyed) socket.destroy();
  }

  private failEventTransport(error: unknown, onEvent: (event: NativeEvent) => void): void {
    if (this.closed || this.eventTransportFailed) return;
    this.eventTransportFailed = true;
    this.closed = true;
    this.closeEventSocket();
    const cleanupErrors = this.stopAfterEventFailure();
    onEvent({ type: "error", message: `Native event wake pipe failed: ${error instanceof Error ? error.message : String(error)}`, fatal: true });
    for (const cleanupError of cleanupErrors) {
      onEvent({ type: "error", message: `Bridge cleanup failed: ${cleanupError.message}` });
    }
    onEvent({ type: "closed" });
  }

  private connectEventWake(onEvent: (event: NativeEvent) => void): void {
    const socket = createConnection(this.eventPipeName());
    this.eventSocket = socket;
    socket.on("connect", () => {
      if (this.closed || this.eventSocket !== socket) return;
      this.pollEvents(onEvent);
    });
    socket.on("data", () => {
      if (this.closed || this.eventSocket !== socket) return;
      this.pollEvents(onEvent);
    });
    socket.on("error", error => this.failEventTransport(error, onEvent));
    socket.on("close", hadError => {
      if (this.closed || this.eventSocket !== socket) return;
      this.failEventTransport(new Error(hadError ? "wake pipe closed after socket error" : "wake pipe closed unexpectedly"), onEvent);
    });
  }

  private pollEvents(onEvent: (event: NativeEvent) => void): void {
    if (!this.library || this.closed) return;
    try {
      this.drainEventQueue(onEvent);
    } catch (error) {
      if (this.closed) return;
      this.closed = true;
      const cleanupErrors = this.stopAfterEventFailure();
      onEvent({ type: "error", message: error instanceof Error ? error.message : String(error), fatal: true });
      for (const cleanupError of cleanupErrors) {
        onEvent({ type: "error", message: `Bridge cleanup failed: ${cleanupError.message}` });
      }
      onEvent({ type: "closed" });
      return;
    }
  }

  private stopAfterEventFailure(): Error[] {
    const cleanupErrors: Error[] = [];
    if (!this.library) return cleanupErrors;
    this.closeEventSocket();
    const close = new TextEncoder().encode(JSON.stringify({ type: "close" }));
    if (this.library.symbols.tarve_send(close, close.length) !== 0) cleanupErrors.push(this.error());
    return cleanupErrors;
  }

  prewarm(renderer: "auto" | "gpu" | "cpu"): void {
    if (this.library || this.prewarmed) return;
    const path = this.options.libraryPath ?? nativePath();
    const library = openLibrary(path);
    if (library.symbols.tarve_abi_version() !== NATIVE_ABI_VERSION) {
      library.close();
      return;
    }
    this.prewarmed = { library, path };
    library.symbols.tarve_prewarm?.(renderer === "gpu" ? 1 : renderer === "cpu" ? 2 : 0);
  }

  systemAppearance(): SystemAppearanceAnswer | undefined {
    return this.askJson("systemAppearance", "tarve_system_appearance") as SystemAppearanceAnswer | undefined;
  }

  contrast(): SystemContrast | undefined {
    // Every app asks once before its first view; the usual answer, nothing, takes one call and no
    // askJson (half the cost of a first call through it).
    const ask = (this.library ?? this.prewarmed?.library)?.symbols.tarve_contrast;
    if (!ask || ask(this.sendBuffer, this.sendBuffer.length) === 0) return undefined;
    return this.askJson("contrast", "tarve_contrast") as SystemContrast | undefined;
  }

  lifecycle(): AppLifecycleState | undefined {
    const state = (this.library ?? this.prewarmed?.library)?.symbols.tarve_lifecycle?.();
    return state === undefined ? undefined : LIFECYCLE_STATES[state];
  }

  /**
   * The JSON answer of an entry point of the loaded library; undefined before it loaded, in one
   * without it, or when it answers nothing.
   */
  private askJson(what: string, symbol: "tarve_system_appearance" | "tarve_contrast"): unknown {
    const library = this.library ?? this.prewarmed?.library;
    const ask = library?.symbols[symbol];
    if (!library || !ask) return undefined;
    let buffer = this.sendBuffer;
    let length = ask(buffer, buffer.length);
    if (length < -1) {
      buffer = new Uint8Array(-length);
      length = ask(buffer, buffer.length);
    }
    if (length < 0) throw new Error(`${what}: ${nativeLibraryError(library).message}`);
    return length === 0 ? undefined : JSON.parse(this.decoder.decode(buffer.subarray(0, length)));
  }

  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void {
    if (this.library) throw new Error("Bridge already started");
    this.onEvent = onEvent;
    const path = this.prewarmed?.path ?? this.options.libraryPath ?? nativePath();
    this.library = this.prewarmed?.library ?? openLibrary(path);
    this.prewarmed = undefined;
    setStartedLibrary(path);
    assertNativeAbiVersion(this.library.symbols.tarve_abi_version());
    const engine = this.canvasEngine = libraryCanvasEngine(path);
    // Frequent events come as binary records, which pollOne reads (bridge/events.ts).
    const started: SceneDocument = { ...document, binaryEvents: true };
    let payload: Uint8Array;
    if (this.json) {
      payload = new TextEncoder().encode(encodingFor(engine, () => documentJson(started)));
    } else {
      this.byteHandles = this.libraryByteHandles(this.library);
      const wire = (this.wire ??= new WireWriter());
      wire.byteHandles = this.byteHandles;
      payload = encodingFor(engine, () => encodeDocument({ ...started, byteHandles: true }, wire).frame());
    }
    try {
      if (this.library.symbols.tarve_start(payload, payload.length) !== 0) {
        throw this.error();
      }
    } finally {
      this.wire?.releaseSent();
    }
    this.wire?.release();
    try {
      this.connectEventWake(onEvent);
    } catch (error) {
      this.closed = true;
      const cleanupErrors = this.stopAfterEventFailure();
      const joinResult = this.library.symbols.tarve_join();
      if (joinResult !== 0) cleanupErrors.push(this.error());
      if (cleanupErrors.length) {
        throw new AggregateError([error, ...cleanupErrors], "Could not initialize native event wake pipe");
      }
      throw error;
    }
  }

  send(command: NativeCommand): void {
    if (this.closed) throw new Error("Native window is closed");
    if (!this.library) throw new Error("Bridge not started");
    if (!this.json) {
      const sendSets = this.library.symbols.tarve_send_sets;
      if (sendSets && command instanceof NodeSetsCommand) {
        const code = sendSets(command.ids, command.keys, command.values);
        if (code === 0) return;
        if (code < 0) throw this.error();
      }
      // One frame buffer reused for every command (native copies what it needs during the call).
      const wire = (this.wire ??= new WireWriter());
      try {
        const out = encodingFor(this.canvasEngine, () => encodeCommand(command, wire));
        if (this.library.symbols.tarve_send(out.bytes, out.length) !== 0) {
          out.forgetHandles();
          throw this.error();
        }
        out.release();
      } finally {
        wire.releaseSent();
      }
      return;
    }
    const json = encodingFor(this.canvasEngine, () => JSON.stringify(command));
    // One buffer reused for every command (native copies what it needs during the call):
    // a frame of updates no longer leaves a fresh buffer of its size behind for the GC.
    // UTF-8 takes at most three bytes per UTF-16 unit.
    const needed = json.length * 3;
    if (this.sendBuffer.length < needed) this.sendBuffer = new Uint8Array(Math.max(needed, this.sendBuffer.length * 2, 4096));
    const { written } = this.encoder.encodeInto(json, this.sendBuffer);
    if (this.library.symbols.tarve_send(this.sendBuffer, written) !== 0) throw this.error();
    // A buffer grown for one large command (a first render) is not kept around.
    if (this.sendBuffer.length > 4 * 1048576) this.sendBuffer = new Uint8Array(4096);
  }

  join(): void {
    if (!this.library) return;
    this.closeEventSocket();
    const result = this.library.symbols.tarve_join();
    if (result !== 0) throw this.error();
    this.joined = true;
  }

  relaunch(cwd: string): void {
    if (!this.library) throw new Error("Bridge not started");
    // Native starts the process on this thread (`bridge::dispatch`): the event loop has ended.
    const command = this.encoder.encode(JSON.stringify({ type: "relaunch", cwd }));
    if (this.library.symbols.tarve_send(command, command.length) !== 0) throw this.error();
  }
}
