// `tarve build|run|dev` of a Rust app (a crate depending on rust/tarve): Cargo builds one
// executable with the native runtime linked in, no library beside it and no JavaScript. Node.js and
// Bun alike: node: modules only.
import { spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { assertWritable } from "./build";
import { nativeReleaseProfile } from "./native-features";
import { appIconImages, resolveAppMetadata, runtimeMetadata, writeLinuxDesktopEntry, type AppMetadata, type AppMetadataOverrides } from "./package-metadata";
import { cargoBuild, cargoMetadata, chosenBuildTarget, devLinker, inputKey, RUST_TRIPLES, rustBinary, rustFeatures, rustInputs, rustManifestPath, rustPackage, rustTargetInstalled, tarveDependency, type CargoPackage, type RustInputs } from "./rust-app";
import { rustHot } from "./rust-hot";
import { linkCommand, linkEnvironment, linkScript, readLinkReports } from "./rust-link";
import type { SetupManifest } from "./setup/manifest";
import { pngSize } from "./src/png";
import { restartOnChange, superviseStop } from "./supervise";
import { hostBuildTarget, isBuildTarget, targetConfig, type BuildTarget, type TargetConfig } from "./targets";
import { brandWindowsExecutable, importedDlls, windowsDll } from "./windows-executable";

export interface RustBuildOptions extends AppMetadataOverrides {
  /** The crate's directory or its Cargo.toml. */
  entrypoint: string;
  outfile?: string;
  /** windows-x64 or linux-x64 (default: this machine's). */
  target?: string;
  /** `--native-features`: heavy subsystems on top of Cargo.toml's (rust-app.ts `rustFeatures`). */
  nativeFeatures?: string;
  /**
   * Builds the app as its own Windows installer, with this setup manifest (setup-build.ts
   * packageRustSetup); a Windows build of a crate that declares an installer is one by default.
   */
  setup?: SetupManifest;
}

/** A Rust app entry's Cargo.toml, package and binary. */
export function rustApp(entrypoint: string) {
  const manifest = rustManifestPath(entrypoint);
  if (!manifest) throw new Error(`${entrypoint} is not a Rust app: pass the crate's directory or its Cargo.toml.`);
  const pkg = rustPackage(manifest);
  return { manifest, pkg, bin: rustBinary(pkg) };
}

/** The Rust target triple of a build target; macOS (a .app bundle) is not built for Rust apps yet. */
export function rustTriple(target: string): string {
  if (!isBuildTarget(target)) throw new Error(`Unsupported target for a Rust app: ${target}. Expected windows-x64 or linux-x64.`);
  const triple = RUST_TRIPLES[target];
  if (!triple) throw new Error(`--target ${target}: Rust apps build for windows-x64 and linux-x64; a macOS .app bundle of a Rust app is not supported yet.`);
  return triple;
}

/** What Cargo needs to cross-build `triple` from `host`, after its own error. */
export function crossBuildHint(host: BuildTarget | undefined, target: BuildTarget, triple: string): string {
  const variable = triple.toUpperCase().replaceAll("-", "_");
  const needs = targetConfig(target).platform === "win32"
    ? `the MSVC linker and the Windows SDK libraries for ${triple} (cargo-xwin provides them)`
    : `a linker and C compiler for ${triple} (CARGO_TARGET_${variable}_LINKER, CC_${triple.replaceAll("-", "_")}) and a Linux sysroot with the system libraries the runtime links`;
  return `Cross-building ${target} from ${host ?? `${process.platform}-${process.arch}`} needs ${needs}; or build on ${targetConfig(target).platform === "win32" ? "Windows" : "Linux (WSL works)"}.`;
}

/**
 * `tarve build` of a Rust app: `cargo build` with the release profile (TARVE_NATIVE_PROFILE=release-dev:
 * the thin-LTO one the template defines) and the app's metadata baked in (`bakedMetadata`), then the
 * executable copied to `outfile` and, on Windows, made a GUI program (no console) with the app's
 * icon and version details. A Windows app shows that icon from its resources
 * (`TARVE_APP_ICON_RESOURCE`) instead of pixels build.rs bakes in.
 */
export async function buildRust(options: RustBuildOptions): Promise<string> {
  const { manifest, pkg, bin } = rustApp(options.entrypoint);
  const host = hostBuildTarget();
  const target = options.target ?? host;
  if (!target) throw new Error(`Tarve builds no executable for ${process.platform}-${process.arch}: pass --target windows-x64 or linux-x64.`);
  const triple = rustTriple(target);
  const config = targetConfig(target as BuildTarget);
  const cross = target !== host;
  if (cross && !rustTargetInstalled(triple)) throw new Error(`The Rust target ${triple} is not installed: rustup target add ${triple}`);
  const metadata = resolveAppMetadata(manifest, { name: options.name, version: options.version, description: options.description, publisher: options.publisher, copyright: options.copyright, icon: options.icon, appId: options.appId });
  if (metadata.icon) appIconImages(metadata.icon);
  const features = rustFeatures(pkg, options.nativeFeatures);
  console.log(features.report);
  const outfile = rustOutfile(options.outfile, metadata, target as BuildTarget);
  mkdirSync(dirname(outfile), { recursive: true });
  assertWritable(outfile);
  // A crate that declares an installer carries it in every Windows build: what is built here is then
  // what its setup installs and the update artifact that keeps the installed copy its own uninstaller.
  const declared = !options.setup && config.platform === "win32" && declaresInstaller(pkg);
  const setupBuild = options.setup || declared ? await import("./setup-build") : undefined;
  const manifestOfSetup = options.setup ?? (declared ? setupBuild?.setupManifest(outfile, metadata, { entrypoint: manifest }, [], 0) : undefined);
  if (declared) console.log(`Windows installer built in ([package.metadata.tarve.installer]): under its own name this executable is the app, as ${setupBuild!.setupFileName(metadata, "x64")} its setup; it is the update artifact`);
  const setup = manifestOfSetup && setupBuild && rustSetupBuild(manifest, pkg, bin, manifestOfSetup, setupBuild.setupFileName(metadata, "x64"));
  const order = cross || target !== "windows-x64" ? undefined : rustLinkOrder(manifest);
  let executable: string;
  try {
    ({ executable } = await cargoBuild({ manifest, bin, profile: nativeReleaseProfile(), triple: cross ? triple : undefined, args: [...features.args, ...setup?.args ?? []], linker: order?.linker, rustc: order ? ["-C", "linker-flavor=msvc"] : undefined, env: { ...bakedMetadata(manifest, bin, metadata), ...config.platform === "win32" && metadata.icon ? { TARVE_APP_ICON_RESOURCE: "1" } : {}, ...setup?.env, ...order?.env } }));
  } catch (error) {
    if (!cross) throw error;
    throw new Error(`${(error as Error).message}\n${crossBuildHint(host, target as BuildTarget, triple)}`);
  }
  for (const report of order ? readLinkReports(order.report) : []) if (report.notice) console.warn(report.notice);
  installRustExecutable(executable, outfile, metadata, config.platform);
  return outfile;
}

/**
 * How `tarve build` links a Windows x64 app built on Windows x64: through tarve-link.cmd
 * (rust-link.ts), rust-lld putting first what an app runs up to its first frame
 * (rust-app-link-order.keys, made at Tarve's release), when the toolchain has rust-lld and the user
 * chose no linker (`devLinker`), Cargo builds for x86_64-pc-windows-msvc and the target folder's path
 * holds no %. Linux, cross builds, other targets and Windows on arm64 link as Cargo does.
 */
export function rustLinkOrder(manifest: string, env: NodeJS.ProcessEnv = process.env): { linker: string; report: string; env: Record<string, string> } | undefined {
  const chosen = chosenBuildTarget(manifest, env);
  if ((chosen && chosen !== "x86_64-pc-windows-msvc") || devLinker(manifest, env) !== "rust-lld" || process.arch !== "x64") return undefined;
  // The keys sit beside this file too: in packages/core, and in dist/npm in the package.
  const script = linkScript(import.meta.dirname);
  if (!script) return undefined;
  const folder = join(cargoMetadata(manifest).target_directory, "tarve");
  const linker = linkCommand(folder);
  if (!linker) return undefined;
  const report = join(folder, "link-report.jsonl");
  rmSync(report, { force: true });
  return { linker, report, env: linkEnvironment(script, join(import.meta.dirname, "rust-app-link-order.keys"), report) };
}

/** The executable `buildRust` writes: `outfile`, else dist/<App name> with the target's suffix. */
export function rustOutfile(outfile: string | undefined, metadata: AppMetadata, target: BuildTarget): string {
  return resolve(outfile ?? `dist/${metadata.name}${targetConfig(target).executableSuffix}`);
}

/** Whether the crate's `[package.metadata.tarve]` has an `installer` table (empty counts). */
export function declaresInstaller(pkg: CargoPackage): boolean {
  const tarve = pkg.metadata?.tarve;
  return typeof tarve === "object" && tarve !== null && (tarve as Record<string, unknown>).installer !== undefined;
}

/**
 * What makes `cargo build` of a Rust app its own Windows installer: the tarve crate's installer
 * feature and the variables rust/tarve build.rs bakes in, the setup manifest (in a file of
 * `<target>/tarve/<bin>/` rewritten only when it changes), the installed executable's name, the
 * setup's (`setupFile`) and the app's, by which the executable tells the setup from the app.
 */
export function rustSetupBuild(manifest: string, pkg: CargoPackage, bin: string, setup: SetupManifest, setupFile: string): { args: string[]; env: Record<string, string> } {
  const folder = join(cargoMetadata(manifest).target_directory, "tarve", bin);
  const tarve = tarveDependency(pkg);
  return {
    args: ["--features", `${tarve.rename ?? tarve.name}/installer`],
    env: {
      TARVE_SETUP_MANIFEST_FILE: writeChanged(join(folder, "setup-manifest.json"), Buffer.from(JSON.stringify(setup))),
      TARVE_SETUP_EXECUTABLE: setup.executable,
      TARVE_SETUP_FILE: setupFile,
      TARVE_SETUP_NAME: setup.name,
    },
  };
}

/** The longest side of the icon the runtime keeps (native/src/runtime.rs `ICON_SIDE`). */
const ICON_SIDE = 256;

/**
 * What `tarve build` bakes into a Rust app (rust/tarve build.rs `app_metadata`): the variables naming
 * its metadata (`TARVE_APP_METADATA`'s packaged form, without the icon, which the second file
 * gives) and its icon, files in `<target>/tarve/<bin>/` rewritten only when their content changes, so
 * an unchanged app is not rebuilt. The icon is the app's PNG as it is when the runtime would not
 * shrink it, else the PNG the build makes of it (an ICO's largest; a larger PNG scaled to 256 px,
 * which Bun's and Node's zlib encode differently).
 */
export function bakedMetadata(manifest: string, bin: string, metadata: AppMetadata): Record<string, string> {
  const folder = join(cargoMetadata(manifest).target_directory, "tarve", bin);
  const env: Record<string, string> = { TARVE_APP_METADATA_FILE: writeChanged(join(folder, "app-metadata.json"), Buffer.from(runtimeMetadata(metadata, undefined, true))) };
  if (metadata.icon) {
    const icon = new Uint8Array(readFileSync(metadata.icon));
    const size = pngSize(icon);
    env.TARVE_APP_ICON_FILE = writeChanged(join(folder, "app-icon.png"), size && Math.max(size.width, size.height) <= ICON_SIDE ? icon : appIconImages(metadata.icon).png);
  }
  return env;
}

/** Writes `bytes` to `path` unless it holds them already (its modification time is Cargo's fingerprint); returns `path`. */
export function writeChanged(path: string, bytes: Uint8Array): string {
  if (!existsSync(path) || !Buffer.from(bytes).equals(readFileSync(path))) {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, bytes);
  }
  return path;
}

