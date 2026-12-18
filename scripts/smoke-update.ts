import { strict as assert } from "node:assert";
import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { build } from "../packages/core/build";
import { hostBuildTarget, targetConfig } from "../packages/core/targets";
import { generateUpdateKeys, release } from "../packages/core/updates-build";
import { updatePlatform, verifyUpdateManifest } from "../packages/core/src/updates";
import { buildNative } from "./native";

// Built executables updating themselves from a local server: v1.0.0 rebuilds v1.0.1 from a binary
// delta, installs it with rollback and restarts as v1.0.1, which confirms its trial; with a
// corrupted delta it downloads the whole v1.0.1 instead. Then v1.0.1 installs a v1.0.2 that fails
// on its first start: the watchdog puts v1.0.1 back, which no longer takes v1.0.2.
const root = resolve(import.meta.dir, "..");
const target = hostBuildTarget();
if (!target) throw new Error(`Update smoke is not supported for ${process.platform}-${process.arch}`);
const suffix = targetConfig(target).executableSuffix;
mkdirSync(join(root, "work"), { recursive: true });
const directory = mkdtempSync(join(root, "work/update smoke "));
const out = join(directory, "out");
const keys = generateUpdateKeys();
const asked: string[] = [];
const server = Bun.serve({
  port: 0,
  fetch(request) {
    const name = decodeURIComponent(new URL(request.url).pathname.slice(1));
    asked.push(name);
    const file = join(out, name);
    return file.startsWith(out) && existsSync(file) ? new Response(Bun.file(file)) : new Response("missing", { status: 404 });
  },
});
const entry = join(directory, "app.ts");
const source = (path: string) => JSON.stringify(join(root, path).replaceAll("\\", "/"));
writeFileSync(entry, [
  `import { appendFileSync } from "node:fs";`,
  `import { checkForUpdate, confirmUpdate, downloadUpdate, installUpdate } from ${source("packages/core/src/updates.ts")};`,
  `import { runtimeAppMetadata } from ${source("packages/core/src/app-metadata.ts")};`,
  `const log = process.argv[2]!;`,
  `const version = runtimeAppMetadata().version!;`,
  // A built executable takes the trial marker out of its environment before the app runs, so its children cannot confirm.
  `appendFileSync(log, version + (process.env.TARVE_UPDATE_TRIAL === undefined ? "" : " with TARVE_UPDATE_TRIAL") + "\\n");`,
  `if (version === "1.0.2") throw new Error("broken release");`,
  `confirmUpdate();`,
  `const update = await checkForUpdate({ url: ${JSON.stringify(`http://127.0.0.1:${server.port}/latest.json`)}, publicKey: ${JSON.stringify(keys.publicKey)} });`,
  `if (update) installUpdate(await downloadUpdate(update), { rollback: { timeoutMs: 20_000 } });`,
  `else appendFileSync(log, "current\\n");`,
].join("\n"));

const nativeLibrary = await buildNative(true);
const executable = (version: string) => join(directory, version, `App${suffix}`);
for (const version of ["1.0.0", "1.0.1", "1.0.2"]) {
  await build({ entrypoint: entry, outfile: executable(version), nativeLibrary, name: "App", version, runtime: "bun" });
}
const publish = (version: string, from: string) => {
  const manifest = release({ version, artifacts: [`${updatePlatform()}=${executable(version)}`], deltas: [`${updatePlatform()}=${executable(from)}`], privateKey: keys.privateKey, publicKey: keys.publicKey, outDir: out });
  const artifact = verifyUpdateManifest(JSON.parse(readFileSync(manifest, "utf8")), keys.publicKey).platforms[updatePlatform()]!;
  return { file: decodeURIComponent(artifact.url), delta: decodeURIComponent(artifact.deltas![0]!.url), size: artifact.size, deltaSize: artifact.deltas![0]!.size };
};

/** Installs `version` in `folder` (unless it is there) and runs it until its log shows `current`. */
async function run(folder: string, version?: string): Promise<{ log: string; installed: string }> {
  const installed = join(directory, folder, `App${suffix}`);
  if (version) {
    mkdirSync(join(directory, folder), { recursive: true });
    copyFileSync(executable(version), installed);
  }
  const log = join(directory, folder, "log.txt");
  writeFileSync(log, "");
  asked.length = 0;
  spawn(installed, [log], { stdio: "inherit" });
  const deadline = Date.now() + 90_000;
  while (!readFileSync(log, "utf8").includes("current") && Date.now() < deadline) await Bun.sleep(100);
  return { log: readFileSync(log, "utf8"), installed };
}
const same = (path: string, version: string) => readFileSync(path).equals(readFileSync(executable(version)));

try {
  const v101 = publish("1.0.1", "1.0.0");
  console.log(`v1.0.1: ${v101.size} bytes, delta from v1.0.0: ${v101.deltaSize} bytes`);
  assert.ok(v101.deltaSize < v101.size / 4, "the delta must be a fraction of the executable");

  const good = readFileSync(join(out, v101.delta));
  writeFileSync(join(out, v101.delta), Buffer.from(good).fill(1, good.length - 8));
  const fallback = await run("fallback", "1.0.0");
  assert.equal(fallback.log, "1.0.0\n1.0.1\ncurrent\n", "a corrupted delta must fall back to the whole executable");
  assert.deepEqual(asked.filter(name => name !== "latest.json"), [v101.delta, v101.file], "the delta, then the whole executable");
  assert.ok(same(fallback.installed, "1.0.1"), "the fallback must install the v1.0.1 build");
  writeFileSync(join(out, v101.delta), good);

  const delta = await run("install", "1.0.0");
  assert.equal(delta.log, "1.0.0\n1.0.1\ncurrent\n", "v1.0.0 must update itself from the delta and restart as v1.0.1");
  assert.deepEqual(asked.filter(name => name !== "latest.json"), [v101.delta], "only the delta is downloaded");
  assert.ok(same(delta.installed, "1.0.1"), "the installed executable must be the v1.0.1 build");
  const confirmed = Date.now() + 30_000;
  while (existsSync(`${delta.installed}.update-trial`) && Date.now() < confirmed) await Bun.sleep(100);
  assert.ok(!existsSync(`${delta.installed}.update-trial`), "v1.0.1 must pass its trial");

  publish("1.0.2", "1.0.1");
  const broken = await run("install");
  assert.equal(broken.log, "1.0.1\n1.0.2\n1.0.1\ncurrent\n", "a v1.0.2 that fails to start must be rolled back to v1.0.1");
  assert.ok(same(broken.installed, "1.0.1"), "the rollback must restore the v1.0.1 build");
  assert.ok(existsSync(`${broken.installed}.update-bad`), "the failed build must be recorded");
  assert.ok(statSync(broken.installed).size > 0);
} finally {
  server.stop(true);
}
console.log(`update smoke ok: ${directory}`);
