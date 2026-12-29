// Rust apps (crates depending on rust/tarve): one executable with the native runtime linked in.
// What Cargo says about them (`cargo metadata`, its build messages and dep-info files) is read
// here; rust-build.ts builds, runs and reloads them. Node.js and Bun alike: node: modules only.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve, sep } from "node:path";
import type { AndroidAbi } from "./android-build";
import type { BuildTarget } from "./targets";

/** The `[package.metadata.tarve]` table of a Rust app, shaped as the package.json fields Tarve reads. */
export interface RustAppManifest {
  /** The crate's directory: paths in `[package.metadata.tarve]` are relative to it. */
  root: string;
  /** `version`, `description`, `author`, `license`, `homepage` and `tarve`, as in a package.json. */
  manifest: Record<string, unknown>;
  /** The binary's name: the app's name when `[package.metadata.tarve]` sets none. */
  name: string;
}

export interface CargoTarget { name: string; kind: string[]; src_path: string }
export interface CargoDependency { name: string; rename?: string | null; kind?: string | null; features: string[] }
export interface CargoPackage {
  name: string;
  version: string;
  description?: string | null;
  authors?: string[];
  license?: string | null;
  homepage?: string | null;
  manifest_path: string;
  metadata?: Record<string, unknown> | null;
  targets: CargoTarget[];
  dependencies: CargoDependency[];
  default_run?: string | null;
}
export interface CargoMetadata { packages: CargoPackage[]; target_directory: string; workspace_root: string }

/** The heavy subsystems the `tarve` crate leaves out unless the app turns their feature on. */
export const RUST_NATIVE_FEATURES = ["syntax", "markdown", "net", "media", "scene3d"] as const;
export type RustNativeFeature = typeof RUST_NATIVE_FEATURES[number];

/** The Rust target each build target compiles for. */
export const RUST_TRIPLES: Partial<Record<BuildTarget, string>> = {
  "windows-x64": "x86_64-pc-windows-msvc",
  "linux-x64": "x86_64-unknown-linux-gnu",
};

/** The Rust target of each Android ABI (rust-android.ts). */
export const RUST_ANDROID_TRIPLES: Record<AndroidAbi, string> = { "arm64-v8a": "aarch64-linux-android", x86_64: "x86_64-linux-android" };

function isDirectory(path: string): boolean {
  try { return statSync(path).isDirectory(); } catch { return false; }
}

/**
 * The Cargo.toml of a Rust app entry: the Cargo.toml itself, or a directory holding one and no
 * package.json (a directory with both stays a JavaScript project's); undefined otherwise.
 */
export function rustManifestPath(entrypoint: string): string | undefined {
  const path = resolve(entrypoint);
  if (basename(path) === "Cargo.toml") return path;
  if (isDirectory(path) && existsSync(join(path, "Cargo.toml")) && !existsSync(join(path, "package.json"))) return join(path, "Cargo.toml");
  return undefined;
}

export function isRustApp(entrypoint: string): boolean {
  return rustManifestPath(entrypoint) !== undefined;
}

const RUSTUP = "install Rust from https://rustup.rs";

/** Runs `cargo` (or `rustup`) to completion; a missing toolchain is an error that says how to get it. */
export function runRustTool(command: "cargo" | "rustup" | "rustc", args: readonly string[], cwd?: string): string {
  const result = spawnSync(command, [...args], { cwd, encoding: "utf8", maxBuffer: 256 << 20, windowsHide: true });
  if (result.error) {
    if ((result.error as NodeJS.ErrnoException).code === "ENOENT") throw new Error(`${command} was not found: Rust apps need the Rust toolchain (${RUSTUP}).`);
    throw result.error;
  }
  if (result.status !== 0) throw new Error(`${command} ${args.join(" ")} failed: ${(result.stderr || result.stdout).trim()}`);
  return result.stdout;
}

const metadataCache = new Map<string, CargoMetadata>();

/** `cargo metadata --no-deps` of the workspace holding `manifest` (read once per process). */
export function cargoMetadata(manifest: string): CargoMetadata {
  const cached = metadataCache.get(manifest);
  if (cached) return cached;
  if (!existsSync(manifest)) throw new Error(`Cargo.toml not found: ${manifest}`);
  const metadata = JSON.parse(runRustTool("cargo", ["metadata", "--format-version", "1", "--no-deps", "--manifest-path", manifest], dirname(manifest))) as CargoMetadata;
  metadataCache.set(manifest, metadata);
  return metadata;
}

