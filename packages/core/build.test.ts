import { expect, spyOn, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { build, bunBuildSupports, hostBuildTarget, nativeDirectoryForBuildTarget, nativeRelativePath, targetConfig, trimBlocker } from "./build";
import { prebundleForBun, updateBootModules } from "./bun-prebundle";
import { bundleExecutableName } from "./macos-bundle";
import { PACKAGED_TARGETS } from "./targets";

test("public build targets map to packaged native runtime directories", () => {
  expect(nativeDirectoryForBuildTarget("windows-x64")).toBe("win32-x64");
  expect(nativeDirectoryForBuildTarget("linux-x64")).toBe("linux-x64");
  expect(nativeRelativePath("windows-x64")).toBe("native/win32-x64/tarve_native.dll");
  expect(nativeRelativePath("linux-x64")).toBe("native/linux-x64/libtarve_native.so");
  expect(hostBuildTarget("win32", "x64")).toBe("windows-x64");
  expect(hostBuildTarget("linux", "x64")).toBe("linux-x64");
  expect(hostBuildTarget("darwin", "arm64")).toBe("darwin-arm64");
  expect(nativeRelativePath("darwin-arm64")).toBe("native/darwin-arm64/libtarve_native.dylib");
  expect(hostBuildTarget("freebsd", "x64")).toBeUndefined();
});

test("npm package includes every supported native target directory", async () => {
  const metadata = await Bun.file(resolve(import.meta.dir, "../../package.json")).json() as { files?: string[] };
  const files = new Set(metadata.files ?? []);
  for (const target of PACKAGED_TARGETS) {
    expect(files.has(`native/${nativeDirectoryForBuildTarget(target)}`)).toBe(true);
  }
});

test("npm metadata publishes one tarve CLI and a Node build API", async () => {
  const metadata = await Bun.file(resolve(import.meta.dirname, "../../package.json")).json() as {
    exports: Record<string, { default: string }>;
    bin: Record<string, string>;
    dependencies: Record<string, string>;
  };
  expect(metadata.exports["./build-node"]?.default).toBe("./dist/npm/node-build.js");
  expect(Object.keys(metadata.bin)).toEqual(["tarve"]);
  expect(metadata.bin["tarve"]).toBe("./dist/npm/cli.js");
  expect(metadata.dependencies.esbuild).toBeDefined();
});

const APP = "console.log('built ' + [1, 2].map(n => n * 2).join());\n";

/** Builds a console app (it never loads the library, so any file stands in for it) and returns what each Bun.build was asked for bytecode and trim and what the executable printed. */
async function compiled(options: { aot?: boolean; trim?: boolean; bytecodeFails?: boolean; source?: string }): Promise<{ bytecode: unknown[]; trim: unknown[]; output: string }> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-build-"));
  const spy = spyOn(Bun, "build");
  const saved = process.env.TARVE_BYTECODE;
  delete process.env.TARVE_BYTECODE;
  try {
    writeFileSync(join(directory, "app.ts"), options.source ?? APP);
    writeFileSync(join(directory, "library.bin"), "library");
    if (options.bytecodeFails) spy.mockImplementationOnce(async () => ({ success: false, outputs: [], logs: [] }) as unknown as Awaited<ReturnType<typeof Bun.build>>);
    const outfile = await build({ entrypoint: join(directory, "app.ts"), outfile: join(directory, `app${targetConfig(hostBuildTarget()!).executableSuffix}`), name: "app", nativeLibrary: join(directory, "library.bin"), aot: options.aot, trim: options.trim });
    const executable = process.platform === "darwin" ? join(outfile, "Contents", "MacOS", bundleExecutableName("app")) : outfile;
    return {
      bytecode: spy.mock.calls.map(([config]) => config.bytecode),
      trim: spy.mock.calls.map(([config]) => (config.compile as { trim?: unknown } | undefined)?.trim),
      output: Bun.spawnSync([executable]).stdout.toString().trim(),
    };
  } finally {
    spy.mockRestore();
    if (saved === undefined) delete process.env.TARVE_BYTECODE;
    else process.env.TARVE_BYTECODE = saved;
    rmSync(directory, { recursive: true, force: true });
  }
}

/** What a default build asks for: --trim wherever this Bun has it. */
const trimmed = bunBuildSupports("--trim") ? true : undefined;

test("Bun executables carry bytecode, or source where Bun cannot cache the code as bytecode", async () => {
  expect(await compiled({})).toEqual({ bytecode: [true], trim: [trimmed], output: "built 2,4" });
  expect(await compiled({ bytecodeFails: true })).toEqual({ bytecode: [true, undefined], trim: [trimmed, trimmed], output: "built 2,4" });
}, 120_000);

