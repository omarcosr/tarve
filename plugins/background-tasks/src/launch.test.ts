import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { desktopAppKey, type DesktopLaunch } from "./launch";
import * as linux from "./linux";
import * as windows from "./windows";

const cli = resolve(import.meta.dirname, "../../../packages/core/cli.ts");
const node = Bun.which("node");
const directory = mkdtempSync(join(tmpdir(), "tarve-bg-launch-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
const app = join(directory, "app.ts");
// What the app records as its launch, the key of its tasks, the shim it ran under (if any), and
// what a process it starts finds in TARVE_RUN_COMMAND.
writeFileSync(app, [
  `import { spawnSync } from "node:child_process";`,
  `import { desktopAppKey, desktopLaunch } from ${JSON.stringify(resolve(import.meta.dirname, "launch.ts").replace(/\\/g, "/"))};`,
  "const launch = desktopLaunch();",
  `const child = spawnSync(process.execPath, ["-e", "process.stdout.write(JSON.stringify(process.env.TARVE_RUN_COMMAND ?? null))"], { encoding: "utf8", timeout: 30_000 });`,
  "const inherited = JSON.parse(child.stdout);",
  "console.log(`LAUNCH ${JSON.stringify({ launch, key: desktopAppKey(launch.entry), shim: process.env.TARVE_TEST_SHIM ?? null, inherited })}`);",
].join("\n"));

interface Launched { launch: DesktopLaunch; key: string; shim: string | null; inherited: string | null }

/** Runs `command` from `cwd` to its end (failing past 60 s): what the app printed. */
function launched(command: readonly string[], cwd: string, env: Record<string, string> = {}): Launched {
  // The app loads no native library: any path stands for it.
  const run = spawnSync(command[0]!, command.slice(1), { cwd, encoding: "utf8", timeout: 60_000, killSignal: "SIGKILL", env: { ...process.env, TARVE_NATIVE: join(directory, "none"), ...env } });
  if (run.error) throw run.error;
  const line = run.stdout.split(/\r?\n/).find(text => text.startsWith("LAUNCH "));
  if (run.status !== 0 || !line) throw new Error(`${command.join(" ")} exited ${run.status}: ${run.stdout}${run.stderr}`);
  return JSON.parse(line.slice("LAUNCH ".length));
}

for (const [runtime, flags] of [["Bun", []], ["Node.js", ["--runtime", "node"]]] as const) {
  test.skipIf(runtime === "Node.js" && !node)(`${runtime}: under tarve run the scheduler gets tarve run of the entry, which works after the run has ended, under one key; processes the app starts do not get it`, () => {
    const first = launched([process.execPath, cli, "run", "app.ts", ...flags], directory);
    // On Node.js, with the Node.js it ran: the scheduler's PATH need not have it.
    expect(first.launch).toEqual({ command: [process.execPath, cli, "run", app, ...flags, ...runtime === "Node.js" ? [`--node=${node}`] : [], "--"], directory, entry: app });
    expect(first.inherited).toBeNull();
    // The temporary bundle a Node.js run ran is gone; the recorded command starts the app again.
    for (const path of first.launch.command.slice(0, 2)) expect(existsSync(path)).toBe(true);
    const again = launched(first.launch.command, first.launch.directory);
    expect(again).toEqual(first);
    expect(launched([process.execPath, cli, "run", app, ...flags], tmpdir()).key).toBe(first.key);
  }, 120_000);
}

test.skipIf(!node)("through a node shim first on the PATH (as Volta and Scoop install), the app still records tarve run of its entry, under the same key", () => {
  // A shim as those are: a program named node that runs the real one as its child.
  const shims = join(directory, "shims");
  mkdirSync(shims);
  const shim = join(directory, "shim.ts");
  writeFileSync(shim, [
    `import { spawnSync } from "node:child_process";`,
    "const run = spawnSync(process.env.TARVE_TEST_REAL_NODE!, process.argv.slice(2), { stdio: \"inherit\", env: { ...process.env, TARVE_TEST_SHIM: String(process.pid) } });",
    "process.exit(run.status ?? 1);",
  ].join("\n"));
  const built = spawnSync(process.execPath, ["build", "--compile", shim, "--outfile", join(shims, "node")], { encoding: "utf8", timeout: 120_000, killSignal: "SIGKILL" });
  if (built.status !== 0) throw new Error(`compiling the shim failed: ${built.stdout}${built.stderr}`);
  const pathKey = Object.keys(process.env).find(key => key.toUpperCase() === "PATH") ?? "PATH";
  const direct = launched([process.execPath, cli, "run", "app.ts", "--runtime", "node"], directory);
  const shimmed = launched([process.execPath, cli, "run", "app.ts", "--runtime", "node"], directory, { [pathKey]: `${shims}${delimiter}${process.env[pathKey]}`, TARVE_TEST_REAL_NODE: node! });
  expect(shimmed.shim).not.toBeNull();
  const shimNode = Bun.which("node", { PATH: shims })!;
  expect(shimmed.launch).toEqual({ command: [process.execPath, cli, "run", app, "--runtime", "node", `--node=${shimNode}`, "--"], directory, entry: app });
  expect(shimmed.key).toBe(direct.key);
  expect(shimmed.inherited).toBeNull();
}, 240_000);

// The app loads no native library: any path stands for it.
const appEnv = { ...process.env, TARVE_NATIVE: join(directory, "none") };
// The OS scheduler a task registers with: Task Scheduler, or a systemd user manager.
const scheduler = process.platform === "win32" || (process.platform === "linux" && spawnSync("systemctl", ["--user", "show-environment"], { timeout: 30_000 }).status === 0);
// Registers a task when asked to; a launch of the app's own stands for its window as it would open it.
const scheduledApp = [
  `import { appendFileSync } from "node:fs";`,
  `import { defineBackgroundTask, handleBackgroundLaunch, registerBackgroundTask } from ${JSON.stringify(resolve(import.meta.dirname, "index.ts").replace(/\\/g, "/"))};`,
  `defineBackgroundTask("probe", () => { appendFileSync("events.jsonl", JSON.stringify({ ran: process.argv }) + "\\n"); return "success"; });`,
  "if (!handleBackgroundLaunch()) {",
  `  appendFileSync("events.jsonl", JSON.stringify({ window: process.argv }) + "\\n");`,
  `  if (process.argv.includes("register")) await registerBackgroundTask({ id: "probe", handler: "probe", delayMs: 3_600_000 });`,
  "}",
].join("\n");

const options = { encoding: "utf8", timeout: 120_000, killSignal: "SIGKILL", env: appEnv } as const;
/** The task's path in Task Scheduler. */
const taskPath = (key: string, id: string) => windows.taskPath(key, windows.sidIn(spawnSync(windows.system32("whoami.exe"), ["/user", "/fo", "csv", "/nh"], options).stdout), id);

/** What the scheduler has for the app's task: the command it runs (Windows: as Task Scheduler's action gives CreateProcess its command line), and from where. */
function scheduledCommand(key: string, id: string): { run: (cwd: string) => ReturnType<typeof spawnSync>; directory: string } {
  if (process.platform === "win32") {
    const definition = spawnSync(windows.system32("schtasks.exe"), ["/Query", "/TN", taskPath(key, id), "/XML"], options).stdout;
    const field = (name: string) => (new RegExp(`<${name}>([^<]*)</${name}>`).exec(definition)?.[1] ?? "")
      .replace(/&(lt|gt|quot|apos|amp);/g, (_, entity: string) => ({ lt: "<", gt: ">", quot: '"', apos: "'", amp: "&" })[entity]!);
    const command = field("Command");
    return { run: cwd => spawnSync(command, [field("Arguments")], { ...options, cwd, windowsVerbatimArguments: true, argv0: `"${command}"` }), directory: field("WorkingDirectory") };
  }
  const unit = readFileSync(join(linux.unitDirectory(), `${linux.unitName(key, id)}.service`), "utf8");
  const setting = (name: string) => new RegExp(`^${name}=(.*)$`, "m").exec(unit)?.[1] ?? "";
  // As systemd reads ExecStart=: quoted words, C escapes, then %% and $$.
  const words = [...setting("ExecStart").matchAll(/"((?:[^"\\]|\\.)*)"/g)].map(([, word]) => word!
    .replace(/\\(.)/g, (_, char: string) => char === "n" ? "\n" : char === "r" ? "\r" : char).replace(/%%/g, "%").replace(/\$\$/g, "$"));
  return { run: cwd => spawnSync(words[0]!, words.slice(1), { ...options, cwd }), directory: setting("WorkingDirectory").replace(/%%/g, "%") };
}