/** Each package's versions in a Cargo.lock, by name. */
export function lockVersions(lock: string): Map<string, string[]> {
  const versions = new Map<string, string[]>();
  for (const [, name, version] of lock.matchAll(/^\[\[package\]\]\r?\nname = "([^"]+)"\r?\nversion = "([^"]+)"/gm)) {
    versions.set(name!, [...versions.get(name!) ?? [], version!]);
  }
  return versions;
}

/** A crate the app's lock builds in more versions than the lock Tarve was tested with. */
export interface ExtraVersion { name: string; versions: string[]; tarve: string[] }

/**
 * The crates `appLock` builds twice (or more) where Tarve's own lock, its tested versions, builds
 * them fewer times: each version more is more code in the executable.
 */
export function extraVersions(appLock: string, tarveLock: string): ExtraVersion[] {
  const tarve = lockVersions(tarveLock);
  return [...lockVersions(appLock)]
    .filter(([name, versions]) => versions.length > 1 && tarve.has(name) && versions.length > tarve.get(name)!.length)
    .map(([name, versions]) => ({ name, versions, tarve: tarve.get(name)! }));
}

/**
 * The Cargo.lock Tarve was tested with: that of the workspace the app's `tarve` crate comes from
 * (a checkout's rust/, or Cargo's checkout of the git tag); undefined when Cargo knows no such lock.
 */
export function tarveLockPath(manifest: string): string | undefined {
  const metadata = JSON.parse(runRustTool("cargo", ["metadata", "--format-version", "1", "--manifest-path", manifest], dirname(manifest))) as CargoMetadata;
  const tarve = metadata.packages.find(item => item.name === "tarve" && !samePath(item.manifest_path, manifest));
  const lock = tarve && join(dirname(dirname(tarve.manifest_path)), "Cargo.lock");
  return lock && existsSync(lock) ? lock : undefined;
}

const samePath = (a: string, b: string) => process.platform === "win32" ? resolve(a).toLowerCase() === resolve(b).toLowerCase() : resolve(a) === resolve(b);

/** The package `manifest` declares (not a virtual workspace's root). */
export function rustPackage(manifest: string): CargoPackage {
  const found = cargoMetadata(manifest).packages.find(item => samePath(item.manifest_path, manifest));
  if (!found) throw new Error(`${manifest} declares no [package] (a workspace root?): pass the app crate's directory or its Cargo.toml.`);
  return found;
}

/** The binary the app builds to: its only one, else its `default-run`. */
export function rustBinary(pkg: CargoPackage): string {
  const bins = pkg.targets.filter(target => target.kind.includes("bin")).map(target => target.name);
  if (bins.length === 1) return bins[0]!;
  if (pkg.default_run && bins.includes(pkg.default_run)) return pkg.default_run;
  if (!bins.length) throw new Error(`${pkg.manifest_path} has no binary (src/main.rs): a Rust app is one.`);
  throw new Error(`${pkg.manifest_path} has several binaries (${bins.join(", ")}): set default-run in [package] to the app's.`);
}

/**
 * A Rust app's metadata source: `[package]` (version, description, authors, license, homepage)
 * and `[package.metadata.tarve]`, which takes the package.json `tarve` field's keys (name, appId,
 * icon, publisher, copyright, protocols, fileTypes, installer, linux, windows, jumpList, ...).
 * The crate is the app, so its version always applies (a package.json's needs a `tarve` field).
 */
export function rustAppManifest(manifest: string): RustAppManifest {
  const pkg = rustPackage(manifest);
  const tarve = pkg.metadata?.tarve;
  if (tarve !== undefined && (!tarve || typeof tarve !== "object" || Array.isArray(tarve))) throw new TypeError("Cargo.toml [package.metadata.tarve] must be a table");
  return {
    root: dirname(manifest),
    name: rustBinary(pkg),
    manifest: {
      version: pkg.version,
      ...(pkg.description ? { description: pkg.description } : {}),
      ...(pkg.authors?.length ? { author: pkg.authors[0] } : {}),
      ...(pkg.license ? { license: pkg.license } : {}),
      ...(pkg.homepage ? { homepage: pkg.homepage } : {}),
      tarve: tarve ?? {},
    },
  };
}

/** The app's normal dependency on the `tarve` crate. */
export function tarveDependency(pkg: CargoPackage): CargoDependency {
  const dependency = pkg.dependencies.find(item => item.name === "tarve" && (item.kind ?? "normal") === "normal");
  if (!dependency) throw new Error(`${pkg.manifest_path} does not depend on the tarve crate (rust/tarve): add it under [dependencies].`);
  return dependency;
}

