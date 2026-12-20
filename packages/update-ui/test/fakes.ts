/**
 * What the update-ui scenarios run against, on Bun, Node.js and txiki.js alike: a fake update
 * server (a `fetch` serving releases signed with a fresh Ed25519 key through Web Crypto), a clock
 * the test moves, and a fake app whose windows are headless apps.
 */
import { createApp, updatePlatform, type AppErrorEvent, type AppHandle, type QuitRequest, type RelaunchOptions, type ReportErrorOptions, type VNode } from "@tarve/core";
import { HeadlessBridge } from "@tarve/headless";
import type { Updater, UpdaterApp, UpdaterClock, UpdaterState } from "../src/index";

const encoder = new TextEncoder();

function base64(bytes: Uint8Array): string {
  let text = "";
  for (const byte of bytes) text += String.fromCharCode(byte);
  return btoa(text);
}

const hex = (bytes: Uint8Array) => Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("");

/** An executable for this platform as downloadUpdate and installUpdate check it: its magic bytes, then `size` bytes in all. */
export function fakeExecutable(size: number, fill: number): Uint8Array {
  const platform = updatePlatform();
  const magic = platform.startsWith("win32") ? [0x4d, 0x5a] : platform.startsWith("darwin") ? [0xcf, 0xfa, 0xed, 0xfe] : [0x7f, 0x45, 0x4c, 0x46];
  const bytes = new Uint8Array(size).fill(fill);
  bytes.set(magic);
  return bytes;
}

export interface Release {
  version: string;
  executable: Uint8Array;
  notes?: string;
}

const CHUNK = 16_384;

interface Held {
  after: number;
  released: Promise<void>;
  release(): void;
}

function abortError(): Error {
  return Object.assign(new Error("The operation was aborted"), { name: "AbortError" });
}

export class FakeUpdateServer {
  readonly url = "https://updates.example.test/app/latest.json";
  /** The file names asked for, in order. */
  readonly requests: string[] = [];
  /** Every request fails as a network failure does (no response). */
  offline = false;
  #publicKey = "";
  #keys: CryptoKeyPair | undefined;
  readonly #files = new Map<string, Uint8Array>();
  readonly #status = new Map<string, number>();
  readonly #held = new Map<string, Held>();

  static async create(): Promise<FakeUpdateServer> {
    const server = new FakeUpdateServer();
    server.#keys = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]) as CryptoKeyPair;
    server.#publicKey = base64(new Uint8Array(await crypto.subtle.exportKey("raw", server.#keys.publicKey)));
    return server;
  }

  get publicKey(): string {
    return this.#publicKey;
  }

  static fileOf(version: string): string {
    return `App-${version}.bin`;
  }

  /** Makes `release` the latest: its executable and a signed latest.json (signed with `keys`, by default the server's). */
  async publish(release: Release, keys = this.#keys!): Promise<void> {
    const file = FakeUpdateServer.fileOf(release.version);
    this.#files.set(file, release.executable);
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", release.executable as Uint8Array<ArrayBuffer>));
    const manifest = {
      version: release.version,
      ...(release.notes ? { notes: release.notes } : {}),
      pubDate: "2026-12-01T00:00:00.000Z",
      platforms: { [updatePlatform()]: { url: file, sha256: hex(digest), size: release.executable.length } },
    };
    const payload = JSON.stringify(manifest);
    const signature = new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, keys.privateKey, encoder.encode(payload)));
    this.#files.set("latest.json", encoder.encode(JSON.stringify({ payload, signature: base64(signature) })));
  }

  /** `name` answers with HTTP `status` (undefined: as it is). */
  fail(name: string, status: number | undefined): void {
    if (status === undefined) this.#status.delete(name);
    else this.#status.set(name, status);
  }

  /** The body of `name` stops after `after` bytes until `release()`. */
  hold(name: string, after: number): () => void {
    let release!: () => void;
    const released = new Promise<void>(resolve => { release = resolve; });
    this.#held.set(name, { after, released, release });
    return () => {
      this.#held.delete(name);
      release();
    };
  }

  readonly fetch = (async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const url = new URL(typeof input === "object" && "url" in input ? input.url : String(input));
    const name = url.pathname.slice(url.pathname.lastIndexOf("/") + 1);
    this.requests.push(name);
    if (this.offline) throw new TypeError("fetch failed: the network is unreachable");
    const status = this.#status.get(name);
    if (status !== undefined) return new Response("failed", { status });
    const body = this.#files.get(name);
    if (!body) return new Response("missing", { status: 404 });
    const held = this.#held.get(name);
    const signal = init?.signal;
    let offset = 0;
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        signal?.addEventListener("abort", () => {
          try {
            controller.error(abortError());
          } catch {}
        });
      },
      async pull(controller) {
        if (held && offset >= held.after) await held.released;
        if (signal?.aborted) return;
        if (offset >= body.length) {
          controller.close();
          return;
        }
        const chunk = body.slice(offset, offset + CHUNK);
        offset += chunk.length;
        controller.enqueue(chunk);
      },
    });
    return new Response(stream, { headers: { "content-length": String(body.length) } });
  }) as typeof fetch;
}

