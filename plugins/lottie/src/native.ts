// The C ABI of native/src/lib.rs: velato evaluates an animation and vello_cpu draws a frame of it
// on the calling thread, into a buffer of the caller or straight into a `<surface>`.
import type { PluginLibrary } from "@tarve/core";

export const NATIVE_ABI_VERSION = 2;

export const LOTTIE_SYMBOLS = {
  tarve_lottie_abi_version: { args: [], returns: "u32" },
  tarve_lottie_attach: { args: ["u64"], returns: "i32" },
  tarve_lottie_open: { args: ["buffer", "u32", "buffer", "u32"], returns: "u32" },
  tarve_lottie_error: { args: ["buffer", "u32"], returns: "u32" },
  tarve_lottie_describe: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tarve_lottie_set_slots: { args: ["u32", "buffer", "u32"], returns: "i32" },
  tarve_lottie_render: { args: ["u32", "f64", "u32", "u32", "u32", "buffer", "u32"], returns: "i32" },
  tarve_lottie_present: { args: ["u32", "f64", "u64", "u32", "u32", "u32"], returns: "i32" },
  tarve_lottie_request_frame: { args: ["u64", "f64"], returns: "i32" },
  tarve_lottie_close: { args: ["u32"] },
} as const;

export type LottieLibrary = PluginLibrary<typeof LOTTIE_SYMBOLS>;

/** A named range of the animation's frames (After Effects composition markers). */
export interface LottieMarker {
  name: string;
  /** Its first frame. */
  start: number;
  /** In frames; 0 for a marker of one moment. */
  duration: number;
}

/** What an opened animation is. */
export interface LottieInfo {
  /** Its first frame (the file's `ip`). */
  first: number;
  /** The frame it ends at, not drawn (`op`): it shows `first` to `end - 1`. */
  end: number;
  /** Frames per second (`fr`). */
  fps: number;
  /** Its own size (`w`, `h`). */
  width: number;
  height: number;
  markers: LottieMarker[];
  /** A `.lottie` archive's animation ids, and the one open; `[]` and `null` for a JSON file. */
  animations: string[];
  animation: string | null;
  /** The slot ids its properties take (`slots` sets them). */
  slots: string[];
  /** What is not drawn: text, camera and other layers, fill and tint effects, missing images. */
  warnings: string[];
}

export type LottieFit = "contain" | "cover" | "fill";

/**
 * A slot's value: a `#rrggbb` or `#rrggbbaa` colour, a number, an array (a position, a scale, a
 * colour as 0–1 RGBA) or a Lottie property object (`{ a: 1, k: [keyframes] }`).
 */
export type LottieSlotValue = string | number | readonly number[] | Readonly<Record<string, unknown>>;
export type LottieSlots = Readonly<Record<string, LottieSlotValue>>;

export interface OpenOptions {
  /** A `.lottie` archive's animation (its manifest id); its first by default. */
  animation?: string;
  /** Where a JSON animation's image files are (the file's folder). */
  directory?: string;
  /** Slot values, by slot id; the file's own for the others. */
  slots?: LottieSlots;
}

const FIT_CODES: Record<LottieFit, number> = { contain: 0, cover: 1, fill: 2 };
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** A text the library writes into a buffer, sized by what it returns: asked again with room for it. */
function readText(call: (buffer: Uint8Array, capacity: number) => number): string | undefined {
  let buffer = new Uint8Array(1024);
  let length = call(buffer, buffer.length);
  if (length > buffer.length) {
    buffer = new Uint8Array(length);
    length = call(buffer, buffer.length);
  }
  return length < 0 ? undefined : decoder.decode(buffer.subarray(0, length));
}

function lastError(library: LottieLibrary): string {
  return readText((buffer, capacity) => library.symbols.tarve_lottie_error(buffer, capacity)) || "unknown error";
}

/** An animation the native library opened; `close` lets it go. */
export class LottieAnimation {
  #info: LottieInfo;
  #closed = false;

  constructor(private readonly library: LottieLibrary, private readonly id: number, private readonly onClose?: (animation: LottieAnimation) => void) {
    this.#info = this.#describe();
  }

  get info(): LottieInfo {
    return this.#info;
  }

  get closed(): boolean {
    return this.#closed;
  }

