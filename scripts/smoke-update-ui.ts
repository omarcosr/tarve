import { strict as assert } from "node:assert";
import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, watch } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { build } from "../packages/core/build";
import { hostBuildTarget, targetConfig } from "../packages/core/targets";
import { generateUpdateKeys, release } from "../packages/core/updates-build";
import { updatePlatform } from "../packages/core/src/updates";
import { buildNative } from "./native";

// @tarve/update-ui end to end, in built executables with real windows: v1.0.0's first scheduled
// check (after its first frame) finds v1.0.1 on a local update server, the update window's
// Install Update and Relaunch Now buttons download it and relaunch (with rollback on Windows and
// Linux), and v1.0.1 starts, confirms its trial and says it was updated from 1.0.0.
//   bun scripts/smoke-update-ui.ts [--runtime bun|node|txiki]
const root = resolve(import.meta.dir, "..");
const runtimeIndex = process.argv.indexOf("--runtime");
const runtime = (runtimeIndex >= 0 ? process.argv[runtimeIndex + 1] : "bun") as "bun" | "node" | "txiki";
const target = hostBuildTarget();
if (!target) throw new Error(`Update UI smoke is not supported for ${process.platform}-${process.arch}`);
const suffix = targetConfig(target).executableSuffix;
mkdirSync(join(root, "work"), { recursive: true });
const directory = mkdtempSync(join(root, "work/update-ui smoke "));
const out = join(directory, "out");
const keys = generateUpdateKeys();
const TIMEOUT_MS = 120_000;

/** The lines the apps report, in order, and what waits for one. */
const lines: string[] = [];
const waiting: { match: (line: string) => boolean; resolve: () => void }[] = [];
const asked: string[] = [];
const server = Bun.serve({
  port: 0,
  async fetch(request) {
    const name = decodeURIComponent(new URL(request.url).pathname.slice(1));
    if (name === "log") {
      const line = await request.text();
      lines.push(line);
      for (const waiter of waiting.splice(0)) {
        if (waiter.match(line)) waiter.resolve();
        else waiting.push(waiter);
      }
      return new Response("ok");
    }
    asked.push(name);
    const file = join(out, name);
    return file.startsWith(out) && existsSync(file) ? new Response(Bun.file(file)) : new Response("missing", { status: 404 });
  },
});

/** Settles once an app reports `line`; fails when one reports an error, or after TIMEOUT_MS, with what came. */
function reported(line: string): Promise<void> {
  if (lines.includes(line)) return Promise.resolve();
  return new Promise((done, fail) => {
    const failed = (why: string) => fail(new Error(`${why}; the apps reported:\n${lines.join("\n")}`));
    const timer = setTimeout(() => failed(`No "${line}" within ${TIMEOUT_MS} ms`), TIMEOUT_MS);
    waiting.push({
      match: candidate => candidate === line || / error /.test(candidate),
      resolve: () => {
        clearTimeout(timer);
        if (lines.at(-1) === line) done();
        else failed(`An app failed instead of reporting "${line}"`);
      },
    });
  });
}

/** Settles once `path` is gone (its folder's change events say when to look); fails after TIMEOUT_MS. */
function gone(path: string): Promise<void> {
  return new Promise((done, fail) => {
    const watcher = watch(dirname(path));
    const finish = (error?: Error) => {
      clearTimeout(timer);
      watcher.close();
      if (error) fail(error);
      else done();
    };
    const timer = setTimeout(() => finish(new Error(`${basename(path)} is still there after ${TIMEOUT_MS} ms`)), TIMEOUT_MS);
    watcher.on("change", () => { if (!existsSync(path)) finish(); });
    if (!existsSync(path)) finish();
  });
}

