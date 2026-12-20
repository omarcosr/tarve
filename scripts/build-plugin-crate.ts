// `build:native` of a plugin whose crate (native/Cargo.toml) builds straight to the paths its
// package.json `tarve.native` lists, under native/target: run from the plugin's directory, it
// builds the targets named (`--target <target>`, repeatable) or this machine's. This machine's
// target is a release build; android-arm64 and android-x64 build with cargo-ndk (API 26) and the
// NDK as `bun run build:native:android` finds it.
//
//   bun run build:native [--target win32-x64|linux-x64|android-arm64|android-x64 ...]
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { androidNdk } from "../packages/core/android-sdk";
import { hostPluginTarget } from "../packages/core/src/plugins/targets";

const plugin = process.cwd();
const manifest = JSON.parse(readFileSync(join(plugin, "package.json"), "utf8")) as { name: string; tarve?: { native?: Record<string, string> } };
const libraries = manifest.tarve?.native ?? {};
const crate = join(plugin, "native");
const targetDirectory = join(crate, "target");
const ANDROID_ABIS: Record<string, string> = { "android-arm64": "arm64-v8a", "android-x64": "x86_64" };

const args = process.argv.slice(2);
const requested = args.flatMap((argument, index) => args[index - 1] === "--target" ? [argument] : []);
const host = hostPluginTarget();
const targets = requested.length ? requested : host ? [host] : [];
if (!targets.length) throw new Error(`${manifest.name}: name a target (--target ${Object.keys(libraries).join("|")}); ${process.platform}-${process.arch} has none`);
for (const target of targets) {
  if (!libraries[target]) throw new Error(`${manifest.name} has no ${target} library; tarve.native lists ${Object.keys(libraries).join(", ")}`);
  const abi = ANDROID_ABIS[target];
  if (!abi && target !== host) throw new Error(`${manifest.name}: ${target} builds on ${target}, not on ${host ?? `${process.platform}-${process.arch}`}`);
}

for (const target of targets) {
  const abi = ANDROID_ABIS[target];
  const command = abi
    ? ["ndk", "-t", abi, "-P", "26", "build", "--release", "--target-dir", targetDirectory]
    : ["build", "--release", "--manifest-path", join(crate, "Cargo.toml"), "--target-dir", targetDirectory];
  console.log(`cargo ${command.join(" ")}`);
  // cargo-ndk reads the crate's metadata from the working directory.
  const result = spawnSync("cargo", command, { cwd: crate, stdio: "inherit", env: abi ? { ...process.env, ANDROID_NDK_HOME: androidNdk() } : process.env });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
  const library = resolve(plugin, libraries[target]!);
  if (!existsSync(library)) throw new Error(`cargo did not produce ${library}`);
  console.log(`${target}: ${library}`);
}
