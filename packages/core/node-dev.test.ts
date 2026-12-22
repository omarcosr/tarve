import { expect, test } from "bun:test";
import { spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { bundleNode, bunDevBuild, devRebuilds } from "./node-dev";
import { hostBuildTarget, targetConfig } from "./targets";
import { nativePath } from "./src/bridge/runtime";

const root = resolve(import.meta.dirname, "../..");
const node = Bun.which("node");
const version = node ? Bun.spawnSync([node, "--version"]).stdout.toString().trim() : "";
const nodeSupported = /^v(?:2[7-9]|[3-9]\d)\.|^v26\.(?:1\d|[2-9]\d)\./.test(version);
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const supported = hasNative && nodeSupported;

async function stagedPackage(directory: string): Promise<void> {
  const entries = [
    ["packages/core/src/index.ts", "index.js"],
    ["packages/core/src/jsx-runtime.ts", "jsx-runtime.js"],
    ["packages/core/src/bridge/runtime.ts", "runtime.js"],
    ["packages/core/src/embedded-assets.ts", "embedded-assets.js"],
    ["packages/core/cli.ts", "cli.js"],
    ["packages/core/main-thread-boot.ts", "main-thread-boot.js"],
  ];
  for (const [entry, naming] of entries) {
    const result = await Bun.build({
      entrypoints: [join(root, entry)], outdir: join(directory, "dist/npm"), naming,
      target: entry.endsWith("cli.ts") ? "node" : "bun",
      external: ["#tarve/runtime", "#tarve/assets", "esbuild", "resedit"],
    });
    if (!result.success) throw new AggregateError(result.logs, `Could not stage ${entry}`);
  }
  const target = hostBuildTarget();
  if (!target) throw new Error("Unsupported native target");
  const config = targetConfig(target);
  const native = join(directory, "native", config.nativeDirectory);
  mkdirSync(native, { recursive: true });
  copyFileSync(nativePath(), join(native, config.nativeName));
  writeFileSync(join(directory, "package.json"), JSON.stringify({
    name: "@tarve/core", type: "module",
    exports: { ".": "./dist/npm/index.js", "./jsx-runtime": "./dist/npm/jsx-runtime.js" },
    imports: { "#tarve/runtime": "./dist/npm/runtime.js", "#tarve/assets": "./dist/npm/embedded-assets.js" },
  }));
}

function source(version: string): string {
  return `import { render, Window, Text } from "@tarve/core";
const before = globalThis[Symbol.for("tarve.devApp")];
await render(() => <Window><Text>${version}</Text></Window>, { headless: true, renderer: "cpu" });
if (before && before !== globalThis[Symbol.for("tarve.devApp")]) throw new Error("Window recreated");
console.log("render:${version}:" + process.pid);`;
}

// macOS's tarve dev restarts the app instead (its Worker is out of reach of a reload): the test below.
const darwin = process.platform === "darwin";
test.skipIf(!supported || darwin)(`Node dev remounts the same window and process on TSX edits${darwin ? " (skipped: on macOS an edit restarts the app)" : ""}`, async () => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "node-dev-"));
  let child: ReturnType<typeof spawn> | undefined;
  try {
    await stagedPackage(directory);
    const entry = join(directory, "dev.tsx");
    writeFileSync(entry, source("v1"));
    child = spawn(node!, [join(directory, "dist/npm/cli.js"), "dev", entry], {
      cwd: directory, stdio: ["ignore", "pipe", "pipe"],
      // `bun test` advertises Bun in the user agent; the CLI started with node must pick Node.
      env: { ...process.env, npm_config_user_agent: undefined },
    });
    let output = "";
    let errors = "";
    child.stdout!.on("data", chunk => { output += chunk.toString(); });
    child.stderr!.on("data", chunk => { errors += chunk.toString(); });
    const waitFor = async (text: string) => {
      const deadline = Date.now() + 15000;
      while (!output.includes(text) && Date.now() < deadline) {
        if (child?.exitCode !== null) break;
        await Bun.sleep(25);
      }
      expect(output, errors).toContain(text);
    };
    await waitFor("tarve dev: ready");
    // The app's own log and the CLI's "ready" come from two processes sharing one pipe; on
    // Windows the child's pipe writes are asynchronous, so "ready" can arrive first.
    await waitFor("render:v1:");
    const pid = /render:v1:(\d+)/.exec(output)?.[1];
    expect(pid).toBeDefined();
    await Bun.sleep(500);
    expect(output).not.toContain("tarve dev: remounted");
    expect(output.match(/render:v1:/g)).toHaveLength(1);
    writeFileSync(entry, source("v2"));
    await waitFor(`render:v2:${pid}`);
    await waitFor("tarve dev: remounted");
    writeFileSync(entry, "const broken = <Window");
    const deadline = Date.now() + 15000;
    while (!errors.includes("[ERROR]") && Date.now() < deadline) await Bun.sleep(25);
    expect(errors).toContain("[ERROR]");
    expect(child.exitCode).toBeNull();
    writeFileSync(entry, source("v3"));
    await waitFor(`render:v3:${pid}`);
    writeFileSync(entry, "throw new Error('runtime-reload-failure');");
    const runtimeDeadline = Date.now() + 15000;
    while (!errors.includes("runtime-reload-failure") && Date.now() < runtimeDeadline) await Bun.sleep(25);
    expect(errors).toContain("runtime-reload-failure");
    expect(child.exitCode).toBeNull();
    writeFileSync(entry, source("v4"));
    await waitFor(`render:v4:${pid}`);
    expect(output.match(/tarve dev: ready/g)).toHaveLength(1);
  } finally {
    if (child && child.exitCode === null) {
      child.kill();
      await new Promise<void>(resolve => child!.once("exit", () => resolve()));
    }
    // Windows: killing the CLI leaves the app process unloading the copied native library for a
    // moment, so the directory is briefly locked (EBUSY, or EPERM on the mapped library).
    for (let attempt = 0; ; attempt++) {
      try {
        rmSync(directory, { recursive: true, force: true });
        break;
      } catch (error) {
        const code = (error as NodeJS.ErrnoException).code;
        if (attempt >= 40 || (code !== "EBUSY" && code !== "EPERM")) throw error;
        await Bun.sleep(50);
      }
    }
  }
}, 60000);

