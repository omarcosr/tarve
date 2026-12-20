/**
 * The scenarios every runtime runs: Bun (`bun test`), Node.js (`node --test`) and txiki.js (an
 * executable), from lottie.test.ts and txiki.ts (scripts/runtimes-smoke.ts runs the last two).
 * The plugin opens its library with the runtime's FFI (bun:ffi, node:ffi, tjs:ffi). They use
 * only the package API and plain thrown errors: txiki.js has no `expect`.
 */
import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { Window, createApp, hostPluginTarget, readPluginManifest, type AppHandle, type NativeBridge } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import lottie, { Lottie, LottiePlayer, LottieUnsupportedError, openLottie, type LottieController } from "../src/index";
import { surfaceClock } from "../src/lottie-view";
import { assertSupported } from "../src/registry";
import shapes from "../fixtures/shapes.json" with { type: "json" };

export interface Scenario {
  name: string;
  run(): Promise<void>;
}

type NativeEvent = Parameters<Parameters<NativeBridge["start"]>[1]>[0];
type NativeCommand = Parameters<NativeBridge["send"]>[0];

/**
 * The plugin's library for this process, from package.json `tarve.native`, if built. Bundled for
 * Node.js this file runs from elsewhere: TARVE_ENTRY is where its entry was.
 */
export function hostLibrary(): string | undefined {
  const target = hostPluginTarget();
  const here = process.env.TARVE_ENTRY ? dirname(process.env.TARVE_ENTRY) : import.meta.dirname;
  const path = target ? readPluginManifest(resolve(here, ".."))?.native[target] : undefined;
  return path && existsSync(path) ? path : undefined;
}

const encoder = new TextEncoder();
const shapesJson = encoder.encode(JSON.stringify(shapes));

function check(condition: boolean, what: string): void {
  if (!condition) throw new Error(what);
}

