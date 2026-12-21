import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { nativeRelativePath, targetConfig } from "../packages/core/targets";
import { verifyHeadlessPack } from "../packages/headless/scripts/verify-pack";
import { symbolStore, verifySymbols } from "./native-symbols";
import { buildPluginNatives, officialPlugins } from "./plugin-natives";
import { assertReleasePolicy } from "./release-policy";

// Builds the npm release tarballs and verifies them: @tarve/core from the staged Windows, Linux and
// Android runtimes, and every other published package (each packages/<name> that is not private,
// and each official plugin, plugins/<name>, with the native libraries it declares) from the tagged
// sources. Tarve ships a framework, not an application: Authenticode signing belongs to the
// applications built with `tarve build`, not to these packages.
const root = resolve(import.meta.dir, "..");
const windowsNativeRelative = nativeRelativePath("windows-x64");
const linuxNativeRelative = nativeRelativePath("linux-x64");
// Android runtimes ship in the same package (package.json "files": native/android) for
// `tarve build --target android`; the release workflow builds them with cargo-ndk.
const androidNativeRelatives = ["arm64-v8a", "x86_64"].map(abi => `native/android/${abi}/libtarve_native.so`);
const fromRoot = (path: string) => join(root, ...path.split("/"));

async function run(args: string[], cwd = root): Promise<void> {
  const child = Bun.spawn(args, { cwd, stdout: "inherit", stderr: "inherit" });
  const code = await child.exited;
  if (code !== 0) throw new Error(`Release command failed (${code}): ${args.join(" ")}`);
}

async function sha256(path: string): Promise<string> {
  return createHash("sha256").update(await readFile(path)).digest("hex");
}

const args = process.argv.slice(2).filter(argument => argument !== "--");
const tagIndex = args.indexOf("--tag");
const tag = tagIndex >= 0 ? args[tagIndex + 1] : process.env.TARVE_RELEASE_TAG ?? (process.env.GITHUB_REF_TYPE === "tag" ? process.env.GITHUB_REF_NAME : undefined);
if (!tag) throw new Error("A release tag is required via --tag, TARVE_RELEASE_TAG, or a GitHub tag ref.");
const policy = await assertReleasePolicy(root, tag);

interface Manifest {
  name: string;
  version: string;
  private?: boolean;
  bin?: string | Record<string, string>;
  peerDependencies?: Record<string, string>;
  tarve?: { plugin?: string; native?: Record<string, string> };
}
const manifestOf = (directory: string) => JSON.parse(readFileSync(join(directory, "package.json"), "utf8")) as Manifest;
// bun pm pack names scoped packages <scope>-<name>-<version>.tgz.
const tarballOf = (name: string) => `${name.replace(/^@/, "").replace("/", "-")}-${policy.version}.tgz`;
const packageDirectories = readdirSync(join(root, "packages")).sort().map(entry => join(root, "packages", entry))
  .filter(directory => existsSync(join(directory, "package.json")) && manifestOf(directory).private !== true);
const pluginDirectories = officialPlugins(root).map(plugin => plugin.directory).filter(directory => manifestOf(directory).private !== true);
const published = [...packageDirectories, ...pluginDirectories].map(directory => {
  const manifest = manifestOf(directory);
  return { directory, manifest, file: tarballOf(manifest.name) };
});

const bun = Bun.which("bun") ?? "bun";
await run([bun, "run", "package"]);
await run([bun, "run", "pack"]);
// Packing ignores scripts, so what packages ship besides their sources is built here from the
// tagged sources: @tarve/headless's WebAssembly runtime, @tarve/mcp's dist/ (its bin, for
// Node.js) and the plugins' Windows libraries. Their Linux and Android libraries come from the
// workflow's plugin jobs (bun scripts/plugin-natives.ts --target <target> --stage).
await run([bun, "run", "build:wasm"]);
await run([bun, "packages/mcp/build.ts"]);
buildPluginNatives(root, ["win32-x64"]);
for (const { directory, manifest } of published) {
  const missing = Object.entries(manifest.tarve?.native ?? {}).filter(([, path]) => !existsSync(join(directory, path)));
  if (missing.length) throw new Error(`${manifest.name} lacks its native libraries ${missing.map(([target, path]) => `${target} (${path})`).join(", ")}: release.yml's plugin jobs build the Linux and Android ones.`);
  await run([bun, "pm", "pack", "--ignore-scripts", "--destination", join(root, "dist")], directory);
}
await verifyHeadlessPack(join(root, "dist", tarballOf("@tarve/headless")));

// Each package after the Tarve packages it peers on (@tarve/core first): a publish that stops
// partway never leaves a package on npm whose Tarve peers are not.
const publishOrder: typeof published = [];
const ordered = new Set<string>();
const releasedNames = new Set(published.map(({ manifest }) => manifest.name));
for (let pending = published; pending.length;) {
  const ready = pending.filter(({ manifest }) => Object.keys(manifest.peerDependencies ?? {}).every(peer => !releasedNames.has(peer) || ordered.has(peer)));
  if (!ready.length) throw new Error(`Tarve peer cycle among ${pending.map(({ manifest }) => manifest.name).join(", ")}`);
  for (const entry of ready) {
    publishOrder.push(entry);
    ordered.add(entry.manifest.name);
  }
  pending = pending.filter(entry => !ready.includes(entry));
}

