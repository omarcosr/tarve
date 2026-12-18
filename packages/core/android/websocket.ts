/**
 * `WebSocket` for a Tarve Android app on QuickJS-ng, as Bun and Node.js give it: each connection
 * runs on native threads (native/src/websocket.rs) and the app loop delivers its events through
 * `__tarveWebSocketEvent`, in order. `new WebSocket(url, protocols)` or `new WebSocket(url, {
 * protocols, headers })` (the extra headers both Bun and Node take); `http(s):` URLs mean `ws(s):`.
 * `binaryType` starts as Bun's `"nodebuffer"` (Node's is `"blob"`); `"arraybuffer"` and `"blob"`
 * work too. Also `Blob`, which QuickJS lacks, for `binaryType: "blob"` and `send(blob)`. prelude.ts
 * publishes these as globals that load this module the first time the app reads one.
 */
import { Buffer } from "../txiki/shims/buffer";
import { host } from "./host";

const globals = globalThis as Record<string, any>;

type BlobPart = string | ArrayBuffer | ArrayBufferView | TarveBlob;

function bytesOf(input: ArrayBuffer | ArrayBufferView): Uint8Array {
  if (input instanceof Uint8Array) return input;
  if (ArrayBuffer.isView(input)) return new Uint8Array(input.buffer, input.byteOffset, input.byteLength);
  return new Uint8Array(input);
}

