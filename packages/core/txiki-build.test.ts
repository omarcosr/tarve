import { describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { release, tmpdir, totalmem, type } from "node:os";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gunzipSync } from "node:zlib";
import { bundleAndroidJs } from "./android-bundle";
import { nativePath } from "./src/bridge/runtime";
import { hostBuildTarget, targetConfig } from "./targets";
import { NODE_SHIMS, assertAvailable, bundleQuickJs, fuse, txikiPayload } from "./txiki-build";
import { Buffer as ShimBuffer } from "./txiki/shims/buffer";
import { withWindowsEncodings } from "./txiki/text-decoder";
import { utf16leResults } from "./txiki-utf16le-cases";

const txiki = process.env.TARVE_TXIKI ?? Bun.which("tjs");
const node = Bun.which("node");
// Unit-test jobs run before `build:native`; the executables need the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const u32 = (bytes: Uint8Array, offset: number) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(offset, true);

function compiledBy(host: Uint8Array, payload: Uint8Array): Uint8Array {
  const out = new Uint8Array(host.length + payload.length + 12);
  out.set(host);
  out.set(payload, host.length);
  out.set(new TextEncoder().encode("tx1k1.js"), host.length + payload.length);
  new DataView(out.buffer).setUint32(out.length - 4, host.length, true);
  return out;
}

describe("txiki.js executable layout", () => {
  test("extracts the bytecode tjs compile appended and rejects other layouts", () => {
    const host = new Uint8Array(100).fill(7);
    const payload = new Uint8Array([1, 2, 3, 4, 5]);
    expect([...txikiPayload(compiledBy(host, payload), host.length)]).toEqual([...payload]);
    expect(() => txikiPayload(compiledBy(host, payload), host.length + 1)).toThrow("Unrecognized");
  });

  test("fuses files before the payload where the prelude finds them", () => {
    const base = new Uint8Array(64).fill(9);
    const payload = new Uint8Array([42, 43]);
    const library = new TextEncoder().encode("native ".repeat(500));
    const asset = new Uint8Array([137, 80, 78, 71]);
    const exe = fuse(base, [{ name: "tarve_native.dll", data: library, gzip: true }, { name: "abc-icon.png", data: asset, gzip: false }], payload);

    expect([...exe.subarray(0, base.length)]).toEqual([...base]);
    // The prelude: tjs trailer -> payload offset -> blob header -> index -> files.
    expect(text(exe.subarray(exe.length - 12, exe.length - 4))).toBe("tx1k1.js");
    const payloadStart = u32(exe, exe.length - 4);
    expect([...exe.subarray(payloadStart, exe.length - 12)]).toEqual([...payload]);
    const header = exe.subarray(payloadStart - 16, payloadStart);
    expect(text(header.subarray(8))).toBe("TARVEBLB");
    const indexLength = u32(header, 0);
    const index = JSON.parse(text(exe.subarray(payloadStart - 16 - indexLength, payloadStart - 16))) as { name: string; offset: number; length: number; size: number; sha256: string; gzip: boolean }[];
    expect(index.map(file => file.name)).toEqual(["tarve_native.dll", "abc-icon.png"]);
    for (const [file, data] of [[index[0]!, library], [index[1]!, asset]] as const) {
      const stored = exe.subarray(file.offset, file.offset + file.length);
      const bytes = file.gzip ? gunzipSync(stored) : stored;
      expect(file.size).toBe(data.length);
      expect([...bytes]).toEqual([...data]);
      expect(file.sha256).toBe(createHash("sha256").update(data).digest("hex"));
    }
    expect(index[0]!.length).toBeLessThan(library.length);
  });
});

