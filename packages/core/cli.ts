#!/usr/bin/env node
import { spawn } from "node:child_process";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { resolveAppMetadata, runtimeMetadata } from "./package-metadata";
import { build, runtimeExecutable, smolExecArgv } from "./build";
import { bunDevRebuilds, devNode, nodeExecutable, runNode } from "./node-dev";
import { restartOnChange, runRelaunched, superviseStop } from "./supervise";
import { selectRuntime } from "./runtime-select";
import { frameworkPreloads, mainThreadPreloads } from "./framework-plugins";
import { generateUpdateKeys, release } from "./updates-build";
import { BUILD_TARGETS, hostBuildTarget, isBuildTarget, isMacTarget, targetConfig, type BuildTarget } from "./targets";
import { ANDROID_TARGETS, isAndroidTarget } from "./android-build";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { runtimeHost } from "./src/host";
import { prepareSnapshotOutputs, snapshotEnvironment } from "./snapshot-command";
import { isRustApp, rustManifestPath } from "./rust-app";

const COMMANDS = ["run", "dev", "build", "snapshot"] as const;
const KEY_FILE = "tarve-update.key";
/** Flags of JavaScript apps' builds and runs, which a Rust app's Cargo build has no use for. */
const JAVASCRIPT_FLAGS = ["runtime", "node", "compile-jsx", "smol", "trim", "aot", "packs", "target-executable", "inspect", "macos-minimum-version"];
/** Build flags, which `tarve run|dev` of a Rust app has no use for (its debug build is Cargo's). */
const RUST_BUILD_FLAGS = ["outfile", "name", "version", "icon", "app-id", "description", "publisher", "copyright", "target"];

