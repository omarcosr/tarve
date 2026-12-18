import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { prebundleForBun, updateBootModules } from "./bun-prebundle";

const root = mkdtempSync(join(tmpdir(), "tarve-prebundle-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const updates = JSON.stringify(join(import.meta.dir, "src", "updates.ts"));

/** Prebundles `source` as tarve build does for this platform, runs it with TARVE_UPDATE_TRIAL set and returns what it printed. */
async function run(name: string, source: string): Promise<string> {
  const entry = join(root, `${name}.ts`);
  writeFileSync(entry, source);
  const bundle = await prebundleForBun({ entry, appEntrypoint: entry, directory: join(root, name), define: {}, updateBoot: updateBootModules(process.platform) });
  const result = spawnSync(process.execPath, [bundle], { encoding: "utf8", env: { ...process.env, TARVE_UPDATE_TRIAL: "marker" } });
  expect(result.stderr).toBe("");
  return result.stdout.trim();
}

test.skipIf(!updateBootModules(process.platform).length)("only an app that uses the update API gets the update boot, which runs before its own code", async () => {
  // An update API without a trial: no boot, the variable is the app's to see.
  expect(await run("versions", `import { compareVersions } from ${updates};\nconsole.log(process.env.TARVE_UPDATE_TRIAL, compareVersions("1.0.0", "1.0.1"));`)).toBe("marker -1");
  // confirmUpdate: the boot took the marker out of the environment before the app's first line.
  expect(await run("confirms", `import { confirmUpdate } from ${updates};\nconsole.log(process.env.TARVE_UPDATE_TRIAL ?? "gone");\nif (process.argv.includes("--confirm")) confirmUpdate();`)).toBe("gone");
}, 60_000);