// On macOS the bundle first gives the native loop the main thread (src/main-thread.ts), which needs the library.
test.skipIf(!nodeSupported || (darwin && !hasNative))("a Node.js app evaluates the devtools only once it asks for the inspector", async () => {
  const directory = mkdtempSync(join(tmpdir(), "tarve-node-devtools-"));
  try {
    const entry = join(directory, "app.ts");
    const core = (module: string) => JSON.stringify(join(import.meta.dirname, "src", module));
    // A bridge that answers nothing: no native library runs.
    writeFileSync(entry, `import { Text, Window, createApp } from ${core("index.ts")};
import { jsx } from ${core("jsx-runtime.ts")};
const bridge = { start(_document, onEvent) { onEvent({ type: "ready" }); }, send() {}, join() {} };
const app = createApp(() => jsx(Window, { children: jsx(Text, { children: "hi" }) }), { bridge, dev: { inspector: process.argv.includes("--inspect") } });
console.log(app[Symbol.for("tarve.inspector")] !== undefined);
process.exit(0);
`);
    const bundle = join(directory, "app.mjs");
    await bundleNode(entry, bundle);
    // The src/devtools modules whose code ran, from V8's coverage: esbuild names the function holding the code of a
    // module it initializes on demand after the module's path.
    const evaluated = (...args: string[]) => {
      const coverage = mkdtempSync(join(directory, "coverage-"));
      // As tarve run --runtime node runs it.
      const result = spawnSync(node!, ["--disable-warning=ExperimentalWarning", bundle, ...args], { encoding: "utf8", env: { ...process.env, TARVE_CONTROL: undefined, NODE_V8_COVERAGE: coverage, ...darwin ? { TARVE_NATIVE: nativePath() } : {} } });
      expect(result.stderr).toBe("");
      expect(result.stdout.trim()).toBe(String(args.includes("--inspect")));
      type Coverage = { result: { functions: { functionName: string; ranges: { count: number }[] }[] }[] };
      return readdirSync(coverage)
        .flatMap(file => (JSON.parse(readFileSync(join(coverage, file), "utf8")) as Coverage).result)
        .flatMap(script => script.functions)
        .flatMap(({ functionName, ranges }) => ranges[0]!.count > 0 ? /(?:^|\/)src\/devtools\/([\w-]+\.ts)$/.exec(functionName)?.[1] ?? [] : []);
    };
    // core.ts holds the bindings load.ts fills in.
    expect(evaluated()).toEqual(["core.ts"]);
    expect(evaluated("--inspect")).toEqual(expect.arrayContaining(["entry.ts", "inspector.ts", "view.ts", "control.ts"]));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 60000);

test("tarve dev on macOS restarts the app for an edit that changes its code, not for files written beside its sources", async () => {
  const directory = mkdtempSync(join(tmpdir(), "tarve-dev-rebuilds-"));
  writeFileSync(join(directory, "app.ts"), `import { value } from "./dep.ts";\nconsole.log(value);\n`);
  writeFileSync(join(directory, "dep.ts"), "export const value = 1;\n");
  let builds = 0;
  let waiting: [number, () => void][] = [];
  /** Settles once `count` builds ended, each after devRebuilds decided whether it restarts the app. */
  const built = (count: number) => new Promise<void>(resolve => { if (builds >= count) resolve(); else waiting.push([count, resolve]); });
  const rebuilds = await devRebuilds({
    entryPoints: [join(directory, "app.ts")], outdir: join(directory, "out"), bundle: true, platform: "node", format: "esm",
    plugins: [{ name: "builds", setup(build) {
      build.onEnd(() => {
        builds++;
        for (const [, resolve] of waiting.filter(([count]) => count <= builds)) resolve();
        waiting = waiting.filter(([count]) => count > builds);
      });
    } }],
  }, false);
  let restarts = 0;
  let restarted: () => void = () => {};
  const stop = rebuilds.changes(() => { restarts++; restarted(); });
  try {
    // The first build, then the watcher's own.
    await built(2);
    // A database the app creates beside its sources, and an edit that leaves its code as it was.
    writeFileSync(join(directory, "app.db"), "rows");
    writeFileSync(join(directory, "dep.ts"), "// a comment\nexport const value = 1;\n");
    await built(3);
    expect(restarts).toBe(0);
    const restart = new Promise<void>(resolve => { restarted = resolve; });
    writeFileSync(join(directory, "dep.ts"), "export const value = 2;\n");
    await restart;
    expect(restarts).toBe(1);
  } finally {
    stop();
    await rebuilds.dispose();
    rmSync(directory, { recursive: true, force: true });
  }
}, 30000);

test("tarve dev on macOS with Bun restarts the app for an edit of a file only Bun imports, not for writes to the SQLite database it imports", async () => {
  const directory = mkdtempSync(join(tmpdir(), "tarve-bun-dev-imports-"));
  const files: Record<string, string | Uint8Array> = {
    "app.ts": [
      `import config from "./config.toml";`,
      `import data from "./data.yaml";`,
      `import wasm from "./module.wasm";`,
      `import notes from "./notes.md" with { type: "text" };`,
      `import { a } from "./named.toml" with { type: "toml" };`,
      `import { made } from "./macro" with { type: "macro" };`,
      `import { db } from "./app.db" with { type: "sqlite" };`,
      `import { value } from "./dep.ts";`,
      `console.log(config, data, wasm, notes, a, made(), db, value);`,
    ].join("\n"),
    "config.toml": "a = 1\n",
    "data.yaml": "a: 1\n",
    "module.wasm": new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]),
    "notes.md": "# notes\n",
    "named.toml": "a = 1\n",
    "macro.ts": `import { part } from "./macro-part";\nexport const made = () => part;\n`,
    "macro-part.ts": "export const part = 1;\n",
    "app.db": "SQLite format 3\0",
    "dep.ts": "export const value = 1;\n",
  };
  for (const [name, contents] of Object.entries(files)) writeFileSync(join(directory, name), contents);
  let builds = 0;
  const errors: string[] = [];
  let waiting: [number, () => void][] = [];
  /** Settles once `count` builds ended, each after devRebuilds decided whether it restarts the app. */
  const built = (count: number) => new Promise<void>(resolve => { if (builds >= count) resolve(); else waiting.push([count, resolve]); });
  const options = await bunDevBuild(join(directory, "app.ts"));
  const rebuilds = await devRebuilds({
    ...options, outdir: join(directory, "out"),
    plugins: [...options.plugins!, { name: "builds", setup(build) {
      build.onEnd(result => {
        builds++;
        errors.push(...result.errors.map(error => error.text));
        for (const [, resolve] of waiting.filter(([count]) => count <= builds)) resolve();
        waiting = waiting.filter(([count]) => count > builds);
      });
    } }],
  }, false);
  let restarts = 0;
  let restarted: () => void = () => {};
  const stop = rebuilds.changes(() => { restarts++; restarted(); });
  try {
    // The first build, then the watcher's own.
    await built(2);
    expect(errors).toEqual([]);
    const edits: [string, string | Uint8Array][] = [
      ["config.toml", "a = 2\n"],
      ["data.yaml", "a: 2\n"],
      ["module.wasm", new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 0])],
      ["notes.md", "# more notes\n"],
      ["named.toml", "a = 2\n"],
      ["macro.ts", `import { part } from "./macro-part";\nexport const made = () => part + 1;\n`],
      ["macro-part.ts", "export const part = 2;\n"],
      ["dep.ts", "export const value = 2;\n"],
    ];
    for (const [index, [name, contents]] of edits.entries()) {
      const restart = new Promise<void>(resolve => { restarted = resolve; });
      writeFileSync(join(directory, name), contents);
      await restart;
      expect({ name, restarts }).toEqual({ name, restarts: index + 1 });
    }
    // The app writes its database, then a rebuild that leaves the code as it was.
    const before = builds;
    writeFileSync(join(directory, "app.db"), "SQLite format 3\0rows");
    writeFileSync(join(directory, "dep.ts"), "// a comment\nexport const value = 2;\n");
    await built(before + 1);
    expect({ restarts, errors }).toEqual({ restarts: edits.length, errors: [] });
  } finally {
    stop();
    await rebuilds.dispose();
    rmSync(directory, { recursive: true, force: true });
  }
}, 60000);