const source = (path: string) => JSON.stringify(join(root, path).replaceAll("\\", "/"));
const entry = join(directory, "app.ts");
await Bun.write(entry, [
  `import { Text, TestRenderer, Window, createApp, runtimeAppMetadata } from "@tarve/core";`,
  `import { jsx } from "@tarve/core/jsx-runtime";`,
  `import { createUpdater } from ${source("packages/update-ui/src/index.ts")};`,
  `const [logUrl, settingsFile] = process.argv.slice(2);`,
  `const version = runtimeAppMetadata().version!;`,
  `let sent: Promise<unknown> = Promise.resolve();`,
  `const say = (line: string) => sent = sent.then(() => fetch(logUrl!, { method: "POST", body: version + " " + line })).catch(() => {});`,
  `void say("start");`,
  `const app = createApp(() => jsx(Window, { title: "Update UI smoke " + version, width: 360, height: 160, children: jsx(Text, { children: "Version " + version }) }));`,
  `void app.ready.then(() => say("first frame"));`,
  `const updater = createUpdater({ url: ${JSON.stringify(`http://127.0.0.1:${server.port}/latest.json`)}, publicKey: ${JSON.stringify(keys.publicKey)}, settingsFile, startupDelay: 1000, window: { debug: true } });`,
  `updater.attach(app);`,
  `async function press(id: string) {`,
  `  const window = updater.window!;`,
  `  await window.ready;`,
  `  const view = new TestRenderer(window);`,
  `  await view.getById(id).waitFor({ timeout: 30_000 });`,
  `  await view.getById(id).click();`,
  `}`,
  `let phase = "idle";`,
  `updater.subscribe(state => {`,
  `  if (state.phase === phase) return;`,
  `  phase = state.phase;`,
  // The relaunch's install ends this process while it would still be saying so.
  `  if (state.phase !== "installing") void say("state " + phase);`,
  `  if (state.phase === "available") void say("offered " + state.update.version + " " + state.update.size + " bytes").then(() => press("update-install"));`,
  `  if (state.phase === "ready") void say("relaunch").then(() => press("update-relaunch"));`,
  `  if (state.phase === "error") void say("error " + state.error.message).then(() => quit(1));`,
  `  if (state.phase === "updated") void say("updated from " + state.from).then(() => press("update-ok")).then(() => say("quit")).then(() => quit(0));`,
  `});`,
  `async function quit(code: number) {`,
  `  app.quit();`,
  `  await app.closed;`,
  `  process.exit(code);`,
  `}`,
].join("\n"));

const nativeLibrary = await buildNative(true);
const executable = (version: string) => join(directory, version, `App${suffix}`);
for (const version of ["1.0.0", "1.0.1"]) {
  await build({ entrypoint: entry, outfile: executable(version), nativeLibrary, name: "App", version, runtime });
}
release({
  version: "1.0.1", artifacts: [`${updatePlatform()}=${executable("1.0.1")}`], notes: "## What's new\n\n- The **update window** works",
  privateKey: keys.privateKey, publicKey: keys.publicKey, outDir: out,
});

const folder = join(directory, "installed");
const installed = join(folder, `App${suffix}`);
mkdirSync(folder, { recursive: true });
copyFileSync(executable("1.0.0"), installed);
const settings = join(folder, "update-ui.json");
const env = { ...process.env, TARVE_BACKGROUND: process.env.TARVE_BACKGROUND ?? "1" };
const first = spawn(installed, [`http://127.0.0.1:${server.port}/log`, settings], { stdio: "inherit", env, cwd: folder });
try {
  await reported("1.0.1 quit");
  await gone(`${installed}.update-trial`);
  const v100 = lines.filter(line => line.startsWith("1.0.0 "));
  const v101 = lines.filter(line => line.startsWith("1.0.1 "));
  const size = readFileSync(executable("1.0.1")).length;
  assert.deepEqual(v100.filter(line => line !== "1.0.0 state downloading"), [
    "1.0.0 start", "1.0.0 first frame", "1.0.0 state checking", "1.0.0 state available", `1.0.0 offered 1.0.1 ${size} bytes`,
    "1.0.0 state ready", "1.0.0 relaunch",
  ], "v1.0.0: the scheduled check after the first frame, then the window's Install Update and Relaunch Now");
  assert.ok(v100.includes("1.0.0 state downloading"), "v1.0.0 shows the download's progress");
  assert.deepEqual(v101, ["1.0.1 start", "1.0.1 first frame", "1.0.1 state updated", "1.0.1 updated from 1.0.0", "1.0.1 quit"], "v1.0.1 says it was updated");
  assert.equal(asked.filter(name => name === "latest.json").length, 1, "one check: v1.0.1 is not due for another");
  assert.ok(readFileSync(installed).equals(readFileSync(executable("1.0.1"))), "the installed executable is the v1.0.1 build");
  assert.ok(!existsSync(`${installed}.update-bad`), "v1.0.1 passed its trial");
  const stored = JSON.parse(readFileSync(settings, "utf8")) as { pending?: unknown; lastCheck?: number };
  assert.deepEqual(stored.pending, { from: "1.0.0", to: "1.0.1", notes: "## What's new\n\n- The **update window** works", announced: true });
  assert.equal(typeof stored.lastCheck, "number");
} finally {
  // v1.0.0 ends itself as it installs; still running, the smoke failed.
  if (first.exitCode === null && first.signalCode === null) first.kill();
  server.stop(true);
}
console.log(`update-ui smoke (${runtime}) ok: ${directory}`);
