import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { nodeExecutable } from "./node-dev";
import { nativePath } from "./src/bridge/runtime";

const cli = resolve(import.meta.dirname, "cli.ts");
const node = Bun.which("node");
const darwin = process.platform === "darwin";
// On macOS tarve run gives the window the main thread before the app starts, from the native
// library (src/main-thread.ts); elsewhere these apps load none, and any path stands for it.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const needsNative = darwin && !hasNative;
const directory = mkdtempSync(join(tmpdir(), "tarve-cli-arguments-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
writeFileSync(join(directory, "app.ts"), "console.log(`ARGV ${JSON.stringify(process.argv)}`);\nprocess.exit(0);\n");
writeFileSync(join(directory, "stdin.ts"), "let text = \"\";\nfor await (const chunk of process.stdin) text += chunk;\nconsole.log(`STDIN ${JSON.stringify(text)}`);\nprocess.exit(0);\n");
// Flags of the CLI's own and a second -- among them: all the app's.
const forApp = ["--tarve-background-task=id=a&b=c", "two words", "--runtime", "bun", "--", "-x"];

/** Runs the CLI from the app's directory (failing past 120 s), `input` piped to it: its exit code, the app's argv, what it wrote to stdout and stderr. */
function cliRun(args: readonly string[], env: Record<string, string> = {}, input?: string) {
  const run = spawnSync(process.execPath, [cli, ...args], { cwd: directory, encoding: "utf8", input, timeout: 120_000, killSignal: "SIGKILL", env: { ...process.env, TARVE_NATIVE: darwin ? nativePath() : join(directory, "none"), ...env } });
  if (run.error) throw run.error;
  const line = run.stdout.split(/\r?\n/).find(text => text.startsWith("ARGV "));
  return { status: run.status, argv: line === undefined ? undefined : JSON.parse(line.slice("ARGV ".length)) as string[], stdout: run.stdout, stderr: run.stderr };
}

for (const [runtime, flags] of [["Bun", []], ["Node.js", ["--runtime", "node"]]] as const) {
  for (const command of ["run", "dev"] as const) {
    test.skipIf(needsNative || (runtime === "Node.js" && !node))(`${runtime}: tarve ${command} gives the app what follows --, and nothing else, none of it read as tarve's own`, () => {
      const result = cliRun([command, "app.ts", ...flags, "--", ...forApp]);
      expect({ status: result.status, stderr: result.status === 0 ? "" : result.stderr }).toEqual({ status: 0, stderr: "" });
      expect(result.argv?.slice(2)).toEqual(forApp);
    }, 120_000);
  }

  test.skipIf(needsNative || (runtime === "Node.js" && !node))(`${runtime}: tarve run hands the app what is piped to it on stdin`, () => {
    const result = cliRun(["run", "stdin.ts", ...flags], {}, "piped\nlines\n");
    expect({ status: result.status, stdout: result.stdout.trim(), stderr: result.status === 0 ? "" : result.stderr }).toEqual({ status: 0, stdout: `STDIN ${JSON.stringify("piped\nlines\n")}`, stderr: "" });
  }, 120_000);

  // On macOS the app reads stdin in its Worker (src/host/node.ts), whose paused stdin keeps nothing
  // alive, as the main thread's does elsewhere: neither a pipe its parent keeps open nor a terminal
  // (`script` gives the app one) holds the app once it stopped reading.
  test.skipIf(!darwin || needsNative || (runtime === "Node.js" && !node))(`${runtime}: an app that stops reading stdin ends while the pipe to it stays open`, async () => {
    const run = await stdinRun(["run", "paused.ts", ...flags], false);
    expect(run).toEqual({ ended: true, code: 0, stdout: "LINE first", stderr: "" });
  }, 120_000);

  test.skipIf(!darwin || needsNative || (runtime === "Node.js" && !node))(`${runtime}: an app that stops reading stdin on a terminal ends without waiting for a key`, async () => {
    const run = await stdinRun(["run", "paused.ts", ...flags], true);
    expect({ ended: run.ended, code: run.code, line: run.stdout.includes("LINE first") }).toEqual({ ended: true, code: 0, line: true });
  }, 120_000);
}

writeFileSync(join(directory, "paused.ts"), [
  `import { createInterface } from "node:readline";`,
  `const lines = createInterface({ input: process.stdin });`,
  "lines.once(\"line\", line => { console.log(`LINE ${line}`); lines.close(); });",
].join("\n"));

/**
 * Runs the CLI with two lines piped to it, the pipe left open, `terminal`: on macOS's `script`,
 * which hands it a terminal and the lines through it. What it printed once it ended, or 60 s
 * passed: then its process group is killed.
 */
async function stdinRun(args: readonly string[], terminal: boolean) {
  const command = [process.execPath, cli, ...args];
  const child = Bun.spawn(terminal ? ["/usr/bin/script", "-q", "/dev/null", ...command] : command, {
    cwd: directory, stdin: "pipe", stdout: "pipe", stderr: "pipe", detached: process.platform !== "win32",
    env: { ...process.env, TARVE_NATIVE: darwin ? nativePath() : join(directory, "none") },
  });
  child.stdin.write("first\nsecond\n");
  await child.stdin.flush();
  let ended = true;
  const timer = setTimeout(() => {
    ended = false;
    if (process.platform === "win32") child.kill("SIGKILL");
    else process.kill(-child.pid, "SIGKILL");
  }, 60_000);
  const [code, stdout, stderr] = await Promise.all([child.exited, new Response(child.stdout).text(), new Response(child.stderr).text()]);
  clearTimeout(timer);
  await child.stdin.end();
  return { ended, code, stdout: stdout.trim(), stderr: code === 0 ? "" : stderr };
}

test("the Node.js executable is the one --node names, before node on PATH", () => {
  const given = join(directory, "node-26", "bin", "node");
  expect(nodeExecutable(given)).toBe(given);
  expect(nodeExecutable()).toBe(Bun.which("node") ?? "node");
});

test.skipIf(needsNative || !node)("tarve run --runtime node --node runs the app on that Node.js with no node on PATH", () => {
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