/** JSON text with object keys in order: key order is not part of a value. */
function canonical(value: unknown): string {
  return JSON.stringify(value, (_key, item: unknown) => item && typeof item === "object" && !Array.isArray(item)
    ? Object.fromEntries(Object.entries(item).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
    : item);
}

function equal(actual: unknown, expected: unknown, what: string): void {
  if (canonical(actual) !== canonical(expected)) throw new Error(`${what}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
}

function throws(callback: () => unknown, pattern: RegExp, what: string): void {
  try {
    callback();
  } catch (error) {
    if (pattern.test((error as Error).message)) return;
    throw new Error(`${what}: threw ${(error as Error).message}, expected ${pattern}`);
  }
  throw new Error(`${what}: did not throw`);
}

function pixel(rgba: Uint8Array | Uint8ClampedArray, width: number, x: number, y: number): number[] {
  return [...rgba.subarray((y * width + x) * 4, (y * width + x) * 4 + 4)];
}

function near(actual: number[], expected: number[], what: string): void {
  if (actual.some((value, index) => Math.abs(value - expected[index]!) > 1)) throw new Error(`${what}: expected ${JSON.stringify(expected)} (±1), got ${JSON.stringify(actual)}`);
}

function crc32(bytes: Uint8Array): number {
  let crc = ~0;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return ~crc >>> 0;
}

/** A ZIP file of stored entries: what a `.lottie` archive is. */
function zip(entries: Record<string, Uint8Array>): Uint8Array {
  const encoder = new TextEncoder();
  const parts: Uint8Array[] = [];
  const directory: Uint8Array[] = [];
  let offset = 0;
  const header = (signature: number, central: boolean, name: Uint8Array, data: Uint8Array, at: number) => {
    const bytes = new Uint8Array((central ? 46 : 30) + name.length);
    const view = new DataView(bytes.buffer);
    let position = 0;
    const u16 = (value: number) => { view.setUint16(position, value, true); position += 2; };
    const u32 = (value: number) => { view.setUint32(position, value, true); position += 4; };
    u32(signature);
    if (central) u16(20);
    u16(20); u16(0); u16(0); u16(0); u16(0);
    u32(crc32(data)); u32(data.length); u32(data.length); u16(name.length); u16(0);
    if (central) { u16(0); u16(0); u16(0); u32(0); u32(at); }
    bytes.set(name, position);
    return bytes;
  };
  for (const [path, data] of Object.entries(entries)) {
    const name = encoder.encode(path);
    const local = header(0x04034b50, false, name, data, offset);
    directory.push(header(0x02014b50, true, name, data, offset));
    parts.push(local, data);
    offset += local.length + data.length;
  }
  const size = directory.reduce((total, entry) => total + entry.length, 0);
  const end = new Uint8Array(22);
  const view = new DataView(end.buffer);
  view.setUint32(0, 0x06054b50, true);
  view.setUint16(8, directory.length, true);
  view.setUint16(10, directory.length, true);
  view.setUint32(12, size, true);
  view.setUint32(16, offset, true);
  const out = new Uint8Array(offset + size + 22);
  let at = 0;
  for (const part of [...parts, ...directory, end]) {
    out.set(part, at);
    at += part.length;
  }
  return out;
}

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  /** The tree the app started with. */
  document: unknown;
  private listener?: (event: NativeEvent) => void;
  start(document: unknown, onEvent: (event: NativeEvent) => void): void {
    this.document = document;
    this.listener = onEvent;
    queueMicrotask(() => onEvent({ type: "ready" }));
  }
  send(command: NativeCommand): void {
    this.commands.push(command);
    if (command.type === "close") queueMicrotask(() => this.listener?.({ type: "closed" }));
  }
  join(): void {}
  emit(event: NativeEvent): void {
    this.listener?.(event);
  }
  sent<T extends NativeCommand["type"]>(type: T): Extract<NativeCommand, { type: T }>[] {
    return this.commands.filter(command => command.type === type) as Extract<NativeCommand, { type: T }>[];
  }
}

/** An app with the plugin over a bridge the scenario drives. */
async function withApp(view: () => ReturnType<typeof jsx>, run: (app: AppHandle, bridge: FakeBridge) => Promise<void>): Promise<void> {
  const bridge = new FakeBridge();
  const app = createApp(view, { bridge, plugins: [lottie] });
  try {
    await app.ready;
    await run(app, bridge);
  } finally {
    app.close();
    await app.closed;
  }
}

const empty = () => jsx(Window, { children: [] });

export const scenarios: Scenario[] = [
  {
    name: "the plugin's library opens Bodymovin JSON and draws its frames as straight-alpha RGBA",
    run: () => withApp(empty, async app => {
      {
        const animation = openLottie(shapesJson, { app });
        equal({ ...animation.info }, {
          first: 0, end: 60, fps: 30, width: 200, height: 200,
          markers: [{ name: "intro", start: 0, duration: 30 }, { name: "outro", start: 30, duration: 30 }],
          animations: [], animation: null, slots: ["accent"], warnings: [],
        }, "info");
        const frame = new Uint8ClampedArray(200 * 200 * 4);
        animation.render(0, 200, 200, "contain", frame);
        // The square (slot "accent", the file's 0.2, 0.45, 0.95) starts at (50, 60) and ends at (150, 60).
        near(pixel(frame, 200, 50, 60), [51, 115, 242, 255], "the square at frame 0");
        equal(pixel(frame, 200, 150, 60), [0, 0, 0, 0], "where the square goes, at frame 0");
        equal(pixel(frame, 200, 2, 2), [0, 0, 0, 0], "a corner");
        animation.render(59, 200, 200, "contain", frame);
        near(pixel(frame, 200, 150, 60), [51, 115, 242, 255], "the square at frame 59");
        equal(pixel(frame, 200, 50, 60), [0, 0, 0, 0], "where the square was, at frame 59");
        // Half size: the whole animation scaled into the box.
        const half = new Uint8Array(100 * 100 * 4);
        animation.render(0, 100, 100, "contain", half);
        near(pixel(half, 100, 25, 30), [51, 115, 242, 255], "the square at half size");
        throws(() => animation.render(0, 100, 100, "contain", frame), /cannot draw 100×100/, "a buffer of another size");
        animation.close();
        throws(() => animation.render(0, 200, 200, "contain", frame), /closed/, "a closed animation");
      }
    }),
  },
  {
    name: "slots recolour the animation; a .lottie archive opens its animations; bad data says why",
    run: () => withApp(empty, async app => {
      {
        const json = shapesJson;
        const animation = openLottie(json, { app, slots: { accent: "#00ff00" } });
        const frame = new Uint8Array(200 * 200 * 4);
        animation.render(0, 200, 200, "contain", frame);
        equal(pixel(frame, 200, 50, 60), [0, 255, 0, 255], "the square in the slot's colour");
        animation.setSlots({ accent: [1, 0, 0, 1] });
        animation.render(0, 200, 200, "contain", frame);
        equal(pixel(frame, 200, 50, 60), [255, 0, 0, 255], "the square in the new slot value");
        throws(() => animation.setSlots({ accent: "red" }), /not a #rrggbb colour/, "a slot value that is no colour");
        throws(() => animation.setSlots({ missing: 1 }), /no slot "missing"/, "an unknown slot");
        animation.close();

        const archive = zip({
          "manifest.json": encoder.encode(JSON.stringify({ version: "1", animations: [{ id: "first" }, { id: "second" }] })),
          "animations/first.json": encoder.encode(JSON.stringify({ ...shapes, fr: 24 })),
          "animations/second.json": json,
        });
        const first = openLottie(archive, { app });
        equal([first.info.animations, first.info.animation, first.info.fps], [["first", "second"], "first", 24], "the archive's first animation");
        first.close();
        const second = openLottie(archive, { app, animation: "second" });
        equal([second.info.animation, second.info.fps], ["second", 30], "the archive's second animation");
        second.close();
        throws(() => openLottie(archive, { app, animation: "third" }), /no animation "third"/, "an animation the archive lacks");
        throws(() => openLottie(encoder.encode("{\"v\":"), { app }), /not JSON/, "truncated JSON");
      }
    }),
  },
  {
    // One native app a process: the animations that must draw nothing are in its windows too.
    name: "<Lottie> draws into a frames surface of a shown window, which presents a frame only when the animation's frame changes; paused, hidden, off the window or in a hidden window it draws none",
    async run() {
      let controller: LottieController | undefined;
      const frames: number[] = [];
      let waiting: { count: number; resolve: () => void } | undefined;
      /** Resolves once `count` frames were drawn in all. */
      const drawn = (count: number) => new Promise<void>(resolve => {
        if (frames.length >= count) resolve();
        else waiting = { count, resolve };
      });
      /** The frames each of the others drew. */
      const others: Record<string, number[]> = { paused: [], hidden: [], away: [], unshown: [] };
      const other = (id: string, props: Record<string, unknown>) => jsx(Lottie, {
        id, src: shapes, width: 60, height: 60, autoplay: true, loop: true, ...props,
        onFrame: (frame: number) => others[id]!.push(frame),
      });
      const view = () => jsx(Window, {
        width: 240, height: 240,
        children: [
          jsx(Lottie, {
            id: "anim", src: shapes, width: 120, height: 120, autoplay: true, loop: true,
            ref: (handle: LottieController | null) => { controller = handle ?? undefined; },
            onFrame: (frame: number) => {
              frames.push(frame);
              if (waiting && frames.length >= waiting.count) {
                waiting.resolve();
                waiting = undefined;
              }
            },
          }),
          other("paused", { autoplay: false }),
          other("hidden", { style: { display: "none" } }),
          other("away", { style: { position: "absolute", left: 0, top: 2000 } }),
        ],
      });
      // Shown: a hidden window presents nothing, and gets no frames.
      const app = createApp(view, { plugins: [lottie] });
      try {
        await app.ready;
        const unshown = app.openWindow(() => jsx(Window, { width: 240, height: 240, visible: false, children: other("unshown", {}) }), { id: "unshown" });
        await unshown.ready;
        await drawn(2);
        // Ten frames of the animation (30 fps): the window presents about one frame for each, not
        // one per display refresh.
        const presented = (await app.inspect()).frames;
        const from = frames.length;
        await drawn(from + 10);
        const shown = (await app.inspect()).frames - presented;
        check(shown >= 8 && shown <= 13, `${shown} frames presented for 10 frames of the animation`);
        for (let index = from; index < frames.length; index++) check(frames[index] !== frames[index - 1], `frame ${frames[index]} drawn twice in a row`);

        controller!.pause();
        controller!.seek(59);
        await drawn(frames.length + 1);
        equal([frames.at(-1), controller!.playing, controller!.frame], [59, false, 59], "paused at the frame seeked to");
        // Over the dozen frames the shown one drew: the paused one its first frame only.
        equal(others, { paused: [0], hidden: [], away: [], unshown: [] }, "frames drawn by the paused, hidden, off-window and hidden-window ones");
      } finally {
        app.close();
        await app.closed;
      }
    },
  },
  {
    name: "a frame event sent early with others of its display frame draws the frame asked for, and keeps the animation's time",
    async run() {
      let time = 0;
      const asked: number[] = [];
      const drawn: number[] = [];
      const clock = surfaceClock(delay => { asked.push(delay); }, () => time);
      const info = { first: 0, end: 60, fps: 30, width: 10, height: 10, markers: [], animations: [], animation: null, slots: [], warnings: [] };
      const player = new LottiePlayer(info, clock, { draw: frame => drawn.push(frame) });
      player.play();
      player.setActive(true);
      clock.frame();
      equal([drawn, asked.map(Math.round)], [[0], [0, 33]], "the first frame, and frame 1 asked for 33 ms on");
      // Frame 1 is due at 33.3 ms; the core sends its event at 20 ms, the display frame's start.
      time = 20;
      clock.frame();
      equal(drawn, [0, 1], "frame 1 drawn for the time it shows");
      check(Math.abs(asked[2]! - (200 / 3 - 20)) < 0.01, `frame 2 asked for at 66.7 ms, ${asked[2]} ms after 20`);
    },
  },
  {
    name: "an ariaLabel gives <Lottie> the image role",
    run: async () => {
      const bridge = new FakeBridge();
      const app = createApp(() => jsx(Window, { children: jsx(Lottie, { id: "spinner", src: shapes, ariaLabel: "Loading" }) }), { bridge, plugins: [lottie] });
      try {
        await app.ready;
        type Node = { id?: string; aria?: unknown; children?: Node[] };
        const find = (node: Node): Node | undefined => node.id === "spinner" ? node : node.children?.map(find).find(Boolean);
        equal(find((bridge.document as { root: Node }).root)?.aria, { role: "img", label: "Loading" }, "the surface's accessible role and name");
      } finally {
        app.close();
        await app.closed;
      }
    },
  },
  {
    name: "macOS is not a target: the plugin says so",
    async run() {
      throws(() => assertSupported("darwin-arm64"), /does not support darwin-arm64: it runs on Windows, Linux and Android/, "macOS");
      try {
        assertSupported("darwin-arm64");
      } catch (error) {
        check(error instanceof LottieUnsupportedError, "a LottieUnsupportedError");
      }
      assertSupported("android-arm64");
    },
  },
];
