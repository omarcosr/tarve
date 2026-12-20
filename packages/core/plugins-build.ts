// `tarve build` side of plugins: finds the native libraries the app's plugins ship for the
// build target and generates the code that registers them inside the executable, where
// `ctx.loadLibrary()` finds them before any package.json path.
//
// Bun executables, Node.js single executables and txiki.js executables: each library is embedded
// as a file asset (`import x from "<lib>" with { type: "file" }`, which every runtime's bundler
// turns into a path) and extracted once, on first use, into the same digest-checked cache as
// Tarve's own runtime (embedded-assets.ts). macOS .app bundles: libraries are copied into
// Contents/Frameworks next to the runtime and signed with the bundle.
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { discoverPlugins, type PluginAndroidManifest } from "./src/plugins/discovery";
import { pluginTargetForBuild, type PluginTarget } from "./src/plugins/targets";

export type { PluginAndroidLibrary, PluginAndroidManifest } from "./src/plugins/discovery";

export interface PluginNativeEmbed {
  /** Plugin package name (the registry key `ctx.loadLibrary` looks up). */
  plugin: string;
  target: PluginTarget;
  /** Library on disk. */
  path: string;
  /** Name it gets once extracted (or in Contents/Frameworks). */
  fileName: string;
  sha256: string;
  size: number;
}

export interface PluginNativePlan {
  target: PluginTarget | undefined;
  embeds: PluginNativeEmbed[];
  /** Plugins with native libraries, none of them for this target: they must cope without one. */
  withoutTarget: string[];
}

/** The plugin libraries to embed for an app entry and a build target (`windows-x64`, `darwin-arm64`, `arm64-v8a`…). */
export function planPluginNatives(entrypoint: string, buildTarget: string): PluginNativePlan {
  const target = pluginTargetForBuild(buildTarget);
  const plan: PluginNativePlan = { target, embeds: [], withoutTarget: [] };
  const { plugins, problems } = discoverPlugins({ root: dirname(resolve(entrypoint)) });
  if (problems.length) {
    throw new Error(`Tarve plugins: ${problems.map(problem => `${problem.package}: ${problem.message}`).join("; ")}`);
  }
  for (const manifest of plugins) {
    const declared = Object.keys(manifest.native);
    if (!declared.length) continue;
    const path = target ? manifest.native[target] : undefined;
    if (!path) {
      plan.withoutTarget.push(manifest.name);
      continue;
    }
    if (!existsSync(path)) {
      throw new Error(`Plugin ${manifest.name}: native library for ${target} is missing: ${path}. Build it (cargo build --release --target …) or remove it from tarve.native.`);
    }
    const bytes = readFileSync(path);
    plan.embeds.push({
      plugin: manifest.name,
      target: target!,
      path,
      fileName: basename(path),
      sha256: createHash("sha256").update(bytes).digest("hex"),
      size: bytes.byteLength,
    });
  }
  const names = new Map<string, string>();
  for (const embed of plan.embeds) {
    const other = names.get(embed.fileName.toLowerCase());
    if (other) throw new Error(`Plugins ${other} and ${embed.plugin} both ship a library named ${embed.fileName}; rename one.`);
    names.set(embed.fileName.toLowerCase(), embed.plugin);
  }
  return plan;
}

/** `planPluginNatives` for a `tarve build` of any runtime, warning about plugins that ship nothing for the target. */
export function pluginNativesForBuild(entrypoint: string, buildTarget: string): PluginNativePlan {
  const plan = planPluginNatives(entrypoint, buildTarget);
  if (plan.withoutTarget.length) {
    console.warn(`Tarve: plugin${plan.withoutTarget.length > 1 ? "s" : ""} ${plan.withoutTarget.join(", ")} ship no native library for ${plan.target ?? (buildTarget || "this target")}.`);
  }
  return plan;
}

/**
 * The source of a module that registers the embedded libraries on its own (Node.js SEA and
 * txiki.js builds add it to their `#tarve/runtime`): the "embedded" lines and their import
 * of `materializeAsset` from `assetsModule` (embedded-assets.ts).
 */
export function pluginNativeModule(embeds: readonly PluginNativeEmbed[], assetsModule: string): string {
  if (!embeds.length) return "";
  return [`import { materializeAsset } from ${JSON.stringify(assetsModule)};`, ...pluginNativeRuntimeLines(embeds, "embedded")].join("\n");
}

/**
 * Lines for the generated `#tarve/runtime` module of an executable that register the
 * embedded libraries. `frameworks`: macOS bundles, whose libraries sit in Contents/Frameworks;
 * `executable`: beside the executable (Android's `--runtime bun`, extracted into the app's
 * native library directory); both need `dirname`/`join` imported from node:path. `apk`: the
 * APK's lib/<abi>/, which the app's linker namespace opens by file name. `embedded`: the
 * module must import `materializeAsset`.
 */
