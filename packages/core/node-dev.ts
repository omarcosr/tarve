import { fork, type ChildProcess, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, isAbsolute, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { context, build } from "esbuild";
import { nativePath } from "#tarve/runtime";
import type { BuildOptions, Plugin } from "esbuild";
import { fileImportAttributes } from "./esbuild-file-imports";
import { frameworkPlugins, mainThreadBoot } from "./framework-plugins";
import { runtimeHost } from "./src/host";
import { restartOnChange, runRelaunched, superviseStop } from "./supervise";

/**
 * The app bundle lives in a temp directory, so modules that locate files next to
 * themselves (`@tarve/core/build`: native library, compatibility manifest, esbuild)
 * stay external and load from the installed package by absolute URL.
 */
const installedBuildApi: Plugin = {
  name: "tarve-installed-build-api",
  setup(build) {
    build.onResolve({ filter: /^@tarve\/core\/build$/ }, () => ({ path: import.meta.resolve("@tarve/core/build"), external: true }));
  },
};

/** How a Node.js app is bundled: one ES module, the files it imports beside it. */
const NODE_BUNDLE = {
  bundle: true, platform: "node", format: "esm", target: "node26",
  jsx: "automatic", jsxImportSource: "@tarve/core",
  loader: { ".png": "file", ".jpg": "file", ".jpeg": "file", ".webp": "file", ".gif": "file", ".svg": "file" },
} as const;

/**
 * The entry of a Node.js app's bundle: on macOS, main-thread-boot first, which gives the window the
 * process main thread and runs the bundle again in a Worker for the app (src/main-thread.ts).
 */
export function nodeAppEntry(entrypoint: string, platform: string = process.platform): { entryPoints: string[] } | { stdin: { contents: string; resolveDir: string; sourcefile: string; loader: "js" } } {
  const app = resolve(entrypoint);
  if (platform !== "darwin") return { entryPoints: [app] };
  return {
    stdin: {
      contents: [mainThreadBoot(), app].map(path => `import ${JSON.stringify(path)};`).join("\n"),
      resolveDir: dirname(app), sourcefile: "tarve-main-thread-entry.js", loader: "js",
    },
  };
}

/** `tarve dev` on Node.js, the app given `args`; resolves with the app's exit code once it ended by closing or a stop signal. */
export async function devNode(entrypoint: string, execArgv: string[] = [], args: readonly string[] = [], node = nodeExecutable()): Promise<number> {
  if (process.platform === "darwin") return devNodeRestarting(entrypoint, execArgv, args, node);
  const directory = mkdtempSync(join(tmpdir(), "tarve-node-dev-"));
  const app = join(directory, "app.mjs");
  const bootstrap = join(directory, "bootstrap.mjs");
  // The bundle's URL is in the bootstrap, so the app's argv is the bootstrap and its own arguments.
  writeFileSync(bootstrap, `
const entry = ${JSON.stringify(pathToFileURL(app).href)};
let version = 0;
async function load() {
  await import(entry + "?v=" + version++);
  process.send?.({ type: "loaded", version });
}
function showError(error) {
  console.error(error);
  globalThis[Symbol.for("tarve.devApp")]?.remount(() => { throw error; });
}
let queue = Promise.resolve().then(load).catch(error => { console.error(error); process.exit(1); });
process.on("message", message => {
  if (message === "reload") queue = queue.then(load).catch(showError);
  if (message?.type === "build-error") showError(new Error(message.error));
});
process.on("disconnect", () => process.exit(0));
`);
  const frameworks = await frameworkPlugins(entrypoint);
  let child: ChildProcess | undefined;
  let readyToReload = false;
  // The first build and the watcher's own initial build both precede any edit.
  let builds = 0;
  const compiler = await context({
    entryPoints: [resolve(entrypoint)], outfile: app,
    bundle: true, platform: "node", format: "esm", target: "node26",
    jsx: "automatic", jsxImportSource: "@tarve/core",
    loader: { ".png": "file", ".jpg": "file", ".jpeg": "file", ".webp": "file", ".gif": "file", ".svg": "file" },
    plugins: [installedBuildApi, fileImportAttributes, ...frameworks, {
      name: "tarve-node-hot",
      setup(build) {
        build.onEnd(result => {
          if (++builds <= 2 || !readyToReload || !child?.connected) return;
          if (result.errors.length) {
            child.send({ type: "build-error", error: result.errors.map(error => error.text).join("\n") });
          } else {
            child.send("reload");
          }
        });
      },
    }],
  });
  try {
    await compiler.rebuild();
    await compiler.watch();
    const env = { ...process.env, TARVE_DEV: "1", TARVE_HOT: "1", TARVE_NATIVE: nativePath(), TARVE_ENTRY: resolve(entrypoint) };
    return await runRelaunched(async env => {
      readyToReload = false;
      const running = fork(bootstrap, [...args], {
        execPath: node,
        stdio: ["inherit", "inherit", "inherit", "ipc"],
        execArgv: ["--disable-warning=ExperimentalWarning", ...execArgv],
        env,
      });
      child = running;
      running.on("message", message => {
        if (typeof message === "object" && message && "version" in message) {
          if (Number(message.version) === 1) readyToReload = true;
          console.log(Number(message.version) === 1 ? "tarve dev: ready" : "tarve dev: remounted");
        }
      });
      let stopping = false;
      const unsupervise = superviseStop(running, () => { stopping = true; });
      try {
        const code = await new Promise<number>((resolve, reject) => {
          running.once("error", reject);
          running.once("exit", (code, signal) => resolve(code ?? (signal ? 1 : 0)));
        });
        if (code !== 0 && !stopping) throw new Error(`Node application exited with code ${code}`);
        return code;
      } finally {
        unsupervise();
      }
    }, env);
  } finally {
    if (child && !child.killed && child.exitCode === null) child.kill();
    await compiler.dispose();
    rmSync(directory, { recursive: true, force: true });
  }
}
/** What restarts an app under `tarve dev` on macOS (supervise.ts restartOnChange), until disposed. */
export interface DevRebuilds {
  changes(changed: () => void): () => void;
  dispose(): Promise<void>;
}

/**
 * `tarve dev` on macOS: the app runs in a Worker (src/main-thread.ts), out of reach of hot
 * reloading, so a rebuild of its modules (`options`), after an edit of one it imports, restarts it
 * when the output differs from the last: esbuild also rebuilds when a folder it read gains a file,
 * which leaves the output as it was, so files the app writes beside its sources (a database, a
 * log) restart nothing. `bundled`: the app runs the output (Node.js), which is written out and must
 * build first; else it runs its sources (Bun), which a failed first build does not stop.
 */
export async function devRebuilds(options: BuildOptions, bundled: boolean): Promise<DevRebuilds> {
  let rebuilt: (() => void) | undefined;
  let last: string | undefined;
  let built = false;
  const compiler = await context({
    ...options, write: false,
    // First: plugins after it see what each rebuild decided.
    plugins: [{
      name: "tarve-dev-restart",
      setup(build) {
        build.onEnd(result => {
          const first = !built;
          built = true;
          if (result.errors.length) return;
          const output = result.outputFiles!.map(file => `${file.path}\0${file.hash}`).join("\0");
          if (output === last) return;
          last = output;
          if (bundled) {
            for (const file of result.outputFiles!) {
              mkdirSync(dirname(file.path), { recursive: true });
              writeFileSync(file.path, file.contents);
            }
          }
          if (!first) rebuilt?.();
        });
      },
    }, ...options.plugins ?? []],
  });
  try {
    await compiler.rebuild().catch(error => {
      if (bundled) throw error;
    });
    await compiler.watch();
  } catch (error) {
    await compiler.dispose();
    throw error;
  }
  return {
    changes(changed) {
      rebuilt = changed;
      return () => { rebuilt = undefined; };
    },
    dispose: () => compiler.dispose(),
  };
}

/** What esbuild loads itself in bunDevRebuilds: its default loaders' extensions, and NODE_BUNDLE's. */
const ESBUILD_LOADS = new Set([".js", ".mjs", ".cjs", ".jsx", ".ts", ".mts", ".cts", ".tsx", ".json", ".css", ".txt", ...Object.keys(NODE_BUNDLE.loader)]);

/**
 * bunDevRebuilds' files Bun imports that esbuild has no loader for: one with an import attribute
 * other than JSON's (`with { type: "toml" }`), or a file of another kind (TOML, YAML, WebAssembly;
 * Bun's file loader takes the rest). A hash of its bytes goes into the output, so an edit of it
 * restarts the app as an edit of a module does; as a CommonJS module it has any name imported from
 * it. A macro is a module as any other here, its own imports included. A SQLite database's do not: it is the app's data, which it
 * writes as it runs, and Bun's --hot reloads for none of those writes either.
 */
const bunOnlyImports: Plugin = {
  name: "tarve-bun-only-imports",
  setup(build) {
    const hashed = (path: string) => ({
      contents: `module.exports = "${createHash("sha256").update(readFileSync(path)).digest("hex")}";`,
      loader: "js" as const, watchFiles: [path],
    });
    build.onResolve({ filter: /.*/ }, async args => {
      const type = args.with.type;
      if (type === "macro") {
        const { path, external, errors, warnings } = await build.resolve(args.path, { importer: args.importer, resolveDir: args.resolveDir, kind: args.kind });
        return { path, external, errors, warnings, namespace: external ? undefined : "tarve-bun-macro" };
      }
      if (type === undefined || type === "json" || !(args.path.startsWith(".") || isAbsolute(args.path))) return undefined;
      return { path: resolve(dirname(args.importer), args.path), namespace: "tarve-bun-import", pluginData: type };
    });
    build.onLoad({ filter: /.*/, namespace: "tarve-bun-import" }, args => args.pluginData === "sqlite"
      ? { contents: "module.exports = {};", loader: "js" }
      : hashed(args.path));
    build.onLoad({ filter: /.*/, namespace: "tarve-bun-macro" }, args => ({
      contents: readFileSync(args.path), loader: "default", resolveDir: dirname(args.path), watchFiles: [args.path],
    }));
    build.onLoad({ filter: /.*/ }, args => ESBUILD_LOADS.has(extname(args.path).toLowerCase())
      ? undefined
      : hashed(args.path));
  },
};

/** The build bunDevRebuilds watches: the app's own modules, as esbuild resolves them. */
export async function bunDevBuild(entrypoint: string): Promise<BuildOptions> {
  return {
    entryPoints: [resolve(entrypoint)], outdir: join(tmpdir(), "tarve-bun-dev"), ...NODE_BUNDLE,
    packages: "external", external: ["bun", "bun:*"],
    // Last: a framework's plugin loads its own files first.
    plugins: [...await frameworkPlugins(entrypoint), bunOnlyImports],
  };
}

/** `tarve dev` on macOS with Bun (cli.ts): each rebuild of the app's modules that changed them restarts the app (devRebuilds). */
export async function bunDevRebuilds(entrypoint: string): Promise<DevRebuilds> {
  return devRebuilds(await bunDevBuild(entrypoint), false);
}

/** `tarve dev` on macOS with Node.js: each rebuild of the app's bundle that changed it restarts the app (devRebuilds). */
async function devNodeRestarting(entrypoint: string, execArgv: string[], args: readonly string[], node: string): Promise<number> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-node-dev-"));
  const app = join(directory, "app.mjs");
  try {
    const rebuilds = await devRebuilds({
      ...nodeAppEntry(entrypoint), outfile: app, ...NODE_BUNDLE,
      plugins: [installedBuildApi, fileImportAttributes, ...await frameworkPlugins(entrypoint)],
    }, true);
    try {
      const env = { ...process.env, TARVE_DEV: "1", TARVE_NATIVE: nativePath(), TARVE_ENTRY: resolve(entrypoint) };
      return await runRelaunched(env => restartOnChange(
        dev => spawn(node, ["--disable-warning=ExperimentalWarning", ...execArgv, app, ...args], { stdio: "inherit", env: { ...env, ...dev } }),
        rebuilds.changes,
      ), env);
    } finally {
      await rebuilds.dispose();
    }
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

/** The Node.js executable for Node apps, also when the CLI itself runs under Bun: `given` (--node), else node on PATH. */
export function nodeExecutable(given?: string): string {
  return given ?? runtimeHost().which("node") ?? "node";
}
/** The bundle `tarve run --runtime node` runs: `entrypoint` and its imports in one ES module, `outfile`, the files they import beside it. */
export async function bundleNode(entrypoint: string, outfile: string): Promise<void> {
  const frameworks = await frameworkPlugins(entrypoint);
  await build({
    ...nodeAppEntry(entrypoint), outfile, ...NODE_BUNDLE,
    plugins: [installedBuildApi, fileImportAttributes, ...frameworks],
  });
}

export async function runNode(entrypoint: string, execArgv: string[] = [], args: readonly string[] = [], node = nodeExecutable()): Promise<number> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-node-run-"));
  try {
    const app = join(directory, "app.mjs");
    await bundleNode(entrypoint, app);
    return await runRelaunched(async env => {
      const child = spawn(node, ["--disable-warning=ExperimentalWarning", ...execArgv, app, ...args], { stdio: "inherit", env });
      const unsupervise = superviseStop(child);
      try {
        return await new Promise<number>((resolveCode, reject) => {
          child.once("error", reject);
          child.once("exit", code => resolveCode(code ?? 1));
        });
      } finally {
        unsupervise();
      }
    }, { ...process.env, TARVE_NATIVE: nativePath(), TARVE_ENTRY: resolve(entrypoint) });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}
