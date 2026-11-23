import { readFileSync, writeFileSync } from "node:fs";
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
}

const IMAGE_SUBSYSTEM_WINDOWS_GUI = 2;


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
  writeFileSync(path, output);
}