describe("txiki.js build guard", () => {
  test("passes bundles without placeholders and guarded Bun checks", () => {
    expect(() => assertAvailable('const a=1;typeof Bun<"u"&&Bun.main;throw new Error("needs Bun.")')).not.toThrow();
  });

  test("rejects a reachable unavailable API or an unguarded Bun global", () => {
    expect(() => assertAvailable('x=unavailable("tarve-txiki-unavailable:node:fs.watch")')).toThrow("node:fs.watch");
    expect(() => assertAvailable("await Bun.sleep(1)")).toThrow("Bun.sleep");
  });
});

/**
 * One app per way of importing node:fs, each also holding an import() of `sibling`, which reaches
 * the fs shim: esbuild then runs the shim's top level in a lazy init. `use` gets the prefix of fs's
 * names and the app's folder.
 */
function fsImportApps(dir: string, names: readonly string[], sibling: string, use: (fs: string, folder: string) => string[]): Record<string, string> {
  const forms = {
    named: [`import { ${names.join(", ")} } from "node:fs";`, ""],
    namespace: [`import * as fs from "node:fs";`, "fs."],
    default: [`import fs from "node:fs";`, "fs."],
  } as const;
  return Object.fromEntries(Object.entries(forms).map(([form, [line, fs]]) => {
    const folder = join(dir, form);
    mkdirSync(folder);
    writeFileSync(join(folder, "app.ts"), [line, `(globalThis as Record<string, unknown>).later = () => import(${JSON.stringify(sibling)});`, ...use(fs, folder)].join("\n"));
    return [form, join(folder, "app.ts")];
  }));
}

/** `app` bundled for this host's txiki.js, next to it. */
async function txikiBundle(app: string): Promise<string> {
  const root = import.meta.dirname;
  const config = targetConfig(hostBuildTarget()!);
  const { bundle } = await bundleQuickJs({ entrypoint: app }, {
    label: "txiki.js",
    prelude: join(root, "txiki/prelude.ts"),
    runtimeModule: join(root, "txiki/runtime.ts"),
    shims: Object.fromEntries(Object.entries(NODE_SHIMS).map(([name, file]) => [name, join(root, "txiki/shims", `${file}.ts`)])),
    tjs: "external",
    define: { TARVE_TXIKI_PLATFORM: JSON.stringify(config.platform), TARVE_TXIKI_ARCH: JSON.stringify(process.arch === "arm64" ? "arm64" : "x64"), TARVE_TXIKI_NATIVE_NAME: JSON.stringify(config.nativeName) },
  }, dirname(app));
  return bundle;
}

/** What the app printed, else the error it threw. */
async function outcome(command: string[]): Promise<string> {
  const child = Bun.spawn(command, { stdout: "pipe", stderr: "pipe" });
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  return stdout.trim() || (/\w*Error: .*/.exec(stderr)?.[0] ?? stderr);
}

/** `__tarveHost` (android/host.ts) as far as the app reaches it: /data/app is a directory, and the console prints to stdout. */
const ANDROID_HOST = `import { writeSync } from "node:fs";
globalThis.__tarveHost = {
  arch: "x86_64", args: [], filesDir: "/data/app", cacheDir: "/data/cache", now: () => performance.now(), env: () => ({}),
  log: (level, message) => writeSync(1, message + "\\n"),
  encode: text => new TextEncoder().encode(text), decode: bytes => new TextDecoder().decode(bytes),
  stat: path => path === "/data/app" ? [2, 0, 0] : undefined,
  watch() {}, watchRef() {}, unwatch() {},
};`;

