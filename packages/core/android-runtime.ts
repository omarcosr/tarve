import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";

/** The npm package with the Android runtimes (<abi>/libtarve_native.so), a dependency of @tarve/core at its version. */
export const ANDROID_RUNTIME_PACKAGE = "@tarve/android-runtime";

/**
 * The directory with <abi>/libtarve_native.so that `tarve build --target android` packs:
 * TARVE_ANDROID_NATIVE, else the source checkout's native/android (`bun run build:native:android`),
 * else the @tarve/android-runtime package installed with @tarve/core. Undefined when none is there.
 * `root` is @tarve/core's root: the installed package, or the repository in a source checkout.
 */
export function androidRuntimeDirectory(env: NodeJS.ProcessEnv = process.env, root = resolve(import.meta.dirname, "../..")): string | undefined {
  if (env.TARVE_ANDROID_NATIVE !== undefined) return resolve(env.TARVE_ANDROID_NATIVE);
  const checkout = join(root, "native", "android");
  if (existsSync(checkout)) return checkout;
  try {
    return dirname(createRequire(join(root, "package.json")).resolve(`${ANDROID_RUNTIME_PACKAGE}/package.json`));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "MODULE_NOT_FOUND") return undefined;
    throw error;
  }
}