for (const [runtime, flags] of [["Bun", []], ["Node.js", ["--runtime", "node"]]] as const) {
  test.skipIf(!scheduler || (runtime === "Node.js" && !node))(`${runtime}: a task registered under tarve run runs its handler, with no window, launched as the scheduler has it`, async () => {
    const project = mkdtempSync(join(directory, "scheduled-"));
    writeFileSync(join(project, "scheduled.ts"), scheduledApp);
    const key = desktopAppKey(join(project, "scheduled.ts"));
    const eventsFile = join(project, "events.jsonl");
    const events = () => existsSync(eventsFile) ? readFileSync(eventsFile, "utf8").trim().split("\n").map(line => JSON.parse(line) as { ran?: string[]; window?: string[] }) : [];
    try {
      const registration = spawnSync(process.execPath, [cli, "run", "scheduled.ts", ...flags, "--", "register"], { cwd: project, env: appEnv, encoding: "utf8", timeout: 120_000, killSignal: "SIGKILL" });
      expect({ status: registration.status, output: registration.status === 0 ? "" : `${registration.stdout}${registration.stderr}` }).toEqual({ status: 0, output: "" });
      expect(events().map(event => Object.keys(event))).toEqual([["window"]]);
      rmSync(eventsFile);
      const scheduled = scheduledCommand(key, "probe");
      expect(scheduled.directory).toBe(project);
      const launch = scheduled.run(scheduled.directory);
      expect({ status: launch.status, output: launch.status === 0 ? "" : `${launch.stdout}${launch.stderr}` }).toEqual({ status: 0, output: "" });
      const [ran, ...rest] = events();
      expect(rest).toEqual([]);
      expect(ran?.window).toBeUndefined();
      expect(ran?.ran?.some(item => item.startsWith("--tarve-background-task=id=probe&"))).toBe(true);
      // A one-off task that ran removes itself.
      expect(process.platform === "win32" ? spawnSync(windows.system32("schtasks.exe"), ["/Query", "/TN", taskPath(key, "probe")], options).status !== 0 : linux.read(key, "probe") === undefined).toBe(true);
    } finally {
      // What the uninstaller runs, of the script itself: its tasks have the same key.
      const removal = spawnSync(process.execPath, [join(project, "scheduled.ts"), "--tarve-background-tasks-remove-all"], { ...options, cwd: project });
      expect(`${removal.status} ${removal.stderr}`).toBe("0 ");
    }
  }, 240_000);
}
