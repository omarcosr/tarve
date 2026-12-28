import { readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { Data, NtExecutable, NtExecutableResource, Resource } from "resedit";
import { numericWindowsVersion } from "./windows-version";

export interface WindowsExecutableInfo {
  name: string;
  version: string;
  filename: string;
  description?: string;
  publisher?: string;
  copyright?: string;
  /** .ico bytes; replace the host executable's icon. */
  ico?: Uint8Array;
  /**
   * The executable imports Windows DLLs alone (the txiki.js and Node.js runtimes; a Rust app whose
   * imports are all `windowsDll`s): Windows loads them from System32 only, so that a DLL of the
   * same name beside the app does not load instead.
   */
  systemImports?: boolean;
}

const IMAGE_SUBSYSTEM_WINDOWS_GUI = 2;
const LOAD_LIBRARY_SEARCH_SYSTEM32 = 0x800;


/**
 * Give a Node.js single-executable app the identity `bun build --compile` gives a
 * Tarve app: its own name, description and version instead of Node.js branding, and
 * the GUI subsystem so double-clicking it does not open a console window.
 */
export function brandWindowsExecutable(path: string, info: WindowsExecutableInfo): void {
  const executable = NtExecutable.from(readFileSync(path), { ignoreCert: true });
  const resources = NtExecutableResource.from(executable);
  const versionInfo = Resource.VersionInfo.fromEntries(resources.entries)[0] ?? Resource.VersionInfo.createEmpty();
  const languages = versionInfo.getAllLanguagesForStringValues();
  if (languages.length === 0) languages.push({ lang: 1033, codepage: 1200 });
  const [major, minor, patch, revision] = numericWindowsVersion(info.version);
  const text = `${major}.${minor}.${patch}.${revision}`;
  for (const language of languages) {
    for (const key of ["CompanyName", "LegalCopyright", "LegalTrademarks", "Comments", "PrivateBuild", "SpecialBuild"]) {
      versionInfo.removeStringValue(language, key);
    }
    versionInfo.setStringValues(language, {
      FileDescription: info.description ?? `${info.name} — native Tarve application`,
      ...(info.publisher ? { CompanyName: info.publisher } : {}),
      ...(info.copyright ? { LegalCopyright: info.copyright } : {}),
      ProductName: info.name,
      InternalName: info.name,
      OriginalFilename: info.filename,
      FileVersion: text,
      ProductVersion: text,
    });
  }
  versionInfo.setFileVersion(major, minor, patch, revision);
  versionInfo.setProductVersion(major, minor, patch, revision);
  versionInfo.outputToResourceEntries(resources.entries);
  if (info.ico) {
    // Explorer shows the first icon group: replace it (Node's) in place.
    const groups = Resource.IconGroupEntry.fromEntries(resources.entries);
    const group = groups[0];
    const icons = Data.IconFile.from(info.ico).icons.map(icon => icon.data);
    Resource.IconGroupEntry.replaceIconsForResource(resources.entries, group?.id ?? 1, group?.lang ?? 1033, icons);
  }
  resources.outputResource(executable);
  const output = Buffer.from(executable.generate());
  output.writeUInt16LE(IMAGE_SUBSYSTEM_WINDOWS_GUI, output.readUInt32LE(0x3c) + 24 + 68);
  if (info.systemImports) {
    const flags = dependentLoadFlagsOffset(output);
    if (flags === undefined) console.warn(`${info.filename}: the executable has no load configuration; Windows looks for the DLLs it imports beside it first.`);
    else output.writeUInt16LE(LOAD_LIBRARY_SEARCH_SYSTEM32, flags);
  }
  writeFileSync(path, output);
}

/** Where a PE image keeps its DependentLoadFlags (how Windows searches for the DLLs it imports); undefined without a load configuration that holds them. */
export function dependentLoadFlagsOffset(image: Buffer): number | undefined {
  const header = image.readUInt32LE(0x3c);
  const optional = header + 24;
  const pe64 = image.readUInt16LE(optional) === 0x20b;
  const loadConfig = image.readUInt32LE(optional + (pe64 ? 112 : 96) + 10 * 8);
  const field = pe64 ? 0x4e : 0x36;
  const sectionTable = optional + image.readUInt16LE(header + 20);
  for (let index = 0; loadConfig && index < image.readUInt16LE(header + 6); index++) {
    const section = sectionTable + index * 40;
    const start = image.readUInt32LE(section + 12);
    if (loadConfig < start || loadConfig >= start + image.readUInt32LE(section + 16)) continue;
    const offset = loadConfig - start + image.readUInt32LE(section + 20);
    return image.readUInt32LE(offset) >= field + 2 ? offset + field : undefined;
  }
  return undefined;
}

/** The DLLs named in a PE image's import table (not its delay-load table), lower-cased. */
export function importedDlls(image: Buffer): string[] {
  const header = image.readUInt32LE(0x3c);
  if (image.readUInt32LE(header) !== 0x4550) throw new Error("not a PE image");
  const sections = image.readUInt16LE(header + 6);
  const optional = header + 24;
  const directories = optional + (image.readUInt16LE(optional) === 0x20b ? 112 : 96);
  const sectionTable = optional + image.readUInt16LE(header + 20);
  const offset = (rva: number) => {
    for (let index = 0; index < sections; index++) {
      const section = sectionTable + index * 40;
      const start = image.readUInt32LE(section + 12);
      if (rva >= start && rva < start + image.readUInt32LE(section + 16)) return rva - start + image.readUInt32LE(section + 20);
    }
    throw new Error(`RVA 0x${rva.toString(16)} is in no section`);
  };
  const table = image.readUInt32LE(directories + 8);
  if (!table) throw new Error("no import table");
  const dlls = new Set<string>();
  for (let descriptor = offset(table); image.readUInt32LE(descriptor + 12); descriptor += 20) {
    const name = offset(image.readUInt32LE(descriptor + 12));
    dlls.add(image.toString("latin1", name, image.indexOf(0, name)).toLowerCase());
  }
  return [...dlls];
}

/**
 * Whether Windows itself supplies `dll`, so that a load from System32 alone finds it on every
 * machine: an API set, or a Microsoft file that Windows servicing keeps in System32 (a hard link
 * into its component store), not a Visual C++ runtime an installer copied there (one link) nor a
 * driver's file. Asks this machine's System32: false off Windows.
 */
export function windowsDll(dll: string): boolean {
  if (/^(api|ext)-ms-/i.test(dll)) return true;
  if (process.platform !== "win32") return false;
  const path = join(process.env.SystemRoot ?? "C:\\Windows", "System32", dll);
  try {
    if (statSync(path).nlink < 2) return false;
    const versionInfo = Resource.VersionInfo.fromEntries(NtExecutableResource.from(NtExecutable.from(readFileSync(path), { ignoreCert: true })).entries)[0];
    return versionInfo?.getAllLanguagesForStringValues().some(language => versionInfo.getStringValues(language).CompanyName === "Microsoft Corporation") ?? false;
  } catch {
    return false;
  }
}