describe("node:* shims in QuickJS bundles", () => {
  test("Android: node:fs works through named, namespace and default imports when an import() reaches its shim", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-android-shims-"));
    try {
      const apps = fsImportApps(dir, ["FSWatcher", "constants", "lstatSync", "watch"], "node:fs/promises", fs => [
        `const watcher = ${fs}watch("/data/app", () => {});`,
        `console.log(JSON.stringify([watcher instanceof ${fs}FSWatcher, ${fs}lstatSync("/data/app").isDirectory(), ${fs}constants.F_OK]));`,
        "watcher.close();",
      ]);
      const outcomes = await Promise.all(Object.entries(apps).map(async ([form, app]) => {
        const { bundle } = await bundleAndroidJs({ entrypoint: app }, {}, dirname(app));
        const run = join(dirname(app), "run.mjs");
        writeFileSync(run, `${ANDROID_HOST}\nawait import(${JSON.stringify(pathToFileURL(bundle).href)});\n`);
        return [form, await outcome([process.execPath, run])];
      }));
      expect(Object.fromEntries(outcomes)).toEqual({ named: "[true,true,0]", namespace: "[true,true,0]", default: "[true,true,0]" });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("Android: an app asking for a single instance bundles, and is the first instance", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-android-instance-"));
    try {
      const app = join(dir, "app.ts");
      writeFileSync(app, [
        `import { requestSingleInstance } from ${JSON.stringify(join(import.meta.dirname, "src/instance.ts"))};`,
        "console.log(JSON.stringify((await requestSingleInstance()).primary));",
      ].join("\n"));
      const { bundle } = await bundleAndroidJs({ entrypoint: app }, {}, dir);
      const run = join(dir, "run.mjs");
      writeFileSync(run, `${ANDROID_HOST}\nawait import(${JSON.stringify(pathToFileURL(bundle).href)});\n`);
      expect(await outcome([process.execPath, run])).toBe("true");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test.skipIf(!txiki)("txiki.js: node:fs works through named, namespace and default imports when an import() reaches its shim", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-txiki-shims-"));
    try {
      // node:os imports the fs shim.
      const apps = fsImportApps(dir, ["WriteStream", "constants", "createWriteStream"], "node:os", (fs, folder) => [
        `const stream = ${fs}createWriteStream(${JSON.stringify(join(folder, "out.txt"))});`,
        `console.log(JSON.stringify([stream instanceof ${fs}WriteStream, ${fs}constants.F_OK]));`,
        "stream.end();",
      ]);
      const outcomes = await Promise.all(Object.entries(apps).map(async ([form, app]) => [form, await outcome([txiki!, "run", await txikiBundle(app)])]));
      expect(Object.fromEntries(outcomes)).toEqual({ named: "[true,0]", namespace: "[true,0]", default: "[true,0]" });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test.skipIf(!txiki)("txiki.js: node:os names this OS and reads its memory and kernel release as Bun's node:os does", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-txiki-os-"));
    try {
      const app = join(dir, "app.ts");
      writeFileSync(app, `import os from "node:os";\nconsole.log(JSON.stringify({ type: os.type(), release: os.release(), totalmem: os.totalmem(), freemem: os.freemem() }));\n`);
      const shim = JSON.parse(await outcome([txiki!, "run", await txikiBundle(app)])) as { type: string; release: string; totalmem: number; freemem: number };
      expect({ ...shim, freemem: shim.freemem > 0 && shim.freemem <= shim.totalmem }).toEqual({ type: type(), release: release(), totalmem: totalmem(), freemem: true });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test.skipIf(!txiki)("txiki.js: node:fs writes, stats, lists and reads back a file through this OS's C runtime", async () => {
    const dir = mkdtempSync(join(tmpdir(), "tarve-txiki-fs-"));
    try {
      const data = join(dir, "data");
      mkdirSync(join(data, "inner"), { recursive: true });
      const file = join(data, "notes.txt");
      const content = "héllo ✓";
      const app = join(dir, "app.ts");
      writeFileSync(app, [
        `import { existsSync, readFileSync, readdirSync, statSync, unlinkSync, writeFileSync } from "node:fs";`,
        `const [data, file] = ${JSON.stringify([data, file])};`,
        `writeFileSync(file, ${JSON.stringify(content)});`,
        "const stat = statSync(file);",
        "const entries = readdirSync(data, { withFileTypes: true }).map(entry => [entry.name, entry.isDirectory()]).sort();",
        `const read = readFileSync(file, "utf8");`,
        "unlinkSync(file);",
        "console.log(JSON.stringify({ size: stat.size, file: stat.isFile(), folder: statSync(data).isDirectory(), recent: Math.abs(Date.now() - stat.mtimeMs) < 60_000, entries, read, gone: !existsSync(file) }));",
      ].join("\n"));
      expect(JSON.parse(await outcome([txiki!, "run", await txikiBundle(app)]))).toEqual({
        size: Buffer.byteLength(content), file: true, folder: true, recent: true, entries: [["inner", true], ["notes.txt", false]], read: content, gone: true,
      });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("txiki.js Buffer shim", () => {
  test("matches Node's Buffer for the encodings and writers the core uses", () => {
    for (const value of ["", "a", "héllo wörld ✓", "\u{1F600} emoji"]) {
      const bytes = ShimBuffer.from(value);
      expect(bytes.toString()).toBe(value);
      expect(bytes.toString("base64")).toBe(Buffer.from(value).toString("base64"));
      expect(ShimBuffer.from(bytes.toString("base64"), "base64").toString()).toBe(value);
      expect(bytes.toString("hex")).toBe(Buffer.from(value).toString("hex"));
    }
    expect(ShimBuffer.from("aGk", "base64").toString()).toBe("hi");
    const shim = ShimBuffer.alloc(12);
    const node = Buffer.alloc(12);
    for (const target of [shim, node]) {
      target.writeUInt32BE(0xdeadbeef, 0);
      target.writeUInt16LE(0x1234, 4);
      target.writeUInt32LE(7, 6);
      target.write("IH", 10, "ascii");
    }
    expect([...shim]).toEqual([...node]);
    expect([...ShimBuffer.concat([ShimBuffer.from([1, 2]), new Uint8Array([3])])]).toEqual([1, 2, 3]);
    const source = new Uint8Array([0, 1, 2, 3, 4]);
    expect([...ShimBuffer.from(source.buffer, 1, 3)]).toEqual([1, 2, 3]);
  });

  const expectedUtf16le = utf16leResults(Buffer, TextDecoder);

  /** txiki-utf16le-cases.ts's results for the shims inside `runtime`, and for its own Buffer when it has one. */
  async function utf16leIn(runtime: string[]): Promise<{ shim: unknown; own?: unknown }> {
    const dir = mkdtempSync(join(tmpdir(), "tarve-utf16le-"));
    try {
      const root = import.meta.dirname;
      const entry = join(dir, "entry.ts");
      writeFileSync(entry, [
        `import { Buffer } from ${JSON.stringify(join(root, "txiki/shims/buffer"))};`,
        `import { withWindowsEncodings } from ${JSON.stringify(join(root, "txiki/text-decoder"))};`,
        `import { utf16leResults } from ${JSON.stringify(join(root, "txiki-utf16le-cases"))};`,
        "const own = (globalThis as { Buffer?: never }).Buffer;",
        "console.log(JSON.stringify({ shim: utf16leResults(Buffer, withWindowsEncodings(TextDecoder)), own: own && utf16leResults(own, TextDecoder) }));",
      ].join("\n"));
      const built = await Bun.build({ entrypoints: [entry], outdir: dir, target: "browser", format: "esm" });
      if (!built.success) throw new AggregateError(built.logs, "The UTF-16LE check failed to bundle");
      const printed = await outcome([...runtime, built.outputs[0]!.path]);
      if (!printed.startsWith("{")) throw new Error(printed);
      return JSON.parse(printed) as { shim: unknown; own?: unknown };
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }

  test("utf16le Buffer and TextDecoder match Bun's", () => {
    expect(utf16leResults(ShimBuffer, withWindowsEncodings(TextDecoder))).toEqual(expectedUtf16le);
  });

  test.skipIf(!txiki)("utf16le Buffer and TextDecoder inside txiki.js match Bun's", async () => {
    expect((await utf16leIn([txiki!, "run"])).shim).toEqual(expectedUtf16le);
  });

  test.skipIf(!node)("utf16le Buffer and TextDecoder inside Node.js match Node's own and Bun's", async () => {
    const { shim, own } = await utf16leIn([node!]);
    expect(own).toEqual(expectedUtf16le);
    expect(shim).toEqual(expectedUtf16le);
  });
});

/** @tarve/core as the npm package lays it out (scripts/package.ts): each entry a bundle of its own, txiki.js's sources beside them. */
async function stagedCore(directory: string): Promise<void> {
  const root = resolve(import.meta.dirname, "../..");
  for (const [entry, naming] of [
    ["packages/core/src/index.ts", "index.js"],
    ["packages/core/src/jsx-runtime.ts", "jsx-runtime.js"],
    ["packages/core/src/bridge/runtime.ts", "runtime.js"],
    ["packages/core/src/embedded-assets.ts", "embedded-assets.js"],
    ["packages/core/build.ts", "build.js"],
    ["packages/core/main-thread-boot.ts", "main-thread-boot.js"],
  ] as const) {
    const result = await Bun.build({
      entrypoints: [join(root, entry)], outdir: join(directory, "dist/npm"), naming, target: "bun",
      external: ["#tarve/runtime", "#tarve/assets", "esbuild", "resedit", "typescript", "typescript/*"],
    });
    if (!result.success) throw new AggregateError(result.logs, `Could not stage ${entry}`);
  }
  cpSync(join(root, "packages/core/txiki"), join(directory, "dist/npm/txiki"), { recursive: true });
  writeFileSync(join(directory, "package.json"), JSON.stringify({
    name: "@tarve/core", version: "0.0.0", type: "module",
    exports: { ".": "./dist/npm/index.js", "./jsx-runtime": "./dist/npm/jsx-runtime.js", "./build": "./dist/npm/build.js" },
    imports: { "#tarve/runtime": "./dist/npm/runtime.js", "#tarve/assets": "./dist/npm/embedded-assets.js" },
  }));
}

// On macOS a txiki.js app runs in a Worker that lives until closed (src/main-thread.ts): it must
// end as the process does elsewhere, with main-thread-boot.js and index.js each holding their own
// copy of the core's modules, as in the npm package.
test.skipIf(!txiki || !hasNative)("txiki.js, built from @tarve/core as npm ships it, ends once its entry ran and its app closed", async () => {
  const work = join(resolve(import.meta.dirname, "../.."), "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "txiki-package-"));
  try {
    await stagedCore(directory);
    const { build } = await import(pathToFileURL(join(directory, "dist/npm/build.js")).href) as typeof import("./build");
    const apps = {
      // An entry that starts no app, as a --help path does.
      entry: `import { createApp } from "@tarve/core";\nconsole.log(typeof createApp);\n`,
      closes: [
        `import { createApp, Text, Window } from "@tarve/core";`,
        `import { jsx } from "@tarve/core/jsx-runtime";`,
        `const app = createApp(() => jsx(Window, { width: 200, height: 100, children: jsx(Text, { children: "closes" }) }), { headless: true, renderer: "cpu" });`,
        "await app.ready;",
        "app.close();",
      ].join("\n"),
    };
    const exits: Record<string, number | string> = {};
    for (const [name, source] of Object.entries(apps)) {
      writeFileSync(join(directory, `${name}.ts`), source);
      const outfile = await build({ entrypoint: join(directory, `${name}.ts`), runtime: "txiki", outfile: join(directory, `${name}${targetConfig(hostBuildTarget()!).executableSuffix}`), nativeLibrary: nativePath() });
      const child = Bun.spawn([outfile], { stdout: "ignore", stderr: "inherit" });
      const timer = setTimeout(() => child.kill(), 60_000);
      const code = await child.exited;
      clearTimeout(timer);
      exits[name] = child.signalCode ? `still running after 60 s (${child.signalCode})` : code;
    }
    expect(exits).toEqual({ entry: 0, closes: 0 });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 300_000);
