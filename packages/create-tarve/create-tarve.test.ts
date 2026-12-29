import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
// index.js is JavaScript, which the type check does not read (no allowJs): its exports as this test uses them, as scripts/link-order.ts takes them.
const { compareVersions, rustSources } = await import(new URL("./index.js", import.meta.url).href) as {
  compareVersions(a: string, b: string): number;
  rustSources(patches: string[], tarvePath: string | undefined, crates: { git: string; tag: string; withoutCratesThrough: string } | undefined): { dependency: string; patches: string };
};

const here = import.meta.dir;
const repo = resolve(here, "../..");
const cli = join(here, "index.js");
const VERSION = (JSON.parse(readFileSync(join(here, "package.json"), "utf8")) as { version: string }).version;
const templates: string[] = ["basic", "tailwind", "svelte", "tray"];
const hasNode = spawnSync("node", ["--version"], { encoding: "utf8" }).status === 0;
const typescript = join(repo, "node_modules/typescript/bin/tsc");
let root = "";
let declarationsDir = "";

beforeAll(() => { root = mkdtempSync(join(tmpdir(), "create-tarve-")); });
afterAll(() => { if (root) rmSync(root, { recursive: true, force: true }); });

function run(args: string[], options: { runtime?: string; input?: string; cwd?: string; env?: Record<string, string> } = {}) {
  const result = spawnSync(options.runtime ?? process.execPath, [cli, ...args], {
    cwd: options.cwd ?? root,
    input: options.input ?? "",
    encoding: "utf8",
    env: { ...process.env, npm_config_user_agent: "", ...options.env },
    timeout: 60_000,
  });
  return { code: result.status, stdout: result.stdout ?? "", stderr: result.stderr ?? "", error: result.error };
}

function files(dir: string, prefix = ""): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap(entry =>
    entry.isDirectory() ? files(join(dir, entry.name), `${prefix}${entry.name}/`) : [`${prefix}${entry.name}`]).sort();
}

/** The declarations the @tarve/core package ships, emitted from the workspace as scripts/package.ts does. */
function workspaceDeclarations(): string {
  if (!declarationsDir) {
    const out = join(root, "declarations");
    const emit = spawnSync(process.execPath, [typescript, "-p", join(repo, "tsconfig.package.json"), "--outDir", out], { encoding: "utf8", timeout: 120_000 });
    expect(`${emit.stdout}${emit.stderr}`.trim()).toBe("");
    expect(emit.status).toBe(0);
    declarationsDir = out.replaceAll("\\", "/");
  }
  return declarationsDir;
}

/**
 * Writes `file`, the scaffolded tsconfig.json pointed at the workspace instead of a published @tarve/core: at its
 * sources, or at `declarations`. Typechecks take the declarations, as an app does: the sources import with `.ts`
 * extensions, which only the workspace's own tsconfig allows.
 */
function linkToWorkspace(dir: string, template: string, file: string, declarations?: string): string {
  const config = JSON.parse(readFileSync(join(dir, "tsconfig.json"), "utf8"));
  const p = (path: string) => join(repo, path).replaceAll("\\", "/");
  const [packages, extension] = declarations ? [declarations, ".d.ts"] : [p("packages"), ".ts"];
  config.compilerOptions.types = ["bun"];
  config.compilerOptions.typeRoots = [p("node_modules/@types")];
  config.compilerOptions.paths = {
    "@tarve/core": [`${packages}/core/src/index${extension}`],
    "@tarve/core/*": [`${packages}/core/src/*`],
    "@tarve/protocol": [`${packages}/protocol/src/index${extension}`],
    "@tarve/svelte": [p("packages/svelte/src/index.ts")],
    "@tarve/svelte/*": [p("packages/svelte/src/*")],
  };
  config.include = [...config.include, p("packages/core/src/assets.d.ts"), ...(template === "svelte" ? [p("packages/svelte/src/elements.d.ts")] : [])];
  writeFileSync(join(dir, file), JSON.stringify(config, null, 2));
  return join(dir, file);
}