/**
 * Cargo's executable as `tarve build` delivers it: copied to `outfile`; on Windows a GUI program
 * (no console) with the app's icon and version details that loads the DLLs it imports from
 * System32 alone when Windows supplies them all (`systemImportsOnly`), on Linux with a desktop
 * entry when the app has an icon or id.
 */
export function installRustExecutable(executable: string, outfile: string, metadata: AppMetadata, platform: TargetConfig["platform"]): void {
  const images = metadata.icon ? appIconImages(metadata.icon) : undefined;
  copyFileSync(executable, outfile);
  if (platform === "win32") {
    brandWindowsExecutable(outfile, {
      name: metadata.name, version: metadata.version ?? "0.0.0", filename: basename(outfile),
      description: metadata.description, publisher: metadata.publisher, copyright: metadata.copyright, ico: images?.ico,
      systemImports: systemImportsOnly(outfile),
    });
  }
  if (platform === "linux" && (metadata.icon || metadata.appId)) writeLinuxDesktopEntry(outfile, metadata, images?.png);
}

/**
 * Whether every DLL a Rust app's executable imports is one Windows supplies (`windowsDll`, which
 * asks this machine, so false off Windows): then Windows loads them from System32 alone. One the
 * app ships beside itself keeps the usual search, which looks beside the executable first.
 */
