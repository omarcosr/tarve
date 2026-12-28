/**
 * The Windows native library's import table (ci.yml, after the size budget): the system DLLs it
 * loads only when a feature first calls them must stay out of it, the ones it delay-loads
 * (native/crates/tarve-native-cdylib/build.rs) and the ones its own code loads (native/src/system_dll.rs).
 * A DLL in the import table loads with the library, at every app's startup, used or not.
 *
 *   bun scripts/native-imports.ts --native full,core,rich    # native/win32-x64/… as `package.ts --parts` stages it
 *
 * Writes the imported DLLs to GITHUB_STEP_SUMMARY (when set) and fails when a checked library
 * imports one of these directly.
 */
import { appendFile, readFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { hostBuildTarget, targetConfig } from "../packages/core/targets";
import { NATIVE_VARIANTS, nativeVariantPath, variantFeatures } from "../packages/core/native-features";
import { importedDlls } from "../packages/core/windows-executable";

/** Loaded on first use only (native/crates/tarve-native-cdylib/build.rs delay-loads them). */
const DELAY_LOADED = ["dxgi.dll", "uiautomationcore.dll", "oleaut32.dll", "shell32.dll", "winhttp.dll", "iphlpapi.dll", "opengl32.dll", "advapi32.dll"];
/** Loaded by Tarve's own code when a feature first calls them (native/src/system_dll.rs), or not at
 * all (propsys: the jump list reads its titles itself). crypt32 too where `net` is off (rustls's
 * platform verifier imports it). */
const SELF_LOADED = ["d3d11.dll", "dcomp.dll", "propsys.dll", "coremessaging.dll", "dbghelp.dll", "mfplat.dll", "mfreadwrite.dll"];

const root = resolve(import.meta.dir, "..");
const { values } = parseArgs({ args: process.argv.slice(2), options: { native: { type: "string" } } });
if (!values.native) throw new Error("usage: bun scripts/native-imports.ts --native <parts>");
const target = hostBuildTarget();
if (!target || targetConfig(target).platform !== "win32") throw new Error(`No Windows native target on ${process.platform}-${process.arch}.`);
const config = targetConfig(target);
const directory = join(root, "native", config.nativeDirectory);

const failures: string[] = [];
const lines = ["| library | imported DLLs |", "| --- | --- |"];
for (const part of values.native.split(",").map(part => part.trim()).filter(Boolean)) {
  const name = `${config.nativeDirectory} ${part}`;
  const variant = NATIVE_VARIANTS.find(variant => variant.name === part);
  if (part !== "full" && !variant) throw new Error(`Unknown native part: ${part}. Expected full or one of ${NATIVE_VARIANTS.map(variant => variant.name).join(", ")}.`);
  // The full library has every feature, `net` among them.
  const net = !variant || variantFeatures(variant, config.platform).includes("net");
  const selfLoaded = net ? SELF_LOADED : [...SELF_LOADED, "crypt32.dll"];
  const dlls = importedDlls(await readFile(variant ? nativeVariantPath(directory, part, config.nativeName) : join(directory, config.nativeName)));
  const delayed = dlls.filter(dll => DELAY_LOADED.includes(dll));
  const loaded = dlls.filter(dll => selfLoaded.includes(dll));
  lines.push(`| ${name} | ${dlls.map(dll => delayed.includes(dll) || loaded.includes(dll) ? `${dll} :x:` : dll).join(", ")} |`);
  if (delayed.length) failures.push(`${name} imports ${delayed.join(", ")} directly, so every app loads it at startup. Delay-load it (native/crates/tarve-native-cdylib/build.rs).`);
  if (loaded.length) failures.push(`${name} imports ${loaded.join(", ")} directly, so every app loads it at startup. Load it on first call (native/src/system_dll.rs).`);
}

const markdown = ["## Native imports", "", ...lines, "", ...failures.map(line => `- :x: ${line}`), ""].join("\n");
if (process.env.GITHUB_STEP_SUMMARY) await appendFile(process.env.GITHUB_STEP_SUMMARY, markdown + "\n");
console.log(markdown);
for (const line of failures) console.log(`::error title=Native imports::${line}`);
if (failures.length) process.exit(1);
