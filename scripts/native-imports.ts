/**
 * The Windows native library's import table (ci.yml, after the size budget): the system DLLs it
 * loads only when a feature first calls them (delay loading, native/build.rs) must stay out of it.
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
import { nativeVariantPath } from "../packages/core/native-features";

/** Loaded on first use only (native/build.rs delay-loads them). */
const DELAY_LOADED = ["d3d11.dll", "dxgi.dll", "dcomp.dll", "uiautomationcore.dll", "oleaut32.dll", "shell32.dll", "winhttp.dll", "iphlpapi.dll", "propsys.dll"];

/** The DLLs named in a PE image's import table (not its delay-load table), lower-cased. */
function importedDlls(image: Buffer): string[] {
  const header = image.readUInt32LE(0x3c);
  if (image.readUInt32LE(header) !== 0x4550) throw new Error("not a PE image");
  const sections = image.readUInt16LE(header + 6);
  const optional = header + 24;
  const directories = optional + (image.readUInt16LE(optional) === 0x20b ? 112 : 96);
  const sectionTable = optional + image.readUInt16LE(header + 20);
  const offset = (rva: number) => {
    for (let index = 0; index < sections; index++) {
      const section = sectionTable + index * 40;
      const start = image.readUInt32LE(section + 12);
      if (rva >= start && rva < start + image.readUInt32LE(section + 16)) return rva - start + image.readUInt32LE(section + 20);
    }
    throw new Error(`RVA 0x${rva.toString(16)} is in no section`);
  };
  const table = image.readUInt32LE(directories + 8);
  if (!table) throw new Error("no import table");
  const dlls = new Set<string>();
  for (let descriptor = offset(table); image.readUInt32LE(descriptor + 12); descriptor += 20) {
    const name = offset(image.readUInt32LE(descriptor + 12));
    dlls.add(image.toString("latin1", name, image.indexOf(0, name)).toLowerCase());
  }
  return [...dlls];
}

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
  const dlls = importedDlls(await readFile(part === "full" ? join(directory, config.nativeName) : nativeVariantPath(directory, part, config.nativeName)));
  const direct = dlls.filter(dll => DELAY_LOADED.includes(dll));
  lines.push(`| ${name} | ${dlls.map(dll => direct.includes(dll) ? `${dll} :x:` : dll).join(", ")} |`);
  if (direct.length) failures.push(`${name} imports ${direct.join(", ")} directly, so every app loads it at startup. Delay-load it (native/build.rs).`);
}

const markdown = ["## Native imports", "", ...lines, "", ...failures.map(line => `- :x: ${line}`), ""].join("\n");
if (process.env.GITHUB_STEP_SUMMARY) await appendFile(process.env.GITHUB_STEP_SUMMARY, markdown + "\n");
console.log(markdown);
for (const line of failures) console.log(`::error title=Native imports::${line}`);
if (failures.length) process.exit(1);
