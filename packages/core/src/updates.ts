import { createHash, createPublicKey, verify } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { accessSync, chmodSync, closeSync, constants, createWriteStream, existsSync, fsyncSync, linkSync, mkdirSync, openSync, readFileSync, readdirSync, readSync, renameSync, rmSync, statSync, writeFileSync, writeSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { runtimeAppMetadata } from "./app-metadata";
import { MACHO_MAGICS, ZIP_MAGIC, isZip, machOKind } from "./macho";
import { compareVersions, isValidVersion } from "./version";
import { PACK_EXTENSION, inspectPack, isPack, packCompatible, PackHeader, importPackPublicKey } from "./pack";
import { openPackFile, packFile, packHost, packMarker, packMismatch } from "./pack-host";
import { syncInstallRecord } from "./install-record";
import { applyUpdateDelta, sha256File, sha256FileSync } from "./update-delta";
import { writeFileDurably } from "./embedded-assets";
import { assertNoTrial, clearTrialMarker, holdUpdateFiles, launchWatchdog, releaseUpdateFiles, replaceFileDurably, shellString, syncDirectory, syncFileAsync, trialMarker, updateFiles, waitWhileWatchdogRuns } from "./update-trial";

export { compareVersions, isValidVersion };

/** A binary diff from an earlier build (`from`, the SHA-256 of that executable) to the artifact it belongs to. */
export interface UpdateDelta {
  from: string;
  url: string;
  sha256: string;
  size: number;
}

/** One downloadable build of a release, keyed by `<platform>-<arch>` (e.g. `win32-x64`). */
export interface UpdateArtifact {
  url: string;
  sha256: string;
  size: number;
  /** Diffs from earlier builds (`tarve release --delta-from`); `downloadUpdate` takes the one for the installed executable. */
  deltas?: UpdateDelta[];
}

/** An app pack of a release (`tarve pack`), for executables built with `tarve build --packs`. */
export interface UpdatePack extends UpdateArtifact {
  /** Fingerprint of the executables the pack runs in (see PackRequirements). */
  compat: string;
  /** Native subsystems the pack needs. */
  features: string[];
}

/** What `tarve release` signs: the release, one artifact per platform and app packs per platform and runtime. */
export interface UpdateManifest {
  name?: string;
  version: string;
  notes?: string;
  pubDate: string;
  platforms: Record<string, UpdateArtifact>;
  /** `<platform>` → `<runtime>` → pack. Executables that can run one download it instead of a whole executable. */
  packs?: Record<string, Record<string, UpdatePack>>;
}

/** The file served at the update URL: the manifest as signed text plus its Ed25519 signature (base64). */
export interface SignedUpdateManifest {
  payload: string;
  signature: string;
}

export interface Update extends UpdateArtifact {
  /** "pack": only the app's code and files (a few KB or MB); "executable": the whole executable. */
  kind: "executable" | "pack";
  version: string;
  currentVersion: string;
  notes?: string;
  pubDate: string;
  platform: string;
}

export interface CheckForUpdateOptions {
  /** URL of the signed manifest (`latest.json`). HTTPS, or HTTP on localhost. */
  url: string;
  /** Ed25519 public key from `tarve keygen` (base64, 32 bytes). */
  publicKey: string;
  /** Defaults to the version baked in by `tarve build`. */
  currentVersion?: string;
  /** Defaults to `${process.platform}-${process.arch}`. */
  platform?: string;
  /** Reject a manifest released under another name; defaults to the app name baked in by `tarve build`. */
  name?: string;
  /** Accept plain HTTP from hosts other than localhost (the manifest is still signed). */
  allowInsecure?: boolean;
  /** The installed executable (its rolled-back builds are skipped); defaults to `process.execPath`. */
  executable?: string;
  fetch?: typeof fetch;
  signal?: AbortSignal;
}

export interface DownloadUpdateOptions {
  /** Bytes of what is being downloaded: the delta, or the whole executable. */
  onProgress?: (received: number, total: number) => void;
  /** Where to write the download; defaults to next to the executable, so install is a rename. */
  path?: string;
  /**
   * Rebuild the executable from a delta of the release when one starts from the installed
   * executable (default true). The result must match the release's SHA-256; any failure falls
   * back to downloading the whole executable.
   */
  delta?: boolean;
  /** The installed executable a delta applies to; defaults to `process.execPath`. */
  executable?: string;
  allowInsecure?: boolean;
  fetch?: typeof fetch;
  signal?: AbortSignal;
}

export interface InstallUpdateOptions {
  /** Executable to replace; defaults to `process.execPath`. */
  executable?: string;
  /** Start the new version and exit this process (default true). */
  restart?: boolean;
  args?: string[];
  /**
   * Keep the running version as `<exe>.old` and restore it when the new one exits with an error
   * or does not call `confirmUpdate()` within `timeoutMs` (default 30000) of starting; that build
   * is then skipped by `checkForUpdate`. A watchdog process (Windows PowerShell, not under a
   * Constrained Language policy, on Windows; /bin/sh on Linux) swaps the new version in once this
   * process exited, starts it and does the restore; after a restart or with the watchdog killed,
   * the next start of the app starts the watchdog again. Needs `restart`. Not supported for macOS
   * app bundles (throws); app packs always roll back on their own.
   */
  rollback?: boolean | { timeoutMs?: number };
}

/** DER prefix of an Ed25519 SubjectPublicKeyInfo; the raw 32-byte key follows. */
const SPKI_ED25519 = "302a300506032b6570032100";
// 1 MiB, as a literal: esbuild keeps an unused `1 << 20` in every bundle of @tarve/core, and with it
// this module, whose text then changes the names the minifier gives the whole bundle.
const MAX_MANIFEST_BYTES = 1_048_576;
const PLATFORM = /^[a-z0-9]+-[a-z0-9]+$/;

export function updatePlatform(): string {
  return `${process.platform}-${process.arch}`;
}

/** `win32-x64` style: the OS (as in `process.platform`) and the architecture. */
export function isValidPlatform(platform: string): boolean {
  return PLATFORM.test(platform);
}

function isLoopback(host: string): boolean {
  return host === "localhost" || host === "[::1]" || /^127\.\d+\.\d+\.\d+$/.test(host);
}

/** Throws unless `url` is HTTPS, or HTTP on localhost (or `allowInsecure`). */
export function assertUpdateUrl(url: string, allowInsecure = false): URL {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw new TypeError(`Invalid update URL: ${url}`);
  }
  if (parsed.protocol === "https:") return parsed;
  if (parsed.protocol === "http:" && (allowInsecure || isLoopback(parsed.hostname))) return parsed;
  throw new Error(`Update URL must use HTTPS: ${url}`);
}

function invalid(reason: string): never {
  throw new TypeError(`Invalid update manifest: ${reason}`);
}

function validateArtifact(value: unknown, at: string, pack: boolean): void {
  const a = value as Record<string, unknown> | null;
  if (!a || typeof a !== "object" || Array.isArray(a)) invalid(at);
  if (typeof a.url !== "string" || !a.url) invalid(`${at}.url`);
  if (typeof a.sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(a.sha256)) invalid(`${at}.sha256`);
  if (typeof a.size !== "number" || !Number.isSafeInteger(a.size) || a.size <= 0) invalid(`${at}.size`);
  if (!pack && a.deltas !== undefined) {
    if (!Array.isArray(a.deltas)) invalid(`${at}.deltas`);
    a.deltas.forEach((delta: unknown, index: number) => {
      validateArtifact(delta, `${at}.deltas[${index}]`, false);
      if (typeof (delta as { from?: unknown }).from !== "string" || !/^[0-9a-f]{64}$/.test((delta as { from: string }).from)) invalid(`${at}.deltas[${index}].from`);
    });
  }
  if (!pack) return;
  if (typeof a.compat !== "string" || !/^[0-9a-f]{64}$/.test(a.compat)) invalid(`${at}.compat`);
  if (!Array.isArray(a.features) || !a.features.every(feature => typeof feature === "string")) invalid(`${at}.features`);
}

