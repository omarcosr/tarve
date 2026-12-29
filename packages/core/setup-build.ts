// `tarve package --format setup`: a Windows installer, itself a Tarve app. The wizard
// (setup/app.tsx) is built with `tarve build` for the same runtime as the app, with the app's
// executable (gzipped, a Go app's native runtime after it), icon and setup manifest embedded; the
// result is `<App>-Setup-<version>-win32-x64.exe`. No Inno Setup, NSIS or WiX: it builds from any
// OS the package builds from. The installed app is removed by a copy of the same executable
// (`Uninstall.exe --uninstall`), registered under Apps & features. A Rust app's installer is the
// app's own executable instead, built with the tarve crate's installer feature (packageRustSetup).
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { gzipSync } from "node:zlib";
import { resolveAppAssociations } from "./associations-config";
import { appIconImages, resolveAppMetadata, type AppMetadata } from "./package-metadata";
import { executableInfo, goNativeRuntime, resolveWindowsSign, type PackageArtifact, type PackageOptions } from "./package-installer";
import { appManifest } from "./app-manifest";
import { rustManifestPath, rustPackage } from "./rust-app";
import { findPackageRoot } from "./src/plugins/discovery";
import { discard, discardAfter, moveOver, signWindowsFile, signedWindowsBytes } from "./windows-sign";
import { installFolderName, parseInstallerConfig, type SetupManifest } from "./setup/manifest";
import type { BuildOptions } from "./build";
import type { RustBuildOptions } from "./rust-build";
import { addOverlay } from "./src/exe-overlay";
import { runtimeHost } from "./src/host";
import { setupAppId } from "./src/install-record";

export interface SetupPackageOptions extends PackageOptions {
  /** Runtime of the installer executable (default: the one `tarve` runs on); none for a Rust app, whose installer is the app. */
  runtime?: "bun" | "node" | "txiki";
  /** Runtime binary for Windows (Node.js or txiki.js) when cross-building from another OS. */
  targetExecutable?: string;
  /**
   * Native subsystems of the installer's own runtime (default: core only; the wizard needs no more);
   * of the app for a Rust app (`--native-features`), whose installer is the app.
   */
  nativeFeatures?: string | readonly string[];
  smol?: boolean;
  /**
   * Bun's `--trim` for the installer (not the app it carries). Default on when the running Bun
   * supports it: the wizard's code is Tarve's own and runs trimmed (about a third smaller).
   */
  trim?: boolean;
  /** Where the installer's own window chrome and texts take their colour (`#RRGGBB`); default the Tarve theme. */
  accent?: string;
  /** Builds the wizard (default: tarve build); for tests. */
  buildApp?: (options: BuildOptions) => Promise<string>;
  /** Builds a Rust app as its own installer (default: rust-build.ts buildRust); for tests. */
  buildRust?: (options: RustBuildOptions) => Promise<string>;
}

/**
 * The setup manifest of an app: its metadata plus the `tarve.installer` field of its package.json (a
 * Rust app's Cargo.toml); `files` go beside the executable. `size` is what the wizard shows as the
 * space required (default: the executable's and the files').
 */
export function setupManifest(executable: string, metadata: AppMetadata, options: Pick<SetupPackageOptions, "entrypoint" | "protocols" | "fileTypes" | "accent">, files: readonly { name: string; path: string }[] = [], size?: number): SetupManifest {
  if (!metadata.version) throw new Error("tarve package --format setup needs --version (or \"version\" in package.json with a \"tarve\" field).");
  const found = appManifest(options.entrypoint ?? executable, findPackageRoot);
  const tarve = found?.manifest.tarve as Record<string, unknown> | undefined;
  const config = parseInstallerConfig(tarve?.installer);
  const associations = resolveAppAssociations(options.entrypoint ?? executable, {
    protocols: options.protocols ? [...options.protocols] : undefined,
    fileTypes: options.fileTypes ? [...options.fileTypes] : undefined,
  });
  const appId = metadata.appId ?? setupAppId(metadata.name);
  const homepage = config.homepage ?? (typeof found?.manifest.homepage === "string" ? found.manifest.homepage : undefined);
  const beside = files.map(file => ({ name: file.name, size: statSync(file.path).size }));
  return {
    name: metadata.name,
    version: metadata.version,
    appId,
    ...(metadata.publisher ? { publisher: metadata.publisher } : {}),
    ...(metadata.description ? { description: metadata.description } : {}),
    ...(homepage ? { homepage } : {}),
    executable: basename(executable),
    directory: installFolderName(config.directory ?? metadata.name),
    shortcutName: config.shortcutName ?? metadata.name,
    languages: [...config.languages],
    options: config.options,
    hooks: config.hooks,
    previous: config.previous,
    protocols: [...associations.protocols],
    fileTypes: [...associations.fileTypes],
    strings: config.strings,
    ...((options.accent ?? config.accent) ? { accent: options.accent ?? config.accent } : {}),
    files: beside,
    size: size ?? beside.reduce((total, file) => total + file.size, statSync(executable).size),
    icon: !!metadata.icon,
  };
}