  #describe(): LottieInfo {
    const text = readText((buffer, capacity) => this.library.symbols.tarve_lottie_describe(this.id, buffer, capacity));
    if (text === undefined) throw new Error("@tarve/plugin-lottie: the animation is closed");
    const info = JSON.parse(text) as LottieInfo;
    return Object.freeze({ ...info, markers: Object.freeze(info.markers) as LottieMarker[], animations: Object.freeze(info.animations) as string[], slots: Object.freeze(info.slots) as string[], warnings: Object.freeze(info.warnings) as string[] });
  }

  /**
   * Draws `frame` (the animation's own frame number; fractions draw between frames) at `width` ×
   * `height` into `out`: RGBA rows, straight alpha (ImageData's), transparent where nothing draws.
   */
  render(frame: number, width: number, height: number, fit: LottieFit, out: Uint8Array | Uint8ClampedArray): void {
    if (this.#closed) throw new Error("@tarve/plugin-lottie: the animation is closed");
    const code = this.library.symbols.tarve_lottie_render(this.id, frame, width, height, FIT_CODES[fit], out, out.byteLength);
    if (code === -2) throw new RangeError(`@tarve/plugin-lottie: cannot draw ${width}×${height} (fit ${fit}) into ${out.byteLength} bytes`);
    if (code !== 0) throw new Error(`@tarve/plugin-lottie: frame ${frame}: ${code === -1 ? "the animation is closed" : lastError(this.library)}`);
  }

  /**
   * @internal Draws `frame` at the surface's size straight into the `<surface>` whose `TarveFrames`
   * handle is `handle`: the pixels stay native. False once the surface is gone.
   */
  present(frame: number, handle: bigint, width: number, height: number, fit: LottieFit): boolean {
    if (this.#closed) throw new Error("@tarve/plugin-lottie: the animation is closed");
    const code = this.library.symbols.tarve_lottie_present(this.id, frame, handle, width, height, FIT_CODES[fit]);
    if (code === -4) return false;
    if (code === -2) throw new RangeError(`@tarve/plugin-lottie: cannot draw ${width}×${height} (fit ${fit})`);
    if (code !== 0) throw new Error(`@tarve/plugin-lottie: frame ${frame}: ${code === -1 ? "the animation is closed" : code === -5 ? "the plugin's library is not attached to the app" : lastError(this.library)}`);
    return true;
  }

  /**
   * @internal Asks for the `frame` event of the `<surface>` whose `TarveFrames` handle is `handle`
   * in `delay` ms; it comes once the surface shows. False once the surface is gone.
   */
  requestFrame(handle: bigint, delay: number): boolean {
    const code = this.library.symbols.tarve_lottie_request_frame(handle, delay);
    if (code === -5) throw new Error("@tarve/plugin-lottie: the plugin's library is not attached to the app");
    return code === 0;
  }

  /** Sets every slot's value: a slot left out takes the file's again. */
  setSlots(slots: LottieSlots): void {
    if (this.#closed) throw new Error("@tarve/plugin-lottie: the animation is closed");
    const json = encoder.encode(JSON.stringify(slots));
    const code = this.library.symbols.tarve_lottie_set_slots(this.id, json, json.byteLength);
    if (code !== 0) throw new Error(`@tarve/plugin-lottie: ${code === -1 ? "the animation is closed" : lastError(this.library)}`);
    this.#info = this.#describe();
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.library.symbols.tarve_lottie_close(this.id);
    this.onClose?.(this);
  }
}

/** Opens Lottie JSON or a `.lottie` archive (its bytes); `onClose` hears its `close`. */
export function openAnimation(library: LottieLibrary, source: Uint8Array, options: OpenOptions = {}, onClose?: (animation: LottieAnimation) => void): LottieAnimation {
  if (source.byteLength === 0) throw new Error("@tarve/plugin-lottie: no animation data");
  const json = encoder.encode(JSON.stringify(options));
  const id = library.symbols.tarve_lottie_open(source, source.byteLength, json, json.byteLength);
  if (id === 0) throw new Error(`@tarve/plugin-lottie: ${lastError(library)}`);
  return new LottieAnimation(library, id, onClose);
}

/** Checks the library is the one this package speaks to. */
export function checkAbi(library: LottieLibrary): void {
  const abi = library.symbols.tarve_lottie_abi_version();
  if (abi !== NATIVE_ABI_VERSION) throw new Error(`@tarve/plugin-lottie: native ABI ${abi}, expected ${NATIVE_ABI_VERSION}`);
}

/** Points the library at the app's Tarve library (`ctx.emitAddress()`), which frames go to. */
export function attach(library: LottieLibrary, emitAddress: bigint): void {
  if (library.symbols.tarve_lottie_attach(emitAddress) !== 0) throw new Error("@tarve/plugin-lottie: the app's Tarve library has no tarve_surface_present or tarve_surface_request_frame");
}