describe.each(templates)("template %s", template => {
  const name = `My ${template} App`;
  let dir = "";

  test("scaffolds with flags", () => {
    dir = join(root, name);
    const result = run([name, "--template", template, "--runtime", "bun", "--yes"]);
    expect(result.stderr).toBe("");
    expect(result.code).toBe(0);
    expect(result.stdout).toContain("Next steps:");
    expect(result.stdout).toContain(`cd "${name}"`);
    expect(result.stdout).toContain("bun install");
    expect(result.stdout).toContain("bun run dev");

    const list = files(dir);
    const entry = template === "svelte" ? "app.ts" : "app.tsx";
    for (const file of [".gitignore", "README.md", "package.json", "tsconfig.json", entry]) expect(list).toContain(file);
    if (template === "svelte") expect(list).toEqual(expect.arrayContaining(["App.svelte", "bunfig.toml"]));
    if (template === "tray") expect(list).toContain("assets/icon.png");
    for (const file of list.filter(file => !file.endsWith(".png"))) {
      expect(readFileSync(join(dir, file), "utf8")).not.toMatch(/__(APP_NAME|APP_TITLE|TARVE_VERSION|RUNTIME|ENTRY)__/);
    }

    const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
    expect(pkg.name).toBe(`my-${template}-app`);
    expect(pkg.tarve.name).toBe(`My ${template[0].toUpperCase()}${template.slice(1)} App`);
    expect(pkg.dependencies["@tarve/core"]).toBe(`^${VERSION}`);
    expect(pkg.scripts).toMatchObject({
      dev: `tarve dev ${entry} --runtime bun`,
      start: `tarve run ${entry} --runtime bun`,
      build: `tarve build ${entry} --runtime bun`,
    });
    if (template === "svelte") expect(pkg.dependencies["@tarve/svelte"]).toBe(`^${VERSION}`);
    if (template === "tray") expect(pkg.tarve.icon).toBe("assets/icon.png");
    const tsconfig = JSON.parse(readFileSync(join(dir, "tsconfig.json"), "utf8"));
    expect(tsconfig.compilerOptions).toMatchObject({ jsx: "react-jsx", jsxImportSource: "@tarve/core", moduleResolution: "Bundler", strict: true });
    expect(tsconfig.compilerOptions.types).toEqual(expect.arrayContaining(["bun", "@tarve/core/assets"]));
    expect(readFileSync(join(dir, template === "svelte" ? "App.svelte" : entry), "utf8")).toContain(pkg.tarve.name);
  });

  // `npx create-tarve` and `bunx create-tarve` must write byte-identical projects for either --runtime.
  test.skipIf(!hasNode)("Node.js and Bun write the same project", () => {
    const scaffoldWith = (launcher: string, runtime: string) => {
      const parent = join(root, `${launcher === "node" ? "node" : "bun"}-${runtime}-${template}`);
      mkdirSync(parent, { recursive: true });
      const result = run([name, "--template", template, "--runtime", runtime, "--yes"], { runtime: launcher, cwd: parent });
      expect(result.stderr).toBe("");
      expect(result.code).toBe(0);
      return join(parent, name);
    };
    for (const runtime of ["bun", "node"]) {
      const bun = runtime === "bun" ? dir : scaffoldWith(process.execPath, runtime);
      const node = scaffoldWith("node", runtime);
      expect(files(node)).toEqual(files(bun));
      for (const file of files(bun)) expect(readFileSync(join(node, file)).equals(readFileSync(join(bun, file)))).toBe(true);
      expect(JSON.parse(readFileSync(join(node, "package.json"), "utf8")).engines).toEqual(runtime === "bun" ? { bun: ">=1.4.0" } : { node: ">=26.10.0" });
    }
  });

  test("typechecks against the workspace (tsc --noEmit)", () => {
    const config = linkToWorkspace(dir, template, "tsconfig.typecheck.json", workspaceDeclarations());
    const tsc = spawnSync(process.execPath, [typescript, "--noEmit", "-p", config], { encoding: "utf8", timeout: 120_000 });
    expect(`${tsc.stdout}${tsc.stderr}`.trim()).toBe("");
    expect(tsc.status).toBe(0);
  }, 120_000);

  test("bundles the entry against the workspace (Bun.build)", async () => {
    linkToWorkspace(dir, template, "tsconfig.json");
    const plugins = [];
    if (template === "svelte") {
      const { sveltePlugin } = await import("../svelte/src/plugin.ts");
      plugins.push(sveltePlugin());
    }
    const entry = join(dir, template === "svelte" ? "app.ts" : "app.tsx");
    const output = await Bun.build({ entrypoints: [entry], target: "bun", tsconfig: join(dir, "tsconfig.json"), plugins, throw: false } as Parameters<typeof Bun.build>[0]);
    expect(output.logs.filter(log => log.level === "error").map(String)).toEqual([]);
    expect(output.success).toBe(true);
  }, 120_000);
});

