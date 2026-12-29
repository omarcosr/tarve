import { spawn } from "node:child_process";
import { closeSync, mkdirSync, openSync, readdirSync, readFileSync, readSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, join } from "node:path";
import { assetCacheRoot, writeFileDurably } from "./embedded-assets";
import { PACK_EXTENSION, importPackContentKey, importPackPublicKey, openPack, packCompatible, readPackFile, type PackHeader, type PackReader } from "./pack";
import { compareVersions, isValidVersion } from "./version";

/** What `tarve build --packs` bakes into the executable. */
export interface PackHostConfig {
  name: string;
  appId?: string;
  /** Version of the app embedded in the executable. */
  version: string;
  runtime: string;
  platform: string;
  /** Base64 raw Ed25519 key packs must be signed with. */
  publicKey: string;
  /** Base64 AES-256 key the packs' files are encrypted with. */
  contentKey: string;
  compat: string;
  features: string[];
}

/** The executable's side of a pack: its #tarve/runtime, its builtin modules and its location. */
export interface PackHostBindings {
  runtime: object;
  require(id: string): unknown;
  dirname: string;
  url: string;
}

/** What the running executable accepts, published for checkForUpdate and installUpdate. */
export interface PackHost extends Omit<PackHostConfig, "contentKey"> {
  /** Where installed packs live. */
  directory: string;
  /** Version of the pack running now; undefined when the embedded app runs. */
  active?: string;
}

/**
 * A start is confirmed this long after it began, or once the pack's code finished running. A process
 * that exits with a non-zero code before that gets the pack rejected on the next launch.
 */
const CONFIRM_MS = 3000;
/** Start attempts that may die unexplained (killed, power loss, native crash) before the pack is rejected. */
const UNEXPLAINED_ATTEMPTS = 2;
const HOST = Symbol.for("tarve.packHost");
const AsyncFunction = (async () => {}).constructor as new (...args: string[]) => (host: unknown) => Promise<void>;

export function packHost(): PackHost | undefined {
  return (globalThis as Record<symbol, PackHost | undefined>)[HOST];
}

/** Per-user folder for packs: always writable, even when the executable sits in a read-only folder. */
export function packDirectory(config: Pick<PackHostConfig, "name" | "appId" | "publicKey">): string {
  if (process.env.TARVE_PACK_DIRECTORY) return process.env.TARVE_PACK_DIRECTORY;
  const id = (config.appId ?? config.name).replace(/[<>:"/\\|?*\x00-\x1f]/g, "_");
  const base = process.platform === "win32"
    ? process.env.LOCALAPPDATA ?? join(homedir(), "AppData", "Local")
    : process.platform === "darwin"
      ? join(homedir(), "Library", "Application Support")
      : process.env.XDG_DATA_HOME ?? join(homedir(), ".local", "share");
  // Apps that share a name but not a key keep apart.
  return join(base, id, "packs", config.publicKey.replace(/[^A-Za-z0-9]/g, "").slice(0, 16));
}

export function packFile(directory: string, version: string): string {
  return join(directory, `${version}${PACK_EXTENSION}`);
}

/**
 * `<version>.bad`: a pack that failed to start. `<version>.boot.<pid>`: process `pid` starting the
 * pack, until its start is confirmed (a BootRecord); `<version>.boot`: the same, from an older executable.
 */
export function packMarker(directory: string, version: string, kind: "bad" | "boot", pid?: number): string {
  return join(directory, `${version}.${kind}${pid === undefined ? "" : `.${pid}`}`);
}

/** A boot marker's content. `exit`: the process exited with this code before its start was confirmed. */
interface BootRecord {
  /** 1 + the highest attempt among the markers of gone processes when it started. */
  attempt: number;
  /** Date.now() when it started; unknown in a marker read empty or cut short. */
  time?: number;
  exit?: number;
}

interface BootMarker {
  path: string;
  pid?: number;
}

const BOOT_MARKER = /^(.+)\.boot(?:\.([1-9]\d*))?$/;

function list(directory: string): string[] | undefined {
  try {
    return readdirSync(directory);
  } catch {
    return undefined;
  }
}

function packVersions(names: readonly string[]): string[] {
  return names
    .filter(name => name.endsWith(PACK_EXTENSION))
    .map(name => name.slice(0, -PACK_EXTENSION.length))
    .filter(isValidVersion)
    .sort((a, b) => compareVersions(b, a));
}

/** Installed pack versions, newest first. */
export function installedPacks(directory: string): string[] {
  return packVersions(list(directory) ?? []);
}

/** The boot markers among the file `names` of `directory`, by version. */
function bootMarkers(directory: string, names: readonly string[]): Map<string, BootMarker[]> {
  const markers = new Map<string, BootMarker[]>();
  for (const name of names) {
    const match = BOOT_MARKER.exec(name);
    if (!match) continue;
    let found = markers.get(match[1]!);
    if (!found) markers.set(match[1]!, found = []);
    found.push({ path: join(directory, name), pid: match[2] === undefined ? undefined : Number(match[2]) });
  }
  return markers;
}

/** Removes every boot marker of `version`, the bare one of older executables included. */
export function removeBootMarkers(directory: string, version: string): void {
  for (const marker of bootMarkers(directory, list(directory) ?? []).get(version) ?? []) remove(marker.path);
}

function remove(path: string): void {
  try { rmSync(path, { force: true }); } catch {}
}

function discard(directory: string, version: string, markers: readonly BootMarker[]): void {
  for (const marker of markers) remove(marker.path);
  remove(packFile(directory, version));
}

function reject(directory: string, version: string, reason: string): void {
  console.error(`Tarve: app pack ${version} rejected: ${reason}`);
  try { writeFileSync(packMarker(directory, version, "bad"), reason); } catch {}
  removeBootMarkers(directory, version);
  remove(packFile(directory, version));
}

/**
 * Whether process `pid` runs (EPERM: it does, as another user's). A marker with this process's own
 * pid is from a process that is gone.
 */
function running(pid: number | undefined): boolean {
  if (pid === undefined || pid === process.pid) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as { code?: string }).code === "EPERM";
  }
}