function usage(target?: BuildTarget): string {
  const output = `dist/App${target ? targetConfig(target).executableSuffix : ""}`;
  return [
    "Usage: tarve <run|dev|build> <app.tsx> [options]",
    "       tarve <run|dev> <app.tsx> [options] -- [the app's arguments]",
    "       tarve snapshot <app.tsx> [--outfile app.png] [--script \"click:Save;key:Enter\"] [--tree tree.json] [--keep]",
    "       tarve skill [--outfile .claude/skills/tarve/SKILL.md]",
    "       tarve keygen",
    "       tarve pack <app.tsx> --version 1.2.1 [--runtime bun|node|txiki] [--target ...]",
    "       tarve release --version 1.2.0 --artifact win32-x64=dist/App.exe [--delta-from win32-x64=old/App.exe] [--pack dist/App.tarve] [...]",
    "       tarve package <dist/App | dist/App.app | app.tsx> --format deb|rpm|tar|zip|msix|app-zip|setup [options]",
    "       tarve doctor [app.tsx | Rust crate] [--target windows-x64,linux-x64,android]",
    "       tarve <run|dev|build|package> <Rust crate dir | Cargo.toml> [options]   (a crate depending on rust/tarve)",
    "",
    "  run      run the app; what follows -- goes to the app (its process.argv), not to tarve",
    "  dev      run with hot reload into the same window (macOS: an edit restarts the app; --inspect: open the visual",
    "           inspector window; -- as run);",
    "           --target android*: install a dev APK once, then push the rebundled JS on every save and restart the app",
    "  build    compile a standalone executable (a .app bundle for darwin-* targets)",
    "           a Rust crate: cargo build with its release profile (TARVE_NATIVE_PROFILE=release-dev: the thin-LTO one),",
    "           one executable with the native runtime linked in; on Windows a GUI program with the app's icon and version;",
    "           its metadata: Cargo.toml [package] and [package.metadata.tarve] (the keys of package.json \"tarve\")",
    "           run, dev of a Rust crate: Cargo's debug build; dev rebuilds on a save of what Cargo lists as its inputs",
    "           and restarts the app (a failed build leaves the running app as it is); --target android*: the build",
    "           installed on the device and its log followed (run: until the app ends; dev: reinstalled on each save)",
    "  snapshot run the app, play --script once the first frame is drawn, save the last frame as a PNG",
    "           (default: <app>.png here), write the node tree as JSON with --tree, then close (--keep: stay open)",
    "           script steps: click:<text> hover:<text> move:<x>,<y> down up wheel:<px> type:<text> key:<name> wait:<ms> capture:<path>",
    "  skill    print the coding-agent skill (SKILL.md) for Tarve, or write it to --outfile",
    `  keygen   create an update signing key pair (writes ${KEY_FILE}, prints the public key)`,
    "  pack     build a signed, encrypted app pack (.tarve): the app's code and files, without the runtime",
    "  release  copy built executables and packs to --out and write the signed latest.json",
    "  package  wrap a built executable (or build app.tsx first) into a .deb, .rpm, .tar.gz, portable .zip, MSIX, zipped .app or Windows installer (setup)",
    "  doctor   check toolchains, the native library, Android SDK/NDK, signing and the project's configuration;",
    "           --target: what this machine builds (default: the host's target); exit code 0 when fine,",
    "           2 with warnings, 3 with errors (1: doctor itself failed, e.g. a bad argument)",
    "",
    "Options:",
    "  --runtime bun|node|txiki        defaults to the runtime that launched tarve; txiki: build only",
    "                                  android: quickjs (default, = txiki) or bun (the app as a Bun executable; build with Bun)",
    "  --node path/to/node             run, dev, snapshot (--runtime node): the Node.js executable (default: node on PATH);",
    "                                  tarve run records the one it used for a scheduler to start the app again",
    `  --target ${BUILD_TARGETS.join("|")}  build: target OS (cross-compiles)`,
    `  --target ${ANDROID_TARGETS.join("|")}  build: an APK or AAB (app.tsx on QuickJS-ng, a Go main package directory, or a Rust`,
    "                                  crate: its binary linked with the runtime as the APK's one native library)",
    "  --format apk|aab                build (android): installable APK (default) or App Bundle for Google Play (.aab outfile picks aab)",
    "  --permission CAMERA             build (android): repeatable manifest permission, beside package.json tarve.android.permissions",
    "  --keystore release.jks          build (android): signing keystore (default: the debug keystore)",
    "  --device <serial>               dev, run (android): the adb device (default: ANDROID_SERIAL, then the only one)",
    "  --bundletool path.jar           build (android aab): bundletool jar (default: TARVE_BUNDLETOOL, then downloaded once)",
    `  --outfile ${output}              build, pack: output path`,
    "  --compile-jsx                   build: compile JSX into reusable templates (needs typescript 7)",
    "  --smol                          smaller JS heap, collected more often (bun, node)",
    "  --no-trim                       build (bun): keep Bun's whole runtime; by default its command line is left out (--trim),",
    "                                  when Bun supports it and the app cannot call Bun.build(); --no-trim also for BUN_INSPECT in a project directory",
    "  --aot                           build (bun, experimental): compile the app to machine code; with --trim also drops the JIT",
    "  --native-features auto|all|core|<list> build: native subsystems (vello-gpu, syntax, markdown, net, media, scene3d); auto = what the app uses, core = none; images and svg (image decoders, SVG renderer) stay in unless auto finds no use",
    "                                  a Rust crate (build, run, dev): syntax, markdown, net, media, scene3d on top of its Cargo.toml's tarve features (images and svg link as it uses them)",
    "  --name App, --version 1.0.0     app metadata (executable, window, app identity)",
    "  --icon icon.png                 app icon: .png (square, 256 px+) or .ico",
    "  --app-id Acme.App               Windows AppUserModelID / Linux app id",
    "  --description, --publisher, --copyright  build: executable details",
    "                                  each defaults to the \"tarve\" field of package.json",
    "  --macos-minimum-version 12.0    build, package (darwin-*): LSMinimumSystemVersion (default: package.json tarve.macos, then 11.0)",
    "  --target-executable path        build (node): target OS Node binary for offline cross-builds",
    "  --packs                         build: the executable also runs app packs (tarve pack) newer than the app it embeds",
    "  --artifact platform=path        release: repeatable, platform is <os>-<arch> (win32-x64, linux-x64, darwin-arm64=dist/App.app)",
    "  --delta-from platform=path      release: repeatable, an earlier build users have installed; apps download a binary diff",
    "                                  from it instead of the whole executable (not for darwin-*)",
    "  --pack dist/App.tarve           release: repeatable app pack; executables built with --packs download it instead",
    `  --key ${KEY_FILE}          release, pack, build --packs: private key file or base64 (default: TARVE_UPDATE_PRIVATE_KEY, then ./${KEY_FILE})`,
    "  --public-key base64             release: verify the signed manifest before writing it",
    "  --out dist/updates              release: output directory; keygen: where the key goes",
    "  --base-url https://host/path/   release: artifact URL prefix (default: relative to latest.json)",
    "  --notes text                    release: release notes",
    "  --format deb,rpm,tar,zip,msix,app-zip,setup package: comma separated (default: deb,tar for Linux, zip for Windows, app-zip for macOS); --out: output directory",
    "                                  setup: a Windows installer that is a Tarve app (wizard, Apps & features entry, shortcuts; package.json tarve.installer)",
    "                                  a Rust crate's (it needs [package.metadata.tarve.installer], which puts the installer in every tarve build)",
    "                                  is the app's executable copied as <App>-Setup-<version>-win32-x64.exe: under its own name it runs as",
    "                                  the app; the other formats and the update artifact are that executable",
    "  --categories Utility;Office     package: freedesktop menu categories (deb, rpm, tar)",
    "  --depends \"libasound2t64 | libasound2\"  package (deb): repeatable Depends relation, beside package.json tarve.linux.depends",
    "  --requires alsa-lib             package (rpm): repeatable Requires, beside package.json tarve.linux.requires",
    "  --certificate cert.pfx          package, release (Windows): Authenticode-sign the executable, MSIX and installer, and release's",
    "                                  Windows artifacts (default: package.json tarve.windows.sign); --password-env NAME: the variable",
    "                                  holding its password (passed on stdin, never on a command line); --timestamp-url URL",
    "  --entry src/app.tsx             package (a built executable): the app whose package.json \"tarve\" fields apply (a Rust app: its Cargo.toml)",
    "  --protocol myapp                package, build (android): repeatable deep-link scheme (myapp://…), beside package.json tarve.protocols",
    "  --file-type ext=Name            package: repeatable file association, beside package.json tarve.fileTypes",
    "  --sign \"signtool sign … {file}\"  release: Authenticode command per Windows artifact, before hashing",
    "                                  (default: TARVE_SIGN_COMMAND)",
    "  --sign \"Developer ID Application: …\"  release (darwin-* .app artifacts only, on macOS): codesign identity",
    "                                  (default: TARVE_MACOS_SIGN_IDENTITY; --entitlements file.plist or TARVE_MACOS_ENTITLEMENTS)",
    "  --notarize                      release (macOS): notarytool submit --wait + stapler; --notary-profile name or TARVE_NOTARY_PROFILE,",
    "                                  else APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD",
  ].join("\n");
}

