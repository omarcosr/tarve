// `tarve package`: wraps a built Tarve executable (`tarve build`) into installers and
// portable archives without external tools: a Debian package (.deb), an RPM package, a Linux .tar.gz with a
// desktop entry and a per-user install script, a Windows portable .zip, an MSIX layout
// (packed into .msix when makeappx is available), a zipped macOS .app (`app-zip`) and, through
// setup-build.ts, a Windows installer that is itself a Tarve app (`setup`). A Go executable
// (go/tarve) gets Tarve's native runtime beside it in each of them, since a Go build does not embed it.
// A .dmg needs hdiutil on a Mac and is not written yet. Node.js and Bun alike: node: modules only.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { nativePath } from "#tarve/runtime";
import { hostBuildTarget, targetConfig } from "./targets";
import { appIconImages, resolveAppMetadata, type AppMetadata } from "./package-metadata";
import { archiveTime, createAr, createTarGz, createZip, type ArchiveEntry } from "./archive-formats";
import { decodePng, encodePng, resizeSquare } from "./src/png";
import { macAppZipEntries, readMacAppBundle } from "./macos-bundle";
import { machOArch } from "./src/macho";
import { customFileTypes, desktopMimeTypes, fileTypeMime, mimeIconName, msixExtensions, normalizeExtension, sharedMimeInfo, type FileTypeAssociation } from "./src/associations";
import { resolveAppAssociations, type AppAssociations } from "./associations-config";
import { desktopActions, resolveDesktopActions, type DesktopAction } from "./desktop-actions";
import { createRpm, type RpmFile } from "./rpm-format";
import { windowsPluginDeviceCapabilities } from "./plugins-build";
import { findPackageRoot } from "./src/plugins/discovery";
import { appManifest } from "./app-manifest";
import { rustManifestPath } from "./rust-app";
import { debianRelations, elfNeededLibraries, rpmCapabilities, type NeededLibrary } from "./rust-linux-deps";
import { discardAfter, moveOver, signWindowsFile, signedWindowsBytes, windowsSignConfig, type SignRunner, type WindowsSignOptions } from "./windows-sign";

export { createAr, createTar, createTarGz, createZip, crc32, type ArchiveEntry } from "./archive-formats";
export { createRpm, type RpmFile, type RpmPackage } from "./rpm-format";
export { packageSetup, setupManifest, type SetupPackageOptions } from "./setup-build";
export { findSignTool, signWindowsFile, windowsSignConfig, type WindowsSignOptions } from "./windows-sign";
export type { InstallerConfig, SetupManifest } from "./setup/manifest";

export const PACKAGE_FORMATS = ["deb", "rpm", "tar", "zip", "msix", "app-zip", "setup"] as const;
export type PackageFormat = typeof PACKAGE_FORMATS[number];

export interface PackageOptions {
  /** A Tarve executable from `tarve build` (Linux ELF or Windows .exe), or a macOS `.app` bundle. */
  executable: string;
  /** One format or several; defaults to deb + tar for a Linux executable, zip for a Windows one and app-zip for a .app. `setup` (a Windows installer) is `packageSetup` (async). */
  format?: PackageFormat | readonly PackageFormat[];
  /** Output directory (default: the executable's directory). */
  outDir?: string;
  /** Where to look up package.json `tarve` metadata (default: the executable's path). */
  entrypoint?: string;
  name?: string;
  version?: string;
  description?: string;
  publisher?: string;
  copyright?: string;
  /** .png (square, 256 px or more) or .ico. */
  icon?: string;
  appId?: string;
  /** freedesktop menu categories, e.g. "Utility;Development" (default: Utility). */
  categories?: string | readonly string[];
  /** Debian `Maintainer` (default: the publisher). */
  maintainer?: string;
  /** makeappx.exe path, or false to only write the MSIX folder (default: TARVE_MAKEAPPX, PATH, Windows SDK). */
  makeappx?: string | false;
  /** Archive timestamps in seconds (default: SOURCE_DATE_EPOCH or now). */
  mtime?: number;
  /** URL schemes (`myapp` for `myapp://…`) the app opens, beside package.json `tarve.protocols`. */
  protocols?: readonly string[];
  /** File types the app opens, beside package.json `tarve.fileTypes`. */
  fileTypes?: readonly FileTypeAssociation[];
  /** msix: declare the StartupTask `app.setStartAtLogin` turns on and off, as package.json `tarve.startAtLogin` does. */
  startAtLogin?: boolean;
  /** A Go executable's native runtime (default: the one `tarve build` embeds for the target: this host's for its own OS, the Tarve package's native/<platform>/ for another). */
  nativeLibrary?: string;
  /** Debian `Depends` relations (e.g. `libasound2t64 | libasound2`), after package.json `tarve.linux.depends`. */
  depends?: readonly string[];
  /** RPM `Requires` (e.g. `alsa-lib`, `glibc >= 2.31`), after package.json `tarve.linux.requires`. */
  requires?: readonly string[];
  /**
   * Authenticode signing of a Windows executable (and a Go app's runtime) before it is packed, and of
   * the .msix (default: package.json `tarve.windows.sign`); false leaves them unsigned.
   */
  sign?: WindowsSignOptions | false;
  /** Runs signtool/osslsigncode; for tests. */
  signRunner?: SignRunner;
}

export interface PackageArtifact {
  format: PackageFormat;
  /** The package file, or the MSIX folder when it could not be packed. */
  path: string;
  /** msix: whether makeappx packed the folder into a .msix. */
  packed?: boolean;
  /** Follow-up steps (signing, installing). */
  note?: string;
}

export interface ExecutableInfo {
  platform: "linux" | "win32" | "darwin";
  arch: "x64" | "arm64" | "universal";
}

export function isPackageFormat(value: string): value is PackageFormat {
  return (PACKAGE_FORMATS as readonly string[]).includes(value);
}