/** The wizard's module: the TypeScript source in a checkout, the bundle in the npm package. */
function setupAppModule(): string {
  const source = join(import.meta.dirname, "setup", "app.tsx");
  if (existsSync(source)) return source;
  const bundled = join(import.meta.dirname, "setup-app.js");
  if (existsSync(bundled)) return bundled;
  throw new Error(`The installer app is missing from this Tarve package: ${bundled}`);
}

/** The installer entry module `tarve build` compiles: the wizard with the icon and manifest embedded. */
export function writeSetupEntry(directory: string, manifest: SetupManifest, icon: string | undefined): string {
  const lines = [
    `import { runSetup } from ${JSON.stringify(setupAppModule())};`,
    ...(icon ? [`import icon from ${JSON.stringify(icon)} with { type: "file" };`] : []),
    `const manifest = ${JSON.stringify(manifest)};`,
    // The app to install is the executable's overlay (src/exe-overlay.ts), not an embedded file:
    // the uninstaller is this executable without it.
    `process.exitCode = await runSetup(manifest, {${icon ? " icon " : ""}});`,
    "",
  ];
  const entry = join(directory, "setup-entry.ts");
  writeFileSync(entry, lines.join("\n"));
  return entry;
}

/** The installer's file name: `<App>-Setup-<version>-win32-<arch>.exe`. */
export function setupFileName(metadata: AppMetadata, arch: string): string {
  // Accents fold to their base letter: "Periféricos" is "Perifericos-Setup-…".
  const slug = (value: string) => value.normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "") || "app";
  return `${slug(metadata.name)}-Setup-${slug(metadata.version ?? "0")}-win32-${arch}.exe`;
}

/**
 * Builds the installer of a Windows executable (from `tarve build`). The installer is a Tarve
 * app of the same runtime as `tarve build` would use (`runtime`), so building it needs what
 * that build needs (Bun; or Node.js 26.10+ and, cross-building, the Windows Node binary; or
 * txiki.js). A Rust app's is the app itself (packageRustSetup).
 */
export async function packageSetup(options: SetupPackageOptions): Promise<PackageArtifact> {
  const cargo = rustManifestPath(options.entrypoint ?? options.executable);
  if (cargo !== undefined) return packageRustSetup(options, cargo);
  const executable = resolve(options.executable);
  if (!existsSync(executable)) throw new Error(`Executable not found: ${executable}. Build it first with tarve build.`);
  const info = executableInfo(executable);
  if (info.platform !== "win32") throw new Error("--format setup needs a Windows executable (tarve build --target windows-x64).");
  const metadata = resolveAppMetadata(options.entrypoint ?? executable, {
    name: options.name, version: options.version, description: options.description, publisher: options.publisher,
    copyright: options.copyright, icon: options.icon, appId: options.appId,
  });
  const sign = resolveWindowsSign(info, options);
  if (sign && options.runtime === "txiki") {
    throw new Error("A txiki.js installer cannot carry an Authenticode signature (its bytecode trailer must end the file): build the installer with --runtime bun or node to sign it, or leave signing off.");
  }
  const installerRuntime = options.runtime;
  const outDir = resolve(options.outDir ?? dirname(executable));
  mkdirSync(outDir, { recursive: true });
  const outfile = join(outDir, setupFileName(metadata, info.arch));
  // Nothing is left under the release name unless the whole installer, signed when asked, is.
  rmSync(outfile, { force: true });
  const staging = mkdtempSync(join(tmpdir(), "tarve-setup-build-"));
  let artifact: PackageArtifact;
  try {
    // The app is signed before it is embedded, the installer once the app rides in it.
    const app = sign ? signedWindowsBytes(readFileSync(executable), basename(executable), sign, options.signRunner) : readFileSync(executable);
    const runtime = goNativeRuntime(app, info, options.nativeLibrary);
    const beside = (runtime ? [runtime] : []).map(file => {
      if (!sign) return file;
      // The manifest records the size of each file the installer splits off: the signed one's.
      const path = join(staging, file.name);
      writeFileSync(path, signedWindowsBytes(readFileSync(file.path), file.name, sign, options.signRunner));
      return { name: file.name, path };
    });
    const manifest = setupManifest(executable, metadata, options, beside);
    let icon: string | undefined;
    if (metadata.icon) {
      icon = join(staging, "icon.png");
      writeFileSync(icon, appIconImages(metadata.icon).png);
    }
    const entry = writeSetupEntry(staging, manifest, icon);
    const { build, bunBuildSupports } = await import("./build");
    let trim = options.trim;
    if (trim === undefined) {
      try {
        trim = (installerRuntime ?? "bun") === "bun" && runtimeHost().kind === "bun" && bunBuildSupports("--trim");
      } catch { /* Left unset, build() makes the same check, warns that it failed and keeps the full runtime. */ }
    }
    const buildOptions: BuildOptions = {
      entrypoint: entry,
      outfile: join(staging, basename(outfile)),
      target: "windows-x64",
      name: `${metadata.name} Setup`,
      version: metadata.version,
      description: `${metadata.name} installer`,
      ...(metadata.publisher ? { publisher: metadata.publisher } : {}),
      ...(metadata.copyright ? { copyright: metadata.copyright } : {}),
      ...(metadata.icon ? { icon: metadata.icon } : {}),
      appId: `${manifest.appId}.Setup`,
      runtime: installerRuntime,
      targetExecutable: options.targetExecutable,
      nativeFeatures: options.nativeFeatures ?? "core",
      smol: options.smol,
      trim,
    };
    const built = await (options.buildApp ?? build)(buildOptions);
    // The app rides as an overlay after the wizard's own runtime image; the installed
    // Uninstall.exe is the wizard alone (writeWithoutOverlay), not a second copy of the app.
    writeFileSync(built, addOverlay(new Uint8Array(readFileSync(built)), gzipSync(Buffer.concat([app, ...beside.map(file => readFileSync(file.path))]), { level: 9 })));
    if (sign) signWindowsFile(built, sign, options.signRunner);
    const partial = `${outfile}.partial`;
    try {
      copyFileSync(built, partial);
      moveOver(partial, outfile);
    } catch (error) {
      discardAfter(error, partial);
    }
    artifact = {
      format: "setup",
      path: outfile,
      // Uninstall.exe is the wizard with the app cut off, which cuts the signature off with it.
      note: `installs per user into %LOCALAPPDATA%\\Programs\\${manifest.directory}; silent: ${basename(outfile)} /S [--dir=…]; ${sign ? `the installer and the app are signed with ${basename(sign.certificate)} (the Uninstall.exe it installs is not)` : installerRuntime === "txiki" ? "unsigned: a txiki.js installer cannot be signed" : "unsigned: set package.json tarve.windows.sign (or --certificate) to sign the installer and the app"}`,
    };
  } catch (error) {
    discardAfter(error, staging);
  }
  discard(staging);
  return artifact;
}