/** Checks the shape of a parsed manifest; throws a TypeError naming the bad field. */
export function validateUpdateManifest(value: unknown): UpdateManifest {
  if (!value || typeof value !== "object" || Array.isArray(value)) invalid("not an object");
  const m = value as Record<string, unknown>;
  if (typeof m.version !== "string" || !isValidVersion(m.version)) invalid("version");
  if (typeof m.pubDate !== "string" || Number.isNaN(Date.parse(m.pubDate))) invalid("pubDate");
  if (m.name !== undefined && (typeof m.name !== "string" || !m.name)) invalid("name");
  if (m.notes !== undefined && typeof m.notes !== "string") invalid("notes");
  if (!m.platforms || typeof m.platforms !== "object" || Array.isArray(m.platforms)) invalid("platforms");
  for (const [platform, artifact] of Object.entries(m.platforms as Record<string, unknown>)) {
    if (!isValidPlatform(platform)) invalid(`platform ${platform}`);
    validateArtifact(artifact, `platforms.${platform}`, false);
  }
  if (m.packs !== undefined) {
    if (!m.packs || typeof m.packs !== "object" || Array.isArray(m.packs)) invalid("packs");
    for (const [platform, runtimes] of Object.entries(m.packs as Record<string, unknown>)) {
      if (!isValidPlatform(platform)) invalid(`packs platform ${platform}`);
      if (!runtimes || typeof runtimes !== "object" || Array.isArray(runtimes)) invalid(`packs.${platform}`);
      for (const [runtime, pack] of Object.entries(runtimes as Record<string, unknown>)) {
        if (!/^[a-z]+$/.test(runtime)) invalid(`packs.${platform} runtime ${runtime}`);
        validateArtifact(pack, `packs.${platform}.${runtime}`, true);
      }
    }
  }
  return value as UpdateManifest;
}

function assertSignedShape(signed: SignedUpdateManifest): Uint8Array {
  if (typeof signed?.payload !== "string" || typeof signed.signature !== "string") invalid("expected { payload, signature }");
  if (Buffer.byteLength(signed.payload) > MAX_MANIFEST_BYTES) invalid("too large");
  return new Uint8Array(Buffer.from(signed.signature, "base64"));
}

function parseManifest(payload: string): UpdateManifest {
  let parsed: unknown;
  try {
    parsed = JSON.parse(payload);
  } catch {
    invalid("payload is not JSON");
  }
  return validateUpdateManifest(parsed);
}

/** Verifies `signed` against `publicKey` and returns the manifest; throws on a bad signature or shape. */
export function verifyUpdateManifest(signed: SignedUpdateManifest, publicKey: string): UpdateManifest {
  const signature = assertSignedShape(signed);
  const raw = Buffer.from(publicKey.trim(), "base64");
  if (raw.length !== 32) throw new TypeError("Update public key must be 32 bytes of base64 (tarve keygen)");
  const key = createPublicKey({ key: Buffer.concat([Buffer.from(SPKI_ED25519, "hex"), raw]), format: "der", type: "spki" });
  if (signature.length !== 64 || !verify(null, Buffer.from(signed.payload, "utf8"), key, signature)) {
    throw new Error("Update manifest signature is invalid");
  }
  return parseManifest(signed.payload);
}

/** verifyUpdateManifest through Web Crypto, which every runtime has (txiki.js has no node:crypto verify). */
async function verifyManifest(signed: SignedUpdateManifest, publicKey: string): Promise<UpdateManifest> {
  const signature = assertSignedShape(signed);
  const key = await importPackPublicKey(publicKey);
  const payload = new TextEncoder().encode(signed.payload);
  if (signature.length !== 64 || !await crypto.subtle.verify({ name: "Ed25519" }, key, signature as Uint8Array<ArrayBuffer>, payload)) {
    throw new Error("Update manifest signature is invalid");
  }
  return parseManifest(signed.payload);
}

/** Fetches and verifies the manifest; resolves the newer release for this platform, or null. */
export async function checkForUpdate(options: CheckForUpdateOptions): Promise<Update | null> {
  const executable = options.executable ?? process.execPath;
  cleanupUpdate(executable);
  const metadata = runtimeAppMetadata();
  const currentVersion = options.currentVersion ?? metadata.version;
  if (!currentVersion) throw new Error("checkForUpdate needs currentVersion (or a version set at tarve build)");
  if (!isValidVersion(currentVersion)) throw new TypeError(`Invalid current version: ${currentVersion}`);
  // After an update the Windows installer's Apps & features entry still shows the version it installed.
  syncInstallRecord(packHost()?.active ?? currentVersion);
  assertUpdateUrl(options.url, options.allowInsecure);
  const response = await (options.fetch ?? fetch)(options.url, { signal: options.signal, headers: { accept: "application/json" } });
  if (!response.ok) throw new Error(`Update check failed: HTTP ${response.status}`);
  const text = await response.text();
  if (text.length > MAX_MANIFEST_BYTES * 2) invalid("too large");
  let signed: SignedUpdateManifest;
  try {
    signed = JSON.parse(text) as SignedUpdateManifest;
  } catch {
    invalid("not JSON");
  }
  const manifest = await verifyManifest(signed, options.publicKey);
  const name = options.name ?? metadata.name;
  if (manifest.name && name && manifest.name !== name) throw new Error(`Update manifest is for ${manifest.name}, not ${name}`);
  if (compareVersions(manifest.version, currentVersion) <= 0) return null;
  const platform = options.platform ?? updatePlatform();
  // An executable built with --packs takes the release's pack when it can run it: a pack that
  // failed to start here (<version>.bad) falls back to the whole executable.
  const host = packHost();
  const pack = host && host.platform === platform ? manifest.packs?.[platform]?.[host.runtime] : undefined;
  const usePack = !!pack && packCompatible(pack, host!.compat, host!.features)
    && !existsSync(packMarker(host!.directory, manifest.version, "bad"));
  const artifact = usePack ? pack : manifest.platforms[platform];
  if (!artifact) return null;
  // A build that failed its first start here and was rolled back (installUpdate's rollback) is not offered again.
  if (!usePack && failedBuilds(executable).has(artifact.sha256.toLowerCase())) return null;
  const base = response.url || options.url;
  const url = new URL(artifact.url, base).href;
  assertUpdateUrl(url, options.allowInsecure);
  const deltas = usePack ? undefined : artifact.deltas?.map(delta => {
    const resolved = { ...delta, url: new URL(delta.url, base).href };
    assertUpdateUrl(resolved.url, options.allowInsecure);
    return resolved;
  });
  return {
    kind: usePack ? "pack" : "executable", url, sha256: artifact.sha256, size: artifact.size,
    ...(deltas?.length ? { deltas } : {}),
    version: manifest.version, currentVersion, notes: manifest.notes, pubDate: manifest.pubDate, platform,
  };
}

/** The SHA-256s of the builds rollbacks restored this executable from (`<exe>.update-bad`, one per line). */
function failedBuilds(executable: string): Set<string> {
  try {
    const lines = readFileSync(updateFiles(executable).bad, "utf8").split("\n").map(line => line.trim().toLowerCase());
    return new Set(lines.filter(line => /^[0-9a-f]{64}$/.test(line)));
  } catch {
    return new Set();
  }
}

