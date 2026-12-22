import { existsSync, readdirSync, readFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";

// release.yml's npm-publish job: publishes every package dist/release-manifest.json lists from the
// verified tarball beside it, in the manifest's order (each after the Tarve packages it depends or
// peers on), then waits until npm shows them all, so that the site deploy after it can install them.

// npm/cli#10078: when Sigstore answers late, npm sends the transparency log entry again and fails on
// its own first one, publishing nothing; a new `npm publish` gets a new certificate and entry.
export const TLOG_ATTEMPTS = 3;
// npm can take minutes to show a version it accepted: 0.17.3's @tarve/core took about 6, and reports
// for large packages reach about 26.
export const SHOW_LIMIT_MS = 30 * 60_000;
export const SHOW_POLL_MS = 30_000;

export interface NpmResult {
  code: number;
  stdout: string;
  stderr: string;
}

export interface PublishIO {
  /** Runs npm; with `echo`, its output also goes to the job log as it arrives. */
  npm(args: string[], echo: boolean): Promise<NpmResult>;
  log(text: string): void;
  now(): number;
  sleep(ms: number): Promise<void>;
}

const tlogConflict = (stderr: string) =>
  /^npm error code TLOG_CREATE_ENTRY_ERROR$/m.test(stderr) && stderr.includes("(409) an equivalent entry already exists in the transparency log");
// npm's answer to a publish of a version it accepted and is still processing.
const staged = (stderr: string, version: string) =>
  /^npm error code E409$/m.test(stderr) && stderr.includes(`Cannot publish over previously staged version "${version}"`);

// Its answer once the version is there: npm can start showing one between `npm view` and a publish.
const alreadyPublished = (stderr: string, version: string) =>
  /^npm error code E403$/m.test(stderr) && stderr.includes(`You cannot publish over the previously published versions: ${version}.`);

async function shows(io: PublishIO, id: string, version: string): Promise<boolean> {
  const result = await io.npm(["view", id, "version"], false);
  if (result.code === 0 && result.stdout.trim() === version) return true;
  if (result.code !== 0 && /^npm error code E404$/m.test(result.stderr)) return false;
  io.log(result.stdout + result.stderr);
  throw new Error(`npm view ${id} answered unexpectedly (exit ${result.code}); its output is above.`);
}

async function packedId(tarball: string): Promise<string> {
  // Run beside the tarball: GNU tar reads the colon of a Windows drive as a remote host.
  const child = Bun.spawn(["tar", "-xOzf", basename(tarball), "package/package.json"], { cwd: dirname(tarball), stdout: "pipe", stderr: "pipe" });
  const [text, error, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  if (code !== 0) throw new Error(`Could not read package/package.json from ${tarball} (exit ${code}): ${error.trim()}`);
  const manifest = JSON.parse(text) as { name: string; version: string };
  return `${manifest.name}@${manifest.version}`;
}

async function publish(io: PublishIO, id: string, version: string, tarball: string, distTag: string): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    const result = await io.npm(["publish", tarball, "--access", "public", "--provenance", "--tag", distTag], true);
    if (result.code === 0) return;
    if (staged(result.stderr, version)) {
      io.log(`${id} was already uploaded and npm is still processing it.\n`);
      return;
    }
    if (alreadyPublished(result.stderr, version)) {
      io.log(`${id} was already published.\n`);
      return;
    }
    if (!tlogConflict(result.stderr)) throw new Error(`npm publish ${id} failed (exit ${result.code}); its output is above.`);
    if (await shows(io, id, version)) return;
    if (attempt === TLOG_ATTEMPTS) throw new Error(`npm publish ${id} failed with TLOG_CREATE_ENTRY_ERROR ${attempt} times (npm/cli#10078).`);
    io.log(`::warning::npm publish ${id} failed with TLOG_CREATE_ENTRY_ERROR (npm/cli#10078) and npm does not show it: publishing again (attempt ${attempt + 1} of ${TLOG_ATTEMPTS}).\n`);
  }
}

async function waitUntilShown(io: PublishIO, ids: string[], version: string): Promise<void> {
  const deadline = io.now() + SHOW_LIMIT_MS;
  let missing = ids;
  while (true) {
    const unseen: string[] = [];
    for (const id of missing) if (!await shows(io, id, version)) unseen.push(id);
    missing = unseen;
    if (!missing.length) return;
    if (io.now() >= deadline) {
      throw new Error(`npm does not show ${missing.join(", ")} ${SHOW_LIMIT_MS / 60_000} minutes after the last upload. Re-run this job: it skips the versions npm shows and waits for the rest again.`);
    }
    io.log(`Waiting for npm to show ${missing.join(", ")}...\n`);
    await io.sleep(SHOW_POLL_MS);
  }
}

export async function publishRelease({ manifest, tag }: { manifest: string; tag: string }, io: PublishIO): Promise<void> {
  const version = tag.replace(/^v/, "");
  const distTag = version.includes("-") ? "next" : "latest";
  const directory = dirname(manifest);
  const { artifacts } = JSON.parse(readFileSync(manifest, "utf8")) as { artifacts: { file: string; package?: string }[] };
  const packages = artifacts.flatMap(({ file, package: name }) => name ? [{ id: `${name}@${version}`, tarball: join(directory, file) }] : []);
  if (!packages.length) throw new Error(`${manifest} lists no packages.`);
  const uploaded: string[] = [];
  for (const { id, tarball } of packages) {
    if (!existsSync(tarball)) {
      const found = readdirSync(directory, { recursive: true, encoding: "utf8" }).filter(path => path.endsWith(".tgz"));
      throw new Error(`Expected ${tarball}; found: ${found.join(" ") || "no tarball"}.`);
    }
    const packed = await packedId(tarball);
    if (packed !== id) throw new Error(`${tarball} contains ${packed}, expected ${id}.`);
    if (await shows(io, id, version)) {
      io.log(`${id} is already published; skipping.\n`);
      continue;
    }
    await publish(io, id, version, tarball, distTag);
    uploaded.push(id);
  }
  await waitUntilShown(io, uploaded, version);
}

async function runNpm(args: string[], echo: boolean): Promise<NpmResult> {
  const child = Bun.spawn(["npm", ...args], { stdout: "pipe", stderr: "pipe" });
  const collect = async (stream: ReadableStream<Uint8Array>, sink: { write(chunk: Uint8Array): unknown }) => {
    const decoder = new TextDecoder();
    let text = "";
    for await (const chunk of stream) {
      if (echo) sink.write(chunk);
      text += decoder.decode(chunk, { stream: true });
    }
    return text + decoder.decode();
  };
  const [stdout, stderr, code] = await Promise.all([collect(child.stdout, process.stdout), collect(child.stderr, process.stderr), child.exited]);
  return { code, stdout, stderr };
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const option = (name: string): string => {
    const index = args.indexOf(name);
    const value = index >= 0 ? args[index + 1] : undefined;
    if (!value) throw new Error("Usage: bun scripts/npm-publish.ts --manifest <release-manifest.json> --tag v<version>");
    return value;
  };
  try {
    await publishRelease(
      { manifest: option("--manifest"), tag: option("--tag") },
      { npm: runNpm, log: text => process.stdout.write(text), now: () => Date.now(), sleep: ms => Bun.sleep(ms) },
    );
  } catch (error) {
    console.error(`::error::${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  }
}
