// What the Windows installer does once the user has chosen: files, shortcuts, registry entries
// (the Apps & features entry, Run, deep links and file types), the app's hooks, and the reverse
// on uninstall. Pure node: modules and an injectable `SetupSystem` (registry, processes,
// environment), so the steps are testable in a temporary folder on any OS.
import { spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { gunzipSync } from "node:zlib";
import { fileTypeProgId, fileTypeRegistryCommands, fileTypeUnregistryCommands, protocolRegistryCommands, protocolUnregistryCommands, quote, removeFileTypeDefault } from "../src/associations";
import { createShellLink } from "../src/shell-link";
import { writeWithoutOverlay } from "../src/exe-overlay";
import { SETUP_STATE_NAME, UNINSTALLER_NAME, UNINSTALL_ROOT, installSizeKb, readRegistryKey, readSetupState, writeSetupState, type SetupState } from "../src/install-record";

export { SETUP_STATE_NAME, UNINSTALLER_NAME, readSetupState, type SetupState };
import { installFolderName, type SetupManifest } from "./manifest";
import type { SetupStringKey } from "./strings";

/** What the user picked (or the command line set). */
export interface SetupChoices {
  directory: string;
  language: string;
  desktopShortcut: boolean;
  startup: boolean;
  launch: boolean;
  custom: Record<string, boolean>;
}

/** The outside world of an install: environment, registry and processes. */
export interface SetupSystem {
  env: Readonly<Record<string, string | undefined>>;
  /** This installer's own executable (copied as the uninstaller). */
  self: string;
  /** `reg.exe` with these arguments; status and output. */
  reg(args: readonly string[]): { status: number | null; output: string };
  /** `reg add` argument lists, and `reg delete` ones of whole keys, applied by one `reg import`; its status and output. */
  regImport(commands: readonly (readonly string[])[]): { status: number | null; output: string };
  /** Runs `executable` with `args` and waits for its exit code. */
  run(executable: string, args: readonly string[], options?: { cwd?: string }): Promise<number | null>;
  /** Starts `executable` with `args` and lets it live on after the installer. */
  launch(executable: string, args: readonly string[], options?: { cwd?: string }): void;
  /** Deletes the jump list of the AppUserModelID `appId` (`ICustomDestinationList::DeleteList`). */
  deleteJumpList(appId: string): Promise<void>;
}

/** Where the installer reports progress: a step (a text key) and how far along (0–1). */
export type SetupProgress = (step: SetupStringKey, fraction: number) => void;

/** An error the wizard shows in the user's language. */
export class SetupError extends Error {
  constructor(readonly key: SetupStringKey, readonly params: Record<string, string | number> = {}, detail?: string) {
    super(detail ?? key);
    this.name = "SetupError";
  }
}

const RUN_KEY = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/** Where Task Manager and Settings record a Run value the user turned on or off. */
const STARTUP_APPROVED_KEY = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const SHELL_FOLDERS = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders";

/** `text` as UTF-16LE bytes. */
function utf16le(text: string): Uint8Array {
  const bytes = new Uint8Array(text.length * 2);
  for (let index = 0; index < text.length; index++) {
    const unit = text.charCodeAt(index);
    bytes[index * 2] = unit & 0xff;
    bytes[index * 2 + 1] = unit >> 8;
  }
  return bytes;
}

const REGISTRY_ROOTS: Record<string, string> = { HKCU: "HKEY_CURRENT_USER", HKLM: "HKEY_LOCAL_MACHINE", HKCR: "HKEY_CLASSES_ROOT", HKU: "HKEY_USERS", HKCC: "HKEY_CURRENT_CONFIG" };

/** `text` and its terminating NUL as a `.reg` file's `hex(n):` bytes. */
function registryHex(text: string): string {
  return Array.from(utf16le(`${text}\0`), byte => byte.toString(16).padStart(2, "0")).join(",");
}

function registryQuoted(text: string): string {
  return `"${text.replace(/[\\"]/g, "\\$&")}"`;
}

function registryData(type: string, data: string): string {
  switch (type.toUpperCase()) {
    // A quoted string cannot hold a line break.
    case "REG_SZ": return /[\r\n\0]/.test(data) ? `hex(1):${registryHex(data)}` : registryQuoted(data);
    case "REG_EXPAND_SZ": return `hex(2):${registryHex(data)}`;
    case "REG_DWORD": {
      const value = Number(data);
      if (!Number.isInteger(value) || value < 0 || value > 0xffffffff) throw new Error(`REG_DWORD ${JSON.stringify(data)} is not a 32-bit number`);
      return `dword:${value.toString(16).padStart(8, "0")}`;
    }
    case "REG_NONE": if (data === "") return "hex(0):";
  }
  throw new Error(`reg add /t ${type} /d ${JSON.stringify(data)} has no .reg form here`);
}

/**
 * The `.reg` file `reg import` applies for `reg add` argument lists and `reg delete` ones of whole
 * keys (`["add", key, "/v", name, "/t", type, "/d", data, "/f"]`, `["delete", key, "/f"]`).
 */
export function registryFile(commands: readonly (readonly string[])[]): string {
  const lines = ["Windows Registry Editor Version 5.00"];
  for (const command of commands) {
    const [verb, key = "", ...rest] = command;
    const root = key.split("\\", 1)[0]!;
    const path = (REGISTRY_ROOTS[root.toUpperCase()] ?? root) + key.slice(root.length);
    let name: string | null | undefined;
    let type = "REG_SZ";
    let data = "";
    for (let index = 0; index < rest.length; index++) {
      const flag = rest[index];
      if (flag === "/ve") name = null;
      else if (flag === "/v" && index + 1 < rest.length) name = rest[++index];
      else if (flag === "/t" && index + 1 < rest.length) type = rest[++index]!;
      else if (flag === "/d" && index + 1 < rest.length) data = rest[++index]!;
      else if (flag !== "/f") throw new Error(`reg ${command.join(" ")} has no .reg form`);
    }
    if (verb === "delete" && name === undefined) lines.push("", `[-${path}]`);
    else if (verb === "add") lines.push("", `[${path}]`, ...(name === undefined ? [] : [`${name === null ? "@" : registryQuoted(name)}=${registryData(type, data)}`]));
    else throw new Error(`reg ${command.join(" ")} has no .reg form`);
  }
  return lines.join("\r\n") + "\r\n";
}

/** The registry and processes of the machine the installer runs on. */
export function defaultSystem(): SetupSystem {
  const reg = (args: readonly string[]) => {
    const result = spawnSync("reg.exe", args as string[], { encoding: "utf8", windowsHide: true });
    if (result.error) throw result.error;
    return { status: result.status, output: `${result.stdout ?? ""}${result.stderr ?? ""}` };
  };
  return {
    env: process.env,
    self: process.execPath,
    reg,
    regImport(commands) {
      const directory = mkdtempSync(join(tmpdir(), "tarve-setup-reg-"));
      try {
        const file = join(directory, "setup.reg");
        // What regedit writes and reg import reads: UTF-16LE after a byte order mark.
        writeFileSync(file, utf16le(`\ufeff${registryFile(commands)}`));
        return reg(["import", file]);
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    },
    run(executable, args, options) {
      return new Promise((resolveExit, reject) => {
        const child = spawn(executable, args as string[], { cwd: options?.cwd, stdio: "ignore", windowsHide: true });
        child.once("error", reject);
        child.once("exit", code => resolveExit(code));
      });
    },
    launch(executable, args, options) {
      spawn(executable, args as string[], { cwd: options?.cwd, detached: true, stdio: "ignore" }).unref();
    },
    deleteJumpList(appId) {
      // COM from a script: Windows PowerShell compiles the interface's declaration (the
      // methods before DeleteList only hold their vtable slots).
      const script = [
        "$ErrorActionPreference = 'Stop'",
        `Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; [ComImport, Guid("6332DEBF-87B5-4670-90C0-5E57B408A49E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] public interface ICustomDestinationList { void SetAppID(IntPtr a); void BeginList(IntPtr a, IntPtr b, IntPtr c); void AppendCategory(IntPtr a, IntPtr b); void AppendKnownCategory(int a); void AddUserTasks(IntPtr a); void CommitList(); void GetRemovedDestinations(IntPtr a, IntPtr b); void DeleteList([MarshalAs(UnmanagedType.LPWStr)] string appId); void AbortList(); } public static class JumpList { public static void Delete(string appId) { ((ICustomDestinationList)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("77F10CF0-3DB5-4966-B520-B7C54FD35ED6")))).DeleteList(appId); } }'`,
        `[JumpList]::Delete('${appId.replaceAll("'", "''")}')`,
      ].join("; ");
      return new Promise((resolveDeleted, reject) => {
        const child = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")], { stdio: "ignore", windowsHide: true });
        child.once("error", reject);
        child.once("exit", code => code === 0 ? resolveDeleted() : reject(new Error(`deleting the jump list failed: powershell exited with ${code}`)));
      });
    },
  };
}

/**
 * What the app wrote about itself while it ran, under its AppUserModelID (its jump list aside):
 * its notification activator (the COM class `CustomActivator` names, which starts the app for a
 * click on a notification after it exited) with the rest of `HKCU\Software\Classes\AppUserModelId\<id>`.
 */
function removeShellRecords(system: SetupSystem, appId: string): void {
  const key = `HKCU\\Software\\Classes\\AppUserModelId\\${appId}`;
  const query = system.reg(["query", key, "/v", "CustomActivator"]);
  const activator = query.status === 0 ? /CustomActivator\s+REG_SZ\s+(\{[0-9A-Fa-f-]{36}\})/.exec(query.output)?.[1] : undefined;
  if (activator) regDelete(system, `HKCU\\Software\\Classes\\CLSID\\${activator}`);
  regDelete(system, key);
}

function expandEnvironment(value: string, env: SetupSystem["env"]): string {
  return value.replace(/%([^%]+)%/g, (match, name: string) => env[name] ?? env[name.toUpperCase()] ?? match);
}

/** `%LOCALAPPDATA%\Programs\<folder>`: where per-user apps go (what Inno Setup and Squirrel use too). */
export function defaultDirectory(manifest: Pick<SetupManifest, "directory">, env: SetupSystem["env"]): string {
  const local = env.LOCALAPPDATA ?? (env.USERPROFILE ? join(env.USERPROFILE, "AppData", "Local") : undefined);
  if (!local) throw new SetupError("failedText", {}, "LOCALAPPDATA is not set");
  return join(local, "Programs", installFolderName(manifest.directory));
}

/** Folders under %LOCALAPPDATA% whose `packs` hold the app's packs (pack-host.ts names them after the app id, else the name). */
export function packFolders(manifest: Pick<SetupManifest, "appId" | "name">, system: SetupSystem): string[] {
  const local = system.env.LOCALAPPDATA ?? (system.env.USERPROFILE ? join(system.env.USERPROFILE, "AppData", "Local") : undefined);
  if (!local) return [];
  const safe = (id: string) => id.replace(/[<>:"/\\|?*\x00-\x1f]/g, "_");
  return [...new Set([safe(manifest.appId), safe(manifest.name)])].map(id => join(local, id));
}

/** Whether the user can write into `directory` (or the nearest folder above it that exists): tried, since Windows ACLs decide. */
export function directoryWritable(directory: string): boolean {
  let existing = resolve(directory);
  while (!existsSync(existing)) {
    const parent = dirname(existing);
    if (parent === existing) return false;
    existing = parent;
  }
  try {
    rmSync(mkdtempSync(join(existing, ".tarve-setup-")), { recursive: true, force: true });
    return true;
  } catch {
    return false;
  }
}

/** The text key of what is wrong with an install folder, or undefined when it will do. */
export function directoryProblem(directory: string): SetupStringKey | undefined {
  const trimmed = directory.trim();
  if (!/^[A-Za-z]:\\/.test(trimmed) || /[<>"|?*\u0000-\u001f]/.test(trimmed.slice(2))) return "directoryInvalid";
  if (/^[A-Za-z]:\\?$/.test(trimmed)) return "directoryInvalid";
  return undefined;
}

/** The desktop folder as Windows has it (OneDrive may redirect it); `%USERPROFILE%\Desktop` without an answer. */
export function desktopFolder(system: SetupSystem): string | undefined {
  try {
    const desktop = readRegistryKey(SHELL_FOLDERS, args => system.reg(args))?.get("Desktop");
    if (desktop) return expandEnvironment(desktop, system.env);
  } catch { /* no registry (tests, other OSes): fall through */ }
  return system.env.USERPROFILE ? join(system.env.USERPROFILE, "Desktop") : undefined;
}

export function startMenuFolder(system: SetupSystem): string {
  const appData = system.env.APPDATA ?? (system.env.USERPROFILE ? join(system.env.USERPROFILE, "AppData", "Roaming") : undefined);
  if (!appData) throw new SetupError("failedText", {}, "APPDATA is not set");
  return join(appData, "Microsoft", "Windows", "Start Menu", "Programs");
}

/** The files and keys of an installed app. */
export function setupPaths(manifest: SetupManifest, directory: string, system: SetupSystem) {
  const shortcut = `${installFolderName(manifest.shortcutName)}.lnk`;
  const desktop = desktopFolder(system);
  return {
    directory,
    executable: join(directory, manifest.executable),
    uninstaller: join(directory, UNINSTALLER_NAME),
    state: join(directory, SETUP_STATE_NAME),
    startMenuShortcut: join(startMenuFolder(system), shortcut),
    desktopShortcut: desktop ? join(desktop, shortcut) : undefined,
    uninstallKey: `${UNINSTALL_ROOT}\\${manifest.appId}`,
  };
}

/**
 * The choices the wizard starts from: the manifest's defaults and the default folder, or over an
 * install already there its folder and the choices its setup recorded.
 */
export function defaultChoices(manifest: SetupManifest, system: SetupSystem, language: string, installed?: InstalledApp): SetupChoices {
  const recorded = installed?.state;
  return {
    directory: installed?.directory ?? defaultDirectory(manifest, system.env),
    language,
    desktopShortcut: manifest.options.desktopShortcut.enabled && (recorded?.desktopShortcut ?? manifest.options.desktopShortcut.default),
    startup: manifest.options.startup.enabled && (recorded ? recorded.startup : manifest.options.startup.default),
    launch: manifest.options.launch.enabled && manifest.options.launch.default,
    custom: Object.fromEntries(manifest.options.custom.map(option => [option.id, recorded?.custom[option.id] ?? option.default])),
  };
}

/** The app as an earlier setup installed it: its folder, the version there when known, and the setup's record. */
export interface InstalledApp {
  directory: string;
  version?: string;
  state?: SetupState;
}

/**
 * The install of this app already on the computer, which this setup updates: the folder its Apps &
 * features entry names, else the default folder, when the app (or a record of this setup) is there.
 */
export function installedApp(manifest: SetupManifest, system: SetupSystem): InstalledApp | undefined {
  let entry: Map<string, string> | undefined;
  try { entry = readRegistryKey(`${UNINSTALL_ROOT}\\${manifest.appId}`, args => system.reg(args)); } catch { /* no registry: the default folder below */ }
  const location = entry?.get("InstallLocation");
  const folders = location ? [{ directory: resolve(location), version: entry!.get("DisplayVersion") }] : [];
  try { folders.push({ directory: defaultDirectory(manifest, system.env), version: undefined }); } catch { /* no LOCALAPPDATA */ }
  for (const folder of folders) {
    const state = readSetupState(folder.directory);
    if (!existsSync(join(folder.directory, manifest.executable)) && state?.appId !== manifest.appId) continue;
    const version = state?.version || folder.version;
    return { directory: folder.directory, ...(version ? { version } : {}), ...(state ? { state } : {}) };
  }
  return undefined;
}

/** -1, 0 or 1 as version `a` is older than, the same as or newer than `b`: dotted numbers in order, a pre-release (`-beta.2`) before its release. */
export function compareVersions(a: string, b: string): number {
  const split = (version: string) => {
    const plain = version.trim().replace(/^v/i, "").replace(/\+.*$/s, "");
    const dash = plain.indexOf("-");
    return { core: (dash < 0 ? plain : plain.slice(0, dash)).split("."), pre: dash < 0 ? undefined : plain.slice(dash + 1).split(".") };
  };
  const identifier = (x: string, y: string) => {
    const numeric = /^\d+$/.test(x);
    if (numeric !== /^\d+$/.test(y)) return numeric ? -1 : 1;
    if (numeric) return Math.sign(Number(x) - Number(y));
    return x < y ? -1 : x > y ? 1 : 0;
  };
  const left = split(a);
  const right = split(b);
  for (let index = 0; index < Math.max(left.core.length, right.core.length); index++) {
    const order = identifier(left.core[index] ?? "0", right.core[index] ?? "0");
    if (order) return order;
  }
  if (!left.pre || !right.pre) return left.pre ? -1 : right.pre ? 1 : 0;
  for (let index = 0; index < Math.max(left.pre.length, right.pre.length); index++) {
    if (left.pre[index] === undefined) return -1;
    if (right.pre[index] === undefined) return 1;
    const order = identifier(left.pre[index]!, right.pre[index]!);
    if (order) return order;
  }
  return 0;
}

/** The installer's command line: `/S` or `--silent`, `--dir=`, `--lang=`, `--no-<option>` / `--<option>`, `--uninstall`. */
export interface SetupArgs {
  mode: "install" | "uninstall";
  silent: boolean;
  directory?: string;
  language?: string;
  desktopShortcut?: boolean;
  startup?: boolean;
  launch?: boolean;
  custom: Record<string, boolean>;
}

export function parseSetupArgs(argv: readonly string[]): SetupArgs {
  const args: SetupArgs = { mode: "install", silent: false, custom: {} };
  for (const arg of argv) {
    if (arg === "/S" || arg === "/s" || arg === "--silent" || arg === "/SILENT" || arg === "/VERYSILENT") args.silent = true;
    else if (arg === "--uninstall") args.mode = "uninstall";
    else if (arg.startsWith("--dir=")) args.directory = arg.slice("--dir=".length).replace(/^"|"$/g, "");
    else if (arg.startsWith("/D=")) args.directory = arg.slice(3).replace(/^"|"$/g, "");
    else if (arg.startsWith("--lang=")) args.language = arg.slice("--lang=".length);
    else if (arg === "--desktop-shortcut" || arg === "--no-desktop-shortcut") args.desktopShortcut = !arg.startsWith("--no-");
    else if (arg === "--startup" || arg === "--no-startup") args.startup = !arg.startsWith("--no-");
    else if (arg === "--launch" || arg === "--no-launch") args.launch = !arg.startsWith("--no-");
    else if (/^--(no-)?option=/.test(arg)) args.custom[arg.replace(/^--(no-)?option=/, "")] = !arg.startsWith("--no-");
  }
  return args;
}

/** The choices with the command line applied on top. */
export function applyArgs(choices: SetupChoices, args: SetupArgs): SetupChoices {
  return {
    ...choices,
    ...(args.directory ? { directory: resolve(args.directory) } : {}),
    ...(args.language ? { language: args.language } : {}),
    ...(args.desktopShortcut !== undefined ? { desktopShortcut: args.desktopShortcut } : {}),
    ...(args.startup !== undefined ? { startup: args.startup } : {}),
    ...(args.launch !== undefined ? { launch: args.launch } : {}),
    custom: { ...choices.custom, ...args.custom },
  };
}

function regAddArgs(key: string, name: string, value: string, type = "REG_SZ"): string[] {
  return ["add", key, "/v", name, "/t", type, "/d", value, "/f"];
}

function regImport(system: SetupSystem, commands: readonly (readonly string[])[]): void {
  const result = system.regImport(commands);
  if (result.status !== 0) throw new SetupError("failedText", {}, `reg import failed: ${result.output.trim()}`);
}

function regDelete(system: SetupSystem, key: string, name?: string): void {
  // A missing key or value is fine: reg.exe says so with status 1.
  system.reg(["delete", key, ...(name === undefined ? [] : ["/v", name]), "/f"]);
}

/** Runs each argument list; one that fails (a key or value already gone) leaves the rest to run. */
function regRun(system: SetupSystem, commands: readonly (readonly string[])[]): void {
  for (const args of commands) system.reg(args);
}

async function runHooks(system: SetupSystem, executable: string, commands: readonly (readonly string[])[] | undefined, failure: SetupStringKey): Promise<void> {
  for (const args of commands ?? []) await runHook(system, executable, args, failure);
}

async function runHook(system: SetupSystem, executable: string, args: readonly string[] | undefined, failure: SetupStringKey): Promise<void> {
  if (!args) return;
  let code: number | null;
  try {
    code = await system.run(executable, args, { cwd: dirname(executable) });
  } catch (error) {
    throw new SetupError(failure, { code: -1 }, `${basename(executable)} ${args.join(" ")}: ${(error as Error).message}`);
  }
  if (code !== 0) throw new SetupError(failure, { code: code ?? -1 }, `${basename(executable)} ${args.join(" ")} exited with ${code}`);
}

function dateStamp(now = new Date()): string {
  return `${now.getFullYear()}${String(now.getMonth() + 1).padStart(2, "0")}${String(now.getDate()).padStart(2, "0")}`;
}

/** Replaces `path` with `bytes`: a running executable there is renamed to `.old` first (Windows lets a running file be renamed, not overwritten). */
function replaceFile(path: string, from: string): void {
  const old = `${path}.old`;
  try {
    copyFileSync(from, path);
    return;
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (!existsSync(path) || !(code === "EBUSY" || code === "EPERM" || code === "EACCES" || code === "ETXTBSY")) throw error;
  }
  rmSync(old, { force: true });
  renameSync(path, old);
  try {
    copyFileSync(from, path);
  } catch (error) {
    renameSync(old, path);
    throw error;
  }
  try { rmSync(old, { force: true }); } catch { /* still running: the uninstaller removes it */ }
}

export interface InstallResult {
  directory: string;
  executable: string;
}

/** The app's files in its install folder: the executable, the files beside it and the `.old` copy of each a running app kept. */
export function appFileNames(manifest: Pick<SetupManifest, "executable" | "files">): string[] {
  return [manifest.executable, ...manifest.files.map(file => file.name)].flatMap(name => [name, `${name}.old`]);
}

/**
 * Installs the app: the payload (the gzipped executable, then the files beside it) goes to the
 * chosen folder with the uninstaller beside it, then shortcuts, the Apps & features entry,
 * startup, deep links and file types, the hooks and the chosen options' commands.
 */
export async function install(manifest: SetupManifest, payload: string, choices: SetupChoices, system: SetupSystem, progress: SetupProgress = () => {}): Promise<InstallResult> {
  const problem = directoryProblem(choices.directory) ?? (directoryWritable(choices.directory) ? undefined : "directoryNotWritable");
  if (problem) throw new SetupError(problem);
  const directory = resolve(choices.directory);
  const paths = setupPaths(manifest, directory, system);
  progress("stepPrepare", 0.02);
  const staging = mkdtempSync(join(tmpdir(), "tarve-setup-"));
  try {
    const fresh = join(staging, manifest.executable);
    const data = gunzipSync(readFileSync(payload));
    let offset = data.length - manifest.files.reduce((total, file) => total + file.size, 0);
    writeFileSync(fresh, data.subarray(0, offset));
    for (const file of manifest.files) writeFileSync(join(staging, file.name), data.subarray(offset, offset += file.size));
    progress("stepStop", 0.15);
    await runHooks(system, fresh, manifest.hooks.beforeInstall, "stopFailed");
    progress("stepCopy", 0.3);
    mkdirSync(directory, { recursive: true });
    for (const name of manifest.previous.files) rmSync(join(directory, name), { force: true });
    for (const file of manifest.files) replaceFile(join(directory, file.name), join(staging, file.name));
    replaceFile(paths.executable, fresh);
    if (resolve(system.self) !== resolve(paths.uninstaller)) {
      // The uninstaller is this installer without the app it carries (its overlay).
      const wizard = join(staging, UNINSTALLER_NAME);
      replaceFile(paths.uninstaller, writeWithoutOverlay(system.self, wizard) ? wizard : system.self);
    }
    writeSetupState(directory, { appId: manifest.appId, version: manifest.version, language: choices.language, startup: choices.startup, custom: choices.custom, desktopShortcut: choices.desktopShortcut });
    progress("stepShortcuts", 0.6);
    const link = createShellLink({
      target: paths.executable, workingDirectory: directory, description: manifest.description ?? manifest.name,
      icon: paths.executable, iconIndex: 0, appUserModelId: manifest.appId,
    });
    mkdirSync(dirname(paths.startMenuShortcut), { recursive: true });
    for (const name of manifest.previous.shortcuts) rmSync(join(dirname(paths.startMenuShortcut), name), { force: true });
    writeFileSync(paths.startMenuShortcut, link);
    if (choices.desktopShortcut && paths.desktopShortcut) {
      mkdirSync(dirname(paths.desktopShortcut), { recursive: true });
      writeFileSync(paths.desktopShortcut, link);
    } else if (paths.desktopShortcut) {
      rmSync(paths.desktopShortcut, { force: true });
    }
    progress("stepRegistry", 0.7);
    for (const key of manifest.previous.uninstallKeys) {
      regDelete(system, `${UNINSTALL_ROOT}\\${key}`);
      regDelete(system, `HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${key}`);
    }
    const uninstall = `${quote(paths.uninstaller)} --uninstall`;
    const entry = (name: string, value: string, type = "REG_SZ") => regAddArgs(paths.uninstallKey, name, value, type);
    const command = [paths.executable];
    const runEntry = manifest.options.startup.enabled && !manifest.options.startup.command;
    // One reg.exe for every value: starting one per value took most of the install.
    regImport(system, [
      entry("DisplayName", manifest.name),
      entry("DisplayVersion", manifest.version),
      entry("DisplayIcon", `${paths.executable},0`),
      entry("InstallLocation", directory),
      entry("InstallDate", dateStamp()),
      entry("UninstallString", uninstall),
      entry("QuietUninstallString", `${uninstall} --silent`),
      entry("NoModify", "1", "REG_DWORD"),
      entry("NoRepair", "1", "REG_DWORD"),
      entry("EstimatedSize", String(installSizeKb(directory, paths.executable, manifest.files.map(file => file.name))), "REG_DWORD"),
      ...(manifest.publisher ? [entry("Publisher", manifest.publisher)] : []),
      ...(manifest.homepage ? [entry("URLInfoAbout", manifest.homepage)] : []),
      ...manifest.protocols.flatMap(scheme => protocolRegistryCommands(scheme, { name: manifest.name, command, icon: `${paths.executable},0` })),
      ...manifest.fileTypes.flatMap(type => fileTypeRegistryCommands({ ...type, icon: type.icon ?? `${paths.executable},0` }, { progId: fileTypeProgId(manifest.appId, type.ext), command })),
      ...(runEntry && choices.startup ? [regAddArgs(RUN_KEY, manifest.appId, [quote(paths.executable), ...manifest.options.startup.args.map(quote)].join(" "))] : []),
    ]);
    if (runEntry && !choices.startup) regDelete(system, RUN_KEY, manifest.appId);
    progress("stepHooks", 0.85);
    await runHooks(system, paths.executable, manifest.hooks.afterInstall, "hookFailed");
    if (manifest.options.startup.enabled && manifest.options.startup.command) {
      await runHook(system, paths.executable, choices.startup ? manifest.options.startup.command : manifest.options.startup.undo, "hookFailed");
    }
    for (const option of manifest.options.custom) {
      await runHook(system, paths.executable, choices.custom[option.id] ? option.command : undefined, "hookFailed");
    }
    progress("stepHooks", 1);
    return { directory, executable: paths.executable };
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}

/** The install folder of the app this uninstaller sits in (the uninstaller's own folder), when it is one. */
export function installedDirectory(manifest: SetupManifest, system: SetupSystem): string | undefined {
  const directory = dirname(resolve(system.self));
  return basename(system.self).toLowerCase() === UNINSTALLER_NAME.toLowerCase() && existsSync(join(directory, manifest.executable)) ? directory : undefined;
}

/**
 * Removes the app: the before-uninstall hook and the options' undo commands, then startup,
 * deep links, file types, the Apps & features entry, the app's jump list and notification
 * activator, shortcuts and files. The folder goes when nothing else is in it.
 */
export async function uninstall(manifest: SetupManifest, directory: string, system: SetupSystem, progress: SetupProgress = () => {}): Promise<void> {
  const paths = setupPaths(manifest, resolve(directory), system);
  const state = readSetupState(paths.directory);
  progress("stepStop", 0.1);
  if (existsSync(paths.executable)) {
    await runHooks(system, paths.executable, manifest.hooks.beforeUninstall, "stopFailed");
    if (manifest.options.startup.enabled && manifest.options.startup.command && state?.startup) await runHook(system, paths.executable, manifest.options.startup.undo, "hookFailed");
    for (const option of manifest.options.custom) await runHook(system, paths.executable, state?.custom[option.id] ? option.undo : undefined, "hookFailed");
  }
  progress("stepRegistry", 0.4);
  // The jump list is the shell's cache of links into the removed app: removing it is best effort,
  // and the PowerShell that does it is slow to start, so it runs while the rest goes. txiki.js
  // resumes a hidden child in a promise continuation: the yield lets it start before the steps
  // below hold this thread.
  const jumpList = system.deleteJumpList(manifest.appId).catch(() => { /* no jump list, or COM unavailable */ });
  await new Promise(resolve => setTimeout(resolve, 0));
  regDelete(system, RUN_KEY, manifest.appId);
  regDelete(system, STARTUP_APPROVED_KEY, manifest.appId);
  for (const scheme of manifest.protocols) regRun(system, protocolUnregistryCommands(scheme));
  for (const type of manifest.fileTypes) {
    const progId = fileTypeProgId(manifest.appId, type.ext);
    regRun(system, fileTypeUnregistryCommands(type, progId));
    removeFileTypeDefault(type, progId, args => system.reg(args).output);
  }
  regDelete(system, paths.uninstallKey);
  removeShellRecords(system, manifest.appId);
  // The wizard's own window registered this identity (app.tsx, appIdentity).
  regDelete(system, `HKCU\\Software\\Classes\\AppUserModelId\\${manifest.appId}.Setup`);
  progress("stepShortcuts", 0.6);
  rmSync(paths.startMenuShortcut, { force: true });
  if (paths.desktopShortcut) rmSync(paths.desktopShortcut, { force: true });
  progress("stepCleanup", 0.8);
  for (const name of [...appFileNames(manifest), UNINSTALLER_NAME, SETUP_STATE_NAME, ...manifest.previous.files]) {
    rmSync(join(paths.directory, name), { force: true });
  }
  if (existsSync(paths.directory) && readdirSync(paths.directory).length === 0) rmSync(paths.directory, { recursive: true, force: true });
  // Downloaded app packs (incremental updates) are the app's code, not the user's data.
  for (const folder of packFolders(manifest, system)) {
    rmSync(join(folder, "packs"), { recursive: true, force: true });
    try { if (readdirSync(folder).length === 0) rmSync(folder, { recursive: true, force: true }); } catch { /* not there */ }
  }
  await jumpList;
  progress("stepCleanup", 1);
}

/**
 * An uninstaller cannot delete the folder it runs from: when this executable is the installed
 * `Uninstall.exe`, copy it to the temporary folder, start the copy with the same arguments and
 * `--dir=<install folder>`, and return true so the caller exits. Copies left by earlier
 * uninstalls (a copy cannot delete itself either) are swept first.
 */
export function relaunchUninstallerFromTemp(manifest: SetupManifest, args: readonly string[], system: SetupSystem): boolean {
  const directory = installedDirectory(manifest, system);
  if (!directory || args.some(arg => arg.startsWith("--dir="))) return false;
  sweepUninstallerCopies();
  const copy = join(mkdtempSync(join(tmpdir(), UNINSTALL_TEMP_PREFIX)), `${installFolderName(manifest.name)} Uninstall.exe`);
  copyFileSync(system.self, copy);
  system.launch(copy, [...args, `--dir=${directory}`], { cwd: tmpdir() });
  return true;
}


/** The command line, with `--uninstall` added when the installed Uninstall.exe is opened by hand: it carries no app, so it can only uninstall. */
export function effectiveSetupArgv(manifest: SetupManifest, argv: readonly string[], system: SetupSystem): string[] {
  return !argv.includes("--uninstall") && installedDirectory(manifest, system) ? [...argv, "--uninstall"] : [...argv];
}

const UNINSTALL_TEMP_PREFIX = "tarve-uninstall-";

/** Removes the temporary uninstaller copies of earlier runs (a running one refuses and stays). */
export function sweepUninstallerCopies(temporary = tmpdir()): void {
  let names: string[];
  try { names = readdirSync(temporary); } catch { return; }
  for (const name of names) {
    if (!name.startsWith(UNINSTALL_TEMP_PREFIX)) continue;
    try { rmSync(join(temporary, name), { recursive: true, force: true }); } catch { /* in use */ }
  }
}
/**
 * Opens the installed app when the launch option is on and checked: the installer's last step,
 * once it is done (the wizard closes itself right after).
 */
export function launchInstalled(manifest: SetupManifest, choices: SetupChoices, result: InstallResult, system: SetupSystem): boolean {
  if (!manifest.options.launch.enabled || !choices.launch) return false;
  system.launch(result.executable, manifest.options.launch.args, { cwd: result.directory });
  return true;
}