/** Parses `--format deb,tar` (comma separated). */
export function parsePackageFormats(value: string | undefined): PackageFormat[] | undefined {
  if (value === undefined) return undefined;
  const formats = value.split(",").map(item => item.trim().toLowerCase()).filter(Boolean);
  for (const format of formats) {
    if (format === "dmg") throw new Error("--format dmg is not supported yet: a .dmg needs hdiutil on macOS. Use --format app-zip (a zipped .app, what notarytool and Tarve updates take).");
    if (!isPackageFormat(format)) throw new Error(`Unsupported package format: ${format}. Expected ${PACKAGE_FORMATS.join(", ")}.`);
  }
  return [...new Set(formats)] as PackageFormat[];
}

/** The OS a package format installs on: deb/rpm/tar are Linux, zip/msix/setup Windows, app-zip macOS. */
export function packageFormatPlatform(format: PackageFormat): "linux" | "win32" | "darwin" {
  return format === "deb" || format === "rpm" || format === "tar" ? "linux" : format === "app-zip" ? "darwin" : "win32";
}

/** Reads the executable header: ELF (Linux), PE (Windows) or Mach-O (macOS, also a .app bundle's main executable) and its machine. */
export function executableInfo(path: string): ExecutableInfo {
  if (statSync(path).isDirectory()) {
    if (!/\.app$/i.test(path)) throw new Error(`${path} is a folder; tarve package takes an executable or a macOS .app bundle.`);
    path = readMacAppBundle(path).executable;
  }
  const header = new Uint8Array(512);
  const fd = openSync(path, "r");
  let length: number;
  try { length = readSync(fd, header, 0, header.length, 0); } finally { closeSync(fd); }
  const view = new DataView(header.buffer);
  if (length >= 20 && header[0] === 0x7f && header[1] === 0x45 && header[2] === 0x4c && header[3] === 0x46) {
    return { platform: "linux", arch: view.getUint16(18, true) === 0xb7 ? "arm64" : "x64" };
  }
  if (length >= 64 && header[0] === 0x4d && header[1] === 0x5a) {
    const pe = view.getUint32(0x3c, true);
    const machine = pe + 6 <= length ? view.getUint16(pe + 4, true) : 0x8664;
    return { platform: "win32", arch: machine === 0xaa64 ? "arm64" : "x64" };
  }
  const mac = machOArch(header.subarray(0, length));
  if (mac) return { platform: "darwin", arch: mac };
  throw new Error(`${path} is not a Linux (ELF), Windows (PE) or macOS (Mach-O) executable. Build it first with tarve build.`);
}

const GO_BUILD_INFO = Buffer.from("\xff Go buildinf:", "latin1");
const GO_HOST_PACKAGE = Buffer.from("github.com/omarcosr/tarve/go/tarve.");

/** Whether `bytes` is a Go build of a Tarve app: Go's build info and the symbols of the go/tarve package. */
export function isGoHostExecutable(bytes: Uint8Array): boolean {
  const buffer = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return buffer.includes(GO_BUILD_INFO) && buffer.includes(GO_HOST_PACKAGE);
}

/**
 * The native runtime a Go app loads from beside its executable (go/tarve/locate.go), as the file
 * name the app looks for and the library to copy there; undefined for an executable that embeds
 * its runtime (`tarve build`). Defaults to the library `tarve build` embeds for the target.
 */
export function goNativeRuntime(bytes: Uint8Array, info: ExecutableInfo, nativeLibrary?: string): { name: string; path: string } | undefined {
  if (!isGoHostExecutable(bytes)) return undefined;
  const target = hostBuildTarget(info.platform, info.arch);
  if (!target) throw new Error(`Tarve has no native runtime for ${info.platform}-${info.arch}.`);
  const config = targetConfig(target);
  const path = resolve(nativeLibrary ?? (target === hostBuildTarget()
    ? nativePath()
    : join(import.meta.dirname, "../../native", config.nativeDirectory, config.nativeName)));
  if (!existsSync(path)) throw new Error(`Tarve native library missing for ${target}: ${path}. Use a Tarve package containing that target runtime or pass nativeLibrary.`);
  return { name: config.nativeName, path };
}

/** Debian package name: lowercase letters, digits, `+ - .`, starting with a letter or digit. */
export function debianPackageName(name: string): string {
  const slug = name.toLowerCase().replace(/[^a-z0-9+.-]+/g, "-").replace(/^[^a-z0-9]+|[-.+]+$/g, "");
  return slug.length >= 2 ? slug : slug ? `${slug}-app` : "app";
}

function requireVersion(metadata: AppMetadata, format: string): string {
  if (!metadata.version) throw new Error(`tarve package --format ${format} needs --version (or "version" in package.json with a "tarve" field).`);
  return metadata.version;
}

function debianVersion(version: string): string {
  const normalized = version.replace(/^v/, "").replace(/-/g, "~");
  if (!/^[0-9][A-Za-z0-9.+~]*$/.test(normalized)) throw new Error(`Version ${version} is not a valid Debian version (it must start with a digit).`);
  return normalized;
}

/** RPM versions take no `-` (it separates the release): 1.2.3-beta.1 becomes 1.2.3~beta.1, which sorts before 1.2.3. */
function rpmVersion(version: string): string {
  const normalized = version.replace(/^v/, "").replace(/\+.*$/, "").replace(/-/g, "~");
  if (!/^[0-9][A-Za-z0-9.~_]*$/.test(normalized)) throw new Error(`Version ${version} is not a valid RPM version (it must start with a digit).`);
  return normalized;
}

// What dpkg accepts in a binary package's Depends: a package name, an optional :arch qualifier and
// an optional version restriction whose version is [epoch:]upstream[-revision], upstream starting
// with a digit. Spaces and tabs only between them.
const DEBIAN_RELATION = /^[a-z0-9][a-z0-9+.-]+(?::[a-z0-9][a-z0-9-]*)?(?:[ \t]*\([ \t]*(?:<<|<=|=|>=|>>)[ \t]*(?:\d+:)?\d(?:[A-Za-z0-9.+~-]*[A-Za-z0-9.+~])?[ \t]*\))?$/;