/** Run a child process with inherited stdio and resolve with its exit code. */
function forward(command: string, args: string[], env: NodeJS.ProcessEnv = process.env): Promise<number> {
  return new Promise((resolveCode, reject) => {
    const child = spawn(command, args, { stdio: "inherit", env });
    const unsupervise = superviseStop(child);
    child.once("error", error => {
      unsupervise();
      reject((error as NodeJS.ErrnoException).code === "ENOENT"
        ? new Error(command === "bun"
          ? "Bun was not found. Install Bun, or run with Node.js 26.10+ and --runtime node."
          : `${command} was not found. Install it or choose the other runtime with --runtime.`)
        : error);
    });
    child.once("exit", (code, signal) => {
      unsupervise();
      resolveCode(code ?? (signal ? 1 : 0));
    });
  });
}

/** `--runtime` for Android: QuickJS-ng (default; also `txiki`, the same engine) or Bun. Node.js has no Android build. */
function androidRuntime(runtime: string | undefined): "quickjs" | "bun" {
  if (runtime === undefined || runtime === "txiki" || runtime === "quickjs") return "quickjs";
  if (runtime === "bun") return "bun";
  throw new Error(`--runtime ${runtime} cannot run on Android: use bun, or txiki/quickjs (the default). Node.js publishes no Android build.`);
}

