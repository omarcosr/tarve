import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { rustAppManifest, rustManifestPath } from "./rust-app";

/** Where an app's `tarve` settings come from: its package.json, or a Rust app's Cargo.toml. */
export interface AppManifest {
  /** The directory paths in the manifest are relative to. */
  root: string;
  /** The package.json, or a Rust app's Cargo.toml in its shape (rust-app.ts `rustAppManifest`). */
  manifest: Record<string, unknown>;
  /** How messages name the file: `${source} tarve.icon must be ...`. */
  source: "package.json" | "Cargo.toml [package.metadata]";
  /** The app's name when the manifest sets none (a Rust app's binary). */
  name?: string;
}

/** The nearest directory holding a package.json, from the entry file's own directory up. */
function nearestPackageRoot(entry: string): string | undefined {
  for (let directory = dirname(resolve(entry)); ; directory = dirname(directory)) {
    if (existsSync(join(directory, "package.json"))) return directory;
    if (dirname(directory) === directory) return undefined;
  }
}

/**
 * The manifest of `entry`'s app: for a Rust app (its Cargo.toml or crate directory) its Cargo
 * package, else the package.json in the directory `packageRoot` finds (default: the nearest one
 * above the entry file).
 */
export function appManifest(entry: string, packageRoot: (entry: string) => string | undefined = nearestPackageRoot): AppManifest | undefined {
  const rust = rustManifestPath(entry);
  if (rust) {
    const { root, manifest, name } = rustAppManifest(rust);
    return { root, manifest, name, source: "Cargo.toml [package.metadata]" };
  }
  const root = packageRoot(entry);
  if (root === undefined) return undefined;
  return { root, manifest: JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as Record<string, unknown>, source: "package.json" };
}
