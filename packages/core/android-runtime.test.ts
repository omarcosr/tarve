import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { androidRuntimeDirectory } from "./android-runtime";

const scratch = mkdtempSync(join(tmpdir(), "tarve-android-runtime-"));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

/** node_modules/@tarve/core and, when `runtime`, the @tarve/android-runtime it depends on beside it, as npm and Bun install them. */
function install(name: string, runtime: boolean): { core: string; runtime: string } {
  const modules = join(scratch, name, "node_modules", "@tarve");
  const core = join(modules, "core");
  const directory = join(modules, "android-runtime");
  mkdirSync(core, { recursive: true });
  writeFileSync(join(core, "package.json"), JSON.stringify({ name: "@tarve/core", version: "1.0.0", dependencies: { "@tarve/android-runtime": "1.0.0" } }));
  if (runtime) {
    mkdirSync(directory, { recursive: true });
    writeFileSync(join(directory, "package.json"), JSON.stringify({ name: "@tarve/android-runtime", version: "1.0.0", exports: { "./package.json": "./package.json" } }));
  }
  return { core, runtime: directory };
}

describe("androidRuntimeDirectory", () => {
  test("an installed @tarve/core finds the @tarve/android-runtime installed with it", () => {
    const { core, runtime } = install("installed", true);
    expect(androidRuntimeDirectory({}, core)).toBe(runtime);
  });

  test("a source checkout's native/android wins over the package, TARVE_ANDROID_NATIVE over both", () => {
    const { core } = install("checkout", true);
    mkdirSync(join(core, "native", "android"), { recursive: true });
    expect(androidRuntimeDirectory({}, core)).toBe(join(core, "native", "android"));
    expect(androidRuntimeDirectory({ TARVE_ANDROID_NATIVE: join(scratch, "own") }, core)).toBe(join(scratch, "own"));
  });

  test("none is undefined, not an error", () => {
    const { core } = install("missing", false);
    expect(androidRuntimeDirectory({}, core)).toBeUndefined();
  });
});
