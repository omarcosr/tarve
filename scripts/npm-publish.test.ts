import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { publishRelease, SHOW_LIMIT_MS, TLOG_ATTEMPTS, type NpmResult, type PublishIO } from "./npm-publish";

const root = mkdtempSync(join(tmpdir(), "tarve-npm-publish-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

// In release-manifest.json's order: each after the Tarve packages it depends or peers on.
const names = ["@tarve/android-runtime", "@tarve/core", "@tarve/test"];
const tarballOf = (name: string, version: string) => `${name.replace(/^@/, "").replace("/", "-")}-${version}.tgz`;

let releases = 0;
/** What the job downloads to release/dist: the verified tarballs and the manifest listing them. */
function release(version: string): string {
  const dist = join(root, String(++releases));
  for (const name of names) {
    const stage = join(dist, "stage", name.replace("/", "-"));
    mkdirSync(join(stage, "package"), { recursive: true });
    writeFileSync(join(stage, "package", "package.json"), JSON.stringify({ name, version }));
    const tar = Bun.spawnSync(["tar", "-czf", join("..", "..", tarballOf(name, version)), "package"], { cwd: stage });
    if (tar.exitCode !== 0) throw new Error(tar.stderr.toString());
  }
  const artifacts = [{ file: "native/win32-x64/tarve_native.dll", sha256: "0" }, ...names.map(name => ({ file: tarballOf(name, version), sha256: "0", package: name }))];
  writeFileSync(join(dist, "release-manifest.json"), JSON.stringify({ version, artifacts }));
  return join(dist, "release-manifest.json");
}

// npm 10.9.9's output in release.yml run 51064188304.
const TLOG = [
  "npm error code TLOG_CREATE_ENTRY_ERROR",
  "npm error error creating tlog entry - (409) an equivalent entry already exists in the transparency log with UUID 3f28651b144fe93c1fd8881e8f60beec556fb3696913ee74bdcff726dfd608fc67bc8d514a9792b5",
  "npm error cause (409) an equivalent entry already exists in the transparency log with UUID 3f28651b144fe93c1fd8881e8f60beec556fb3696913ee74bdcff726dfd608fc67bc8d514a9792b5",
  "npm error A complete log of this run can be found in: /home/runner/.npm/_logs/2026-12-22T13_42_17_741Z-debug-0.log",
  "",
].join("\n");
const stagedError = (name: string, version: string) =>
  `npm error code E409\nnpm error 409 Conflict - PUT https://registry.npmjs.org/${name.replace("/", "%2f")} - Cannot publish over previously staged version "${version}".\n`;
const publishedError = (name: string, version: string) =>
  `npm error code E403\nnpm error 403 403 Forbidden - PUT https://registry.npmjs.org/${name.replace("/", "%2f")} - You cannot publish over the previously published versions: ${version}.\n`;
const notFound = (id: string) => `npm error code E404\nnpm error 404 No match found for version ${id.slice(id.lastIndexOf("@") + 1)}\n`;

type Outcome = "ok" | "tlog" | "tlog-uploaded" | "shown-meanwhile" | { code: number; stderr: string };

/**
 * npm talking to a registry that shows a version `processing` ms after accepting it, on a clock
 * that only `sleep` moves. `outcomes` scripts the publishes of a package npm has not accepted yet;
 * `shownAt` holds versions accepted before the run, shown from that time.
 */
function fakeNpm(version: string, { outcomes = {}, processing = {}, shownAt = {} }: { outcomes?: Record<string, Outcome[]>; processing?: Record<string, number>; shownAt?: Record<string, number> } = {}) {
  let clock = 0;
  let log = "";
  const shows = new Map(Object.entries(shownAt));
  const byTarball = new Map(names.map(name => [tarballOf(name, version), name]));
  const calls: string[][] = [];
  const respond = (args: string[]): NpmResult => {
    if (args[0] === "view") {
      const name = args[1]!.slice(0, args[1]!.lastIndexOf("@"));
      return (shows.get(name) ?? Infinity) <= clock ? { code: 0, stdout: `${version}\n`, stderr: "" } : { code: 1, stdout: "", stderr: notFound(args[1]!) };
    }
    const name = byTarball.get(basename(args[1]!))!;
    const at = shows.get(name);
    if (at !== undefined) return { code: 1, stdout: "", stderr: at > clock ? stagedError(name, version) : publishedError(name, version) };
    const outcome = outcomes[name]?.shift() ?? "ok";
    if (outcome === "tlog-uploaded") shows.set(name, clock);
    if (outcome === "shown-meanwhile") {
      shows.set(name, clock);
      return { code: 1, stdout: "", stderr: publishedError(name, version) };
    }
    if (outcome === "tlog" || outcome === "tlog-uploaded") return { code: 1, stdout: "", stderr: TLOG };
    if (outcome !== "ok") return { code: outcome.code, stdout: "", stderr: outcome.stderr };
    shows.set(name, clock + (processing[name] ?? 0));
    return { code: 0, stdout: `+ ${name}@${version}\n`, stderr: "npm notice Your package is being processed and may take a few minutes to become available.\n" };
  };
  const io: PublishIO = {
    async npm(args, echo) {
      calls.push(args);
      const result = respond(args);
      if (echo) log += result.stderr + result.stdout;
      return result;
    },
    log: text => {
      log += text;
    },
    now: () => clock,
    sleep: async ms => {
      clock += ms;
    },
  };
  return {
    io,
    get log() {
      return log;
    },
    get clock() {
      return clock;
    },
    /** Each npm command as `view <name>@<version>` or `publish <name>`. */
    commands: () => calls.map(args => `${args[0]} ${args[0] === "view" ? args[1] : byTarball.get(basename(args[1]!))}`),
    publishes: () => calls.filter(args => args[0] === "publish"),
    published: () => calls.filter(args => args[0] === "publish").map(args => byTarball.get(basename(args[1]!))),
  };
}

describe("npm publish", () => {
  test("publishes the manifest's packages in order with provenance, skips the versions npm shows, a prerelease as next", async () => {
    const npm = fakeNpm("1.2.3-beta.1", { shownAt: { "@tarve/android-runtime": 0 } });
    await publishRelease({ manifest: release("1.2.3-beta.1"), tag: "v1.2.3-beta.1" }, npm.io);
    expect(npm.publishes().map(args => [basename(args[1]!), ...args.slice(2)])).toEqual([
      ["tarve-core-1.2.3-beta.1.tgz", "--access", "public", "--provenance", "--tag", "next"],
      ["tarve-test-1.2.3-beta.1.tgz", "--access", "public", "--provenance", "--tag", "next"],
    ]);
  });

  test("TLOG_CREATE_ENTRY_ERROR publishes again once npm is found not to show the version", async () => {
    const npm = fakeNpm("1.2.3", { outcomes: { "@tarve/core": ["tlog", "ok"] } });
    await publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io);
    expect(npm.commands()).toEqual([
      "view @tarve/android-runtime@1.2.3", "publish @tarve/android-runtime",
      "view @tarve/core@1.2.3", "publish @tarve/core", "view @tarve/core@1.2.3", "publish @tarve/core",
      "view @tarve/test@1.2.3", "publish @tarve/test",
      "view @tarve/android-runtime@1.2.3", "view @tarve/core@1.2.3", "view @tarve/test@1.2.3",
    ]);
    expect(npm.publishes().every(args => args.at(-1) === "latest")).toBe(true);
    expect(npm.log).toContain(TLOG);
  });

  test("TLOG_CREATE_ENTRY_ERROR on a version npm shows is not published again", async () => {
    const npm = fakeNpm("1.2.3", { outcomes: { "@tarve/core": ["tlog-uploaded"] } });
    await publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io);
    expect(npm.published()).toEqual(names);
  });

  test("a version npm starts to show just before it is published again counts as published", async () => {
    const npm = fakeNpm("1.2.3", { outcomes: { "@tarve/core": ["tlog", "shown-meanwhile"] } });
    await publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io);
    expect(npm.published()).toEqual(["@tarve/android-runtime", "@tarve/core", "@tarve/core", "@tarve/test"]);
  });

  test("TLOG_CREATE_ENTRY_ERROR fails once its attempts run out, before any dependent is published", async () => {
    const npm = fakeNpm("1.2.3", { outcomes: { "@tarve/core": Array<Outcome>(TLOG_ATTEMPTS + 1).fill("tlog") } });
    await expect(publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io)).rejects.toThrow(`npm publish @tarve/core@1.2.3 failed with TLOG_CREATE_ENTRY_ERROR ${TLOG_ATTEMPTS} times`);
    expect(npm.published()).toEqual(["@tarve/android-runtime", ...Array<string>(TLOG_ATTEMPTS).fill("@tarve/core")]);
  });

  test.each([
    ["E413", "npm error code E413\nnpm error 413 Payload Too Large - PUT https://registry.npmjs.org/@tarve%2fcore - Payload Too Large\n"],
    ["a TLOG_CREATE_ENTRY_ERROR other than the 409", "npm error code TLOG_CREATE_ENTRY_ERROR\nnpm error error creating tlog entry - (500) internal server error\n"],
  ])("%s fails at once with npm's output", async (_, stderr) => {
    const npm = fakeNpm("1.2.3", { outcomes: { "@tarve/core": [{ code: 1, stderr }] } });
    await expect(publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io)).rejects.toThrow("npm publish @tarve/core@1.2.3 failed (exit 1)");
    expect(npm.published()).toEqual(["@tarve/android-runtime", "@tarve/core"]);
    expect(npm.log).toContain(stderr);
  });

  test("a version npm is still processing counts as uploaded, and the job ends once npm shows it", async () => {
    // A run before uploaded @tarve/core, which npm showed 6 minutes later (0.17.3).
    const npm = fakeNpm("1.2.3", { shownAt: { "@tarve/core": 6 * 60_000 } });
    await publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io);
    expect(npm.published()).toEqual(names);
    expect(npm.log).toContain(stagedError("@tarve/core", "1.2.3"));
    expect(npm.clock).toBeGreaterThanOrEqual(6 * 60_000);
  });

  test("waits for a large package npm shows late, and fails naming the versions npm does not show in time", async () => {
    // Reports for large packages reach about 26 minutes.
    const npm = fakeNpm("1.2.3", { processing: { "@tarve/core": 26 * 60_000, "@tarve/test": Infinity } });
    const error = await publishRelease({ manifest: release("1.2.3"), tag: "v1.2.3" }, npm.io).then(() => undefined, (error: Error) => error);
    expect(error?.message).toStartWith("npm does not show @tarve/test@1.2.3 ");
    expect(npm.clock).toBeGreaterThanOrEqual(SHOW_LIMIT_MS);
  });
});
