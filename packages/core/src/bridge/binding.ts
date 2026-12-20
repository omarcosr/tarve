import { nativePath } from "#tarve/runtime";
import { repairAsset } from "#tarve/assets";
import { runtimeHost } from "../host";
import { NATIVE_ABI_VERSION } from "../protocol";
import { remoteLibrary } from "./remote";

export function assertNativeAbiVersion(actual: number): void {
  if (actual !== NATIVE_ABI_VERSION) {
    throw new Error("Native ABI mismatch; expected " + NATIVE_ABI_VERSION + ", got " + actual + ". Rebuild the library.");
  }
}

/**
 * Library handles opened for one entry point, held for the life of the process: txiki.js closes a
 * dropped handle when it is collected, which unloads the library under the symbols and addresses
 * taken from it (a silent crash on the next call).
 */
const keepOpen: unknown[] = [];


type NativeSymbols = Record<"tarve_start" | "tarve_send" | "tarve_event_pipe_name" | "tarve_poll_events" | "tarve_open_external" | "tarve_last_error", (buffer: Uint8Array, length: number) => number> & { tarve_abi_version(): number; tarve_join(): number; tarve_bytes_put(bytes: Uint8Array, length: number): number; tarve_bytes_take(handle: number, out: Uint8Array, capacity: number): number; tarve_bytes_release(handle: number): number; tarve_allow_foreground(pid: number): number; tarve_prewarm?(renderer: number): number; tarve_wait_event_ready?(timeoutMs: number): number; tarve_media_sessions?(out: Uint8Array, capacity: number): number; tarve_fatal_dialog?(title: Uint8Array, titleLength: number, message: Uint8Array, messageLength: number): number; tarve_system_appearance?(out: Uint8Array, capacity: number): number; tarve_contrast?(out: Uint8Array, capacity: number): number; tarve_lifecycle?(): number; tarve_send_sets?: SendSets };

/**
 * Android's QuickJS host only (android/prelude.ts): sends a `NodeSetsCommand`'s lists, read off
 * the JS heap into the wire frame the JS encoder would write. 0 sent, -1 failed (`tarve_last_error`),
 * 1 left to the JS encoder (a value it writes its own way).
 */
export type SendSets = (ids: readonly string[], keys: readonly (string | undefined)[], values: readonly unknown[]) => number;

type NativeLibrary = { symbols: NativeSymbols; close(): void };

/** The library the running app was started from: `<surface>` frames go to the same one. */
let startedPath: string | undefined;
export function setStartedLibrary(path: string): void { startedPath = path; }

type SurfacePresent = (handle: bigint, pixels: Uint8Array, width: number, height: number, stride: number, format: number) => number;
let surfacePresent: SurfacePresent | undefined;

/** `tarve_surface_present` of the running app's library (Bun and txiki.js FFI). */
export function surfacePresentSymbol(): SurfacePresent {
  if (surfacePresent) return surfacePresent;
  if (!startedPath) throw new Error("surface present: the app has not started");
  const definitions = { tarve_surface_present: { args: ["u64", "ptr", "u32", "u32", "u32", "u32"], returns: "i32" } } as const;
  type Opened = { symbols: { tarve_surface_present: SurfacePresent } };
  const openRaw = runtimeHost().ffi.openRaw;
  if (!openRaw) throw new Error("surface present needs Bun or txiki.js FFI; native producers call tarve_surface_present directly");
  const opened = openRaw(startedPath, definitions) as unknown as Opened;
  keepOpen.push(opened);
  surfacePresent = opened.symbols.tarve_surface_present;
  return surfacePresent;
}

/** Bun on Android runs the app as a child of the activity, which holds Tarve's native library. */
function libraryInAnotherProcess(): boolean {
  return process.platform === "android" && Number.isInteger(Number(process.env.TARVE_ANDROID_BRIDGE_FD));
}

/**
 * The path of Tarve's native library in this process, for entry points a feature binds on its own
 * (`pointerFunction`): the library the app started from, or before that the one it will start from.
 * Not Bun on Android, whose library lives in another process.
 */
export function ownLibraryPath(feature: string): string {
  if (libraryInAnotherProcess()) {
    throw new Error(`${feature} needs the QuickJS runtime on Android: with --runtime bun the native library runs in another process`);
  }
  return startedPath ?? nativePath();
}

let emitAddress: bigint | undefined;

/**
 * The address of the running app's `tarve_plugin_emit` (native/src/bridge/entry_points.rs), which a
 * plugin's library calls to report events (`ctx.events`). Bun, Node.js 26.10+, txiki.js and the
 * Android QuickJS runtime; not Bun on Android, whose library lives in another process. Valid from a
 * plugin's setup on: before the app starts it is the library the app will start from.
 */
export function pluginEmitAddress(): bigint {
  if (emitAddress !== undefined) return emitAddress;
  // A plugin's setup runs before the window starts: the library the app will start from.
  const path = startedPath ?? nativePath();
  if (libraryInAnotherProcess()) {
    throw new Error("plugin events need the QuickJS runtime on Android: with --runtime bun the native library runs in another process");
  }
  const opened = runtimeHost().ffi.open(path, { tarve_plugin_emit_address: { args: [], returns: "u64" } });
  keepOpen.push(opened);
  const address = (opened.symbols as { tarve_plugin_emit_address(): bigint | number }).tarve_plugin_emit_address();
  emitAddress = BigInt(address);
  return emitAddress;
}