/**
 * The byte prefixes an update artifact for `platform` may start with; undefined when Tarve does
 * not know the format. macOS takes a Mach-O executable (thin or universal) or a zipped `.app`:
 * a signed bundle is replaced whole, since swapping its executable would break the signature.
 */
export function executableMagics(platform: string): readonly Uint8Array[] | undefined {
  if (platform.startsWith("win32-")) return [Uint8Array.of(0x4d, 0x5a)];
  if (platform.startsWith("linux-")) return [Uint8Array.of(0x7f, 0x45, 0x4c, 0x46)];
  if (platform.startsWith("darwin-")) return [...MACHO_MAGICS, ZIP_MAGIC];
  return undefined;
}

/** The main byte prefix of an executable for `platform` (Mach-O 64-bit on macOS). */
export function executableMagic(platform: string): Uint8Array | undefined {
  return executableMagics(platform)?.[0];
}

/** Whether `bytes` (the start of a file) looks like an executable (or, on macOS, a zipped app) for `platform`. */
export function looksExecutable(bytes: Uint8Array, platform: string): boolean {
  const magics = executableMagics(platform);
  return !magics || magics.some(magic => bytes.length >= magic.length && magic.every((byte, i) => bytes[i] === byte));
}

/** The `.app` an executable at `<Name>.app/Contents/MacOS/<exe>` belongs to, or undefined. */
export function macBundleOf(executable: string): string | undefined {
  const macos = dirname(executable), contents = dirname(macos), bundle = dirname(contents);
  return basename(macos) === "MacOS" && basename(contents) === "Contents" && /\.app$/i.test(bundle) ? bundle : undefined;
}

/** How a macOS update replaces a whole bundle: unzip beside it, swap by rename, keep the old one until cleanup. */
export interface MacBundleUpdatePlan {
  /** The running `.app`. */
  bundle: string;
  /** Its executable, relative to the bundle (`Contents/MacOS/<exe>`). */
  executable: string;
  /** Where the zip is extracted (a sibling of the bundle, so the swap is a rename on one volume). */
  staging: string;
  /** The old bundle until `cleanupUpdate`. */
  backup: string;
}

export function planMacBundleUpdate(executable: string): MacBundleUpdatePlan | undefined {
  const bundle = macBundleOf(executable);
  if (!bundle) return undefined;
  return {
    bundle,
    executable: `Contents/MacOS/${basename(executable)}`,
    staging: join(dirname(bundle), `.${basename(bundle)}.update`),
    backup: `${bundle}.old`,
  };
}

/** Unzips `zip` (with ditto, which keeps signatures and modes) and swaps the bundle in `plan`. macOS only. */
function installMacBundle(zip: string, plan: MacBundleUpdatePlan): void {
  rmSync(plan.staging, { recursive: true, force: true });
  mkdirSync(plan.staging, { recursive: true });
  try {
    const result = spawnSync("/usr/bin/ditto", ["-x", "-k", zip, plan.staging], { stdio: "ignore" });
    if (result.error || result.status !== 0) throw new Error(`Could not extract the update ${zip} (ditto exit ${result.status})`);
    const apps = readdirSync(plan.staging).filter(name => /\.app$/i.test(name));
    if (apps.length !== 1) throw new Error(`The update holds ${apps.length} .app bundles; expected exactly one`);
    const fresh = join(plan.staging, apps[0]!);
    const executable = join(fresh, ...plan.executable.split("/"));
    if (!existsSync(executable) || !machOKind(head(executable, 4))) throw new Error(`The update has no Mach-O ${plan.executable}`);
    rmSync(plan.backup, { recursive: true, force: true });
    renameSync(plan.bundle, plan.backup);
    try {
      renameSync(fresh, plan.bundle);
    } catch (error) {
      renameSync(plan.backup, plan.bundle);
      throw error;
    }
  } finally {
    rmSync(plan.staging, { recursive: true, force: true });
  }
  rmSync(zip, { force: true });
}

function head(path: string, length: number): Uint8Array {
  const fd = openSync(path, "r");
  try {
    const bytes = new Uint8Array(length);
    return bytes.subarray(0, readSync(fd, bytes, 0, length, 0));
  } finally {
    closeSync(fd);
  }
}

/** Downloads the update, checking its size, SHA-256 and executable format; resolves the file path. */
export async function downloadUpdate(update: Update, options: DownloadUpdateOptions = {}): Promise<string> {
  if (!Number.isSafeInteger(update.size) || update.size <= 0 || !/^[0-9a-f]{64}$/i.test(update.sha256)) {
    throw new TypeError("Invalid update: size and sha256 come from checkForUpdate");
  }
  assertUpdateUrl(update.url, options.allowInsecure);
  // Inside a macOS bundle, download beside the .app: writing into it would break its sealed signature.
  const bundle = macBundleOf(process.execPath);
  const host = update.kind === "pack" ? packHost() : undefined;
  if (update.kind === "pack" && !host) throw new Error("This executable does not run app packs: build it with tarve build --packs");
  if (host) mkdirSync(host.directory, { recursive: true });
  const path = options.path ?? (host
    ? join(host.directory, `.${update.version}${PACK_EXTENSION}.download`)
    : bundle
      ? join(dirname(bundle), `.${basename(bundle)}.${update.version}.download`)
      : join(dirname(process.execPath), `.${basename(process.execPath)}.${update.version}.download`));
  if (update.kind === "executable" && !bundle && update.deltas?.length && options.delta !== false) {
    const built = await downloadDelta(update, path, options).catch(() => undefined);
    if (built) return built;
  }
  await fetchVerified(update.url, path, update.size, update.sha256, host ? 0o644 : 0o755, options);
  if (host ? !isPack(head(path, 8)) : !looksExecutable(head(path, 4), update.platform)) {
    rmSync(path, { force: true });
    throw new Error(`Update download is not ${host ? "an app pack" : `a ${update.platform} executable`}`);
  }
  return path;
}

/**
 * The executable rebuilt at `path` from the release's delta for the installed one, checked
 * against the release's SHA-256; undefined when no delta starts from it or it is not smaller.
 * Throws (and leaves nothing behind) when the delta is bad: the caller downloads the whole file.
 */
async function downloadDelta(update: Update, path: string, options: DownloadUpdateOptions): Promise<string | undefined> {
  const base = options.executable ?? process.execPath;
  const from = await sha256File(base);
  const delta = update.deltas!.find(candidate => candidate.from === from && candidate.size < update.size);
  if (!delta) return undefined;
  assertUpdateUrl(delta.url, options.allowInsecure);
  const download = `${path}.delta`;
  try {
    await fetchVerified(delta.url, download, delta.size, delta.sha256, 0o644, options);
    const built = await applyUpdateDelta(base, download, path, update.size);
    if (built !== update.sha256.toLowerCase()) throw new Error("The executable rebuilt from the delta failed its SHA-256 check");
    if (!looksExecutable(head(path, 4), update.platform)) throw new Error(`The rebuilt update is not a ${update.platform} executable`);
    return path;
  } catch (error) {
    rmSync(path, { force: true });
    throw error;
  } finally {
    rmSync(download, { force: true });
  }
}

