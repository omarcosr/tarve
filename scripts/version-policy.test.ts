import { describe, expect, test } from "bun:test";
import { mkdir, mkdtemp } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assertVersionsSynchronized, readProductVersions, setProductVersion } from "./version-policy";

async function fixture(): Promise<string> {
  const root = await mkdtemp(join(tmpdir(), "tarve-version-policy-"));
  await mkdir(join(root, "packages/core"), { recursive: true });
  await mkdir(join(root, "packages/protocol"), { recursive: true });
  await mkdir(join(root, "packages/react-icons"), { recursive: true });
  await mkdir(join(root, "packages/headless"), { recursive: true });
  await mkdir(join(root, "packages/svelte"), { recursive: true });
  for (const name of ["router", "ui-extra", "documents", "transitions", "test", "mcp", "update-ui", "create-tarve", "android-runtime"]) await mkdir(join(root, "packages", name), { recursive: true });
  await mkdir(join(root, "plugins/video-render"), { recursive: true });
  await mkdir(join(root, "plugins/camera/src"), { recursive: true });
  await mkdir(join(root, "plugins/camera/native"), { recursive: true });
  await mkdir(join(root, "native"), { recursive: true });
  await Bun.write(join(root, "plugins/camera/src/index.ts"), 'export const camera = definePlugin({\n  name: "@tarve/plugin-camera",\n  version: "1.2.3",\n  setup: () => ({}),\n});\n');
  await Bun.write(join(root, "plugins/camera/native/Cargo.toml"), '[package]\nname = "tarve_plugin_camera"\nversion = "1.2.3"\n\n[workspace]\n\n[dependencies]\nserde = { version = "1" }\n');
  await Bun.write(join(root, "plugins/camera/native/Cargo.lock"), 'version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.0"\n\n[[package]]\nname = "tarve_plugin_camera"\nversion = "1.2.3"\n');
  await Bun.write(join(root, "package.json"), JSON.stringify({ name: "tarve", version: "1.2.3", dependencies: { "@tarve/android-runtime": "1.2.3", esbuild: "0.25.0" } }));
  await Bun.write(join(root, "packages/android-runtime/package.json"), JSON.stringify({ name: "@tarve/android-runtime", version: "1.2.3" }));
  await Bun.write(join(root, "packages/core/package.json"), JSON.stringify({ name: "@tarve/core-internal", version: "1.2.3" }));
  await Bun.write(join(root, "packages/protocol/package.json"), JSON.stringify({ name: "@tarve/protocol", version: "1.2.3" }));
  await Bun.write(join(root, "packages/react-icons/package.json"), JSON.stringify({ name: "@tarve/react-icons", version: "1.2.3" }));
  await Bun.write(join(root, "packages/headless/package.json"), JSON.stringify({ name: "@tarve/headless", version: "1.2.3" }));
  await Bun.write(join(root, "packages/svelte/package.json"), JSON.stringify({ name: "@tarve/svelte", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "packages/router/package.json"), JSON.stringify({ name: "@tarve/router", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "packages/ui-extra/package.json"), JSON.stringify({ name: "@tarve/ui-extra", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "packages/documents/package.json"), JSON.stringify({ name: "@tarve/documents", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "packages/transitions/package.json"), JSON.stringify({ name: "@tarve/transitions", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3", "@tarve/router": "^1.2.3" } }));
  await Bun.write(join(root, "packages/test/package.json"), JSON.stringify({ name: "@tarve/test", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3", "@tarve/headless": "^1.2.3" } }));
  await Bun.write(join(root, "packages/mcp/package.json"), JSON.stringify({ name: "@tarve/mcp", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "packages/update-ui/package.json"), JSON.stringify({ name: "@tarve/update-ui", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "packages/create-tarve/package.json"), JSON.stringify({ name: "create-tarve", version: "1.2.3" }));
  await Bun.write(join(root, "plugins/video-render/package.json"), JSON.stringify({ name: "@tarve/plugin-video-render", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3", "@tarve/headless": "^1.2.3" } }));
  await Bun.write(join(root, "plugins/camera/package.json"), JSON.stringify({ name: "@tarve/plugin-camera", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
  await Bun.write(join(root, "bun.lock"), '{"workspaces":{"":{"name":"tarve","dependencies":{"@tarve/android-runtime":"1.2.3","esbuild":"0.25.0"}},"packages/android-runtime":{"name":"@tarve/android-runtime","version":"1.2.3"},"plugins/video-render":{"name":"@tarve/plugin-video-render","version":"1.2.3"},"plugins/camera":{"name":"@tarve/plugin-camera","version":"1.2.3"},"packages/core":{"name":"@tarve/core-internal","version":"1.2.3"},"packages/protocol":{"name":"@tarve/protocol","version":"1.2.3"},"packages/react-icons":{"name":"@tarve/react-icons","version":"1.2.3"},"packages/headless":{"name":"@tarve/headless","version":"1.2.3"},"packages/svelte":{"name":"@tarve/svelte","version":"1.2.3"},"packages/router":{"name":"@tarve/router","version":"1.2.3"},"packages/ui-extra":{"name":"@tarve/ui-extra","version":"1.2.3"},"packages/documents":{"name":"@tarve/documents","version":"1.2.3"},"packages/transitions":{"name":"@tarve/transitions","version":"1.2.3"},"packages/test":{"name":"@tarve/test","version":"1.2.3"},"packages/mcp":{"name":"@tarve/mcp","version":"1.2.3"},"packages/update-ui":{"name":"@tarve/update-ui","version":"1.2.3"},"packages/create-tarve":{"name":"create-tarve","version":"1.2.3"}}}');
  await Bun.write(join(root, "native/Cargo.toml"), '[package]\nname = "tarve_native"\nversion = "1.2.3"\nedition = "2024"\n\n[lib]\ncrate-type = ["cdylib"]\n');
  await Bun.write(join(root, "native/Cargo.lock"), 'version = 4\n\n[[package]]\nname = "tarve_native"\nversion = "1.2.3"\n');
  return root;
}

describe("product version policy", () => {
  test("detects drift and synchronizes every product manifest", async () => {
    const root = await fixture();
    expect(assertVersionsSynchronized(await readProductVersions(root))).toBe("1.2.3");
    const core = join(root, "packages/core/package.json");
    const manifest = await Bun.file(core).json();
    manifest.version = "1.2.4";
    await Bun.write(core, JSON.stringify(manifest));
    const drifted = await readProductVersions(root);
    expect(() => assertVersionsSynchronized(drifted)).toThrow("Product version drift");
    await setProductVersion(root, "2.0.0-beta.1");
    expect(assertVersionsSynchronized(await readProductVersions(root))).toBe("2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/svelte/package.json")).json()).peerDependencies["@tarve/core"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/test/package.json")).json()).peerDependencies["@tarve/headless"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/mcp/package.json")).json()).peerDependencies["@tarve/core"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/ui-extra/package.json")).json()).peerDependencies["@tarve/core"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/documents/package.json")).json()).peerDependencies["@tarve/core"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/transitions/package.json")).json()).peerDependencies["@tarve/router"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/update-ui/package.json")).json()).peerDependencies["@tarve/core"]).toBe("^2.0.0-beta.1");
    expect((await Bun.file(join(root, "packages/create-tarve/package.json")).json()).version).toBe("2.0.0-beta.1");
    expect((await Bun.file(join(root, "plugins/video-render/package.json")).json()).peerDependencies["@tarve/headless"]).toBe("^2.0.0-beta.1");
    const camera = await Bun.file(join(root, "plugins/camera/package.json")).json();
    expect([camera.version, camera.peerDependencies["@tarve/core"]]).toEqual(["2.0.0-beta.1", "^2.0.0-beta.1"]);
  });

  test("a plugin's definePlugin version and native crate follow the product version", async () => {
    const root = await fixture();
    const source = join(root, "plugins/camera/src/index.ts");
    await Bun.write(source, (await Bun.file(source).text()).replace('version: "1.2.3"', 'version: "1.2.2"'));
    const drifted = await readProductVersions(root);
    expect(() => assertVersionsSynchronized(drifted)).toThrow("pluginSource:camera/src/index.ts=1.2.2");
    await setProductVersion(root, "2.0.0");
    expect(await Bun.file(source).text()).toContain('version: "2.0.0"');
    expect(await Bun.file(join(root, "plugins/camera/native/Cargo.toml")).text()).toContain('[package]\nname = "tarve_plugin_camera"\nversion = "2.0.0"\n');
    const lock = await Bun.file(join(root, "plugins/camera/native/Cargo.lock")).text();
    expect([lock.includes('name = "tarve_plugin_camera"\nversion = "2.0.0"'), lock.includes('name = "serde"\nversion = "1.0.0"')]).toEqual([true, true]);
    expect(await Bun.file(join(root, "plugins/camera/native/Cargo.toml")).text()).toContain('serde = { version = "1" }');
  });

  test("official plugins under plugins/ carry the product version: manifest, bun.lock, native crate and source", async () => {
    const root = await fixture();
    await mkdir(join(root, "plugins/purchases/native"), { recursive: true });
    await mkdir(join(root, "plugins/purchases/src"), { recursive: true });
    await Bun.write(join(root, "plugins/purchases/package.json"), JSON.stringify({ name: "@tarve/plugin-purchases", version: "1.2.2", peerDependencies: { "@tarve/core": "^1.2.2" } }));
    await Bun.write(join(root, "plugins/purchases/native/Cargo.toml"), '[package]\nname = "tarve_plugin_purchases"\nversion = "1.2.1"\n\n[dependencies]\nserde_json = "1"\n');
    await Bun.write(join(root, "plugins/purchases/native/Cargo.lock"), 'version = 4\n\n[[package]]\nname = "serde_json"\nversion = "1.0.0"\n\n[[package]]\nname = "tarve_plugin_purchases"\nversion = "1.2.0"\n');
    await Bun.write(join(root, "plugins/purchases/src/index.ts"), 'export const PLUGIN_NAME = "@tarve/plugin-purchases";\nconst VERSION = "1.1.9";\n');
    const lockPath = join(root, "bun.lock");
    const lock = JSON.parse(await Bun.file(lockPath).text());
    lock.workspaces["plugins/purchases"] = { name: "@tarve/plugin-purchases", version: "1.2.2", peerDependencies: { "@tarve/core": "^1.2.2" } };
    await Bun.write(lockPath, JSON.stringify(lock, null, 2));
    const drifted = await readProductVersions(root);
    expect(() => assertVersionsSynchronized(drifted)).toThrow("plugin:purchases=1.2.2; bunPlugin:purchases=1.2.2; pluginCrate:purchases=1.2.1; pluginCrateLock:purchases=1.2.0; pluginSource:purchases/src/index.ts=1.1.9");
    await setProductVersion(root, "1.3.0");
    expect(assertVersionsSynchronized(await readProductVersions(root))).toBe("1.3.0");
    expect((await Bun.file(join(root, "plugins/purchases/package.json")).json()).peerDependencies["@tarve/core"]).toBe("^1.3.0");
    expect(JSON.parse(await Bun.file(lockPath).text()).workspaces["plugins/purchases"].peerDependencies).toEqual({ "@tarve/core": "^1.3.0" });
    expect(await Bun.file(join(root, "plugins/purchases/native/Cargo.lock")).text()).toContain('name = "serde_json"\nversion = "1.0.0"');
    expect(await Bun.file(join(root, "plugins/purchases/src/index.ts")).text()).toContain('const VERSION = "1.3.0";');
  });

  test("the version handed definePlugin follows the product version in any of a plugin's sources, not in its tests", async () => {
    const root = await fixture();
    await mkdir(join(root, "plugins/sensors/src"), { recursive: true });
    await Bun.write(join(root, "plugins/sensors/package.json"), JSON.stringify({ name: "@tarve/plugin-sensors", version: "1.2.3", peerDependencies: { "@tarve/core": "^1.2.3" } }));
    await Bun.write(join(root, "plugins/sensors/src/plugin.ts"), 'export const sensors = definePlugin({\n  name: "@tarve/plugin-sensors",\n  version: "1.2.2",\n  setup: () => ({}),\n});\n');
    const fixtureSource = 'const other = definePlugin({ name: "other", version: "1.0.0", setup() {} });\n';
    await Bun.write(join(root, "plugins/sensors/src/plugin.test.ts"), fixtureSource);
    const lockPath = join(root, "bun.lock");
    const lock = JSON.parse(await Bun.file(lockPath).text());
    lock.workspaces["plugins/sensors"] = { name: "@tarve/plugin-sensors", version: "1.2.3" };
    await Bun.write(lockPath, JSON.stringify(lock, null, 2));
    const drifted = await readProductVersions(root);
    expect(() => assertVersionsSynchronized(drifted)).toThrow(/^Product version drift: root=1\.2\.3; pluginSource:sensors\/src\/plugin\.ts=1\.2\.2$/);
    await setProductVersion(root, "1.3.0");
    expect(await Bun.file(join(root, "plugins/sensors/src/plugin.ts")).text()).toContain('version: "1.3.0"');
    expect(await Bun.file(join(root, "plugins/sensors/src/plugin.test.ts")).text()).toBe(fixtureSource);
  });

  test("@tarve/core depends on the Tarve packages it ships with at exactly its version, in package.json and bun.lock", async () => {
    const root = await fixture();
    const lockPath = join(root, "bun.lock");
    const lock = JSON.parse(await Bun.file(lockPath).text());
    lock.workspaces[""].dependencies["@tarve/android-runtime"] = "^1.2.3";
    await Bun.write(lockPath, JSON.stringify(lock, null, 2));
    const drifted = await readProductVersions(root);
    expect(() => assertVersionsSynchronized(drifted)).toThrow(/^Product version drift: root=1\.2\.3; bunCoreDependency:@tarve\/android-runtime=\^1\.2\.3$/);
    await setProductVersion(root, "1.3.0");
    expect((await Bun.file(join(root, "package.json")).json()).dependencies).toEqual({ "@tarve/android-runtime": "1.3.0", esbuild: "0.25.0" });
    expect(JSON.parse(await Bun.file(lockPath).text()).workspaces[""].dependencies).toEqual({ "@tarve/android-runtime": "1.3.0", esbuild: "0.25.0" });
    expect((await Bun.file(join(root, "packages/android-runtime/package.json")).json()).version).toBe("1.3.0");
  });

  test("keeps the Tarve peer ranges in bun.lock equal to the manifests", async () => {
    const root = await fixture();
    const lockPath = join(root, "bun.lock");
    const lock = JSON.parse(await Bun.file(lockPath).text());
    lock.workspaces["packages/svelte"].dependencies = { svelte: "^5.0.0" };
    lock.workspaces["packages/svelte"].peerDependencies = { "@tarve/core": "^1.2.3" };
    lock.workspaces["packages/test"].peerDependencies = { "@tarve/core": "^1.2.3", "@tarve/headless": "^1.2.3" };
    lock.workspaces["packages/transitions"].peerDependencies = { "@tarve/core": "^1.2.3", "@tarve/router": "^1.2.3" };
    await Bun.write(lockPath, JSON.stringify(lock, null, 2));
    await setProductVersion(root, "2.0.0");
    const workspaces = JSON.parse(await Bun.file(lockPath).text()).workspaces;
    for (const workspace of ["packages/svelte", "packages/test", "packages/transitions"]) {
      const manifest = await Bun.file(join(root, workspace, "package.json")).json();
      expect(workspaces[workspace].peerDependencies).toEqual(manifest.peerDependencies);
    }
    expect(workspaces["packages/svelte"].dependencies).toEqual({ svelte: "^5.0.0" });
  });

  test("the Rust crates and create-tarve's rust template tag carry the product version", async () => {
    const root = await fixture();
    for (const member of ["tarve", "tarve-macros", "parity"]) await mkdir(join(root, "rust", member), { recursive: true });
    await mkdir(join(root, "packages/create-tarve/templates/rust"), { recursive: true });
    await Bun.write(join(root, "rust/Cargo.toml"), '[workspace]\nresolver = "3"\nmembers = ["tarve", "tarve-macros", "parity"]\n\n[workspace.package]\nversion = "1.2.2"\nedition = "2024"\n\n[workspace.dependencies]\ntarve = { path = "tarve", version = "9.9.9" }\n');
    await Bun.write(join(root, "rust/tarve/Cargo.toml"), '[package]\nname = "tarve"\nversion.workspace = true\n');
    await Bun.write(join(root, "rust/tarve-macros/Cargo.toml"), '[package]\nname = "tarve-macros"\nversion.workspace = true\n');
    // A member with a version of its own keeps it.
    await Bun.write(join(root, "rust/parity/Cargo.toml"), '[package]\nname = "tarve-parity"\nversion = "0.0.1"\n');
    await Bun.write(join(root, "rust/Cargo.lock"), 'version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.0"\n\n[[package]]\nname = "tarve"\nversion = "1.2.2"\n\n[[package]]\nname = "tarve-macros"\nversion = "1.2.3"\n\n[[package]]\nname = "tarve-parity"\nversion = "0.0.1"\n\n[[package]]\nname = "tarve_native"\nversion = "1.2.1"\n');
    const template = join(root, "packages/create-tarve/templates/rust/template.json");
    await Bun.write(template, `${JSON.stringify({ name: "Rust", crates: { git: "https://github.com/omarcosr/tarve", tag: "v1.2.0", withoutCratesThrough: "0.17.3" }, patches: ["taffy"] }, null, 2)}\n`);
    const drifted = await readProductVersions(root);
    expect(() => assertVersionsSynchronized(drifted)).toThrow(/^Product version drift: root=1\.2\.3; rust:workspace=1\.2\.2; rustLock:tarve_native=1\.2\.1; rustLock:tarve=1\.2\.2; template:rust=1\.2\.0; template:rustLock=no copy of rust\/Cargo\.lock$/);
    const templateLock = join(root, "packages/create-tarve/templates/rust/Cargo.lock");
    await Bun.write(templateLock, "version = 4\n");
    expect((await readProductVersions(root))["template:rustLock"]).toBe("differs from rust/Cargo.lock");
    await setProductVersion(root, "1.3.0");
    expect(assertVersionsSynchronized(await readProductVersions(root))).toBe("1.3.0");
    const workspace = await Bun.file(join(root, "rust/Cargo.toml")).text();
    expect(workspace).toContain('[workspace.package]\nversion = "1.3.0"\n');
    expect(workspace).toContain('tarve = { path = "tarve", version = "9.9.9" }');
    const lock = await Bun.file(join(root, "rust/Cargo.lock")).text();
    for (const [crate, version] of [["tarve", "1.3.0"], ["tarve-macros", "1.3.0"], ["tarve_native", "1.3.0"], ["tarve-parity", "0.0.1"], ["serde", "1.0.0"]]) {
      expect(lock).toContain(`name = "${crate}"\nversion = "${version}"`);
    }
    expect((await Bun.file(template).json()).crates).toEqual({ git: "https://github.com/omarcosr/tarve", tag: "v1.3.0", withoutCratesThrough: "0.17.3" });
    // What create-tarve writes into an app made from the release: rust/Cargo.lock as it is now.
    expect(await Bun.file(templateLock).text()).toBe(lock);
    expect(await Bun.file(join(root, "native/Cargo.toml")).text()).toContain('name = "tarve_native"\nversion = "1.3.0"');
  });

  test("this repository's Rust crates and template tag are at the product version", async () => {
    const state = await readProductVersions(join(import.meta.dir, ".."));
    expect(Object.keys(state).filter(key => /^(rust|rustLock|template):/.test(key)).sort()).toEqual(expect.arrayContaining(["rust:workspace", "rustLock:tarve", "rustLock:tarve_native", "template:rust", "template:rustLock"]));
    for (const key of ["rust:workspace", "rustLock:tarve", "rustLock:tarve_native", "template:rust", "template:rustLock", "native"] as const) expect([key, state[key]]).toEqual([key, state.root]);
  });
});
