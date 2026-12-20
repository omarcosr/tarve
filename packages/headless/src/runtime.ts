import { readFileSync } from "node:fs";
import type { CanvasEngine } from "@tarve/core";
// `with { type: "file" }` is how Tarve apps reach files on every runtime: Bun resolves it to the
// path, the Node.js bundle (`tarve run --runtime node`) copies the file next to itself and the
// txiki.js build embeds it (packages/core/esbuild-file-imports.ts, txiki-build.ts).
import interFont from "../fonts/InterVariable.ttf" with { type: "file" };
import monoFont from "../fonts/JetBrainsMono.ttf" with { type: "file" };
import { headlessClipboard } from "./clipboard";

/** The part of the wasm-bindgen output this package uses (see native/src/web.rs). */
export interface WebTreeHandle {
  command(command: string): void;
  advanceClock(nowMs: number): void;
  resize(width: number, height: number, scale: number): void;
  frame(nowMs: number): boolean;
  pixelsPtr(): number;
  pixelsLen(): number;
  deviceWidth(): number;
  deviceHeight(): number;
  nextTickMs(): number;
  takeEvents(): string;
  takeRemoteImageRequests(): string;
  finishRemoteImage(url: string, bytes: Uint8Array, error?: string): void;
  setEnvironment(fontScale: number, reducedMotion: boolean): void;
  free(): void;
}

/** zlib streams from the WebAssembly runtime (native/crates/tarve-zlib): the PNG encoder's, on every engine. */
export interface HeadlessZlib {
  /** A zlib-wrapped deflate stream of `data` at `level` (0–9). */
  deflate(data: Uint8Array, level: number): Uint8Array;
  /** The bytes of a zlib stream; throws when `data` is not one. */
  inflate(data: Uint8Array): Uint8Array;
}

interface WasmModule extends HeadlessZlib {
  initSync(options: { module: BufferSource }): { memory: WebAssembly.Memory };
  registerFont(bytes: Uint8Array, generics: string): void;
  setClipboard(clipboard: { text(): string | undefined; setText(text: string): void }): void;
  WebTree: new (document: string) => WebTreeHandle;
  canvasBitmapNew(width: number, height: number): number;
  canvasBitmapDraw(bitmap: number, list: Uint8Array, images: string): string;
  canvasBitmapRead(bitmap: number, x: number, y: number, width: number, height: number): Uint8Array;
  canvasBitmapSnapshot(bitmap: number): number;
  canvasBitmapTransfer(bitmap: number): number;
  canvasImagePixels(image: number): Uint8Array;
  canvasRelease(handle: number): boolean;
  canvasStats(): Float64Array;
  canvasEncode(rgba: Uint8Array, width: number, height: number, type: string, quality: number): Uint8Array<ArrayBuffer>;
  canvasImageBitmap(request: Uint8Array, bytes: Uint8Array): Uint32Array;
  shortcutKey(key: string, unmodified: string, code: string, shift: boolean, altGr: boolean, platform: string, latinLayout: boolean | undefined): string[];
}

/** Where @tarve/core looks for the engine OffscreenCanvases draw on (packages/core/src/canvas-engine.ts). */
const CANVAS_ENGINE = Symbol.for("tarve.canvasEngine");
type CanvasEngineSlot = { engine?: CanvasEngine; encoding?: CanvasEngine };

/** @tarve/core's slot for this runtime's OffscreenCanvas engine (`engine`), and the one a command being written is for (`encoding`). */
export function canvasEngineSlot(): CanvasEngineSlot {
  return (globalThis as Record<symbol, CanvasEngineSlot | undefined>)[CANVAS_ENGINE] ??= {};
}

/** The C ABI's i32 range, which reads far outside any bitmap the same as the number asked for. */
const i32 = (value: number) => Math.max(-0x80000000, Math.min(0x7fffffff, value));

/** OffscreenCanvas bitmaps drawn by this runtime (native/src/tree/offscreen.rs): its trees read their images by handle. */
function wasmCanvasEngine(module: WasmModule): CanvasEngine {
  return {
    create: (width, height) => module.canvasBitmapNew(width, height),
    draw: (bitmap, list, images) => module.canvasBitmapDraw(bitmap, list, images),
    read: (bitmap, x, y, width, height) => module.canvasBitmapRead(bitmap, i32(x), i32(y), width, height),
    snapshot: (bitmap) => module.canvasBitmapSnapshot(bitmap),
    transfer: (bitmap) => module.canvasBitmapTransfer(bitmap),
    pixels: (image) => module.canvasImagePixels(image),
    release: (handle) => { module.canvasRelease(handle); },
    stats: () => {
      const [bitmaps = 0, images = 0, bytes = 0] = module.canvasStats();
      return { bitmaps, images, bytes };
    },
    encode: (rgba, width, height, type, quality) => module.canvasEncode(rgba, width, height, type, quality),
    imageBitmap: (request, bytes) => {
      const [handle = 0, width = 0, height = 0] = module.canvasImageBitmap(new TextEncoder().encode(request), bytes);
      return { handle, width, height };
    },
  };
}

/** A font to register before rendering, e.g. a CJK or emoji font. */
export interface HeadlessFont {
  data: Uint8Array;
  /** CSS generic families it serves: `sans-serif`, `monospace`, `emoji`… */
  families: readonly string[];
}

export interface HeadlessRuntimeOptions {
  /** Extra fonts, registered after the bundled Inter and JetBrains Mono. */
  fonts?: readonly HeadlessFont[];
}

