import { createHash } from "node:crypto";
import type { NativeImageSource } from "../protocol";
import { base64, NativeBytes, rawBytePayloads } from "../bridge/bytes";
import { jsx, type BaseProps, type VNode } from "../jsx-runtime";
import { theme } from "../theme";
import { currentRenderScope, requestRender } from "../render-scope";

const MAX_ENCODED_IMAGE_BYTES = 64 * 1024 * 1024;
const HTTP_IMAGE_CACHE_BYTES = 64 * 1024 * 1024;
const MAX_IMAGE_DIMENSION = 16_384;

export interface ImageBytesSource {
  /** Encoded PNG, JPEG, WebP, GIF or SVG bytes. */
  bytes: Uint8Array;
  mediaType?: string;
  /** Stable key can reduce GPU cache churn when pixels are updated in place. */
  cacheKey?: string;
}

export interface ImageRgbaSource {
  /** Raw RGBA8 pixels in row-major order. */
  rgba: Uint8Array;
  width: number;
  height: number;
  premultiplied?: boolean;
  cacheKey?: string;
}

export type ImageSource = string | Uint8Array | ImageBytesSource | ImageRgbaSource;

export interface ImageProps extends BaseProps {
  /**
   * Local path, `http(s)://` URL, data URL, encoded bytes, or raw RGBA8 pixels.
   * A URL is fetched and decoded natively, off the UI thread, the first time the
   * image is on screen (like `loading="lazy"`); until then it shows its placeholder.
   */
  src: ImageSource;
  width?: number;
  height?: number;
  /** CSS `object-fit`. */
  fit?: "cover" | "contain" | "fill";
  /**
   * An animated GIF, APNG or WebP plays (with its frame delays and loop count, as in a browser)
   * while it is on screen; `paused` holds the frame it shows, and setting it back to `false` plays
   * on from there. Under the system's reduced-motion setting it shows its first frame.
   */
  paused?: boolean;
  /** The source failed to load or decode (HTML `onerror`): a missing file, a bad image, an HTTP error. */
  onError?: (event: ImageErrorEvent) => void;
  /**
   * The image drew its source's pixels for the first time (HTML `onload`, as the image shows):
   * once per source, also for one already cached. A URL loads once painted, so an image off
   * screen does not load; one with this handler at `opacity: 0` loads (and reports it) as if
   * shown, so it can fade in once loaded. Only images with the handler report it.
   */
  onLoad?: (event: ImageLoadEvent) => void;
  /** Shown instead of a string `src` once it fails (an `onerror` swap to a placeholder), until `clearImageSourceCache()`. */
  fallbackSrc?: ImageSource;
}

export interface ImageErrorEvent {
  /** The source that failed (a path or URL; empty for bytes and pixels). */
  src: string;
  message: string;
}

export interface ImageLoadEvent {
  /** The source drawn (a path or URL; empty for bytes and pixels). */
  src: string;
  /** Its natural size in pixels. */
  width: number;
  height: number;
}

/** String sources that failed, for `fallbackSrc`. */
const failedSources = new Set<string>();

export type ImageHttpCacheMode = "default" | "reload" | "no-store";

export interface LoadImageSourceOptions {
  signal?: AbortSignal;
  cache?: ImageHttpCacheMode;
  /** Maximum encoded response size. Defaults to 64 MiB. */
  maxBytes?: number;
}

interface HttpCacheEntry {
  source: ImageBytesSource;
  size: number;
}

const httpImageCache = new Map<string, HttpCacheEntry>();
let httpImageCacheBytes = 0;

function validateEncodedBytes(bytes: Uint8Array): void {
  if (!(bytes instanceof Uint8Array)) throw new TypeError("Image bytes must be a Uint8Array");
  if (bytes.byteLength === 0) throw new RangeError("Image bytes must not be empty");
  if (bytes.byteLength > MAX_ENCODED_IMAGE_BYTES) {
    throw new RangeError(`Image bytes exceed the ${MAX_ENCODED_IMAGE_BYTES} byte limit`);
  }
}

function validateRgba(source: ImageRgbaSource): void {
  const { width, height, rgba } = source;
  if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0
    || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION) {
    throw new RangeError(`RGBA image dimensions must be positive integers up to ${MAX_IMAGE_DIMENSION}`);
  }
  const expected = width * height * 4;
  if (!Number.isSafeInteger(expected) || expected > MAX_ENCODED_IMAGE_BYTES) {
    throw new RangeError(`RGBA image exceeds the ${MAX_ENCODED_IMAGE_BYTES} byte limit`);
  }
  if (!(rgba instanceof Uint8Array) || rgba.byteLength !== expected) {
    throw new RangeError(`RGBA image requires exactly ${expected} bytes for ${width}x${height}`);
  }
}

function contentKey(prefix: string, bytes: Uint8Array, suffix = ""): string {
  const digest = createHash("sha256").update(bytes).digest("hex").slice(0, 32);
  return `${prefix}:${digest}${suffix}`;
}

