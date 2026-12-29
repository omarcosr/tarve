import { existsSync, rmSync } from "node:fs";
import { copyFile, mkdir, readFile } from "node:fs/promises";
import { spawn, spawnSync } from "node:child_process";
import { builtinModules } from "node:module";
import { basename, join, resolve } from "node:path";
import type { Plugin } from "esbuild";
import { frameworkPlugins } from "./framework-plugins";
import { chosenBuildTarget, userLinkerConfigured } from "./rust-app";
import { linkCommand, linkEnvironment, linkScript, readLinkReports, type LinkReport } from "./rust-link";
import { hostBuildTarget, targetConfig, type BuildTarget } from "./targets";

/** Optional subsystems of the native library (native/Cargo.toml `[features]`). */
export const NATIVE_FEATURES = ["vello-gpu", "syntax", "markdown", "net", "media", "scene3d", "images", "svg"] as const;
export type NativeFeature = typeof NATIVE_FEATURES[number];

export interface NativeFeatureReport {
  features: NativeFeature[];
  /** Why each feature is in: the API or literal that pulled it. */
  reasons: Partial<Record<NativeFeature, string>>;
}

const ASSET = /\.(?:png|jpe?g|webp|gif|svg|ico|ttf|otf|woff2?)$/i;
const CSS = /\.css$/i;
const CORE = /^(?:@tarve\/core(?:-internal)?|tarve)(?:\/.*)?$/;
/** XML namespaces in SVG icon sets are identifiers, not requests. */
const NAMESPACE = /^https?:\/\/www\.w3\.org\//;

/**
 * The app's code with @tarve/core left external, so only what the app itself uses is scanned. Files
 * it imports as text, and its CSS, are in it as text: a style sheet can draw an image (`url(…)`).
 */
export async function appSource(entrypoint: string): Promise<string> {
  const { build } = await import("esbuild");
  const external: Plugin = {
    name: "tarve-native-features",
    setup(builder) {
      builder.onResolve({ filter: CORE }, args => ({ path: args.path, external: true }));
      builder.onResolve({ filter: /.*/ }, async args => {
        // The path of a file read as text, resolved as esbuild does.
        if (args.pluginData?.text) return undefined;
        const name = args.path.replace(/^node:/, "");
        if (args.path.startsWith("node:") || args.path.startsWith("bun:") || args.path.startsWith("tjs:") || builtinModules.includes(name)) {
          return { path: args.path, external: true };
        }
        if (args.with?.type === "text" || CSS.test(args.path)) {
          const found = await builder.resolve(args.path, { kind: args.kind, importer: args.importer, resolveDir: args.resolveDir, pluginData: { text: true }, with: args.with });
          return found.errors.length || found.external ? { path: args.path, external: true } : { path: found.path, namespace: "tarve-native-features-text" };
        }
        if (args.with?.type === "file" || ASSET.test(args.path)) return { path: args.path, external: true };
        return undefined;
      });
      // The text stored where the bundle keeps it, though nothing reads it (a style sheet imported for its rules).
      builder.onLoad({ filter: /.*/, namespace: "tarve-native-features-text" }, async args => ({
        contents: `const text = ${JSON.stringify(await readFile(args.path, "utf8"))};\nglobalThis.__tarveScanned = text;\nexport default text;`,
        loader: "js",
      }));
    },
  };
  const result = await build({
    entryPoints: [resolve(entrypoint)],
    bundle: true,
    write: false,
    format: "esm",
    platform: "neutral",
    mainFields: ["module", "main"],
    target: "es2023",
    jsx: "automatic",
    jsxImportSource: "@tarve/core",
    logLevel: "silent",
    plugins: [external, ...await frameworkPlugins(entrypoint)],
  });
  return result.outputFiles.map(file => file.text).join("\n");
}

