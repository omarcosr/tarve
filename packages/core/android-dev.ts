/**
 * `tarve dev app.tsx --target android`: builds and installs a dev APK once, launches it, then
 * rebundles only the JS on every save, pushes it to the app's external files directory
 * (`/sdcard/Android/data/<id>/files/dev/app.js`, which the dev APK runs instead of its
 * assets/tarve/app.js: native/src/android/qjs/dev.rs) and restarts the activity. No reinstall.
 * A Go app (`tarve dev ./app --target android`) is rebuilt as libtarveapp.so for the device's
 * ABI on every save of one of its build inputs as the go command lists them (the Go and cgo
 * sources and embedded files of its packages, a source new in one of their directories, go.mod,
 * go.sum, go.work) in its module, its Go workspace or a module it replaces with a local directory,
 * and, when the library changed, pushed beside it (`dev/libtarveapp.so`, which the dev
 * APK loads instead of its own: native/src/android/go_dev.rs); the process restarts, as a Go
 * runtime cannot be loaded twice in one.
 * The app's console (logcat tag `tarve`) and crashes print here.
 */
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, watch, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, posix, relative, resolve } from "node:path";
import { createInterface } from "node:readline";
import { metadataOverrides, type BuildOptions } from "./build";
import { buildMetadata } from "./package-metadata";
import { bundleAndroidJs, type AndroidBundle } from "./android-bundle";
import { abisOf, buildAndroid, buildGo, goPackageDirectory, goTarget, isGoApp, type AndroidBuildOptions, type AndroidTarget } from "./android-build";
import { androidPluginNatives } from "./plugins-build";
import { androidPackageName, androidSdk, exe } from "./android-sdk";

export interface AndroidDevOptions extends AndroidBuildOptions {
  /** adb serial (`adb devices`); defaults to ANDROID_SERIAL, then adb's only device. */
  device?: string;
}

/** The logcat line the dev APK writes once it evaluated a pushed bundle (native/src/android/qjs.rs). */
export const RELOADED_LINE = "tarve dev: pushed bundle evaluated";
/** The logcat line the dev APK writes once it loaded a pushed Go app (native/src/android.rs). */
export const RELOADED_GO_LINE = "tarve dev: pushed Go app loaded";

/** adb's device selection: --device, then ANDROID_SERIAL; none lets adb pick its only device. */
export function adbDeviceArgs(device: string | undefined, env: NodeJS.ProcessEnv = process.env): string[] {
  const serial = device?.trim() || env.ANDROID_SERIAL?.trim();
  return serial ? ["-s", serial] : [];
}

/** `--target android` packs every ABI; the dev APK only needs the device's (smaller, faster to install). */
export function devTarget(target: AndroidTarget | undefined, deviceAbi: string): AndroidTarget {
  if (target && target !== "android") return target;
  const abi = deviceAbi.trim();
  return abi === "x86_64" ? "android-x64" : abi === "arm64-v8a" ? "android-arm64" : "android";
}

/** Where the dev APK looks for a pushed bundle and the files it imports, or a pushed Go app: its external files directory. */
export function devPaths(packageName: string): { directory: string; bundle: string; files: string; library: string } {
  const directory = `/sdcard/Android/data/${packageName}/files/dev`;
  return { directory, bundle: `${directory}/app.js`, files: `${directory}/files`, library: `${directory}/libtarveapp.so` };
}

/** The app's Linux uid from `pm list packages -U <name>` (which also lists names it is a prefix of). */
export function packageUid(output: string, packageName: string): string | undefined {
  for (const line of output.split(/\r?\n/)) {
    const match = /^package:(\S+)\s+uid:(\d+)/.exec(line.trim());
    if (match?.[1] === packageName) return match[2];
  }
  return undefined;
}

/** logcat filter for the app's console (tag `tarve`) and its crashes, only its own lines when the uid is known. */
export function logcatArgs(uid: string | undefined): string[] {
  return [...uid ? [`--uid=${uid}`] : [], "-v", "tag", "-s", "tarve:*", "AndroidRuntime:E", "libc:F"];
}

const BUNDLED = /\.(?:[cm]?[jt]sx?|json|css|svelte|vue|png|jpe?g|webp|gif|svg|ico|woff2?|ttf|otf|mp3|mp4|wav|ogg|webm|txt|md|html?)$/i;

