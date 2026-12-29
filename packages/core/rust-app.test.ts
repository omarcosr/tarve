import { afterAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { androidConfig } from "./android-build";
import { resolveAppAssociations } from "./associations-config";
import { resolveDesktopActions } from "./desktop-actions";
import { resolveAppMetadata } from "./package-metadata";
import { cargoMetadata, extraVersions, inputKey, parseDepInfo, rustFeatures, rustInputs, rustManifestPath, type CargoPackage } from "./rust-app";
import { bakedMetadata, buildRust, crossBuildHint, declaresInstaller, rustOutfile, rustSetupBuild, rustTriple, type RustBuildOptions } from "./rust-build";
import type { BuildOptions } from "./build";
import { packageSetup } from "./setup-build";
import type { SetupManifest } from "./setup/manifest";
import { encodePng, pngSize } from "./src/png";
import { windowsSignConfig, type SignRunner } from "./windows-sign";

const root = mkdtempSync(join(tmpdir(), "tarve-rust-app-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const hasCargo = spawnSync("cargo", ["--version"], { stdio: "ignore" }).status === 0;

function write(path: string, text: string | Uint8Array): string {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, text);
  return path;
}

/** A crate depending on a stand-in tarve crate (only its manifest is read). */
function crate(name: string, manifest: string): string {
  const dir = join(root, name);
  write(join(root, "tarve", "Cargo.toml"), '[package]\nname = "tarve"\nversion = "0.1.0"\nedition = "2024"\n[features]\nsyntax = []\nmarkdown = []\nnet = []\nmedia = []\nscene3d = []\n');
  write(join(root, "tarve", "src", "lib.rs"), "");
  write(join(dir, "Cargo.toml"), `${manifest}\n[workspace]\n`);
  write(join(dir, "src", "main.rs"), "fn main() {}\n");
  return dir;
}

const pkg = (features: string[], rename?: string): CargoPackage => ({
  name: "app", version: "1.0.0", manifest_path: "/app/Cargo.toml", targets: [{ name: "app", kind: ["bin"], src_path: "/app/src/main.rs" }],
  dependencies: [{ name: "tarve", rename, kind: null, features }],
});

describe("Rust app entries", () => {
  test("are a Cargo.toml or a directory holding one without a package.json", () => {
    const dir = join(root, "entries");
    write(join(dir, "Cargo.toml"), "");
    write(join(dir, "both", "Cargo.toml"), "");
    write(join(dir, "both", "package.json"), "{}");
    expect(rustManifestPath(dir)).toBe(join(dir, "Cargo.toml"));
    expect(rustManifestPath(join(dir, "Cargo.toml"))).toBe(join(dir, "Cargo.toml"));
    expect(rustManifestPath(join(dir, "both"))).toBeUndefined();
    expect(rustManifestPath(join(dir, "app.tsx"))).toBeUndefined();
    expect(rustManifestPath(join(dir, "dist", "App.exe"))).toBeUndefined();
  });
});

describe("dep-info", () => {
  test("lists every dependency: escaped spaces, drive letters, continued lines; no env-dep comments", () => {
    const text = [
      "C:\\app\\target\\debug\\app.exe: C:\\app\\src\\main.rs C:\\My\\ Folder\\lib.rs \\",
      "  /home/u/src/b.rs",
      "",
      "C:\\app\\src\\main.rs:",
      "# env-dep:CARGO_PKG_NAME=app",
    ].join("\n");
    expect(parseDepInfo(text)).toEqual(["C:\\app\\src\\main.rs", "C:\\My Folder\\lib.rs", "/home/u/src/b.rs"]);
  });
});

describe("native features of a Rust app", () => {
  test("are Cargo.toml's, plus --native-features as cargo --features of the tarve dependency", () => {
    expect(rustFeatures(pkg(["markdown"]), undefined)).toEqual({ features: ["markdown"], args: [], report: "Native features: markdown (Cargo.toml: markdown)" });
    expect(rustFeatures(pkg([]), "auto")).toEqual({ features: [], args: [], report: "Native features: core only" });
    const added = rustFeatures(pkg(["markdown"], "ui"), "net,markdown");
    expect(added.features).toEqual(["markdown", "net"]);
    expect(added.args).toEqual(["--features", "ui/net"]);
    expect(rustFeatures(pkg([]), "all").args).toEqual(["--features", "tarve/syntax,tarve/markdown,tarve/net,tarve/media,tarve/scene3d"]);
    expect(rustFeatures(pkg(["media"]), "core").report).toContain("--native-features core cannot turn off what Cargo.toml turns on (media)");
  });

  test("reject unknown names, vello-gpu and an app without the tarve crate", () => {
    expect(() => rustFeatures(pkg([]), "markdwn")).toThrow("Unknown native feature for a Rust app: markdwn");
    expect(() => rustFeatures(pkg([]), "vello-gpu")).toThrow("turns it on for Linux by itself");
    expect(() => rustFeatures(pkg([]), "net,images")).toThrow("--native-features images: a Rust app links the image decoders and the SVG renderer as it uses them");
    expect(() => rustFeatures(pkg([]), "svg")).toThrow("--native-features svg: a Rust app links");
    expect(() => rustFeatures({ ...pkg([]), dependencies: [] }, undefined)).toThrow("does not depend on the tarve crate");
  });
});

describe("Rust targets", () => {
  test("windows-x64 and linux-x64 build; macOS and others say why not", () => {
    expect(rustTriple("windows-x64")).toBe("x86_64-pc-windows-msvc");
    expect(rustTriple("linux-x64")).toBe("x86_64-unknown-linux-gnu");
    expect(() => rustTriple("darwin-arm64")).toThrow("a macOS .app bundle of a Rust app is not supported yet");
    expect(() => rustTriple("android")).toThrow("Unsupported target for a Rust app: android");
    expect(crossBuildHint("windows-x64", "linux-x64", "x86_64-unknown-linux-gnu")).toContain("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER");
    expect(crossBuildHint("linux-x64", "windows-x64", "x86_64-pc-windows-msvc")).toContain("cargo-xwin");
  });
});

describe.skipIf(!hasCargo)("Cargo.toml as the app's metadata", () => {
  const red = encodePng(new Uint8Array(32 * 32 * 4).fill(255), 32, 32);

  test("[package] and [package.metadata.tarve] give the app's name, version, publisher, icon and id", () => {
    const dir = crate("full", [
      '[package]\nname = "notes"\nversion = "1.4.0"\nedition = "2024"\ndescription = "Notes"\nauthors = ["Acme Inc. <hi@acme.dev>"]',
      '[package.metadata.tarve]\nname = "Notes"\nappId = "Acme.Notes"\nicon = "icon.png"\nprotocols = ["notes"]\njumpList = { tasks = [{ title = "New", args = ["--new"] }] }',
      'windows = { sign = { certificate = "cert.pfx", passwordEnv = "PASS" } }',
      'android = { permissions = ["CAMERA"], shareTargets = ["text/plain"] }',
      '[dependencies]\ntarve = { path = "../tarve" }',
    ].join("\n"));
    write(join(dir, "icon.png"), red);
    expect(resolveAppMetadata(dir, { copyright: "© Acme" })).toEqual({
      name: "Notes", version: "1.4.0", description: "Notes", publisher: "Acme Inc.", copyright: "© Acme", icon: join(dir, "icon.png"), appId: "Acme.Notes",
    });
    expect(resolveAppAssociations(join(dir, "Cargo.toml")).protocols).toEqual(["notes"]);
    expect(resolveDesktopActions(join(dir, "Cargo.toml"))).toEqual([{ title: "New", args: ["--new"] }]);
    expect(windowsSignConfig(dir)).toEqual({ certificate: join(dir, "cert.pfx"), passwordEnv: "PASS" });
    expect(androidConfig(join(dir, "Cargo.toml"))).toEqual({ permissions: ["CAMERA"], shareTargets: ["text/plain"] });
  }, 60_000);

  test("without [package.metadata.tarve] the app is named after its binary, and bad fields name Cargo.toml", () => {
    const plain = crate("plain", '[package]\nname = "plain-app"\nversion = "0.2.0"\nedition = "2024"\n[dependencies]\ntarve = { path = "../tarve" }');
    expect(resolveAppMetadata(plain)).toEqual({ name: "plain-app", version: "0.2.0" });
    const bad = crate("bad", '[package]\nname = "bad"\nversion = "0.1.0"\nedition = "2024"\n[package.metadata.tarve]\nappId = "has space"\nprotocols = "x"');
    expect(() => resolveAppMetadata(bad)).toThrow("appId");
    expect(() => resolveAppAssociations(bad)).toThrow("Cargo.toml [package.metadata] tarve.protocols");
    const badAndroid = crate("bad-android", '[package]\nname = "bad-android"\nversion = "0.1.0"\nedition = "2024"\n[package.metadata.tarve.android]\npermissions = "CAMERA"');
    expect(() => androidConfig(badAndroid)).toThrow("Cargo.toml [package.metadata] tarve.android.permissions must be an array of strings");
  }, 60_000);

  test("a build's inputs: dep-info sources outside target/ and the registry, manifests, the lock file and the build script", () => {
    const dir = crate("inputs", '[package]\nname = "inputs"\nversion = "0.1.0"\nedition = "2024"\nbuild = "build.rs"\n[dependencies]\ntarve = { path = "../tarve" }');
    write(join(dir, "build.rs"), "fn main() {}\n");
    const home = join(root, "cargo-home");
    const target = cargoMetadata(join(dir, "Cargo.toml")).target_directory;
    const exe = join(dir, "bin", "inputs.exe");
    write(join(dir, "bin", "inputs.d"), `${exe}: ${join(dir, "src", "main.rs")} ${join(root, "tarve", "src", "lib.rs")} ${join(target, "debug", "build", "out.rs")} ${join(home, "registry", "src", "dep", "lib.rs")}\n`);
    const inputs = rustInputs(exe, join(dir, "Cargo.toml"), { CARGO_HOME: home });
    expect([...inputs.files].sort()).toEqual([
      join(dir, "Cargo.toml"), join(dir, "Cargo.lock"), join(dir, "build.rs"), join(dir, "src", "main.rs"),
      join(root, "tarve", "Cargo.toml"), join(root, "tarve", "src", "lib.rs"),
    ].map(inputKey).sort());
    expect(inputs.roots.sort()).toEqual([dir, join(root, "tarve")].sort());
  }, 60_000);

  test("tarve build bakes in the metadata without its icon and the icon beside it, files rewritten only when their content changes", () => {
    const dir = crate("baked", '[package]\nname = "baked"\nversion = "2.1.0"\nedition = "2024"\n[package.metadata.tarve]\nappId = "Acme.Baked"\nicon = "icon.png"\n[dependencies]\ntarve = { path = "../tarve" }');
    const manifest = join(dir, "Cargo.toml");
    const folder = join(cargoMetadata(manifest).target_directory, "tarve", "baked");
    write(join(dir, "icon.png"), red);
    const env = bakedMetadata(manifest, "baked", resolveAppMetadata(manifest));
    expect(env).toEqual({ TARVE_APP_METADATA_FILE: join(folder, "app-metadata.json"), TARVE_APP_ICON_FILE: join(folder, "app-icon.png") });
    expect(JSON.parse(readFileSync(env.TARVE_APP_METADATA_FILE!, "utf8"))).toEqual({ name: "baked", version: "2.1.0", appId: "Acme.Baked", packaged: true });
    // A PNG the runtime would not shrink goes in as it is.
    expect<Uint8Array>(new Uint8Array(readFileSync(env.TARVE_APP_ICON_FILE!))).toEqual(red);
    const past = new Date(2000, 0, 1);
    for (const file of Object.values(env)) utimesSync(file, past, past);
    bakedMetadata(manifest, "baked", resolveAppMetadata(manifest));
    for (const file of Object.values(env)) expect(statSync(file).mtime.getTime()).toBe(past.getTime());
    // A larger one is scaled to the runtime's 256 px; an override changes the metadata file alone.
    write(join(dir, "icon.png"), encodePng(new Uint8Array(300 * 300 * 4).fill(200), 300, 300));
    bakedMetadata(manifest, "baked", resolveAppMetadata(manifest, { name: "Baked" }));
    expect(pngSize(readFileSync(env.TARVE_APP_ICON_FILE!))).toEqual({ width: 256, height: 256 });
    expect(JSON.parse(readFileSync(env.TARVE_APP_METADATA_FILE!, "utf8")).name).toBe("Baked");
    expect(bakedMetadata(manifest, "baked", { name: "plain" })).toEqual({ TARVE_APP_METADATA_FILE: join(folder, "app-metadata.json") });
  }, 60_000);

  test("a Rust app's installer is the app built once with the tarve installer feature where its executable goes; a JavaScript app's keeps its runtime", async () => {
    const dir = crate("setup", '[package]\nname = "setup-app"\nversion = "1.0.0"\nedition = "2024"\n[package.metadata.tarve]\nappId = "Acme.SetupApp"\n[package.metadata.tarve.installer]\n[dependencies]\ntarve = { path = "../tarve" }');
    // An executable header is all the packaging reads of a build here.
    const pe = new Uint8Array(0x200);
    pe.set([0x4d, 0x5a]);
    new DataView(pe.buffer).setUint32(0x3c, 0x40, true);
    pe.set([0x50, 0x45, 0, 0, 0x64, 0x86], 0x40);
    // The setup builds the executable the other formats pack and updates replace the installed copy with.
    const executable = join(dir, "dist", "setup-app.exe");
    const builds: RustBuildOptions[] = [];
    const buildRust = async (options: RustBuildOptions) => {
      builds.push(options);
      write(options.outfile!, pe);
      return options.outfile!;
    };
    const runtimes: (string | undefined)[] = [];
    const buildApp = async (options: BuildOptions) => {
      runtimes.push(options.runtime);
      write(options.outfile!, pe);
      return options.outfile!;
    };
    const outDir = join(dir, "out");
    const unsigned = await packageSetup({ executable, entrypoint: dir, outDir, buildApp, buildRust, nativeFeatures: ["net", "media"] });
    expect(unsigned.path).toBe(join(outDir, "setup-app-Setup-1.0.0-win32-x64.exe"));
    expect(new Uint8Array(readFileSync(unsigned.path))).toEqual(pe);
    expect(unsigned.note).toContain(`it is ${executable} itself, the executable the other formats pack and the windows-x64 update artifact`);
    expect(builds[0]).toMatchObject({ entrypoint: join(dir, "Cargo.toml"), target: "windows-x64", nativeFeatures: "net,media", outfile: executable });
    expect(new Uint8Array(readFileSync(executable))).toEqual(pe);
    // The wizard shows the setup file's own size as the space required.
    expect(builds[0]!.setup).toMatchObject({ name: "setup-app", version: "1.0.0", appId: "Acme.SetupApp", executable: "setup-app.exe", directory: "setup-app", files: [], size: 0 });
    // Signed: the setup is a signed copy, which signs the app it installs; the built executable stays as it was.
    write(join(dir, "cert.pfx"), "x");
    write(join(dir, "osslsigncode"), "");
    const signed: string[] = [];
    const signRunner: SignRunner = (_command, args) => {
      signed.push(basename(args[args.indexOf("-in") + 1]!));
      write(args[args.indexOf("-out") + 1]!, Buffer.concat([readFileSync(args[args.indexOf("-in") + 1]!), Buffer.from("SIGNED")]));
    };
    const artifact = await packageSetup({ executable, entrypoint: dir, outDir, buildApp, buildRust, sign: { certificate: join(dir, "cert.pfx"), tool: join(dir, "osslsigncode") }, signRunner });
    expect(signed).toEqual(["setup-app.exe"]);
    expect(Buffer.from(readFileSync(artifact.path)).equals(Buffer.concat([pe, Buffer.from("SIGNED")]))).toBe(true);
    expect(new Uint8Array(readFileSync(executable))).toEqual(pe);
    expect(artifact.note).toContain("signed with cert.pfx");
    await expect(packageSetup({ executable, entrypoint: dir, outDir, buildApp, buildRust, runtime: "bun" })).rejects.toThrow("a Rust app's installer is the app itself");
    expect(runtimes).toEqual([]);
    // A crate that does not declare the installer is refused before anything is built or removed, with the lines to add:
    // tarve build would leave the installer out of the updates of the copies the setup installs.
    const bare = crate("setup-bare", '[package]\nname = "setup-bare"\nversion = "1.0.0"\nedition = "2024"\n[dependencies]\ntarve = { path = "../tarve" }');
    const earlier = write(join(outDir, "setup-bare-Setup-1.0.0-win32-x64.exe"), pe);
    await expect(packageSetup({ executable: join(bare, "dist", "setup-bare.exe"), entrypoint: bare, outDir, buildApp, buildRust })).rejects.toThrow(
      `${join(bare, "Cargo.toml")} has no [package.metadata.tarve.installer] table. A crate shipped as a setup builds the installer into every build, tarve build's too: an update built without it would leave installed copies unable to uninstall. Add these lines to it (an empty table takes the defaults):\n\n[package.metadata.tarve.installer]\n`,
    );
    expect(builds).toHaveLength(2);
    expect(existsSync(earlier)).toBe(true);
    // A JavaScript app's installer is the wizard, on the runtime asked for or tarve's.
    const app = write(join(dir, "dist", "js-app.exe"), pe);
    await packageSetup({ executable: app, outDir, buildApp, buildRust, version: "1.0.0" });
    await packageSetup({ executable: app, outDir, buildApp, buildRust, version: "1.0.0", runtime: "txiki" });
    expect(runtimes).toEqual([undefined, "txiki"]);
    expect(builds).toHaveLength(2);
  }, 60_000);

  test("the installer build turns on the installer feature of the crate as the app names it and bakes the manifest in a file rewritten only when it changes", () => {
    const dir = crate("setup-baked", '[package]\nname = "setup-baked"\nversion = "1.0.0"\nedition = "2024"\n[dependencies]\nui = { package = "tarve", path = "../tarve" }');
    const manifest = join(dir, "Cargo.toml");
    const folder = join(cargoMetadata(manifest).target_directory, "tarve", "setup-baked");
    const setup = { name: "Setup Baked", version: "1.0.0", executable: "Setup Baked.exe" } as SetupManifest;
    const file = "Setup-Baked-Setup-1.0.0-win32-x64.exe";
    const build = rustSetupBuild(manifest, pkg([], "ui"), "setup-baked", setup, file);
    expect(build).toEqual({
      args: ["--features", "ui/installer"],
      env: { TARVE_SETUP_MANIFEST_FILE: join(folder, "setup-manifest.json"), TARVE_SETUP_EXECUTABLE: "Setup Baked.exe", TARVE_SETUP_FILE: file, TARVE_SETUP_NAME: "Setup Baked" },
    });
    expect(JSON.parse(readFileSync(build.env.TARVE_SETUP_MANIFEST_FILE!, "utf8"))).toEqual(setup);
    const past = new Date(2000, 0, 1);
    utimesSync(build.env.TARVE_SETUP_MANIFEST_FILE!, past, past);
    rustSetupBuild(manifest, pkg([]), "setup-baked", setup, file);
    expect(statSync(build.env.TARVE_SETUP_MANIFEST_FILE!).mtime.getTime()).toBe(past.getTime());
    expect(rustSetupBuild(manifest, pkg([]), "setup-baked", setup, file).args).toEqual(["--features", "tarve/installer"]);
    expect(rustOutfile(undefined, { name: "Setup Baked" }, "windows-x64")).toBe(resolve("dist/Setup Baked.exe"));
    expect(rustOutfile(join(dir, "x.exe"), { name: "Setup Baked" }, "windows-x64")).toBe(join(dir, "x.exe"));
    // An installer table, even empty, puts the installer in every Windows build of the crate.
    expect(declaresInstaller(pkg([]))).toBe(false);
    expect(declaresInstaller({ ...pkg([]), metadata: { tarve: { name: "Setup Baked" } } })).toBe(false);
    expect(declaresInstaller({ ...pkg([]), metadata: { tarve: { installer: {} } } })).toBe(true);
  }, 60_000);

  test("tarve build compiles with the crate's own release profile: its panic = \"abort\" takes effect, unwinding stays the default", async () => {
    for (const [name, profile, code] of [["unwinding", "", 4], ["aborting", '[profile.release]\npanic = "abort"\n', 3]] as const) {
      const dir = crate(name, `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2024"\n[dependencies]\ntarve = { path = "../tarve" }\n${profile}`);
      write(join(dir, "src", "main.rs"), 'fn main() { std::process::exit(if cfg!(panic = "abort") { 3 } else { 4 }) }\n');
      const built = await buildRust({ entrypoint: dir, outfile: join(dir, "dist", `${name}${process.platform === "win32" ? ".exe" : ""}`) });
      expect(spawnSync(built).status).toBe(code);
    }
  }, 180_000);
});

test("the crates an app's lock builds in more versions than Tarve's tested lock, each version more being more code", () => {
  const entry = (name: string, version: string, extra = "") => `[[package]]\nname = "${name}"\nversion = "${version}"\n${extra}`;
  const tarve = ["version = 4\n", entry("skrifa", "0.49.0"), entry("rustix", "0.38.44"), entry("rustix", "1.1.6"), entry("zune-jpeg", "0.5.15")].join("\n");
  const app = ["version = 4\n", entry("my-app", "0.1.0"), entry("skrifa", "0.49.0"), entry("skrifa", "0.50.0", 'source = "registry+https://github.com/rust-lang/crates.io-index"\n'), entry("rustix", "0.38.44"), entry("rustix", "1.1.7"), entry("zune-jpeg", "0.5.19"), entry("serde", "1.0.1"), entry("serde", "1.0.2")].join("\r\n");
  // rustix: two versions as in Tarve's lock; zune-jpeg: newer but one; serde: Tarve has none.
  expect(extraVersions(app, tarve)).toEqual([{ name: "skrifa", versions: ["0.49.0", "0.50.0"], tarve: ["0.49.0"] }]);
});