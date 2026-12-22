import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve } from "node:path";
import type { Metafile, Plugin } from "esbuild";
import { frameworkPlugins } from "./framework-plugins";

/** Modules esbuild bundles itself; any other file (images, text, wasm, .node, CSS…) stays an import that Bun embeds. */
const SCRIPT = /\.(?:[cm]?[jt]sx?|json)$/i;
/** Marks this plugin's own `build.resolve` calls, so they take esbuild's ordinary path. */
const OWN = Symbol("tarve-bun-prebundle");

export interface BunPrebundleOptions {
  /** The module to bundle: the app's entry, or the pack host entry that imports it. */
  entry: string;
  /** The app's own entry, whose package selects the framework plugins (Svelte…). */
  appEntrypoint: string;
  /** Directory the bundle is written to. */
  directory: string;
  define: Record<string, string>;
  compileJsx?: boolean;
  /** Modules that run before the entry when the bundle holds the update API: updateBootModules. */
  updateBoot?: string[];
  /** Modules that run before the entry and wait for nothing it imports: main-thread-boot.ts on macOS. */
  boot?: string[];
}

/**
 * What an executable for `platform` that uses the update API runs before the app's own code: on
 * Windows and Linux, the update trial check (src/update-boot.ts), which installUpdate's rollback
 * relies on.
 */
export function updateBootModules(platform: NodeJS.Platform): string[] {
  return platform === "win32" || platform === "linux" ? [join(import.meta.dirname, "src", "update-boot.ts")] : [];
}

// Every update API that touches a trial (checkForUpdate, downloadUpdate, installUpdate,
// confirmUpdate, cleanupUpdate) brings code of it, and nothing of it stays when none is used: its
// top level declares only literals and functions.
const UPDATE_TRIAL = join(import.meta.dirname, "src", "update-trial.ts");

/** Whether the bundle esbuild describes in `metafile` holds the update API (code of src/update-trial.ts). */
export function bundlesUpdateApi(metafile: Metafile): boolean {
  return Object.values(metafile.outputs).some(output => Object.entries(output.inputs).some(([path, input]) => input.bytesInOutput > 0 && relative(resolve(path), UPDATE_TRIAL) === ""));
}

/**
 * Runs `bundle` (an esbuild build with a metafile) without the update boot and, when the result
 * holds the update API and `boot` is not empty, again with `boot` injected first: an app that does
 * not use updates gets the bundle it would get without them, and pays nothing at startup.
 */
export async function bundleWithUpdateBoot<T extends { metafile: Metafile }>(boot: readonly string[], bundle: (inject: string[]) => Promise<T>): Promise<T> {
  const plain = await bundle([]);
  return boot.length && bundlesUpdateApi(plain.metafile) ? bundle([...boot]) : plain;
}

/**
 * The devtools (src/devtools/entry.ts) in a file of their own in `directory`, embedded in the
 * executable, and the module that replaces src/devtools/evaluate.ts with what reads and runs that
 * file: the app's bundle and its bytecode hold none of their code. They take the core from
 * kit.ts, as load.ts hands it over.
 */
async function devtoolsModule(devtools: string, directory: string): Promise<string> {
  const outfile = join(directory, "tarve-devtools.js");
  const protocolTables = resolve(devtools, "../../../protocol/src/generated");
  const { build } = await import("esbuild");
  await build({
    entryPoints: [join(devtools, "entry.ts")],
    outfile,
    bundle: true,
    format: "cjs",
    platform: "neutral",
    target: "esnext",
    minify: true,
    keepNames: true,
    logLevel: "silent",
    banner: { js: '"use strict";' },
    define: { "process.env.NODE_ENV": JSON.stringify("production") },
    plugins: [{
      name: "tarve-devtools-core",
      setup(build) {
        build.onResolve({ filter: /.*/ }, args => {
          if (args.kind === "entry-point" || resolve(args.resolveDir) !== devtools) return undefined;
          if (args.path === "./core") return { path: "core", external: true };
          // A core module bundled here (by path or as @tarve/core…) would be a second copy of it, with state of its own,
          // and the file's require hands over the kit, not a builtin; the protocol's generated tables are data.
          const path = args.path.startsWith(".") ? resolve(devtools, args.path) : undefined;
          if (path && (dirname(path) === devtools || dirname(path) === protocolTables)) return undefined;
          return { errors: [{ text: `src/devtools imports ${args.path}: the devtools take the core and Node.js from ./core (kit.ts)` }] };
        });
      },
    }],
  });
  return [
    `import file from ${JSON.stringify(outfile)} with { type: "file" };`,
    `import { readFileSync } from "node:fs";`,
    `import * as kit from ${JSON.stringify(join(devtools, "kit.ts"))};`,
    `export function evaluateDevtools() {`,
    `  const module = { exports: {} };`,
    `  new Function("require", "module", "exports", readFileSync(file, "utf8"))(() => kit, module, module.exports);`,
    `  return module.exports;`,
    `}`,
  ].join("\n");
}

