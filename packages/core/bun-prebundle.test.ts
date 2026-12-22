import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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

test("boot modules run before the app's entry, which the bundle still holds", async () => {
  const boot = join(root, "boot.ts");
  writeFileSync(boot, `await Promise.resolve();\nconsole.log("boot");`);
  const entry = join(root, "booted.ts");
  writeFileSync(entry, `console.log("app");`);
  const bundle = await prebundleForBun({ entry, appEntrypoint: entry, directory: join(root, "booted"), define: {}, boot: [boot] });
  const result = spawnSync(process.execPath, [bundle], { encoding: "utf8" });
  expect(result.stderr).toBe("");
  expect(result.stdout.trim().split(/\r?\n/)).toEqual(["boot", "app"]);
}, 60_000);

test("an app's bundle holds no devtools code, and the inspector still loads when the app asks for it", async () => {
  // The bundle's one import left to the executable's build: no native library runs here.
  writeFileSync(join(root, "package.json"), JSON.stringify({ imports: { "#tarve/runtime": "./runtime.js" } }));
  writeFileSync(join(root, "runtime.js"), `export function nativePath() { throw new Error("no native library here"); }`);
  const entry = join(root, "inspected.ts");
  writeFileSync(entry, `import { Text, Window, createApp } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
function Counter() { return jsx(Text, { id: "count", children: "count 0" }); }
const bridge = { start(_document, onEvent) { onEvent({ type: "ready" }); }, send() {}, join() {} };
const app = createApp(() => jsx(Window, { children: jsx(Counter, {}) }), { bridge, dev: { inspector: process.argv.includes("--inspect") } });
const inspector = app[Symbol.for("tarve.inspector")];
const components = [];
const walk = node => { if (node.kind === "component") components.push(node.name); node.children.forEach(walk); };
if (inspector) walk(inspector.state.tree);
const edited = inspector?.editStyle("count", "padding", "12");
const refused = inspector && !inspector.editStyle("count", "boxShadow", "{ y: 2 }") && inspector.state.editError;
console.log(JSON.stringify(inspector ? { renders: inspector.state.commits, components, edited, refused } : null));
// Before the inspector asks this bridge, which answers nothing, for the boxes.
process.exit(0);
`);
  const bundle = await prebundleForBun({ entry, appEntrypoint: entry, directory: join(root, "inspected"), define: {} });
  const code = readFileSync(bundle, "utf8");
  // keepNames writes each function's name into the bundle that holds it.
  const devtools = ["createInspector", "InspectorView", "applyStyleEdits", "overlayNodes", "buildInspectorTree", "ComponentTracer", "attachControl"];
  expect(devtools.filter(name => code.includes(`"${name}"`))).toEqual([]);
  const launch = (...args: string[]) => {
    const result = spawnSync(process.execPath, [bundle, ...args], { encoding: "utf8" });
    expect(result.stderr).toBe("");
    return JSON.parse(result.stdout);
  };
  expect(launch()).toBeNull();
  const inspected = launch("--inspect");
  expect(inspected).toMatchObject({ renders: 1, edited: true });
  expect(inspected.components).toContain("Counter");
  expect(inspected.refused).toEqual(expect.any(String));
}, 60_000);
