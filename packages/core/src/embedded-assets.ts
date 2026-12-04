import { createHash, randomUUID } from "node:crypto";
import { accessSync, closeSync, constants, existsSync, fsyncSync, lstatSync, mkdirSync, openSync, readFileSync, renameSync, rmSync, statSync, writeSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { runtimeHost } from "./host/index.ts";

const materialized = new Map<string, string>();

/** Native APIs cannot open Bun's virtual files. Resolve them once before sending the scene. */
export function nativeAssetPath(source: string): string {
  if (/^https?:\/\//i.test(source)) return source;
  const path = isAbsolute(source) ? source : resolve(sourceRoot(source), source);
  const normalized = path.replaceAll("\\", "/");
  if (normalized.startsWith("/$bunfs/") || /^[a-z]:\/~BUN\//i.test(normalized)) {
    return materializeAsset(path, basename(path));
  }
  if (path.startsWith(import.meta.dirname + (process.platform === "win32" ? "\\" : "/")) && runtimeHost().isSingleExecutable()) {
    return materializeAsset(path, basename(path));
  }
  return path;
}

/** SHA-256 and byte size of an embedded asset, computed when the executable is built. */
export interface AssetDigest {
  sha256: string;
  size: number;
}

/**
 * Give native libraries a physical path for an asset embedded in a Bun executable.
 * With a build-time `digest`, a launch that finds the extracted copy at the
 * expected size reuses it without reading or hashing the embedded bytes; the
 * full hash check runs only when the copy is written. `digest` describes the
 * decoded bytes; `encoding` names how the embedded copy is compressed (Bun only).
 */
export function materializeAsset(source: string, filename: string, digest?: AssetDigest, encoding?: "zstd"): string {
  if (!filename || filename === "." || filename === ".." || basename(filename) !== filename) {
    throw new Error("An embedded asset filename must be a simple filename");
  }
  const key = `${source}\0${filename}`;
  const cached = materialized.get(key);
  if (cached) return cached;
  const path = extract(source, filename, digest, encoding);
  materialized.set(key, path);
  if (!repaired.has(path)) repairs.set(path, () => {
    materialized.delete(key);
    rmSync(path, { force: true });
    return materializeAsset(source, filename, digest, encoding);
  });
  return path;
}

/** Copies materialized in this process (a launch trusts a cached copy of the right size), each repairable once. */
const repairs = new Map<string, () => string>();
const repaired = new Set<string>();

/**
 * Discards the cached copy at `path` and extracts it again from the executable: for a cached
 * library that fails to load (a copy damaged after it was published). Once per path and process;
 * false when `path` is not a materialized asset or was repaired already.
 */
export function repairAsset(path: string): boolean {
  const repair = repairs.get(path);
  if (!repair) return false;
  repairs.delete(path);
  repaired.add(path);
  try {
    repair();
  } catch {
    return false;
  }
  return true;
}

function extract(source: string, filename: string, digest: AssetDigest | undefined, encoding: "zstd" | undefined): string {
  if (digest) {
    const path = join(assetCacheRoot(), digest.sha256, filename);
    if (sizeOf(path) === digest.size) return path;
  }
  const bytes = encoding === "zstd" ? zstdDecompress(readFileSync(source)) : readFileSync(source);
  const hash = createHash("sha256").update(bytes).digest("hex");
  if (digest && hash !== digest.sha256) {
    throw new Error(`Embedded asset ${filename} does not match its build-time digest; rebuild the executable.`);
  }
  const directory = join(assetCacheRoot(), hash);
  const path = join(directory, filename);
  mkdirSync(directory, { recursive: true, mode: 0o700 });
  if (!existsSync(path) || (digest && sizeOf(path) !== digest.size)) {
    // Publish only a complete file; simultaneous launches can reuse the same cache entry.
    const temporary = join(directory, `${filename}.${randomUUID()}.tmp`);
    try {
      writeFileDurably(temporary, bytes);
      try { renameSync(temporary, path); }
      catch (error) { if (!existsSync(path)) throw error; }
    } finally {
      rmSync(temporary, { force: true });
    }
  }
  const actual = createHash("sha256").update(readFileSync(path)).digest("hex");
  if (actual !== hash) throw new Error(`Embedded asset cache is corrupt. Remove this file and retry: ${path}`);
  return path;
}

/**
 * The per-user asset cache. POSIX's shared /tmp would let another user plant a library there,
 * or own the directory first and lock this user out; Windows' temporary directory is per user.
 */
export function assetCacheRoot(): string {
  if (process.platform === "win32") return join(tmpdir(), "tarve-assets");
  // txiki.js: where its prelude (txiki/prelude.ts) put the native library, by the same rules.
  const txiki = (globalThis as { __tarveAssetCacheRoot?: string }).__tarveAssetCacheRoot;
  if (txiki) return txiki;
  const xdg = process.env.XDG_CACHE_HOME;
  const preferred = join(xdg && isAbsolute(xdg) ? xdg : join(homedir(), ".cache"), "tarve", "assets");
  let root = cacheRoots.get(preferred);
  if (root) return root;
  try {
    mkdirSync(preferred, { recursive: true, mode: 0o700 });
    accessSync(preferred, constants.W_OK);
    root = preferred;
  } catch {
    // A home that is not writable (a container's HOME=/, systemd's ProtectHome).
    root = privateTemporaryRoot();
  }
  cacheRoots.set(preferred, root);
  return root;
}

const cacheRoots = new Map<string, string>();

/** <tmp>/tarve-assets-<uid>, used only when it is this user's own 0700 directory. */
function privateTemporaryRoot(): string {
  const uid = process.getuid?.();
  const directory = join(tmpdir(), `tarve-assets-${uid ?? "user"}`);
  try {
    mkdirSync(directory, { mode: 0o700 });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
  }
  const stat = lstatSync(directory);
  if (!stat.isDirectory() || (uid !== undefined && stat.uid !== uid) || (stat.mode & 0o077) !== 0) {
    throw new Error(`The asset cache ${directory} is not a private directory of this user; remove it and retry.`);
  }
  return directory;
}

/** Writes a new file and flushes it to disk before it is renamed into place: a crash leaves no truncated copy. */
export function writeFileDurably(path: string, bytes: Uint8Array): void {
  const fd = openSync(path, "wx");
  try {
    for (let done = 0; done < bytes.length;) done += writeSync(fd, bytes, done, bytes.length - done);
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

/** Only Bun executables embed zstd assets (packages/core/build.ts). */
function zstdDecompress(bytes: Uint8Array): Uint8Array {
  const decompress = runtimeHost().zstdDecompressSync;
  if (!decompress) throw new Error("A zstd-compressed embedded asset needs the Bun runtime.");
  return decompress(bytes);
}

function sizeOf(path: string): number | undefined {
  try { return statSync(path).size; } catch { return undefined; }
}
/**
 * Directory relative asset paths resolve against. Bun: the entry script. Node: the
 * bundle (esbuild emits imported assets beside it), else the source entry passed by
 * `tarve run|dev`, else the script Node started.
 */
function sourceRoot(source: string): string {
  const main = runtimeHost().mainPath;
  if (main !== undefined) return dirname(main);
  const roots = [import.meta.dirname, process.env.TARVE_ENTRY && dirname(process.env.TARVE_ENTRY), process.argv[1] && dirname(resolve(process.argv[1]))]
    .filter((root): root is string => !!root);
  return roots.find(root => existsSync(resolve(root, source))) ?? roots[0]!;
}
