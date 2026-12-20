// Plugin discovery: the packages an app depends on that declare a package.json `tarve` field
// with `plugin` (the JS entry) and optionally `native` (a library per target):
//
//   "tarve": {
//     "tarvePluginApi": 1,
//     "plugin": "./dist/plugin.js",
//     "native": { "win32-x64": "./native/hello.dll", "linux-x64": "./native/libhello.so" },
//     "android": { "permissions": ["CAMERA"], "application": ["<meta-data android:name=\"…\" android:value=\"…\"/>"], "java": ["./android/java"] }
//   }
//
// Used by `tarve build` (to embed the target's libraries), by `ctx.loadLibrary()` without
// paths in development, and by `loadPlugins()`. Node.js APIs only: it runs under Bun,
// Node.js and the build CLI alike.
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { isPluginTarget, type PluginTarget } from "./targets";

/** Major version of the plugin API this Tarve implements (`tarve.tarvePluginApi` of a plugin). */
export const PLUGIN_API_VERSION = 1;

export interface PluginManifest {
  /** package.json `name`. */
  name: string;
  version: string;
  /** Package directory. */
  directory: string;
  /** Plugin API major version the plugin was written against. */
  apiVersion: number;
  /** Absolute path of the JS entry (`tarve.plugin`). */
  entry: string;
  /** Absolute library path per target (`tarve.native`). */
  native: Partial<Record<PluginTarget, string>>;
  /** What the plugin adds to an APK's manifest (`tarve.android`). */
  android: PluginAndroidManifest;
}

/**
 * `tarve.android` of a plugin: `{ "permissions": ["CAMERA"], "manifest": ["<uses-feature …/>"],
 * "application": ["<meta-data …/>"], "java": ["./android/java"], "libraries": [{ "maven":
 * "com.example:lib:1.0.0@aar", "sha256": "…" }] }`. `manifest` entries go inside `<manifest>`,
 * `application` entries inside `<application>` (`${applicationId}` stands for the app's package
 * name); `java` directories are compiled into the APK's code with Tarve's own; `libraries` (Maven
 * artifacts, downloaded once and checked against their sha256, or `{ "path": "./x.aar" }`) are
 * compiled against and packed, an .aar's resources and manifest merged into the app's.
 * `tarve build --target android` merges them into the app's.
 */
export interface PluginAndroidManifest {
  permissions: string[];
  manifest: string[];
  application: string[];
  /** Absolute directories of Java sources. */
  java: string[];
  libraries: PluginAndroidLibrary[];
}

/** A Maven artifact (`group:artifact:version`, `@aar` for an Android library) and its sha256, or a local .jar/.aar (absolute). */
export type PluginAndroidLibrary = { maven: string; sha256: string } | { path: string };

const MAVEN = /^[\w.-]+:[\w.-]+:[\w.+-]+(?:@(?:aar|jar))?$/;