async function main(): Promise<number> {
  const { values, positionals: words, tokens } = parseArgs({
    args: process.argv.slice(2),
    allowPositionals: true,
    allowNegative: true,
    tokens: true,
    options: {
      outfile: { type: "string" }, name: { type: "string" }, version: { type: "string" },
      icon: { type: "string" }, "app-id": { type: "string" }, description: { type: "string" },
      publisher: { type: "string" }, copyright: { type: "string" }, "macos-minimum-version": { type: "string" },
      target: { type: "string" }, runtime: { type: "string" }, node: { type: "string" }, "compile-jsx": { type: "boolean" }, smol: { type: "boolean" }, trim: { type: "boolean" }, aot: { type: "boolean" },
      "native-features": { type: "string" },
      "target-executable": { type: "string" }, keystore: { type: "string" },
      permission: { type: "string", multiple: true }, format: { type: "string" }, bundletool: { type: "string" },
      artifact: { type: "string", multiple: true }, key: { type: "string" }, "public-key": { type: "string" },
      out: { type: "string" }, "base-url": { type: "string" }, notes: { type: "string" }, sign: { type: "string" },
      notarize: { type: "boolean" }, "notary-profile": { type: "string" }, entitlements: { type: "string" },
      categories: { type: "string" }, entry: { type: "string" }, protocol: { type: "string", multiple: true }, "file-type": { type: "string", multiple: true },
      inspect: { type: "boolean" }, packs: { type: "boolean" }, pack: { type: "string", multiple: true }, device: { type: "string" },
      script: { type: "string" }, tree: { type: "string" }, keep: { type: "boolean" },
      "delta-from": { type: "string", multiple: true }, depends: { type: "string", multiple: true }, requires: { type: "string", multiple: true },
      certificate: { type: "string" }, "password-env": { type: "string" }, "timestamp-url": { type: "string" },
      help: { type: "boolean", short: "h" },
    },
  });
  const args = process.argv.slice(2);
  // tarve run|dev <app> [options] -- <the app's arguments>
  const end = tokens.find(token => token.kind === "option-terminator")?.index;
  const appArgs = end !== undefined && (words[0] === "run" || words[0] === "dev") ? args.slice(end + 1) : [];
  const positionals = words.slice(0, words.length - appArgs.length);
  const [command, entrypoint] = positionals;
  if (values.help || positionals.length === 0) {
    console.log(usage(values.target && isBuildTarget(values.target) ? values.target : hostBuildTarget()));
    return 0;
  }
  if (command === "keygen") return keygen(values.out);
  if (command === "skill") return skill(values.outfile);
  if (command === "doctor") {
    if (positionals.length > 2) throw new Error("Expected: tarve doctor [app.tsx] [--target windows-x64,linux-x64,android]");
    const { doctor, doctorExitCode, formatDoctor } = await import("./doctor");
    const targets = values.target?.split(",").map(target => target.trim()).filter(Boolean);
    const checks = doctor({ entry: entrypoint, ...(targets ? { targets } : {}) });
    console.log(formatDoctor(checks));
    return doctorExitCode(checks);
  }
  if (command === "release") {
    if (!values.version) throw new Error("tarve release needs --version.");
    const privateKey = updateKey(values.key, "tarve release");
    const artifacts = values.artifact ?? [];
      // --sign is the Authenticode command for Windows artifacts; with only macOS artifacts it is the codesign identity.
      const macOnly = artifacts.some(pair => pair.startsWith("darwin-")) && !artifacts.some(pair => pair.startsWith("win32-"));
      const { macSignOptions } = await import("./macos-sign");
    const macSign = artifacts.some(pair => pair.startsWith("darwin-"))
      ? macSignOptions({ identity: macOnly ? values.sign : undefined, entitlements: values.entitlements, notarize: values.notarize, notaryProfile: values["notary-profile"] })
      : undefined;
    // Without a --sign command, Windows artifacts are signed as tarve package signs them: package.json
    // tarve.windows.sign of this project (or the artifact's), or the --certificate flags.
    const { windowsSignConfig } = await import("./windows-sign");
    const signFlags = { certificate: values.certificate, passwordEnv: values["password-env"], timestampUrl: values["timestamp-url"] };
    const windowsSign = windowsSignConfig(process.cwd(), signFlags);
    console.log(release({
      version: values.version, artifacts, packs: values.pack, privateKey, publicKey: values["public-key"],
      outDir: values.out, baseUrl: values["base-url"], name: values.name, notes: values.notes,
      sign: values.sign ?? process.env.TARVE_SIGN_COMMAND, macSign, deltas: values["delta-from"],
      ...(windowsSign ? { windowsSign } : {}),
    }));
    return 0;
  }
  if (command === "package") return packageCommand(entrypoint, positionals.length, values);
  if (command === "pack") {
    if (!entrypoint || positionals.length !== 2) throw new Error("Expected: tarve pack <app.tsx> --version 1.2.1. Use --help for options.");
    if (values.target !== undefined && !isBuildTarget(values.target)) throw new Error(`Unsupported pack target: ${values.target}. Expected ${BUILD_TARGETS.join(", ")}.`);
    const { buildPack } = await import("./pack-build");
    console.log(await buildPack({
      entrypoint, outfile: values.outfile, name: values.name, version: values.version, appId: values["app-id"],
      description: values.description, publisher: values.publisher, copyright: values.copyright, icon: values.icon,
      target: values.target as BuildTarget | undefined,
      runtime: values.runtime === "txiki" ? "txiki" : selectRuntime(values.runtime),
      compileJsx: values["compile-jsx"], nativeFeatures: values["native-features"],
      updateKey: updateKey(values.key, "tarve pack"),
    }));
    return 0;
  }
  if (!COMMANDS.includes(command as typeof COMMANDS[number]) || !entrypoint || positionals.length !== 2) {
    throw new Error("Expected: tarve <run|dev|build|snapshot> <app.tsx>, or tarve <run|dev|build> <Rust crate>. Use --help for options.");
  }
  // A Rust app builds and runs with Cargo alone: no JavaScript runtime is chosen or handed over to.
  if (isRustApp(entrypoint)) return rustCommand(command, entrypoint, values, appArgs);
  if (values.target !== undefined && isAndroidTarget(values.target)) {
    if (command === "run" || command === "snapshot") throw new Error("Android targets are supported by tarve build and tarve dev.");
    if (appArgs.length) throw new Error("tarve dev --target android passes no arguments to the app: drop what follows --.");
    // Bun or Node.js only bundles: on the device the app runs on the runtime's QuickJS-ng (or as Go).
    const android = {
      entrypoint, outfile: values.outfile, name: values.name, version: values.version,
      icon: values.icon, appId: values["app-id"], description: values.description,
      publisher: values.publisher, copyright: values.copyright,
      target: values.target, compileJsx: values["compile-jsx"], keystore: values.keystore,
      format: values.format as "apk" | "aab" | undefined, permissions: values.permission, bundletool: values.bundletool,
      runtime: androidRuntime(values.runtime), protocols: values.protocol,
    };
    if (command === "dev") {
      if (android.runtime !== "quickjs") throw new Error("tarve dev --target android runs on QuickJS-ng: drop --runtime bun.");
      return (await import("./android-dev")).devAndroid({ ...android, device: values.device });
    }
    const { buildAndroid } = await import("./android-build");
    console.log(await buildAndroid(android));
    return 0;
  }
  if (values.target !== undefined && !isBuildTarget(values.target)) {
    throw new Error(`Unsupported target: ${values.target}. Expected ${[...BUILD_TARGETS, ...ANDROID_TARGETS].join(", ")}.`);
  }
  // txiki.js only runs compiled executables: there is no `tarve run|dev` on it.
  const txiki = values.runtime === "txiki";
  if (txiki && command !== "build") throw new Error("--runtime txiki is only supported by tarve build.");
  const runtime = txiki ? "txiki" : selectRuntime(values.runtime);
  // Bun apps need Bun: when bunx or `bun run` started this CLI under Node, hand over to Bun.
  if (runtime === "bun" && runtimeHost().kind !== "bun") {
    const own = end === undefined ? args.length : end;
    return forward("bun", [process.argv[1]!, ...args.slice(0, own), "--runtime", "bun", ...args.slice(own)]);
  }
  if (command === "build") {
    console.log(await build({
      entrypoint, outfile: values.outfile, name: values.name, version: values.version,
      icon: values.icon, appId: values["app-id"], description: values.description,
      publisher: values.publisher, copyright: values.copyright,
      target: values.target as BuildTarget | undefined,
      runtime,
      compileJsx: values["compile-jsx"],
      smol: values.smol,
      trim: values.trim,
      aot: values.aot,
      targetExecutable: values["target-executable"],
      nativeFeatures: values["native-features"],
      macos: { minimumSystemVersion: values["macos-minimum-version"] },
      updateKey: values.packs ? updateKey(values.key, "tarve build --packs") : undefined,
    }));
    return 0;
  }
  // The app reads its name, id and icon from here (a built executable has them baked in).
  const metadata = resolveAppMetadata(entrypoint, { name: values.name, icon: values.icon, appId: values["app-id"] });
  process.env.TARVE_APP_METADATA = runtimeMetadata(metadata, metadata.icon);
  const node = runtime === "node" ? nodeExecutable(values.node === undefined ? undefined : resolve(values.node)) : undefined;
  if (command !== "snapshot") process.env.TARVE_RUN_COMMAND = runCommand(entrypoint, tokens, end, node);
  // The app opens its inspector window (component tree, picker, render counts, events) from this.
  // Not TARVE_INSPECT: that one is the automation's path for the node tree (app/automation.ts).
  if (values.inspect) process.env.TARVE_INSPECTOR = "1";
  if (command === "snapshot") {
    const snapshot = snapshotEnvironment(entrypoint, { outfile: values.outfile, script: values.script, tree: values.tree, keep: values.keep }, process.env);
    prepareSnapshotOutputs([snapshot.outfile, snapshot.tree]);
    for (const key of Object.keys(process.env)) if (!(key in snapshot.env)) delete process.env[key];
    Object.assign(process.env, snapshot.env);
    const code = runtime === "node"
      ? await runNode(entrypoint, values.smol ? smolExecArgv("node") : [], [], node)
      : await forward(runtimeExecutable, [...(values.smol ? smolExecArgv("bun") : []), ...mainThreadPreloads(), ...frameworkPreloads(resolve(entrypoint)), resolve(entrypoint)], bunRunEnv());
    if (code === 0 && existsSync(snapshot.outfile)) console.log(`snapshot: ${snapshot.outfile}`);
    return code;
  }
  if (runtime === "node") {
    if (command === "dev") return devNode(entrypoint, values.smol ? smolExecArgv("node") : [], appArgs, node);
    return runNode(entrypoint, values.smol ? smolExecArgv("node") : [], appArgs, node);
  }
  const app = resolve(entrypoint);
  const smol = values.smol ? smolExecArgv("bun") : [];
  const env = bunRunEnv();
  const preloads = [...mainThreadPreloads(), ...frameworkPreloads(app)];
  if (command === "dev" && process.platform === "darwin") {
    // The app runs in a Worker (src/main-thread.ts), which --hot cannot reach: an edit of a module
    // it imports restarts it.
    const rebuilds = await bunDevRebuilds(app);
    try {
      return await runRelaunched(env => restartOnChange(dev => spawn(runtimeExecutable, [...smol, ...preloads, app, ...appArgs], { stdio: "inherit", env: { ...env, ...dev } }), rebuilds.changes), { ...env, TARVE_DEV: process.env.TARVE_DEV ?? "1" });
    } finally {
      await rebuilds.dispose();
    }
  }
  return command === "dev"
    ? runRelaunched(env => forward(runtimeExecutable, [...smol, ...preloads, "--hot", app, ...appArgs], env), { ...env, TARVE_DEV: process.env.TARVE_DEV ?? "1" })
    : runRelaunched(env => forward(runtimeExecutable, [...smol, ...preloads, app, ...appArgs], env), env);
}