/**
 * The installer of a Rust app: the app itself, built from its crate (`cargo`) with the tarve
 * crate's installer feature and the setup manifest baked in (rust/tarve/src/installer), at
 * `executable`, which names the installed file too (and, without `outDir`, the folder the setup
 * goes to). That one executable is the setup (a copy, signed when asked, which signs the app it
 * installs), what the other formats pack and the update artifact: an update built without the
 * installer would leave Apps & features an entry that starts the app instead of removing it, so the
 * crate must declare the installer, which then goes into every build of it (rust-build.ts). The
 * Apps & features entry runs the installed copy with --tarve-uninstall.
 */
async function packageRustSetup(options: SetupPackageOptions, cargo: string): Promise<PackageArtifact> {
  if (options.runtime !== undefined) throw new Error(`--runtime ${options.runtime}: a Rust app's installer is the app itself (the tarve crate's installer feature), with no JavaScript runtime.`);
  const { buildRust, declaresInstaller } = await import("./rust-build");
  if (!declaresInstaller(rustPackage(cargo))) {
    throw new Error(`${cargo} has no [package.metadata.tarve.installer] table. A crate shipped as a setup builds the installer into every build, tarve build's too: an update built without it would leave installed copies unable to uninstall. Add these lines to it (an empty table takes the defaults):\n\n[package.metadata.tarve.installer]\n`);
  }
  const executable = resolve(options.executable);
  const overrides = {
    name: options.name, version: options.version, description: options.description, publisher: options.publisher,
    copyright: options.copyright, icon: options.icon, appId: options.appId,
  };
  const metadata = resolveAppMetadata(cargo, overrides);
  const arch = "x64";
  const sign = resolveWindowsSign({ platform: "win32", arch }, { ...options, entrypoint: cargo });
  // The wizard shows its own file's size as the space required: the manifest is inside that file.
  const manifest = setupManifest(executable, metadata, { ...options, entrypoint: cargo }, [], 0);
  const outDir = resolve(options.outDir ?? dirname(executable));
  mkdirSync(outDir, { recursive: true });
  const outfile = join(outDir, setupFileName(metadata, arch));
  // Nothing is left under the release name unless the whole installer, signed when asked, is.
  rmSync(outfile, { force: true });
  const features = options.nativeFeatures;
  const built = await (options.buildRust ?? buildRust)({
    entrypoint: cargo, outfile: executable, target: "windows-x64",
    nativeFeatures: typeof features === "string" || features === undefined ? features : features.join(","),
    ...overrides, setup: manifest,
  });
  // A signed copy, as the other formats sign theirs: the built executable stays as it was.
  const partial = `${outfile}.partial`;
  try {
    if (sign) writeFileSync(partial, signedWindowsBytes(readFileSync(built), basename(built), sign, options.signRunner));
    else copyFileSync(built, partial);
    moveOver(partial, outfile);
  } catch (error) {
    discardAfter(error, partial);
  }
  return {
    format: "setup",
    path: outfile,
    note: `installs per user into %LOCALAPPDATA%\\Programs\\${manifest.directory}; silent: ${basename(outfile)} /S [--dir=…]; it is ${built} itself, the executable the other formats pack and the windows-x64 update artifact (so updated copies still uninstall); ${sign ? `signed with ${basename(sign.certificate)}` : "unsigned: set tarve.windows.sign (or --certificate) to sign it"}`,
  };
}
