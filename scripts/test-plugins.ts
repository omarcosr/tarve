// Tests the official plugins (plugins/<name>), or the ones named, each beside its library: the
// library its package.json `tarve.native` lists for this machine (build:native), then its native
// tests (its own `test:native` script, else `cargo test` of native/Cargo.toml) and its Bun tests.
// Plugin tests run against Tarve's native library (bun run build:native), and those of plugins
// that draw with @tarve/headless against its WebAssembly runtime (bun run build:wasm).
//
//   bun scripts/test-plugins.ts [<name> ...]          (bun run test:plugins [-- <name> ...])
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { basename, join, relative, resolve } from "node:path";
import { hostPluginTarget } from "../packages/core/src/plugins/targets";
import { buildPluginNatives, officialPlugins } from "./plugin-natives";

const root = resolve(import.meta.dir, "..");
const names = process.argv.slice(2).filter(argument => argument !== "--");
const plugins = officialPlugins(root);
const unknown = names.filter(name => !plugins.some(plugin => basename(plugin.directory) === name));
if (unknown.length) throw new Error(`No official plugin ${unknown.join(", ")}; plugins/ has ${plugins.map(plugin => basename(plugin.directory)).join(", ")}`);
const host = hostPluginTarget();

function run(command: string, args: string[], cwd: string): void {
  console.log(`\n[test:plugins] ${relative(root, cwd) || "."}> ${basename(command)} ${args.join(" ")}`);
  const result = spawnSync(command, args, { cwd, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${basename(command)} ${args.join(" ")} failed (exit ${result.status}) in ${cwd}`);
}

for (const plugin of plugins.filter(plugin => !names.length || names.includes(basename(plugin.directory)))) {
  if (host && plugin.native[host]) buildPluginNatives(root, [host], [plugin]);
  const crate = join(plugin.directory, "native", "Cargo.toml");
  if (plugin.scripts["test:native"]) run(process.execPath, ["run", "test:native"], plugin.directory);
  else if (existsSync(crate)) run("cargo", ["test", "--manifest-path", crate], root);
  // From the root, whose tsconfig.json the tests compile with.
  run(process.execPath, ["test", `./${relative(root, plugin.directory).replaceAll("\\", "/")}`], root);
}
