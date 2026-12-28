import { existsSync, readFileSync } from "node:fs";
import { readdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

export const SEMVER_PATTERN = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/;

export interface ProductVersionState {
  root: string;
  core: string;
  protocolPackage: string;
  reactIcons: string;
  headless: string;
  svelte: string;
  router: string;
  uiExtra: string;
  documents: string;
  transitions: string;
  test: string;
  mcp: string;
  updateUi: string;
  createTarve: string;
  androidRuntime: string;
  bunCore: string;
  bunProtocol: string;
  bunReactIcons: string;
  bunHeadless: string;
  bunSvelte: string;
  bunRouter: string;
  bunUiExtra: string;
  bunDocuments: string;
  bunTransitions: string;
  bunTest: string;
  bunMcp: string;
  bunUpdateUi: string;
  bunCreateTarve: string;
  bunAndroidRuntime: string;
  native: string;
  cargoLock: string;
  /**
   * Official plugins (plugins/<name>): their package.json and bun.lock versions, and where they
   * have them, their native crate's (native/Cargo.toml and Cargo.lock) and, per source file under
   * src/ that states it (`pluginSource:<name>/<file>`), the version they hand definePlugin.
   */
  [plugin: `${"plugin" | "bunPlugin" | "pluginCrate" | "pluginCrateLock" | "pluginSource"}:${string}`]: string;
  /** Each Tarve package @tarve/core depends on (@tarve/android-runtime): its range in package.json and in bun.lock, the exact version. */
  [dependency: `${"coreDependency" | "bunCoreDependency"}:${string}`]: string;
  /** The Rust crates (rust/Cargo.toml, its Cargo.lock) and create-tarve's rust template tag (rustVersionFiles). */
  [rust: `${"rust" | "rustLock" | "template"}:${string}`]: string;
}

/** How a plugin's sources state the version they hand definePlugin: in its call, or as `const VERSION`. */
const PLUGIN_SOURCE_VERSIONS = [/(definePlugin\(\{[^}]*?\bversion: ")([^"]+)(")/, /(\bconst VERSION = ")([^"]+)(")/];

/** The official plugins' directories (`plugins/<name>` with a package.json), relative to the root. */
async function pluginDirectories(root: string): Promise<string[]> {
  const names = await readdir(join(root, "plugins")).catch(() => [] as string[]);
  return names.filter(name => existsSync(join(root, "plugins", name, "package.json"))).sort().map(name => `plugins/${name}`);
}

function cargoPackageValue(source: string, key: string, section = "[package]"): string | undefined {
  let inPackage = false;
  for (const line of source.split(/\r?\n/)) {
    if (/^\[/.test(line)) {
      inPackage = line.trim() === section;
      continue;
    }
    if (!inPackage) continue;
    const match = line.match(new RegExp(`^${key}\\s*=\\s*"([^"]+)"\\s*$`));
    if (match) return match[1];
  }
  return undefined;
}

function replaceCargoPackageValue(source: string, key: string, value: string, section = "[package]"): string {
  const eol = source.includes("\r\n") ? "\r\n" : "\n";
  const lines = source.split(/\r?\n/);
  let inPackage = false;
  let replaced = false;
  const next = lines.map(line => {
    if (/^\[/.test(line)) {
      inPackage = line.trim() === section;
      return line;
    }
    if (inPackage && new RegExp(`^${key}\\s*=`).test(line)) {
      replaced = true;
      return `${key} = "${value}"`;
    }
    return line;
  });
  if (!replaced) throw new Error(`Cargo ${section} field ${key} is missing`);
  return next.join(eol);
}

const cargoLockPattern = (crate: string) => new RegExp(`(\\[\\[package\\]\\]\\r?\\nname = "${crate}"\\r?\\nversion = ")([^"]+)(")`);

function replaceCargoLockVersion(source: string, version: string, crate = "tarve_native"): string {
  const pattern = cargoLockPattern(crate);
  if (!pattern.test(source)) throw new Error(`${crate} package entry is missing from its Cargo.lock`);
  return source.replace(pattern, `$1${version}$3`);
}

/** A plugin's files that carry a version besides its package.json, each read and rewritten by `version`. */
async function pluginVersionFiles(root: string, path: string): Promise<{ key: keyof ProductVersionState; file: string; read(text: string, crate: string): string | undefined; write(text: string, crate: string, version: string): string }[]> {
  const name = path.slice("plugins/".length);
  const crate = [
    { key: `pluginCrate:${name}`, file: "native/Cargo.toml", read: (text: string) => cargoPackageValue(text, "version"), write: (text: string, _: string, version: string) => replaceCargoPackageValue(text, "version", version) },
    { key: `pluginCrateLock:${name}`, file: "native/Cargo.lock", read: (text: string, crate: string) => cargoLockPattern(crate).exec(text)?.[2], write: (text: string, crate: string, version: string) => replaceCargoLockVersion(text, version, crate) },
  ] as const;
  const sources = (await readdir(join(root, path, "src"), { recursive: true }).catch(() => [] as string[]))
    .map(file => `src/${file.replaceAll("\\", "/")}`)
    .filter(file => /\.tsx?$/.test(file) && !/\.test\.tsx?$/.test(file))
    .sort()
    .filter(file => PLUGIN_SOURCE_VERSIONS.some(pattern => pattern.test(readFileSync(join(root, path, file), "utf8"))))
    .map(file => ({
      key: `pluginSource:${name}/${file}` as const,
      file,
      read: (text: string) => PLUGIN_SOURCE_VERSIONS.map(pattern => pattern.exec(text)?.[2]).find(version => version !== undefined),
      write: (text: string, _: string, version: string) => PLUGIN_SOURCE_VERSIONS.reduce((next, pattern) => next.replace(pattern, `$1${version}$3`), text),
    }));
  return [...crate.filter(({ file }) => existsSync(join(root, path, file))), ...sources];
}

const RUST_TEMPLATE = "packages/create-tarve/templates/rust/template.json";
/** The Cargo.lock create-tarve writes into a Rust app made from a release: rust/Cargo.lock's copy. */
const RUST_TEMPLATE_LOCK = "packages/create-tarve/templates/rust/Cargo.lock";

/**
 * The files of the Rust crates (rust/) and create-tarve's rust template that carry the product
 * version, each read and rewritten by `version`: the workspace's `[workspace.package]` version,
 * the Cargo.lock entries of the members that take it and of tarve_native, the release tag the
 * template takes the crates from (`crates.tag`, `v<version>`), and the template's Cargo.lock,
 * rust/Cargo.lock as `version` leaves it (its tarve_native version once the two are the same).
 * Absent files carry none.
 */
async function rustVersionFiles(root: string): Promise<{ key: keyof ProductVersionState; file: string; read(text: string): string | undefined; write(text: string, version: string): string }[]> {
  const files: Awaited<ReturnType<typeof rustVersionFiles>> = [];
  const workspace = join(root, "rust/Cargo.toml");
  if (existsSync(workspace)) {
    const text = await readFile(workspace, "utf8");
    files.push({ key: "rust:workspace", file: "rust/Cargo.toml", read: text => cargoPackageValue(text, "version", "[workspace.package]"), write: (text, version) => replaceCargoPackageValue(text, "version", version, "[workspace.package]") });
    const members = /^\[workspace\][^[]*?^members\s*=\s*\[([^\]]*)\]/ms.exec(text)?.[1]?.match(/"([^"]+)"/g)?.map(member => member.slice(1, -1)) ?? [];
    const crates = ["tarve_native"];
    for (const member of members) {
      const manifest = join(root, "rust", member, "Cargo.toml");
      if (!existsSync(manifest)) continue;
      const source = await readFile(manifest, "utf8");
      const name = cargoPackageValue(source, "name");
      if (name && /^version\.workspace\s*=\s*true\s*$/m.test(source)) crates.push(name);
    }
    if (existsSync(join(root, "rust/Cargo.lock"))) {
      const lock = await readFile(join(root, "rust/Cargo.lock"), "utf8");
      for (const crate of crates.filter(crate => cargoLockPattern(crate).test(lock))) {
        files.push({ key: `rustLock:${crate}`, file: "rust/Cargo.lock", read: text => cargoLockPattern(crate).exec(text)?.[2], write: (text, version) => replaceCargoLockVersion(text, version, crate) });
      }
    }
  }
  if (existsSync(join(root, RUST_TEMPLATE))) {
    files.push({
      key: "template:rust", file: RUST_TEMPLATE,
      read: text => (JSON.parse(text) as { crates?: { tag?: string } }).crates?.tag?.replace(/^v/, ""),
      write: (text, version) => {
        const template = JSON.parse(text) as { crates?: { tag?: string } };
        if (!template.crates?.tag) throw new Error(`${RUST_TEMPLATE} has no crates.tag`);
        template.crates.tag = `v${version}`;
        return `${JSON.stringify(template, null, 2)}\n`;
      },
    });
    const lock = join(root, "rust/Cargo.lock");
    if (existsSync(lock)) {
      const lf = (text: string) => text.replaceAll("\r\n", "\n");
      files.push({
        key: "template:rustLock", file: RUST_TEMPLATE_LOCK,
        read: text => lf(text) === lf(readFileSync(lock, "utf8")) ? cargoLockPattern("tarve_native").exec(text)?.[2] : `${text ? "differs from" : "no copy of"} rust/Cargo.lock`,
        write: () => readFileSync(lock, "utf8"),
      });
    }
  }
  return files;
}

async function pluginCrate(root: string, path: string): Promise<string> {
  const toml = join(root, path, "native/Cargo.toml");
  return existsSync(toml) ? cargoPackageValue(await readFile(toml, "utf8"), "name") ?? "" : "";
}

/**
 * The Tarve packages @tarve/core (the root package.json) depends on, each at exactly the product
 * version: in package.json and in the root workspace's dependencies in bun.lock (`"": { … }`).
 */
const tarveDependency = (name: string) => new RegExp(`("${name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}"\\s*:\\s*")([^"]*)(")`);

function bunRootDependencies(source: string): { start: number; end: number } {
  const entry = source.search(/""\s*:\s*\{/);
  const match = entry < 0 ? null : /"dependencies"\s*:\s*\{[^}]*\}/.exec(source.slice(entry, objectEnd(source, entry)));
  if (!match) throw new Error("The root workspace's dependencies are missing from bun.lock");
  return { start: entry + match.index, end: entry + match.index + match[0].length };
}

/** The end (exclusive) of the JSON object that opens at or after `from`. */
function objectEnd(source: string, from: number): number {
  let end = source.indexOf("{", from);
  if (end < 0) return -1;
  let depth = 0;
  do {
    if (source[end] === "{") depth++;
    else if (source[end] === "}") depth--;
    end++;
  } while (depth > 0 && end < source.length);
  return end;
}

function bunWorkspaceVersion(source: string, workspace: string): string | undefined {
  const marker = '"' + workspace + '"';
  const start = source.indexOf(marker);
  if (start < 0) return undefined;
  return source.slice(start).match(/"version"\s*:\s*"([^"]+)"/)?.[1];
}

function replaceBunWorkspaceVersion(source: string, workspace: string, version: string): string {
  const marker = '"' + workspace + '"';
  const start = source.indexOf(marker);
  if (start < 0) throw new Error(workspace + " is missing from bun.lock");
  const end = objectEnd(source, start);
  if (end < 0) throw new Error(workspace + " entry is malformed in bun.lock");
  const pattern = /("version"\s*:\s*")[^"]+(")/;
  const entry = source.slice(start, end);
  if (!pattern.test(entry)) throw new Error(workspace + " version is missing from bun.lock");
  const updated = entry
    .replace(pattern, `$1${version}$2`)
    .replace(/("peerDependencies"\s*:\s*\{)([^}]*)/, (_, open: string, peers: string) =>
      open + peers.replace(/("@tarve\/(?:core|headless|router)"\s*:\s*")[^"]*(")/g, `$1^${version}$2`));
  return source.slice(0, start) + updated + source.slice(end);
}

export function assertValidSemver(version: string): void {
  if (!SEMVER_PATTERN.test(version)) throw new Error(`Invalid SemVer: ${version}`);
}

/** Every published manifest that carries the product version, with its ProductVersionState keys. */
const MANIFESTS = [
  { path: "packages/core", key: "core", lock: "bunCore" },
  { path: "packages/protocol", key: "protocolPackage", lock: "bunProtocol" },
  { path: "packages/react-icons", key: "reactIcons", lock: "bunReactIcons" },
  { path: "packages/headless", key: "headless", lock: "bunHeadless" },
  { path: "packages/svelte", key: "svelte", lock: "bunSvelte" },
  { path: "packages/router", key: "router", lock: "bunRouter" },
  { path: "packages/ui-extra", key: "uiExtra", lock: "bunUiExtra" },
  { path: "packages/documents", key: "documents", lock: "bunDocuments" },
  { path: "packages/transitions", key: "transitions", lock: "bunTransitions" },
  { path: "packages/test", key: "test", lock: "bunTest" },
  { path: "packages/mcp", key: "mcp", lock: "bunMcp" },
  { path: "packages/update-ui", key: "updateUi", lock: "bunUpdateUi" },
  { path: "packages/create-tarve", key: "createTarve", lock: "bunCreateTarve" },
  { path: "packages/android-runtime", key: "androidRuntime", lock: "bunAndroidRuntime" },
] as const satisfies readonly { path: string; key: keyof ProductVersionState; lock: keyof ProductVersionState }[];

export async function readProductVersions(root: string): Promise<ProductVersionState> {
  const [rootPackage, bunLock, cargoToml, cargoLock, ...manifests] = await Promise.all([
    Bun.file(join(root, "package.json")).json() as Promise<{ version?: string; dependencies?: Record<string, string> }>,
    readFile(join(root, "bun.lock"), "utf8"),
    readFile(join(root, "native/Cargo.toml"), "utf8"),
    readFile(join(root, "native/Cargo.lock"), "utf8"),
    ...MANIFESTS.map(manifest => Bun.file(join(root, manifest.path, "package.json")).json() as Promise<{ version?: string }>),
  ]);
  const state = {
    root: rootPackage.version ?? "",
    native: cargoPackageValue(cargoToml, "version") ?? "",
    cargoLock: cargoLock.match(cargoLockPattern("tarve_native"))?.[2] ?? "",
  } as ProductVersionState;
  MANIFESTS.forEach((manifest, index) => {
    state[manifest.key] = manifests[index]!.version ?? "";
    state[manifest.lock] = bunWorkspaceVersion(bunLock, manifest.path) ?? "";
  });
  const tarveDependencies = Object.entries(rootPackage.dependencies ?? {}).filter(([name]) => name.startsWith("@tarve/"));
  if (tarveDependencies.length) {
    const { start, end } = bunRootDependencies(bunLock);
    for (const [name, range] of tarveDependencies) {
      state[`coreDependency:${name}`] = range;
      state[`bunCoreDependency:${name}`] = tarveDependency(name).exec(bunLock.slice(start, end))?.[2] ?? "";
    }
  }
  for (const path of await pluginDirectories(root)) {
    const name = path.slice("plugins/".length);
    state[`plugin:${name}`] = (await Bun.file(join(root, path, "package.json")).json() as { version?: string }).version ?? "";
    state[`bunPlugin:${name}`] = bunWorkspaceVersion(bunLock, path) ?? "";
    const crate = await pluginCrate(root, path);
    for (const { key, file, read } of await pluginVersionFiles(root, path)) state[key] = read(await readFile(join(root, path, file), "utf8"), crate) ?? "";
  }
  for (const { key, file, read } of await rustVersionFiles(root)) state[key] = read(existsSync(join(root, file)) ? await readFile(join(root, file), "utf8") : "") ?? "";
  return state;
}

export function assertVersionsSynchronized(state: ProductVersionState): string {
  assertValidSemver(state.root);
  const mismatches = Object.entries(state).filter(([, value]) => value !== state.root);
  if (mismatches.length) {
    throw new Error(
      `Product version drift: root=${state.root}; ${mismatches.map(([name, value]) => `${name}=${value || "<missing>"}`).join("; ")}`,
    );
  }
  return state.root;
}

export async function setProductVersion(root: string, version: string): Promise<void> {
  assertValidSemver(version);
  const plugins = await pluginDirectories(root);
  for (const relative of ["package.json", ...[...MANIFESTS.map(manifest => manifest.path), ...plugins].map(path => `${path}/package.json`)]) {
    const path = join(root, relative);
    const manifest = await Bun.file(path).json() as Record<string, unknown>;
    manifest.version = version;
    // Published companions require the Tarve release they ship with.
    const peers = manifest.peerDependencies as Record<string, string> | undefined;
    for (const name of ["@tarve/core", "@tarve/headless", "@tarve/router"]) if (peers?.[name]) peers[name] = `^${version}`;
    if (relative === "package.json") {
      const dependencies = manifest.dependencies as Record<string, string> | undefined;
      for (const name of Object.keys(dependencies ?? {})) if (name.startsWith("@tarve/")) dependencies![name] = version;
    }
    await writeFile(path, `${JSON.stringify(manifest, null, 2)}\n`);
  }
  const bunLockPath = join(root, "bun.lock");
  let bunLock = await readFile(bunLockPath, "utf8");
  for (const path of [...MANIFESTS.map(manifest => manifest.path), ...plugins]) bunLock = replaceBunWorkspaceVersion(bunLock, path, version);
  const rootDependencies = Object.keys((await Bun.file(join(root, "package.json")).json() as { dependencies?: Record<string, string> }).dependencies ?? {}).filter(name => name.startsWith("@tarve/"));
  if (rootDependencies.length) {
    const { start, end } = bunRootDependencies(bunLock);
    const block = rootDependencies.reduce((text, name) => {
      if (!tarveDependency(name).test(text)) throw new Error(`${name} is missing from the root workspace's dependencies in bun.lock`);
      return text.replace(tarveDependency(name), `$1${version}$3`);
    }, bunLock.slice(start, end));
    bunLock = bunLock.slice(0, start) + block + bunLock.slice(end);
  }
  await writeFile(bunLockPath, bunLock);
  for (const path of plugins) {
    const crate = await pluginCrate(root, path);
    for (const { file, write } of await pluginVersionFiles(root, path)) {
      const target = join(root, path, file);
      await writeFile(target, write(await readFile(target, "utf8"), crate, version));
    }
  }
  const cargoTomlPath = join(root, "native/Cargo.toml");
  await writeFile(cargoTomlPath, replaceCargoPackageValue(await readFile(cargoTomlPath, "utf8"), "version", version));
  const cargoLockPath = join(root, "native/Cargo.lock");
  await writeFile(cargoLockPath, replaceCargoLockVersion(await readFile(cargoLockPath, "utf8"), version));
  for (const { file, write } of await rustVersionFiles(root)) {
    const target = join(root, file);
    await writeFile(target, write(existsSync(target) ? await readFile(target, "utf8") : "", version));
  }
  assertVersionsSynchronized(await readProductVersions(root));
}

if (import.meta.main) {
  const root = resolve(import.meta.dir, "..");
  const args = process.argv.slice(2).filter(argument => argument !== "--");
  const setIndex = args.indexOf("--set");
  if (setIndex >= 0) {
    const version = args[setIndex + 1];
    if (!version) throw new Error("Usage: bun scripts/version-policy.ts --set <semver>");
    await setProductVersion(root, version);
  }
  const state = await readProductVersions(root);
  const version = assertVersionsSynchronized(state);
  console.log(JSON.stringify({ result: "PASS", version, manifests: state }, null, 2));
}