export function pluginNativeRuntimeLines(embeds: readonly PluginNativeEmbed[], layout: "embedded" | "frameworks" | "executable" | "apk"): string[] {
  if (!embeds.length) return [];
  const lines = [`const __tarvePlugins = (globalThis[Symbol.for("tarve.pluginNatives")] ??= {});`];
  embeds.forEach((embed, index) => {
    const name = JSON.stringify(embed.plugin);
    const target = JSON.stringify(embed.target);
    const fileName = JSON.stringify(embed.fileName);
    if (layout === "frameworks") {
      lines.push(`__tarvePlugins[${name}] = { ...__tarvePlugins[${name}], [${target}]: () => join(dirname(process.execPath), "..", "Frameworks", ${fileName}) };`);
    } else if (layout === "executable") {
      lines.push(`__tarvePlugins[${name}] = { ...__tarvePlugins[${name}], [${target}]: () => join(dirname(process.execPath), ${fileName}) };`);
    } else if (layout === "apk") {
      lines.push(`__tarvePlugins[${name}] = { ...__tarvePlugins[${name}], [${target}]: () => ${fileName} };`);
    } else {
      const digest = JSON.stringify({ sha256: embed.sha256, size: embed.size });
      lines.unshift(`import __tarvePluginLibrary${index} from ${JSON.stringify(embed.path)} with { type: "file" };`);
      lines.push(`__tarvePlugins[${name}] = { ...__tarvePlugins[${name}], [${target}]: () => materializeAsset(__tarvePluginLibrary${index}, ${fileName}, ${digest}) };`);
    }
  });
  return lines;
}

/**
 * What the app's plugins add to its Android app (their package.json `tarve.android`):
 * permissions, elements for `<manifest>` and `<application>`, Java source directories and
 * libraries, each kept once. Two plugins that need one Maven artifact at different versions
 * (or with different checksums) are refused.
 */
export function androidPluginManifest(entrypoint: string): PluginAndroidManifest {
  const { plugins, problems } = discoverPlugins({ root: dirname(resolve(entrypoint)) });
  if (problems.length) throw new Error(`Tarve plugins: ${problems.map(problem => `${problem.package}: ${problem.message}`).join("; ")}`);
  const merged: PluginAndroidManifest = { permissions: [], manifest: [], application: [], java: [], libraries: [] };
  const artifacts = new Map<string, { maven: string; sha256: string; plugin: string }>();
  for (const plugin of plugins) {
    for (const key of ["permissions", "manifest", "application", "java"] as const) {
      for (const item of plugin.android[key]) if (!merged[key].includes(item)) merged[key].push(item);
    }
    for (const library of plugin.android.libraries) {
      if ("path" in library) {
        if (!merged.libraries.some(other => "path" in other && other.path === library.path)) merged.libraries.push(library);
        continue;
      }
      const key = library.maven.split(":").slice(0, 2).join(":");
      const other = artifacts.get(key);
      if (other && (other.maven !== library.maven || other.sha256 !== library.sha256)) {
        throw new Error(`Plugins ${other.plugin} and ${plugin.name} need ${key} as ${other.maven} (sha256 ${other.sha256}) and ${library.maven} (sha256 ${library.sha256}); they must agree on one.`);
      }
      if (other) continue;
      artifacts.set(key, { ...library, plugin: plugin.name });
      merged.libraries.push(library);
    }
  }
  return merged;
}

/** File names the APK's lib/<abi>/ already uses for Tarve itself. */
const ANDROID_RESERVED_LIBRARIES = new Set(["libtarve_native.so", "libtarveapp.so", "libtarvebun.so"]);

/**
 * The plugin libraries an APK packs as lib/<abi>/<fileName>, one plan per ABI
 * (`arm64-v8a`, `x86_64`). Android installs only `lib*.so` files from lib/, so other
 * names are refused here rather than missing on the device.
 */
export function androidPluginNatives(entrypoint: string, abis: readonly string[]): { abi: string; embed: PluginNativeEmbed }[] {
  const planned = abis.flatMap(abi => pluginNativesForBuild(entrypoint, abi).embeds.map(embed => ({ abi, embed })));
  for (const { embed } of planned) {
    if (!/^lib[A-Za-z0-9_.+-]+\.so$/.test(embed.fileName)) {
      throw new Error(`Plugin ${embed.plugin}: Android installs native libraries named lib<name>.so; ${embed.fileName} (${embed.target}) is not one.`);
    }
    if (ANDROID_RESERVED_LIBRARIES.has(embed.fileName)) {
      throw new Error(`Plugin ${embed.plugin}: ${embed.fileName} is a name Tarve's own Android libraries use; rename the plugin's library.`);
    }
  }
  return planned;
}