/** Streams `url` to `path`, checking its length and SHA-256; removes the file when they are wrong. */
async function fetchVerified(url: string, path: string, size: number, sha256: string, mode: number, options: DownloadUpdateOptions): Promise<void> {
  const response = await (options.fetch ?? fetch)(url, { signal: options.signal });
  if (!response.ok || !response.body) throw new Error(`Update download failed: HTTP ${response.status}`);
  const length = response.headers.get("content-length");
  if (length !== null && !response.headers.get("content-encoding") && Number(length) !== size) {
    await response.body.cancel();
    throw new Error(`Update download is ${length} bytes, the manifest says ${size}`);
  }
  const hash = createHash("sha256");
  const out = createWriteStream(path, { mode });
  // The stream's errors fail the download: unheard, an 'error' event (an open that failed, a write
  // still under way when the download stops) would end the process.
  let failure: Error | undefined;
  let closed = false;
  out.on("error", error => { failure ??= error; });
  const close = new Promise<void>(resolve => out.on("close", () => { closed = true; resolve(); }));
  /** Waits for `event` (or an error) of the stream; throws its error. */
  const streamEvent = async (event: string) => {
    await new Promise<void>(resolve => {
      const done = () => {
        out.off(event, done);
        out.off("error", done);
        resolve();
      };
      out.on(event, done);
      out.on("error", done);
    });
    if (failure) throw failure;
  };
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  let received = 0;
  try {
    // Open before the first byte: a stream destroyed while it opens creates the file after the removal below.
    await streamEvent("open");
    reader = response.body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      received += value.byteLength;
      if (received > size) throw new Error("Update download is larger than the manifest says");
      hash.update(value);
      if (!out.write(value)) await streamEvent("drain");
      if (failure) throw failure;
      options.onProgress?.(received, size);
    }
    await new Promise<void>((resolve, reject) => out.end((error?: Error | null) => error ? reject(error) : resolve()));
    if (failure) throw failure;
    if (received !== size) throw new Error("Update download is incomplete");
    if (hash.digest("hex") !== sha256.toLowerCase()) throw new Error("Update download failed its SHA-256 check");
    // On disk before anything renames it into place.
    await syncFileAsync(path);
  } catch (error) {
    void (reader ?? response.body).cancel().catch(() => {});
    out.destroy();
    // Closed first: Windows keeps a file being deleted while a handle to it is open, and a new download to it would fail.
    if (!closed) await close;
    rmSync(path, { force: true });
    throw error;
  }
}

const RUNTIMES = /^(bun|node|tjs|txiki)(\.exe)?$/i;

/**
 * Whether this process can install `update`: an app pack whenever the executable runs packs (they
 * live in a per-user folder), an executable when it is a built app in a writable folder.
 */
export function canInstallUpdate(update: Update | string = process.execPath): boolean {
  if (typeof update !== "string" && update.kind === "pack") {
    const host = packHost();
    if (!host) return false;
    try {
      mkdirSync(host.directory, { recursive: true });
      accessSync(host.directory, constants.W_OK);
      return true;
    } catch {
      return false;
    }
  }
  const executable = typeof update === "string" ? update : process.execPath;
  if (RUNTIMES.test(basename(executable))) return false;
  const bundle = macBundleOf(executable);
  try {
    accessSync(dirname(bundle ?? executable), constants.W_OK);
    accessSync(bundle ?? executable, constants.W_OK);
    return true;
  } catch {
    return false;
  }
}

/**
 * Copies `from` to the new file `to`, flushed to disk. With `alive` (the heartbeat of the install
 * holding the update files) it rewrites the heartbeat as it starts and after each flush, flushing
 * every 4 MiB or once 2 s have passed since the last beat, whichever comes first, and at the end.
 * The heartbeat is then never older than about 2 s plus the time the disk takes to write 4 MiB:
 * within WATCHDOG_STALE_MS (10 s) on a disk writing at least 0.6 MB/s (4 MiB in 7 s), so that a slow
 * copy (no hard links on FAT32 or exFAT, another drive) does not make the install look abandoned to
 * a start. On a slower disk it can.
 */
export function copyDurably(from: string, to: string, alive?: string): void {
  const source = openSync(from, "r");
  try {
    const target = openSync(to, "w", statSync(from).mode & 0o777);
    try {
      const chunk = new Uint8Array(1 << 20);
      let beat = 0, unflushed = 0;
      const beatNow = (): void => {
        if (!alive) return;
        writeFileSync(alive, "");
        beat = Date.now();
      };
      beatNow();
      for (let read; (read = readSync(source, chunk, 0, chunk.length, null)) > 0;) {
        for (let written = 0; written < read;) written += writeSync(target, chunk, written, read - written);
        unflushed += read;
        if (alive && (unflushed >= 4_194_304 || Date.now() - beat >= 2000)) {
          fsyncSync(target);
          unflushed = 0;
          beatNow();
        }
      }
      fsyncSync(target);
      beatNow();
    } finally {
      closeSync(target);
    }
  } finally {
    closeSync(source);
  }
}

/** Renames, or copies (flushed to disk, keeping `alive` fresh: copyDurably) then renames when `from` is on another drive. */
function move(from: string, to: string, alive?: string): void {
  try {
    renameSync(from, to);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EXDEV") throw error;
    const staged = `${to}.${process.pid}.staged`;
    copyDurably(from, staged, alive);
    renameSync(staged, to);
    rmSync(from, { force: true });
  }
  syncDirectory(dirname(to));
}

/**
 * Swaps the executable for `file` (Windows keeps the running one as `<exe>.old`,
 * removed on the next check) and, by default, starts the new version and exits.
 */
export function installUpdate(file: string, options: InstallUpdateOptions = {}): void {
  const executable = options.executable ?? process.execPath;
  if (RUNTIMES.test(basename(executable)) && !packHost()) throw new Error("installUpdate only works in an executable built with tarve build");
  if (!existsSync(file) || !statSync(file).isFile() || statSync(file).size === 0) throw new Error(`Update file not found or empty: ${file}`);
  if (isPack(head(file, 8))) return installPack(file, options);
  if (!looksExecutable(head(file, 4), updatePlatform())) throw new Error(`${file} is not an executable for ${updatePlatform()}`);
  if (!canInstallUpdate(executable)) throw new Error(`Cannot write ${executable}: update it with the installer or package manager that installed it`);
  assertNoTrial(executable);
  if (options.rollback) return installWithRollback(file, executable, options);
  const plan = process.platform === "darwin" ? planMacBundleUpdate(executable) : undefined;
  if (plan) {
    // A signed bundle seals its executable: replace the whole .app, never just Contents/MacOS/<exe>.
    if (!isZip(head(file, 4))) throw new Error(`${file} is not a zipped .app: macOS bundle updates replace the whole bundle (tarve release --artifact darwin-arm64=dist/App.app)`);
    installMacBundle(file, plan);
    if (options.restart === false) return;
    spawn(executable, options.args ?? process.argv.slice(2), { detached: true, stdio: "ignore" }).unref();
    process.exit(0);
  }
  if (isZip(head(file, 4))) throw new Error(`${file} is a zipped app bundle; only an executable inside a .app can install it`);
  const old = executable + ".old";
  // Under the same hold as a rollback install: neither removes the other's `<exe>.old`.
  const held = process.platform === "win32" || process.platform === "linux";
  const alive = held ? updateFiles(executable).alive : undefined;
  if (held) holdUpdateFiles(executable, "install\n");
  try {
    rmSync(old, { force: true });
    if (process.platform === "win32") {
      renameSync(executable, old);
      try {
        move(file, executable, alive);
      } catch (error) {
        renameSync(old, executable);
        throw error;
      }
    } else {
      move(file, executable, alive);
      chmodSync(executable, 0o755);
    }
  } finally {
    if (held) releaseUpdateFiles(executable);
  }
  if (options.restart === false) return;
  spawn(executable, options.args ?? process.argv.slice(2), { detached: true, stdio: "ignore" }).unref();
  process.exit(0);
}

const DEFAULT_TRIAL_MS = 30_000;

/** A PowerShell single-quoted string literal (PowerShell also reads the typographic quotes as quotes). */
function powershellString(value: string): string {
  return `'${value.replace(/['\u2018\u2019\u201a\u201b]/g, "$&$&")}'`;
}