/** Time that moves only when the test says. */
export class ManualClock implements UpdaterClock {
  time: number;
  readonly #timers = new Map<number, { at: number; callback: () => void }>();
  #next = 1;

  constructor(start = Date.UTC(2026, 11, 1)) {
    this.time = start;
  }

  now(): number {
    return this.time;
  }

  setTimeout(callback: () => void, ms: number): unknown {
    const id = this.#next++;
    this.#timers.set(id, { at: this.time + Math.max(0, ms), callback });
    return id;
  }

  clearTimeout(handle: unknown): void {
    this.#timers.delete(handle as number);
  }

  /** How long until each pending timer, soonest first. */
  pending(): number[] {
    return [...this.#timers.values()].map(timer => timer.at - this.time).sort((a, b) => a - b);
  }

  /** Moves time `ms` forward, running each timer as it falls due, in order. */
  advance(ms: number): void {
    const end = this.time + ms;
    for (;;) {
      let first: [number, { at: number; callback: () => void }] | undefined;
      for (const entry of this.#timers) if (entry[1].at <= end && (!first || entry[1].at < first[1].at)) first = entry;
      if (!first) break;
      this.#timers.delete(first[0]);
      this.time = first[1].at;
      first[1].callback();
    }
    this.time = end;
  }
}

export interface FakeApp extends UpdaterApp {
  /** The windows the updater opened, oldest first. */
  readonly windows: AppHandle[];
  /** What the app's `onError` heard through `reportError`, oldest first. */
  readonly errors: AppErrorEvent[];
  /** Settles once a relaunch closed the app, ran its cleanup and started the program again; `cleanupError` is what the cleanup threw. */
  relaunched: Promise<void> | undefined;
  cleanupError: unknown;
  /** Called as a relaunch starts the program again. */
  onRestart?: () => void;
  /** The first frame is on screen: settles `ready`. */
  firstFrame(): void;
  /** `app.quit()`: asks the quit handlers, then the windows close and `closed` settles. */
  quit(): boolean;
  /** The main window closes: no quit handler is asked. */
  close(): void;
}

/**
 * An app as the updater sees it, in `@tarve/core`'s order: a quit or relaunch asks every quit
 * handler synchronously; a relaunch then closes, runs its cleanup once the app closed (a task
 * later), starts the program again and settles `closed`.
 */
export function fakeApp(): FakeApp {
  let firstFrame!: () => void;
  let closeApp!: () => void;
  const ready = new Promise<void>(resolve => { firstFrame = resolve; });
  const closed = new Promise<void>(resolve => { closeApp = resolve; });
  const windows: AppHandle[] = [];
  const handlers = new Set<(request: QuitRequest) => void>();
  const ask = (reason: QuitRequest["reason"]) => {
    let prevented = false;
    const request: QuitRequest = { reason, get defaultPrevented() { return prevented; }, preventDefault() { prevented = true; } };
    for (const handler of [...handlers]) handler(request);
    return !prevented;
  };
  const closeWindows = () => {
    for (const window of windows) window.close();
  };
  const app: FakeApp = {
    ready,
    closed,
    windows,
    errors: [],
    relaunched: undefined,
    cleanupError: undefined,
    firstFrame,
    openWindow(view: () => VNode) {
      const window = createApp(view, { debug: true, bridge: new HeadlessBridge({ width: 520, height: 420 }) });
      windows.push(window);
      return window;
    },
    onQuitRequest(handler) {
      handlers.add(handler);
      return () => { handlers.delete(handler); };
    },
    reportError(error: unknown, options?: ReportErrorOptions) {
      app.errors.push({ error: error instanceof Error ? error : new Error(String(error)), source: options?.source ?? "app", ...(options?.event === undefined ? {} : { event: options.event }) });
    },
    relaunch(options?: RelaunchOptions) {
      if (!ask("relaunch")) return false;
      closeWindows();
      app.relaunched = (async () => {
        await new Promise(resolve => setTimeout(resolve, 0));
        try {
          await options?.cleanup?.();
        } catch (error) {
          app.cleanupError = error;
        }
        app.onRestart?.();
        closeApp();
      })();
      return true;
    },
    quit() {
      if (!ask("app")) return false;
      closeWindows();
      closeApp();
      return true;
    },
    close() {
      closeWindows();
      closeApp();
    },
  };
  return app;
}

/** Settles with the updater's state once `predicate` holds; rejects after `timeoutMs` instead of hanging. */
export function until(updater: Updater, predicate: (state: UpdaterState) => boolean, what: string, timeoutMs = 10_000): Promise<UpdaterState> {
  if (predicate(updater.state)) return Promise.resolve(updater.state);
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      stop();
      reject(new Error(`Timed out waiting for ${what}; the updater is ${JSON.stringify(updater.state.phase)}`));
    }, timeoutMs);
    const stop = updater.subscribe(state => {
      if (!predicate(state)) return;
      clearTimeout(timer);
      stop();
      resolve(state);
    });
  });
}