/** Undefined once the marker is gone. */
function readRecord(path: string): BootRecord | undefined {
  let text: string;
  try {
    text = readFileSync(path, "utf8");
  } catch {
    return undefined;
  }
  try {
    const { attempt, time, exit } = JSON.parse(text) as Partial<BootRecord>;
    return { attempt: Number.isInteger(attempt) && attempt! > 0 ? attempt! : 1, ...typeof time === "number" ? { time } : {}, ...typeof exit === "number" ? { exit } : {} };
  } catch {
    // An older executable's bare marker is empty, as is one whose process was killed while writing it.
    return { attempt: 1 };
  }
}

/**
 * Why a pack must be rejected, judged by the markers of processes that started it and are gone, and
 * how many of its start attempts died unexplained since its last confirmed start. Processes killed
 * together share an attempt; markers of running processes count for nothing. `stale`: the markers
 * this start's confirmation removes, those judged here; a process that is gone only later stays
 * for the next launch to count.
 */
function startFailure(markers: readonly BootMarker[]): { reason?: string; failed: number; stale: string[] } {
  let failed = 0;
  const stale: string[] = [];
  const now = Date.now();
  for (const marker of markers) {
    const live = running(marker.pid);
    const record = readRecord(marker.path);
    if (!record) continue;
    if (live) {
      // A process that started CONFIRM_MS ago would have confirmed by now: its pid went to another
      // program, and its marker must not outlive this start's confirmation to count later.
      if (record.time !== undefined && record.time + CONFIRM_MS < now) stale.push(marker.path);
      continue;
    }
    if (record.exit !== undefined) return { reason: `it exited with code ${record.exit} while starting`, failed, stale };
    failed = Math.max(failed, record.attempt);
    stale.push(marker.path);
  }
  return { failed, stale };
}

/** The message and stack of `error` (QuickJS stacks leave the message out). */
function describe(error: unknown): string {
  if (!(error instanceof Error)) return String(error);
  return error.stack?.includes(error.message) ? error.stack : `${error.message}\n${error.stack ?? ""}`;
}

function sizeOf(path: string): number | undefined {
  try { return statSync(path).size; } catch { return undefined; }
}

export function openPackFile(path: string): { read: PackReader; size: number; close(): void } {
  const size = statSync(path).size;
  const fd = openSync(path, "r");
  return {
    size,
    read(offset, length) {
      const bytes = new Uint8Array(length);
      for (let done = 0; done < length;) {
        const count = readSync(fd, bytes, done, length - done, offset + done);
        if (!count) throw new Error(`App pack is truncated: ${path}`);
        done += count;
      }
      return bytes;
    },
    close: () => closeSync(fd),
  };
}

/** Why `header` cannot run in this executable, or undefined when it can. */
export function packMismatch(header: PackHeader, host: Omit<PackHostConfig, "contentKey" | "publicKey">): string | undefined {
  if (header.name !== host.name) return `it belongs to ${header.name}, not ${host.name}`;
  if (header.runtime !== host.runtime || header.platform !== host.platform) {
    return `it targets ${header.runtime} on ${header.platform}, this executable is ${host.runtime} on ${host.platform}`;
  }
  if (!packCompatible(header.requires, host.compat, host.features)) {
    return "it needs a newer executable (another Tarve version, native features or plugin libraries)";
  }
  return undefined;
}

interface PreparedPack {
  header: PackHeader;
  code: string;
  assets: Record<string, string>;
}