/**
 * The rollback watchdog of `executable` for the build with SHA-256 `sha256` (go/tarve/updates
 * writes the same one), saved beside it and run by Windows PowerShell or /bin/sh once the process
 * that started it (TARVE_UPDATE_PARENT: the install, or a start that found it gone) exits, with
 * the app's arguments and working directory from that process (TARVE_UPDATE_ARGUMENTS on Windows,
 * the script's own arguments on Linux; TARVE_UPDATE_DIRECTORY). It holds `<exe>.update-lock` for
 * its whole life, so a second watchdog of the trial does not run: it hands its launch to the first,
 * as a start of the app beside it does (`<exe>.update-launch-<pid>-<random>`: the working directory
 * and the arguments, as a Windows command line or as shell words). Once the trial is decided it
 * closes: the heartbeat goes first (a start from then on runs by itself), then its own launch and
 * every launch handed to it start (one a watchdog cut short had taken, too), then the trial's files
 * and the record last, so that a launch it was handed never outlives the record: should it be cut
 * short, the next start finds the record and starts a watchdog that starts them. One that finds the
 * trial done starts the app, and one that finds another build's record ends that trial and starts
 * the app. Every step leaves a runnable executable and a record the next run can finish from:
 * 1. With `<exe>.update-new` there, it renames it over the executable in one step (write-through
 *    on Windows, flushed on Linux); the previous build stays as `<exe>.old`, a hard link (or copy)
 *    made before. Without it, it checks that the build on trial is the one in place, unconfirmed.
 * 2. Unless that build failed here before, it starts it with TARVE_UPDATE_TRIAL naming
 *    `<exe>.update-healthy` and TARVE_UPDATE_WATCHED holding its SHA-256, which what it starts
 *    inherits (on Windows suspended until it is in a job object; on Linux in a transient systemd
 *    scope of the user's when there is a user manager, else in a session and process group of its
 *    own), while rewriting `<exe>.update-alive` every second. Kept when it writes its own process
 *    id there (confirmUpdate) or exits with 0 within the trial time.
 * 3. Otherwise it stops the job, scope or process group with everything in it, appends the build's
 *    SHA-256 to `<exe>.update-bad` (flushed), ends every other process of this user's still running
 *    that build (on Windows those started before the restore began: a later start hands itself to
 *    it), and renames `<exe>.old` back over the executable in one step. While that fails (on
 *    Windows a process it cannot end or see, or a handle that does not share deleting, keeps the
 *    file; on Linux renaming itself fails) it keeps the lock and its heartbeat and tries again;
 *    then it closes, starting the previous version.
 */