interface LinuxPackageConfig {
  depends: string[];
  requires: string[];
  license?: string;
  homepage?: string;
}

/**
 * package.json `tarve.linux`: `{ "depends": ["libasound2t64 | libasound2"], "requires": ["alsa-lib"] }`
 * (Debian relations for the .deb, RPM capabilities for the .rpm), and its `license` and `homepage`
 * (a Rust app's: Cargo.toml's).
 */
function linuxPackageConfig(entrypoint: string): LinuxPackageConfig {
  const found = appManifest(entrypoint, findPackageRoot);
  if (!found) return { depends: [], requires: [] };
  const manifest = found.manifest as { license?: unknown; homepage?: unknown; tarve?: { linux?: unknown } };
  const linux = manifest.tarve?.linux as Record<string, unknown> | undefined;
  if (linux !== undefined && (!linux || typeof linux !== "object" || Array.isArray(linux))) throw new TypeError(`${found.source} tarve.linux must be an object`);
  const list = (key: "depends" | "requires") => {
    const value = linux?.[key];
    if (value === undefined) return [];
    if (!Array.isArray(value) || value.some(item => typeof item !== "string" || !item.trim())) throw new TypeError(`${found.source} tarve.linux.${key} must be an array of strings`);
    return value.map(item => (item as string).trim());
  };
  return {
    depends: list("depends"), requires: list("requires"),
    ...(typeof manifest.license === "string" && manifest.license.trim() ? { license: manifest.license.trim() } : {}),
    ...(typeof manifest.homepage === "string" && /^https?:\/\//.test(manifest.homepage) ? { homepage: manifest.homepage } : {}),
  };
}

/** Debian `Depends` relations, each alternative checked (`libasound2t64 | libasound2 (>= 1.0)`). */
function debianDepends(relations: readonly string[]): string[] {
  const trim = (text: string) => text.replace(/^[ \t]+|[ \t]+$/g, "");
  for (const relation of relations) {
    for (const alternative of relation.split("|")) {
      if (!DEBIAN_RELATION.test(trim(alternative))) {
        throw new TypeError(`Invalid Debian dependency ${JSON.stringify(relation)}: expected "package", "package (>= version)" (version: [epoch:]upstream[-revision], starting with a digit) or alternatives joined by "|"`);
      }
    }
  }
  return [...new Set(relations.map(relation => relation.split("|").map(trim).join(" | ")))];
}

/** MSIX versions are four numbers (0-65535): 1.2.3-beta becomes 1.2.3.0. */
export function msixVersion(version: string): string {
  const numbers = version.replace(/^v/, "").split(/[-+]/)[0]!.split(".").map(part => Number.parseInt(part, 10));
  if (!numbers.length || numbers.some(part => !Number.isInteger(part) || part < 0 || part > 65535)) throw new Error(`Version ${version} cannot be an MSIX version (four numbers 0-65535).`);
  while (numbers.length < 4) numbers.push(0);
  return numbers.slice(0, 4).join(".");
}

function fileSlug(value: string): string {
  return value.replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "") || "app";
}