function systemImportsOnly(executable: string): boolean {
  if (process.platform !== "win32") return false;
  const own = importedDlls(readFileSync(executable)).filter(dll => !windowsDll(dll));
  if (own.length) console.warn(`${basename(executable)} imports ${own.join(", ")}, which Windows does not supply: Windows keeps looking for the DLLs it imports beside the executable first.`);
  return own.length === 0;
}

/** Runs `executable` with the terminal's stdio until it exits; resolves with its exit code. */
function runExecutable(executable: string, args: readonly string[], env: NodeJS.ProcessEnv): Promise<number> {
  return new Promise((resolveCode, reject) => {
    const child = spawn(executable, [...args], { stdio: "inherit", env });
    const unsupervise = superviseStop(child);
    child.once("error", error => { unsupervise(); reject(error); });
    child.once("exit", (code, signal) => { unsupervise(); resolveCode(code ?? (signal ? 1 : 0)); });
  });
}

export interface RustRunOptions {
  entrypoint: string;
  /** What follows `--`: the app's own arguments. */
  args: readonly string[];
  nativeFeatures?: string;
}

/** `tarve run` of a Rust app: Cargo's debug build, as `cargo run` makes it (its binary linked by `devLinker`'s pick), run from the working directory. */
export async function runRust(options: RustRunOptions): Promise<number> {
  const { manifest, pkg, bin } = rustApp(options.entrypoint);
  const { executable } = await cargoBuild({ manifest, bin, args: rustFeatures(pkg, options.nativeFeatures).args, linker: devLinker(manifest) });
  return runExecutable(executable, options.args, process.env);
}