// An edit that makes the app throw as it starts leaves tarve dev up, as Bun's --hot and Node.js's
// reload do elsewhere: the next edit starts it again, and the app closing ends tarve dev.
for (const [runtime, flags] of [["Bun", []], ["Node.js", ["--runtime", "node"]]] as const) {
  test.skipIf(!darwin || !hasNative || (runtime === "Node.js" && !nodeSupported))(`${runtime}: tarve dev on macOS outlives an app that throws as it starts, starts it again for the next edit, and ends as it closes`, async () => {
    const work = join(root, "work");
    mkdirSync(work, { recursive: true });
    const directory = mkdtempSync(join(work, "dev-failure-"));
    const core = resolve(import.meta.dirname, "src").replaceAll("\\", "/");
    writeFileSync(join(directory, "app.ts"), [
      `import { createApp, Text, Window } from "${core}/index.ts";`,
      `import { jsx } from "${core}/jsx-runtime.ts";`,
      `import { title } from "./title.ts";`,
      `const app = createApp(() => jsx(Window, { width: 200, height: 100, children: jsx(Text, { children: title }) }), { headless: true, renderer: "cpu" });`,
      "await app.ready;",
      "console.log(`READY ${title}`);",
      `if (title !== "first") app.close();`,
    ].join("\n"));
    writeFileSync(join(directory, "title.ts"), `export const title: string = "first";\n`);
    const dev = Bun.spawn([process.execPath, join(import.meta.dirname, "cli.ts"), "dev", join(directory, "app.ts"), ...flags], {
      cwd: directory, stdout: "pipe", stderr: "pipe", detached: true, env: { ...process.env, TARVE_NATIVE: nativePath() },
    });
    const timer = setTimeout(() => process.kill(-dev.pid, "SIGKILL"), 120_000);
    const stderr = new Response(dev.stderr).text();
    let output = "";
    let waiters: [string, () => void, (error: Error) => void][] = [];
    void (async () => {
      const decoder = new TextDecoder();
      for await (const chunk of dev.stdout) {
        output += decoder.decode(chunk, { stream: true });
        for (const [, resolve] of waiters.filter(([text]) => output.includes(text))) resolve();
        waiters = waiters.filter(([text]) => !output.includes(text));
      }
      const ended = new Error(`tarve dev ended (${await dev.exited}) before printing it:\n${output}\n${await stderr}`);
      for (const [, , reject] of waiters) reject(ended);
      waiters = [];
    })();
    /** Settles once tarve dev printed `text`; fails if it ended first. */
    const printed = (text: string) => new Promise<void>((resolve, reject) => { if (output.includes(text)) resolve(); else waiters.push([text, resolve, reject]); });
    try {
      await printed("READY first");
      writeFileSync(join(directory, "title.ts"), `export const title: string = (() => { throw new Error("broken on purpose"); })();\n`);
      await printed("tarve dev: the app failed");
      writeFileSync(join(directory, "title.ts"), `export const title: string = "fixed";\n`);
      await printed("READY fixed");
      expect({ code: await dev.exited, failed: (await stderr).includes("broken on purpose") }).toEqual({ code: 0, failed: true });
    } finally {
      clearTimeout(timer);
      try { process.kill(-dev.pid, "SIGKILL"); } catch { /* the group is gone */ }
      rmSync(directory, { recursive: true, force: true });
    }
  }, 150_000);
}
