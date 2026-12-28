// `tarve doctor`: checks what building, running, packaging and signing a Tarve app needs on this
// machine and in this project, and says how to fix what is missing. What only other targets need
// (Android, Windows signing on a Linux-only job) is information unless they are asked for
// (--target). Exit code by the worst finding: 0 all fine, 2 warnings (something looks wrong), 3
// errors (something the app or a configured step needs is broken); 1 stays what every tarve
// command returns when it fails (bad arguments). Node.js and Bun alike.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { PROTOCOL_VERSION } from "../protocol/src/index";
import { nativePath } from "#tarve/runtime";
import { abisOf, androidConfig, ANDROID_ABIS, isAndroidTarget } from "./android-build";
import { ANDROID_RUNTIME_PACKAGE, androidRuntimeDirectory } from "./android-runtime";
import { androidNdk, androidSdk, buildTools, jdk, platformJar } from "./android-sdk";
import { NATIVE_RUNTIME_MANIFEST_NAME } from "./native-runtime";
import { appIconImages, resolveAppMetadata } from "./package-metadata";
import { resolveAppAssociations } from "./associations-config";
import { compareVersions, isValidVersion } from "./src/version";
import { discoverPlugins, findPackageRoot } from "./src/plugins/discovery";
import { BUILD_TARGETS, PACKAGED_TARGETS, hostBuildTarget, isBuildTarget, targetConfig } from "./targets";
import { privateKeyObject, loadUpdatePrivateKey } from "./updates-build";
import { chosenSignTool, findSignTool, windowsSignConfig } from "./windows-sign";
import { RUST_ANDROID_TRIPLES, RUST_TRIPLES, cargoMetadata, extraVersions, rustFeatures, rustManifestPath, rustPackage, tarveLockPath } from "./rust-app";

export type DoctorStatus = "ok" | "info" | "warn" | "error";

export interface DoctorCheck {
  area: string;
  name: string;
  status: DoctorStatus;
  detail: string;
  /** What to do about a warning or an error. */
  fix?: string;
}

export interface ToolResult { status: number | null; stdout: string; stderr: string }

export interface DoctorOptions {
  /** The project directory (default: the working directory). */
  cwd?: string;
  /** The app entry whose package.json `tarve` fields apply (default: <cwd>/app.tsx). */
  entry?: string;
  env?: NodeJS.ProcessEnv;
  platform?: NodeJS.Platform;
  arch?: string;
  /** Runs a tool; undefined when it cannot be started. */
  exec?: (command: string, args: readonly string[]) => ToolResult | undefined;
  /** The native library this host would load (default: what `tarve run` loads). */
  nativeLibrary?: () => string;
  /** The Tarve package's root (native/<platform> runtimes for other targets). */
  packageRoot?: string;
  /**
   * What this machine builds (`windows-x64`, `linux-x64`, `android`, …; default: the host's
   * target): what these need is an error when missing, what only others need is information.
   */
  targets?: readonly string[];
}

/** `tarve doctor --target` values: build targets and Android ones. */
export function isDoctorTarget(value: string): boolean {
  return isBuildTarget(value) || isAndroidTarget(value);
}

const MIN_BUN = "1.4.0";
const MIN_NODE = "26.10.0";
/** rust/tarve is edition 2024 and uses let chains, stable since Rust 1.88. */
const MIN_RUST = "1.88.0";

const runTool = (command: string, args: readonly string[]): ToolResult | undefined => {
  const result = spawnSync(command, [...args], { encoding: "utf8", windowsHide: true, timeout: 20_000 });
  return result.error ? undefined : { status: result.status, stdout: result.stdout ?? "", stderr: result.stderr ?? "" };
};

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * A Rust app's Cargo.lock against the lock Tarve was tested with (create-tarve writes that one):
 * crates built in more versions than Tarve builds them, as `cargo update` can leave them.
 */