/** Whether a changed file (relative to the watched directory) can change the bundle: sources and assets, not builds, logs or dot directories. */
export function isSourceChange(path: string): boolean {
  return BUNDLED.test(path) && !/(^|[\\/])(node_modules|dist|target|\.[^\\/]+)[\\/]/.test(path);
}

/** The directory watched for saves: the app's package (nearest package.json), else the entry's directory. */
export function watchRoot(entrypoint: string, exists: (path: string) => boolean = existsSync): string {
  const start = dirname(resolve(entrypoint));
  return nearest(start, "package.json", exists) ?? start;
}

/** A Go app's build inputs, from the go command's listings of its packages and modules (goBuildInputs). */
export interface GoBuildInputs {
  /** Its own modules' directories, created or not: its main modules and those a go.mod or go.work `replace`s with a local directory. */
  modules: string[];
  /** The files its packages build from: Go, cgo, assembly, .syso and embedded files. */
  files: Set<string>;
  /** Its packages' directories, each with every file the go command listed there, built or left out (build constraints, tests). */
  packages: Map<string, Set<string>>;
  /** Its packages' `//go:embed` patterns, by package directory. */
  embeds: { directory: string; pattern: string }[];
  /** Whether an import was not found (or nothing was listed yet): which file would provide it is unknown. */
  unresolved: boolean;
}

// The files the go command builds a package from (InvalidGoFiles: those it fails on), then those it
// lists there but leaves out.
const BUILT_FILES = ["GoFiles", "CgoFiles", "CFiles", "CXXFiles", "MFiles", "HFiles", "FFiles", "SFiles", "SwigFiles", "SwigCXXFiles", "SysoFiles", "EmbedFiles", "InvalidGoFiles"] as const;
const LEFT_OUT_FILES = ["IgnoredGoFiles", "IgnoredOtherFiles", "TestGoFiles", "XTestGoFiles"] as const;

/** The go command's listing of a Go app's packages, as goBuildInputs reads it. */
export const GO_LIST_PACKAGES = ["list", "-e", "-deps", `-json=Dir,Standard,Module,EmbedPatterns,${[...BUILT_FILES, ...LEFT_OUT_FILES].join(",")}`, "."];
/** The go command's listing of a Go app's modules, as goBuildInputs reads it. */
export const GO_LIST_MODULES = ["list", "-m", "-e", "-json=Dir,Main,Replace", "all"];

interface ListedModule { Main?: boolean; Dir?: string; Replace?: { Version?: string; Dir?: string } }
type ListedPackage = { Dir?: string; Standard?: boolean; Module?: ListedModule; EmbedPatterns?: string[] } & Partial<Record<(typeof BUILT_FILES)[number] | (typeof LEFT_OUT_FILES)[number], string[]>>;

/** Whether a listed module is the app's own: a main module or a local replacement (a module cache one has a version and is read-only). */
const ownModule = (module: ListedModule | undefined): module is ListedModule & { Dir: string } => !!module?.Dir && !!(module.Main || (module.Replace && !module.Replace.Version));

/** A Go app's build inputs from the go command's `GO_LIST_PACKAGES` and `GO_LIST_MODULES` output (JSON objects one after another). */
export function goBuildInputs(packages: string, modules: string): GoBuildInputs {
  const inputs: GoBuildInputs = { modules: [], files: new Set(), packages: new Map(), embeds: [], unresolved: false };
  for (const module of jsonValues(modules) as ListedModule[]) if (ownModule(module)) inputs.modules.push(module.Dir);
  for (const listed of jsonValues(packages) as ListedPackage[]) {
    // An import the go command did not find lists as `{}`.
    if (!listed.Dir) inputs.unresolved = true;
    if (!listed.Dir || listed.Standard || !ownModule(listed.Module)) continue;
    const directory = listed.Dir;
    const names = new Set<string>();
    for (const field of BUILT_FILES) {
      for (const name of listed[field] ?? []) {
        names.add(name);
        inputs.files.add(join(directory, name));
      }
    }
    for (const field of LEFT_OUT_FILES) for (const name of listed[field] ?? []) names.add(name);
    inputs.packages.set(directory, names);
    for (const pattern of listed.EmbedPatterns ?? []) inputs.embeds.push({ directory, pattern });
  }
  return inputs;
}