/**
 * `tarve dev` of a Rust app: a debug build runs, and a save of one of its inputs (rust-app.ts
 * `rustInputs`: what Cargo's dep-info lists, the manifests, the lock file) rebuilds it; a build that
 * succeeds replaces the running app, one that fails leaves it running.
 */
export async function devRust(options: RustRunOptions): Promise<number> {
  const { manifest, pkg, bin } = rustApp(options.entrypoint);
  const args = rustFeatures(pkg, options.nativeFeatures).args;
  const linker = devLinker(manifest);
  const { rename, name } = tarveDependency(pkg);
  const hot = rustHot(manifest, rename ?? name);
  try {
    return await rustDevLoop(hot.steps({
      build: async () => (await cargoBuild({ manifest, bin, args: [...args, ...hot.args], linker, onMessage: hot.message })).executable,
      inputs: executable => rustInputs(executable, manifest),
      start: (executable, env) => spawn(executable, [...options.args], { stdio: "inherit", env: { ...process.env, ...env } }),
    }));
  } finally {
    hot.close();
  }
}

/** The steps of `tarve dev` of a Rust app (rustDevLoop). */
export interface RustDevSteps {
  /** Builds the app; resolves to the executable Cargo wrote, rejects on a compile error. */
  build(): Promise<string>;
  /** The inputs a save of which rebuilds the app, for the executable just built. */
  inputs(executable: string): RustInputs;
  /** Starts the app from `executable` (a copy of a build) with `env` added to its environment. */
  start(executable: string, env: NodeJS.ProcessEnv): ChildProcess;
  /** Before a rebuild (rust-hot.ts): true when the running app took the saved edits itself; `rebuild` asks for one later. */
  hot?(rebuild: () => void): Promise<boolean>;
}

