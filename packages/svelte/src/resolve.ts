import { existsSync, readFileSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
let svelteRoot: string | undefined;
let svelteExports: Record<string, string | Record<string, string>> | undefined;

/** Bare `svelte` imports always resolve to Svelte's client build, from this package, so every component shares one runtime. */
export function resolveSvelte(specifier: string): string {
  if (!svelteRoot) {
    const manifest = require.resolve("svelte/package.json");
    svelteRoot = dirname(manifest);
    svelteExports = JSON.parse(readFileSync(manifest, "utf8")).exports;
  }
  const subpath = specifier === "svelte" ? "." : "./" + specifier.slice("svelte/".length);
  const entry = svelteExports![subpath];
  if (entry === undefined) throw new Error(`Svelte does not export "${specifier}"`);
  const file = typeof entry === "string" ? entry : entry.browser ?? entry.default;
  if (!file) throw new Error(`Svelte has no client entry for "${specifier}"`);
  return join(svelteRoot, file);
}

/** `@tarve/svelte` and its subpaths, from any importer (compiled components import them). */
export function resolveTarveSvelte(specifier: string): string {
  const subpath = specifier === "@tarve/svelte" ? "index" : specifier.slice("@tarve/svelte/".length);
  return join(here, subpath + ".ts");
}

export const SVELTE_SPECIFIER = /^svelte(\/.*)?$/;
export const TARVE_SVELTE_SPECIFIER = /^@tarve\/svelte(\/.*)?$/;

/** The `style` entry of a package's `exports` value (nested conditions included). */
function styleEntry(entry: unknown): string | undefined {
  if (typeof entry === "string") return entry.endsWith(".css") ? entry : undefined;
  if (!entry || typeof entry !== "object") return undefined;
  const conditions = entry as Record<string, unknown>;
  return styleEntry(conditions.style) ?? styleEntry(conditions.import) ?? styleEntry(conditions.default);
}

/** The file an `@import` in a sheet of `directory` names: beside it, else in a package (its `style` entry), as bundlers resolve it. */
export function resolveStyle(url: string, directory: string): string | undefined {
  const beside = join(directory, url);
  if (statSync(beside, { throwIfNoEntry: false })?.isFile()) return beside;
  const [, name, path] = /^(@[^/]+\/[^/]+|[^./][^/]*)(\/.+)?$/.exec(url) ?? [];
  if (!name) return undefined;
  for (let from = directory; ; from = dirname(from)) {
    const root = join(from, "node_modules", name);
    const manifest = join(root, "package.json");
    if (existsSync(manifest)) {
      const { exports, style } = JSON.parse(readFileSync(manifest, "utf8")) as { exports?: Record<string, unknown>; style?: string };
      const subpath = path ? "." + path : ".";
      const keys = exports && typeof exports === "object" ? Object.keys(exports) : [];
      const pattern = keys.find(key => key.includes("*") && subpath.startsWith(key.split("*")[0]!) && subpath.endsWith(key.split("*")[1]!));
      const [head = "", tail = ""] = pattern?.split("*") ?? [];
      const entry = styleEntry(exports?.[subpath] ?? (!path && !keys.some(key => key.startsWith(".")) ? exports : undefined))
        ?? (pattern ? styleEntry(exports![pattern])?.replaceAll("*", subpath.slice(head.length, subpath.length - tail.length)) : undefined);
      const file = [entry, path ? path.slice(1) : style ?? "index.css", path && path.slice(1) + ".css"].filter(item => item !== undefined).map(item => join(root, item)).find(item => statSync(item, { throwIfNoEntry: false })?.isFile());
      if (file) return file;
    }
    if (dirname(from) === from) return undefined;
  }
}

/** Absolute path of a `svelte` or `@tarve/svelte` specifier, with forward slashes (valid for Bun and esbuild). */
export function resolveImport(specifier: string): string {
  const path = SVELTE_SPECIFIER.test(specifier) ? resolveSvelte(specifier) : resolveTarveSvelte(specifier);
  return path.replace(/\\/g, "/");
}
