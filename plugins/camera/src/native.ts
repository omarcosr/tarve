// The C ABI of native/src/lib.rs and the reading of its results. Slow calls are `async` symbols
// (the library's worker thread): they return a result handle the JS thread then copies out.
import type { PluginContext, PluginLibrary } from "@tarve/core";
import { PluginFfiUnsupportedError } from "@tarve/core";

export const CAMERA_ABI_VERSION = 4;

export const CAMERA_SYMBOLS = {
  camera_abi_version: { args: [], returns: "u32" },
  camera_init: { args: ["u64", "u32"], returns: "i32" },
  camera_list: { args: [], returns: "u32", async: true },
  camera_permission: { args: ["u32"], returns: "u32", async: true },
  camera_open: { args: ["buffer", "u32"], returns: "u32", async: true },
  camera_target: { args: ["u32", "u32", "u64", "u32", "u32", "u32"], returns: "i32" },
  camera_rotation: { args: ["u32", "u32"], returns: "i32" },
  camera_photo: { args: ["u32", "u32", "u32", "u32", "u32"], returns: "u32", async: true },
  camera_record_start: { args: ["u32", "buffer", "u32", "u32"], returns: "u32", async: true },
  camera_record_stop: { args: ["u32"], returns: "u32", async: true },
  camera_pause: { args: ["u32", "u32"], returns: "u32", async: true },
  camera_stats: { args: ["u32", "buffer"], returns: "i32" },
  camera_close: { args: ["u32"], returns: "u32", async: true },
  camera_result_size: { args: ["u32"], returns: "i64" },
  camera_result_take: { args: ["u32", "buffer", "u32"], returns: "i64" },
} as const;

export type CameraErrorCode = "permission" | "notFound" | "busy" | "unsupported" | "failed";

/** A camera call failed; `code` says why. */
export class CameraError extends Error {
  override readonly name = "CameraError";
  constructor(readonly code: CameraErrorCode, message: string, options?: ErrorOptions) {
    super(message, options);
  }
}

export type CameraLibrary = PluginLibrary<typeof CAMERA_SYMBOLS>;

const decoder = new TextDecoder();

/** The bytes of result `handle`, or its error thrown as a CameraError. */
export function takeResult(library: CameraLibrary, handle: number): Uint8Array {
  const size = Number(library.symbols.camera_result_size(handle));
  if (size === 0) {
    // An empty result, or none: taking it tells them apart.
    if (Number(library.symbols.camera_result_take(handle, null, 0)) === 0) return new Uint8Array(0);
    throw new CameraError("failed", `camera result ${handle} is missing`);
  }
  const bytes = new Uint8Array(Math.abs(size));
  if (Number(library.symbols.camera_result_take(handle, bytes, bytes.byteLength)) !== bytes.byteLength) {
    throw new CameraError("failed", `camera result ${handle} could not be read`);
  }
  if (size < 0) {
    const error = JSON.parse(decoder.decode(bytes)) as { code: CameraErrorCode; error: string };
    throw new CameraError(error.code, error.error);
  }
  return bytes;
}

export function takeJson<T>(library: CameraLibrary, handle: number): T {
  return JSON.parse(decoder.decode(takeResult(library, handle))) as T;
}

/**
 * Opens the library for this app and picks its camera stack (`fake`: the library's two fake
 * cameras). A target the plugin ships no library for (macOS) or a runtime without FFI answers
 * `unsupported`.
 */
export function openCameraLibrary(ctx: PluginContext, fake: boolean): CameraLibrary {
  let library: CameraLibrary;
  try {
    library = ctx.loadLibrary(CAMERA_SYMBOLS);
  } catch (error) {
    if (error instanceof PluginFfiUnsupportedError) throw new CameraError("unsupported", error.message, { cause: error });
    throw error;
  }
  try {
    const abi = library.symbols.camera_abi_version();
    if (abi !== CAMERA_ABI_VERSION) throw new CameraError("failed", `${ctx.name}: native ABI ${abi}, expected ${CAMERA_ABI_VERSION}`);
    if (library.symbols.camera_init(ctx.emitAddress(), fake ? 1 : 0) !== 0) throw new CameraError("failed", `${ctx.name}: camera_init failed`);
  } catch (error) {
    library.close();
    throw error;
  }
  return library;
}