/**
 * TARVE_RUN_COMMAND for the app process of `tarve run|dev`: how to start the app again once this
 * run has ended, as a system scheduler does: `tarve run` of the same entry and flags by this CLI,
 * from `cwd`, ending in `--`, so arguments put after it go to the app. Under Node.js the app's
 * process runs a temporary bundle that goes with this run, and `node` (this run's Node.js) goes in
 * as --node, so a scheduler's PATH need not have it. The app takes it out of its environment as it
 * reads it, so the processes it starts do not get it.
 */
function runCommand(entrypoint: string, tokens: readonly { kind: string; index: number; name?: string; inlineValue?: boolean }[], end: number | undefined, node: string | undefined): string {
  const left = new Set(tokens.filter(token => token.kind === "positional").map(token => token.index));
  if (node !== undefined) {
    for (const token of tokens) if (token.kind === "option" && token.name === "node") left.add(token.index).add(token.inlineValue ? -1 : token.index + 1);
  }
  const flags = process.argv.slice(2, end === undefined ? undefined : 2 + end).filter((_, index) => !left.has(index));
  const entry = resolve(entrypoint);
  const nodeFlag = node !== undefined && isAbsolute(node) ? [`--node=${node}`] : [];
  return JSON.stringify({ command: [runtimeExecutable, resolve(process.argv[1]!), "run", entry, ...flags, ...nodeFlag, "--"], cwd: process.cwd(), entry });
}