/**
 * A source's bytes as they are now (the caller may change its array in place and render it
 * again): a copy for a bridge with byte handles, else their base64. `hashed`: the key is their digest.
 */
function payload(bytes: Uint8Array, key: string, hashed: boolean): NativeBytes | string {
  if (!rawBytePayloads()) return base64(bytes);
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return new NativeBytes(copy, hashed ? key : undefined);
}

function percentDecodedBytes(value: string): Uint8Array {
  const bytes: number[] = [];
  const encoder = new TextEncoder();
  for (let index = 0; index < value.length;) {
    if (value[index] === "%" && /^[0-9a-f]{2}$/i.test(value.slice(index + 1, index + 3))) {
      bytes.push(Number.parseInt(value.slice(index + 1, index + 3), 16));
      index += 3;
      continue;
    }
    const point = value.codePointAt(index)!;
    const character = String.fromCodePoint(point);
    bytes.push(...encoder.encode(character));
    index += character.length;
  }
  return Uint8Array.from(bytes);
}

function dataUrlSource(value: string): ImageBytesSource {
  const comma = value.indexOf(",");
  if (comma < 5) throw new TypeError("Invalid image data URL");
  const metadata = value.slice(5, comma);
  const payload = value.slice(comma + 1);
  const parts = metadata.split(";");
  const mediaType = parts[0] || undefined;
  const isBase64 = parts.some(part => part.toLowerCase() === "base64");
  let bytes: Uint8Array;
  try {
    bytes = isBase64
      ? new Uint8Array(Buffer.from(payload.replace(/\s/g, ""), "base64"))
      : percentDecodedBytes(payload);
  } catch (error) {
    throw new TypeError(`Invalid image data URL: ${error instanceof Error ? error.message : String(error)}`);
  }
  validateEncodedBytes(bytes);
  return { bytes, ...(mediaType ? { mediaType } : {}) };
}

export type SerializedImageSource = { path: string } | { image: NativeImageSource };

/** Protocol normalization shared by Image and intrinsic img reconciliation. */
/**
 * Serialized byte sources: re-mounting the same image neither hashes nor copies it again, and
 * names the byte handle its payload got the first time it was sent.
 */
const serializedSources = new WeakMap<object, SerializedImageSource>();

export function serializeImageSource(source: ImageSource): SerializedImageSource {
  if (typeof source === "object" && !(source instanceof Uint8Array)) {
    const cached = serializedSources.get(source);
    if (cached) return cached;
    const serialized = serializeImageSourceNow(source);
    serializedSources.set(source, serialized);
    return serialized;
  }
  return serializeImageSourceNow(source);
}

/** A source serialized as it is now, never from or into `serializedSources`. */
export function serializeImageSourceNow(source: ImageSource): SerializedImageSource {
  if (typeof source === "string") {
    if (source.startsWith("data:")) return serializeImageSourceNow(dataUrlSource(source));
    // http(s) URLs pass through as paths; the native side fetches them lazily.
    if (!source) throw new TypeError("Image src must not be empty");
    return { path: source };
  }
  if (source instanceof Uint8Array) source = { bytes: source };
  if ("rgba" in source) {
    validateRgba(source);
    const key = source.cacheKey ?? contentKey("rgba", source.rgba, `:${source.width}x${source.height}:${source.premultiplied ? "p" : "s"}`);
    return {
      image: {
        kind: "rgba",
        key,
        data: payload(source.rgba, key, source.cacheKey === undefined),
        width: source.width,
        height: source.height,
        ...(source.premultiplied ? { premultiplied: true } : {}),
      },
    };
  }
  validateEncodedBytes(source.bytes);
  const key = source.cacheKey ?? contentKey("encoded", source.bytes, source.mediaType ? `:${source.mediaType}` : "");
  return {
    image: {
      kind: "encoded",
      key,
      data: payload(source.bytes, key, source.cacheKey === undefined),
      ...(source.mediaType ? { mediaType: source.mediaType } : {}),
    },
  };
}

function cachedHttpSource(url: string): ImageBytesSource | undefined {
  const entry = httpImageCache.get(url);
  if (!entry) return undefined;
  httpImageCache.delete(url);
  httpImageCache.set(url, entry);
  return { ...entry.source, bytes: entry.source.bytes.slice() };
}

/** The bytes `loadImageSource` holds for `url` in its cache, if it does: the cache's own, to read and not change. */
export function heldImageSource(url: string): ImageBytesSource | undefined {
  return httpImageCache.get(url)?.source;
}

