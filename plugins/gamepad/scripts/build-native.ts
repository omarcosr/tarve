// Builds the plugin's native library and stages it where package.json `tarve.native` points
// (native/<target>/), for the host or the targets named:
//   bun plugins/gamepad/scripts/build-native.ts [[--target] win32-x64|linux-x64|android-arm64|android-x64 ...]
// Android needs cargo-ndk and the NDK (found as `bun run build:native:android` finds it).
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { androidNdk } from "../../../packages/core/android-sdk";

const crate = resolve(import.meta.dirname, "../native");
const targetDirectory = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(crate, "target");

const TARGETS = {
  "win32-x64": { cargo: ["build", "--release", "--target", "x86_64-pc-windows-msvc"], built: "x86_64-pc-windows-msvc/release/tarve_plugin_gamepad.dll", staged: "win32-x64/tarve_plugin_gamepad.dll" },
  "linux-x64": { cargo: ["build", "--release", "--target", "x86_64-unknown-linux-gnu"], built: "x86_64-unknown-linux-gnu/release/libtarve_plugin_gamepad.so", staged: "linux-x64/libtarve_plugin_gamepad.so" },
  "android-arm64": { cargo: ["ndk", "-t", "arm64-v8a", "-P", "26", "build", "--release"], built: "aarch64-linux-android/release/libtarve_plugin_gamepad.so", staged: "android/arm64-v8a/libtarve_plugin_gamepad.so" },
  "android-x64": { cargo: ["ndk", "-t", "x86_64", "-P", "26", "build", "--release"], built: "x86_64-linux-android/release/libtarve_plugin_gamepad.so", staged: "android/x86_64/libtarve_plugin_gamepad.so" },
} as const;
type Target = keyof typeof TARGETS;

const host: Target | undefined = process.platform === "win32" && process.arch === "x64" ? "win32-x64" : process.platform === "linux" && process.arch === "x64" ? "linux-x64" : undefined;
const requested = process.argv.slice(2).filter(argument => argument !== "--target");
const targets = requested.length ? requested : host ? [host] : [];
if (!targets.length) throw new Error(`No library for ${process.platform}-${process.arch}: game controllers are supported on Windows, Linux and Android`);
for (const target of targets) {
  if (!(target in TARGETS)) throw new Error(`Unknown target ${target}; expected ${Object.keys(TARGETS).join(", ")}`);
  const { cargo, built, staged } = TARGETS[target as Target];
  const ndk = target.startsWith("android-") ? { ANDROID_NDK_HOME: androidNdk() } : {};
  // cargo-ndk reads the crate's metadata from the working directory.
  const result = spawnSync("cargo", [...cargo, "--manifest-path", join(crate, "Cargo.toml")], { cwd: crate, stdio: "inherit", env: { ...process.env, ...ndk, CARGO_TARGET_DIR: targetDirectory } });
  if (result.status !== 0) process.exit(result.status ?? 1);
  const destination = join(crate, staged);
  mkdirSync(join(destination, ".."), { recursive: true });
  copyFileSync(join(targetDirectory, built), destination);
  console.log(`${target}: ${destination}`);
}
