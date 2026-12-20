// Builds the plugin's native library (native/) and copies it where package.json `tarve.native`
// points: native/bin/<target>/. Windows builds win32-x64 by default; Android ABIs need cargo-ndk
// and the NDK (as `bun run build:native:android` does for Tarve's runtime).
//
//   bun plugins/purchases/scripts/build-native.ts [--target win32-x64|android-arm64|android-x64 ...]
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { androidNdk } from "../../../packages/core/android-sdk";

const root = join(import.meta.dirname, "..");
const manifest = join(root, "native", "Cargo.toml");
const TARGETS: Record<string, { file: string; built: string; abi?: string }> = {
  "win32-x64": { file: "tarve_plugin_purchases.dll", built: "release" },
  "android-arm64": { file: "libtarve_plugin_purchases.so", built: "aarch64-linux-android/release", abi: "arm64-v8a" },
  "android-x64": { file: "libtarve_plugin_purchases.so", built: "x86_64-linux-android/release", abi: "x86_64" },
};

const args = process.argv.slice(2);
const requested = args.flatMap((argument, index) => args[index - 1] === "--target" ? [argument] : []);
const targets = requested.length ? requested : process.platform === "win32" ? ["win32-x64"] : [];
if (!targets.length) throw new Error("Pass --target win32-x64, android-arm64 or android-x64 (Linux and macOS have no store library).");
for (const target of targets) if (!TARGETS[target]) throw new Error(`Unknown target ${target}; expected ${Object.keys(TARGETS).join(", ")}`);

const targetDirectory = process.env.CARGO_TARGET_DIR ?? join(root, "native", "target");
for (const target of targets) {
  const { file, built, abi } = TARGETS[target]!;
  const command = abi ? ["ndk", "-t", abi, "-P", "26", "build", "--release", "--manifest-path", manifest] : ["build", "--release", "--manifest-path", manifest];
  console.log(`cargo ${command.join(" ")}`);
  // cargo-ndk reads the crate's metadata from the working directory.
  execFileSync("cargo", command, { stdio: "inherit", cwd: join(root, "native"), env: abi ? { ...process.env, ANDROID_NDK_HOME: androidNdk() } : process.env });
  const destination = join(root, "native", "bin", target, file);
  mkdirSync(dirname(destination), { recursive: true });
  copyFileSync(join(targetDirectory, built, file), destination);
  console.log(`${target}: ${destination}`);
}