/** The JSON values of a stream of them written one after another. */
function jsonValues(stream: string): unknown[] {
  const values: unknown[] = [];
  let depth = 0;
  let start = 0;
  let quoted = false;
  for (let index = 0; index < stream.length; index++) {
    const char = stream[index];
    if (quoted) {
      if (char === "\\") index++;
      else if (char === "\"") quoted = false;
    } else if (char === "\"") quoted = true;
    else if (char === "{" || char === "[") {
      if (depth++ === 0) start = index;
    } else if ((char === "}" || char === "]") && --depth === 0) values.push(JSON.parse(stream.slice(start, index + 1)));
  }
  if (depth !== 0 || quoted) throw new Error("the go command's listing ends inside a value");
  return values;
}

// The files the go command builds into a package: Go, cgo (C, C++, Objective-C, Fortran, assembly,
// SWIG) and .syso objects.
const GO_SOURCE = /\.(?:go|c|cc|cpp|cxx|m|h|hh|hpp|hxx|f|F|for|f90|s|S|sx|swig|swigcxx|syso)$/;
const GO_METADATA = /^go\.(?:mod|sum|work|work\.sum)$/;

/**
 * Whether a changed file (relative to the watched directory `root`) is an input of a Go app's
 * build: a file one of its packages builds from, a Go or cgo source the go command has not listed
 * yet in one of its package directories (not a test, nor one starting with . or _), go.mod, go.sum
 * or go.work in `root`, one of its modules or package directories, or a file a `//go:embed`
 * pattern takes. While an import is unresolved, any Go or cgo source in its modules is (not a
 * test, nor in testdata or a directory starting with . or _). Other packages' sources, files
 * build constraints leave out, builds, logs and editor files are not.
 */
export function isGoBuildInput(root: string, path: string, inputs: GoBuildInputs): boolean {
  const file = resolve(root, path);
  const directory = dirname(file);
  const name = basename(file);
  if (inputs.files.has(file)) return true;
  if (GO_METADATA.test(name)) return directory === root || inputs.modules.includes(directory) || inputs.packages.has(directory);
  if (GO_SOURCE.test(name) && !name.endsWith("_test.go")) {
    const listed = inputs.packages.get(directory);
    if (listed && !listed.has(name) && !/^[._]/.test(name)) return true;
    if (inputs.unresolved && inputs.modules.some(module => {
      const within = relative(module, file);
      return !within.startsWith("..") && !isAbsolute(within) && !within.split(/[\\/]/).some(part => /^[._]/.test(part) || part === "testdata");
    })) return true;
  }
  return inputs.embeds.some(({ directory, pattern }) => embeds(directory, pattern, file));
}

/** Whether a `//go:embed` pattern of the package in `directory` takes `file`: a match, or a file under a matched directory (not one starting with . or _ but with `all:`). */
function embeds(directory: string, pattern: string, file: string): boolean {
  const within = relative(directory, file);
  if (!within || within.startsWith("..") || isAbsolute(within)) return false;
  const all = pattern.startsWith("all:");
  const glob = goGlob(all ? pattern.slice(4) : pattern);
  const parts = within.split(/[\\/]/);
  for (let count = 1; count <= parts.length; count++) {
    if (!glob.test(parts.slice(0, count).join("/"))) continue;
    if (all || parts.slice(count).every(part => !/^[._]/.test(part))) return true;
  }
  return false;
}

/** Go's path.Match pattern as a regular expression: `*` and `?` stop at `/`, `[^…]` negates a class. */
function goGlob(pattern: string): RegExp {
  let source = "";
  for (let index = 0; index < pattern.length; index++) {
    const char = pattern[index]!;
    if (char === "*") source += "[^/]*";
    else if (char === "?") source += "[^/]";
    else if (char === "[") {
      const end = pattern.indexOf("]", index + 1);
      if (end < 0) return /$^/;
      const body = pattern.slice(index + 1, end);
      source += `[${body.startsWith("^") ? `^${body.slice(1)}` : body}]`;
      index = end;
    } else if (char === "\\" && index + 1 < pattern.length) source += `\\${pattern[++index]!}`;
    else source += char.replace(/[.+^${}()|\]]/g, "\\$&");
  }
  return new RegExp(`^${source}$`);
}