/** The `Blob` of the web platform, holding its bytes in memory. */
export class TarveBlob {
  readonly #bytes: Uint8Array;
  readonly type: string;
  constructor(parts: readonly BlobPart[] = [], options: { type?: string } = {}) {
    const chunks = parts.map(part => typeof part === "string" ? host.encode(part) : part instanceof TarveBlob ? part.#bytes : bytesOf(part));
    const bytes = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.length, 0));
    let at = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, at);
      at += chunk.length;
    }
    this.#bytes = bytes;
    this.type = options.type === undefined || /[^\u0020-\u007e]/.test(options.type) ? "" : options.type.toLowerCase();
  }
  get size(): number { return this.#bytes.length; }
  async arrayBuffer(): Promise<ArrayBuffer> { return this.#bytes.slice().buffer as ArrayBuffer; }
  async bytes(): Promise<Uint8Array> { return this.#bytes.slice(); }
  async text(): Promise<string> { return host.decode(this.#bytes); }
  slice(start = 0, end = this.size, type = ""): TarveBlob {
    const relative = (index: number) => index < 0 ? Math.max(this.size + index, 0) : Math.min(index, this.size);
    return new TarveBlob([this.#bytes.subarray(relative(start), Math.max(relative(start), relative(end)))], { type });
  }
  /** The bytes, for `send` (no copy). */
  static contents(blob: TarveBlob): Uint8Array { return blob.#bytes; }
}

function domError(name: string, message: string): Error {
  return typeof globals.DOMException === "function" ? new globals.DOMException(message, name) : Object.assign(new Error(message), { name });
}

/** The events a WebSocket fires: `open`, `message` (`data`), `error` (`message`), `close` (`code`, `reason`, `wasClean`). */
class SocketEvent {
  readonly bubbles = false;
  readonly cancelable = false;
  readonly timeStamp = Date.now();
  defaultPrevented = false;
  target: WebSocket | null = null;
  currentTarget: WebSocket | null = null;
  constructor(readonly type: string) {}
  preventDefault(): void {}
  stopPropagation(): void {}
  stopImmediatePropagation(): void { (this as { stopped?: boolean }).stopped = true; }
}
class MessageEvent extends SocketEvent {
  readonly lastEventId = "";
  readonly source = null;
  readonly ports: unknown[] = [];
  readonly data: unknown;
  readonly origin: string;
  constructor(type: string, init: { data?: unknown; origin?: string } = {}) {
    super(type);
    this.data = init.data;
    this.origin = init.origin ?? "";
  }
}
class CloseEvent extends SocketEvent {
  readonly code: number;
  readonly reason: string;
  readonly wasClean: boolean;
  constructor(type: string, init: { code?: number; reason?: string; wasClean?: boolean } = {}) {
    super(type);
    this.code = init.code ?? 0;
    this.reason = init.reason ?? "";
    this.wasClean = init.wasClean ?? false;
  }
}
class ErrorEvent extends SocketEvent {
  readonly message: string;
  readonly error: unknown;
  constructor(type: string, init: { message?: string; error?: unknown } = {}) {
    super(type);
    this.message = init.message ?? "";
    this.error = init.error;
  }
}

type Listener = ((event: SocketEvent) => void) | { handleEvent(event: SocketEvent): void };
interface SocketEvents { open: SocketEvent; message: MessageEvent; error: ErrorEvent; close: CloseEvent }
type TypedListener<E> = ((event: E) => void) | { handleEvent(event: E): void };
type Handler<E> = ((event: E) => void) | null;
interface Entry { callback: Listener; once: boolean; handler: boolean }
type BinaryType = "nodebuffer" | "arraybuffer" | "blob";
type HeadersInit = Record<string, string> | [string, string][] | { forEach(callback: (value: string, name: string) => void): void };

const sockets = new Map<number, WebSocket>();
let nextSocket = 1;
const RECEIVE = Symbol("receive");
const TOKEN = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;

/** A header value Node's `http` writes: tabs, visible ASCII and Latin-1. */
const HEADER_VALUE = /^[\t\u0020-\u007e\u0080-\u00ff]*$/;

/**
 * The extra headers as name/value pairs, refused as Node's `http` refuses them, and never the
 * `Sec-WebSocket-*` ones the handshake sets. A `Host` replaces the URL's; `Connection` and
 * `Upgrade` give way to the handshake's, as the `ws` package does.
 */
function headerPairs(headers: HeadersInit | undefined): string[] {
  if (!headers) return [];
  const pairs: string[] = [];
  const add = (name: string, value: string) => {
    if (!TOKEN.test(name)) throw Object.assign(new TypeError(`Header name must be a valid HTTP token ["${name}"]`), { code: "ERR_INVALID_HTTP_TOKEN" });
    if (!HEADER_VALUE.test(value)) throw Object.assign(new TypeError(`Invalid character in header content ["${name}"]`), { code: "ERR_INVALID_CHAR" });
    if (name.toLowerCase().startsWith("sec-websocket-")) throw new TypeError(`The ${name} header is set by the WebSocket handshake`);
    pairs.push(name, value);
  };
  if (Array.isArray(headers)) for (const [name, value] of headers) add(String(name), String(value));
  else if (typeof (headers as { forEach?: unknown }).forEach === "function") (headers as { forEach(callback: (value: string, name: string) => void): void }).forEach((value, name) => add(String(name), String(value)));
  else for (const [name, value] of Object.entries(headers)) add(name, String(value));
  return pairs;
}

export class WebSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  readonly CONNECTING = 0;
  readonly OPEN = 1;
  readonly CLOSING = 2;
  readonly CLOSED = 3;
  readonly url: string;
  readyState = 0;
  protocol = "";
  readonly extensions = "";
  readonly #id: number;
  readonly #origin: string;
  #binaryType: BinaryType = "nodebuffer";
  /** Bytes `send` took after the connection stopped being open: they count, but go nowhere. */
  #discarded = 0;
  readonly #listeners = new Map<string, Entry[]>();

  constructor(address: string | URL, options?: string | string[] | { protocols?: string | string[]; headers?: HeadersInit }) {
    let url: URL;
    try {
      url = new URL(String(address));
    } catch {
      throw new SyntaxError(`Invalid url for WebSocket ${String(address)}`);
    }
    if (url.protocol === "http:") url.protocol = "ws:";
    else if (url.protocol === "https:") url.protocol = "wss:";
    if (url.protocol !== "ws:" && url.protocol !== "wss:") throw new SyntaxError(`Invalid url scheme for WebSocket: ${url.protocol}`);
    if (url.hash) throw new SyntaxError(`WebSocket url has a fragment: ${url.href}`);
    this.url = url.href;
    this.#origin = `${url.protocol === "wss:" ? "https:" : "http:"}//${url.host}`;
    const settings = typeof options === "object" && options !== null && !Array.isArray(options) ? options : { protocols: options };
    const protocols = settings.protocols === undefined ? [] : typeof settings.protocols === "string" ? [settings.protocols] : [...settings.protocols].map(String);
    if (protocols.some(protocol => !TOKEN.test(protocol)) || new Set(protocols.map(protocol => protocol.toLowerCase())).size !== protocols.length) {
      throw new SyntaxError(`Invalid WebSocket subprotocols: ${protocols.join(", ")}`);
    }
    const headers = headerPairs((settings as { headers?: HeadersInit }).headers);
    this.#id = nextSocket++;
    sockets.set(this.#id, this);
    host.wsOpen(this.#id, this.url, protocols, headers);
  }

  get binaryType(): BinaryType { return this.#binaryType; }
  set binaryType(value: BinaryType) {
    if (value === "nodebuffer" || value === "arraybuffer" || value === "blob") this.#binaryType = value;
  }

  /** Message bytes `send` queued and the network has not taken; once closed it keeps what never went out and only grows, as WHATWG says. */
  get bufferedAmount(): number {
    return this.#discarded + (this.readyState === WebSocket.CLOSED ? 0 : host.wsBuffered(this.#id));
  }

  /** Any value other than a buffer, view or Blob is sent as its string, as WHATWG's `send(USVString)` converts it. */
  send(data: string | ArrayBuffer | ArrayBufferView | TarveBlob): void {
    if (this.readyState === WebSocket.CONNECTING) throw domError("InvalidStateError", "WebSocket is not open: readyState 0 (CONNECTING)");
    const binary = data instanceof ArrayBuffer || ArrayBuffer.isView(data) || data instanceof TarveBlob;
    const bytes = !binary ? host.encode(String(data)) : data instanceof TarveBlob ? TarveBlob.contents(data) : bytesOf(data);
    if (this.readyState !== WebSocket.OPEN || !host.wsSend(this.#id, !binary, bytes)) this.#discarded += bytes.length;
  }

  close(code?: number, reason?: string): void {
    if (code !== undefined && code !== 1000 && !(code >= 3000 && code <= 4999 && Number.isInteger(code))) {
      throw domError("InvalidAccessError", `The close code must be either 1000, or between 3000 and 4999. ${code} is neither.`);
    }
    const reasonBytes = reason === undefined ? 0 : host.encode(String(reason)).length;
    if (reasonBytes > 123) throw new SyntaxError("The close reason must not be greater than 123 UTF-8 bytes");
    if (this.readyState === WebSocket.CLOSING || this.readyState === WebSocket.CLOSED) return;
    const opening = this.readyState === WebSocket.CONNECTING;
    this.readyState = WebSocket.CLOSING;
    if (opening) host.wsClose(this.#id, true);
    else if (code === undefined) host.wsClose(this.#id, false);
    else host.wsClose(this.#id, false, code, reason === undefined ? "" : String(reason));
  }

  addEventListener<K extends keyof SocketEvents>(type: K, listener: TypedListener<SocketEvents[K]> | null, options?: boolean | { once?: boolean }): void;
  addEventListener(type: string, listener: Listener | null, options?: boolean | { once?: boolean }): void;
  addEventListener(type: string, listener: Listener | null, options?: boolean | { once?: boolean }): void {
    if (!listener) return;
    const entries = this.#listeners.get(type) ?? [];
    if (entries.some(entry => !entry.handler && entry.callback === listener)) return;
    entries.push({ callback: listener, once: typeof options === "object" && !!options?.once, handler: false });
    this.#listeners.set(type, entries);
  }

  removeEventListener(type: string, listener: Listener | null): void {
    const entries = this.#listeners.get(type);
    const index = entries?.findIndex(entry => !entry.handler && entry.callback === listener) ?? -1;
    if (index >= 0) entries!.splice(index, 1);
  }

  dispatchEvent(event: SocketEvent): boolean {
    event.target = event.currentTarget = this;
    for (const entry of [...this.#listeners.get(event.type) ?? []]) {
      if (!this.#listeners.get(event.type)?.includes(entry)) continue;
      if (entry.once) this.removeEventListener(event.type, entry.callback);
      try {
        if (typeof entry.callback === "function") entry.callback.call(this, event);
        else entry.callback.handleEvent(event);
      } catch (error) {
        if (typeof globals.reportError === "function") globals.reportError(error);
        else throw error;
      }
      if ((event as { stopped?: boolean }).stopped) break;
    }
    return true;
  }

  #handler(type: string): Listener | null {
    return this.#listeners.get(type)?.find(entry => entry.handler)?.callback ?? null;
  }

  /** An `on<type>` handler sits where it was first set among the listeners, as in browsers. */
  #setHandler(type: string, value: unknown): void {
    const entries = this.#listeners.get(type) ?? [];
    const index = entries.findIndex(entry => entry.handler);
    if (typeof value !== "function") {
      if (index >= 0) entries.splice(index, 1);
    } else if (index >= 0) entries[index]!.callback = value as Listener;
    else entries.push({ callback: value as Listener, once: false, handler: true });
    this.#listeners.set(type, entries);
  }

  get onopen(): Handler<SocketEvent> { return this.#handler("open") as Handler<SocketEvent>; }
  set onopen(value: Handler<SocketEvent>) { this.#setHandler("open", value); }
  get onmessage(): Handler<MessageEvent> { return this.#handler("message") as Handler<MessageEvent>; }
  set onmessage(value: Handler<MessageEvent>) { this.#setHandler("message", value); }
  get onerror(): Handler<ErrorEvent> { return this.#handler("error") as Handler<ErrorEvent>; }
  set onerror(value: Handler<ErrorEvent>) { this.#setHandler("error", value); }
  get onclose(): Handler<CloseEvent> { return this.#handler("close") as Handler<CloseEvent>; }
  set onclose(value: Handler<CloseEvent>) { this.#setHandler("close", value); }

  /** What the native connection reported (`__tarveWebSocketEvent`). */
  [RECEIVE](kind: string, value: unknown, code?: number, clean?: boolean): void {
    switch (kind) {
      case "open":
        if (this.readyState !== WebSocket.CONNECTING) return;
        this.readyState = WebSocket.OPEN;
        this.protocol = String(value);
        this.dispatchEvent(new SocketEvent("open"));
        return;
      case "text":
      case "binary": {
        if (this.readyState !== WebSocket.OPEN) return;
        let data = value;
        if (kind === "binary") {
          const bytes = value as Uint8Array;
          data = this.#binaryType === "arraybuffer" ? bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)
            : this.#binaryType === "blob" ? new TarveBlob([bytes])
            : Buffer.from(bytes.buffer as ArrayBuffer, bytes.byteOffset, bytes.byteLength);
        }
        this.dispatchEvent(new MessageEvent("message", { data, origin: this.#origin }));
        return;
      }
      case "error":
        this.dispatchEvent(new ErrorEvent("error", { message: String(value) }));
        return;
      case "close":
        if (this.readyState === WebSocket.CLOSED) return;
        this.#discarded += host.wsBuffered(this.#id);
        this.readyState = WebSocket.CLOSED;
        sockets.delete(this.#id);
        this.dispatchEvent(new CloseEvent("close", { code, reason: String(value), wasClean: !!clean }));
    }
  }
}

globals.__tarveWebSocketEvent = (id: number, kind: string, value: unknown, code?: number, clean?: boolean) => {
  sockets.get(id)?.[RECEIVE](kind, value, code, clean);
};

export { CloseEvent, ErrorEvent, MessageEvent };
