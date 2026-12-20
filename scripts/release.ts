import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { nativeRelativePath } from "../packages/core/targets";
import { verifyHeadlessPack } from "../packages/headless/scripts/verify-pack";
import { buildPluginNatives, officialPlugins } from "./plugin-natives";
import { assertReleasePolicy } from "./release-policy";

// Builds the npm release tarball from the staged Windows and Linux runtimes and
// verifies it. Tarve ships a framework, not an application: Authenticode signing
// belongs to the applications built with `tarve build`, not to this package.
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

const bun = Bun.which("bun") ?? "bun";
await run([bun, "run", "package"]);
await run([bun, "run", "pack"]);
// @tarve/react-icons ships TypeScript sources as-is (Bun-only, like @tarve/core).
const iconsName = `tarve-react-icons-${policy.version}.tgz`;
await run([bun, "pm", "pack", "--ignore-scripts", "--destination", join(root, "dist")], join(root, "packages/react-icons"));
const icons = join(root, "dist", iconsName);
// @tarve/headless ships the WebAssembly runtime, built here from the tagged sources.
await run([bun, "run", "build:wasm"]);
const headlessName = `tarve-headless-${policy.version}.tgz`;
await run([bun, "pm", "pack", "--ignore-scripts", "--destination", join(root, "dist")], join(root, "packages/headless"));
const headless = join(root, "dist", headlessName);
await verifyHeadlessPack(headless);

// @tarve/svelte ships TypeScript sources as-is, like @tarve/react-icons.
const svelteName = `tarve-svelte-${policy.version}.tgz`;
await run([bun, "pm", "pack", "--ignore-scripts", "--destination", join(root, "dist")], join(root, "packages/svelte"));
const svelte = join(root, "dist", svelteName);

// @tarve/router, @tarve/ui-extra, @tarve/documents, @tarve/transitions, @tarve/test, @tarve/update-ui and
// create-tarve ship their sources as-is too; the docs tell users to install them, so every release
// publishes them with @tarve/core.
// @tarve/mcp also ships dist/ (its bin, for Node.js), built here: packing ignores scripts.
await run([bun, "packages/mcp/build.ts"]);
// Official plugins ship their native library for each target (package.json `tarve.native`):
// Windows' is built here, Linux's comes from the workflow's Linux job.
await run([bun, "run", "build:plugin:video-render"]);
const extras = [
  { name: "@tarve/router", dir: "packages/router", file: `tarve-router-${policy.version}.tgz`, peers: ["@tarve/core"] },
  { name: "@tarve/ui-extra", dir: "packages/ui-extra", file: `tarve-ui-extra-${policy.version}.tgz`, peers: ["@tarve/core"] },
  { name: "@tarve/documents", dir: "packages/documents", file: `tarve-documents-${policy.version}.tgz`, peers: ["@tarve/core"] },
  { name: "@tarve/transitions", dir: "packages/transitions", file: `tarve-transitions-${policy.version}.tgz`, peers: ["@tarve/core", "@tarve/router"] },
  { name: "@tarve/test", dir: "packages/test", file: `tarve-test-${policy.version}.tgz`, peers: ["@tarve/core", "@tarve/headless"] },
  { name: "@tarve/mcp", dir: "packages/mcp", file: `tarve-mcp-${policy.version}.tgz`, peers: ["@tarve/core"] },
  { name: "@tarve/update-ui", dir: "packages/update-ui", file: `tarve-update-ui-${policy.version}.tgz`, peers: ["@tarve/core"] },
  { name: "create-tarve", dir: "packages/create-tarve", file: `create-tarve-${policy.version}.tgz`, peers: [] },
  { name: "@tarve/plugin-video-render", dir: "plugins/video-render", file: `tarve-plugin-video-render-${policy.version}.tgz`, peers: ["@tarve/core", "@tarve/headless"] },
] as const;
for (const extra of extras) {
  await run([bun, "pm", "pack", "--ignore-scripts", "--destination", join(root, "dist")], join(root, extra.dir));
}
// The official plugins (plugins/<name>) ship their native libraries: the Windows ones are built
// here, the Android ones by the android-native job (bun scripts/plugin-natives.ts).
buildPluginNatives(root, ["win32-x64"]);
const plugins = officialPlugins(root).map(plugin => ({ ...plugin, file: `${plugin.name.replace(/^@/, "").replace("/", "-")}-${policy.version}.tgz` }));
for (const plugin of plugins) {
  const missing = Object.entries(plugin.native).filter(([, path]) => !existsSync(join(plugin.directory, path)));
  if (missing.length) throw new Error(`${plugin.name} lacks its native libraries ${missing.map(([target, path]) => `${target} (${path})`).join(", ")}: the android-native job builds the Android ones.`);
  await run([bun, "pm", "pack", "--ignore-scripts", "--destination", join(root, "dist")], plugin.directory);
}

