// Builds the plugin's native library and stages it where package.json `tarve.native` points
// (native/<target>/), for the host or the targets named:
//   bun plugins/lottie/scripts/build-native.ts [[--target] win32-x64|linux-x64|android-arm64|android-x64 ...]
// Android needs cargo-ndk and the NDK (ANDROID_NDK_HOME, or ndk/<version> in the SDK).
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { androidNdk } from "../../../packages/core/android-sdk";

const crate = resolve(import.meta.dirname, "../native");
const targetDirectory = process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : join(crate, "target");

const TARGETS = {
  "win32-x64": { cargo: ["build", "--release", "--target", "x86_64-pc-windows-msvc"], built: "x86_64-pc-windows-msvc/release/tarve_plugin_lottie.dll", staged: "win32-x64/tarve_plugin_lottie.dll" },
  "linux-x64": { cargo: ["build", "--release", "--target", "x86_64-unknown-linux-gnu"], built: "x86_64-unknown-linux-gnu/release/libtarve_plugin_lottie.so", staged: "linux-x64/libtarve_plugin_lottie.so" },
  "android-arm64": { cargo: ["ndk", "-t", "arm64-v8a", "-P", "26", "build", "--release"], built: "aarch64-linux-android/release/libtarve_plugin_lottie.so", staged: "android/arm64-v8a/libtarve_plugin_lottie.so" },
  "android-x64": { cargo: ["ndk", "-t", "x86_64", "-P", "26", "build", "--release"], built: "x86_64-linux-android/release/libtarve_plugin_lottie.so", staged: "android/x86_64/libtarve_plugin_lottie.so" },
} as const;
type Target = keyof typeof TARGETS;

const host: Target | undefined = process.platform === "win32" && process.arch === "x64" ? "win32-x64" : process.platform === "linux" && process.arch === "x64" ? "linux-x64" : undefined;
const requested = process.argv.slice(2).filter(argument => argument !== "--target");
const targets = requested.length ? requested : host ? [host] : [];
if (!targets.length) throw new Error(`No library for ${process.platform}-${process.arch}: @tarve/plugin-lottie runs on Windows, Linux and Android`);
for (const target of targets) {
  if (!(target in TARGETS)) throw new Error(`Unknown target ${target}; expected ${Object.keys(TARGETS).join(", ")}`);
  const { cargo, built, staged } = TARGETS[target as Target];
  const env: NodeJS.ProcessEnv = { ...process.env, CARGO_TARGET_DIR: targetDirectory };
  if (target.startsWith("android-")) env.ANDROID_NDK_HOME = androidNdk();
  // cargo-ndk reads the Cargo.toml of the working directory. Builds can run under the shared
  // emulator lock, so one that hangs is killed rather than holding it.
  const result = spawnSync("cargo", cargo, { cwd: crate, stdio: "inherit", env, timeout: 30 * 60_000 });
  if (result.error) throw new Error(`cargo ${cargo.join(" ")}: ${result.error.message}`);
  if (result.status !== 0) process.exit(result.status ?? 1);
  const destination = join(crate, staged);
  mkdirSync(join(destination, ".."), { recursive: true });
  copyFileSync(join(targetDirectory, built), destination);
  console.log(`${target}: ${destination}`);
}