export interface RustFeatures {
  /** Every heavy subsystem the build has: Cargo.toml's and the flag's. */
  features: RustNativeFeature[];
  /** Cargo arguments turning on what Cargo.toml does not. */
  args: string[];
  /** The line `tarve build` prints. */
  report: string;
}

/**
 * The `tarve` crate's heavy subsystems for a build: those the app's Cargo.toml turns on, plus
 * `--native-features` (a list or `all`; `auto` and `core` add none). Cargo features only add, so
 * Cargo.toml's stay on. No element of the Rust API needs one of them on its own yet: `auto` is
 * Cargo.toml's choice.
 */
export function rustFeatures(pkg: CargoPackage, flag: string | undefined): RustFeatures {
  const dependency = tarveDependency(pkg);
  const declared = RUST_NATIVE_FEATURES.filter(feature => dependency.features.includes(feature));
  const names = (flag ?? "auto").split(",").map(name => name.trim()).filter(Boolean);
  let requested: RustNativeFeature[];
  if (names.length === 1 && names[0] === "all") requested = [...RUST_NATIVE_FEATURES];
  else if (names.length === 1 && ["auto", "core", "none"].includes(names[0]!)) requested = [];
  else {
    for (const name of names) {
      if (name === "vello-gpu") throw new Error("--native-features vello-gpu: the tarve crate turns it on for Linux by itself and Windows draws without it.");
      if (name === "images" || name === "svg") throw new Error(`--native-features ${name}: a Rust app links the image decoders and the SVG renderer as it uses them (an image or SVG in its markup, tarve::host::install_image_codecs()), with no feature to turn on.`);
      if (!(RUST_NATIVE_FEATURES as readonly string[]).includes(name)) throw new Error(`Unknown native feature for a Rust app: ${name}. Expected all, auto, core or a list of ${RUST_NATIVE_FEATURES.join(", ")}.`);
    }
    requested = RUST_NATIVE_FEATURES.filter(feature => names.includes(feature));
  }
  const added = requested.filter(feature => !declared.includes(feature));
  const features = RUST_NATIVE_FEATURES.filter(feature => declared.includes(feature) || added.includes(feature));
  const crate = dependency.rename ?? dependency.name;
  const sources = [
    ...declared.length ? [`Cargo.toml: ${declared.join(", ")}`] : [],
    ...added.length ? [`--native-features: ${added.join(", ")}`] : [],
  ];
  const kept = names[0] === "core" || names[0] === "none" ? declared : [];
  return {
    features,
    args: added.length ? ["--features", added.map(feature => `${crate}/${feature}`).join(",")] : [],
    report: `Native features: ${features.length ? `${features.join(", ")} (${sources.join("; ")})` : "core only"}${kept.length ? `; --native-features core cannot turn off what Cargo.toml turns on (${kept.join(", ")})` : ""}`,
  };
}

/** Whether rustup has the standard library of `triple` (true without rustup: Cargo then says). */
export function rustTargetInstalled(triple: string): boolean {
  const result = spawnSync("rustup", ["target", "list", "--installed"], { encoding: "utf8", windowsHide: true });
  if (result.error || result.status !== 0) return true;
  return result.stdout.split(/\r?\n/).some(line => line.trim() === triple);
}

/** The Cargo configuration files that apply in `directory`, most specific first (Cargo's own search). */
export function cargoConfigFiles(directory: string, env: NodeJS.ProcessEnv = process.env): string[] {
  const files: string[] = [];
  for (let at = resolve(directory); ; at = dirname(at)) {
    files.push(join(at, ".cargo", "config.toml"), join(at, ".cargo", "config"));
    if (dirname(at) === at) break;
  }
  const home = env.CARGO_HOME ?? join(homedir(), ".cargo");
  files.push(join(home, "config.toml"), join(home, "config"));
  return [...new Set(files)].filter(existsSync);
}

/**
 * Whether the user chose a linker Cargo hands rustc: `linker` in a Cargo configuration that applies
 * to the crate (outside comments), a `CARGO_TARGET_<triple>_LINKER` variable, or a `-C linker`
 * among the rustflags variables.
 */
export function userLinkerConfigured(manifest: string, env: NodeJS.ProcessEnv = process.env): boolean {
  const flags = Object.entries(env).filter(([key]) => /^(RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|CARGO_TARGET_[A-Z0-9_]+_RUSTFLAGS)$/.test(key));
  if (Object.keys(env).some(key => /^CARGO_TARGET_[A-Z0-9_]+_LINKER$/.test(key)) || flags.some(([, value]) => value?.includes("linker"))) return true;
  return cargoConfigFiles(dirname(manifest), env).some(file => cargoConfigCode(file).some(line => /\blinker\b/.test(line)));
}

