// What the Windows installer (`tarve package --format setup`) leaves beside the app, and the
// Apps & features entry it registers, kept true when the app updates itself: an executable
// swap or an app pack changes the running version, so the entry's version and size follow it.
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

/** The id the setup registers an app under (the Apps & features key, the Run value) when its package.json names no `appId`. */
export function setupAppId(name: string): string {
  return name.replace(/[^A-Za-z0-9.]+/g, "").replace(/^[^A-Za-z]+/, "") || "TarveApp";
}

/** The installer's record in the install folder. */
export const SETUP_STATE_NAME = "tarve-setup.json";
export const UNINSTALLER_NAME = "Uninstall.exe";
export const UNINSTALL_ROOT = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

export interface SetupState {
  /** Registry key of the Apps & features entry (absent in records of early installers). */
  appId?: string;
  /** The version the entry shows. */
  version: string;
  language: string;
  startup: boolean;
  custom: Record<string, boolean>;
  /** Whether the desktop shortcut was chosen (absent in records of early installers). */
  desktopShortcut?: boolean;
}

/** What the installer recorded in `directory`; undefined when this setup did not install the app there. */
export function readSetupState(directory: string): SetupState | undefined {
  const path = join(directory, SETUP_STATE_NAME);
  if (!existsSync(path)) return undefined;
  try {
    const state = JSON.parse(readFileSync(path, "utf8")) as Partial<SetupState>;
    return {
      ...(typeof state.appId === "string" ? { appId: state.appId } : {}),
      version: state.version ?? "", language: state.language ?? "", startup: state.startup === true, custom: state.custom ?? {},
      ...(typeof state.desktopShortcut === "boolean" ? { desktopShortcut: state.desktopShortcut } : {}),
    };
  } catch {
    return undefined;
  }
}

export function writeSetupState(directory: string, state: SetupState): void {
  writeFileSync(join(directory, SETUP_STATE_NAME), JSON.stringify(state, null, 2) + "\n");
}

/** `reg.exe` with these arguments; injectable for tests. */
export type RegistryCommand = (args: readonly string[]) => { status: number | null; output: string };

const reg: RegistryCommand = args => {
  const result = spawnSync("reg.exe", args as string[], { encoding: "utf8", windowsHide: true });
  if (result.error) throw result.error;
  return { status: result.status, output: `${result.stdout ?? ""}${result.stderr ?? ""}` };
};

/** UTF-16LE bytes as text, without a byte order mark. */
function fromUtf16le(bytes: Uint8Array): string {
  let text = "";
  for (let index = 0; index + 1 < bytes.length; index += 2) text += String.fromCharCode(bytes[index]! | bytes[index + 1]! << 8);
  return text.replace(/^\ufeff/, "");
}

/**
 * The values of the first key of a `.reg` file as `reg export` writes it: each name ("" for the
 * default value) to its data as text (strings and expandable strings as written, DWORDs in decimal).
 */
export function registryExportValues(text: string): Map<string, string> {
  const values = new Map<string, string>();
  // A long hex value goes on over several lines, each but the last ending in a backslash.
  const lines = text.replace(/\\\r?\n[ \t]*/g, "").split(/\r?\n/);
  const start = lines.findIndex(line => line.startsWith("["));
  for (const line of start < 0 ? [] : lines.slice(start + 1)) {
    if (line.startsWith("[")) break;
    const value = /^(?:@|"((?:[^"\\]|\\.)*)")=(.*)$/.exec(line);
    if (!value) continue;
    const name = value[1] === undefined ? "" : value[1].replace(/\\(.)/g, "$1");
    const data = value[2]!;
    const quoted = /^"((?:[^"\\]|\\.)*)"$/.exec(data);
    const dword = /^dword:([0-9a-f]{8})$/i.exec(data);
    const strings = /^hex\([12]\):([0-9a-f,]*)$/i.exec(data);
    if (quoted) values.set(name, quoted[1]!.replace(/\\(.)/g, "$1"));
    else if (dword) values.set(name, String(Number.parseInt(dword[1]!, 16)));
    else if (strings) values.set(name, fromUtf16le(Uint8Array.from(strings[1]!.split(",").filter(Boolean), byte => Number.parseInt(byte, 16))).replace(/\0+$/, ""));
  }
  return values;
}

/**
 * The values of registry `key` (`registryExportValues`), undefined without the key. Read through
 * `reg export`, which writes UTF-16: `reg query` prints in the console's code page, which loses
 * every character outside it (a folder named "Área de Trabalho" or "José").
 */
export function readRegistryKey(key: string, registry: RegistryCommand = reg): Map<string, string> | undefined {
  const directory = mkdtempSync(join(tmpdir(), "tarve-reg-"));
  try {
    const file = join(directory, "key.reg");
    if (registry(["export", key, file, "/y"]).status !== 0) return undefined;
    return registryExportValues(fromUtf16le(new Uint8Array(readFileSync(file))));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

/** The Apps & features size of an install folder in KB: the executable, the `files` beside it and the uninstaller. */
export function installSizeKb(directory: string, executable: string, files: readonly string[] = []): number {
  let bytes = 0;
  for (const path of [executable, ...files.map(name => join(directory, name)), join(directory, UNINSTALLER_NAME)]) {
    try { bytes += statSync(path).size; } catch { /* missing: not counted */ }
  }
  return Math.max(1, Math.ceil(bytes / 1024));
}

/**
 * Brings the installer's Apps & features entry up to `version` when the app updated itself:
 * a no-op unless `executable` sits in a folder the installer recorded (`tarve-setup.json`) at
 * another version and the entry still points at that folder. Windows only; never throws.
 * Returns whether it changed the entry.
 */
export function syncInstallRecord(version: string | undefined, executable = process.execPath, registry: RegistryCommand = reg): boolean {
  if (!version) return false;
  if (registry === reg && process.platform !== "win32") return false;
  try {
    const directory = dirname(resolve(executable));
    const state = readSetupState(directory);
    if (!state?.appId || state.version === version) return false;
    const key = `${UNINSTALL_ROOT}\\${state.appId}`;
    const location = readRegistryKey(key, registry)?.get("InstallLocation");
    if (!location || resolve(location).toLowerCase() !== directory.toLowerCase()) return false;
    const set = (name: string, value: string, type = "REG_SZ") => registry(["add", key, "/v", name, "/t", type, "/d", value, "/f"]).status === 0;
    if (!set("DisplayVersion", version)) return false;
    set("EstimatedSize", String(installSizeKb(directory, executable)), "REG_DWORD");
    writeSetupState(directory, { ...state, version });
    return true;
  } catch {
    return false;
  }
}
