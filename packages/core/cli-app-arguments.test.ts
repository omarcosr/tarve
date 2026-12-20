import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { nodeExecutable } from "./node-dev";

const cli = resolve(import.meta.dirname, "cli.ts");
const node = Bun.which("node");
const directory = mkdtempSync(join(tmpdir(), "tarve-cli-arguments-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
writeFileSync(join(directory, "app.ts"), "console.log(`ARGV ${JSON.stringify(process.argv)}`);\nprocess.exit(0);\n");
// Flags of the CLI's own and a second -- among them: all the app's.
const forApp = ["--tarve-background-task=id=a&b=c", "two words", "--runtime", "bun", "--", "-x"];

/** Runs the CLI from the app's directory (failing past 120 s): its exit code, the app's argv and what it wrote to stderr. */
function cliRun(args: readonly string[], env: Record<string, string> = {}) {
  // The app loads no native library: any path stands for it.
  const run = spawnSync(process.execPath, [cli, ...args], { cwd: directory, encoding: "utf8", timeout: 120_000, killSignal: "SIGKILL", env: { ...process.env, TARVE_NATIVE: join(directory, "none"), ...env } });
  if (run.error) throw run.error;
  const line = run.stdout.split(/\r?\n/).find(text => text.startsWith("ARGV "));
  return { status: run.status, argv: line === undefined ? undefined : JSON.parse(line.slice("ARGV ".length)) as string[], stderr: run.stderr };
}

for (const [runtime, flags] of [["Bun", []], ["Node.js", ["--runtime", "node"]]] as const) {
  for (const command of ["run", "dev"] as const) {
    test.skipIf(runtime === "Node.js" && !node)(`${runtime}: tarve ${command} gives the app what follows --, and nothing else, none of it read as tarve's own`, () => {
      const result = cliRun([command, "app.ts", ...flags, "--", ...forApp]);
      expect({ status: result.status, stderr: result.status === 0 ? "" : result.stderr }).toEqual({ status: 0, stderr: "" });
      expect(result.argv?.slice(2)).toEqual(forApp);
    }, 120_000);
  }
}

test("the Node.js executable is the one --node names, before node on PATH", () => {
  const given = join(directory, "node-26", "bin", "node");
  expect(nodeExecutable(given)).toBe(given);
  expect(nodeExecutable()).toBe(Bun.which("node") ?? "node");
});

test.skipIf(!node)("tarve run --runtime node --node runs the app on that Node.js with no node on PATH", () => {
  // A PATH with no node on it, as a system scheduler's may be.
  const pathKey = Object.keys(process.env).find(key => key.toUpperCase() === "PATH") ?? "PATH";
  const empty = join(directory, "empty-path");
  mkdirSync(empty, { recursive: true });
  const withoutNode = { [pathKey]: empty };
  expect(cliRun(["run", "app.ts", "--runtime", "node", "--", "x"], withoutNode).status).not.toBe(0);
  const result = cliRun(["run", "app.ts", "--runtime", "node", "--node", node!, "--", "x"], withoutNode);
  expect({ status: result.status, stderr: result.status === 0 ? "" : result.stderr }).toEqual({ status: 0, stderr: "" });
  expect(result.argv?.[0]).toBe(node!);
  expect(result.argv?.slice(2)).toEqual(["x"]);
}, 120_000);

test("before --, tarve run takes one app as before", () => {
  const result = cliRun(["run", "app.ts", "other.ts", "--", "x"]);
  expect(result.status).toBe(1);
  expect(result.argv).toBeUndefined();
  expect(result.stderr).toContain("Expected: tarve <run|dev|build|snapshot> <app.tsx>");
});
