import { canvasBitmapSymbols, canvasLibraryPath, type CanvasBitmapSymbols } from "./bridge/binding";
import { serializeImageSource, type SerializedImageSource } from "./components/image";

/**
 * What draws `OffscreenCanvas` bitmaps and holds the pixels `drawImage` and `ImageBitmap` take
 * of them (native/src/tree/offscreen.rs), apart from any app: Tarve's native library (in this
 * process, or with Bun on Android in the activity's, over the bridge socket), or the WebAssembly
 * runtime @tarve/headless loaded. Handles are the engine's own: a
 * tree reads its images by handle only when it runs on the same engine (`encodingFor`).
 */
export interface CanvasEngine {
  /** A transparent `width`×`height` bitmap: its handle. */
  create(width: number, height: number): number;
  /**
   * Draws `list` (native/src/canvas.rs reads it) on the bitmap, `images` its image sources as
   * JSON; a list of another size starts the bitmap over at that size. Why images it names drew
   * nothing, "" when all drew.
   */
  draw(bitmap: number, list: Uint8Array, images: string): string;
  /** The bitmap's pixels in the rect as straight-alpha RGBA rows, transparent black outside it. */
  read(bitmap: number, x: number, y: number, width: number, height: number): Uint8Array;
  /** An image of the bitmap's pixels now: its handle. */
  snapshot(bitmap: number): number;
  /** An image of the bitmap's pixels, which start over transparent: its handle. */
  transfer(bitmap: number): number;
  /** The image's `length` bytes of premultiplied RGBA rows. */
  pixels(image: number, length: number): Uint8Array;
  /** Lets a bitmap or an image go. */
  release(handle: number): void;
  /** The bitmaps (of this thread) and images held, and the bytes of their pixels. */
  stats(): { bitmaps: number; images: number; bytes: number };
  /**
   * `toDataURL`, `toBlob`, `convertToBlob` (native/src/tree/image_bitmaps.rs): straight-alpha
   * RGBA rows as an `image/png`, `image/jpeg` or `image/webp` file, at `quality` 0–1 (NaN: none).
   */
  encode(rgba: Uint8Array, width: number, height: number, type: string, quality: number): Uint8Array<ArrayBuffer>;
  /**
   * createImageBitmap: an image of what `request` (JSON) names, cropped, scaled and flipped as it
   * asks; `bytes` are its pixels or file when it names no image of its own. Its handle and size.
   */
  imageBitmap(request: string, bytes: Uint8Array): { handle: number; width: number; height: number };
}

/**
 * Filled by @tarve/headless once its runtime loads: `engine` draws the OffscreenCanvases made
 * from then on. `encoding` is, while a bridge writes a command, the engine whose images its tree
 * reads by handle.
 */
interface EngineSlot { engine?: CanvasEngine; encoding?: CanvasEngine }
const SLOT = Symbol.for("tarve.canvasEngine");

function slot(): EngineSlot {
  return (globalThis as Record<symbol, EngineSlot | undefined>)[SLOT] ??= {};
}

/** Writes a command for a bridge (`write`), whose tree reads `engine`'s images by handle. */
export function encodingFor<T>(engine: CanvasEngine | undefined, write: () => T): T {
  const held = slot(), previous = held.encoding;
  held.encoding = engine;
  try {
    return write();
  } finally {
    held.encoding = previous;
  }
}

const encoder = new TextEncoder(), decoder = new TextDecoder();
/** The C ABI's i32 range, which reads far outside any bitmap the same as the number asked for. */
const i32 = (value: number) => Math.max(-0x80000000, Math.min(0x7fffffff, value));