/**
 * The target Cargo builds a crate for when no --target is given and the user chose one:
 * CARGO_BUILD_TARGET, else true for a `build.target` in a Cargo configuration that applies to the
 * crate (outside comments); undefined for the host's.
 */
export function chosenBuildTarget(manifest: string, env: NodeJS.ProcessEnv = process.env): string | true | undefined {
  if (env.CARGO_BUILD_TARGET) return env.CARGO_BUILD_TARGET;
  const key = /(?:^|[^\w-])["']?target["']?\s*=/;
  return cargoConfigFiles(dirname(manifest), env).some(file => {
    let table = "";
    return cargoConfigCode(file).some(line => {
      const header = /^\s*\[([^\]]*)\]/.exec(line);
      if (header) table = header[1]!.replace(/["'\s]/g, "");
      else if (table === "build" ? key.test(line) : /\bbuild["']?\s*(?:\.\s*["']?target["']?\s*=|=\s*\{.*(?:^|[^\w-])target\s*=)/.test(line)) return true;
      return false;
    });
  }) || undefined;
}

/** The lines of a Cargo configuration file without their comments. */
function cargoConfigCode(file: string): string[] {
  return readFileSync(file, "utf8").split(/\r?\n/).map(line => /^(?:[^"'#]|"(?:[^"\\]|\\.)*"|'[^']*')*/.exec(line)![0]);
}

/**
 * The linker of `tarve run|dev`'s debug builds: on Windows rust-lld, the toolchain's own (a
 * one-line edit of the template app rebuilt in 2.7 s instead of 3.3 s with link.exe), unless the
 * user chose one or the toolchain has none; given to the app's binary alone, so dependencies and
 * build scripts stay as `cargo run` builds them.
 * Elsewhere undefined: rustc links x86_64 Linux with LLD by itself (Rust 1.90+).
 */
export function devLinker(manifest: string, env: NodeJS.ProcessEnv = process.env): string | undefined {
  if (process.platform !== "win32" || userLinkerConfigured(manifest, env)) return undefined;
  const sysroot = spawnSync("rustc", ["--print", "sysroot"], { cwd: dirname(manifest), encoding: "utf8", windowsHide: true });
  if (sysroot.status !== 0) return undefined;
  const host = process.arch === "arm64" ? "aarch64-pc-windows-msvc" : "x86_64-pc-windows-msvc";
  return existsSync(join(sysroot.stdout.trim(), "lib", "rustlib", host, "bin", "rust-lld.exe")) ? "rust-lld" : undefined;
}

export interface CargoBuild {
  /** The binary Cargo wrote. */
  executable: string;
}

export interface CargoBuildOptions {
  manifest: string;
  bin: string;
  /** A Cargo profile; `dev` (the default) is Cargo's debug build. */
  profile?: string;
  /** A Rust target triple, for a cross build. */
  triple?: string;
  args?: readonly string[];
  /** The linker of the app's binary alone (`cargo rustc -- -C linker=…`): its dependencies keep Cargo's. */
  linker?: string;
  /** More of rustc's flags for the app's binary alone (`cargo rustc -- …`), after the linker. */
  rustc?: readonly string[];
  /** Variables for this build alone, on top of this process's environment. */
  env?: Readonly<Record<string, string>>;
  /** The cargo command and its leading arguments (default: cargo on PATH); tests run a stand-in. */
  cargo?: readonly [string, ...string[]];
  /** Each of Cargo's messages, as it comes (rust-hot.ts reads the macro crate's library). */
  onMessage?: (message: CargoMessage) => void;
}

/** One of Cargo's JSON messages, as far as Tarve reads them. */
export interface CargoMessage { reason?: string; target?: CargoTarget; executable?: string | null; filenames?: string[] }

/**
 * `cargo build` of the app's binary (`cargo rustc` when it gets flags of its own), its diagnostics on
 * stderr as Cargo prints them. Runs in the crate's directory, so its .cargo/config.toml applies as
 * it does to `cargo run` there.
 */
export async function cargoBuild(options: CargoBuildOptions): Promise<CargoBuild> {
  const profile = options.profile ?? "dev";
  const rustc = [...options.linker ? ["-C", `linker=${options.linker}`] : [], ...options.rustc ?? []];
  const args = [
    rustc.length ? "rustc" : "build", "--manifest-path", options.manifest, "--bin", options.bin,
    ...profile === "dev" ? [] : profile === "release" ? ["--release"] : ["--profile", profile],
    ...options.triple ? ["--target", options.triple] : [],
    ...options.args ?? [],
    "--message-format=json-render-diagnostics",
    ...rustc.length ? ["--", ...rustc] : [],
  ];
  const [cargo, ...leading] = options.cargo ?? ["cargo"];
  const child = spawn(cargo, [...leading, ...args], { cwd: dirname(options.manifest), env: { ...process.env, ...options.env }, stdio: ["ignore", "pipe", "inherit"], windowsHide: true });
  let executable: string | undefined;
  let pending = "";
  const read = (line: string) => {
    if (!line.startsWith("{")) return;
    const message = JSON.parse(line) as CargoMessage;
    options.onMessage?.(message);
    if (message.reason === "compiler-artifact" && message.executable && message.target?.name === options.bin && message.target.kind.includes("bin")) executable = message.executable;
  };
  child.stdout!.setEncoding("utf8").on("data", (chunk: string) => {
    pending += chunk;
    const lines = pending.split("\n");
    pending = lines.pop()!;
    for (const line of lines) read(line.trim());
  });
  const code = await new Promise<number | null>((resolveCode, reject) => {
    child.once("error", error => reject((error as NodeJS.ErrnoException).code === "ENOENT" ? new Error(`cargo was not found: Rust apps need the Rust toolchain (${RUSTUP}).`) : error));
    child.once("close", resolveCode);
  });
  read(pending.trim());
  if (code !== 0) throw new Error(`cargo build of ${options.bin} failed (its errors are above).`);
  if (!executable) throw new Error(`cargo build reported no executable for the binary ${options.bin}.`);
  return { executable };
}

/** The dependencies a Makefile-style dep-info file (Cargo's `<binary>.d`) lists. */
export function parseDepInfo(text: string): string[] {
  const files: string[] = [];
  for (const rule of text.replace(/\\\r?\n/g, " ").split(/\r?\n/)) {
    if (rule.startsWith("#")) continue;
    const at = rule.search(/:(?:\s|$)/);
    if (at < 0) continue;
    for (const token of rule.slice(at + 1).match(/(?:\\ |\S)+/g) ?? []) files.push(token.replaceAll("\\ ", " "));
  }
  return [...new Set(files)];
}

export interface RustInputs {
  /** The files a rebuild reads (case-folded on Windows): sources, manifests, the lock file, build scripts. */
  files: Set<string>;
  /** The packages' directories holding them, outermost only: what `tarve dev` watches. */
  roots: string[];
}

export const inputKey = (path: string) => process.platform === "win32" ? resolve(path).toLowerCase() : resolve(path);

const within = (path: string, directory: string) => inputKey(path) === inputKey(directory) || inputKey(path).startsWith(inputKey(directory).replace(/[\\/]?$/, sep));

function packageRoot(file: string, found: Map<string, string>): string {
  const visited: string[] = [];
  for (let directory = dirname(file); ; directory = dirname(directory)) {
    let root = found.get(directory);
    if (root === undefined && existsSync(join(directory, "Cargo.toml"))) root = directory;
    visited.push(directory);
    if (root !== undefined) {
      for (const each of visited) found.set(each, root);
      return root;
    }
    // A file outside every package (an include_str! from elsewhere): its own directory.
    if (dirname(directory) === directory) return dirname(file);
  }
}

/**
 * A build's inputs as Cargo reports them: the sources its dep-info lists beside `executable`,
 * without Cargo's own output (build scripts' generated files) or the read-only registry and git
 * checkouts, plus each package's Cargo.toml, the workspace's Cargo.lock and the app's build script.
 */
export function rustInputs(executable: string, manifest: string, env: NodeJS.ProcessEnv = process.env): RustInputs {
  const metadata = cargoMetadata(manifest);
  const depInfo = executable.replace(/\.exe$/i, "") + ".d";
  const excluded = [metadata.target_directory, env.CARGO_HOME ?? join(homedir(), ".cargo")];
  const sources = (existsSync(depInfo) ? parseDepInfo(readFileSync(depInfo, "utf8")) : [])
    .map(file => resolve(dirname(manifest), file))
    .filter(file => !excluded.some(directory => within(file, directory)));
  const found = new Map<string, string>();
  const packages = [...new Set([dirname(manifest), ...sources.map(file => packageRoot(file, found))])];
  const build = rustPackage(manifest).targets.filter(target => target.kind.includes("custom-build")).map(target => target.src_path);
  const files = [...sources, ...packages.map(directory => join(directory, "Cargo.toml")), join(metadata.workspace_root, "Cargo.lock"), ...build];
  const roots = packages.filter(directory => !packages.some(other => other !== directory && within(directory, other)));
  return { files: new Set(files.map(inputKey)), roots };
}