/**
 * Bun's runtime transpiler cache has handed back modules as they were before an edit (seen on
 * Windows, e.g. framework sources reached through a linked package): the app ran stale code. Off
 * for tarve run, dev and snapshot unless set; a build bundles from source and is not affected.
 */
function bunRunEnv(): NodeJS.ProcessEnv {
  return { ...process.env, BUN_RUNTIME_TRANSPILER_CACHE_PATH: process.env.BUN_RUNTIME_TRANSPILER_CACHE_PATH ?? "0" };
}

/** `tarve skill`: SKILL.md sits beside this file in the source tree and in dist/npm (scripts/package.ts). */
function skill(outfile: string | undefined): number {
  const text = readFileSync(join(import.meta.dirname, "SKILL.md"), "utf8");
  if (outfile === undefined) {
    process.stdout.write(text);
    return 0;
  }
  const path = resolve(outfile);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, text);
  console.log(`skill: ${path}`);
  return 0;
}

try {
  process.exitCode = await main();
} catch (error) {
  console.error(`error: ${error instanceof Error ? error.message : String(error)}`);
  process.exitCode = 1;
}
type CliValues = Readonly<Record<string, string | boolean | string[] | undefined>>;

/** `tarve build|run|dev <crate>`: a Rust app, built by Cargo into one executable (rust-build.ts). */
async function rustCommand(command: string, entrypoint: string, values: CliValues, appArgs: string[]): Promise<number> {
  const string = (key: string) => typeof values[key] === "string" ? values[key] as string : undefined;
  const target = string("target");
  if (command === "snapshot") throw new Error("tarve snapshot runs JavaScript apps: run a Rust app with TARVE_SCRIPT, TARVE_SNAPSHOT and TARVE_INSPECT set instead (or --tarve-script, --tarve-snapshot, --tarve-inspect after --).");
  const android = target !== undefined && isAndroidTarget(target);
  // On Android run and dev build and install an APK: the build flags are theirs too.
  const unused = [...JAVASCRIPT_FLAGS, ...command === "build" || android ? [] : RUST_BUILD_FLAGS].filter(flag => values[flag] !== undefined);
  if (unused.length) throw new Error(`${unused.map(flag => `--${flag}`).join(", ")}: not used by tarve ${command} of a Rust app.`);
  if (android) {
    if (appArgs.length) throw new Error(`tarve ${command} --target android passes no arguments to the app: drop what follows --.`);
    const { buildRustAndroid, runRustAndroid } = await import("./rust-android");
    const list = (key: string) => Array.isArray(values[key]) ? values[key] as string[] : undefined;
    const options = {
      entrypoint, outfile: string("outfile"), target, nativeFeatures: string("native-features"),
      name: string("name"), version: string("version"), icon: string("icon"), appId: string("app-id"),
      description: string("description"), publisher: string("publisher"), copyright: string("copyright"),
      keystore: string("keystore"), format: string("format") as "apk" | "aab" | undefined, permissions: list("permission"),
      bundletool: string("bundletool"), protocols: list("protocol"),
    };
    if (command === "build") {
      console.log(await buildRustAndroid(options));
      return 0;
    }
    return runRustAndroid({ ...options, device: string("device"), watch: command === "dev" });
  }
  const rust = await import("./rust-build");
  if (command === "build") {
    console.log(await rust.buildRust({
      entrypoint, outfile: string("outfile"), target, nativeFeatures: string("native-features"),
      name: string("name"), version: string("version"), icon: string("icon"), appId: string("app-id"),
      description: string("description"), publisher: string("publisher"), copyright: string("copyright"),
    }));
    return 0;
  }
  // The app's name, id, version and icon, as a JavaScript app run by tarve gets them (rust/tarve's build.rs reads them as cargo builds the app).
  const metadata = resolveAppMetadata(entrypoint);
  process.env.TARVE_APP_METADATA = runtimeMetadata(metadata, metadata.icon);
  const options = { entrypoint, args: appArgs, nativeFeatures: string("native-features") };
  return command === "dev" ? rust.devRust(options) : rust.runRust(options);
}