const library = fromRoot(windowsNativeRelative);
const linuxLibrary = fromRoot(linuxNativeRelative);
const androidLibraries = androidNativeRelatives.map(fromRoot);
const missingAndroid = androidNativeRelatives.filter((_, index) => !existsSync(androidLibraries[index]!));
if (missingAndroid.length) {
  throw new Error(`The release package must contain the Android runtimes. Missing: ${missingAndroid.join(", ")}. Build them with \`bun run build:native:android\`.`);
}
// bun pm pack names scoped packages <scope>-<name>-<version>.tgz.
const tarballName = `tarve-core-${policy.version}.tgz`;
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
  const packedManifest = await Bun.file(join(extraction, "package", "package.json")).json() as { version: string };
  if (packedManifest.version !== policy.version) {
    throw new Error(`Packed version ${packedManifest.version} does not match ${policy.version}.`);
  }
  for (const [file, name] of [[icons, "@tarve/react-icons"], [svelte, "@tarve/svelte"]] as const) {
    const directory = join(extraction, name.replace("@tarve/", ""));
    await mkdir(directory, { recursive: true });
    await run(["tar", "-xzf", file, "-C", directory]);
    const packed = await Bun.file(join(directory, "package", "package.json")).json() as { name: string; version: string; peerDependencies?: Record<string, string> };
    if (packed.name !== name || packed.version !== policy.version || packed.peerDependencies?.["@tarve/core"] !== `^${policy.version}`) {
      throw new Error(`Packed ${name} is ${packed.name}@${packed.version} (peer @tarve/core ${packed.peerDependencies?.["@tarve/core"]}), expected ${name}@${policy.version} with ^${policy.version}.`);
    }
  }
  for (const extra of extras) {
    const directory = join(extraction, extra.name.replace(/^@tarve\//, "tarve-"));
    await mkdir(directory, { recursive: true });
    await run(["tar", "-xzf", join(root, "dist", extra.file), "-C", directory]);
    const packed = await Bun.file(join(directory, "package", "package.json")).json() as { name: string; version: string; peerDependencies?: Record<string, string> };
    const badPeer = extra.peers.find(peer => packed.peerDependencies?.[peer] !== `^${policy.version}`);
    if (packed.name !== extra.name || packed.version !== policy.version || badPeer) {
      throw new Error(`Packed ${extra.name} is ${packed.name}@${packed.version}${badPeer ? ` (peer ${badPeer} ${packed.peerDependencies?.[badPeer]})` : ""}, expected ${extra.name}@${policy.version}.`);
    }
    const bin = (packed as { bin?: Record<string, string> }).bin;
    for (const path of Object.values(bin ?? {})) {
      if (!existsSync(join(directory, "package", path))) throw new Error(`Packed ${extra.name} lacks its bin ${path}`);
    }
    const natives = (packed as { tarve?: { native?: Record<string, string> } }).tarve?.native;
    for (const [target, path] of Object.entries(natives ?? {})) {
      if (!existsSync(join(directory, "package", path))) throw new Error(`Packed ${extra.name} lacks its ${target} library ${path}`);
    }
  }
  for (const plugin of plugins) {
    const directory = join(extraction, plugin.file);
    await mkdir(directory, { recursive: true });
    await run(["tar", "-xzf", join(root, "dist", plugin.file), "-C", directory]);
    const packed = await Bun.file(join(directory, "package", "package.json")).json() as { name: string; version: string; peerDependencies?: Record<string, string> };
    if (packed.name !== plugin.name || packed.version !== policy.version || packed.peerDependencies?.["@tarve/core"] !== `^${policy.version}`) {
      throw new Error(`Packed ${plugin.name} is ${packed.name}@${packed.version} (peer @tarve/core ${packed.peerDependencies?.["@tarve/core"]}), expected ${plugin.name}@${policy.version} with ^${policy.version}.`);
    }
    for (const [target, path] of Object.entries(plugin.native)) {
      const library = join(directory, "package", path);
      if (!existsSync(library) || await sha256(library) !== await sha256(join(plugin.directory, path))) throw new Error(`Packed ${plugin.name} lacks its ${target} library ${path}`);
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
      { file: tarballName, sha256: await sha256(tarball) },
      { file: iconsName, sha256: await sha256(icons) },
      { file: headlessName, sha256: await sha256(headless) },
      { file: svelteName, sha256: await sha256(svelte) },
      ...await Promise.all(extras.map(async extra => ({ file: extra.file, sha256: await sha256(join(root, "dist", extra.file)) }))),
      ...await Promise.all(plugins.map(async plugin => ({ file: plugin.file, sha256: await sha256(join(root, "dist", plugin.file)) }))),
    ],
  };
  await writeFile(join(root, "dist/release-manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(JSON.stringify({ result: "PASS", ...manifest }, null, 2));
} finally {
  await rm(extraction, { recursive: true, force: true });
}
