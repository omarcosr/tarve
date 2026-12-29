import { createHash, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { gunzipSync, gzipSync } from "node:zlib";
import { cacheRoot } from "./node-target";

/**
 * libdeflate's strongest level: on the 22.4 MB win32 core library 8,095,399 bytes in 3.5 s, where
 * zopfli (WebAssembly) gives 8,097,598 in 47 s (5 iterations) or 8,094,915 in 79 s (15), level 11
 * 8,098,082 in as long, and node:zlib level 9 8,605,120 (Node.js) or 8,306,759 (Bun).
 */
const LEVEL = 12;

type Encoder = { gzip(data: Uint8Array): Uint8Array; id: string };

/** undefined until first used; null when libdeflate-wasm did not load. */
let loaded: Encoder | null | undefined;

/** libdeflate at LEVEL, unless TARVE_TXIKI_FAST_GZIP=1 asks for node:zlib or libdeflate-wasm does not load. */
function libdeflate(): Encoder | undefined {
  if (process.env.TARVE_TXIKI_FAST_GZIP === "1") return undefined;
  if (loaded === undefined) {
    try {
      const load = createRequire(import.meta.url);
      const module = load("libdeflate-wasm") as typeof import("libdeflate-wasm");
      module.initSync(readFileSync(load.resolve("libdeflate-wasm/libdeflate.wasm")));
      const { version } = load("libdeflate-wasm/package.json") as { version: string };
      loaded = { gzip: data => module.gzip(data, LEVEL), id: `libdeflate-wasm-${version}-level-${LEVEL}` };
    } catch (error) {
      console.warn(`Tarve: libdeflate-wasm did not load (${(error as Error).message}); gzipping embedded files at level 9, which makes the executable larger.`);
      loaded = null;
    }
  }
  return loaded ?? undefined;
}

const gzip9 = (data: Uint8Array): Uint8Array => gzipSync(data, { level: 9 });

/** gzip of a file the executable embeds: libdeflate level 12, else node:zlib level 9. */
export function embeddedGzip(data: Uint8Array, name = "an embedded file"): Uint8Array {
  const encoder = libdeflate();
  return (encoder && verified(encoder, data, name)) ?? gzip9(data);
}

/** Days a cache entry stays after the last build that used it. */
const UNUSED_DAYS = 30;

/**
 * embeddedGzip of a file that stays the same from build to build (the native library), kept in the
 * build cache by its sha256 and the encoder: only the first build with it pays for level 12.
 */
export function cachedEmbeddedGzip(data: Uint8Array, name: string): Uint8Array {
  const encoder = libdeflate();
  if (!encoder) return gzip9(data);
  const root = join(cacheRoot(), "embedded-gzip");
  const path = join(root, encoder.id, `${createHash("sha256").update(data).digest("hex")}.gz`);
  const cached = readCached(path, data);
  if (cached) return cached;
  console.log(`Compressing ${name} (${(data.length / 1e6).toFixed(1)} MB) at libdeflate level ${LEVEL}: the first build with this library takes a few seconds, later ones reuse it (TARVE_TXIKI_FAST_GZIP=1 uses gzip level 9 instead).`);
  const stored = verified(encoder, data, name);
  if (!stored) return gzip9(data);
  const temporary = `${path}.${randomUUID()}.tmp`;
  try {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(temporary, stored);
    try { renameSync(temporary, path); }
    catch (error) { if (!existsSync(path)) throw error; }
  } catch (error) {
    // The cache only saves time: one that cannot be written must not fail the build.
    console.warn(`Tarve: could not cache the compressed ${name} (${(error as Error).message}); the next build compresses it again.`);
  } finally {
    rmSync(temporary, { force: true });
  }
  prune(root);
  return stored;
}

/** `encoder`'s gzip of `data` when it decompresses to exactly `data`; otherwise undefined, after a warning. */
function verified(encoder: Encoder, data: Uint8Array, name: string): Uint8Array | undefined {
  const stored = encoder.gzip(data);
  if (decompressesTo(stored, data)) return stored;
  console.warn(`Tarve: libdeflate's gzip of ${name} does not decompress to it; embedding gzip level 9 instead.`);
  return undefined;
}

function decompressesTo(stored: Uint8Array, data: Uint8Array): boolean {
  try {
    return gunzipSync(stored).equals(data);
  } catch {
    return false;
  }
}

/** The cache entry at `path` when it decompresses to exactly `data`, marked used now; a missing, partial or corrupt one is not used. */
function readCached(path: string, data: Uint8Array): Uint8Array | undefined {
  let stored: Uint8Array;
  try {
    stored = readFileSync(path);
  } catch {
    return undefined;
  }
  if (!decompressesTo(stored, data)) return undefined;
  try {
    const now = new Date();
    utimesSync(path, now, now);
  } catch {
    // A cache that cannot be marked still serves; the entry may only go sooner.
  }
  return stored;
}

/**
 * Drops the files under `root`, entries of any encoder and temporary files of interrupted builds, that
 * no build used for UNUSED_DAYS. A concurrent build only reads entries it has verified or writes new
 * ones, so removing one under it costs at most a recompression.
 */
function prune(root: string): void {
  const before = Date.now() - UNUSED_DAYS * 86_400_000;
  let entries: string[];
  try {
    entries = readdirSync(root, { recursive: true }) as string[];
  } catch {
    return;
  }
  for (const entry of entries) {
    const path = join(root, entry);
    try {
      const stat = statSync(path);
      if (stat.isFile() && stat.mtimeMs < before) rmSync(path, { force: true });
    } catch {
      // Gone already or held by another build: a later prune removes it.
    }
  }
}