/**
 * Bun does not honor `keepNames` (1.4.3 and 1.4.4 rename functions under `minify.identifiers`, and
 * Function.name with them: component names in the inspector, error names). So a Bun app is
 * bundled by esbuild with `keepNames`, the bundler and options Node.js and txiki.js executables use,
 * and `bun build --compile` then minifies and embeds that one module: the names live on as
 * `__name(fn, "Counter")`, which no renaming touches. Imports esbuild does not load itself — files
 * (images, `with { type }`), `bun:` modules, #tarve/runtime, esbuild — stay imports, with absolute
 * paths, and Bun resolves and embeds them exactly as when it bundled the app on its own.
 * Returns the bundle's path.
 */
export async function prebundleForBun(options: BunPrebundleOptions): Promise<string> {
  const sourceDirectory = join(import.meta.dirname, "src");
  const repositorySource = existsSync(join(sourceDirectory, "index.ts"));
  const devtools = join(sourceDirectory, "devtools");
  const plugin: Plugin = {
    name: "tarve-bun-prebundle",
    setup(build) {
      if (repositorySource) {
        build.onResolve({ filter: /^(?:@tarve\/core|tarve)(?:\/(?:jsx-runtime|jsx-dev-runtime))?$/ }, args => {
          const entry = args.path.replace(/^(?:@tarve\/core|tarve)/, "") || "/index";
          return { path: join(sourceDirectory, `${entry.slice(1)}.ts`) };
        });
      }
      build.onResolve({ filter: /^(?:#tarve\/runtime|bun|bun:.*)$/ }, args => ({ path: args.path, external: true }));
      if (repositorySource) {
        build.onLoad({ filter: /[\\/]devtools[\\/]evaluate\.ts$/ }, async args => resolve(args.path) === join(devtools, "evaluate.ts")
          ? { contents: await devtoolsModule(devtools, options.directory), loader: "js", resolveDir: devtools }
          : undefined);
      }
      build.onResolve({ filter: /.*/ }, async args => {
        if (args.pluginData === OWN || args.kind === "entry-point") return undefined;
        const attributed = Object.keys(args.with).length > 0;
        const resolved = await build.resolve(args.path, { kind: args.kind, importer: args.importer, resolveDir: args.resolveDir, namespace: args.namespace, pluginData: OWN });
        if (resolved.errors.length || resolved.external || resolved.namespace !== "file") return undefined;
        // esbuild's API finds its own binary and refuses to be bundled by esbuild; Bun bundles it.
        if (!attributed && args.path !== "esbuild" && SCRIPT.test(resolved.path)) return undefined;
        return { path: resolved.path, external: true };
      });
      if (options.compileJsx) {
        build.onLoad({ filter: /\.[jt]sx$/ }, async args => {
          if (/[\\/]node_modules[\\/]/.test(args.path) || args.path.startsWith(sourceDirectory)) return undefined;
          const { compileJsx } = await import("./jsx-compile");
          return { contents: (await compileJsx(readFileSync(args.path, "utf8"))).code, loader: args.path.endsWith(".jsx") ? "jsx" : "tsx", resolveDir: dirname(args.path) };
        });
      }
    },
  };
  const outfile = join(options.directory, basename(options.entry).replace(/\.[^.]+$/, "") + ".js");
  const plugins = [plugin, ...await frameworkPlugins(options.appEntrypoint)];
  const { build } = await import("esbuild");
  const boot = options.boot ?? [];
  await bundleWithUpdateBoot(options.updateBoot ?? [], inject => build({
    ...(boot.length
      // No sourcefile: one naming the entry's own file would make esbuild take the entry for this module and leave it out.
      ? { stdin: { contents: [...boot, resolve(options.entry)].map(path => `import ${JSON.stringify(path)};`).join("\n"), resolveDir: dirname(resolve(options.entry)), loader: "js" as const } }
      : { entryPoints: [options.entry] }),
    outfile,
    bundle: true,
    format: "esm",
    platform: "node",
    target: "esnext",
    conditions: ["bun"],
    jsx: "automatic",
    jsxImportSource: "@tarve/core",
    minify: true,
    keepNames: true,
    logLevel: "silent",
    define: { "process.env.NODE_ENV": JSON.stringify("production"), ...options.define },
    inject,
    metafile: true,
    plugins,
  }));
  return outfile;
}