export function watchdogScript(executable: string, sha256: string, timeoutMs: number): string {
  if (process.platform === "win32") {
    const q = powershellString;
    return [
      "$ErrorActionPreference = 'Stop'",
      `$exe = ${q(executable)}; $sha = ${q(sha256)}; $timeoutMs = ${timeoutMs}`,
      "$old = $exe + '.old'; $fresh = $exe + '.update-new'; $trial = $exe + '.update-trial'; $alive = $exe + '.update-alive'",
      "$lock = $exe + '.update-lock'; $watchdog = $exe + '.update-watchdog'; $healthy = $exe + '.update-healthy'; $bad = $exe + '.update-bad'",
      "$parent = [int]$env:TARVE_UPDATE_PARENT; $arguments = [string]$env:TARVE_UPDATE_ARGUMENTS; $directory = [string]$env:TARVE_UPDATE_DIRECTORY",
      "Remove-Item Env:\\TARVE_UPDATE_PARENT, Env:\\TARVE_UPDATE_SCRIPT, Env:\\TARVE_UPDATE_TRIAL, Env:\\TARVE_UPDATE_WATCHED, Env:\\TARVE_UPDATE_ARGUMENTS, Env:\\TARVE_UPDATE_DIRECTORY -ErrorAction SilentlyContinue",
      "$folder = [IO.Path]::GetDirectoryName($exe); $requests = $exe + '.update-launch-'",
      "if (-not $directory -or -not (Test-Path -LiteralPath $directory)) { $directory = $folder }",
      "# This launch, for the watchdog holding the lock to start once the trial is decided: handed while that one holds the lock and has not",
      "# begun to close (its heartbeat is still there), else taken back unless it took it first; false when not handed. A name of its own:",
      "# Windows reuses process ids.",
      "function Request-Launch {",
      "  $request = $requests + $PID + '-' + [Guid]::NewGuid().ToString('N')",
      "  $text = [Text.Encoding]::UTF8.GetBytes($directory + \"`n\" + $arguments)",
      "  $stream = [IO.File]::Open($request + '.tmp', 'CreateNew', 'Write', 'None'); try { $stream.Write($text, 0, $text.Length) } finally { $stream.Dispose() }",
      "  [IO.File]::Move($request + '.tmp', $request)",
      "  $busy = $false; try { [IO.File]::Open($lock, 'OpenOrCreate', 'ReadWrite', 'ReadWrite').Dispose() } catch { $busy = $true }",
      "  if ($busy -and (Test-Path -LiteralPath $alive)) { return $true }",
      "  try { [IO.File]::Move($request, $request + '.tmp') } catch { return $true }",
      "  [IO.File]::Delete($request + '.tmp'); return $false",
      "}",
      "# One watchdog per trial: this handle keeps every other one out until the trial is decided; another one hands its launch to this one.",
      "$held = $null",
      "while (-not $held) { try { $held = [IO.File]::Open($lock, 'OpenOrCreate', 'ReadWrite', 'None') } catch { if (Request-Launch) { exit 0 }; Start-Sleep -Milliseconds 100 } }",
      "$type = [AppDomain]::CurrentDomain.DefineDynamicAssembly((New-Object Reflection.AssemblyName 'TarveUpdateWatchdog'), 'Run').DefineDynamicModule('TarveUpdateWatchdog').DefineType('TarveUpdateWatchdog', 'Public, Class')",
      "function Import-Native([string]$name, [Type]$returns, [Type[]]$parameters) {",
      "  $method = $type.DefinePInvokeMethod($name, 'kernel32.dll', 'Public, Static, PinvokeImpl', 'Standard', $returns, $parameters, 'Winapi', 'Unicode')",
      "  $method.SetImplementationFlags('PreserveSig')",
      "}",
      "Import-Native 'MoveFileExW' ([bool]) @([string], [string], [int])",
      "Import-Native 'CreateJobObjectW' ([IntPtr]) @([IntPtr], [IntPtr])",
      "Import-Native 'AssignProcessToJobObject' ([bool]) @([IntPtr], [IntPtr])",
      "Import-Native 'TerminateJobObject' ([bool]) @([IntPtr], [int])",
      "Import-Native 'CreateProcessW' ([bool]) @([string], [Text.StringBuilder], [IntPtr], [IntPtr], [bool], [int], [IntPtr], [string], [IntPtr], [IntPtr])",
      "Import-Native 'ResumeThread' ([int]) @([IntPtr])",
      "Import-Native 'CloseHandle' ([bool]) @([IntPtr])",
      "Import-Native 'TerminateProcess' ([bool]) @([IntPtr], [int])",
      "$native = $type.CreateType()",
      "function Touch { try { [IO.File]::WriteAllText($alive, '') } catch {} }",
      // Not Get-FileHash: a script function of a module, which Windows PowerShell fails to load when the
      // PSModulePath it inherits names PowerShell 7's modules first (an app started from pwsh).
      "function Get-Sha256([string]$path) { $stream = [IO.File]::OpenRead($path); try { return [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($stream)).Replace('-', '').ToLowerInvariant() } finally { $stream.Dispose() } }",
      // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH: one rename, on disk when it returns; retried while the target still runs.
      "function Move-Atomically([string]$from, [string]$to) {",
      "  for ($i = 0; $i -lt 100; $i++) { if ($native::MoveFileExW($from, $to, 9)) { return $true }; Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }",
      "  return $false",
      "}",
      "function Start-Kept([string]$with = $arguments, [string]$in = $directory) {",
      "  $info = New-Object Diagnostics.ProcessStartInfo $exe",
      "  $info.Arguments = $with; $info.UseShellExecute = $false; $info.CreateNoWindow = $true; $info.WorkingDirectory = $in",
      "  try { $null = [Diagnostics.Process]::Start($info) } catch {}",
      "}",
      "# Starts every launch handed here, one a watchdog cut short had taken too: taken by a rename, started, then deleted (should this",
      "# watchdog be cut short between the two, the next one starts it again).",
      "function Serve {",
      "  foreach ($request in [IO.Directory]::GetFiles($folder, [IO.Path]::GetFileName($requests) + '*')) {",
      "    if (-not $request.StartsWith($requests, [StringComparison]::OrdinalIgnoreCase) -or $request.EndsWith('.tmp')) { continue }",
      "    $taken = $request; if (-not $request.EndsWith('.taken')) { $taken = $request + '.taken'; try { [IO.File]::Move($request, $taken) } catch { continue } }",
      "    try { $text = [IO.File]::ReadAllText($taken) } catch { continue }",
      "    $cut = $text.IndexOf(\"`n\")",
      "    if ($cut -ge 0) { $in = $text.Substring(0, $cut); if (-not $in -or -not (Test-Path -LiteralPath $in)) { $in = $folder }; Start-Kept $text.Substring($cut + 1) $in }",
      "    Remove-Item -LiteralPath $taken -Force -ErrorAction SilentlyContinue",
      "  }",
      "}",
      "# Ends every process of this user's that runs the failed build and started before the restore began (the app on trial, or one",
      "# running it outside the job; no copy of the previous version can run from the executable's path once the swap succeeded): a start",
      "# since then hands itself here and exits. One of another user's, or one it may not open, it neither sees nor ends.",
      "function End-Instances { foreach ($process in Get-Process) { try { if ($process.Path -eq $exe -and $process.StartTime -lt $since) { $process.Kill(); $null = $process.WaitForExit(10000) } } catch {} } }",
      "# The trial is decided. The heartbeat goes first, so that a start from now on runs by itself; then this launch (unless the app on trial",
      "# was it) and every launch handed here start, the trial's files go and the record last; the lock goes with this process.",
      "function Close([string[]]$also = @(), [switch]$started) {",
      "  Remove-Item -LiteralPath $alive -Force -ErrorAction SilentlyContinue",
      "  if (-not $started) { Start-Kept }",
      "  Serve",
      "  Remove-Item -LiteralPath (@($healthy, $watchdog) + $also) -Force -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $trial -Force -ErrorAction SilentlyContinue",
      "}",
      "function Confirmed { try { return [IO.File]::ReadAllText($healthy).Trim() -eq [string]$app.Id } catch { return $false } }",
      "Touch",
      "for ($i = 0; $i -lt 300 -and (Get-Process -Id $parent -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }",
      "if (-not (Test-Path -LiteralPath $trial)) { Remove-Item -LiteralPath $alive -Force -ErrorAction SilentlyContinue; Start-Kept; Serve; exit 0 }",
      "if ([IO.File]::ReadAllText($trial).Trim().ToLowerInvariant() -ne $sha) { Close @($fresh); exit 0 }",
      "if (Test-Path -LiteralPath $fresh) {",
      "  if (-not (Move-Atomically $fresh $exe)) {",
      "    # Another copy of the previous version still runs it: the update is dropped, that version stays.",
      "    Close @($fresh, $old); exit 1",
      "  }",
      "} elseif ((Get-Sha256 $exe) -ne $sha -or (Test-Path -LiteralPath $healthy)) {",
      "  # Rolled back already, or confirmed while no watchdog ran: nothing is left to decide.",
      "  Close; exit 0",
      "}",
      "$app = $null; $job = [IntPtr]::Zero",
      "$failedBefore = (Test-Path -LiteralPath $bad) -and ([IO.File]::ReadAllLines($bad) -contains $sha)",
      "if (-not $failedBefore) {",
      "  Remove-Item -LiteralPath $healthy -Force -ErrorAction SilentlyContinue",
      "  $job = $native::CreateJobObjectW([IntPtr]::Zero, [IntPtr]::Zero)",
      "  # Started suspended and put in the job before it runs: the job holds the app and every process it starts, and ending the job ends them all;",
      "  # what it starts inherits TARVE_UPDATE_WATCHED and so carries on in the job instead of handing itself to this watchdog.",
      "  $memory = [Runtime.InteropServices.Marshal]; $startup = $memory::AllocHGlobal(128); $created = $memory::AllocHGlobal(32); $process = [IntPtr]::Zero",
      "  try {",
      "    $memory::Copy((New-Object byte[] 128), 0, $startup, 128); $memory::WriteInt32($startup, 0, $(if ([IntPtr]::Size -eq 8) { 104 } else { 68 }))",
      "    $line = New-Object Text.StringBuilder ('\"' + $exe + '\"' + $(if ($arguments) { ' ' + $arguments } else { '' }))",
      "    $env:TARVE_UPDATE_TRIAL = $healthy; $env:TARVE_UPDATE_WATCHED = $sha",
      "    try { $ok = $native::CreateProcessW($exe, $line, [IntPtr]::Zero, [IntPtr]::Zero, $false, 0x08000004, [IntPtr]::Zero, $directory, $startup, $created) } finally { Remove-Item Env:\\TARVE_UPDATE_TRIAL, Env:\\TARVE_UPDATE_WATCHED -ErrorAction SilentlyContinue }",
      "    if ($ok) {",
      "      $process = $memory::ReadIntPtr($created, 0); $thread = $memory::ReadIntPtr($created, [IntPtr]::Size)",
      "      if ($job -eq [IntPtr]::Zero -or -not $native::AssignProcessToJobObject($job, $process)) { $job = [IntPtr]::Zero }",
      "      $app = [Diagnostics.Process]::GetProcessById($memory::ReadInt32($created, 2 * [IntPtr]::Size))",
      "      $null = $native::ResumeThread($thread); $null = $native::CloseHandle($thread)",
      "    }",
      "  } catch {",
      "    if ($process -ne [IntPtr]::Zero) { $null = $native::TerminateProcess($process, 1) }",
      "    $app = $null",
      "  } finally { $memory::FreeHGlobal($startup); $memory::FreeHGlobal($created) }",
      "  if ($app) {",
      "    $deadline = [DateTime]::UtcNow.AddMilliseconds($timeoutMs)",
      "    for ($i = 0; -not (Confirmed) -and -not $app.HasExited -and [DateTime]::UtcNow -lt $deadline; $i++) { Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { Touch } }",
      "    if ((Confirmed) -or ($app.HasExited -and $app.ExitCode -eq 0)) { Close -started; exit 0 }",
      "  }",
      "}",
      "if ($app) {",
      "  if ($job -ne [IntPtr]::Zero) { $null = $native::TerminateJobObject($job, 1) } elseif (-not $app.HasExited) { try { $app.Kill() } catch {} }",
      "  $null = $app.WaitForExit(10000)",
      "}",
      "if (-not $failedBefore) {",
      "  # Recorded first: should the restore be cut short, the next start rolls back at once.",
      "  $stream = New-Object IO.FileStream($bad, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::Read, 4096, [IO.FileOptions]::WriteThrough)",
      "  try { $line = [Text.Encoding]::ASCII.GetBytes($sha + \"`n\"); $stream.Write($line, 0, $line.Length); $stream.Flush($true) } finally { $stream.Dispose() }",
      "}",
      "# The previous build goes back however long it takes: while a process this watchdog cannot end or see, or a handle that does not",
      "# share deleting (a scanner's), keeps it out, the watchdog keeps the lock and its heartbeat and tries again; this launch and every",
      "# launch handed here start once it is back.",
      "if (Test-Path -LiteralPath $old) { $since = [DateTime]::Now; End-Instances; while (-not (Move-Atomically $old $exe)) { Touch; End-Instances } }",
      "Close",
      "",
    ].join("\n");
  }
  const s = shellString;
  return [
    `exe=${s(executable)} sha=${s(sha256)} limit=${Math.ceil(timeoutMs / 100)}`,
    'old="$exe.old" fresh="$exe.update-new" trial="$exe.update-trial" alive="$exe.update-alive"',
    'lock="$exe.update-lock" watchdog="$exe.update-watchdog" healthy="$exe.update-healthy" bad="$exe.update-bad"',
    'folder=$(dirname -- "$exe") parent=$TARVE_UPDATE_PARENT directory=$TARVE_UPDATE_DIRECTORY requests="$exe.update-launch-"',
    "unset TARVE_UPDATE_PARENT TARVE_UPDATE_SCRIPT TARVE_UPDATE_TRIAL TARVE_UPDATE_WATCHED TARVE_UPDATE_DIRECTORY",
    '[ -n "$directory" ] && [ -d "$directory" ] || directory=$folder',
    'quote() { rest=$1 q="\'"; printf "\'"; while :; do case $rest in *"$q"*) printf \'%s\' "${rest%%"$q"*}\'\\\'\'"; rest=${rest#*"$q"};; *) printf \'%s\' "$rest"; break;; esac; done; printf "\'"; }',
    "# This launch, for the watchdog holding the lock to start once the trial is decided: handed while that one holds the lock and has not",
    "# begun to close (its heartbeat is still there), else taken back unless it took it first; fails when not handed. A name of its own.",
    "request_launch() {",
    "  request=\"$requests$$-$(od -An -N8 -tx1 /dev/urandom | tr -d ' \\n')\"",
    "  (set -C; { printf 'directory='; quote \"$directory\"; printf '\\nset --'; for argument in \"$@\"; do printf ' '; quote \"$argument\"; done; printf '\\n'; } > \"$request.tmp\") && mv -f -- \"$request.tmp\" \"$request\" || return 1",
    '  if ! flock -n -s "$lock" true && [ -e "$alive" ]; then return 0; fi',
    '  mv -- "$request" "$request.tmp" 2>/dev/null || return 0',
    '  rm -f -- "$request.tmp"; return 1',
    "}",
    "# One watchdog per trial: the lock on descriptor 9 keeps every other one out until the trial is decided (what it starts does not",
    "# inherit it); another one hands its launch to this one.",
    'exec 9>>"$lock"',
    'until flock -n 9; do request_launch "$@" && exit 0; sleep 0.1; done',
    'flush() { sync -- "$@" 2>/dev/null || sync; }',
    'touch_alive() { : > "$alive"; }',
    // A process its parent has not reaped yet (a zombie) is gone too.
    `running() { kill -0 "$1" 2>/dev/null && [ "$(sed -n 's/^.*) \\(.\\).*/\\1/p' "/proc/$1/stat" 2>/dev/null)" != Z ]; }`,
    "# The trial is decided. The heartbeat goes first (rm -f -- \"$alive\"), so that a start from now on runs by itself; then this launch",
    "# (unless the app on trial was it) and every launch handed here start (serve), the trial's files go and the record last (finish);",
    "# the lock goes with this process.",
    'finish() { rm -f -- "$healthy" "$watchdog" "$@"; flush "$folder"; rm -f -- "$trial"; flush "$folder"; }',
    'start_kept() { (cd -- "$directory" && exec "$exe" "$@" 9>&-) </dev/null >/dev/null 2>&1 & }',
    "# Starts every launch handed here, one a watchdog cut short had taken too: taken by a rename, started, then deleted (should this",
    "# watchdog be cut short between the two, the next one starts it again).",
    "serve() {",
    '  for request in "$requests"*; do',
    '    case $request in *.tmp) continue;; *.taken) taken=$request;; *) taken="$request.taken"; mv -- "$request" "$taken" 2>/dev/null || continue;; esac',
    '    (directory=; . "$taken"; [ -n "$directory" ] && [ -d "$directory" ] || directory=$folder; start_kept "$@")',
    '    rm -f -- "$taken"',
    "  done",
    "}",
    "# Ends every process of this user's still running the failed build (the app on trial, or one running it outside the scope; a copy of",
    "# the previous version shows its executable as deleted once the swap replaced it). One of another user's it neither sees nor ends.",
    'end_instances() { for process in /proc/[0-9]*; do [ "$(readlink "$process/exe" 2>/dev/null)" = "$exe" ] && kill -KILL "${process#/proc/}" 2>/dev/null; done; }',
    'confirmed() { [ -n "$pid" ] && [ "$(cat -- "$healthy" 2>/dev/null)" = "$pid" ]; }',
    "touch_alive",
    'n=0; while [ -n "$parent" ] && running "$parent" && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); [ $((n % 10)) -eq 0 ] && touch_alive; done',
    '[ -f "$trial" ] || { rm -f -- "$alive"; start_kept "$@"; serve; exit 0; }',
    "[ \"$(tr -d ' \\r\\n' < \"$trial\")\" = \"$sha\" ] || { rm -f -- \"$alive\"; start_kept \"$@\"; serve; finish \"$fresh\"; exit 0; }",
    'if [ -e "$fresh" ]; then',
    "  # Another copy of the previous version cannot hold it here (Linux replaces a running file): a failed rename drops the update.",
    '  if ! mv -f -- "$fresh" "$exe"; then rm -f -- "$alive"; start_kept "$@"; serve; finish "$fresh" "$old"; exit 1; fi',
    '  flush "$folder"',
    "elif [ \"$(sha256sum -- \"$exe\" | cut -d ' ' -f 1)\" != \"$sha\" ] || [ -e \"$healthy\" ]; then",
    "  # Rolled back already, or confirmed while no watchdog ran: nothing is left to decide.",
    '  rm -f -- "$alive"; start_kept "$@"; serve; finish; exit 0',
    "fi",
    "pid= scope=",
    'if ! grep -qx -- "$sha" "$bad" 2>/dev/null; then',
    '  rm -f -- "$healthy"',
    "  # A transient scope of the user's systemd holds the app and everything it starts, setsid or not; without one, setsid gives",
    "  # it a session and process group of its own. Both exec in place: $! is the app. What it starts inherits TARVE_UPDATE_WATCHED",
    "  # and so carries on beside it instead of handing itself to this watchdog.",
    '  systemd-run --user --scope --quiet --collect true </dev/null >/dev/null 2>&1 9>&- && scope="tarve-update-$$"',
    "  group=; command -v setsid >/dev/null 2>&1 && group=setsid",
    "  (",
    '    cd -- "$directory" 2>/dev/null; export TARVE_UPDATE_TRIAL="$healthy" TARVE_UPDATE_WATCHED="$sha"',
    '    [ -z "$scope" ] || exec systemd-run --user --scope --quiet --collect --unit="$scope" -- $group "$exe" "$@" 9>&-',
    '    exec $group "$exe" "$@" 9>&-',
    "  ) </dev/null >/dev/null 2>&1 &",
    "  pid=$!",
    '  n=0; while ! confirmed && running "$pid" && [ $n -lt "$limit" ]; do sleep 0.1; n=$((n+1)); [ $((n % 10)) -eq 0 ] && touch_alive; done',
    '  if confirmed; then rm -f -- "$alive"; serve; finish; exit 0; fi',
    '  if ! running "$pid" && wait "$pid"; then rm -f -- "$alive"; serve; finish; exit 0; fi',
    "fi",
    'if [ -n "$pid" ]; then',
    '  [ -z "$scope" ] || systemctl --user kill --signal=SIGKILL "$scope.scope" 2>/dev/null',
    '  kill -KILL "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null; wait "$pid" 2>/dev/null',
    "fi",
    "# Recorded first: should the restore be cut short, the next start rolls back at once.",
    "grep -qx -- \"$sha\" \"$bad\" 2>/dev/null || { printf '%s\\n' \"$sha\" >> \"$bad\"; flush \"$bad\"; }",
    "# A process running the failed build cannot keep the previous one out here; while renaming fails (permissions, a read-only or",
    "# failing disk), the watchdog keeps the lock and its heartbeat and tries again every second; this launch and every launch handed here",
    "# start once it is back.",
    'if [ -e "$old" ]; then end_instances; until mv -f -- "$old" "$exe"; do touch_alive; sleep 1; done; flush "$folder"; fi',
    'rm -f -- "$alive"; start_kept "$@"; serve; finish',
    "",
  ].join("\n");
}