export interface HeadlessRuntime {
  memory: WebAssembly.Memory;
  WebTree: WasmModule["WebTree"];
  zlib: HeadlessZlib;
  /**
   * Which build runs: `simd` (wasm simd128, about twice as fast to paint) where the engine has
   * WebAssembly SIMD, else `baseline`. Both render the same pixels.
   */
  build: "simd" | "baseline";
  /** What OffscreenCanvases made once it loaded draw on: the same pixels as a headless `<canvas>`, by handle. */
  canvasEngine: CanvasEngine;
}

const SANS = ["system-ui", "ui-sans-serif", "sans-serif", "serif", "ui-serif", "cursive", "fantasy", "emoji"];
const MONO = ["monospace", "ui-monospace"];

let runtime: Promise<HeadlessRuntime> | undefined;
let loaded: HeadlessRuntime | undefined;
let wasmModule: WasmModule | undefined;

/** The smallest module with a v128 value: engines without WebAssembly SIMD (txiki.js's WAMR) reject it. */
const SIMD_PROBE = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11]);

type FileModule = { default: string };

/** The build this engine can compile, chosen by feature detection: the glue module and the path of its binary. */
async function wasmBuild(): Promise<{ build: HeadlessRuntime["build"]; module: WasmModule; binary: string }> {
  const build = WebAssembly.validate(SIMD_PROBE) ? "simd" : "baseline";
  try {
    // Literal specifiers, so bundlers (Node.js and txiki.js builds) include both builds.
    const [module, binary] = await (build === "simd"
      ? Promise.all([import("../wasm/tarve_web.js"), import("../wasm/tarve_web_bg.wasm", { with: { type: "file" } })])
      : Promise.all([import("../wasm/baseline/tarve_web.js"), import("../wasm/baseline/tarve_web_bg.wasm", { with: { type: "file" } })]));
    return { build, module: module as WasmModule, binary: (binary as unknown as FileModule).default };
  } catch (cause) {
    throw new Error(`@tarve/headless: could not load the ${build} WebAssembly runtime. In the Tarve repository, build it with \`bun run build:wasm\`.`, { cause });
  }
}

/**
 * Loads the WebAssembly build of Tarve's native tree and the bundled fonts, once per process.
 * There are no system fonts here: text renders with the same Inter and JetBrains Mono on every
 * machine, which is what makes captures comparable across platforms.
 */
export function loadHeadlessRuntime(options: HeadlessRuntimeOptions = {}): Promise<HeadlessRuntime> {
  runtime ??= (async () => {
    const { build, module, binary } = await wasmBuild();
    const { memory } = module.initSync({ module: readFileSync(binary) });
    module.registerFont(readFileSync(interFont), SANS.join(","));
    module.registerFont(readFileSync(monoFont), MONO.join(","));
    module.setClipboard(headlessClipboard);
    wasmModule = module;
    const canvasEngine = wasmCanvasEngine(module);
    canvasEngineSlot().engine = canvasEngine;
    loaded = { memory, WebTree: module.WebTree, zlib: { deflate: module.deflate, inflate: module.inflate }, build, canvasEngine };
    return loaded;
  })();
  return runtime.then((ready) => {
    for (const font of options.fonts ?? []) registerHeadlessFont(font);
    return ready;
  });
}

/** Registers a font for every tree created afterwards. Call after `loadHeadlessRuntime`. */
export function registerHeadlessFont(font: HeadlessFont): void {
  if (!wasmModule) throw new Error("@tarve/headless: call loadHeadlessRuntime() before registering fonts");
  wasmModule.registerFont(font.data, font.families.join(","));
}

/** A key press, as `shortcutKey` reads it. */
export interface ShortcutKeyPress {
  /** The key's name as `normalizeHotkey` writes it (`С`, `>`, `Enter`). */
  key: string;
  /** Its DOM `code` (`KeyC`, `Comma`, `Enter`). */
  code: string;
  /** What the key types with no modifier held, whose script decides (Hebrew's `ת` at `Comma`, where Shift types `>`). Default: `key`. */
  unmodified?: string;
  shift?: boolean;
  /** AltGr is held: the character it types is its own key (`€` at `KeyE`). */
  altGr?: boolean;
  /** The `process.platform` the window runs on. */
  platform: string;
  /** Whether the layout types Latin letters, which only Windows and macOS tell. */
  latinLayout?: boolean;
}

/**
 * What a key press means to shortcuts, as a desktop window decides it (native/src/shortcut.rs):
 * the key they match first and, when there is one, the US key at its place they match after it
 * (`Ctrl+С` at `KeyC`: `С`, then `C`). Call after `loadHeadlessRuntime`.
 */
export function shortcutKey(press: ShortcutKeyPress): { key: string; fallback?: string } {
  if (!wasmModule) throw new Error("@tarve/headless: call and await loadHeadlessRuntime() first");
  const { key, code, unmodified = key, shift = false, altGr = false, platform, latinLayout } = press;
  const [shortcut = key, fallback] = wasmModule.shortcutKey(key, unmodified, code, shift, altGr, platform, latinLayout);
  return fallback === undefined ? { key: shortcut } : { key: shortcut, fallback };
}

/** The loaded runtime, for code that cannot await (bridges start synchronously). */
export function headlessRuntime(): HeadlessRuntime {
  if (!loaded) throw new Error("@tarve/headless: call and await loadHeadlessRuntime() first");
  return loaded;
}