/** The directories watched for a Go app's saves: the main root (goWatchRoot) and its modules outside it. */
export function goWatchRoots(root: string, inputs: GoBuildInputs): string[] {
  const inside = (directory: string, parent: string) => {
    const within = relative(parent, directory);
    return !within.startsWith("..") && !isAbsolute(within);
  };
  const roots = [root];
  for (const module of inputs.modules) if (!roots.some(watched => inside(module, watched))) roots.push(module);
  return roots;
}

/**
 * The directory watched for a Go app's saves: the Go workspace the go command builds it in
 * (GOWORK, else the nearest go.work), else its module (nearest go.mod), else its package's
 * directory (the entry, or the .go file's).
 */
export function goWatchRoot(entrypoint: string, exists: (path: string) => boolean = existsSync, env: NodeJS.ProcessEnv = process.env): string {
  const path = resolve(entrypoint);
  const start = path.endsWith(".go") ? dirname(path) : path;
  const gowork = env.GOWORK?.trim();
  const workspace = gowork === "off" ? undefined : gowork ? dirname(resolve(gowork)) : nearest(start, "go.work", exists);
  return workspace ?? nearest(start, "go.mod", exists) ?? start;
}

function nearest(start: string, marker: string, exists: (path: string) => boolean): string | undefined {
  for (let directory = start; ; directory = dirname(directory)) {
    if (exists(join(directory, marker))) return directory;
    if (dirname(directory) === directory) return undefined;
  }
}

/** The file system calls watchSaves makes. */
export interface SaveWatchFs {
  exists(path: string): boolean;
  /** Calls `changed` with the path, relative to `directory`, of each file changed in it (or under it when `recursive`), and `failed` once the watch breaks. */
  watch(directory: string, recursive: boolean, changed: (file: string) => void, failed: () => void): { close(): void };
}

const nodeFs: SaveWatchFs = {
  exists: existsSync,
  watch: (directory, recursive, changed, failed) => watch(directory, { recursive }, (_event, file) => {
    if (file) changed(String(file));
  }).on("error", failed),
};

/**
 * Watches the directories `roots()` names, again on `update()`, and calls `saved` for each changed
 * file `isInput(root, file)` takes; the watchers are in place once it returns. A root not created
 * yet (or deleted) is watched from its nearest existing ancestor, and its creation is a save.
 */
export function watchSaves(roots: () => string[], isInput: (root: string, file: string) => boolean, saved: () => void, fs: SaveWatchFs = nodeFs): { update(): void; close(): void } {
  const watching = new Map<string, { directory: string; watcher: { close(): void } }>();
  const update = () => {
    const wanted = roots();
    for (const [root, { watcher }] of watching) {
      if (wanted.includes(root)) continue;
      watcher.close();
      watching.delete(root);
    }
    for (const root of wanted) {
      let directory = root;
      while (!fs.exists(directory) && dirname(directory) !== directory) directory = dirname(directory);
      const current = watching.get(root);
      if (current?.directory === directory) continue;
      current?.watcher.close();
      const failed = () => {
        if (watching.get(root)?.watcher !== watcher) return;
        watcher.close();
        watching.delete(root);
        if (!fs.exists(root)) update();
      };
      const watcher = directory === root
        ? fs.watch(root, true, file => {
          if (isInput(root, file)) saved();
        }, failed)
        : fs.watch(directory, false, () => {
          update();
          if (watching.get(root)?.directory === root) saved();
        }, failed);
      watching.set(root, { directory, watcher });
    }
  };
  update();
  return {
    update,
    close: () => {
      for (const { watcher } of watching.values()) watcher.close();
      watching.clear();
    },
  };
}

/** A save's steps on the device (reloadDevice). */
export interface DevReload {
  /** Builds the app; resolves to its output's hash. */
  build(): Promise<string>;
  /** Puts the build where the dev APK runs it from. */
  push(): Promise<void>;
  /** Restarts the app. */
  restart(): Promise<void>;
  /** Runs once the other steps ended, however they did; not awaited, so it never holds up a reload. */
  settled?(): void;
}

