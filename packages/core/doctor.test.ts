import { afterAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PROTOCOL_VERSION } from "../protocol/src/index";
import { doctor, doctorExitCode, formatDoctor, type DoctorCheck, type DoctorOptions, type ToolResult } from "./doctor";
import { generateUpdateKeys } from "./updates-build";

const root = mkdtempSync(join(tmpdir(), "tarve-doctor-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

/** Tools by `command firstArg`; anything else cannot be started. */
function tools(map: Record<string, Partial<ToolResult>>): DoctorOptions["exec"] {
  return (command, args) => {
    const found = map[`${command} ${args[0] ?? ""}`.trim()] ?? map[command];
    return found ? { status: 0, stdout: "", stderr: "", ...found } : undefined;
  };
}

const healthyTools = tools({ "bun --version": { stdout: "1.5.0\n" }, "node --version": { stdout: "v26.13.1\n" }, "go version": { stdout: "go version go1.27.3 windows/amd64\n" } });

function library(protocol = PROTOCOL_VERSION): string {
  const directory = mkdtempSync(join(root, "native-"));
  writeFileSync(join(directory, "tarve_native.dll"), "MZ");
  writeFileSync(join(directory, "runtime.json"), JSON.stringify({ protocolVersion: protocol }));
  return join(directory, "tarve_native.dll");
}

function project(name: string, tarve: object, extra: Record<string, string> = {}): string {
  const directory = join(root, name);
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, "package.json"), JSON.stringify({ name, version: "1.0.0", tarve }));
  for (const [file, text] of Object.entries(extra)) writeFileSync(join(directory, file), text);
  return directory;
}

const run = (options: DoctorOptions) => doctor({ platform: "win32", arch: "x64", env: {}, exec: healthyTools, nativeLibrary: () => library(), packageRoot: root, ...options });
const find = (checks: DoctorCheck[], area: string, name: string) => checks.find(check => check.area === area && check.name === name);