const XML_NAME = /[A-Za-z_][\w.:-]*/y;
const XML_SPACE = /[ \t\r\n]*/y;
const XML_REFERENCE = /&(?:amp|lt|gt|quot|apos|#[0-9]+|#x[0-9A-Fa-f]+);/y;

/**
 * Whether `text` is exactly one well-formed XML element (`<tag …/>` or `<tag …>…</tag>`, with
 * nested elements, text and character references), as a plugin contributes to the Android
 * manifest. No comments, CDATA, processing instructions or declarations, and nothing before or
 * after it: those could hide or close the elements around it once merged.
 */
export function isSingleXmlElement(text: string): boolean {
  let at = 0;
  const take = (pattern: RegExp): string | undefined => {
    pattern.lastIndex = at;
    const match = pattern.exec(text);
    if (match) at = pattern.lastIndex;
    return match?.[0];
  };
  const element = (depth: number): boolean => {
    if (depth > 32 || text[at] !== "<") return false;
    at++;
    const name = take(XML_NAME);
    if (!name) return false;
    const attributes = new Set<string>();
    for (;;) {
      const spaced = take(XML_SPACE)!.length > 0;
      if (text.startsWith("/>", at)) { at += 2; return true; }
      if (text[at] === ">") { at++; break; }
      const attribute = spaced ? take(XML_NAME) : undefined;
      if (!attribute || attributes.has(attribute)) return false;
      attributes.add(attribute);
      take(XML_SPACE);
      if (text[at] !== "=") return false;
      at++;
      take(XML_SPACE);
      const quote = text[at];
      if (quote !== '"' && quote !== "'") return false;
      for (at++; text[at] !== quote; ) {
        if (at >= text.length || text[at] === "<") return false;
        if (text[at] === "&") { if (!take(XML_REFERENCE)) return false; } else at++;
      }
      at++;
    }
    for (;;) {
      if (at >= text.length || text.startsWith("]]>", at)) return false;
      if (text.startsWith("</", at)) {
        at += 2;
        if (take(XML_NAME) !== name) return false;
        take(XML_SPACE);
        return text[at++] === ">";
      }
      if (text[at] === "<") { if (!element(depth + 1)) return false; }
      else if (text[at] === "&") { if (!take(XML_REFERENCE)) return false; }
      else at++;
    }
  };
  return element(0) && at === text.length;
}

function readAndroid(value: unknown, name: string, directory: string): PluginAndroidManifest {
  const android: PluginAndroidManifest = { permissions: [], manifest: [], application: [], java: [], libraries: [] };
  if (value === undefined) return android;
  if (!value || typeof value !== "object" || Array.isArray(value)) throw new TypeError(`${name}: tarve.android must be an object`);
  const { java, libraries } = value as Record<string, unknown>;
  if (java !== undefined) {
    if (!Array.isArray(java) || java.some(item => typeof item !== "string" || !item.trim())) throw new TypeError(`${name}: tarve.android.java must be an array of directories`);
    android.java = (java as string[]).map(item => resolve(directory, item));
  }
  if (libraries !== undefined) {
    if (!Array.isArray(libraries)) throw new TypeError(`${name}: tarve.android.libraries must be an array`);
    android.libraries = libraries.map((library: unknown): PluginAndroidLibrary => {
      const { maven, sha256, path } = (library ?? {}) as Record<string, unknown>;
      if (typeof path === "string" && path.trim() && maven === undefined) {
        if (!/\.(?:aar|jar)$/i.test(path)) throw new TypeError(`${name}: tarve.android.libraries path ${JSON.stringify(path)} must be an .aar or a .jar`);
        return { path: resolve(directory, path) };
      }
      if (typeof maven !== "string" || !MAVEN.test(maven) || typeof sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(sha256)) {
        throw new TypeError(`${name}: each tarve.android.libraries entry is { "maven": "group:artifact:version[@aar]", "sha256": "<64 hex digits>" } or { "path": "./lib.aar" }, got ${JSON.stringify(library)}`);
      }
      return { maven, sha256: sha256.toLowerCase() };
    });
  }
  for (const key of ["permissions", "manifest", "application"] as const) {
    const list = (value as Record<string, unknown>)[key];
    if (list === undefined) continue;
    if (!Array.isArray(list) || list.some(item => typeof item !== "string" || !item.trim())) throw new TypeError(`${name}: tarve.android.${key} must be an array of strings`);
    for (const item of list as string[]) {
      if (key !== "permissions" && !isSingleXmlElement(item.trim())) {
        throw new TypeError(`${name}: tarve.android.${key} entries must each be exactly one well-formed XML element (no comments, CDATA or processing instructions), got ${JSON.stringify(item)}`);
      }
      android[key].push(item.trim());
    }
  }
  return android;
}

export interface DiscoveryProblem {
  package: string;
  message: string;
}

export interface PluginDiscovery {
  plugins: PluginManifest[];
  /** Packages that declare a plugin Tarve cannot use (bad manifest, newer plugin API). */
  problems: DiscoveryProblem[];
}

export interface DiscoverPluginsOptions {
  /** The app's package directory, or any directory inside it (default: process.cwd()). */
  root?: string;
  /** Also look at devDependencies (default false: plugins ship with the app, so they are dependencies). */
  includeDev?: boolean;
}

type PackageJson = Record<string, unknown> & { name?: unknown; version?: unknown; tarve?: unknown };

function readJson(path: string): PackageJson | undefined {
  try { return JSON.parse(readFileSync(path, "utf8")) as PackageJson; } catch { return undefined; }
}

function isDirectory(path: string): boolean {
  try { return statSync(path).isDirectory(); } catch { return false; }
}

/** The nearest directory at or above `start` holding a package.json. */
export function findPackageRoot(start: string): string | undefined {
  let directory = resolve(start);
  if (!isDirectory(directory)) directory = dirname(directory);
  for (;;) {
    if (existsSync(join(directory, "package.json"))) return directory;
    const parent = dirname(directory);
    if (parent === directory) return undefined;
    directory = parent;
  }
}

/** Node.js resolution of a dependency's directory: `node_modules/<name>` here or in any parent. */
export function resolvePackageDirectory(name: string, from: string): string | undefined {
  let directory = resolve(from);
  for (;;) {
    const candidate = join(directory, "node_modules", ...name.split("/"));
    if (existsSync(join(candidate, "package.json"))) return candidate;
    const parent = dirname(directory);
    if (parent === directory) return undefined;
    directory = parent;
  }
}

/**
 * Reads a package's plugin manifest. `undefined`: not a plugin (no `tarve.plugin`).
 * Throws on a plugin manifest Tarve cannot use.
 */
export function readPluginManifest(directory: string, pkg: PackageJson | undefined = readJson(join(directory, "package.json"))): PluginManifest | undefined {
  if (!pkg) return undefined;
  const tarve = pkg.tarve as Record<string, unknown> | undefined;
  if (!tarve || typeof tarve !== "object" || tarve.plugin === undefined) return undefined;
  const name = typeof pkg.name === "string" && pkg.name ? pkg.name : undefined;
  if (!name) throw new TypeError(`${directory}: a plugin package needs a name`);
  if (typeof tarve.plugin !== "string" || !tarve.plugin.trim()) throw new TypeError(`${name}: tarve.plugin must be a path to the plugin's JS entry`);
  const apiVersion = tarve.tarvePluginApi ?? 1;
  if (typeof apiVersion !== "number" || !Number.isInteger(apiVersion) || apiVersion < 1) {
    throw new TypeError(`${name}: tarve.tarvePluginApi must be a positive integer`);
  }
  if (apiVersion > PLUGIN_API_VERSION) {
    throw new Error(`${name} needs Tarve plugin API ${apiVersion}; this Tarve implements ${PLUGIN_API_VERSION}. Update @tarve/core.`);
  }
  const native: Partial<Record<PluginTarget, string>> = {};
  if (tarve.native !== undefined) {
    if (!tarve.native || typeof tarve.native !== "object" || Array.isArray(tarve.native)) throw new TypeError(`${name}: tarve.native must map targets to library paths`);
    for (const [target, path] of Object.entries(tarve.native)) {
      if (!isPluginTarget(target)) throw new TypeError(`${name}: unknown tarve.native target "${target}"`);
      if (typeof path !== "string" || !path.trim()) throw new TypeError(`${name}: tarve.native["${target}"] must be a path`);
      native[target] = isAbsolute(path) ? path : resolve(directory, path);
    }
  }
  return {
    name,
    version: typeof pkg.version === "string" ? pkg.version : "0.0.0",
    directory,
    apiVersion,
    entry: resolve(directory, tarve.plugin),
    native,
    android: readAndroid(tarve.android, name, directory),
  };
}

/**
 * The plugins of the app whose package contains `root`: its own package when it is a plugin
 * (a plugin's demo app), then its `dependencies` and `optionalDependencies`, in that order.
 */
export function discoverPlugins(options: DiscoverPluginsOptions = {}): PluginDiscovery {
  const discovery: PluginDiscovery = { plugins: [], problems: [] };
  const root = findPackageRoot(options.root ?? process.cwd());
  if (!root) return discovery;
  const pkg = readJson(join(root, "package.json"));
  if (!pkg) return discovery;
  const seen = new Set<string>();
  const add = (directory: string, label: string) => {
    try {
      const manifest = readPluginManifest(directory);
      if (manifest && !seen.has(manifest.name)) {
        seen.add(manifest.name);
        discovery.plugins.push(manifest);
      }
    } catch (error) {
      discovery.problems.push({ package: label, message: (error as Error).message });
    }
  };
  add(root, typeof pkg.name === "string" ? pkg.name : root);
  const dependencies = [pkg.dependencies, pkg.optionalDependencies, ...options.includeDev ? [pkg.devDependencies] : []]
    .flatMap(list => list && typeof list === "object" ? Object.keys(list) : []);
  for (const name of new Set(dependencies)) {
    const directory = resolvePackageDirectory(name, root);
    if (directory) add(directory, name);
  }
  return discovery;
}

/** A discovered plugin's library for `target`, or why there is none. */
export function pluginNativeFor(manifest: PluginManifest, target: PluginTarget): string | undefined {
  return manifest.native[target];
}