/** adb as devAndroid runs it, on the chosen device: resolves to its output. */
export type Adb = (...args: string[]) => Promise<string>;

/**
 * Pushes `local` to `remote` into a folder the shell made: Android 14's adbd makes a missing one
 * under Android/data itself, then fails the push ("secure_mkdirs failed: Operation not permitted").
 */
export async function pushFile(adb: Adb, local: string, remote: string): Promise<void> {
  await adb("shell", "mkdir", "-p", posix.dirname(remote));
  await adb("push", local, remote);
}

/**
 * Puts `local` on the device at `remote`: pushed beside it, then renamed over it, so a push cut
 * short never leaves a truncated file where the app runs it from.
 */
export async function pushReplacing(adb: Adb, local: string, remote: string): Promise<void> {
  await pushFile(adb, local, `${remote}.part`);
  await adb("shell", "mv", `${remote}.part`, remote);
}

/**
 * A Go app's save on the device: `build` rebuilds `library` and resolves to its hash; it goes to
 * the dev APK's library path, and the process restarts (a Go runtime loads once per process).
 * `relist` (listing the app's build inputs again: a save can add a file, an embed or a module)
 * starts once that is done or failed.
 */
export function goReload(adb: Adb, library: string, paths: { library: string }, activity: string, build: () => Promise<string>, restarting: () => void, relist: () => void): DevReload {
  return {
    build,
    push: () => pushReplacing(adb, library, paths.library),
    restart: async () => {
      restarting();
      await adb("shell", "am", "start", "-S", "-n", activity);
    },
    settled: relist,
  };
}

/**
 * A save on the device: a build whose output differs from the one the app runs (`device.running`,
 * by hash) is pushed and the app restarted; resolves to whether it was. The hash is kept only once
 * both succeeded, and forgotten once a push replaced the build the app runs, so a failed step is
 * tried again on the next save of any output.
 */
export async function reloadDevice(device: { running?: string }, steps: DevReload): Promise<boolean> {
  try {
    const hash = await steps.build();
    if (hash === device.running) return false;
    await steps.push();
    device.running = undefined;
    await steps.restart();
    device.running = hash;
    return true;
  } finally {
    steps.settled?.();
  }
}

function adbPath(): string {
  try {
    const path = join(androidSdk(), "platform-tools", exe("adb"));
    if (existsSync(path)) return path;
  } catch { /* no SDK found: adb from PATH */ }
  return "adb";
}

/** adb (the SDK's, else PATH's) on the device `device` picks (adbDeviceArgs). */
export function adbOn(device: string | undefined): { executable: string; device: string[]; adb: Adb } {
  const executable = adbPath();
  const selection = adbDeviceArgs(device);
  const adb: Adb = (...args: string[]) => new Promise<string>((resolveOutput, reject) => {
    execFile(executable, [...selection, ...args], { maxBuffer: 16 << 20 }, (error, stdout, stderr) => {
      if (error) reject(new Error(`adb ${args.join(" ")}: ${(stderr || stdout || error.message).trim()}`));
      else resolveOutput(stdout);
    });
  });
  return { executable, device: selection, adb };
}

/** The device's ABI (`ro.product.cpu.abi`), or an error that says how to get a device. */
export async function deviceAbi(adb: Adb): Promise<string> {
  return (await adb("shell", "getprop", "ro.product.cpu.abi").catch(error => {
    throw new Error(`${message(error)}\nConnect a device or start an emulator; with several, pick one with --device <serial> or ANDROID_SERIAL (adb devices).`);
  })).trim();
}

/**
 * Installs `apk` (replacing an installed build) and follows the app's logcat lines (logcatArgs)
 * from now on, each to `line`: its own once its uid is known, every app's `tarve` lines on
 * Android 8, whose logcat has no --uid. No `logcat -c`, which would clear the device's log for
 * everyone else.
 */