const library = fromRoot(windowsNativeRelative);
const linuxLibrary = fromRoot(linuxNativeRelative);
const androidLibraries = androidNativeRelatives.map(fromRoot);
const missingAndroid = androidNativeRelatives.filter((_, index) => !existsSync(androidLibraries[index]!));
if (missingAndroid.length) {
  throw new Error(`The release package must contain the Android runtimes. Missing: ${missingAndroid.join(", ")}. Build them with \`bun run build:native:android\`.`);
}
const tarballName = tarballOf("@tarve/core");
const tarball = join(root, "dist", tarballName);

const extraction = await mkdtemp(join(tmpdir(), "tarve-release-verify-"));
try {
  await run(["tar", "-xzf", tarball, "-C", extraction]);
  const stagedRuntimes: [string, string][] = [
    [windowsNativeRelative, library],
    [linuxNativeRelative, linuxLibrary],
    ...androidNativeRelatives.map((relative, index): [string, string] => [relative, androidLibraries[index]!]),
  ];
  for (const [relative, staged] of stagedRuntimes) {
    const packed = join(extraction, "package", ...relative.split("/"));
    if (await sha256(packed) !== await sha256(staged)) {
      throw new Error(`Packed native runtime ${relative} does not match the staged release artifact.`);
    }
  }
  // Every Windows library in the package, the full one and each variant, has the PDB it was linked
  // with in the symbol store release.yml attaches to the GitHub release.
  const packedWindows = join(extraction, "package", ...dirname(windowsNativeRelative).split("/"));
  await verifySymbols(
    readdirSync(packedWindows, { recursive: true, encoding: "utf8" }).filter(path => path.endsWith(".dll")).map(path => join(packedWindows, path)),
    symbolStore(root, targetConfig("windows-x64").nativeDirectory),
  );
  const packedManifest = await Bun.file(join(extraction, "package", "package.json")).json() as { version: string };
  if (packedManifest.version !== policy.version) {
    throw new Error(`Packed version ${packedManifest.version} does not match ${policy.version}.`);
  }
  // Every other package: its name and the product version, ^version for each Tarve package it
  // peers on (a plugin peers on @tarve/core), its bins, and the very libraries staged for it.
  for (const { directory: source, manifest, file } of published) {
    const directory = join(extraction, file);
    await mkdir(directory, { recursive: true });
    await run(["tar", "-xzf", join(root, "dist", file), "-C", directory]);
    const packed = await Bun.file(join(directory, "package", "package.json")).json() as Manifest;
    const peers = { ...(packed.tarve?.plugin ? { "@tarve/core": "<missing>" } : {}), ...packed.peerDependencies };
    const badPeers = Object.entries(peers).filter(([name, range]) => name.startsWith("@tarve/") && range !== `^${policy.version}`);
    if (packed.name !== manifest.name || packed.version !== policy.version || badPeers.length) {
      throw new Error(`Packed ${manifest.name} is ${packed.name}@${packed.version}${badPeers.length ? ` (peers ${badPeers.map(([name, range]) => `${name} ${range}`).join(", ")})` : ""}, expected ${manifest.name}@${policy.version} with ^${policy.version} Tarve peers.`);
    }
    for (const path of typeof packed.bin === "string" ? [packed.bin] : Object.values(packed.bin ?? {})) {
      if (!existsSync(join(directory, "package", path))) throw new Error(`Packed ${manifest.name} lacks its bin ${path}`);
    }
    for (const [target, path] of Object.entries(packed.tarve?.native ?? {})) {
      const library = join(directory, "package", path);
      if (!existsSync(library) || await sha256(library) !== await sha256(join(source, path))) throw new Error(`Packed ${manifest.name} lacks its ${target} library ${path}`);
    }
  }
  const manifest = {
    product: "@tarve/core",
    version: policy.version,
    tag,
    targets: policy.targets,
    license: policy.license,
    distribution: policy.distribution,
    protocolVersion: policy.protocolVersion,
    nativeAbiVersion: policy.nativeAbiVersion,
    commit: process.env.GITHUB_SHA ?? null,
    artifacts: [
      { file: windowsNativeRelative, sha256: await sha256(library) },
      { file: linuxNativeRelative, sha256: await sha256(linuxLibrary) },
      ...await Promise.all(androidNativeRelatives.map(async (file, index) => ({ file, sha256: await sha256(androidLibraries[index]!) }))),
      // The npm packages, in the order release.yml publishes them.
      { file: tarballName, sha256: await sha256(tarball), package: "@tarve/core" },
      ...await Promise.all(publishOrder.map(async ({ manifest, file }) => ({ file, sha256: await sha256(join(root, "dist", file)), package: manifest.name }))),
    ],
  };
  await writeFile(join(root, "dist/release-manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(JSON.stringify({ result: "PASS", ...manifest }, null, 2));
} finally {
  await rm(extraction, { recursive: true, force: true });
}
