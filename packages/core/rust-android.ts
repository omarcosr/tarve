// `tarve build|run|dev <Rust crate> --target android*`: the app's binary, linked by the NDK's clang
// as a shared library, is the APK's one native library (lib/<abi>/libtarve_native.so: the app and
// Tarve's runtime, no JavaScript engine); around it the APK a JavaScript or Go app gets
// (android-build.ts: manifest, resources, the runtime's Java side, signing). On the device the
// runtime's android_main runs the binary's `main` (native/src/android/rust_app.rs), so the crate's
// `fn main() { tarve::run(App) }` is the same as on a desktop. Node.js and Bun alike: node: modules only.
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, sep } from "node:path";
import { abisOf, buildAndroid, releaseKey, type AndroidAbi, type AndroidFormat, type AndroidTarget } from "./android-build";
import { adbOn, deviceAbi, devTarget, installAndFollow, reloadDevice, watchSaves } from "./android-dev";
import { MIN_SDK, androidPackageName, ndkTools } from "./android-sdk";
import { nativeReleaseProfile } from "./native-features";
import { resolveAppMetadata, type AppMetadata, type AppMetadataOverrides } from "./package-metadata";
import { cargoBuild, cargoMetadata, inputKey, RUST_ANDROID_TRIPLES, rustFeatures, rustInputs, rustTargetInstalled, type RustInputs } from "./rust-app";
import { bakedMetadata, rustApp, writeChanged } from "./rust-build";

/**
 * What Cargo's build for `triple` takes from the NDK: the C and C++ compilers and the archiver of
 * dependencies' C code (cc-rs), and the linker of the app's shared library: the NDK's clang wrapper
 * for the app's lowest API level. A variable already set stays as it is.
 */
export function ndkEnv(triple: string, tools: ReturnType<typeof ndkTools>, env: NodeJS.ProcessEnv = process.env): Record<string, string> {
  const key = triple.replaceAll("-", "_");
  const target = `--target=${triple}${MIN_SDK}`;
  const linker = join(dirname(tools.clang), `${triple}${MIN_SDK}-clang${process.platform === "win32" ? ".cmd" : ""}`);
  const wanted: Record<string, string> = {
    [`CC_${key}`]: tools.clang, [`CXX_${key}`]: tools.clangxx, [`AR_${key}`]: tools.ar, [`CFLAGS_${key}`]: target, [`CXXFLAGS_${key}`]: target,
    [`CARGO_TARGET_${key.toUpperCase()}_LINKER`]: linker,
  };
  return Object.fromEntries(Object.entries(wanted).filter(([name]) => env[name] === undefined));
}

/**
 * The link of the app's binary on Android (rustc's flags for it alone): a shared library the
 * activity loads as libtarve_native.so, exporting only the ANativeActivity_onCreate it calls
 * (`exports`, a version script), with 16 KB pages for Android 15 devices. rustc links a binary as
 * a PIE: clang ignores its -pie beside -shared, and is not to warn about it on each build.
 */
export function androidLinkFlags(exports: string): string[] {
  return ["-shared", "-Wl,-soname,libtarve_native.so", `-Wl,--version-script=${exports}`, "-Wl,-z,max-page-size=16384", "-Wno-unused-command-line-argument"]
    .flatMap(arg => ["-C", `link-arg=${arg}`]);
}

const EXPORTS = "{\n  global: ANativeActivity_onCreate;\n  local: *;\n};\n";

interface RustAndroidApp {
  manifest: string;
  bin: string;
  features: string[];
  metadata: AppMetadata;
}

/**
 * The app's library for `abi` as Cargo wrote it (Cargo's `profile`; `rustc`: more flags for the
 * app's binary). Its metadata and icon are baked in as `tarve build` bakes them on a desktop.
 */
async function buildLibrary(app: RustAndroidApp, abi: AndroidAbi, profile: string, rustc: readonly string[] = []): Promise<string> {
  const triple = RUST_ANDROID_TRIPLES[abi];
  if (!rustTargetInstalled(triple)) throw new Error(`The Rust target ${triple} is not installed: rustup target add ${triple}`);
  const tools = ndkTools();
  const exports = writeChanged(join(cargoMetadata(app.manifest).target_directory, "tarve", app.bin, "android-exports.map"), Buffer.from(EXPORTS));
  const { executable } = await cargoBuild({
    manifest: app.manifest, bin: app.bin, profile, triple, args: app.features, rustc: [...androidLinkFlags(exports), ...rustc],
    env: { ...ndkEnv(triple, tools), ...bakedMetadata(app.manifest, app.bin, app.metadata) },
  });
  return executable;
}

/** The crate's own sources among the build's inputs (what `usesHaptics` reads). */
function crateSource(inputs: RustInputs, manifest: string): string {
  const root = inputKey(dirname(manifest)) + sep;
  return [...inputs.files].filter(file => file.startsWith(root) && file.endsWith(".rs")).map(file => readFileSync(file, "utf8")).join("\n");
}

export interface RustAndroidOptions extends AppMetadataOverrides {
  /** The crate's directory or its Cargo.toml. */
  entrypoint: string;
  outfile?: string;
  /** android (every ABI), android-arm64 or android-x64. */
  target?: AndroidTarget;
  nativeFeatures?: string;
  format?: AndroidFormat;
  keystore?: string;
  permissions?: string[];
  bundletool?: string;
  protocols?: string[];
}