/** `tarve package <executable | app.tsx | Rust crate>`: builds first when given source (one build per target OS), then packages. */
async function packageCommand(input: string | undefined, count: number, values: CliValues): Promise<number> {
  if (!input || count !== 2) throw new Error("Expected: tarve package <dist/App | dist/App.app | app.tsx | Rust crate> --format deb|rpm|tar|zip|msix|app-zip|setup. Use --help for options.");
  const { packageApp, packageFormatPlatform, parsePackageFormats } = await import("./package-installer");
  const { parseFileTypeFlag } = await import("./associations-config");
  const list = (key: string) => Array.isArray(values[key]) ? values[key] as string[] : [];
  const string = (key: string) => typeof values[key] === "string" ? values[key] as string : undefined;
  // --trim true, --no-trim false, neither undefined (the default).
  const trim = typeof values.trim === "boolean" ? values.trim : undefined;
  const formats = parsePackageFormats(string("format"));
  const metadata = {
    name: string("name"), version: string("version"), description: string("description"), publisher: string("publisher"),
    copyright: string("copyright"), icon: string("icon"), appId: string("app-id"),
  };
  const source = /\.[cm]?[jt]sx?$/i.test(input);
  // A Rust app's executable carries its runtime: nothing goes beside it (a Go app's does).
  const rust = source ? undefined : rustManifestPath(input);
  // The installer (--format setup) is itself a Tarve app, built like the app: on Bun when Bun runs
  // tarve. A Rust app's is the app itself, rebuilt with the tarve crate's installer feature.
  const runtime = string("runtime") === "txiki" ? "txiki" : selectRuntime(string("runtime"));
  const entry = string("entry");
  const rustSetup = !source && (rust ?? (entry === undefined ? undefined : rustManifestPath(entry))) !== undefined;
  if (runtime === "bun" && runtimeHost().kind !== "bun" && (source || (formats?.includes("setup") && !rustSetup))) {
    return forward("bun", [process.argv[1]!, ...process.argv.slice(2), "--runtime", "bun"]);
  }
  const print = (artifact: { format: string; path: string; note?: string }) => {
    console.log(`${artifact.format}: ${artifact.path}`);
    if (artifact.note) console.log(`  ${artifact.note}`);
  };
  const emit = async (executable: string, targetFormats: typeof formats) => {
    const entrypoint = source ? input : rust ?? string("entry");
    const signFlags = { certificate: string("certificate"), passwordEnv: string("password-env"), timestampUrl: string("timestamp-url") };
    const { windowsSignConfig } = await import("./windows-sign");
    const common = {
      executable, outDir: string("out"), ...metadata,
      entrypoint, categories: string("categories"),
      protocols: list("protocol"), fileTypes: list("file-type").map(parseFileTypeFlag),
      depends: list("depends"), requires: list("requires"),
      ...(Object.values(signFlags).some(value => value !== undefined) ? { sign: windowsSignConfig(entrypoint ?? executable, signFlags) } : {}),
    };
    const plain = targetFormats?.filter(format => format !== "setup");
    const packagePlain = () => {
      if (plain === undefined || plain.length) for (const artifact of packageApp({ ...common, format: plain })) print(artifact);
    };
    // A Rust app's setup builds the executable the other formats then pack (setup-build.ts packageRustSetup).
    if (!rustSetup) packagePlain();
    if (targetFormats?.includes("setup")) {
      const { packageSetup } = await import("./setup-build");
      print(await packageSetup({
        ...common, runtime: rustSetup && string("runtime") === undefined ? undefined : runtime, targetExecutable: string("target-executable"), nativeFeatures: string("native-features"),
        // The installer is trimmed by default, as the app above; --no-trim keeps both whole.
        smol: values.smol === true, trim,
      }));
    }
    if (rustSetup) packagePlain();
  };
  if (source || rust) {
    const explicit = string("target");
    if (explicit !== undefined && !isBuildTarget(explicit)) throw new Error(`Unsupported target: ${explicit}. Expected ${BUILD_TARGETS.join(", ")}.`);
    const host = hostBuildTarget();
    const wanted = formats ?? (host === "windows-x64" ? ["zip" as const] : host && isMacTarget(host) ? ["app-zip" as const] : ["deb" as const, "tar" as const]);
    const byTarget = new Map<BuildTarget, typeof wanted>();
      const macTarget: BuildTarget = host && isMacTarget(host) ? host : "darwin-arm64";
      for (const format of wanted) {
      const platform = packageFormatPlatform(format);
      const target: BuildTarget = explicit ?? (platform === "linux" ? "linux-x64" : platform === "darwin" ? macTarget : "windows-x64");
      byTarget.set(target, [...byTarget.get(target) ?? [], format]);
    }
    for (const [target, targetFormats] of byTarget) {
      const outfile = byTarget.size === 1 ? string("outfile") : undefined;
      // A Rust app with a setup is built once, by the setup, as its own installer.
      const executable = rust && targetFormats.includes("setup")
        ? (await import("./rust-build")).rustOutfile(outfile, resolveAppMetadata(input, metadata), target)
        : rust
        ? await (await import("./rust-build")).buildRust({ entrypoint: input, outfile, ...metadata, target, nativeFeatures: string("native-features") })
        : await build({
          entrypoint: input, outfile, ...metadata, target, runtime,
          compileJsx: values["compile-jsx"] === true, smol: values.smol === true, trim, aot: values.aot === true,
          targetExecutable: string("target-executable"), nativeFeatures: string("native-features"),
          macos: { minimumSystemVersion: string("macos-minimum-version") },
        });
      await emit(executable, targetFormats);
    }
  } else {
    await emit(input, formats);
  }
  return 0;
}

function keygen(outDir = "."): number {
  const path = resolve(outDir, KEY_FILE);
  if (existsSync(path)) throw new Error(`${path} already exists; delete it to replace the key (installed apps reject updates signed with a new one).`);
  const keys = generateUpdateKeys();
  writeFileSync(path, keys.privateKey + "\n", { mode: 0o600 });
  console.log(`private key: ${path} (keep it secret and out of git)`);
  console.log(`public key:  ${keys.publicKey}`);
  return 0;
}
/** The update private key: --key, then TARVE_UPDATE_PRIVATE_KEY, then ./tarve-update.key. */
function updateKey(flag: string | undefined, command: string): string {
  const key = flag ?? process.env.TARVE_UPDATE_PRIVATE_KEY ?? (existsSync(KEY_FILE) ? KEY_FILE : undefined);
  if (!key) throw new Error(`${command} needs --key, TARVE_UPDATE_PRIVATE_KEY or ./${KEY_FILE} (tarve keygen).`);
  return key;
}