test("trim: false keeps Bun's whole runtime", async () => {
  expect(await compiled({ trim: false })).toEqual({ bytecode: [true], trim: [undefined], output: "built 2,4" });
}, 120_000);

// Bun.build throws, before any promise, when compile.aot comes with bytecode. With aot, trim is
// only what the build asks for.
test.skipIf(!bunBuildSupports("--aot"))("--aot builds machine code without bytecode, with and without --trim", async () => {
  expect(await compiled({ aot: true })).toEqual({ bytecode: [undefined], trim: [undefined], output: "built 2,4" });
  expect(await compiled({ aot: true, trim: true })).toEqual({ bytecode: [undefined], trim: [true], output: "built 2,4" });
}, 120_000);

test.skipIf(!trimmed)("the default keeps Bun's whole runtime for an app that may call Bun.build(); --trim trims it anyway", async () => {
  const source = `${APP}if (process.argv.length > 9) await Bun.build({ entrypoints: [] });\n`;
  const log = spyOn(console, "log");
  try {
    expect(await compiled({ source })).toEqual({ bytecode: [true], trim: [undefined], output: "built 2,4" });
    expect(log.mock.calls.flat().join("\n")).toContain("Tarve: keeping Bun's whole runtime because the app may call Bun.build()");
  } finally {
    log.mockRestore();
  }
  expect(await compiled({ source, trim: true })).toEqual({ bytecode: [true], trim: [true], output: "built 2,4" });
}, 120_000);

test("trimBlocker finds every way the app may reach Bun.build() or run as bun", async () => {
  for (const code of [
    `await Bun.build({ entrypoints: [] });`,
    `Bun?.build({});`,
    `Bun["build"]({});`,
    `const { build } = Bun; build({});`,
    `const { build: b, file } = Bun; b({});`,
    `const { ...rest } = Bun; rest.build();`,
    `const k = process.argv[2]; Bun[k]({});`,
    `globalThis.Bun.build({});`,
    `globalThis["Bun"].build({});`,
    `const b = Bun; b.build({});`,
    `use(Bun);`,
    `const x = Bun || {}; x.build();`,
    `function f({ build } = Bun) { return build; } f();`,
    `import { build } from "bun"; await build({ entrypoints: [] });`,
    `import { build as b } from "bun"; export const z = b;`,
    `import * as B from "bun"; const k = process.argv[2]; B[k]();`,
    `import B from "bun"; B.build();`,
    `const m = await import("bun"); m.build();`,
    `var c = o => require(o); var { build: i } = c("bun"); i();`,
  ]) expect(await trimBlocker(code), code).toStartWith("the app may call Bun.build()");
  expect(await trimBlocker(`process.env.BUN_BE_BUN = "1";`)).toStartWith("the app may start its executable as bun (BUN_BE_BUN)");
}, 60_000);

test("trimBlocker lets ordinary uses of Bun, and @tarve/core's own, keep the default", async () => {
  for (const code of [
    `Bun.file("a").text();`,
    `await Bun.write("a", "b"); console.log(Bun.version, Bun.which("bun"));`,
    `const { file, write: w } = Bun; file("a"); w("a", "b");`,
    `Bun["file"]("a");`,
    `if (typeof Bun !== "undefined") Bun.file("x");`,
    `typeof Bun < "u" && Bun.main;`,
    `if (globalThis.Bun) await import("x");`,
    `globalThis.Bun ? a() : b();`,
    `!globalThis.Bun && a();`,
    `globalThis.Bun.stdin.stream();`,
    `const g = globalThis; const host = g.Bun ? make(g.Bun) : other();`,
    `console.log("Bun.build() is the bundler; Bun[x] too");`,
    `// Bun.build({})\nconsole.log(1);`,
    `const re = /Bun\\.build/; console.log(re);`,
    `import { file } from "bun"; file("a");`,
    `import * as B from "bun"; B.file("a");`,
    `import { build } from "bun"; console.log("unused");`,
    `const o = { build() {} }; o.build();`,
    `function f(Bun) { return Bun.build(); } f({ build() {} });`,
  ]) expect(await trimBlocker(code), code).toBeUndefined();
  // A whole app on @tarve/core: its runtime selection hands the Bun global around.
  const entry = resolve(import.meta.dir, "../../examples/counter/counter.tsx");
  const directory = mkdtempSync(join(tmpdir(), "tarve-trim-"));
  try {
    const bundle = await prebundleForBun({ entry, appEntrypoint: entry, directory, define: {}, updateBoot: updateBootModules(process.platform) });
    expect(await trimBlocker(readFileSync(bundle, "utf8"))).toBeUndefined();
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 60_000);
