import { existsSync, readFileSync, statSync } from "node:fs";
import { basename, extname, join, parse, resolve } from "node:path";
import { hostBuildTarget, isBuildTarget, targetConfig, type BuildTarget } from "../../targets";

export function developmentLibrary(directory: string, target: BuildTarget): string | undefined {
  const manifest = join(directory, "current.json");
  if (!existsSync(manifest)) return undefined;
  const { library, target: manifestTarget } = JSON.parse(readFileSync(manifest, "utf8"));
  if (typeof library !== "string" || basename(library) !== library) throw new Error("Invalid Tarve native build manifest");
  if (manifestTarget !== undefined) {
    if (typeof manifestTarget !== "string" || !isBuildTarget(manifestTarget)) throw new Error("Invalid Tarve native build manifest");
    if (manifestTarget !== target) return undefined;
  } else {
    // Legacy manifests predate the target field. Only trust one whose
    // content-addressed filename matches the current host runtime.
    const expected = targetConfig(target).nativeName;
    const expectedExtension = extname(expected).toLowerCase();
    const expectedStem = parse(expected).name;
    const candidateExtension = extname(library).toLowerCase();
    const candidateStem = parse(library).name;
    if (candidateExtension !== expectedExtension || (candidateStem !== expectedStem && !candidateStem.startsWith(`${expectedStem}-`))) {
      return undefined;
    }
  }
  return join(directory, library);
}

/**
 * A checkout used as a package holds a debug build (`native/bin`) and a packaged one
 * (`native/<platform>`): the one built last is the current source. Loading the other would run
 * new JS against an older runtime, which ignores the options it does not know.
 */
export function newestLibrary(development: string | undefined, installed: string | undefined): string | undefined {
  if (!development || !installed) return development ?? installed;
  return statSync(development).mtimeMs >= statSync(installed).mtimeMs ? development : installed;
}

/** File resolution for development and npm installs; the app compiler embeds the native library. */
export function nativePath(): string {
  const target = hostBuildTarget();
  if (!target) throw new Error(`Unsupported native platform: ${process.platform}-${process.arch}`);
  const config = targetConfig(target);
  const name = config.nativeName;
  if (process.env.TARVE_NATIVE) return process.env.TARVE_NATIVE;
  const development = [
    resolve(import.meta.dirname, "../../../../native/bin"),
    resolve(import.meta.dirname, "../../native/bin"),
  ].map(directory => developmentLibrary(directory, target)).find((path): path is string => !!path && existsSync(path));
  const installed = [
    join(import.meta.dirname, name),
    resolve(import.meta.dirname, "../../native", config.nativeDirectory, name),
    resolve(import.meta.dirname, "../../../../native", config.nativeDirectory, name),
  ].find(path => existsSync(path));
  const found = newestLibrary(development, installed);
  if (found) return found;
  for (const directory of [resolve("native/bin")]) {
    const path = developmentLibrary(directory, target) ?? join(directory, name);
    if (existsSync(path)) return path;
  }
  throw new Error(`Tarve native library missing for ${process.platform}-${process.arch}. In the repository, run bun run build:native.`);
}