/**
 * Builds and starts the app, then rebuilds it on each save of one of its inputs: a build that
 * succeeds restarts the app on it, one that fails leaves the running app as it is. The app runs
 * from a copy of each build, which Windows locks while it runs, so Cargo can write the next one; a
 * copy goes once no app runs from it and a newer build is there. A save comes in as `build` then a restart: in-process hot reload would swap the new code into the
 * running app there instead. Resolves with the exit code of an app that ended without a save.
 */
export async function rustDevLoop(steps: RustDevSteps): Promise<number> {
  const { watchSaves } = await import("./android-dev");
  const temporary = mkdtempSync(join(tmpdir(), "tarve-rust-dev-"));
  let builds = 0;
  let current: string | undefined;
  /** The copies an app runs from. */
  const running = new Set<string>();
  // Windows may hold a copy a moment after its app ended: the cleanup below takes one left then.
  const drop = (copy: string) => void rm(dirname(copy), { recursive: true, force: true }).catch(() => {});
  const keep = (executable: string) => {
    const copy = join(temporary, String(++builds), basename(executable));
    mkdirSync(dirname(copy), { recursive: true });
    copyFileSync(executable, copy);
    if (current !== undefined && !running.has(current)) drop(current);
    return copy;
  };
  try {
    const first = await steps.build();
    current = keep(first);
    let inputs: RustInputs = steps.inputs(first);
    let swap: (() => void) | undefined;
    let building = false;
    let saved = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const rebuild = async () => {
      if (building) return;
      building = true;
      while (saved) {
        saved = false;
        if (await steps.hot?.(request)) continue;
        const at = performance.now();
        try {
          const built = await steps.build();
          current = keep(built);
          inputs = steps.inputs(built);
          saves.update();
          console.log(`tarve dev: rebuilt in ${Math.round(performance.now() - at)} ms; restarting the app`);
          swap?.();
        } catch (error) {
          console.error(`tarve dev: ${(error as Error).message}\ntarve dev: the app keeps running the last good build.`);
        }
      }
      building = false;
    };
    const request = () => {
      saved = true;
      clearTimeout(timer);
      timer = setTimeout(() => void rebuild(), 30);
    };
    const saves = watchSaves(() => inputs.roots, (root, file) => inputs.files.has(inputKey(join(root, file))), request);
    console.log(`tarve dev: watching ${inputs.files.size} inputs under ${inputs.roots.join(", ")} (Ctrl+C to stop)`);
    try {
      return await restartOnChange(dev => {
        const copy = current!;
        const child = steps.start(copy, { ...dev, TARVE_DEV: process.env.TARVE_DEV ?? "1" });
        running.add(copy);
        // An app that ends with an error (a panic: 101) waits for the next good build, as a JavaScript app that throws does.
        child.once("exit", code => {
          if (code !== null && code !== 0 && dev.TARVE_DEV_FAILURE) writeFileSync(dev.TARVE_DEV_FAILURE, String(code));
          running.delete(copy);
          // The current build's copy is kept: the next build drops it when no app runs from it.
          if (copy !== current) drop(copy);
        });
        return child;
      }, changed => {
        swap = changed;
        return () => { swap = undefined; };
      });
    } finally {
      saves.close();
      clearTimeout(timer);
    }
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
}
