import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, writeFileSync, readFileSync } from "node:fs";
import { mkdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { nativePath } from "#tarve/runtime";
import { bundleWithUpdateBoot, updateBootModules } from "./bun-prebundle";
import { fileImportAttributes } from "./esbuild-file-imports";
import { frameworkPlugins } from "./framework-plugins";
import { hostBuildTarget, isMacTarget, targetConfig } from "./targets";
import { metadataOverrides, smolExecArgv, type BuildOptions } from "./build";
import { buildMetadata, writeLinuxDesktopEntry } from "./package-metadata";
import { NATIVE_COMPATIBILITY_MANIFEST_NAME, assertNativeRuntimeCompatible, readNativeCompatibilityManifest, createNativeCompatibilityManifest } from "./native-runtime";
import { assertNodeVersion, targetNodeExecutable } from "./node-target";
import { pluginNativeRuntimeLines, pluginNativesForBuild } from "./plugins-build";
import type { PackHostConfig } from "./src/pack-host";
import { runtimeHost } from "./src/host";

export interface NodeBuildOptions extends BuildOptions {
  /** Node.js 26.10+ executable used to build the SEA. Defaults to the installed Node. */
  nodeExecutable?: string;
}

/** Bundle a TSX app and its native runtime into a Node.js single executable. */
export async function buildNode(options: NodeBuildOptions, packHost?: PackHostConfig): Promise<string> {
  const target = options.target ?? hostBuildTarget();
  if (!target) throw new Error(`Unsupported Node.js build host: ${process.platform}-${process.arch}`);
  // A single executable cannot start the Worker a macOS app runs in (src/main-thread.ts).
  if (isMacTarget(target)) throw new Error("--runtime node cannot build a macOS app yet; use --runtime bun (or txiki).");
  const config = targetConfig(target);
  const node = options.nodeExecutable ?? (runtimeHost().which("node") ?? "node");
  const version = execFileSync(node, ["--version"], { encoding: "utf8" }).trim();
  const match = /^v(\d+)\.(\d+)\./.exec(version);
  if (!match || Number(match[1]) < 26 || (Number(match[1]) === 26 && Number(match[2]) < 10)) {
    throw new Error(`Node.js 26.10+ is required for node:ffi inside a SEA (found ${version})`);
  }
  const { metadata, images, define } = buildMetadata(options.entrypoint, metadataOverrides(options));
  const outfile = resolve(options.outfile ?? `dist/${metadata.name}${config.executableSuffix}`);

  let executable: string | undefined;
  if (options.targetExecutable) {
    executable = resolve(options.targetExecutable);
    if (!existsSync(executable)) throw new Error(`Target Node.js executable is missing: ${executable}`);
    assertNodeVersion(executable, version.slice(1));
  }
  const library = resolve(options.nativeLibrary ?? (target === hostBuildTarget()
    ? nativePath()
    : join(import.meta.dirname, "../../native", config.nativeDirectory, config.nativeName)));
  if (!existsSync(library)) throw new Error(`Tarve native library missing: ${library}`);
  const temporary = mkdtempSync(join(tmpdir(), "tarve-node-build-"));
  try {
    const root = import.meta.dirname;
    const source = existsSync(join(root, "src/index.ts"));
    if (!options.nativeLibrary && (!source || target !== hostBuildTarget())) {
      const expected = source
        ? await createNativeCompatibilityManifest(resolve(root, "../.."), (JSON.parse(readFileSync(resolve(root, "../../package.json"), "utf8")) as { version: string }).version)
        : await readNativeCompatibilityManifest(join(root, NATIVE_COMPATIBILITY_MANIFEST_NAME));
      await assertNativeRuntimeCompatible(library, target, expected);
    }
    if (!executable && target !== hostBuildTarget()) {
      executable = await targetNodeExecutable(target, version.slice(1));
    }
    // Plugins' native libraries ride along as SEA assets, registered in #tarve/runtime.
    const plugins = pluginNativeRuntimeLines(pluginNativesForBuild(options.entrypoint, target).embeds, "embedded").join("\n");
    const libraryBytes = readFileSync(library);
    const libraryDigest = { sha256: createHash("sha256").update(libraryBytes).digest("hex"), size: libraryBytes.byteLength };
    // Build-time tools load lazily and stay external, so an app that imports
    // @tarve/core/build (e.g. Studio) still starts inside a Node single executable.
    const { build: bundle } = await import("esbuild");
    const entryPoint = packHost ? (await import("./pack-build")).writeHostEntry(temporary, options.entrypoint, packHost) : resolve(options.entrypoint);
    const frameworks = await frameworkPlugins(options.entrypoint);
    const result = await bundleWithUpdateBoot(updateBootModules(config.platform), inject => bundle({
      entryPoints: [entryPoint],
      outfile: join(temporary, "app.mjs"),
      bundle: true,
      platform: "node",
      format: "esm",
      target: "node26",
      jsx: "automatic",
      jsxImportSource: "@tarve/core",
      loader: { ".png": "file", ".jpg": "file", ".jpeg": "file", ".webp": "file", ".gif": "file", ".svg": "file" },
      metafile: true,
      define,
      inject,
      external: ["esbuild"],
      plugins: [fileImportAttributes, ...frameworks, {
        name: "tarve-node-runtime",
        setup(build) {
          if (options.compileJsx) {
            build.onLoad({ filter: /\.[jt]sx$/ }, async args => {
              if (/[\\/]node_modules[\\/]/.test(args.path) || args.path.startsWith(join(root, "src"))) return undefined;
              const { compileJsx } = await import("./jsx-compile");
              return { contents: (await compileJsx(readFileSync(args.path, "utf8"))).code, loader: args.path.endsWith(".jsx") ? "jsx" : "tsx", resolveDir: dirname(args.path) };
            });
          }
          if (source) {
            build.onResolve({ filter: /^@tarve\/core(?:\/(?:jsx-runtime|jsx-dev-runtime))?$/ }, args => {
              const entry = args.path.slice("@tarve/core".length) || "/index";
              return { path: join(root, "src", `${entry.slice(1)}.ts`) };
            });
          }
          build.onResolve({ filter: /^#tarve\/runtime$/ }, () => ({ path: "native-runtime", namespace: "tarve-node" }));
          build.onLoad({ filter: /.*/, namespace: "tarve-node" }, () => ({
            // node:ffi loads a library inside the SEA's virtual file system from a fresh temporary
            // copy, which antivirus scans again on every launch; the asset cache file is scanned once.
            contents: [
              `import { join } from "node:path";`,
              `import { materializeAsset } from ${JSON.stringify(fileURLToPath(import.meta.resolve("#tarve/assets")))};`,
              `const digest = ${JSON.stringify(libraryDigest)};`,
              `export function nativePath() { return materializeAsset(join(import.meta.dirname, ${JSON.stringify(config.nativeName)}), ${JSON.stringify(config.nativeName)}, digest); }`,
              plugins,
            ].join("\n"),
            loader: "js",
              resolveDir: root,
          }));
        },
      }],
    }));
    const assets: Record<string, string> = { [config.nativeName]: seaPath(library) };
    for (const [path, output] of Object.entries(result.metafile.outputs)) {
      if (!output.entryPoint) assets[relative(temporary, resolve(path)).replaceAll("\\", "/")] = seaPath(resolve(path));
    }
    const sea = join(temporary, "sea.json");
    writeFileSync(sea, JSON.stringify({
      main: seaPath(join(temporary, "app.mjs")), mainFormat: "module", output: seaPath(outfile),
      ...(executable ? { executable: seaPath(executable) } : {}),
      useVfs: true, useCodeCache: false, useSnapshot: false, assets,
      execArgv: ["--disable-warning=ExperimentalWarning", ...(options.smol ? smolExecArgv("node") : [])], execArgvExtension: "env",
    }));
    await mkdir(dirname(outfile), { recursive: true });
    // Rebuild in place like `bun build --compile`; Node refuses an existing SEA output.
    await rm(outfile, { force: true });
    execFileSync(node, ["--build-sea", sea], { stdio: "pipe" });
    if (config.platform === "win32") {
      const tarveVersion = (JSON.parse(readFileSync(resolve(root, "../../package.json"), "utf8")) as { version: string }).version;
      (await import("./windows-executable")).brandWindowsExecutable(outfile, {
        name: metadata.name,
        version: metadata.version ?? tarveVersion,
        filename: basename(outfile),
        description: metadata.description,
        publisher: metadata.publisher,
        copyright: metadata.copyright,
        ico: images?.ico,
        systemImports: true,
      });
    }
    if (config.platform === "linux" && (metadata.icon || metadata.appId)) writeLinuxDesktopEntry(outfile, metadata, images?.png);
    return outfile;
  } finally {
    if (options.compileJsx) await (await import("./jsx-compile")).closeJsxCompiler();
    await rm(temporary, { recursive: true, force: true });
  }
}

function seaPath(path: string): string {
  return path.replaceAll("\\", "/");
}