describe("tarve doctor", () => {
  test("the exit code follows the worst finding and fixes are printed under their check", () => {
    const ok: DoctorCheck = { area: "A", name: "one", status: "ok", detail: "fine" };
    const warn: DoctorCheck = { area: "A", name: "two", status: "warn", detail: "odd", fix: "do this" };
    const error: DoctorCheck = { area: "B", name: "three", status: "error", detail: "broken", fix: "do that" };
    // 1 is left to a failed command (a bad argument), as every tarve command exits.
    expect(doctorExitCode([ok, { ...ok, status: "info" }])).toBe(0);
    expect(doctorExitCode([ok, warn])).toBe(2);
    expect(doctorExitCode([warn, error])).toBe(3);
    const text = formatDoctor([ok, warn, error]);
    expect(text).toContain("[warn]  two    odd\n");
    expect(text).toMatch(/odd\n\s+fix: do this\n/);
    expect(text.endsWith("1 error, 1 warning")).toBe(true);
    expect(formatDoctor([ok])).toContain("No problems found.");
  });

  test("toolchains: an old Node.js is a warning, no usable runtime an error", () => {
    const old = run({ exec: tools({ "bun --version": { stdout: "1.5.0" }, "node --version": { stdout: "v22.1.0" } }) });
    expect(find(old, "Toolchains", "Node.js")).toMatchObject({ status: "warn", detail: "22.1.0: --runtime node needs 26.10.0+" });
    expect(find(old, "Toolchains", "runtime")).toBeUndefined();
    const none = run({ exec: tools({ "node --version": { stdout: "v20.0.0" } }) });
    expect(find(none, "Toolchains", "Bun")!.status).toBe("info");
    expect(find(none, "Toolchains", "runtime")!.status).toBe("error");
    expect(doctorExitCode(none)).toBe(3);
  });

  test("a healthy headless Linux CI job exits 0 whatever Android needs; asking for Android makes its problems errors", () => {
    const exec = tools({ "bun --version": { stdout: "1.5.0" }, "node --version": { stdout: "v26.13.1" }, ldd: { stdout: "\tlibc.so.6 => /lib/libc.so.6 (0x1)\n" } });
    const options = { platform: "linux" as const, exec, cwd: project("ci", {}), env: { TARVE_ANDROID_KEYSTORE: join(root, "none.jks") } };
    const ci = run(options);
    expect(find(ci, "Native", "display")!.status).toBe("info");
    expect(ci.filter(check => check.area === "Android").every(check => check.status === "ok" || check.status === "info")).toBe(true);
    expect(doctorExitCode(ci)).toBe(0);
    const android = run({ ...options, targets: ["linux-x64", "android"] });
    expect(find(android, "Android", "keystore")!.status).toBe("error");
    expect(android.filter(check => check.area === "Android" && check.status !== "ok" && check.name !== "NDK" && check.name !== "runtimes").every(check => check.status === "error")).toBe(true);
    expect(doctorExitCode(android)).toBe(3);
    expect(() => run({ targets: ["windows-arm"] })).toThrow("Unknown target windows-arm");
  });

  test("native: a missing library or one of another protocol is an error", () => {
    expect(find(run({}), "Native", "library")!.status).toBe("ok");
    const missing = run({ nativeLibrary: () => { throw new Error("Tarve native library missing for win32-x64."); } });
    expect(find(missing, "Native", "library")).toMatchObject({ status: "error", detail: "Tarve native library missing for win32-x64." });
    expect(find(missing, "Native", "library")!.fix).toContain("build:native");
    const stale = run({ nativeLibrary: () => library(PROTOCOL_VERSION - 1) });
    expect(find(stale, "Native", "library")!.detail).toContain(`protocol ${PROTOCOL_VERSION - 1}, this @tarve/core ${PROTOCOL_VERSION}`);
    expect(find(run({}), "Native", "WebView")!.detail).toContain("none needed");
  });

  test("Linux: unresolved shared libraries are an error, no display information (build and package need none)", () => {
    const exec = tools({ "bun --version": { stdout: "1.5.0" }, ldd: { stdout: "\tlibc.so.6 => /lib/libc.so.6 (0x1)\n\tlibxkbcommon.so.0 => not found\n" } });
    const checks = run({ platform: "linux", exec, env: {} });
    expect(find(checks, "Native", "system libraries")).toMatchObject({ status: "error", detail: "missing libxkbcommon.so.0" });
    expect(find(checks, "Native", "display")!.status).toBe("info");
    expect(find(run({ platform: "linux", exec, env: { WAYLAND_DISPLAY: "wayland-0" } }), "Native", "display")).toMatchObject({ status: "ok", detail: "Wayland (wayland-0)" });
  });

  test("macOS is reported as an unsupported target", () => {
    expect(find(run({ platform: "darwin", arch: "arm64" }), "Host", "platform")).toMatchObject({ status: "warn" });
    expect(find(run({ platform: "darwin", arch: "arm64" }), "Host", "platform")!.detail).toContain("not a supported Tarve target");
  });

  test("Android: a complete SDK is found through ANDROID_HOME", () => {
    const sdk = join(root, "sdk");
    const exe = process.platform === "win32" ? ".exe" : "";
    mkdirSync(join(sdk, "build-tools", "35.0.0"), { recursive: true });
    writeFileSync(join(sdk, "build-tools", "35.0.0", `aapt2${exe}`), "");
    mkdirSync(join(sdk, "platforms", "android-35"), { recursive: true });
    writeFileSync(join(sdk, "platforms", "android-35", "android.jar"), "");
    const saved = process.env.ANDROID_HOME;
    process.env.ANDROID_HOME = sdk;
    try {
      const checks = run({});
      expect(find(checks, "Android", "SDK")).toMatchObject({ status: "ok", detail: sdk });
      expect(find(checks, "Android", "build-tools")!.status).toBe("ok");
      expect(find(checks, "Android", "platform")!.detail).toBe(join(sdk, "platforms", "android-35", "android.jar"));
      expect(find(checks, "Android", "runtimes")).toMatchObject({ status: "info", detail: "missing arm64-v8a, x86_64" });
    } finally {
      if (saved === undefined) delete process.env.ANDROID_HOME; else process.env.ANDROID_HOME = saved;
    }
    expect(find(run({ env: { TARVE_ANDROID_KEYSTORE: join(root, "none.jks") }, targets: ["android"] }), "Android", "keystore")!.status).toBe("error");
  });

  test("Android: the runtimes come from the @tarve/android-runtime installed with @tarve/core", () => {
    const modules = join(root, "installed", "node_modules", "@tarve");
    const packageRoot = join(modules, "core");
    const runtimes = join(modules, "android-runtime");
    mkdirSync(packageRoot, { recursive: true });
    writeFileSync(join(packageRoot, "package.json"), JSON.stringify({ name: "@tarve/core", dependencies: { "@tarve/android-runtime": "1.0.0" } }));
    mkdirSync(join(runtimes, "x86_64"), { recursive: true });
    writeFileSync(join(runtimes, "package.json"), JSON.stringify({ name: "@tarve/android-runtime", exports: { "./package.json": "./package.json" } }));
    writeFileSync(join(runtimes, "x86_64", "libtarve_native.so"), "ELF");
    expect(find(run({ packageRoot }), "Android", "runtimes")).toMatchObject({ status: "info", detail: `missing arm64-v8a in ${runtimes}` });
    mkdirSync(join(runtimes, "arm64-v8a"));
    writeFileSync(join(runtimes, "arm64-v8a", "libtarve_native.so"), "ELF");
    expect(find(run({ packageRoot }), "Android", "runtimes")).toMatchObject({ status: "ok", detail: `arm64-v8a, x86_64 in ${runtimes}` });
  });

  test("signing: an unset password variable is an error, and neither the password nor passwordEnv is printed", () => {
    const secret = "pfx-password-for-tests";
    const directory = project("signed", { windows: { sign: { certificate: "cert.pfx", passwordEnv: "APP_PFX_PASSWORD", tool: "./signtool.exe" } } }, { "cert.pfx": "x", "signtool.exe": "" });
    const unset = run({ cwd: directory });
    expect(find(unset, "Signing", "Windows")).toMatchObject({ status: "error", detail: "the variable passwordEnv names is not set" });
    const set = run({ cwd: directory, env: { APP_PFX_PASSWORD: secret } });
    expect(find(set, "Signing", "Windows")!.status).toBe("ok");
    expect(formatDoctor(set)).not.toContain(secret);
    // A password typed into passwordEnv (a valid variable name) is not echoed either.
    const mistaken = project("mistaken", { windows: { sign: { certificate: "cert.pfx", passwordEnv: "Sup3rSecretPassw0rd", tool: "./signtool.exe" } } }, { "cert.pfx": "x", "signtool.exe": "" });
    expect(formatDoctor(run({ cwd: mistaken }))).not.toContain("Sup3rSecretPassw0rd");
    expect(formatDoctor(run({ cwd: mistaken, env: { Sup3rSecretPassw0rd: "x" } }))).not.toContain("Sup3rSecretPassw0rd");
    // A configured tool that is not there is reported, not taken as found.
    const missingTool = project("missing-tool", { windows: { sign: { certificate: "cert.pfx", tool: "./tools/signtool.exe" } } }, { "cert.pfx": "x" });
    expect(find(run({ cwd: missingTool }), "Signing", "Windows")).toMatchObject({ status: "error" });
    expect(find(run({ cwd: missingTool }), "Signing", "Windows")!.detail).toContain(`signing tool ${join(missingTool, "tools", "signtool.exe")} not found`);
    const envTool = project("env-tool", { windows: { sign: { certificate: "cert.pfx" } } }, { "cert.pfx": "x" });
    expect(find(run({ cwd: envTool, env: { TARVE_SIGNTOOL: join(root, "none", "signtool.exe") } }), "Signing", "Windows")!.detail)
      .toContain(`signing tool ${join(root, "none", "signtool.exe")} not found`);
    // A Linux-only job (no Windows target) is not failed by the Windows signing setup.
    expect(find(run({ cwd: directory, platform: "linux", nativeLibrary: () => library() }), "Signing", "Windows")!.status).toBe("info");
    expect(find(run({ cwd: directory, platform: "linux", nativeLibrary: () => library(), targets: ["linux-x64", "windows-x64"] }), "Signing", "Windows")!.status).toBe("error");
    const leaky = project("leaky", { windows: { sign: { certificate: "cert.pfx", password: secret } } });
    const refused = run({ cwd: leaky });
    expect(find(refused, "Signing", "Windows")!.status).toBe("error");
    expect(formatDoctor(refused)).not.toContain(secret);
    expect(find(run({ cwd: project("unsigned", {}) }), "Signing", "Windows")!.status).toBe("info");
  });

  test("project: bad metadata, a JSX setup that is not Tarve's and an update key git does not ignore", () => {
    const bad = run({ cwd: project("bad-icon", { icon: "missing.png" }) });
    expect(find(bad, "Project", "app metadata")!.status).toBe("error");
    const jsx = run({ cwd: project("react-jsx", {}, { "tsconfig.json": '{ // comment\n "compilerOptions": { "jsx": "react-jsx", "jsxImportSource": "react", } }' }) });
    expect(find(jsx, "Project", "tsconfig.json")).toMatchObject({ status: "warn" });
    expect(find(jsx, "Project", "tsconfig.json")!.detail).toContain('"react"');
    const keyed = project("keyed", {}, { "tarve-update.key": generateUpdateKeys().privateKey });
    const tracked = run({ cwd: keyed, exec: tools({ "bun --version": { stdout: "1.5.0" }, "git -C": { status: 1 } }) });
    expect(tracked.filter(check => check.name === "update key").map(check => check.status)).toEqual(["ok", "warn"]);
    const ignored = run({ cwd: keyed, exec: tools({ "bun --version": { stdout: "1.5.0" }, "git -C": { status: 0 } }) });
    expect(ignored.filter(check => check.name === "update key").map(check => check.status)).toEqual(["ok"]);
    const broken = run({ cwd: project("bad-key", {}, { "tarve-update.key": "not a key" }) });
    expect(find(broken, "Signing", "update key")!.status).toBe("error");
    const noVersion = join(root, "no-version");
    mkdirSync(noVersion, { recursive: true });
    writeFileSync(join(noVersion, "package.json"), JSON.stringify({ name: "x", tarve: {} }));
    expect(find(run({ cwd: noVersion }), "Project", "version")!.status).toBe("warn");
  });

  test("Rust: the toolchain is only information outside a Rust project", () => {
    expect(find(run({ cwd: project("js-app", {}) }), "Toolchains", "Rust")).toMatchObject({ status: "info", detail: "rustc and cargo not found" });
    const old = run({ cwd: project("js-app", {}), exec: tools({ "rustc --version": { stdout: "rustc 1.80.0 (abc 2024-07-21)" }, "cargo --version": { stdout: "cargo 1.80.0" } }) });
    expect(find(old, "Toolchains", "Rust")).toMatchObject({ status: "warn", detail: "rustc 1.80.0: Rust apps need 1.88.0+" });
  });

  // Runs the real `cargo metadata`, which waits for Cargo's locks while other builds hold them.
  test.skipIf(spawnSync("cargo", ["--version"], { stdio: "ignore" }).status !== 0)("Rust: a crate's toolchain, targets, Cargo.toml metadata and tarve dependency", () => {
    const crate = join(root, "rust-app");
    mkdirSync(join(crate, "src"), { recursive: true });
    mkdirSync(join(root, "tarve-crate", "src"), { recursive: true });
    writeFileSync(join(root, "tarve-crate", "Cargo.toml"), '[package]\nname = "tarve"\nversion = "0.1.0"\nedition = "2024"\n[features]\nmarkdown = []\n');
    writeFileSync(join(root, "tarve-crate", "src", "lib.rs"), "");
    writeFileSync(join(crate, "src", "main.rs"), "fn main() {}\n");
    writeFileSync(join(crate, "Cargo.toml"), '[package]\nname = "counter"\nversion = "0.3.0"\nedition = "2024"\n[package.metadata.tarve]\nname = "Counter"\n[dependencies]\ntarve = { path = "../tarve-crate", features = ["markdown"] }\n[workspace]\n');
    const rustTools = tools({
      "rustc --version": { stdout: "rustc 1.98.1 (48a229cea 2026-09-01)" }, "cargo --version": { stdout: "cargo 1.98.1 (797e8a9bc 2026-08-05)" },
      "rustup target": { stdout: "x86_64-pc-windows-msvc\naarch64-linux-android\n" },
    });
    const checks = run({ cwd: crate, exec: rustTools, targets: ["windows-x64", "linux-x64", "android"] });
    expect(find(checks, "Toolchains", "Rust")).toMatchObject({ status: "ok", detail: "rustc 1.98.1, cargo 1.98.1" });
    expect(find(checks, "Toolchains", "Rust windows-x64")).toBeUndefined();
    expect(find(checks, "Toolchains", "Rust linux-x64")).toMatchObject({ status: "error", fix: "rustup target add x86_64-unknown-linux-gnu; cross builds also need a linker for it" });
    // An Android build links the app's binary for each ABI: each needs its Rust standard library.
    expect(find(checks, "Toolchains", "Rust arm64-v8a")).toMatchObject({ status: "ok", detail: "aarch64-linux-android installed" });
    expect(find(checks, "Toolchains", "Rust x86_64")).toMatchObject({ status: "error", fix: "rustup target add x86_64-linux-android" });
    expect(find(checks, "Android", "runtimes")).toMatchObject({ status: "info", detail: "not used: a Rust app's APK carries its own library, the app and the runtime linked by Cargo" });
    expect(find(checks, "Project", "Cargo.toml")).toMatchObject({ status: "ok", detail: join(crate, "Cargo.toml") });
    expect(find(checks, "Project", "app metadata")).toMatchObject({ status: "ok", detail: "Counter 0.3.0" });
    expect(find(checks, "Project", "tarve crate")).toMatchObject({ status: "ok", detail: "Native features: markdown (Cargo.toml: markdown)" });
    expect(find(checks, "Project", "app id")!.fix).toContain("[package.metadata.tarve] in Cargo.toml");
    expect(find(checks, "Project", "package.json")).toBeUndefined();
    // The shared library is JavaScript apps' runtime: a Rust app has it linked in.
    const noLibrary = run({ cwd: crate, exec: rustTools, nativeLibrary: () => { throw new Error("Tarve native library missing for win32-x64."); } });
    expect(noLibrary.filter(check => check.area === "Native").map(check => [check.name, check.status])).toEqual([["library", "info"], ["WebView", "info"]]);
    const missing = run({ cwd: crate, exec: tools({}) });
    expect(find(missing, "Toolchains", "Rust")).toMatchObject({ status: "error", fix: "install Rust from https://rustup.rs" });
  }, 60_000);
});
