// The official plugins (plugins/<name>, published as @tarve/plugin-<name>) and their native
// libraries: each plugin's package.json `tarve.native` lists a library per target, which its
// `build:native` script builds into place (`--target <target>`, repeatable). A release builds each
// target's libraries where that target builds (release.yml: Windows in scripts/release.ts, Linux
// and Android in jobs of their own that `--stage` them for it) and packs them with the plugins.
//
//   bun scripts/plugin-natives.ts --target android-arm64 --target android-x64 [--stage <directory>]
//
// --stage copies each library built to <directory>/<plugin>/<its tarve.native path>: unpacked into
// plugins/, a workflow artifact puts them where their plugins pack them.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

export interface OfficialPlugin {
  /** npm name (`@tarve/plugin-purchases`). */
  name: string;
  directory: string;
  /** Library paths (relative to the package) by target, from `tarve.native`. */
  native: Record<string, string>;
  scripts: Record<string, string>;
}

export function officialPlugins(root: string): OfficialPlugin[] {
  const plugins = join(root, "plugins");
  if (!existsSync(plugins)) return [];
  return readdirSync(plugins).sort().flatMap(entry => {
    const directory = join(plugins, entry);
    const path = join(directory, "package.json");
    if (!existsSync(path)) return [];
    const manifest = JSON.parse(readFileSync(path, "utf8")) as { name: string; scripts?: Record<string, string>; tarve?: { native?: Record<string, string> } };
    return [{ name: manifest.name, directory, native: manifest.tarve?.native ?? {}, scripts: manifest.scripts ?? {} }];
  });
}

/** Builds the libraries `plugins` declare for `targets`; returns the paths built. */
export function buildPluginNatives(root: string, targets: readonly string[], plugins: readonly OfficialPlugin[] = officialPlugins(root)): string[] {
  const built: string[] = [];
  for (const plugin of plugins) {
    const wanted = targets.filter(target => plugin.native[target]);
    if (!wanted.length) continue;
    if (!plugin.scripts["build:native"]) throw new Error(`${plugin.name} declares native libraries but no build:native script`);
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
  const root = join(import.meta.dir, "..");
  const args = process.argv.slice(2);
  const option = (name: string) => args.flatMap((argument, index) => args[index - 1] === name ? [argument] : []);
  const targets = option("--target");
  const [stage] = option("--stage");
  if (!targets.length) throw new Error("Usage: bun scripts/plugin-natives.ts --target <target> [--target <target> ...] [--stage <directory>]");
  for (const library of buildPluginNatives(root, targets)) {
    if (stage) {
      const staged = join(resolve(stage), relative(join(root, "plugins"), library));
      mkdirSync(dirname(staged), { recursive: true });
      copyFileSync(library, staged);
    }
    console.log(library);
  }
}