function rustAndroidApp(options: RustAndroidOptions): RustAndroidApp {
  // Signing comes after Cargo's build, which takes minutes: its settings are checked first.
  releaseKey(options.keystore);
  const { manifest, pkg, bin } = rustApp(options.entrypoint);
  const { name, version, description, publisher, copyright, icon, appId } = options;
  const features = rustFeatures(pkg, options.nativeFeatures);
  console.log(features.report);
  return { manifest, bin, features: features.args, metadata: resolveAppMetadata(manifest, { name, version, description, publisher, copyright, icon, appId }) };
}

/** `tarve build <crate> --target android*`: an APK (or App Bundle) of the app's release build for each ABI. */
export async function buildRustAndroid(options: RustAndroidOptions): Promise<string> {
  const app = rustAndroidApp(options);
  const libraries: Partial<Record<AndroidAbi, string>> = {};
  for (const abi of abisOf(options.target)) libraries[abi] = await buildLibrary(app, abi, nativeReleaseProfile());
  const source = crateSource(rustInputs(Object.values(libraries)[0]!, app.manifest), app.manifest);
  return buildAndroid({ ...options, entrypoint: app.manifest, rust: { libraries, source } });
}

export interface RustAndroidRunOptions extends RustAndroidOptions {
  /** adb serial; defaults to ANDROID_SERIAL, then adb's only device. */
  device?: string;
  /** `tarve dev`: each save of one of the app's inputs rebuilds and reinstalls it. */
  watch: boolean;
}

const digest = (path: string) => createHash("sha1").update(readFileSync(path)).digest("hex");
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

/**
 * `tarve run|dev <crate> --target android*`: Cargo's debug build for the device's ABI (its debug
 * info stripped, which only the desktop's debugger reads, for a quicker install) in a debuggable
 * APK, installed and started, with the app's log here. run ends with the app's process (or Ctrl+C);
 * dev rebuilds on each save of the app's inputs and reinstalls and restarts the app when its
 * library changed, a failed build leaving the running app as it is.
 */
export async function runRustAndroid(options: RustAndroidRunOptions): Promise<number> {
  const app = rustAndroidApp(options);
  const on = adbOn(options.device);
  const { adb } = on;
  const abi = await deviceAbi(adb);
  const target = devTarget(options.target, abi);
  const libraryAbi = abisOf(target).find(candidate => candidate === abi) ?? abisOf(target)[0]!;
  const packageName = androidPackageName(app.metadata.appId, app.metadata.name);
  const activity = `${packageName}/dev.tarve.TarveActivity`;
  const temporary = mkdtempSync(join(tmpdir(), "tarve-rust-android-"));
  const apk = options.outfile ?? join(temporary, "dev.apk");
  const build = () => buildLibrary(app, libraryAbi, "dev", ["-C", "strip=debuginfo"]);
  const pack = (library: string, inputs: RustInputs) => buildAndroid({
    ...options, entrypoint: app.manifest, target, format: "apk", dev: true, outfile: apk,
    rust: { libraries: { [libraryAbi]: library }, source: crateSource(inputs, app.manifest) },
  });
  try {
    let library = await build();
    let inputs = rustInputs(library, app.manifest);
    await pack(library, inputs);
    const logcat = await installAndFollow(on, apk, packageName, line => console.log(line));
    await adb("shell", "am", "start", "-n", activity);
    let end: (code: number) => void = () => {};
    const stopped = new Promise<number>(resolveCode => {
      end = resolveCode;
      process.once("SIGINT", () => resolveCode(0));
      process.once("SIGTERM", () => resolveCode(0));
      logcat.once("exit", () => {
        console.error(`tarve ${options.watch ? "dev" : "run"}: adb logcat ended (device disconnected?)`);
        resolveCode(1);
      });
    });
    if (!options.watch) {
      // The app's process, once seen, gone: the user left it (Back, the task swiped away).
      let seen = false;
      const poll = setInterval(() => void adb("shell", "pidof", packageName).then(() => { seen = true; }, () => { if (seen) end(0); }), 1000);
      try {
        return await stopped;
      } finally {
        clearInterval(poll);
        logcat.kill();
      }
    }
    const device: { running?: string } = { running: digest(library) };
    let building = false;
    let saved = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const rebuild = async () => {
      if (building) return;
      building = true;
      while (saved) {
        saved = false;
        const at = performance.now();
        try {
          const reloaded = await reloadDevice(device, {
            build: async () => {
              library = await build();
              inputs = rustInputs(library, app.manifest);
              saves.update();
              return digest(library);
            },
            push: async () => {
              await pack(library, inputs);
              await adb("install", "-r", apk);
            },
            restart: async () => { await adb("shell", "am", "start", "-S", "-n", activity); },
          });
          if (reloaded) console.log(`tarve dev: rebuilt, reinstalled and restarted (${Math.round(performance.now() - at)} ms after the save)`);
        } catch (error) {
          console.error(`tarve dev: ${message(error)}\ntarve dev: the app keeps running the last good build.`);
        }
      }
      building = false;
    };
    const saves = watchSaves(() => inputs.roots, (root, file) => inputs.files.has(inputKey(join(root, file))), () => {
      saved = true;
      clearTimeout(timer);
      timer = setTimeout(() => void rebuild(), 30);
    });
    console.log(`tarve dev: watching ${inputs.files.size} inputs under ${inputs.roots.join(", ")} (Ctrl+C to stop; the app keeps running)`);
    try {
      return await stopped;
    } finally {
      saves.close();
      clearTimeout(timer);
      logcat.kill();
    }
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
}
