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
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { discoverPlugins, type PluginAndroidManifest, type PluginManifest } from "./src/plugins/discovery";
import { pluginTargetForBuild, type PluginTarget } from "./src/plugins/targets";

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

/** Orders Maven versions: numeric parts by value, and a release above its qualified builds (`1.0` > `1.0-rc1`). */
export function compareMavenVersions(a: string, b: string): number {
  const parts = (version: string) => version.split(/[.-]/).map(part => /^\d+$/.test(part) ? Number(part) : part);
  const [x, y] = [parts(a), parts(b)];
  for (let index = 0; index < Math.max(x.length, y.length); index++) {
    const [p, q] = [x[index], y[index]];
    if (p === q) continue;
    if (p === undefined) return typeof q === "number" ? -1 : 1;
    if (q === undefined) return typeof p === "number" ? 1 : -1;
    if (typeof p === "number" && typeof q === "number") return p - q;
    if (typeof p !== typeof q) return typeof p === "number" ? 1 : -1;
    return p < q ? -1 : 1;
  }
  return 0;
}

/** A Maven artifact (`group:artifact:version@aar|jar`) and its lowercase hex sha256, or an absolute .aar/.jar path. */
export type PluginAndroidLibrary = { maven: string; sha256: string } | { path: string };

/**
 * A plugin's Android build input: discovery's `tarve.android` entries, plus `"java":
 * ["./android/java"]` source directories that compile into the APK with the runtime's classes,
 * against the `"libraries"`: Maven artifacts (`{ "maven": "group:artifact:version@aar",
 * "sha256": "…" }`, a .jar by default) the build downloads once and checks against `sha256`, or an
 * .aar/.jar inside the plugin (`{ "path": "./libs/x.aar" }`). An .aar's classes, resources,
 * assets, native libraries and manifest are packed and merged. The list is the whole closure:
 * dependencies are not resolved, and nothing else is downloaded. `${applicationId}` in
 * permissions and entries stands for the app's package name.
 */
export interface PluginAndroidBuild extends PluginAndroidManifest {
  /** Absolute directories of .java sources. */
  java: string[];
  libraries: PluginAndroidLibrary[];
}

/** `group:artifact:version`, `@aar` or `@jar` (the default) added; undefined when it is not one, or a part would leave its directory. */
export function mavenCoordinate(text: string): string | undefined {
  const match = /^([\w-]+(?:\.[\w-]+)*):([\w.-]+):([\w.+-]+)(@(?:aar|jar))?$/.exec(text);
  if (!match || [match[2], match[3]].some(part => part === "." || part === "..")) return undefined;
  return match[4] ? text : `${text}@jar`;
}

/** `tarve.android.java` and `tarve.android.libraries` of a discovered plugin; read only by Android builds. */
function androidCode(plugin: PluginManifest): Pick<PluginAndroidBuild, "java" | "libraries"> {
  const { name, directory } = plugin;
  const pkg = JSON.parse(readFileSync(join(directory, "package.json"), "utf8")) as { tarve: { android?: Record<string, unknown> } };
  const { java = [], libraries = [] } = pkg.tarve.android ?? {};
  if (!Array.isArray(java) || java.some(item => typeof item !== "string" || !item.trim())) throw new TypeError(`${name}: tarve.android.java must be an array of strings`);
  if (!Array.isArray(libraries)) throw new TypeError(`${name}: tarve.android.libraries must be an array`);
  return {
    java: (java as string[]).map(item => resolve(directory, item.trim())),
    libraries: libraries.map((library: unknown): PluginAndroidLibrary => {
      const { maven, sha256, path } = (library ?? {}) as Record<string, unknown>;
      if (typeof path === "string" && maven === undefined && sha256 === undefined) {
        const file = resolve(directory, path);
        const inside = relative(directory, file);
        if (!/\.(?:aar|jar)$/i.test(path) || !inside || inside === ".." || inside.startsWith(`..${sep}`) || isAbsolute(inside)) {
          throw new TypeError(`${name}: tarve.android.libraries path ${JSON.stringify(path)} must be an .aar or a .jar inside the plugin`);
        }
        return { path: file };
      }
      const coordinate = typeof maven === "string" ? mavenCoordinate(maven) : undefined;
      if (!coordinate || typeof sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(sha256)) {
        throw new TypeError(`${name}: each tarve.android.libraries entry is { "maven": "group:artifact:version[@aar|@jar]", "sha256": "<64 hex digits>" } or { "path": "./lib.aar" }, got ${JSON.stringify(library)}`);
      }
      return { maven: coordinate, sha256: sha256.toLowerCase() };
    }),
  };
}

/**
 * What the app's plugins add to its Android build (their package.json `tarve.android`):
 * permissions, elements for `<manifest>` and `<application>`, Java source directories and local
 * libraries, each kept once, and their Maven libraries, the highest version of each module when
 * plugins differ (as Gradle resolves); one coordinate pinned to two digests is refused.
 */
export function androidPluginManifest(entrypoint: string): PluginAndroidBuild {
  const merged: PluginAndroidBuild = { permissions: [], manifest: [], application: [], java: [], libraries: [] };
  const modules = new Map<string, { version: string; library: PluginAndroidLibrary; plugin: string }>();
  for (const plugin of appPlugins(entrypoint)) {
    const android = { ...plugin.android, ...androidCode(plugin) };
    for (const key of ["permissions", "manifest", "application", "java"] as const) {
      for (const item of android[key]) if (!merged[key].includes(item)) merged[key].push(item);
    }
    for (const library of android.libraries) {
      if ("path" in library) {
        modules.set(library.path, { version: "", library, plugin: plugin.name });
        continue;
      }
      const [group, artifact, version] = library.maven.replace(/@\w+$/, "").split(":") as [string, string, string];
      const chosen = modules.get(`${group}:${artifact}`);
      if (chosen && "maven" in chosen.library && chosen.library.maven === library.maven && chosen.library.sha256 !== library.sha256) {
        throw new Error(`Plugins ${chosen.plugin} and ${plugin.name} pin ${library.maven} to different sha256 digests.`);
      }
      if (!chosen || compareMavenVersions(version, chosen.version) > 0) modules.set(`${group}:${artifact}`, { version, library, plugin: plugin.name });
    }
  }
  merged.libraries = [...modules.values()].map(module => module.library);
  return merged;
}

/** The MSIX device capabilities the app's plugins declare (their package.json `tarve.windows.deviceCapabilities`), each kept once. */
export function windowsPluginDeviceCapabilities(entrypoint: string): string[] {
  return [...new Set(appPlugins(entrypoint).flatMap(plugin => plugin.windows.deviceCapabilities))];
}

function appPlugins(entrypoint: string) {
  const { plugins, problems } = discoverPlugins({ root: dirname(resolve(entrypoint)) });
  if (problems.length) throw new Error(`Tarve plugins: ${problems.map(problem => `${problem.package}: ${problem.message}`).join("; ")}`);
  return plugins;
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
