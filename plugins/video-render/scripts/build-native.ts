// Builds the plugin's native library for this machine (Windows x64 or Linux x64) and copies it to
// the path package.json `tarve.native` lists for it. Honors CARGO_TARGET_DIR: the artifact's path
// comes from cargo's own report.
//   bun plugins/video-render/scripts/build-native.ts [--target <this machine's target>]   (bun run build:plugin:video-render)
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { hostPluginTarget, readPluginManifest } from "@tarve/core";

const root = resolve(import.meta.dirname, "..");
const manifest = readPluginManifest(root);
const target = hostPluginTarget();
const args = process.argv.slice(2);
const others = args.flatMap((argument, index) => args[index - 1] === "--target" && argument !== target ? [argument] : []);
if (others.length) throw new Error(`@tarve/plugin-video-render builds its library on the machine it is for: not ${others.join(", ")} on ${target ?? `${process.platform}-${process.arch}`}`);
const destination = target ? manifest?.native[target] : undefined;
if (!manifest || !destination) {
  throw new Error(`@tarve/plugin-video-render has no native library for ${process.platform}-${process.arch}; it builds for ${Object.keys(manifest?.native ?? {}).join(", ")}`);
}
const cargo = spawnSync("cargo", ["build", "--release", "--message-format=json-render-diagnostics", "--manifest-path", join(root, "native/Cargo.toml")], {
  encoding: "utf8",
  stdio: ["ignore", "pipe", "inherit"],
  maxBuffer: 64 * 1024 * 1024,
});
if (cargo.error) throw new Error(`cargo did not start: ${cargo.error.message}`);
if (cargo.status !== 0) process.exit(cargo.status ?? 1);
const file = basename(destination);
const artifact = cargo.stdout.split("\n").filter(line => line.startsWith("{")).map(line => JSON.parse(line) as { reason: string; filenames?: string[] })
  .filter(message => message.reason === "compiler-artifact")
  .flatMap(message => message.filenames ?? [])
  .find(path => basename(path) === file);
if (!artifact) throw new Error(`cargo built no ${file}`);
mkdirSync(dirname(destination), { recursive: true });
copyFileSync(artifact, destination);
console.log(`${artifact} -> ${destination}`);