type MeasureText = (input: Uint8Array, length: number, out: Uint8Array) => number;
let measureText: MeasureText | undefined;

/**
 * `tarve_canvas_measure_text` (native/src/canvas.rs): a canvas's `measureText`, shaped on this
 * thread with the fonts the window has. Bun, Node.js 26.10+ and txiki.js; not Bun on Android.
 */
export function canvasMeasureSymbol(): MeasureText {
  if (measureText) return measureText;
  const opened = runtimeHost().ffi.open(ownLibraryPath("canvas measureText"), { tarve_canvas_measure_text: { args: ["buffer", "u32", "buffer"], returns: "i32" } });
  keepOpen.push(opened);
  measureText = (opened.symbols as { tarve_canvas_measure_text: MeasureText }).tarve_canvas_measure_text;
  return measureText;
}

/** `tarve_text_layout` and `tarve_last_error` (native/src/text_layout.rs): the text layout API's calls. */
export interface TextLayoutSymbols {
  tarve_text_layout(op: number, handle: number, input: Uint8Array, length: number, out: Uint8Array, capacity: number): number;
  tarve_last_error(out: Uint8Array, capacity: number): number;
}
let textLayout: TextLayoutSymbols | undefined;

/**
 * The text layout API's entry points, laying text out on this thread with the fonts the window
 * has. Bun, Node.js 26.10+ and txiki.js; not Bun on Android.
 */
export function textLayoutSymbols(): TextLayoutSymbols {
  if (textLayout) return textLayout;
  const opened = runtimeHost().ffi.open(ownLibraryPath("layoutText"), {
    tarve_text_layout: { args: ["u32", "u32", "buffer", "u32", "buffer", "u32"], returns: "i32" },
    tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
  });
  keepOpen.push(opened);
  textLayout = opened.symbols as unknown as TextLayoutSymbols;
  return textLayout;
}

/** The `tarve_canvas_*` entry points of native/src/tree/offscreen.rs (canvas-engine.ts binds them). */
export interface CanvasBitmapSymbols {
  tarve_canvas_bitmap_new(width: number, height: number): number;
  tarve_canvas_bitmap_draw(bitmap: number, list: Uint8Array, listLength: number, images: Uint8Array, imagesLength: number, warnings: Uint8Array, capacity: number): number;
  tarve_canvas_bitmap_read(bitmap: number, x: number, y: number, width: number, height: number, out: Uint8Array, capacity: number): number;
  tarve_canvas_bitmap_snapshot(bitmap: number): number;
  tarve_canvas_bitmap_transfer(bitmap: number): number;
  tarve_canvas_image_pixels(image: number, out: Uint8Array, capacity: number): number;
  tarve_canvas_release(handle: number): number;
  tarve_canvas_stats(out: Uint8Array): number;
  /** native/src/tree/image_bitmaps.rs: `toDataURL`/`toBlob` encode RGBA rows (taken by `tarve_canvas_encoded`); createImageBitmap. */
  tarve_canvas_encode(rgba: Uint8Array, length: number, width: number, height: number, type: Uint8Array, typeLength: number, quality: number): number;
  tarve_canvas_encoded(out: Uint8Array, capacity: number): number;
  tarve_canvas_image_bitmap(request: Uint8Array, requestLength: number, bytes: Uint8Array, bytesLength: number, size: Uint32Array): number;
  tarve_last_error(out: Uint8Array, capacity: number): number;
}

/**
 * The library OffscreenCanvases draw with: the one the app started from, else the one it will
 * start from (with Bun on Android, the one the activity's process holds, `canvasBitmapSymbols`).
 */
export function canvasLibraryPath(): string {
  return startedPath ?? nativePath();
}

/**
 * The OffscreenCanvas entry points of the library at `path`: in this process, bound by FFI; with
 * Bun on Android, over the bridge socket to the activity's process, which holds the library.
 * A library of another native ABI is refused as the app refuses it, before its entry points bind
 * (an older one lacks some).
 */