/** The engine of a native library, bound on first use (`canvasBitmapSymbols`). */
class LibraryEngine implements CanvasEngine {
  private bound: CanvasBitmapSymbols | undefined;
  private readonly warnings = new Uint8Array(1024);
  constructor(private readonly path: string) {}
  private get symbols(): CanvasBitmapSymbols {
    return this.bound ??= canvasBitmapSymbols(this.path);
  }
  private error(): Error {
    const out = new Uint8Array(4096);
    return new Error(decoder.decode(out.subarray(0, Math.max(0, this.symbols.tarve_last_error(out, out.length)))));
  }
  /** A handle the C ABI returned as an i32, -1 when it failed. */
  private handle(result: number): number {
    if (result === -1) throw this.error();
    return result >>> 0;
  }
  create(width: number, height: number): number {
    return this.handle(this.symbols.tarve_canvas_bitmap_new(width, height));
  }
  draw(bitmap: number, list: Uint8Array, images: string): string {
    const json = encoder.encode(images);
    const written = this.symbols.tarve_canvas_bitmap_draw(bitmap, list, list.byteLength, json, json.byteLength, this.warnings, this.warnings.length);
    if (written < 0) throw this.error();
    return written ? decoder.decode(this.warnings.subarray(0, written)) : "";
  }
  read(bitmap: number, x: number, y: number, width: number, height: number): Uint8Array {
    const out = new Uint8Array(width * height * 4);
    if (this.symbols.tarve_canvas_bitmap_read(bitmap, i32(x), i32(y), width, height, out, out.byteLength) !== 0) throw this.error();
    return out;
  }
  snapshot(bitmap: number): number {
    return this.handle(this.symbols.tarve_canvas_bitmap_snapshot(bitmap));
  }
  transfer(bitmap: number): number {
    return this.handle(this.symbols.tarve_canvas_bitmap_transfer(bitmap));
  }
  pixels(image: number, length: number): Uint8Array {
    const out = new Uint8Array(length);
    if (this.symbols.tarve_canvas_image_pixels(image, out, length) !== 0) throw this.error();
    return out;
  }
  release(handle: number): void {
    this.symbols.tarve_canvas_release(handle);
  }
  stats(): { bitmaps: number; images: number; bytes: number } {
    const out = new Uint8Array(24);
    if (this.symbols.tarve_canvas_stats(out) !== 0) throw this.error();
    const view = new DataView(out.buffer);
    return { bitmaps: view.getFloat64(0, true), images: view.getFloat64(8, true), bytes: view.getFloat64(16, true) };
  }
  encode(rgba: Uint8Array, width: number, height: number, type: string, quality: number): Uint8Array<ArrayBuffer> {
    const name = encoder.encode(type);
    const length = this.symbols.tarve_canvas_encode(rgba, rgba.byteLength, width, height, name, name.byteLength, quality);
    if (length < 0) throw this.error();
    const file = new Uint8Array(length);
    if (this.symbols.tarve_canvas_encoded(file, length) !== 0) throw this.error();
    return file;
  }
  imageBitmap(request: string, bytes: Uint8Array): { handle: number; width: number; height: number } {
    const json = encoder.encode(request), size = new Uint32Array(2);
    const handle = this.handle(this.symbols.tarve_canvas_image_bitmap(json, json.byteLength, bytes, bytes.byteLength, size));
    return { handle, width: size[0]!, height: size[1]! };
  }
}

const libraryEngines = new Map<string, CanvasEngine>();

/**
 * The engine of the native library at `path` (a BunFfiBridge's trees read its images): in this
 * process, or with Bun on Android in the activity's, over the bridge socket.
 */
export function libraryCanvasEngine(path: string): CanvasEngine {
  let engine = libraryEngines.get(path);
  if (!engine) libraryEngines.set(path, engine = new LibraryEngine(path));
  return engine;
}

/**
 * The engine new bitmaps are drawn on, and canvas pixels encoded and made ImageBitmaps with:
 * @tarve/headless's once it loaded, else Tarve's native library.
 */
export function canvasEngine(): CanvasEngine {
  return slot().engine ?? libraryCanvasEngine(canvasLibraryPath());
}

/** Native bitmaps whose owner was collected go. */
const ownerless = new FinalizationRegistry<{ engine: CanvasEngine; handle: number }>(({ engine, handle }) => engine.release(handle));

/**
 * A transparent `width`×`height` bitmap that goes once `owner` is collected, on @tarve/headless's
 * engine once it loaded, else on Tarve's native library in this process.
 */
export function newBitmap(owner: object, width: number, height: number): { engine: CanvasEngine; handle: number } {
  let engine: CanvasEngine, handle: number;
  try {
    engine = canvasEngine();
    handle = engine.create(width, height);
  } catch (error) {
    throw new DOMException(`OffscreenCanvas draws with Tarve's native library, or with @tarve/headless's runtime once loaded (loadHeadlessRuntime): ${error instanceof Error ? error.message : String(error)}`, "NotSupportedError");
  }
  ownerless.register(owner, { engine, handle });
  return { engine, handle };
}

/** Pixels whose owners all let go, or which nothing can name any more, go. */
const released = new FinalizationRegistry<{ engine: CanvasEngine; handle: number }>(({ engine, handle }) => engine.release(handle));
/** Tells the images of pixels sent as RGBA apart in a tree's image cache. */
let sentAsRgba = 0;

/**
 * Pixels an engine holds under a handle: an OffscreenCanvas's as `drawImage` or `createPattern`
 * took them, or an `ImageBitmap`'s. Each owner (the canvas while unchanged, a list until native
 * read it, an ImageBitmap until closed) holds them once and lets go when done, and they go with
 * the last; an owner that cannot tell when it is done (a node's `canvas` prop) never lets go, and
 * they go once nothing can name them.
 */
export class BitmapPixels {
  private holds = 1;
  private rgba: SerializedImageSource | undefined;
  constructor(readonly engine: CanvasEngine, readonly handle: number, readonly width: number, readonly height: number) {
    released.register(this, { engine, handle }, this);
  }
  hold(): void {
    this.holds++;
  }
  release(): void {
    if (this.holds <= 0 || --this.holds > 0) return;
    released.unregister(this);
    this.engine.release(this.handle);
  }
  /** `{ bitmap }` for a tree on its engine; for any other, the pixels as an RGBA image. */
  toJSON(): unknown {
    if (slot().encoding === this.engine) return { bitmap: this.handle };
    return this.rgba ??= serializeImageSource({ rgba: this.engine.pixels(this.handle, this.width * this.height * 4), width: this.width, height: this.height, premultiplied: true, cacheKey: `bitmap:${++sentAsRgba}` });
  }
}