export async function installAndFollow(on: ReturnType<typeof adbOn>, apk: string, packageName: string, line: (text: string) => void): Promise<ChildProcess> {
  const { adb } = on;
  await adb("install", "-r", apk).catch(error => {
    throw new Error(`${message(error)}${/INCOMPATIBLE|SIGNATURE/.test(message(error)) ? `\nAn APK signed with another key is installed: adb uninstall ${packageName}` : ""}`);
  });
  const uid = packageUid(await adb("shell", "pm", "list", "packages", "-U", packageName), packageName);
  const from = `${(await adb("shell", "date", "+%s")).trim()}.000`;
  const start = (filter: boolean) => {
    const child = spawn(on.executable, [...on.device, "logcat", "-T", from, ...logcatArgs(filter ? uid : undefined)], { stdio: ["ignore", "pipe", "pipe"] });
    createInterface({ input: child.stdout! }).on("line", raw => line(raw.replace(/\r+$/, "")));
    return child;
  };
  let logcat = start(uid !== undefined);
  if (uid !== undefined && await new Promise(done => { logcat.once("exit", () => done(true)); setTimeout(() => done(false), 1500); })) {
    logcat = start(false);
  }
  logcat.stderr!.pipe(process.stderr);
  return logcat;
}

const since = (start: number) => `${Math.round(performance.now() - start)} ms`;
const digest = (path: string) => createHash("sha1").update(readFileSync(path)).digest("hex");
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

