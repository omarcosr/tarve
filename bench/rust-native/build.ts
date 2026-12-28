/**
 * Builds bench/rust-native's versions and its meter; run.ts calls it for whatever is missing.
 *
 *   bun bench/rust-native/build.ts                 release builds, each with its project's release settings
 *   PROFILE=debug bun bench/rust-native/build.ts   debug builds, for a smoke run (TSX runs from source)
 *
 * ONLY=harness,rust,tsx,go,egui,dioxus builds some. CARGO_TARGET_DIR is honoured (default
 * work/rust-native/target). RIVALS_DIR holds the egui and Dioxus crates, each a workspace of its own (default bench/rust-native/rivals).
 * SLOT=<slot.ps1> runs every cargo and `tarve build` command through that build-slot script.
 *
 * Release: Rust and TSX through `tarve build` (as bench/frameworks/build.ts, from examples/): the
 * Rust app with its crate's release profile (create-tarve's template), the TSX app compiled by Bun
 * with the native library trimmed to what it uses, which is the library Go ships beside its
 * executable (`go build -trimpath -ldflags "-s -w -H windowsgui"`); egui and Dioxus with
 * `cargo build --release` of their own workspace (Tarve's release profile).
 */
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

export type Profile = "release" | "debug";
export const VERSIONS = ["rust", "tsx", "go", "egui", "dioxus"] as const;
export type VersionName = typeof VERSIONS[number];

export const root = resolve(import.meta.dir, "../..");
export const here = join(root, "bench/rust-native");
const work = join(root, "work/rust-native");
const target = process.env.CARGO_TARGET_DIR ?? join(work, "target");
const rivals = process.env.RIVALS_DIR ?? join(here, "rivals");
const nativeName = "tarve_native.dll";

export interface Artifact {
  exe: string;
  args?: string[];
  env?: Record<string, string>;
  /** What has to ship (the executable and the files beside it); empty when it runs from source. */
  ship: string[];
}

/** Where each build lands for `profile`, and how it starts. */
export function artifacts(profile: Profile): { harness: string } & Record<VersionName, Artifact> {
  const out = join(work, profile);
  const cargoOut = join(target, profile);
  if (profile === "release") {
    return {
      harness: join(cargoOut, "bench-native-harness.exe"),
      rust: { exe: join(out, "rust/bench.exe"), ship: [join(out, "rust/bench.exe")] },
      tsx: { exe: join(out, "tsx/bench.exe"), ship: [join(out, "tsx/bench.exe")] },
      go: { exe: join(out, "go/bench.exe"), ship: [join(out, "go/bench.exe"), join(out, "go", nativeName)] },
      egui: { exe: join(cargoOut, "bench-egui.exe"), ship: [join(cargoOut, "bench-egui.exe")] },
      dioxus: { exe: join(cargoOut, "bench-dioxus.exe"), ship: [join(cargoOut, "bench-dioxus.exe")] },
    };
  }
  return {
    harness: join(cargoOut, "bench-native-harness.exe"),
    rust: { exe: join(cargoOut, "bench.exe"), ship: [join(cargoOut, "bench.exe")] },
    // From source on Bun, on the native library the Rust debug build made (a copy: Cargo can still write its own).
    tsx: { exe: process.execPath, args: [join(here, "bench.tsx")], env: { TARVE_NATIVE: join(out, "tsx", nativeName) }, ship: [] },
    go: { exe: join(out, "go/bench.exe"), ship: [join(out, "go/bench.exe"), join(out, "go", nativeName)] },
    egui: { exe: join(cargoOut, "bench-egui.exe"), ship: [join(cargoOut, "bench-egui.exe")] },
    dioxus: { exe: join(cargoOut, "bench-dioxus.exe"), ship: [join(cargoOut, "bench-dioxus.exe")] },
  };
}

function run(command: string[], cwd: string, slotted = false): void {
  const env = { ...process.env, CARGO_TARGET_DIR: target };
  const line = command.map(part => (/[\s"]/.test(part) ? `"${part.replaceAll('"', '\\"')}"` : part)).join(" ");
  const slot = slotted ? process.env.SLOT : undefined;
  const full = slot ? ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", slot, line] : command;
  console.log(`> ${line}  (${cwd})`);
  const result = Bun.spawnSync(full, { cwd, env, stdout: "inherit", stderr: "inherit" });
  if (result.exitCode !== 0) throw new Error(`${command[0]} failed (${result.exitCode}): ${line}`);
}

function copy(from: string, to: string): void {
  if (!existsSync(from)) throw new Error(`missing ${from}`);
  mkdirSync(dirname(to), { recursive: true });
  copyFileSync(from, to);
}

/** Builds `only` (default: everything) for `profile`; `missing` skips what already exists. */
export function build(profile: Profile, only: readonly string[] = ["harness", ...VERSIONS], missing = false): void {
  const built = artifacts(profile);
  const ready = (name: "harness" | VersionName) => {
    if (name === "harness") return existsSync(built.harness);
    const { exe, ship, env } = built[name];
    return existsSync(exe) && ship.every(existsSync) && (!env?.TARVE_NATIVE || existsSync(env.TARVE_NATIVE));
  };
  const want = (name: "harness" | VersionName) => only.includes(name) && !(missing && ready(name));
  const release = profile === "release" ? ["--release"] : [];
  const examples = join(root, "examples");
  const out = join(work, profile);
  // The trimmed core library `tarve build` makes for the TSX app (packages/core/native-features.ts).
  const trimmed = join(root, "native/bin-features/core", nativeName);
  const debugNative = join(target, "debug/deps", nativeName);

  if (want("harness")) run(["cargo", "build", ...release, "--manifest-path", join(here, "harness/Cargo.toml")], root, true);
  if (want("rust")) {
    if (profile === "release") run(["bun", "run", "tarve", "build", "../bench/rust-native/tarve", "--outfile", built.rust.exe], examples, true);
    else run(["cargo", "build", "--manifest-path", join(here, "tarve/Cargo.toml")], root, true);
  }
  if (want("tsx")) {
    if (profile === "release") run(["bun", "run", "tarve", "build", "../bench/rust-native/bench.tsx", "--outfile", built.tsx.exe], examples, true);
    else copy(debugNative, join(out, "tsx", nativeName));
  }
  if (want("go")) {
    run(["go", "build", "-trimpath", "-ldflags", "-s -w -H windowsgui", "-o", built.go.exe, "."], join(here, "go"));
    copy(profile === "release" ? trimmed : debugNative, join(out, "go", nativeName));
  }
  for (const name of ["egui", "dioxus"] as const) {
    const manifest = join(rivals, name, "Cargo.toml");
    if (want(name) && !existsSync(manifest)) throw new Error(`the ${name} crate is not at ${manifest}: set RIVALS_DIR`);
    if (want(name)) run(["cargo", "build", ...release, "--manifest-path", manifest], root, true);
  }
}

if (import.meta.main) {
  const profile = (process.env.PROFILE ?? "release") as Profile;
  if (profile !== "release" && profile !== "debug") throw new Error(`PROFILE is release or debug, not ${profile}`);
  build(profile, process.env.ONLY?.split(","));
}