/** Verifies the pack, decrypts its code and puts its assets in the shared asset cache. */
async function prepare(path: string, version: string, config: PackHostConfig): Promise<PreparedPack> {
  const file = openPackFile(path);
  try {
    const pack = await openPack(file.read, file.size, await importPackPublicKey(config.publicKey));
    const { header } = pack;
    if (header.version !== version) throw new Error(`it holds version ${header.version}`);
    const mismatch = packMismatch(header, config);
    if (mismatch) throw new Error(mismatch);
    const key = await importPackContentKey(config.contentKey);
    const code = new TextDecoder().decode(await readPackFile(pack, file.read, key, header.entry));
    const assets: Record<string, string> = {};
    for (const [name, entry] of Object.entries(header.files)) {
      if (name === header.entry) continue;
      const directory = join(assetCacheRoot(), entry.sha256);
      const target = join(directory, basename(name));
      if (sizeOf(target) !== entry.length) {
        const bytes = await readPackFile(pack, file.read, key, name);
        mkdirSync(directory, { recursive: true, mode: 0o700 });
        const temporary = `${target}.${crypto.randomUUID()}.tmp`;
        writeFileDurably(temporary, bytes);
        try {
          renameSync(temporary, target);
        } catch (error) {
          remove(temporary);
          if (sizeOf(target) !== entry.length) throw error;
        }
      }
      assets[name] = target;
    }
    return { header, code, assets };
  } finally {
    file.close();
  }
}

function restart(): never {
  spawn(process.execPath, process.argv.slice(2), { detached: true, stdio: "ignore" }).unref();
  return process.exit(1);
}

/**
 * Runs the newest installed pack this executable can run and resolves true, or resolves false
 * so the executable runs the app it embeds. A pack is verified on every launch: its signature,
 * the hash of each file it reads, its version (newer than the embedded app) and its fit with
 * this executable. One that throws while starting is marked bad at once and the app restarts on the
 * pack before it or the embedded app; one whose process exits with a non-zero code before its start
 * is confirmed is marked bad on the next launch, as is one whose start attempts died unexplained
 * (killed, power loss, native crash) twice in a row. Every process has its own boot marker, so
 * processes starting together (a double click, an installer's `--quit`, one per monitor) never
 * count as each other's failure, and a clean exit (code 0) settles only its own process.
 */
export async function bootPack(config: PackHostConfig, bindings: PackHostBindings): Promise<boolean> {
  const { contentKey: _, ...published } = config;
  const directory = packDirectory(config);
  const host: PackHost = { ...published, directory };
  (globalThis as Record<symbol, PackHost>)[HOST] = host;
  const names = process.env.TARVE_PACKS === "0" ? undefined : list(directory);
  if (!names) return false;
  const versions = packVersions(names);
  const markers = bootMarkers(directory, names);
  for (const [version, orphans] of markers) {
    // Written by a process whose pack was rejected or removed while it ran.
    if (!versions.includes(version)) for (const orphan of orphans) remove(orphan.path);
  }
  for (const version of versions) {
    const path = packFile(directory, version);
    const starts = markers.get(version) ?? [];
    if (compareVersions(version, config.version) <= 0 || names.includes(`${version}.bad`)) {
      discard(directory, version, starts);
      continue;
    }
    const { reason, failed, stale } = startFailure(starts);
    if (reason || failed >= UNEXPLAINED_ATTEMPTS) {
      reject(directory, version, reason ?? "it stopped while starting");
      continue;
    }
    let prepared: PreparedPack;
    try {
      prepared = await prepare(path, version, config);
    } catch (error) {
      console.error(`Tarve: app pack ${version} skipped: ${error instanceof Error ? error.message : String(error)}`);
      discard(directory, version, starts);
      continue;
    }
    const attempt = failed + 1;
    const started = Date.now();
    const boot = packMarker(directory, version, "boot", process.pid);
    writeFileSync(boot, JSON.stringify({ attempt, time: started } satisfies BootRecord));
    host.active = version;
    let settled = false;
    const confirm = () => {
      if (settled) return;
      settled = true;
      process.off("exit", exited);
      remove(boot);
      for (const path of stale) remove(path);
      const now = list(directory) ?? [];
      // Another process rejected it meanwhile: the packs before it are what the app falls back to.
      if (!now.includes(`${version}${PACK_EXTENSION}`) || now.includes(`${version}.bad`)) return;
      const current = bootMarkers(directory, now);
      for (const older of packVersions(now)) {
        if (compareVersions(older, version) < 0) discard(directory, older, current.get(older) ?? []);
      }
    };
    const exited = (code?: number) => {
      if (settled) return;
      settled = true;
      const status = Number(code ?? process.exitCode ?? 0);
      if (status === 0) remove(boot);
      else try { writeFileSync(boot, JSON.stringify({ attempt, time: started, exit: status } satisfies BootRecord)); } catch {}
    };
    process.once("exit", exited);
    const timer = setTimeout(confirm, CONFIRM_MS) as { unref?(): void };
    timer.unref?.();
    const globals = globalThis as { __tarveAssets?: Record<string, string> };
    globals.__tarveAssets = { ...globals.__tarveAssets, ...prepared.assets };
    const run = new AsyncFunction("__tarvePackHost", `"use strict";${prepared.code}\n//# sourceURL=tarve-pack:///${encodeURIComponent(config.name)}/${version}/${prepared.header.entry}`);
    try {
      await run({ ...bindings, meta: { url: bindings.url, dirname: bindings.dirname, main: true } });
    } catch (error) {
      if (settled) throw error;
      settled = true;
      reject(directory, version, describe(error));
      restart();
    }
    confirm();
    return true;
  }
  return false;
}
