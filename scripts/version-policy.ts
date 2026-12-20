import { readFile, writeFile } from "node:fs/promises";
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
  createTarve: string;
  pluginVideoRender: string;
  pluginCamera: string;
  pluginCameraSource: string;
  pluginCameraNative: string;
  pluginCameraCargoLock: string;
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
  bunCreateTarve: string;
  bunPluginVideoRender: string;
  native: string;
  cargoLock: string;
}

function cargoPackageValue(source: string, key: string): string | undefined {
  let inPackage = false;
  for (const line of source.split(/\r?\n/)) {
    if (/^\[/.test(line)) {
      inPackage = line.trim() === "[package]";
      continue;
    }
    if (!inPackage) continue;
    const match = line.match(new RegExp(`^${key}\\s*=\\s*"([^"]+)"\\s*$`));
    if (match) return match[1];
  }
  return undefined;
}

function replaceCargoPackageValue(source: string, key: string, value: string): string {
  const eol = source.includes("\r\n") ? "\r\n" : "\n";
  const lines = source.split(/\r?\n/);
  let inPackage = false;
  let replaced = false;
  const next = lines.map(line => {
    if (/^\[/.test(line)) {
      inPackage = line.trim() === "[package]";
      return line;
    }
    if (inPackage && new RegExp(`^${key}\\s*=`).test(line)) {
      replaced = true;
      return `${key} = "${value}"`;
    }
    return line;
  });
  if (!replaced) throw new Error(`Cargo package field ${key} is missing`);
  return next.join(eol);
}

function cargoLockPattern(crate: string): RegExp {
  return new RegExp(`(\\[\\[package\\]\\]\\r?\\nname = "${crate}"\\r?\\nversion = ")([^"]+)(")`);
}

function replaceCargoLockVersion(source: string, version: string, crate = "tarve_native"): string {
  const pattern = cargoLockPattern(crate);
  if (!pattern.test(source)) throw new Error(`${crate} package entry is missing from its Cargo.lock`);
  return source.replace(pattern, `$1${version}$3`);
}

/** definePlugin's `version` in a plugin's entry. */
const PLUGIN_SOURCE_VERSION = /(definePlugin\(\{[^}]*?\bversion: ")([^"]+)(")/;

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
  let end = source.indexOf("{", start);
  if (end < 0) throw new Error(workspace + " entry is malformed in bun.lock");
  let depth = 0;
  do {
    if (source[end] === "{") depth++;
    else if (source[end] === "}") depth--;
    end++;
  } while (depth > 0 && end < source.length);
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
  { path: "packages/create-tarve", key: "createTarve", lock: "bunCreateTarve" },
  { path: "plugins/video-render", key: "pluginVideoRender", lock: "bunPluginVideoRender" },
  // Plugins are not workspaces: bun.lock has no entry for them.
  { path: "plugins/camera", key: "pluginCamera" },
] as const satisfies readonly { path: string; key: keyof ProductVersionState; lock?: keyof ProductVersionState }[];

/** Plugins state the version again in their entry (definePlugin) and native crate (Cargo.toml, Cargo.lock). */
const PLUGIN_COPIES = [
  { path: "plugins/camera", crate: "tarve_plugin_camera", source: "pluginCameraSource", native: "pluginCameraNative", cargoLock: "pluginCameraCargoLock" },
] as const satisfies readonly { path: string; crate: string; source: keyof ProductVersionState; native: keyof ProductVersionState; cargoLock: keyof ProductVersionState }[];

const pluginFiles = (plugin: (typeof PLUGIN_COPIES)[number]) => ({
  source: `${plugin.path}/src/index.ts`,
  cargoToml: `${plugin.path}/native/Cargo.toml`,
  cargoLock: `${plugin.path}/native/Cargo.lock`,
});

export async function readProductVersions(root: string): Promise<ProductVersionState> {
  const [rootPackage, bunLock, cargoToml, cargoLock, ...manifests] = await Promise.all([
    Bun.file(join(root, "package.json")).json() as Promise<{ version?: string }>,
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
    if ("lock" in manifest) state[manifest.lock] = bunWorkspaceVersion(bunLock, manifest.path) ?? "";
  });
  for (const plugin of PLUGIN_COPIES) {
    const files = pluginFiles(plugin);
    const [source, toml, lock] = await Promise.all([files.source, files.cargoToml, files.cargoLock].map(file => readFile(join(root, file), "utf8")));
    state[plugin.source] = source!.match(PLUGIN_SOURCE_VERSION)?.[2] ?? "";
    state[plugin.native] = cargoPackageValue(toml!, "version") ?? "";
    state[plugin.cargoLock] = lock!.match(cargoLockPattern(plugin.crate))?.[2] ?? "";
  }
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
  for (const relative of ["package.json", ...MANIFESTS.map(manifest => `${manifest.path}/package.json`)]) {
    const path = join(root, relative);
    const manifest = await Bun.file(path).json() as Record<string, unknown>;
    manifest.version = version;
    // Published companions require the Tarve release they ship with.
    const peers = manifest.peerDependencies as Record<string, string> | undefined;
    for (const name of ["@tarve/core", "@tarve/headless", "@tarve/router"]) if (peers?.[name]) peers[name] = `^${version}`;
    await writeFile(path, `${JSON.stringify(manifest, null, 2)}\n`);
  }
  const bunLockPath = join(root, "bun.lock");
  let bunLock = await readFile(bunLockPath, "utf8");
  for (const manifest of MANIFESTS) if ("lock" in manifest) bunLock = replaceBunWorkspaceVersion(bunLock, manifest.path, version);
  await writeFile(bunLockPath, bunLock);
  const cargoTomlPath = join(root, "native/Cargo.toml");
  await writeFile(cargoTomlPath, replaceCargoPackageValue(await readFile(cargoTomlPath, "utf8"), "version", version));
  const cargoLockPath = join(root, "native/Cargo.lock");
  await writeFile(cargoLockPath, replaceCargoLockVersion(await readFile(cargoLockPath, "utf8"), version));
  for (const plugin of PLUGIN_COPIES) {
    const files = pluginFiles(plugin);
    const source = await readFile(join(root, files.source), "utf8");
    if (!PLUGIN_SOURCE_VERSION.test(source)) throw new Error(`${files.source} has no definePlugin version`);
    await writeFile(join(root, files.source), source.replace(PLUGIN_SOURCE_VERSION, `$1${version}$3`));
    await writeFile(join(root, files.cargoToml), replaceCargoPackageValue(await readFile(join(root, files.cargoToml), "utf8"), "version", version));
    await writeFile(join(root, files.cargoLock), replaceCargoLockVersion(await readFile(join(root, files.cargoLock), "utf8"), version, plugin.crate));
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
