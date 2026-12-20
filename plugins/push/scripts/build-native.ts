// Builds the plugin's native library (native/) where package.json `tarve.native` points, per
// Tarve target: win32-x64 (the default on Windows), android-arm64 and android-x64 (cargo-ndk and
// the Android NDK). Linux and macOS have no push library.
//
//   bun plugins/push/scripts/build-native.ts [--target win32-x64|android-arm64|android-x64 ...]
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { androidNdk } from "../../../packages/core/android-sdk";

const root = join(import.meta.dirname, "..");
const native = join(root, "native");
// The package's own target directory, which `tarve.native` names (not a CARGO_TARGET_DIR elsewhere).
const targetDirectory = join(native, "target");
const libraries = (JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as { tarve: { native: Record<string, string> } }).tarve.native;
const ABIS: Record<string, string> = { "android-arm64": "arm64-v8a", "android-x64": "x86_64" };

const args = process.argv.slice(2);
const requested = args.flatMap((argument, index) => args[index - 1] === "--target" ? [argument] : []);
const targets = requested.length ? requested : process.platform === "win32" ? ["win32-x64"] : [];
if (!targets.length) throw new Error("Pass --target win32-x64, android-arm64 or android-x64 (Linux and macOS have no push library).");
for (const target of targets) if (!libraries[target]) throw new Error(`Unknown target ${target}; expected ${Object.keys(libraries).join(", ")}`);

for (const target of targets) {
  const abi = ABIS[target];
  const command = abi
    ? ["ndk", "-t", abi, "-P", "26", "build", "--release", "--target-dir", targetDirectory]
    : ["build", "--release", "--manifest-path", join(native, "Cargo.toml"), "--target-dir", targetDirectory];
  console.log(`cargo ${command.join(" ")}`);
  // cargo-ndk reads the crate's metadata from the working directory.
  execFileSync("cargo", command, { stdio: "inherit", cwd: native, env: abi ? { ...process.env, ANDROID_NDK_HOME: androidNdk() } : process.env });
  const library = join(root, libraries[target]!);
  if (!existsSync(library)) throw new Error(`cargo did not produce ${library}`);
  console.log(`${target}: ${library}`);
}
