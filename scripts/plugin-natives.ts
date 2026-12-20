// The official plugins (plugins/<name>, published as @tarve/plugin-<name>) and their native
// libraries: each plugin's package.json `tarve.native` lists a library per target, which its
// `build:native` script builds into place (`--target <target>`, repeatable). Releases build the
// Windows ones (scripts/release.ts) and the Android ones (release.yml's android-native job).
//
//   bun scripts/plugin-natives.ts --target android-arm64 --target android-x64
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

export interface OfficialPlugin {
  /** npm name (`@tarve/plugin-purchases`). */
  name: string;
  directory: string;
  /** Library paths (relative to the package) by target, from `tarve.native`. */
  native: Record<string, string>;
  buildsNative: boolean;
}

export function officialPlugins(root: string): OfficialPlugin[] {
  const plugins = join(root, "plugins");
  if (!existsSync(plugins)) return [];
  return readdirSync(plugins).sort().flatMap(entry => {
    const directory = join(plugins, entry);
    const path = join(directory, "package.json");
    if (!existsSync(path)) return [];
    const manifest = JSON.parse(readFileSync(path, "utf8")) as { name: string; scripts?: Record<string, string>; tarve?: { native?: Record<string, string> } };
    return [{ name: manifest.name, directory, native: manifest.tarve?.native ?? {}, buildsNative: !!manifest.scripts?.["build:native"] }];
  });
}

/** Builds the libraries the plugins declare for `targets`; returns the paths built. */
export function buildPluginNatives(root: string, targets: readonly string[]): string[] {
  const built: string[] = [];
  for (const plugin of officialPlugins(root)) {
    const wanted = targets.filter(target => plugin.native[target]);
    if (!wanted.length) continue;
    if (!plugin.buildsNative) throw new Error(`${plugin.name} declares native libraries but no build:native script`);
    execFileSync(process.execPath, ["run", "build:native", ...wanted.flatMap(target => ["--target", target])], { cwd: plugin.directory, stdio: "inherit" });
    for (const target of wanted) {
      const library = resolve(plugin.directory, plugin.native[target]!);
      if (!existsSync(library)) throw new Error(`${plugin.name}: build:native did not produce ${library}`);
      built.push(library);
    }
  }
  return built;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const targets = args.flatMap((argument, index) => args[index - 1] === "--target" ? [argument] : []);
  if (!targets.length) throw new Error("Usage: bun scripts/plugin-natives.ts --target <target> [--target <target> ...]");
  for (const library of buildPluginNatives(join(import.meta.dir, ".."), targets)) console.log(library);
}