describe("cli", () => {
  test("refuses a non-empty directory without --force", () => {
    const dir = join(root, "busy");
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "keep.txt"), "mine");
    const refused = run(["busy", "--template", "basic", "--yes"]);
    expect(refused.code).toBe(1);
    expect(refused.stderr).toContain("not empty");
    expect(existsSync(join(dir, "package.json"))).toBe(false);

    const forced = run(["busy", "--template", "basic", "--yes", "--force"]);
    expect(forced.code).toBe(0);
    expect(existsSync(join(dir, "package.json"))).toBe(true);
    expect(readFileSync(join(dir, "keep.txt"), "utf8")).toBe("mine");
  });

  test("rejects unknown templates, runtimes and options", () => {
    expect(run(["x", "--template", "nope", "--yes"]).stderr).toContain("unknown template");
    expect(run(["x", "--runtime", "deno", "--yes"]).stderr).toContain("unknown runtime");
    expect(run(["x", "--wat"]).code).toBe(1);
    expect(existsSync(join(root, "x"))).toBe(false);
  });

  test("prompts for the missing answers (readline)", () => {
    const result = run([], { input: "prompted-app\n2\n2\n" });
    expect(result.stderr).toBe("");
    expect(result.code).toBe(0);
    expect(result.stdout).toContain("Template:");
    expect(result.stdout).toContain("Runtime:");
    const pkg = JSON.parse(readFileSync(join(root, "prompted-app", "package.json"), "utf8"));
    expect(pkg.name).toBe("prompted-app");
    expect(pkg.scripts.dev).toBe("tarve dev app.tsx --runtime node");
    expect(readFileSync(join(root, "prompted-app", "app.tsx"), "utf8")).toContain('class="');
    expect(result.stdout).toContain("npm install");
  });

  test("--yes uses defaults and the launching package manager", () => {
    const result = run(["--yes"], { cwd: mkdtempSync(join(root, "defaults-")), env: { npm_config_user_agent: "bun/1.4.3 npm/? node/v24 win32 x64" } });
    expect(result.code).toBe(0);
    expect(result.stdout).toContain("(basic, bun)");
    expect(result.stdout).toContain("cd tarve-app");
  });

  test("help and version", () => {
    expect(run(["--help"]).stdout).toContain("--template");
    expect(run(["--version"]).stdout.trim()).toBe(VERSION);
  });

  const node = spawnSync("node", ["--version"], { encoding: "utf8" });
  test.skipIf(node.status !== 0)("runs under Node.js", () => {
    const result = run(["node-app", "--template", "tailwind", "--runtime", "node", "--yes"], { runtime: "node" });
    expect(result.stderr).toBe("");
    expect(result.code).toBe(0);
    expect(result.stdout).toContain("npm run dev");
    const pkg = JSON.parse(readFileSync(join(root, "node-app", "package.json"), "utf8"));
    expect(pkg.devDependencies["@types/node"]).toBeDefined();
    expect(pkg.engines.node).toBe(">=26.10.0");
    const tsconfig = JSON.parse(readFileSync(join(root, "node-app", "tsconfig.json"), "utf8"));
    expect(tsconfig.compilerOptions.types[0]).toBe("node");
  });
});