export async function devAndroid(options: AndroidDevOptions): Promise<number> {
  const go = isGoApp(options.entrypoint);
  if (!go && !/\.[cm]?[jt]sx?$/i.test(options.entrypoint)) throw new Error("tarve dev --target android needs a JS/TS app entry or a Go app (its main package directory or a .go file).");
  const on = adbOn(options.device);
  const { adb } = on;
  const abi = await deviceAbi(adb);
  const target = devTarget(options.target, abi);
  const { metadata, define } = buildMetadata(options.entrypoint, metadataOverrides(options as BuildOptions));
  const packageName = androidPackageName(metadata.appId, metadata.name);
  const paths = devPaths(packageName);
  const activity = `${packageName}/dev.tarve.TarveActivity`;
  const temporary = mkdtempSync(join(tmpdir(), "tarve-android-dev-"));
  try {
    let start = performance.now();
    // A Go app loads no JavaScript plugins (buildAndroid), and its library is built for the device's ABI.
    const pluginNatives = go ? [] : androidPluginNatives(options.entrypoint, abisOf(target));
    const plugins = pluginNatives.map(planned => planned.embed);
    const goAbi = abisOf(target).find(candidate => candidate === abi) ?? abisOf(target)[0]!;
    const goLibrary = join(temporary, "dev", "libtarveapp.so");
    const root = go ? goWatchRoot(options.entrypoint) : watchRoot(options.entrypoint);
    // A Go app's build inputs; until the go command lists them, any Go source under the root may be one.
    let goInputs: GoBuildInputs = { modules: [root], files: new Set(), packages: new Map(), embeds: [], unresolved: true };
    let listings = 0;
    let listFailure: string | undefined;
    const goList = (args: string[]) => new Promise<string>((resolveOutput, reject) => {
      execFile("go", args, { cwd: goPackageDirectory(options.entrypoint), env: { ...process.env, ...goTarget(goAbi) }, maxBuffer: 64 << 20 }, (error, stdout, stderr) => {
        if (error) reject(new Error(`go ${args.filter(arg => !arg.startsWith("-json")).join(" ")}: ${(stderr || error.message).trim()}`));
        else resolveOutput(stdout);
      });
    });
    const listGoInputs = async () => {
      const turn = ++listings;
      try {
        const [packages, modules] = await Promise.all([goList(GO_LIST_PACKAGES), goList(GO_LIST_MODULES)]);
        if (turn !== listings) return;
        goInputs = goBuildInputs(packages, modules);
        listFailure = undefined;
      } catch (error) {
        if (turn !== listings || message(error) === listFailure) return;
        listFailure = message(error);
        console.error(`tarve dev: ${listFailure}\ntarve dev: saves are matched against the app's last listed build inputs.`);
      }
    };
    const first = go ? undefined : await bundleAndroidJs(options as BuildOptions, define, temporary, plugins);
    if (go) {
      mkdirSync(dirname(goLibrary), { recursive: true });
      buildGo(options.entrypoint, goAbi, goLibrary, temporary);
    }
    // Listed while the APK builds and installs.
    const listed = go ? listGoInputs() : undefined;
    // Files the APK carries; a later bundle's new imports are pushed beside its app.js.
    const pushed = new Set(first?.assets.map(asset => asset.name));
    const onDevice: { running?: string } = { running: digest(first?.bundle ?? goLibrary) };
    const apk = await buildAndroid({ ...options, target, format: "apk", dev: true, bundled: first, goLibraries: go ? { [goAbi]: goLibrary } : undefined, pluginNatives, outfile: options.outfile ?? join(temporary, "dev.apk") });
    console.log(`tarve dev: built ${packageName} for ${target} (${since(start)})`);
    start = performance.now();
    let savedAt: number | undefined;
    const logcat = await installAndFollow(on, apk, packageName, line => {
      console.log(line);
      if (savedAt !== undefined && line.includes(go ? RELOADED_GO_LINE : RELOADED_LINE)) {
        console.log(`tarve dev: reloaded ${since(savedAt)} after the save`);
        savedAt = undefined;
      }
    });
    console.log(`tarve dev: installed (${since(start)})`);
    // A bundle pushed in an earlier session must not shadow the fresh APK.
    await adb("shell", "rm", "-rf", paths.directory);
    await adb("shell", "am", "start", "-n", activity);
    await listed;

    let changedAt: number | undefined;
    let building = false;
    let failure: string | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const rebuild = async () => {
      if (building) return;
      building = true;
      while (changedAt !== undefined) {
        const at = changedAt;
        changedAt = undefined;
        const restarting = () => { savedAt = at; };
        try {
          const reloaded = await reloadDevice(onDevice, go ? goReload(adb, goLibrary, paths, activity, async () => {
            buildGo(options.entrypoint, goAbi, goLibrary, temporary);
            return digest(goLibrary);
          }, restarting, relist) : jsReload(at));
          failure = undefined;
          if (reloaded) console.log(`tarve dev: pushed and restarted (${since(at)} after the save)`);
        } catch (error) {
          // Unrelated files saved meanwhile rebundle too: the same error prints once.
          if (message(error) !== failure) console.error(`tarve dev: ${message(error)}\ntarve dev: the app keeps running the last good ${go ? "build" : "bundle"}.`);
          failure = message(error);
        }
      }
      building = false;
    };
    const jsReload = (at: number): DevReload => {
      let next: AndroidBundle | undefined;
      return {
        build: async () => {
          next = await bundleAndroidJs(options as BuildOptions, define, temporary, plugins);
          return digest(next.bundle);
        },
        push: async () => {
          for (const asset of next!.assets.filter(asset => !pushed.has(asset.name))) {
            const local = join(temporary, "files", asset.name);
            mkdirSync(dirname(local), { recursive: true });
            writeFileSync(local, asset.data);
            await pushFile(adb, local, `${paths.files}/${asset.name}`);
            pushed.add(asset.name);
          }
          await pushReplacing(adb, next!.bundle, paths.bundle);
        },
        restart: async () => {
          savedAt = at;
          await adb("shell", "am", "start", "-S", "-n", activity);
        },
      };
    };
    const saves = watchSaves(() => go ? goWatchRoots(root, goInputs) : [root], (directory, file) => go ? isGoBuildInput(directory, file, goInputs) : isSourceChange(file), () => {
      changedAt ??= performance.now();
      clearTimeout(timer);
      timer = setTimeout(() => void rebuild(), 30);
    });
    const relist = () => {
      void listGoInputs().then(saves.update).catch(error => console.error(`tarve dev: ${message(error)}`));
    };
    console.log(`tarve dev: watching ${root} (Ctrl+C to stop; the app keeps running)`);
    try {
      return await new Promise<number>(resolveCode => {
        const stop = () => resolveCode(0);
        process.once("SIGINT", stop);
        process.once("SIGTERM", stop);
        logcat.once("exit", () => {
          console.error("tarve dev: adb logcat ended (device disconnected?)");
          resolveCode(1);
        });
      });
    } finally {
      saves.close();
      clearTimeout(timer);
      logcat.kill();
    }
  } finally {
    if (options.compileJsx) await (await import("./jsx-compile")).closeJsxCompiler();
    rmSync(temporary, { recursive: true, force: true });
  }
}