function xml(value: string): string {
  return value.replace(/[<>&"']/g, match => ({ "<": "&lt;", ">": "&gt;", "&": "&amp;", '"': "&quot;", "'": "&apos;" })[match]!);
}

function desktopValue(value: string): string {
  return value.replace(/[\\\n\r\t]/g, match => ({ "\\": "\\\\", "\n": "\\n", "\r": "\\r", "\t": "\\t" })[match]!);
}

function categoryList(categories: PackageOptions["categories"]): string {
  const list = (typeof categories === "string" ? categories.split(/[;,]/) : categories ?? ["Utility"]).map(item => item.trim()).filter(Boolean);
  return (list.length ? list : ["Utility"]).join(";") + ";";
}

/** A freedesktop .desktop entry; `actions` are its jump-list tasks (`[Desktop Action <id>]`). */
export function desktopEntry(fields: { name: string; exec: string; icon?: string; comment?: string; wmClass: string; categories?: PackageOptions["categories"]; mimeTypes?: string; actions?: readonly { id: string; name: string; exec: string }[] }): string {
  const actions = fields.actions ?? [];
  return [
    "[Desktop Entry]",
    "Type=Application",
    `Name=${desktopValue(fields.name)}`,
    ...(fields.comment ? [`Comment=${desktopValue(fields.comment)}`] : []),
    `Exec=${fields.exec}`,
    ...(fields.icon ? [`Icon=${fields.icon}`] : []),
    `StartupWMClass=${fields.wmClass}`,
    `Categories=${categoryList(fields.categories)}`,
    ...(fields.mimeTypes ? [`MimeType=${fields.mimeTypes}`] : []),
    ...(actions.length ? [`Actions=${actions.map(action => `${action.id};`).join("")}`] : []),
    "Terminal=false",
    ...actions.flatMap(action => ["", `[Desktop Action ${action.id}]`, `Name=${desktopValue(action.name)}`, `Exec=${action.exec}`]),
    "",
  ].join("\n");
}

interface Context {
  executable: string;
  bytes: Uint8Array;
  info: ExecutableInfo;
  metadata: AppMetadata;
  outDir: string;
  options: PackageOptions;
  /** Square PNG (at most 256 px) and its side, when the app has an icon. */
  icon?: { png: Uint8Array; size: number };
  /** Deep links and file types the app opens. */
  associations: AppAssociations;
  /** Jump-list tasks, the Linux desktop entry's actions. */
  tasks: DesktopAction[];
  /** Files that go beside the executable: a Go app's native runtime. */
  beside: { name: string; data: Uint8Array }[];
  linux: LinuxPackageConfig;
  /** A Rust app's Linux executable: the system libraries it links to (its DT_NEEDED), declared by the .deb and .rpm. */
  linked?: NeededLibrary[];
  /** Windows: signs the .msix makeappx packs (the executable is signed already). */
  sign?: WindowsSignOptions;
}

const encoder = new TextEncoder();

function linuxIds(context: Context) {
  const exe = basename(context.executable);
  const pkg = debianPackageName(context.metadata.name);
  // Same window class the Linux build's own desktop entry uses (package-metadata.ts).
  const wmClass = context.metadata.appId ?? exe;
  return { exe, pkg, wmClass, iconId: fileSlug(wmClass) };
}

/** A file type's .png icon, square and at most `max` px; undefined without a .png icon. */
function typeIcon(type: FileTypeAssociation, max: number): { png: Uint8Array; size: number } | undefined {
  if (!type.icon?.toLowerCase().endsWith(".png")) return undefined;
  if (!existsSync(type.icon)) throw new Error(`File type icon not found: ${type.icon}`);
  const image = decodePng(new Uint8Array(readFileSync(type.icon)));
  const size = Math.min(max, Math.max(image.width, image.height));
  return { png: encodePng(resizeSquare(image, size), size, size), size };
}

/**
 * Linux files declaring the app's deep links and file types, relative to the data directory
 * (/usr/share or ~/.local/share): shared-mime-info XML and the file types' icons.
 */
function linuxAssociationFiles(context: Context, iconId: string): ArchiveEntry[] {
  const mime = sharedMimeInfo(context.associations.fileTypes);
  return [
    ...(mime ? [{ path: `mime/packages/${iconId}.xml`, data: encoder.encode(mime) }] : []),
    ...customFileTypes(context.associations.fileTypes).flatMap(type => {
      const icon = typeIcon(type, 256);
      return icon ? [{ path: `icons/hicolor/${icon.size}x${icon.size}/mimetypes/${mimeIconName(fileTypeMime(type))}.png`, data: icon.png }] : [];
    }),
  ];
}

function linuxMimeTypes(context: Context): string | undefined {
  return desktopMimeTypes(context.associations.protocols, context.associations.fileTypes);
}

function directories(paths: readonly string[]): ArchiveEntry[] {
  const seen = new Set<string>();
  const out: ArchiveEntry[] = [];
  for (const path of paths) {
    const parts = path.split("/").slice(0, -1);
    for (let index = 1; index <= parts.length; index++) {
      const directory = parts.slice(0, index).join("/") + "/";
      if (!seen.has(directory)) { seen.add(directory); out.push({ path: directory, type: "directory" }); }
    }
  }
  return out;
}

/** Debian package: /opt/<pkg>/<exe> (a Go app's runtime beside it), /usr/bin/<pkg> symlink, desktop entry and hicolor icon. */
function packageDeb(context: Context): PackageArtifact {
  if (context.info.platform !== "linux") throw new Error("--format deb needs a Linux executable (tarve build --target linux-x64).");
  const { exe, pkg, wmClass, iconId } = linuxIds(context);
  const version = debianVersion(requireVersion(context.metadata, "deb"));
  const arch = context.info.arch === "arm64" ? "arm64" : "amd64";
  const files: ArchiveEntry[] = [
    { path: `./opt/${pkg}/${exe}`, data: context.bytes, mode: 0o755 },
    ...context.beside.map(file => ({ path: `./opt/${pkg}/${file.name}`, data: file.data })),
    { path: `./usr/share/applications/${iconId}.desktop`, data: encoder.encode(desktopEntry({
      name: context.metadata.name, comment: context.metadata.description, exec: `/usr/bin/${pkg} %U`,
      icon: context.icon ? iconId : undefined, wmClass, categories: context.options.categories, mimeTypes: linuxMimeTypes(context),
      actions: desktopActions(context.tasks, `/usr/bin/${pkg}`),
    })) },
    ...(context.icon ? [{ path: `./usr/share/icons/hicolor/${context.icon.size}x${context.icon.size}/apps/${iconId}.png`, data: context.icon.png }] : []),
    ...linuxAssociationFiles(context, iconId).map(file => ({ ...file, path: `./usr/share/${file.path}` })),
  ];
  const declaresMime = files.some(file => file.path.startsWith("./usr/share/mime/"));
  const link: ArchiveEntry = { path: `./usr/bin/${pkg}`, type: "symlink", target: `/opt/${pkg}/${exe}`, mode: 0o777 };
  const data = [{ path: "./", type: "directory" as const }, ...directories([...files, link].map(file => file.path)).filter(dir => dir.path !== "./"), ...files, link];
  const installedSize = Math.ceil(files.reduce((total, file) => total + (file.data?.length ?? 0), 0) / 1024);
  const maintainer = context.options.maintainer ?? context.metadata.publisher ?? "Unknown <unknown@localhost>";
  const summary = (context.metadata.description ?? context.metadata.name).split(/\r?\n/)[0]!;
  const linked = context.linked ? debianRelations(context.linked) : undefined;
  const depends = debianDepends([...linked?.relations ?? [], ...context.linux.depends, ...context.options.depends ?? []]);
  const control = [
    `Package: ${pkg}`,
    `Version: ${version}`,
    `Architecture: ${arch}`,
    `Maintainer: ${maintainer.replace(/\r?\n/g, " ")}`,
    `Installed-Size: ${installedSize}`,
    ...(depends.length ? [`Depends: ${depends.join(", ")}`] : []),
    "Section: utils",
    "Priority: optional",
    `Description: ${summary}`,
    ` ${context.metadata.name} (a Tarve application)${context.metadata.copyright ? `, ${context.metadata.copyright.replace(/\r?\n/g, " ")}` : ""}.`,
    "",
  ].join("\n");
  const md5sums = files.map(file => `${createHash("md5").update(file.data!).digest("hex")}  ${file.path.slice(2)}\n`).join("");
  const refresh = `#!/bin/sh\nset -e\n${refreshCommands(declaresMime)}`;
  const controlTar = createTarGz([
    { path: "./", type: "directory" },
    { path: "./control", data: encoder.encode(control) },
    { path: "./md5sums", data: encoder.encode(md5sums) },
    { path: "./postinst", data: encoder.encode(refresh), mode: 0o755 },
    { path: "./postrm", data: encoder.encode(refresh), mode: 0o755 },
  ], context.options.mtime);
  const deb = createAr([
    { name: "debian-binary", data: encoder.encode("2.0\n") },
    { name: "control.tar.gz", data: controlTar },
    { name: "data.tar.gz", data: createTarGz(data, context.options.mtime) },
  ], context.options.mtime);
  const path = join(context.outDir, `${pkg}_${version}_${arch}.deb`);
  writeFileSync(path, deb);
  const undeclared = linked?.unknown.length ? `; no Debian package known for ${linked.unknown.join(", ")}: declare it in tarve.linux.depends` : "";
  return { format: "deb", path, note: `install: sudo apt install ./${basename(path)}${undeclared}` };
}

/** What a system package runs after it is installed or removed: refresh the menu, icon and MIME caches. */
function refreshCommands(declaresMime: boolean): string {
  return [
    "command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || true",
    "command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true",
    ...(declaresMime ? ["command -v update-mime-database >/dev/null 2>&1 && update-mime-database /usr/share/mime || true"] : []),
    "",
  ].join("\n");
}

/**
 * RPM package (Fedora, RHEL, openSUSE): /usr/lib/<pkg>/<exe> (Fedora and openSUSE keep packages out
 * of /opt) with a Go app's runtime beside it, a relative /usr/bin/<pkg> symlink, desktop entry,
 * hicolor icon and MIME types; `Requires` from package.json `tarve.linux.requires` and `requires`.
 */
function packageRpm(context: Context): PackageArtifact {
  if (context.info.platform !== "linux") throw new Error("--format rpm needs a Linux executable (tarve build --target linux-x64).");
  const { exe, pkg, wmClass, iconId } = linuxIds(context);
  const version = rpmVersion(requireVersion(context.metadata, "rpm"));
  const arch = context.info.arch === "arm64" ? "aarch64" : "x86_64";
  const share = linuxAssociationFiles(context, iconId);
  const files: RpmFile[] = [
    { path: `/usr/lib/${pkg}`, type: "directory" },
    { path: `/usr/lib/${pkg}/${exe}`, type: "file", data: context.bytes, mode: 0o755 },
    ...context.beside.map(file => ({ path: `/usr/lib/${pkg}/${file.name}`, type: "file" as const, data: file.data })),
    { path: `/usr/bin/${pkg}`, type: "symlink", target: `../lib/${pkg}/${exe}` },
    { path: `/usr/share/applications/${iconId}.desktop`, type: "file", data: encoder.encode(desktopEntry({
      name: context.metadata.name, comment: context.metadata.description, exec: `/usr/bin/${pkg} %U`,
      icon: context.icon ? iconId : undefined, wmClass, categories: context.options.categories, mimeTypes: linuxMimeTypes(context),
      actions: desktopActions(context.tasks, `/usr/bin/${pkg}`),
    })) },
    ...(context.icon ? [{ path: `/usr/share/icons/hicolor/${context.icon.size}x${context.icon.size}/apps/${iconId}.png`, type: "file" as const, data: context.icon.png }] : []),
    ...share.map(file => ({ path: `/usr/share/${file.path}`, type: "file" as const, data: file.data! })),
  ];
  const refresh = refreshCommands(share.some(file => file.path.startsWith("mime/")));
  const time = archiveTime(context.options.mtime);
  const packager = context.options.maintainer ?? context.metadata.publisher;
  const rpm = createRpm({
    name: pkg, version, release: "1", arch,
    summary: (context.metadata.description ?? context.metadata.name).split(/\r?\n/)[0]!,
    description: `${context.metadata.name} (a Tarve application)${context.metadata.copyright ? `, ${context.metadata.copyright.replace(/\r?\n/g, " ")}` : ""}.`,
    license: context.linux.license ?? "LicenseRef-Proprietary",
    group: `Applications/${categoryList(context.options.categories).split(";")[0]}`,
    url: context.linux.homepage,
    vendor: context.metadata.publisher,
    packager,
    requires: [...new Set([...context.linked ? rpmCapabilities(context.linked) : [], ...context.linux.requires, ...context.options.requires ?? []])],
    files, postin: refresh, postun: refresh,
    changelog: { time, name: `${(packager ?? context.metadata.name).replace(/\r?\n/g, " ")} - ${version}-1`, text: `- ${context.metadata.name} ${version}` },
    time,
  });
  const path = join(context.outDir, `${pkg}-${version}-1.${arch}.rpm`);
  writeFileSync(path, rpm);
  return { format: "rpm", path, note: `install: sudo dnf install ./${basename(path)}` };
}

/** Linux .tar.gz: the executable (a Go app's runtime beside it), desktop entry, icon and install.sh (per-user, ~/.local). */
function packageTar(context: Context): PackageArtifact {
  if (context.info.platform === "darwin") throw new Error("--format tar is for Linux; package a macOS app with --format app-zip.");
  const { exe, pkg, wmClass, iconId } = linuxIds(context);
  const version = context.metadata.version;
  const root = version ? `${pkg}-${version}` : pkg;
  const platform = `${context.info.platform === "win32" ? "windows" : "linux"}-${context.info.arch}`;
  const iconPath = context.icon ? `icons/hicolor/${context.icon.size}x${context.icon.size}/apps/${iconId}.png` : undefined;
  const q = (value: string) => `'${value.replaceAll("'", `'\\''`)}'`;
  const associations = context.info.platform === "linux" ? linuxAssociationFiles(context, iconId) : [];
  const mimeXml = associations.find(file => file.path.startsWith("mime/"))?.path;
  const install = [
    "#!/bin/sh",
    `# Installs ${context.metadata.name.replace(/\r?\n/g, " ")} for the current user (~/.local). ./install.sh --uninstall removes it.`,
    "set -e",
    'here="$(cd "$(dirname "$0")" && pwd)"',
    'data="${XDG_DATA_HOME:-$HOME/.local/share}"',
    `app="$HOME/.local/opt/${pkg}"`,
    'bin="$HOME/.local/bin"',
    'if [ "$1" = "--uninstall" ]; then',
    `  rm -rf "$app" "$bin/${pkg}" "$data/applications/${iconId}.desktop"${iconPath ? ` "$data/${iconPath}"` : ""}${associations.map(file => ` "$data/${file.path}"`).join("")}`,
    ...(mimeXml ? ['  command -v update-mime-database >/dev/null 2>&1 && update-mime-database "$data/mime" || true'] : []),
    "  exit 0",
    "fi",
    `mkdir -p "$app" "$bin" "$data/applications"${iconPath ? ` "$data/${dirname(iconPath)}"` : ""}${[...new Set(associations.map(file => dirname(file.path)))].map(directory => ` "$data/${directory}"`).join("")}`,
    `cp "$here/"${q(exe)} "$app/"${q(exe)}`,
    `chmod 755 "$app/"${q(exe)}`,
    ...context.beside.map(file => `cp "$here/"${q(file.name)} "$app/"${q(file.name)}`),
    `ln -sf "$app/"${q(exe)} "$bin/${pkg}"`,
    ...(iconPath ? [`cp "$here/${iconId}.png" "$data/${iconPath}"`] : []),
    ...associations.map(file => `cp "$here/share/${file.path}" "$data/${file.path}"`),
    ...(mimeXml ? ['command -v update-mime-database >/dev/null 2>&1 && update-mime-database "$data/mime" || true'] : []),
    // Every Exec (the app's and its actions') runs the installed executable, keeping its arguments.
    `sed "s|^Exec=[^ ]*|Exec=\\"$app/${exe.replaceAll('"', "").replaceAll("|", "")}\\"|" "$here/${iconId}.desktop" > "$data/applications/${iconId}.desktop"`,
    'command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$data/applications" || true',
    `echo "Installed to $app (run: ${pkg})"`,
    "",
  ].join("\n");
  const entries: ArchiveEntry[] = [
    { path: `${root}/`, type: "directory" },
    { path: `${root}/${exe}`, data: context.bytes, mode: 0o755 },
    ...context.beside.map(file => ({ path: `${root}/${file.name}`, data: file.data })),
    ...(context.info.platform === "linux" ? [
      { path: `${root}/${iconId}.desktop`, data: encoder.encode(desktopEntry({
        name: context.metadata.name, comment: context.metadata.description, exec: `${pkg} %U`,
        icon: context.icon ? iconId : undefined, wmClass, categories: context.options.categories, mimeTypes: linuxMimeTypes(context),
        actions: desktopActions(context.tasks, pkg),
      })) },
      ...(context.icon ? [{ path: `${root}/${iconId}.png`, data: context.icon.png }] : []),
      ...associations.map(file => ({ ...file, path: `${root}/share/${file.path}` })),
      { path: `${root}/install.sh`, data: encoder.encode(install), mode: 0o755 },
    ] : []),
  ];
  const path = join(context.outDir, `${root}-${platform}.tar.gz`);
  writeFileSync(path, createTarGz(entries, context.options.mtime));
  return { format: "tar", path, note: context.info.platform === "linux" ? "install: tar xzf, then ./install.sh (per-user, ~/.local)" : undefined };
}

/** Portable .zip: one folder with the executable (and a Go app's runtime beside it). */
function packageZip(context: Context): PackageArtifact {
  if (context.info.platform === "darwin") throw new Error("--format zip is for Windows and Linux executables; package a macOS app with --format app-zip.");
  const exe = basename(context.executable);
  const root = fileSlug(context.metadata.version ? `${context.metadata.name}-${context.metadata.version}` : context.metadata.name);
  const platform = `${context.info.platform === "win32" ? "windows" : "linux"}-${context.info.arch}`;
  const path = join(context.outDir, `${root}-${platform}.zip`);
  writeFileSync(path, createZip([
    { path: `${root}/`, type: "directory" },
    { path: `${root}/${exe}`, data: context.bytes, mode: 0o755 },
    ...context.beside.map(file => ({ path: `${root}/${file.name}`, data: file.data })),
  ], context.options.mtime));
  return { format: "zip", path };
}

/** A solid square placeholder logo, for MSIX packages of apps without an icon. */
function placeholderLogo(size: number): Uint8Array {
  const rgba = new Uint8Array(size * size * 4);
  for (let index = 0; index < rgba.length; index += 4) rgba.set([0x2b, 0x57, 0x9a, 0xff], index);
  return encodePng(rgba, size, size);
}

function logo(context: Context, size: number): Uint8Array {
  if (!context.icon) return placeholderLogo(size);
  return encodePng(resizeSquare(decodePng(context.icon.png), size), size, size);
}

/** The TaskId of the StartupTask an MSIX package declares for `app.setStartAtLogin` (native/src/system_state/windows.rs). */
export const STARTUP_TASK_ID = "TarveStartAtLogin";

/**
 * The MSIX AppxManifest.xml for a full-trust desktop app. `startupTask`: it declares the StartupTask
 * `app.setStartAtLogin` turns on and off (off until then; Settings > Apps > Startup lists it).
 * `deviceCapabilities`: what the app's plugins use (`microphone`…); Windows asks for and lists
 * each one under the app's own privacy switch.
 */
export function appxManifest(fields: { identity: string; publisher: string; publisherDisplayName: string; version: string; arch: "x64" | "arm64"; displayName: string; description: string; executable: string; applicationId: string; protocols?: readonly string[]; fileTypes?: readonly (FileTypeAssociation & { logo?: string })[]; startupTask?: boolean; deviceCapabilities?: readonly string[] }): string {
  const startup = fields.startupTask ? [
    `        <desktop:Extension Category="windows.startupTask" Executable="${xml(fields.executable)}" EntryPoint="Windows.FullTrustApplication">`,
    `          <desktop:StartupTask TaskId="${STARTUP_TASK_ID}" Enabled="false" DisplayName="${xml(fields.displayName)}" />`,
    "        </desktop:Extension>",
    "",
  ].join("\n") : "";
  const associations = msixExtensions(fields.protocols, fields.fileTypes);
  const extensions = !startup ? associations
    : associations ? associations.replace(/ {6}<\/Extensions>\n$/, `${startup}      </Extensions>\n`)
    : `      <Extensions>\n${startup}      </Extensions>\n`;
  const desktop = startup ? `\n  xmlns:desktop="http://schemas.microsoft.com/appx/manifest/desktop/windows10"` : "";
  return `<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"${desktop}
  IgnorableNamespaces="uap rescap${startup ? " desktop" : ""}">
  <Identity Name="${xml(fields.identity)}" Publisher="${xml(fields.publisher)}" Version="${fields.version}" ProcessorArchitecture="${fields.arch}" />
  <Properties>
    <DisplayName>${xml(fields.displayName)}</DisplayName>
    <PublisherDisplayName>${xml(fields.publisherDisplayName)}</PublisherDisplayName>
    <Logo>Assets\\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>
  <Resources>
    <Resource Language="en-us" />
  </Resources>
  <Applications>
    <Application Id="${xml(fields.applicationId)}" Executable="${xml(fields.executable)}" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="${xml(fields.displayName)}" Description="${xml(fields.description)}" BackgroundColor="transparent"
        Square150x150Logo="Assets\\Square150x150Logo.png" Square44x44Logo="Assets\\Square44x44Logo.png" />
${extensions}    </Application>
  </Applications>
  <Capabilities>
    <rescap:Capability Name="runFullTrust" />
${(fields.deviceCapabilities ?? []).map(name => `    <DeviceCapability Name="${xml(name)}" />\n`).join("")}  </Capabilities>
</Package>
`;
}

/** makeappx.exe: the option, TARVE_MAKEAPPX, PATH, then the newest Windows 10/11 SDK. */
export function findMakeAppx(explicit?: string | false): string | undefined {
  if (explicit === false) return undefined;
  if (explicit) return explicit;
  if (process.env.TARVE_MAKEAPPX) return process.env.TARVE_MAKEAPPX;
  if (process.platform !== "win32") return undefined;
  for (const directory of (process.env.PATH ?? "").split(";")) {
    if (directory && existsSync(join(directory, "makeappx.exe"))) return join(directory, "makeappx.exe");
  }
  const kits = join(process.env["ProgramFiles(x86)"] ?? "C:\\Program Files (x86)", "Windows Kits", "10", "bin");
  if (!existsSync(kits)) return undefined;
  const versions = readdirSync(kits).filter(name => /^\d+\./.test(name))
    .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
  for (const version of versions) {
    const candidate = join(kits, version, "x64", "makeappx.exe");
    if (existsSync(candidate)) return candidate;
  }
  return undefined;
}

/** MSIX: the package folder (AppxManifest.xml, logos, executable and a Go app's runtime), packed by makeappx when available. */
function packageMsix(context: Context): PackageArtifact {
  if (context.info.platform !== "win32") throw new Error("--format msix needs a Windows executable (tarve build --target windows-x64).");
  const { metadata } = context;
  const version = msixVersion(requireVersion(metadata, "msix"));
  const exe = basename(context.executable);
  const identity = (metadata.appId ?? metadata.name).replace(/[^A-Za-z0-9.-]+/g, "-").replace(/^[-.]+|[-.]+$/g, "").slice(0, 50).padEnd(3, "0");
  const publisherName = metadata.publisher ?? "Unknown";
  const publisher = /^[A-Za-z]+\s*=/.test(publisherName) ? publisherName : `CN=${/[,+="<>#;]/.test(publisherName) ? `"${publisherName.replaceAll('"', "")}"` : publisherName}`;
  const applicationId = (metadata.name.replace(/[^A-Za-z0-9.]+/g, "").replace(/^[^A-Za-z]+/, "") || "App").slice(0, 64);
  const root = fileSlug(`${metadata.name}-${metadata.version}`);
  const folder = join(context.outDir, `${root}-msix`);
  rmSync(folder, { recursive: true, force: true });
  mkdirSync(join(folder, "Assets"), { recursive: true });
  writeFileSync(join(folder, exe), context.bytes);
  for (const file of context.beside) writeFileSync(join(folder, file.name), file.data);
  writeFileSync(join(folder, "Assets", "StoreLogo.png"), logo(context, 50));
  writeFileSync(join(folder, "Assets", "Square44x44Logo.png"), logo(context, 44));
  writeFileSync(join(folder, "Assets", "Square150x150Logo.png"), logo(context, 150));
  const fileTypes = context.associations.fileTypes.map(type => {
    const icon = typeIcon(type, 44);
    if (!icon) return type;
    const name = `FileType-${normalizeExtension(type.ext).replace(/[^a-z0-9]/g, "-")}.png`;
    writeFileSync(join(folder, "Assets", name), icon.png);
    return { ...type, logo: `Assets\\${name}` };
  });
  writeFileSync(join(folder, "AppxManifest.xml"), appxManifest({
    identity, publisher, publisherDisplayName: publisherName.replace(/^CN=/i, ""), version, arch: context.info.arch === "arm64" ? "arm64" : "x64",
    displayName: metadata.name, description: metadata.description ?? metadata.name, executable: exe, applicationId,
    protocols: context.associations.protocols, fileTypes, startupTask: context.associations.startAtLogin,
    deviceCapabilities: windowsPluginDeviceCapabilities(context.options.entrypoint ?? context.executable),
  }));
  const signing = `sign it with a certificate whose subject is exactly ${publisher}: set package.json tarve.windows.sign (or --certificate) and package again`;
  const makeappx = findMakeAppx(context.options.makeappx);
  if (!makeappx) {
    return {
      format: "msix", path: folder, packed: false,
      note: `makeappx was not found (Windows SDK; or set TARVE_MAKEAPPX). Pack it with: makeappx pack /o /d "${folder}" /p "${folder.replace(/-msix$/, "")}-${context.info.arch}.msix", then ${signing}`,
    };
  }
  const path = join(context.outDir, `${root}-${context.info.arch}.msix`);
  // Packed and signed under another name: a failed signing leaves nothing under the release name.
  rmSync(path, { force: true });
  const packed = context.sign ? join(context.outDir, `${root}-${context.info.arch}.unsigned.msix`) : path;
  const result = spawnSync(makeappx, ["pack", "/o", "/d", folder, "/p", packed], { encoding: "utf8" });
  if (result.error || result.status !== 0) discardAfter(new Error(`makeappx failed (${makeappx}): ${result.error?.message ?? (result.stdout + result.stderr).trim()}`), packed);
  if (!context.sign) return { format: "msix", path, packed: true, note: `unsigned; ${signing}` };
  try {
    signWindowsFile(packed, context.sign, context.options.signRunner);
    moveOver(packed, path);
  } catch (error) {
    discardAfter(error, packed);
  }
  return { format: "msix", path, packed: true, note: `signed with ${basename(context.sign.certificate)} (its subject must be exactly ${publisher})` };
}

/**
 * A zipped macOS .app (`<name>-<version>-macos-<arch>.zip`): what users unzip into /Applications,
 * notarytool takes and Tarve updates install. Sign and notarize on a Mac (tarve release --sign).
 */
function packageAppZip(context: Context): PackageArtifact {
  if (context.info.platform !== "darwin" || !/\.app$/i.test(context.executable)) {
    throw new Error("--format app-zip needs a macOS .app bundle (tarve build --target darwin-arm64).");
  }
  const root = fileSlug(context.metadata.version ? `${context.metadata.name}-${context.metadata.version}` : context.metadata.name);
  const path = join(context.outDir, `${root}-macos-${context.info.arch}.zip`);
  writeFileSync(path, createZip(macAppZipEntries(context.executable), context.options.mtime));
  return {
    format: "app-zip", path,
    note: "unsigned: Gatekeeper blocks it on other Macs until it is signed and notarized (tarve release --sign on macOS).",
  };
}

function pngSize(png: Uint8Array): number {
  return new DataView(png.buffer, png.byteOffset, png.byteLength).getUint32(16);
}

/** The formats that ship a Go app's native runtime beside its executable (setup: packageSetup). */
const RUNTIME_FORMATS = new Set<PackageFormat>(["deb", "rpm", "tar", "zip", "msix"]);

/** The signing settings for a Windows executable: `options.sign`, else package.json `tarve.windows.sign`; undefined for other platforms or `sign: false`. */
export function resolveWindowsSign(info: ExecutableInfo, options: Pick<PackageOptions, "sign" | "entrypoint" | "executable">): WindowsSignOptions | undefined {
  if (info.platform !== "win32" || options.sign === false) return undefined;
  return options.sign ?? windowsSignConfig(options.entrypoint ?? options.executable);
}

/** Packages a built executable into each requested format; returns the written files. */
export function packageApp(options: PackageOptions): PackageArtifact[] {
  const executable = resolve(options.executable);
  if (!existsSync(executable)) throw new Error(`Executable not found: ${executable}. Build it first with tarve build.`);
  const info = executableInfo(executable);
  const bundle = statSync(executable).isDirectory() ? readMacAppBundle(executable) : undefined;
  const metadata = resolveAppMetadata(options.entrypoint ?? executable, {
    name: options.name, version: options.version, description: options.description, publisher: options.publisher,
    copyright: options.copyright, icon: options.icon, appId: options.appId,
  });
  const formats = options.format === undefined
    ? (info.platform === "linux" ? ["deb", "tar"] as PackageFormat[] : info.platform === "darwin" ? ["app-zip"] as PackageFormat[] : ["zip"] as PackageFormat[])
    : typeof options.format === "string" ? [options.format] : [...options.format];
  for (const format of formats) if (!isPackageFormat(format)) throw new Error(`Unsupported package format: ${String(format)}. Expected ${PACKAGE_FORMATS.join(", ")}.`);
  const outDir = resolve(options.outDir ?? dirname(executable));
  mkdirSync(outDir, { recursive: true });
  const png = metadata.icon ? appIconImages(metadata.icon).png : undefined;
  const sign = resolveWindowsSign(info, options);
  let bytes: Uint8Array = new Uint8Array(readFileSync(bundle?.executable ?? executable));
  const runtime = formats.some(format => RUNTIME_FORMATS.has(format)) ? goNativeRuntime(bytes, info, options.nativeLibrary) : undefined;
  let beside: Context["beside"] = runtime ? [{ name: runtime.name, data: new Uint8Array(readFileSync(runtime.path)) }] : [];
  // Signed copies: the built executable stays as it was.
  if (sign) {
    bytes = signedWindowsBytes(bytes, basename(executable), sign, options.signRunner);
    beside = beside.map(file => ({ name: file.name, data: signedWindowsBytes(file.data, file.name, sign, options.signRunner) }));
  }
  const context: Context = {
    executable, bytes, info, metadata, outDir, options,
    icon: png ? { png, size: pngSize(png) } : undefined,
    associations: resolveAppAssociations(options.entrypoint ?? executable, { protocols: options.protocols ? [...options.protocols] : undefined, fileTypes: options.fileTypes ? [...options.fileTypes] : undefined, startAtLogin: options.startAtLogin }),
    tasks: resolveDesktopActions(options.entrypoint ?? executable),
    beside,
    linux: info.platform === "linux" ? linuxPackageConfig(options.entrypoint ?? executable) : { depends: [], requires: [] },
    ...(info.platform === "linux" && options.entrypoint && rustManifestPath(options.entrypoint) && formats.some(format => format === "deb" || format === "rpm") ? { linked: elfNeededLibraries(bytes) } : {}),
    sign,
  };
  const writers: Record<PackageFormat, (context: Context) => PackageArtifact> = {
    deb: packageDeb, rpm: packageRpm, tar: packageTar, zip: packageZip, msix: packageMsix, "app-zip": packageAppZip,
    setup: () => { throw new Error("--format setup builds an installer app: use packageSetup (@tarve/core/package) or tarve package --format setup."); },
  };
  return formats.map(format => writers[format](context));
}