function rememberHttpSource(url: string, source: ImageBytesSource): void {
  const old = httpImageCache.get(url);
  if (old) httpImageCacheBytes -= old.size;
  const stored = { ...source, bytes: source.bytes.slice() };
  httpImageCache.delete(url);
  httpImageCache.set(url, { source: stored, size: stored.bytes.byteLength });
  httpImageCacheBytes += stored.bytes.byteLength;
  while (httpImageCacheBytes > HTTP_IMAGE_CACHE_BYTES && httpImageCache.size > 0) {
    const oldest = httpImageCache.keys().next().value as string | undefined;
    if (oldest === undefined) break;
    const removed = httpImageCache.get(oldest)!;
    httpImageCache.delete(oldest);
    httpImageCacheBytes -= removed.size;
  }
}

async function responseBytes(response: Response, maxBytes: number): Promise<Uint8Array> {
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) {
    throw new RangeError(`Remote image exceeds the ${maxBytes} byte response limit`);
  }
  if (!response.body) {
    const bytes = new Uint8Array(await response.arrayBuffer());
    if (bytes.byteLength > maxBytes) throw new RangeError(`Remote image exceeds the ${maxBytes} byte response limit`);
    return bytes;
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) {
        await reader.cancel("image response limit exceeded");
        throw new RangeError(`Remote image exceeds the ${maxBytes} byte response limit`);
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes;
}

/** Fetch an HTTP(S) image with AbortSignal support and a bounded 64 MiB in-process LRU. */
export async function loadImageSource(url: string | URL, options: LoadImageSourceOptions = {}): Promise<ImageBytesSource> {
  const href = String(url);
  const parsed = new URL(href);
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new TypeError("loadImageSource supports only HTTP(S) URLs");
  }
  const cache = options.cache ?? "default";
  if (cache !== "default" && cache !== "reload" && cache !== "no-store") throw new TypeError(`Unsupported image cache mode: ${cache}`);
  const maxBytes = options.maxBytes ?? MAX_ENCODED_IMAGE_BYTES;
  if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0 || maxBytes > MAX_ENCODED_IMAGE_BYTES) {
    throw new RangeError(`maxBytes must be an integer from 1 to ${MAX_ENCODED_IMAGE_BYTES}`);
  }
  if (cache === "default") {
    const cached = cachedHttpSource(href);
    if (cached) {
      if (cached.bytes.byteLength > maxBytes) {
        throw new RangeError(`Remote image exceeds the ${maxBytes} byte response limit`);
      }
      return cached;
    }
  }
  const response = await fetch(href, { signal: options.signal });
  if (!response.ok) throw new Error(`Image request failed with HTTP ${response.status} ${response.statusText}`.trim());
  const bytes = await responseBytes(response, maxBytes);
  validateEncodedBytes(bytes);
  const mediaType = response.headers.get("content-type")?.split(";", 1)[0]?.trim() || undefined;
  const source: ImageBytesSource = {
    bytes,
    cacheKey: `http:${href}`,
    ...(mediaType ? { mediaType } : {}),
  };
  if (cache !== "no-store") rememberHttpSource(href, source);
  return { ...source, bytes: source.bytes.slice() };
}

export function clearImageSourceCache(): void {
  httpImageCache.clear();
  httpImageCacheBytes = 0;
  failedSources.clear();
}

/**
 * Displays a raster image (PNG, JPEG, WebP, GIF, ICO), an SVG, an HTTP(S) URL or in-memory bytes.
 * Animated GIF, APNG and WebP images play while they are on screen and their window can be seen
 * (`paused` holds them).
 *
 * On Windows, `src` may also name an executable, library or shortcut (`.exe`, `.dll`, `.lnk`):
 * the image is the file's shell icon as Explorer draws it (a shortcut shows its target's icon),
 * 256 px when the file carries a jumbo icon, else 48 or 32 px. Drawn smaller, it is drawn from a
 * frame the shell renders at the size it covers rounded to whole device pixels (transforms
 * included), asked for as it is first shown, or once its size has stopped moving (a resize, a
 * transition) for 100 ms; meanwhile the nearest frame loaded is drawn. Other platforms decode
 * those paths as ordinary images, so they fail and fire `onError` (or show `fallbackSrc`).
 *
 * @example
 * <Image src="C:\\Windows\\System32\\notepad.exe" width={48} height={48} />
 */
export function Image({ width, height, style, fallbackSrc, onError, ...props }: ImageProps): VNode {
  const failed = fallbackSrc !== undefined && typeof props.src === "string" && failedSources.has(props.src);
  const src = props.src;
  const scope = fallbackSrc !== undefined && !failed ? currentRenderScope() : undefined;
  return jsx("image", {
    ...props,
    ...(failed ? { src: fallbackSrc } : {}),
    // With a fallback the handler always exists, so a failure re-renders with it.
    ...(scope !== undefined
      ? { onError: (event: ImageErrorEvent) => {
          if (typeof src === "string") {
            failedSources.add(src);
            requestRender(scope);
          }
          onError?.(event);
        } }
      : onError ? { onError } : {}),
    style: {
      width,
      height,
      radius: theme.radius.md,
      placeholderBackground: theme.colors.imagePlaceholder,
      ...style,
    },
  });
}