describe("template rust", () => {
  const cargo = spawnSync("cargo", ["--version"], { encoding: "utf8" }).status === 0;
  /** native/Cargo.toml's [patch.crates-io]: what the app's workspace must repeat, but QuickJS's (only the JS runtime builds it). */
  const nativePatches = Object.keys((Bun.TOML.parse(readFileSync(join(repo, "native", "Cargo.toml"), "utf8")) as { patch: { "crates-io": object } }).patch["crates-io"])
    .filter(name => name !== "rquickjs-sys");
  const rust = JSON.parse(readFileSync(join(here, "templates", "rust", "template.json"), "utf8")) as Record<string, unknown>;

  test("a Cargo project from a checkout: no package.json, the runtime's patches, the release profile, the counter", () => {
    const result = run(["Rusty App", "--template", "rust", "--tarve-path", repo, "--yes"]);
    expect(result.stderr).toBe("");
    expect(result.code).toBe(0);
    expect(result.stdout).toContain("(rust)");
    expect(result.stdout).toContain("cargo run");
    // No package.json: the tarve command has to come from a global @tarve/core (or npx/bunx naming it).
    expect(result.stdout).toContain("npm install -g @tarve/core");
    const dir = join(root, "Rusty App");
    // A checkout on Windows may hold CRLF.
    const text = (file: string) => readFileSync(join(dir, file), "utf8").replaceAll("\r\n", "\n");
    expect(files(dir)).toEqual([".cargo/config.toml", ".gitignore", "Cargo.lock", "Cargo.toml", "README.md", "src/main.rs"]);
    expect(readFileSync(join(dir, "README.md"), "utf8")).toContain("`bun add -g @tarve/core`");
    // Tarve's tested versions: the checkout's lock.
    expect(readFileSync(join(dir, "Cargo.lock"), "utf8")).toBe(readFileSync(join(repo, "rust", "Cargo.lock"), "utf8"));
    const manifest = Bun.TOML.parse(readFileSync(join(dir, "Cargo.toml"), "utf8")) as Record<string, any>;
    expect(manifest.package.name).toBe("rusty-app");
    expect(manifest.package.metadata.tarve.name).toBe("Rusty App");
    // The installer table tarve package --format setup asks for is there to uncomment.
    expect(manifest.package.metadata.tarve.installer).toBeUndefined();
    expect(text("Cargo.toml")).toContain("\n# [package.metadata.tarve.installer]\n");
    // Loading Windows' DLLs from System32 alone is opt-in for cargo run: an app importing a DLL beside it would not start.
    const cargoConfig = Bun.TOML.parse(readFileSync(join(dir, ".cargo", "config.toml"), "utf8")) as Record<string, any>;
    expect(cargoConfig.target["x86_64-pc-windows-msvc"].rustflags).toEqual(["-C", "target-feature=+crt-static"]);
    expect(text(".cargo/config.toml")).toContain('\n# rustflags = ["-C", "target-feature=+crt-static", "-C", "link-arg=/DEPENDENTLOADFLAG:0x800"]\n');
    const at = (path: string) => ({ path: join(repo, path).replaceAll("\\", "/") });
    expect(manifest.dependencies.tarve).toEqual(at("rust/tarve"));
    expect(Object.keys(manifest.patch["crates-io"]).sort()).toEqual([...nativePatches].sort());
    for (const name of nativePatches) expect(manifest.patch["crates-io"][name]).toEqual(at(`native/vendor/${name}`));
    expect(manifest.workspace).toEqual({});
    expect(manifest.profile.release).toEqual({ lto: "fat", "codegen-units": 1, strip: true });
    // Aborting on a panic (a smaller executable, nothing catches a panic) is opt-in.
    expect(text("Cargo.toml")).toContain('\n# panic = "abort"\n');
    // The workspace's per-package settings are for its own members (tarve-parity), not an app.
    const { package: _members, ...workspaceDev } = (Bun.TOML.parse(readFileSync(join(repo, "rust", "Cargo.toml"), "utf8")) as { profile: { dev: Record<string, unknown> } }).profile.dev;
    expect(manifest.profile.dev).toEqual(workspaceDev);
    const main = readFileSync(join(dir, "src", "main.rs"), "utf8");
    expect(main).toContain('<Window title="Rusty App">');
    expect(main).toContain('"Incrementar"');
    expect(main).toContain("tarve::run(App);");
    if (cargo) {
      const metadata = spawnSync("cargo", ["metadata", "--format-version", "1", "--no-deps", "--manifest-path", join(dir, "Cargo.toml")], { encoding: "utf8", timeout: 60_000 });
      expect(metadata.status).toBe(0);
      expect(JSON.parse(metadata.stdout).packages[0].metadata.tarve.name).toBe("Rusty App");
    }
  });

  test("a title is escaped for TOML and Rust", () => {
    const result = run(["rust-title", "--template", "rust", "--title", 'Say "hi"', "--tarve-path", repo, "--yes"]);
    expect(result.code).toBe(0);
    const manifest = Bun.TOML.parse(readFileSync(join(root, "rust-title", "Cargo.toml"), "utf8")) as Record<string, any>;
    expect(manifest.package.metadata.tarve.name).toBe('Say "hi"');
    expect(readFileSync(join(root, "rust-title", "src", "main.rs"), "utf8")).toContain('<Window title="Say \\"hi\\"">');
  });

  test("without --tarve-path the crates come from the git tag of the release create-tarve ships with, never from one without rust/", () => {
    const crates = rust.crates as { git: string; tag: string; withoutCratesThrough: string };
    // scripts/version-policy.ts keeps the tag at the product version.
    expect(crates.tag).toBe(`v${VERSION}`);
    const git = (tag: string) => ({ git: "https://github.com/omarcosr/tarve", tag });
    const later = rustSources(["taffy"], undefined, { ...crates, tag: "v0.18.0" });
    expect(Bun.TOML.parse(`tarve = ${later.dependency}\n${later.patches}`)).toEqual({ tarve: git("v0.18.0"), taffy: git("v0.18.0") });
    for (const tag of ["v0.17.3", "v0.17.3-rc.1", "v0.9.0"]) {
      expect(() => rustSources(["taffy"], undefined, { ...crates, tag })).toThrow(`no release up to v${crates.withoutCratesThrough} has the Rust crates`);
    }
    if (compareVersions(VERSION, crates.withoutCratesThrough) <= 0) {
      const refused = run(["rust-git", "--template", "rust", "--yes"]);
      expect(refused.code).toBe(1);
      expect(refused.stderr).toContain("Pass --tarve-path <a Tarve checkout>");
      expect(existsSync(join(root, "rust-git"))).toBe(false);
    } else {
      expect(run(["rust-git", "--template", "rust", "--yes"]).code).toBe(0);
      expect((Bun.TOML.parse(readFileSync(join(root, "rust-git", "Cargo.toml"), "utf8")) as Record<string, any>).dependencies.tarve).toEqual(git(crates.tag));
      // The lock the release copied from rust/Cargo.lock (scripts/version-policy.ts).
      expect(readFileSync(join(root, "rust-git", "Cargo.lock"), "utf8")).toBe(readFileSync(join(here, "templates", "rust", "Cargo.lock"), "utf8"));
    }
  });

  test("SemVer precedence: numbers, then a prerelease before its release", () => {
    expect(compareVersions("0.18.0", "0.17.3")).toBeGreaterThan(0);
    expect(compareVersions("0.17.3", "0.17.3")).toBe(0);
    expect(compareVersions("0.17.10", "0.17.9")).toBeGreaterThan(0);
    expect(compareVersions("0.18.0-alpha.1", "0.17.3")).toBeGreaterThan(0);
    expect(compareVersions("0.17.3-beta", "0.17.3")).toBeLessThan(0);
    expect(compareVersions("1.0.0-alpha.2", "1.0.0-alpha.10")).toBeLessThan(0);
    expect(compareVersions("1.0.0-alpha", "1.0.0-alpha.1")).toBeLessThan(0);
    expect(compareVersions("1.0.0+build.5", "1.0.0")).toBe(0);
  });

  test("the template's patch list is native/Cargo.toml's [patch.crates-io] but QuickJS's, as rust/Cargo.toml's", () => {
    const native = (Bun.TOML.parse(readFileSync(join(repo, "native", "Cargo.toml"), "utf8")) as { patch: { "crates-io": Record<string, { path?: string }> } }).patch["crates-io"];
    // The template points each at <checkout>/native/vendor/<name>: native's must sit there.
    expect(Object.fromEntries(Object.entries(native).map(([name, source]) => [name, source.path]))).toEqual(Object.fromEntries([...nativePatches, "rquickjs-sys"].map(name => [name, `vendor/${name}`])));
    expect([...rust.patches as string[]].sort()).toEqual([...nativePatches].sort());
    const workspace = (Bun.TOML.parse(readFileSync(join(repo, "rust", "Cargo.toml"), "utf8")) as { patch: { "crates-io": Record<string, { path?: string }> } }).patch["crates-io"];
    expect(Object.fromEntries(Object.entries(workspace).map(([name, source]) => [name, source.path]))).toEqual(Object.fromEntries(nativePatches.map(name => [name, `../native/vendor/${name}`])));
  });

  test("--runtime is refused, as is --tarve-path for a JavaScript template or a folder that is no checkout", () => {
    expect(run(["r1", "--template", "rust", "--runtime", "bun", "--yes"]).stderr).toContain("--runtime is for JavaScript templates");
    expect(run(["r2", "--template", "basic", "--tarve-path", repo, "--yes"]).stderr).toContain("--tarve-path is for the rust template");
    expect(run(["r3", "--template", "rust", "--tarve-path", root, "--yes"]).stderr).toContain("is not a Tarve checkout");
  });
});