/** The names the app imports from @tarve/core, by local name; `namespaces`, its `import * as` and default import names. */
function coreImports(source: string): { names: Map<string, string>; namespaces: string[]; unseen?: string } {
  const names = new Map<string, string>();
  const namespaces: string[] = [];
  const from = String.raw`from\s*["'](?:@tarve\/core(?:-internal)?|tarve)(?:\/[^"']*)?["']`;
  for (const match of source.matchAll(new RegExp(String.raw`import\s*(?:[\w$]+\s*,\s*)?\{([^}]*)\}\s*${from}`, "g"))) {
    for (const part of match[1]!.split(",")) {
      const [name, local] = part.trim().split(/\s+as\s+/).map(word => word.trim());
      if (name) names.set(local || name, name);
    }
  }
  for (const match of source.matchAll(new RegExp(String.raw`import\s*(?:[\w$]+\s*,\s*)?\*\s*as\s+([\w$]+)\s*${from}`, "g"))) namespaces.push(match[1]!);
  for (const match of source.matchAll(new RegExp(String.raw`import\s+([\w$]+)\s*(?:,\s*(?:\{[^}]*\}|\*\s*as\s+[\w$]+)\s*)?${from}`, "g"))) namespaces.push(match[1]!);
  let unseen: string | undefined;
  const code = source.replace(/\bimport\s(?:[^;]*?\bfrom\s*)?["'][^"']*["']/g, "");
  for (const namespace of namespaces) {
    for (const member of code.matchAll(new RegExp(String.raw`(?<![\w$.])${escapeName(namespace)}\.([\w$]+)`, "g"))) names.set(`${namespace}.${member[1]}`, member[1]!);
    // Used other than by a member's name (`ns[key]`, passed on): any export may be drawn.
    if (new RegExp(String.raw`(?<![\w$.])${escapeName(namespace)}(?![\w$])(?!\s*\.\s*[\w$])`).test(code)) unseen ??= `@tarve/core as ${namespace}`;
  }
  // Named other than in an import: `import()`, a CommonJS library's `__require("@tarve/core")`, a `createRequire` function.
  if (/["'`]@tarve\/core(?:-internal)?(?:\/[^"'`]*)?["'`]|\(\s*["'`]tarve(?:\/[^"'`]*)?["'`]\s*\)/.test(code)) unseen ??= "@tarve/core loaded at run time";
  return { names, namespaces, ...unseen ? { unseen } : {} };
}

function escapeName(name: string): string {
  return name.replace(/\$/g, "\\$");
}

/**
 * Core exports that draw an image (an `image` node) and those that draw an SVG (an `svg` node:
 * `Svg`, every `Icon`), themselves or through another, or that take image files: the app's bundle
 * leaves @tarve/core out, so it shows only their names. native-features.test.ts keeps them in step
 * with packages/core/src.
 */
export const CORE_IMAGE_EXPORTS: readonly string[] = [
  "Image", "Avatar", "Message", "loadImageSource", "clearImageSourceCache", "createImageBitmap", "ImageBitmap", "OffscreenCanvas",
];
export const CORE_SVG_EXPORTS: readonly string[] = [
  "Svg", "Path", "Circle", "Ellipse", "Line", "Polyline", "Polygon", "SvgRect", "Icon", "TitleBar", "Modal", "Dialog",
  "Checkbox", "Accordion", "Select", "DropdownMenu", "ContextMenu", "Combobox", "Command", "CommandPalette", "Spinner",
  "AlertDialog", "Sheet", "Toast", "Toaster", "Menubar", "NativeSelect", "Drawer", "NavigationMenu", "Sidebar",
  "Questionnaire", "TreeView", "AppMenuBar",
  // A toast shows in the app's Toaster, and `app.menuBar` in a drawn menu bar where the system has none.
  "toast",
];
/** Elements that draw an image; elements that draw an SVG, themselves or as core expands them (a
 * `<select>`'s chevron, a `<details>` marker, a checkbox's tick, media controls). */
export const IMAGE_ELEMENTS: readonly string[] = ["img", "image"];
export const SVG_ELEMENTS: readonly string[] = ["svg", "select", "details", "input", "audio", "video"];
/** What else hands images over: canvas images and files, the clipboard's, pastes, drags and drops between apps. */
const IMAGE_API = /\b(?:drawImage|createPattern|createImageBitmap|ImageBitmap|OffscreenCanvas|toDataURL|toBlob|convertToBlob|loadImageSource|readImage|writeImage|onPaste|onDataDrop|startDrag|dragImage)\b/;
/** Files only an image decoder reads (PNG and ICO icons decode without one), image data URLs. */
const IMAGE_FILE = /\.(?:jpe?g|jfif|webp|gif|bmp|avif|tiff?)\b|data:image\//i;
/** A capture's file format is its path's extension: only a literal .png is sure to need no other encoder. */
const CAPTURE = /\.capture\(\s*(?!(["'`])[^"'`]*\.png\1\s*\))/i;
/** An image in CSS: `background: url(…)`, Tailwind's `bg-[url(…)]`, a style sheet's. */
const CSS_URL = /\burl\(/;
const SVG_FILE = /\.svgz?\b|data:image\/svg/i;
/** Code the bundle does not hold, which may draw anything: modules and plugins loaded at run time, eval'd code, workers. */
const UNSEEN_CODE = /\b(?:import|require)\(\s*[^"'`\s)]|\bloadPlugins\(|\bnew\s+Worker\(|\beval\(|\bnew\s+Function\(/;

/**
 * The first JSX element type the source does not show to be a tag name or a component (a function,
 * a class, an import): a type from data may be any tag, `img` and `svg` among them.
 */
function unknownElementType(source: string, imports: Map<string, string>, namespaces: readonly string[]): string | undefined {
  const known = new Map<string, boolean>();
  const component = (name: string) => {
    if (imports.has(name)) return true;
    let found = known.get(name);
    if (found === undefined) {
      const id = escapeName(name);
      found = new RegExp(String.raw`\bfunction\*?\s+${id}\s*\(|\bclass\s+${id}\b|(?<![\w$.])${id}\s*=\s*(?:async\s+)?(?:function\b|\([^()]*\)\s*=>|[\w$]+\s*=>|(?:component|memo|markPure)\d*\()`).test(source);
      known.set(name, found);
    }
    return found;
  };
  for (const match of source.matchAll(/(?<![\w$.])(?:jsxs?|jsxDEV|createElement)\d*\(\s*([^,)\s]+)/g)) {
    const type = match[1]!;
    if (/^["']/.test(type)) continue;
    const parts = type.split(".");
    if (parts.every(part => /^[A-Za-z_$][\w$]*$/.test(part))
      && (parts.length === 1 ? component(type) : parts.length === 2 && namespaces.includes(parts[0]!) && imports.has(type))) continue;
    return type;
  }
  return undefined;
}

/** Native features an app's source needs, for `platform` (process.platform naming). */
export function nativeFeaturesFor(source: string, platform: string): NativeFeatureReport {
  const reasons: NativeFeatureReport["reasons"] = {};
  const { names: imported, namespaces, unseen } = coreImports(source);
  const imports = new Set(imported.values());
  const element = (name: string) => new RegExp(`\\bjsxs?\\(\\s*["']${name}["']|["']${name}["']`).test(source);
  // Markup in strings: templates (Svelte's), HTML a DOM parses.
  const markup = (name: string) => element(name) || new RegExp(`<${name}[\\s/>]`, "i").test(source);
  if (imports.has("Markdown") || element("markdown")) reasons.markdown = "Markdown";
  const syntax = ["Markdown", "Code", "Diff"].find(name => imports.has(name)) ?? ["markdown", "code", "diff"].find(element);
  if (syntax) reasons.syntax = syntax;
  const media = ["Audio", "Video"].find(name => imports.has(name)) ?? ["audio", "video"].find(element);
  if (media) reasons.media = `<${media.toLowerCase()}>`;
  // Every 3D entity sits inside a <scene>, so the scene alone tells.
  if (imports.has("Scene") || element("scene")) reasons.scene3d = "<scene>";
  // The native side loads URLs only as an image or media `src`: a URL string matters when
  // something here can take one (a URL the app fetches itself goes through the runtime's fetch).
  const loader = ["Image", "Avatar", "Markdown", "Audio", "Video"].find(name => imports.has(name))
    ?? ["image", "img", "video", "audio", "markdown"].find(element);
  const url = loader && [...source.matchAll(/["'`](https?:\/\/[^"'`\s]*)/g)].map(match => match[1]!).find(url => !NAMESPACE.test(url));
  if (url) reasons.net = url.length > 60 ? `${url.slice(0, 57)}...` : url;
  // Images and SVG: in doubt, both stay in. Markdown shows an image as its alt text
  // (native/src/rich.rs), and a scene's textures decode in the 3D renderer.
  const doubt = unseen ?? source.match(UNSEEN_CODE)?.[0] ?? (() => {
    const type = unknownElementType(source, imported, namespaces);
    return type && `<${type}>`;
  })();
  const tag = (name: string | undefined) => name && `<${name}>`;
  const images = doubt
    ?? CORE_IMAGE_EXPORTS.find(name => imports.has(name))
    ?? tag(IMAGE_ELEMENTS.find(markup))
    ?? source.match(IMAGE_API)?.[0]
    ?? source.match(IMAGE_FILE)?.[0]
    ?? (CAPTURE.test(source) ? "capture(…)" : undefined)
    ?? (CSS_URL.test(source) ? "url(…)" : undefined);
  if (images) reasons.images = images;
  const svg = doubt
    ?? CORE_SVG_EXPORTS.find(name => imports.has(name))
    ?? tag(SVG_ELEMENTS.find(markup))
    ?? (/\.menuBar\(/.test(source) ? "app.menuBar" : undefined)
    ?? source.match(SVG_FILE)?.[0]
    // An image may be an SVG file.
    ?? images;
  if (svg) reasons.svg = svg;
  // Windows draws on D3D11 (CPU fallback); Vello over wgpu is the GPU renderer elsewhere.
  if (platform !== "win32" && !/\brenderer\s*:\s*["']cpu["']/.test(source)) reasons["vello-gpu"] = "GPU renderer";
  return { features: NATIVE_FEATURES.filter(feature => reasons[feature]), reasons };
}

export async function detectNativeFeatures(entrypoint: string, platform: string): Promise<NativeFeatureReport> {
  return nativeFeaturesFor(await appSource(entrypoint), platform);
}

/** What only `auto` leaves out: an explicit list, `core` among them, always keeps them, as builds before them did. */
export const KEPT_UNLESS_AUTO: readonly NativeFeature[] = ["images", "svg"];

/** `all`, `auto`, `core` (none of the optional features but images and svg), or a comma list of features
 * (images and svg always among them); `TARVE_NATIVE_FEATURES` and package.json `tarve.nativeFeatures` set the default. */
export function parseNativeFeatures(value: string | readonly string[] | undefined): NativeFeature[] | "all" | "auto" {
  if (value === undefined) return "auto";
  const list = typeof value === "string" ? value.split(",") : [...value];
  const names = list.map(name => name.trim()).filter(Boolean);
  if (names.length === 1 && (names[0] === "all" || names[0] === "auto")) return names[0];
  if (names.length === 1 && (names[0] === "core" || names[0] === "none")) return [...KEPT_UNLESS_AUTO];
  for (const name of names) {
    if (!(NATIVE_FEATURES as readonly string[]).includes(name)) {
      throw new Error(`Unknown native feature: ${name}. Expected all, auto, core or a list of ${NATIVE_FEATURES.join(", ")}.`);
    }
  }
  return NATIVE_FEATURES.filter(feature => names.includes(feature) || KEPT_UNLESS_AUTO.includes(feature));
}

/**
 * Prebuilt trimmed libraries shipped next to the full one (native/<platform>/variants/<name>/),
 * smallest first, so an app built from npm without Rust still gets a smaller executable.
 * Linux variants also carry vello-gpu: it is the GPU renderer there. Every variant carries images
 * and svg: the package has no room for variants without them.
 */
export const NATIVE_VARIANTS: readonly { name: string; features: readonly NativeFeature[] }[] = [
  { name: "core", features: [] },
  { name: "rich", features: ["syntax", "markdown"] },
  { name: "media", features: ["net", "media"] },
  { name: "rich-media", features: ["syntax", "markdown", "net", "media"] },
];

/** The features a variant is compiled with on `platform`. */
export function variantFeatures(variant: typeof NATIVE_VARIANTS[number], platform: string): NativeFeature[] {
  const features = new Set<NativeFeature>([...variant.features, "images", "svg"]);
  if (platform !== "win32") features.add("vello-gpu");
  return NATIVE_FEATURES.filter(feature => features.has(feature));
}

/** The smallest variant covering `required`, or undefined when only the full library does. */
export function pickNativeVariant(required: readonly NativeFeature[], platform: string): typeof NATIVE_VARIANTS[number] | undefined {
  return NATIVE_VARIANTS.find(variant => {
    const features = variantFeatures(variant, platform);
    return required.every(feature => features.includes(feature));
  });
}

/** Where a variant sits relative to the full library's directory. */
export function nativeVariantPath(libraryDirectory: string, variant: string, nativeName: string): string {
  return join(libraryDirectory, "variants", variant, nativeName);
}

const repository = resolve(import.meta.dirname, "../..");
const manifest = join(repository, "native/Cargo.toml");

/**
 * Cargo profile for optimized native builds. TARVE_NATIVE_PROFILE picks a local one (native/Cargo.toml):
 * `release-dev` (thin LTO) takes half the build time for a slightly larger library, and
 * `fast-release` (incremental) rebuilds fastest after an edit.
 */
export function nativeReleaseProfile(): "release" | "release-dev" | "fast-release" {
  const profile = process.env.TARVE_NATIVE_PROFILE?.trim();
  if (!profile || profile === "release") return "release";
  if (profile === "release-dev" || profile === "fast-release") return profile;
  throw new Error(`Unknown TARVE_NATIVE_PROFILE: ${profile}. Expected release, release-dev or fast-release.`);
}

/** Whether this Tarve checkout can compile a trimmed native library for `target`. */
export function canTrimNative(target: BuildTarget): boolean {
  return target === hostBuildTarget() && existsSync(manifest) && spawnSync("cargo", ["--version"], { stdio: "ignore", shell: process.platform === "win32" }).status === 0;
}

/** The link order of the Windows x64 release library, made at Tarve's release (`bun scripts/link-order.ts`). */
export const LINK_ORDER_KEYS = join(repository, "native/link-order.keys");

/**
 * A Windows x64 release build of the library links through tarve-link.cmd (rust-link.ts): rust-lld puts
 * what an app runs up to its first frame first (LINK_ORDER_KEYS), unless a linker of the developer's own
 * or a target other than x86_64-pc-windows-msvc is configured, or the target folder's path holds a %.
 * Sets Cargo's `env` for it (rustc also needs -Clinker-flavor=msvc); returns what the links did, to
 * print after Cargo, or undefined for Cargo's own link.
 */
export function orderNativeLink(target: BuildTarget, targetDirectory: string, env: NodeJS.ProcessEnv): (() => string[]) | undefined {
  const script = linkScript(import.meta.dirname);
  const chosen = chosenBuildTarget(manifest, env);
  if (target !== "windows-x64" || !script || (chosen && chosen !== "x86_64-pc-windows-msvc") || userLinkerConfigured(manifest, env)) return undefined;
  const linker = linkCommand(join(targetDirectory, "tarve-link"));
  if (!linker) return undefined;
  const report = join(targetDirectory, "tarve-link-report.jsonl");
  rmSync(report, { force: true });
  env.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = linker;
  Object.assign(env, linkEnvironment(script, LINK_ORDER_KEYS, report, targetConfig(target).nativeName));
  return () => linkOrderSummary(readLinkReports(report));
}

/**
 * What the links of a build did with the link order, a line each; a warning when under 70% of the
 * keys matched: the library's code moved on, `bun scripts/link-order.ts` makes them again.
 */
export function linkOrderSummary(reports: readonly LinkReport[]): string[] {
  return reports.map(report => {
    const share = report.keys ? Math.floor(100 * report.matched / report.keys) : 0;
    const line = report.notice ?? `${basename(report.output)}: linked by rust-lld in the link order, ${report.matched} of ${report.keys} keys matched (${share}%)`;
    return report.matched < 0.7 * report.keys ? `${line}\nwarning: under 70% of native/link-order.keys match: make them again (bun scripts/link-order.ts)` : line;
  });
}

/** Compiles the native library with only `features` (plus the allocator defaults); returns its path. */
export async function buildTrimmedNative(target: BuildTarget, features: readonly NativeFeature[]): Promise<string> {
  const config = targetConfig(target);
  const key = features.length ? [...features].sort().join("+") : "core";
  const profile = nativeReleaseProfile();
  const targetDirectory = join(repository, "native/target-features");
  const env = { ...process.env };
  const order = orderNativeLink(target, targetDirectory, env);
  if (config.platform === "win32") {
    // Same as the release library: the CRT stays inside the DLL.
    env.RUSTFLAGS = `${env.RUSTFLAGS ?? ""} -Ctarget-feature=+crt-static${order ? " -Clinker-flavor=msvc" : ""}`.trim();
  }
  const args = [
    "build", "--profile", profile, "--locked", "--manifest-path", manifest, "--target-dir", targetDirectory,
    "--no-default-features", "--features", ["mimalloc", "fxhash", ...features].join(","),
  ];
  const cargo = spawn("cargo", args, { cwd: repository, env, stdio: ["ignore", "inherit", "inherit"], shell: process.platform === "win32" });
  const status = await new Promise<number | null>(done => cargo.on("close", done));
  if (status !== 0) throw new Error(`Native build with features [${features.join(", ")}] failed.`);
  for (const line of order?.() ?? []) console.log(line);
  const output = join(repository, "native/bin-features", key);
  await mkdir(output, { recursive: true });
  const library = join(output, config.nativeName);
  await copyFile(join(targetDirectory, profile, config.nativeName), library);
  return library;
}