function rustDependencies(manifest: string, add: (area: string, name: string, status: DoctorStatus, detail: string, fix?: string) => void): void {
  const appLock = join(cargoMetadata(manifest).workspace_root, "Cargo.lock");
  const tarveLock = tarveLockPath(manifest);
  if (!tarveLock) return add("Project", "dependencies", "info", "the tarve crate's workspace has no Cargo.lock: versions not compared with Tarve's tested ones");
  const extra = extraVersions(readFileSync(appLock, "utf8"), readFileSync(tarveLock, "utf8"));
  if (!extra.length) return add("Project", "dependencies", "ok", "no crate built in more versions than in Tarve's tested lock");
  // A per-crate `cargo update --precise` cannot undo it: the extra version is what a newer dependent
  // requires (skrifa 0.50 needs read-fonts 0.47). Tarve's lock, seeded again, brings back every
  // tested version; Cargo resolves the app's own crates that lock does not hold again.
  add("Project", "dependencies", "warn", `${extra.length} crate${extra.length === 1 ? "" : "s"} built in more versions than in Tarve's tested lock, each a larger executable: ${extra.map(({ name, versions }) => `${name} ${versions.join(" + ")}`).join(", ")}`, `back to Tarve's tested versions: copy ${tarveLock} over ${appLock} and build (Cargo keeps them, and resolves your own dependencies again)`);
}