/**
 * installUpdate with `rollback`: records the build on trial (the record also holds the update's
 * files, holdUpdateFiles), puts its watchdog script in place, keeps the running executable as
 * `<exe>.old` (a hard link, or a copy) and stages the new one as `<exe>.update-new`, all flushed
 * to disk, then starts the watchdog (watchdogScript) for when this process exits, once the watchdog
 * of the trial before, should it still be closing, has let go of the lock (waitWhileWatchdogRuns).
 * Should any step fail, the trial is undone and the error thrown, unless a watchdog of the trial
 * before ended it meanwhile; should the process be cut short, the next start finishes the trial or
 * ends it (update-trial.ts).
 */
function installWithRollback(file: string, executable: string, options: InstallUpdateOptions): void {
  const timeoutMs = typeof options.rollback === "object" ? options.rollback.timeoutMs ?? DEFAULT_TRIAL_MS : DEFAULT_TRIAL_MS;
  if (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0) throw new TypeError(`Invalid rollback timeoutMs: ${timeoutMs}`);
  if (options.restart === false) throw new Error("installUpdate's rollback starts the new version itself: it cannot be combined with restart: false");
  if (process.platform !== "win32" && process.platform !== "linux") {
    throw new Error(`Update rollback is not supported on ${process.platform}: install without rollback (macOS bundles are swapped whole).`);
  }
  const files = updateFiles(executable);
  const sha256 = sha256FileSync(file);
  // Ready before the record, so that the record never names a build without its watchdog script.
  const script = `${files.watchdog}.${process.pid}.tmp`;
  rmSync(script, { force: true });
  writeFileDurably(script, new TextEncoder().encode(watchdogScript(executable, sha256, timeoutMs)));
  try {
    holdUpdateFiles(executable, `${sha256}\n`);
  } catch (error) {
    rmSync(script, { force: true });
    throw error;
  }
  let staged = false, ended = false;
  try {
    renameSync(script, files.watchdog);
    syncDirectory(dirname(executable));
    // What a finished update left.
    for (const path of [files.fresh, files.healthy, files.old]) rmSync(path, { force: true });
    try {
      linkSync(executable, files.old);
    } catch {
      copyDurably(executable, `${files.old}.tmp`, files.alive);
      renameSync(`${files.old}.tmp`, files.old);
    }
    move(file, files.fresh, files.alive);
    staged = true;
    if (process.platform !== "win32") chmodSync(files.fresh, 0o755);
    // A watchdog holding the lock beside this record is one of the trial before: closing, it has
    // started its launches, and one handed to it now would never start. Another one of that trial
    // that takes the lock meanwhile finds this record not its own and ends this trial (watchdogScript),
    // leaving nothing of this install's to launch or undo.
    waitWhileWatchdogRuns(executable);
    let record = "";
    try {
      record = readFileSync(files.trial, "utf8");
    } catch {}
    ended = record !== `${sha256}\n` || !existsSync(files.fresh);
    if (ended) throw new Error(`The watchdog of an earlier update of ${basename(executable)} ended this update's trial while the install waited for it to close: install it again`);
    launchWatchdog(executable, options.args ?? process.argv.slice(2), process.cwd());
  } catch (error) {
    if (ended) throw error;
    rmSync(files.trial, { force: true });
    try {
      if (staged) renameSync(files.fresh, file);
    } catch {}
    for (const path of [files.fresh, files.watchdog, script, files.old, `${files.old}.tmp`, files.alive]) rmSync(path, { force: true });
    throw error;
  }
  process.exit(0);
}