export function canvasBitmapSymbols(path: string): CanvasBitmapSymbols {
  if (libraryInAnotherProcess()) {
    const remote = remoteLibrary(Number(process.env.TARVE_ANDROID_BRIDGE_FD)).symbols;
    assertNativeAbiVersion(remote.tarve_abi_version());
    return remote;
  }
  const version = runtimeHost().ffi.open(path, { tarve_abi_version: { args: [], returns: "u32" } });
  try {
    assertNativeAbiVersion((version.symbols as { tarve_abi_version(): number }).tarve_abi_version());
  } catch (error) {
    version.close();
    throw error;
  }
  keepOpen.push(version);
  const opened = runtimeHost().ffi.open(path, {
    tarve_canvas_bitmap_new: { args: ["u32", "u32"], returns: "i32" },
    tarve_canvas_bitmap_draw: { args: ["u32", "buffer", "u32", "buffer", "u32", "buffer", "u32"], returns: "i32" },
    tarve_canvas_bitmap_read: { args: ["u32", "i32", "i32", "u32", "u32", "buffer", "u32"], returns: "i32" },
    tarve_canvas_bitmap_snapshot: { args: ["u32"], returns: "i32" },
    tarve_canvas_bitmap_transfer: { args: ["u32"], returns: "i32" },
    tarve_canvas_image_pixels: { args: ["u32", "buffer", "u32"], returns: "i32" },
    tarve_canvas_release: { args: ["u32"], returns: "i32" },
    tarve_canvas_stats: { args: ["buffer"], returns: "i32" },
    tarve_canvas_encode: { args: ["buffer", "u32", "u32", "u32", "buffer", "u32", "f64"], returns: "i32" },
    tarve_canvas_encoded: { args: ["buffer", "u32"], returns: "i32" },
    tarve_canvas_image_bitmap: { args: ["buffer", "u32", "buffer", "u32", "buffer"], returns: "i32" },
    tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
  });
  keepOpen.push(opened);
  return opened.symbols as unknown as CanvasBitmapSymbols;
}

export interface SurfaceGlSymbols {
  tarve_surface_gl_make_current(): number;
  tarve_surface_gl_begin(handle: bigint, fbo: Uint32Array, width: Uint32Array, height: Uint32Array): number;
  tarve_surface_gl_end(handle: bigint): number;
  tarve_surface_gl_proc_address_fn(): bigint;
}
let surfaceGl: SurfaceGlSymbols | undefined;

/** The `TarveGL` entry points of the running app's library (Bun and txiki.js FFI). */
export function surfaceGlSymbols(): SurfaceGlSymbols {
  if (surfaceGl) return surfaceGl;
  if (!startedPath) throw new Error("surface GL: the app has not started");
  const definitions = {
    tarve_surface_gl_make_current: { args: [], returns: "i32" },
    tarve_surface_gl_begin: { args: ["u64", "ptr", "ptr", "ptr"], returns: "i32" },
    tarve_surface_gl_end: { args: ["u64"], returns: "i32" },
    tarve_surface_gl_proc_address_fn: { args: [], returns: "u64" },
  } as const;
  type Opened = { symbols: SurfaceGlSymbols };
  const openRaw = runtimeHost().ffi.openRaw;
  if (!openRaw) throw new Error("surface GL needs Bun or txiki.js FFI; native producers call tarve_surface_gl_* directly");
  const opened = openRaw(startedPath, definitions) as unknown as Opened;
  keepOpen.push(opened);
  surfaceGl = opened.symbols;
  return surfaceGl;
}

export function openLibrary(path: string): NativeLibrary {
  const definitions = {
    tarve_abi_version: { args: [], returns: "u32" },
    tarve_start: { args: ["buffer", "u32"], returns: "i32" },
    tarve_send: { args: ["buffer", "u32"], returns: "i32" },
    tarve_event_pipe_name: { args: ["buffer", "u32"], returns: "i32" },
    tarve_poll_events: { args: ["buffer", "u32"], returns: "i32" },
    tarve_open_external: { args: ["buffer", "u32"], returns: "i32" },
    tarve_last_error: { args: ["buffer", "u32"], returns: "i32" },
    tarve_join: { args: [], returns: "i32" },
    tarve_allow_foreground: { args: ["u32"], returns: "i32" },
    tarve_prewarm: { args: ["u32"], returns: "i32" },
    tarve_wait_event_ready: { args: ["u32"], returns: "i32" },
    tarve_media_sessions: { args: ["buffer", "u32"], returns: "i32" },
    tarve_fatal_dialog: { args: ["buffer", "u32", "buffer", "u32"], returns: "i32" },
    tarve_system_appearance: { args: ["buffer", "u32"], returns: "i32" },
    tarve_contrast: { args: ["buffer", "u32"], returns: "i32" },
    tarve_lifecycle: { args: [], returns: "i32" },
    tarve_bytes_put: { args: ["buffer", "u32"], returns: "u32" },
    tarve_bytes_take: { args: ["u32", "buffer", "u32"], returns: "i32" },
    tarve_bytes_release: { args: ["u32"], returns: "i32" },
  } as const;
  // Bun on Android: the activity process holds the library and answers over a socket.
  const remoteFd = process.platform === "android" ? Number(process.env.TARVE_ANDROID_BRIDGE_FD) : NaN;
  if (Number.isInteger(remoteFd) && remoteFd >= 0) {
    return remoteLibrary(remoteFd);
  }
  const host = runtimeHost();
  if (!host.ffi.backend) {
    throw new Error(`Tarve requires Bun or Node.js 26.10+ with node:ffi (found Node.js ${host.version ?? "unknown"})`);
  }
  try {
    return host.ffi.open(path, definitions) as NativeLibrary;
  } catch (error) {
    // A cached copy is trusted by its size; one that does not load is extracted again, once.
    if (!repairAsset(path)) throw error;
    return host.ffi.open(path, definitions) as NativeLibrary;
  }
}