/** Every check, in report order. */
export function doctor(options: DoctorOptions = {}): DoctorCheck[] {
  const env = options.env ?? process.env;
  const platform = options.platform ?? process.platform;
  const arch = options.arch ?? process.arch;
  const exec = options.exec ?? runTool;
  const cwd = resolve(options.cwd ?? ".");
  const checks: DoctorCheck[] = [];
  const add = (area: string, name: string, status: DoctorStatus, detail: string, fix?: string) => {
    checks.push({ area, name, status, detail, ...fix ? { fix } : {} });
  };
  const version = (command: string, args: readonly string[], pattern: RegExp) => {
    const result = exec(command, args);
    return result && result.status === 0 ? pattern.exec(result.stdout + result.stderr)?.[1] : undefined;
  };

  // ---- host ---------------------------------------------------------------------------------
  const host = hostBuildTarget(platform, arch);
  const targets = options.targets ?? (host ? [host] : []);
  for (const target of targets) if (!isDoctorTarget(target)) throw new Error(`Unknown target ${target}: expected ${BUILD_TARGETS.join(", ")} or android`);
  const buildsWindows = targets.some(target => target.startsWith("windows-"));
  const buildsAndroid = targets.some(target => isAndroidTarget(target));
  if (platform === "darwin") {
    add("Host", "platform", "warn", `${platform}-${arch}: macOS is not a supported Tarve target`,
      "the npm package ships no macOS runtime; build one from a source checkout on a Mac (bun run package:native), or develop on Windows or Linux");
  } else if (!host) {
    add("Host", "platform", "error", `${platform}-${arch} is not supported`, "Tarve runs on Windows x64 and Linux x64 (and builds Android apps from them)");
  } else {
    add("Host", "platform", "ok", host);
  }

  // ---- toolchains ---------------------------------------------------------------------------
  const bun = version("bun", ["--version"], /(\d+\.\d+\.\d+\S*)/);
  if (!bun) add("Toolchains", "Bun", "info", "not found", `install Bun ${MIN_BUN}+ (https://bun.sh) for --runtime bun, the fastest dev loop and bun:ffi`);
  else if (compareVersions(bun, MIN_BUN) < 0) add("Toolchains", "Bun", "warn", `${bun}: Tarve needs ${MIN_BUN}+`, "bun upgrade");
  else add("Toolchains", "Bun", "ok", bun);
  const node = version("node", ["--version"], /v(\d+\.\d+\.\d+)/);
  if (!node) add("Toolchains", "Node.js", "info", "not found", `install Node.js ${MIN_NODE}+ for --runtime node`);
  else if (compareVersions(node, MIN_NODE) < 0) add("Toolchains", "Node.js", "warn", `${node}: --runtime node needs ${MIN_NODE}+`, `install Node.js ${MIN_NODE} or newer (https://nodejs.org)`);
  else add("Toolchains", "Node.js", "ok", node);
  if ((!bun || compareVersions(bun, MIN_BUN) < 0) && (!node || compareVersions(node, MIN_NODE) < 0)) {
    add("Toolchains", "runtime", "error", "neither Bun nor Node.js is new enough to run Tarve apps", `install Bun ${MIN_BUN}+ or Node.js ${MIN_NODE}+`);
  }
  const txiki = env.TARVE_TXIKI ?? "tjs";
  const tjs = version(txiki, ["--version"], /(\d+\.\d+\.\d+)/);
  add("Toolchains", "txiki.js", tjs ? "ok" : "info", tjs ?? "not found", tjs ? undefined : "only for tarve build --runtime txiki: install txiki.js (or set TARVE_TXIKI)");
  const go = version("go", ["version"], /go(\d+\.\d+(?:\.\d+)?)/);
  add("Toolchains", "Go", go ? "ok" : "info", go ?? "not found", go ? undefined : "only for Go apps (go/tarve): install Go from https://go.dev");
  // A Rust app: the entry is its crate (directory or Cargo.toml), or the working directory is.
  const rust = rustManifestPath(options.entry ? resolve(cwd, options.entry) : cwd);
  const rustc = version("rustc", ["--version"], /rustc (\d+\.\d+\.\d+)/);
  const cargo = version("cargo", ["--version"], /cargo (\d+\.\d+\.\d+)/);
  if (!rustc || !cargo) {
    add("Toolchains", "Rust", rust ? "error" : "info", `${[!rustc && "rustc", !cargo && "cargo"].filter(Boolean).join(" and ")} not found`, rust ? "install Rust from https://rustup.rs" : "only for Rust apps (rust/tarve): install Rust from https://rustup.rs");
  } else if (compareVersions(rustc, MIN_RUST) < 0) {
    add("Toolchains", "Rust", rust ? "error" : "warn", `rustc ${rustc}: Rust apps need ${MIN_RUST}+`, "rustup update");
  } else {
    add("Toolchains", "Rust", "ok", `rustc ${rustc}, cargo ${cargo}`);
  }
  if (rust && rustc) {
    const installed = exec("rustup", ["target", "list", "--installed"]);
    const triples = installed && installed.status === 0 ? installed.stdout.split(/\r?\n/).map(line => line.trim()) : undefined;
    for (const target of targets) {
      if (isAndroidTarget(target)) {
        // The app's binary is linked for each ABI as its APK's library (tarve build --target android).
        for (const abi of abisOf(target)) {
          const triple = RUST_ANDROID_TRIPLES[abi];
          if (!triples) add("Toolchains", `Rust ${abi}`, "info", `rustup not found: ${triple} not checked`, `the Rust standard library for ${triple} must be installed`);
          else if (!triples.includes(triple)) add("Toolchains", `Rust ${abi}`, "error", `${triple} is not installed`, `rustup target add ${triple}`);
          else add("Toolchains", `Rust ${abi}`, "ok", `${triple} installed`);
        }
        continue;
      }
      const triple = RUST_TRIPLES[target as keyof typeof RUST_TRIPLES];
      if (!triple) add("Toolchains", `Rust ${target}`, "error", "Rust apps build for windows-x64 and linux-x64 only", "drop this --target");
      else if (target === host) continue;
      else if (!triples) add("Toolchains", `Rust ${target}`, "info", `rustup not found: ${triple} not checked`, `the Rust standard library for ${triple} must be installed`);
      else if (!triples.includes(triple)) add("Toolchains", `Rust ${target}`, "error", `${triple} is not installed`, `rustup target add ${triple}; cross builds also need a linker for it`);
      else add("Toolchains", `Rust ${target}`, "ok", `${triple} installed (cross builds also need a linker and C compiler for it)`);
    }
  }

  // ---- native runtime -----------------------------------------------------------------------
  // A Rust app links the runtime into its executable: the shared library is not what it runs on.
  if (rust) add("Native", "library", "info", "not used: a Rust app links Tarve's native runtime into its executable (tarve build); Cargo builds it from the tarve crate");
  if (host && !rust) {
    let library: string | undefined;
    try {
      library = (options.nativeLibrary ?? nativePath)();
    } catch (error) {
      add("Native", "library", "error", message(error), "reinstall @tarve/core, or in a source checkout run bun run build:native");
    }
    if (library !== undefined) {
      if (!existsSync(library)) {
        add("Native", "library", "error", `${library} does not exist`, "unset TARVE_NATIVE, reinstall @tarve/core, or run bun run build:native");
      } else {
        const manifest = join(dirname(library), NATIVE_RUNTIME_MANIFEST_NAME);
        let protocol: unknown;
        try { protocol = existsSync(manifest) ? (JSON.parse(readFileSync(manifest, "utf8")) as { protocolVersion?: unknown }).protocolVersion : undefined; } catch {}
        if (protocol !== undefined && protocol !== PROTOCOL_VERSION) {
          add("Native", "library", "error", `${library} speaks protocol ${String(protocol)}, this @tarve/core ${PROTOCOL_VERSION}`, "reinstall @tarve/core so the runtime and the JS match, or rebuild it (bun run build:native)");
        } else {
          add("Native", "library", "ok", `${library} (${(statSync(library).size / 1048576).toFixed(1)} MiB)`);
        }
        if (platform === "linux") {
          const ldd = exec("ldd", [library]);
          const missing = ldd ? [...(ldd.stdout + ldd.stderr).matchAll(/^\s*(\S+)\s+=>\s+not found/gm)].map(match => match[1]!) : [];
          if (!ldd) add("Native", "system libraries", "info", "ldd not found: shared libraries not checked");
          else if (missing.length) add("Native", "system libraries", "error", `missing ${missing.join(", ")}`, "install the packages that provide them (e.g. sudo apt install libfontconfig1 libxkbcommon0 libasound2t64)");
          else add("Native", "system libraries", "ok", "all shared libraries resolve");
        }
      }
    }
    const root = options.packageRoot ?? resolve(import.meta.dirname, "../..");
    for (const target of PACKAGED_TARGETS) {
      if (target === host) continue;
      const config = targetConfig(target);
      const path = join(root, "native", config.nativeDirectory, config.nativeName);
      add("Native", `${target} runtime`, existsSync(path) ? "ok" : "info", existsSync(path) ? path : "not in this package",
        existsSync(path) ? undefined : `only to cross-build --target ${target}: use the npm package, or build it on ${config.platform === "win32" ? "Windows" : "Linux"} (bun run package:native)`);
    }
  }
  if (platform === "linux") {
    if (env.WAYLAND_DISPLAY) add("Native", "display", "ok", `Wayland (${env.WAYLAND_DISPLAY})${env.DISPLAY ? `, X11 (${env.DISPLAY})` : ""}`);
    else if (env.DISPLAY) add("Native", "display", "ok", `X11 (${env.DISPLAY})`);
    else add("Native", "display", "info", "no WAYLAND_DISPLAY or DISPLAY: windows cannot open here", "run from a desktop session, or under xvfb-run for tests; tarve build and package work without one");
  }
  add("Native", "WebView", "info", "none needed: Tarve draws natively (no WebView or browser engine); on Android only app.webSignIn opens the device's Android System WebView");

  // ---- Android ------------------------------------------------------------------------------
  const android = (name: string, probe: () => string, required: boolean, fix: string) => {
    try {
      add("Android", name, "ok", probe());
    } catch (error) {
      add("Android", name, required ? "error" : "info", message(error), fix);
    }
  };
  let sdk: string | undefined;
  android("SDK", () => (sdk = androidSdk()), buildsAndroid, "only for tarve build --target android: install the Android SDK (Android Studio) and set ANDROID_HOME");
  if (sdk) {
    android("build-tools", () => buildTools(sdk!), buildsAndroid, 'sdkmanager "build-tools;35.0.0"');
    android("platform", () => platformJar(sdk!), buildsAndroid, 'sdkmanager "platforms;android-35"');
    android("NDK", () => androidNdk(sdk), buildsAndroid && rust !== undefined, rust ? 'a Rust app is compiled and linked for Android by the NDK: sdkmanager "ndk;27.2.12479018", or set ANDROID_NDK_HOME' : 'only for Go apps and building the runtime: sdkmanager "ndk;27.2.12479018"');
  }
  android("JDK", () => dirname(jdk().java), buildsAndroid, "only for Android builds (signing, dex): install a JDK 17+ and set JAVA_HOME");
  if (rust) {
    add("Android", "runtimes", "info", "not used: a Rust app's APK carries its own library, the app and the runtime linked by Cargo");
  } else {
    const runtimes = androidRuntimeDirectory(env, options.packageRoot);
    const missingAbis = ANDROID_ABIS.filter(abi => runtimes === undefined || !existsSync(join(runtimes, abi, "libtarve_native.so")));
    add("Android", "runtimes", missingAbis.length ? "info" : "ok", `${missingAbis.length ? `missing ${missingAbis.join(", ")}` : ANDROID_ABIS.join(", ")}${runtimes === undefined ? "" : ` in ${runtimes}`}`,
      missingAbis.length ? `npm install @tarve/core brings them (its ${ANDROID_RUNTIME_PACKAGE} dependency); in a source checkout run bun run build:native:android` : undefined);
  }
  if (env.TARVE_ANDROID_KEYSTORE !== undefined && !existsSync(env.TARVE_ANDROID_KEYSTORE)) {
    add("Android", "keystore", buildsAndroid ? "error" : "info", `TARVE_ANDROID_KEYSTORE names a missing file: ${env.TARVE_ANDROID_KEYSTORE}`, "point it at your .jks, or unset it to sign with the debug keystore");
  }

  // ---- project ------------------------------------------------------------------------------
  const entry = rust ?? resolve(cwd, options.entry ?? "app.tsx");
  const projectRoot = rust ? dirname(rust) : findPackageRoot(options.entry ? entry : cwd);
  // Where a fix goes: package.json "tarve", or a Rust app's Cargo.toml [package.metadata.tarve].
  const settings = rust ? "Cargo.toml [package.metadata.tarve]" : 'package.json "tarve"';
  if (!projectRoot) {
    add("Project", "package.json", "info", `none at or above ${cwd}: project checks skipped`, "run tarve doctor in your app's folder (or pass its entry: tarve doctor app.tsx)");
  } else {
    add("Project", rust ? "Cargo.toml" : "package.json", "ok", rust ?? join(projectRoot, "package.json"));
    try {
      const metadata = resolveAppMetadata(entry);
      if (metadata.icon) appIconImages(metadata.icon);
      add("Project", "app metadata", "ok", `${metadata.name}${metadata.version ? ` ${metadata.version}` : ""}${metadata.appId ? ` (${metadata.appId})` : ""}`);
      if (!metadata.version) add("Project", "version", "warn", "no version: tarve package (deb, rpm, msix, setup) and updates need one", 'add "version" to package.json (with a "tarve" field) or pass --version');
      else if (!isValidVersion(metadata.version)) add("Project", "version", "error", `${metadata.version} is not a version updates can compare`, "use a semantic version such as 1.2.3 or 1.2.3-beta.1");
      if (!metadata.appId) add("Project", "app id", "info", "no appId: Windows notifications, media controls and the Linux window class use the executable name", rust ? 'set appId = "Company.App" under [package.metadata.tarve] in Cargo.toml' : 'set "tarve": { "appId": "Company.App" }');
    } catch (error) {
      add("Project", "app metadata", "error", message(error), `fix ${settings} (name, icon, appId)`);
    }
    const reads: [string, () => unknown][] = rust
      ? [
        ["associations", () => resolveAppAssociations(entry)],
        ["tarve crate", () => add("Project", "tarve crate", "ok", rustFeatures(rustPackage(rust), undefined).report)],
        ["dependencies", () => rustDependencies(rust, add)],
      ]
      : [["associations", () => resolveAppAssociations(entry)], ["Android config", () => androidConfig(entry)]];
    for (const [name, read] of reads) {
      try { read(); } catch (error) { add("Project", name, "error", message(error), name === "dependencies" ? "fix what Cargo reports (cargo metadata)" : `fix ${settings}`); }
    }
  }
  if (projectRoot && !rust) {
    const { plugins, problems } = discoverPlugins({ root: projectRoot });
    for (const problem of problems) add("Project", `plugin ${problem.package}`, "error", problem.message, "update or remove the plugin");
    if (plugins.length) add("Project", "plugins", "ok", plugins.map(plugin => `${plugin.name}@${plugin.version}`).join(", "));
    const tsconfig = join(projectRoot, "tsconfig.json");
    if (existsSync(tsconfig)) {
      const text = readFileSync(tsconfig, "utf8").replace(/\/\*[^]*?\*\/|(^|[^:"])\/\/.*$/gm, "$1").replace(/,(\s*[}\]])/g, "$1");
      let compiler: { jsxImportSource?: unknown; jsx?: unknown } | undefined;
      try { compiler = (JSON.parse(text) as { compilerOptions?: typeof compiler }).compilerOptions; } catch {
        add("Project", "tsconfig.json", "info", "could not parse it (it may extend another file): JSX settings not checked");
      }
      if (compiler && compiler.jsxImportSource !== "@tarve/core") {
        add("Project", "tsconfig.json", "warn", `jsxImportSource is ${compiler.jsxImportSource === undefined ? "not set" : JSON.stringify(compiler.jsxImportSource)}: TSX would not compile to Tarve nodes`, 'set "jsx": "react-jsx", "jsxImportSource": "@tarve/core" in compilerOptions');
      } else if (compiler) {
        add("Project", "tsconfig.json", "ok", "jsxImportSource @tarve/core");
      }
    }
    const core = join(projectRoot, "node_modules", "@tarve", "core", "package.json");
    if (existsSync(core)) {
      const coreVersion = (JSON.parse(readFileSync(core, "utf8")) as { version?: string }).version;
      for (const sibling of ["svelte", "router", "react-icons", "test", "mcp", "headless"]) {
        const path = join(projectRoot, "node_modules", "@tarve", sibling, "package.json");
        if (!existsSync(path)) continue;
        const siblingVersion = (JSON.parse(readFileSync(path, "utf8")) as { version?: string }).version;
        if (siblingVersion !== coreVersion) add("Project", `@tarve/${sibling}`, "warn", `${siblingVersion} beside @tarve/core ${coreVersion}`, `install the same version: bun add @tarve/${sibling}@${coreVersion}`);
      }
    }
  }
  if (projectRoot) {
    // ---- signing ----------------------------------------------------------------------------
    // The passwordEnv value is never printed: a password put there by mistake would show.
    const failure: DoctorStatus = buildsWindows ? "error" : "info";
    const onlyWindows = buildsWindows ? "" : " (only for Windows packages: tarve doctor --target windows-x64 checks them)";
    try {
      const sign = windowsSignConfig(entry);
      if (!sign) {
        add("Signing", "Windows", "info", "not configured: Windows executables, MSIX and installers ship unsigned (SmartScreen warns)", rust ? 'set windows = { sign = { certificate = "cert.pfx", passwordEnv = "CODESIGN_PASSWORD" } } under [package.metadata.tarve] in Cargo.toml' : 'set "tarve": { "windows": { "sign": { "certificate": "cert.pfx", "passwordEnv": "CODESIGN_PASSWORD" } } }');
      } else {
        const problems: string[] = [];
        if (!existsSync(sign.certificate)) problems.push(`certificate ${sign.certificate} not found`);
        if (sign.passwordEnv !== undefined && env[sign.passwordEnv] === undefined) problems.push("the variable passwordEnv names is not set");
        const tool = findSignTool(sign.tool, env);
        const chosen = chosenSignTool(sign.tool, env);
        if (!tool) problems.push(chosen ? `signing tool ${chosen} not found` : "no signtool (Windows SDK) or osslsigncode found");
        if (problems.length) add("Signing", "Windows", failure, problems.join("; ") + onlyWindows, "fix tarve.windows.sign, set the password variable in this shell, or install signtool/osslsigncode");
        else add("Signing", "Windows", "ok", `${basename(sign.certificate)} with ${basename(tool!)}${sign.passwordEnv ? " (password from the passwordEnv variable)" : ""}${sign.timestampUrl ? "" : "; no timestampUrl: signatures expire with the certificate"}`);
      }
    } catch (error) {
      add("Signing", "Windows", failure, message(error) + onlyWindows, rust ? "fix windows.sign in Cargo.toml [package.metadata.tarve]" : "fix package.json tarve.windows.sign");
    }
  }
  const keyFile = join(projectRoot ?? cwd, "tarve-update.key");
  const key = env.TARVE_UPDATE_PRIVATE_KEY ?? (existsSync(keyFile) ? keyFile : undefined);
  if (key === undefined) {
    add("Signing", "update key", "info", "none (TARVE_UPDATE_PRIVATE_KEY or ./tarve-update.key): needed by tarve release and tarve pack", "tarve keygen");
  } else {
    try {
      privateKeyObject(loadUpdatePrivateKey(key));
      add("Signing", "update key", "ok", env.TARVE_UPDATE_PRIVATE_KEY !== undefined ? "from TARVE_UPDATE_PRIVATE_KEY" : keyFile);
    } catch (error) {
      add("Signing", "update key", "error", message(error), "tarve keygen writes a valid one");
    }
    if (env.TARVE_UPDATE_PRIVATE_KEY === undefined && projectRoot) {
      const ignored = exec("git", ["-C", projectRoot, "check-ignore", "-q", keyFile]);
      if (ignored && ignored.status === 1) add("Signing", "update key", "warn", "tarve-update.key is not ignored by git: committing it lets anyone sign updates for your app", "add tarve-update.key to .gitignore");
    }
  }
  return checks;
}

/** 3 with an error, 2 with a warning, else 0 (1 is a failed command, as for every tarve command). */
export function doctorExitCode(checks: readonly DoctorCheck[]): number {
  return checks.some(check => check.status === "error") ? 3 : checks.some(check => check.status === "warn") ? 2 : 0;
}

const LABEL: Record<DoctorStatus, string> = { ok: "[ok]   ", info: "[info] ", warn: "[warn] ", error: "[error]" };

/** The report `tarve doctor` prints. */
export function formatDoctor(checks: readonly DoctorCheck[]): string {
  const lines: string[] = [];
  let area = "";
  const width = Math.max(...checks.map(check => check.name.length));
  for (const check of checks) {
    if (check.area !== area) {
      area = check.area;
      lines.push("", area);
    }
    lines.push(`  ${LABEL[check.status]} ${check.name.padEnd(width)}  ${check.detail}`);
    if (check.fix && check.status !== "ok") lines.push(`  ${" ".repeat(7)} ${" ".repeat(width)}  fix: ${check.fix}`);
  }
  const errors = checks.filter(check => check.status === "error").length;
  const warnings = checks.filter(check => check.status === "warn").length;
  lines.push("", errors || warnings ? `${errors} error${errors === 1 ? "" : "s"}, ${warnings} warning${warnings === 1 ? "" : "s"}` : "No problems found.");
  return lines.join("\n").replace(/^\n/, "");
}