/**
 * Confirms that this version started fine after an update installed with `rollback`, so the
 * watchdog keeps it instead of restoring the previous one; true when this start was on trial.
 * Only the process the watchdog started can confirm (the variable naming the marker is taken out
 * of its environment at startup, so its children cannot); any other start returns false and
 * leaves the trial alone. Call it once the app works (its window is up, it reached its server).
 * Safe to call on every start.
 */
export function confirmUpdate(): boolean {
  const marker = trialMarker();
  if (!marker) return false;
  clearTrialMarker();
  replaceFileDurably(marker, String(process.pid));
  return true;
}

/**
 * Removes what a finished update left behind (`<exe>.old`). Safe to call at any time: while an
 * update is on trial or being installed its files stay, and on Windows and Linux they are removed
 * under the same hold an install takes (holdUpdateFiles), so no install loses its `<exe>.old`.
 */
export function cleanupUpdate(executable = process.execPath): void {
  const files = updateFiles(executable);
  const leftovers = [files.old, files.fresh, files.watchdog].filter(path => {
    try {
      return statSync(path).isFile();
    } catch {
      return false;
    }
  });
  if (leftovers.length && !existsSync(files.trial)) {
    const hold = process.platform === "win32" || process.platform === "linux";
    let held = false;
    try {
      if (hold) holdUpdateFiles(executable, "cleanup\n");
      held = hold;
      for (const path of leftovers) rmSync(path, { force: true });
    } catch {
    } finally {
      if (held) releaseUpdateFiles(executable);
    }
  }
  const bundle = macBundleOf(executable);
  try {
    if (bundle && existsSync(`${bundle}.old`) && statSync(`${bundle}.old`).isDirectory()) rmSync(`${bundle}.old`, { recursive: true, force: true });
  } catch {}
}

/**
 * Moves a downloaded pack into the executable's pack folder and, by default, restarts on it.
 * The executable checks its signature and fit on every launch before running it.
 */
function installPack(file: string, options: InstallUpdateOptions): void {
  const host = packHost();
  if (!host) throw new Error("This executable does not run app packs: build it with tarve build --packs");
  const pack = openPackFile(file);
  let header: PackHeader;
  try {
    header = inspectPack(pack.read, pack.size).header;
  } finally {
    pack.close();
  }
  const mismatch = packMismatch(header, host);
  if (mismatch) throw new Error(`Cannot install app pack ${header.version}: ${mismatch}`);
  const current = host.active ?? host.version;
  if (compareVersions(header.version, current) <= 0) throw new Error(`App pack ${header.version} is not newer than ${current}`);
  mkdirSync(host.directory, { recursive: true });
  rmSync(packMarker(host.directory, header.version, "bad"), { force: true });
  rmSync(packMarker(host.directory, header.version, "boot"), { force: true });
  move(file, packFile(host.directory, header.version));
  if (options.restart === false) return;
  spawn(process.execPath, options.args ?? process.argv.slice(2), { detached: true, stdio: "ignore" }).unref();
  process.exit(0);
}
