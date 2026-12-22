// A stop signal quits a real app (hidden native window, CPU renderer) as app.quit() does: on
// Bun and Node.js under `tarve run`, and on txiki.js. One native app per process.
import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, watch, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { SIGNAL_COPY_MS } from "./src/app/shutdown";
import { nativePath } from "./src/bridge/runtime";

const root = resolve(import.meta.dirname, "../..");
const cli = join(import.meta.dirname, "cli.ts");
const windows = process.platform === "win32";
const darwin = process.platform === "darwin";
/** The app on its own; on macOS through tarve run, which gives its window the main thread (src/main-thread.ts). */
const appCommand = (directory: string) => darwin ? [process.execPath, cli, "run", join(directory, "app.ts")] : [process.execPath, join(directory, "app.ts")];
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const node = Bun.which("node");
const nodeVersion = node ? Bun.spawnSync([node, "--version"]).stdout.toString().trim() : "";
const hasNodeFfi = /^v(?:2[7-9]|[3-9]\d)\.|^v26\.(?:1\d|[2-9]\d)\./.test(nodeVersion);
const txiki = process.env.TARVE_TXIKI ?? Bun.which("tjs");
const LOG = "signals.log";
/** What a terminal's Ctrl+C is to the app: SIGINT on POSIX; on Windows the test can only send Ctrl+Break (SIGBREAK). */
const TERMINAL_SIGNAL = windows ? "SIGBREAK" : "SIGINT";
const TERMINAL_EXIT = windows ? 128 + 21 : 128 + 2;
const CLOSED = ["ready", "app.closed", "plugin onClosed"];

const work = join(root, "work");
mkdirSync(work, { recursive: true });
const directories: string[] = [];
afterAll(() => { for (const directory of directories) rmSync(directory, { recursive: true, force: true }); });

interface FixtureOptions {
  /** The app closes itself once ready (app.close()), and its plugin's cleanup lasts until a stop signal came. */
  closes?: boolean;
  /** The plugin's cleanup never ends. */
  hang?: boolean;
  /** The app listens to the terminal's stop itself: on the second one it saves, then exits with 7. */
  listens?: boolean;
  /** Started by render(), as `tarve dev` reloads it, instead of createApp(); ready once its window is (render() returns then under hot reload, at the close elsewhere). */
  render?: boolean;
  /** The app's onQuitRequest keeps it running. */
  vetoes?: boolean;
}

/** An app whose close request is always refused, with a plugin whose onClosed cleanup is async. */
function fixture({ closes = false, hang = false, listens = false, render = false, vetoes = false }: FixtureOptions = {}): string {
  const directory = mkdtempSync(join(work, "signals-"));
  directories.push(directory);
  const core = resolve(import.meta.dirname, "src").replaceAll("\\", "/");
  writeFileSync(join(directory, "app.ts"), `import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { createApp, definePlugin, render, Text, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
import { stoppedBySignal } from "${core}/app/shutdown.ts";
const lines: string[] = [];
const note = (line: string) => { lines.push(line); writeFileSync(join(process.cwd(), ${JSON.stringify(LOG)}), lines.join("\\n")); };
const cleanup = definePlugin({
  name: "signal-cleanup", version: "1.0.0",
  setup(ctx) {
    ${render ? `ctx.onReady(() => note("ready"));` : ""}
    ctx.onClosed(async () => {
      await new Promise(resolve => setTimeout(resolve, 20));
      ${closes ? "await new Promise<void>(resolve => { const timer = setInterval(() => { if (stoppedBySignal()) { clearInterval(timer); resolve(); } }, 10); });" : ""}
      note("plugin onClosed");
      ${hang ? "setInterval(() => {}, 1000); await new Promise(() => {});" : ""}
    });
  },
});
const view = () => jsx(Window, {
  width: 240, height: 120,
  onCloseRequest: (event: { preventDefault(): void }) => { event.preventDefault(); note("closeRequest"); },
  children: jsx(Text, { children: "signals" }),
});
process.on("exit", code => note("exit " + code));
${render ? `await render(view, { headless: true, renderer: "cpu", plugins: [cleanup] });` : `const app = createApp(view, { headless: true, renderer: "cpu", plugins: [cleanup] });
void app.closed.then(() => note("app.closed"));
await app.ready;
${vetoes ? `app.onQuitRequest(request => { note("quitRequest " + request.reason); request.preventDefault(); });` : ""}`}
${listens ? `let signals = 0;
setInterval(() => {}, 1000);
process.on(${JSON.stringify(TERMINAL_SIGNAL)}, async () => {
  note("listener " + ++signals);
  if (signals < 2) return;
  await new Promise(resolve => setTimeout(resolve, 50));
  note("saved");
  process.exit(7);
});` : ""}
${render ? "" : `note("ready");`}
${closes ? "app.close();" : ""}
`);
  return directory;
}

interface Started {
  /** `terminal`: what Ctrl+C in its terminal does, to the whole process group; `group SIGTERM`: SIGTERM to that group. */
  stop(signal: "terminal" | "SIGTERM" | "group SIGTERM"): void;
  running(): boolean;
  exited(): Promise<number>;
  /** Ends it at once, with no signal to handle: on POSIX its whole process group. */
  kill(): void;
}

/** Windows: a process group of its own, which Ctrl+Break can reach alone (Ctrl+C only reaches the whole console, this test included). */
async function startWindows(argv: string[], cwd: string, env: Record<string, string>): Promise<Started> {
  const { dlopen, ptr } = await import("bun:ffi");
  const { symbols } = dlopen("kernel32.dll", {
    CreateProcessW: { args: ["ptr", "ptr", "ptr", "ptr", "i32", "u32", "ptr", "ptr", "ptr", "ptr"], returns: "i32" },
    GenerateConsoleCtrlEvent: { args: ["u32", "u32"], returns: "i32" },
    WaitForSingleObject: { args: ["u64", "u32"], returns: "u32" },
    GetExitCodeProcess: { args: ["u64", "ptr"], returns: "i32" },
    TerminateProcess: { args: ["u64", "u32"], returns: "i32" },
    CloseHandle: { args: ["u64"], returns: "i32" },
    GetLastError: { args: [], returns: "u32" },
  });
  const wide = (text: string) => Buffer.from(`${text}\0`, "utf16le");
  const startup = new Uint8Array(104);
  new DataView(startup.buffer).setUint32(0, startup.length, true);
  const info = new Uint8Array(24);
  const commandLine = wide(argv.map(arg => `"${arg}"`).join(" "));
  const directory = wide(cwd);
  // Variables sorted by name, each ending in NUL, then one more NUL.
  const environment = wide(Object.entries({ ...process.env, ...env }).filter(([, value]) => value !== undefined)
    .sort(([a], [b]) => a.toUpperCase() < b.toUpperCase() ? -1 : 1).map(([name, value]) => `${name}=${value}\0`).join(""));
  const CREATE_NEW_PROCESS_GROUP = 0x200, CREATE_UNICODE_ENVIRONMENT = 0x400;
  if (!symbols.CreateProcessW(null, ptr(commandLine), null, null, 0, CREATE_NEW_PROCESS_GROUP | CREATE_UNICODE_ENVIRONMENT, ptr(environment), ptr(directory), ptr(startup), ptr(info))) {
    throw new Error(`CreateProcessW failed: ${symbols.GetLastError()}`);
  }
  const fields = new DataView(info.buffer);
  const handle = fields.getBigUint64(0, true);
  const pid = fields.getUint32(16, true);
  symbols.CloseHandle(fields.getBigUint64(8, true));
  const WAIT_TIMEOUT = 258;
  return {
    stop(signal) {
      if (signal !== "terminal") throw new Error("Windows never delivers SIGTERM");
      if (!symbols.GenerateConsoleCtrlEvent(1 /* CTRL_BREAK_EVENT */, pid)) throw new Error(`GenerateConsoleCtrlEvent failed: ${symbols.GetLastError()}`);
    },
    running: () => symbols.WaitForSingleObject(handle, 0) === WAIT_TIMEOUT,
    kill: () => { symbols.TerminateProcess(handle, 1); },
    async exited() {
      try {
        if (symbols.WaitForSingleObject(handle, 30_000) === WAIT_TIMEOUT) {
          symbols.TerminateProcess(handle, 1);
          throw new Error("the app did not exit within 30 s of the signal");
        }
        const code = new Uint32Array(1);
        symbols.GetExitCodeProcess(handle, ptr(code));
        return code[0]!;
      } finally {
        symbols.CloseHandle(handle);
      }
    },
  };
}

/** POSIX: a session (and process group) of its own, as a terminal job is. */
function startPosix(argv: string[], cwd: string, env: Record<string, string>): Started {
  const child = Bun.spawn(argv, { cwd, env: { ...process.env, ...env }, detached: true, stdio: ["ignore", "inherit", "inherit"] });
  const kill = () => { try { process.kill(-child.pid, "SIGKILL"); } catch { /* the group is gone */ } };
  return {
    stop: signal => process.kill(signal === "SIGTERM" ? child.pid : -child.pid, signal === "terminal" ? "SIGINT" : "SIGTERM"),
    running: () => child.exitCode === null && child.signalCode === null,
    kill,
    async exited() {
      const timer = setTimeout(kill, 30_000);
      try {
        return await child.exited;
      } finally {
        clearTimeout(timer);
        // An app its supervisor left behind fails the test, but does not outlive it.
        kill();
      }
    },
  };
}

const start = (argv: string[], cwd: string, env: Record<string, string> = {}) => windows ? startWindows(argv, cwd, env) : startPosix(argv, cwd, env);

function readLog(directory: string): string[] {
  const file = join(directory, LOG);
  return existsSync(file) ? readFileSync(file, "utf8").split("\n").filter(Boolean) : [];
}

/** The app's exit code once it exited; fails with what it logged. */
async function exitCode(app: Started, directory: string): Promise<number> {
  try {
    return await app.exited();
  } catch (error) {
    throw new Error(`${(error as Error).message}; the app logged ${JSON.stringify(readLog(directory))}`);
  }
}

/** The app's log once it holds `line`; fails, ending the app, when it exits first or after 30 s. */
function logged(directory: string, line: string, app: Started): Promise<string[]> {
  const lines = () => readLog(directory);
  return new Promise((resolveLines, reject) => {
    const watcher = watch(directory, () => check());
    const timer = setTimeout(() => finish(new Error(`no "${line}" in the app's log after 30 s: ${JSON.stringify(lines())}`)), 30_000);
    function finish(error?: Error) {
      watcher.close();
      clearTimeout(timer);
      if (error) {
        // `tarve dev` outlives an app that failed to start, waiting for a change to reload it.
        app.kill();
        reject(error);
      } else resolveLines(lines());
    }
    function check() {
      const current = lines();
      if (current.includes(line)) finish();
      // The app's exit is its last note, written while its process (and tarve run) still runs:
      // no file event need follow their end.
      else if (!app.running() || current.some(entry => entry.startsWith("exit "))) finish(new Error(`the app exited before "${line}": ${JSON.stringify(current)}`));
    }
    check();
  });
}

async function stopOnce(argv: (directory: string) => string[] | Promise<string[]>, signal: Parameters<Started["stop"]>[0], code: number, env?: Record<string, string>, options: FixtureOptions = {}): Promise<void> {
  const directory = fixture(options);
  const app = await start(await argv(directory), directory, env);
  await logged(directory, "ready", app);
  app.stop(signal);
  const exited = await exitCode(app, directory);
  // Quit as app.quit() does: the refused close request is never asked; cleanup, then exit.
  const closed = options.render ? CLOSED.filter(line => line !== "app.closed") : CLOSED;
  expect({ log: readLog(directory), exited }).toEqual({ log: [...closed, `exit ${code}`], exited: code });
}

/** After the first stop: whatever comes this long after it is a second stop, not a copy. */
const afterCopies = () => Bun.sleep(SIGNAL_COPY_MS);

test.skipIf(!hasNative)("Bun: a terminal stop closes the app under tarve run, runs its cleanup, then exits", async () => {
  await stopOnce(directory => [process.execPath, cli, "run", join(directory, "app.ts")], "terminal", TERMINAL_EXIT);
}, 60_000);

test.skipIf(!hasNative || !hasNodeFfi)("Node.js: a terminal stop closes the app under tarve run, runs its cleanup, then exits", async () => {
  await stopOnce(directory => [process.execPath, cli, "run", join(directory, "app.ts"), "--runtime", "node"], "terminal", TERMINAL_EXIT);
}, 60_000);

// The bundle `tarve build --runtime txiki` compiles (TARVE_TXIKI_DEBUG keeps it), run by tjs: the
// built Windows executable is a GUI program, with no console to send it Ctrl+C or Ctrl+Break.
test.skipIf(!hasNative || !txiki)("txiki.js: a stop signal closes the app, runs its cleanup, then exits", async () => {
  const { buildTxiki } = await import("./txiki-build");
  await stopOnce(async directory => {
    const bundle = join(directory, "app.js");
    process.env.TARVE_TXIKI_DEBUG = bundle;
    try {
      await buildTxiki({ entrypoint: join(directory, "app.ts"), outfile: join(directory, `signals${windows ? ".exe" : ""}`), nativeLibrary: nativePath() });
    } finally {
      delete process.env.TARVE_TXIKI_DEBUG;
    }
    return [txiki!, "run", bundle];
  }, "terminal", TERMINAL_EXIT, { TARVE_NATIVE: nativePath() });
}, 120_000);

// Windows never delivers SIGTERM: a process there is terminated, not signalled.
test.skipIf(!hasNative || windows)("tarve run passes SIGTERM on to the app, which closes gracefully", async () => {
  await stopOnce(directory => [process.execPath, cli, "run", join(directory, "app.ts")], "SIGTERM", 128 + 15);
}, 60_000);

// Also sent by `timeout -s TERM` and systemd's stop: the app gets it from the group and from tarve run.
test.skipIf(!hasNative || windows)("SIGTERM to tarve run's whole process group closes the app gracefully", async () => {
  await stopOnce(directory => [process.execPath, cli, "run", join(directory, "app.ts")], "group SIGTERM", 128 + 15);
}, 60_000);

/** What npm does: passes the signal on to the script it runs, which the terminal's Ctrl+C reached too. */
const NPM_RELAY = `import { spawn } from "node:child_process";
const child = spawn(process.argv[2], process.argv.slice(3), { stdio: "inherit" });
process.on("SIGINT", () => child.kill("SIGINT"));
child.on("exit", code => process.exit(code ?? 1));
`;

// On Windows npm's child.kill() terminates the script's shell instead.
for (const [name, argv] of [
  ["tarve run", (directory: string) => [process.execPath, cli, "run", join(directory, "app.ts")]],
  ["the app", (directory: string) => [process.execPath, join(directory, "app.ts")]],
] as const) {
  const direct = darwin && name === "the app";
  test.skipIf(!hasNative || windows || direct)(`Ctrl+C that npm also passes on to ${name} closes the app gracefully${direct ? " (skipped: on macOS an app starts through tarve run, the test above)" : ""}`, async () => {
    const directory = fixture();
    const relay = join(directory, "npm-relay.mjs");
    writeFileSync(relay, NPM_RELAY);
    const app = await start([process.execPath, relay, ...argv(directory)], directory);
    await logged(directory, "ready", app);
    app.stop("terminal");
    const exited = await exitCode(app, directory);
    expect({ log: readLog(directory), exited }).toEqual({ log: [...CLOSED, `exit ${TERMINAL_EXIT}`], exited: TERMINAL_EXIT });
  }, 60_000);
}

test.skipIf(!hasNative)("an app that listens to the stop signal itself decides when the process exits", async () => {
  const directory = fixture({ listens: true });
  const app = await start(appCommand(directory), directory);
  await logged(directory, "ready", app);
  app.stop("terminal");
  await logged(directory, "plugin onClosed", app);
  await afterCopies();
  expect(readLog(directory)).toEqual(["ready", "listener 1", "app.closed", "plugin onClosed"]);
  // Not at once either: the listener saves first.
  app.stop("terminal");
  const exited = await exitCode(app, directory);
  expect({ log: readLog(directory), exited }).toEqual({ log: ["ready", "listener 1", "app.closed", "plugin onClosed", "listener 2", "saved", "exit 7"], exited: 7 });
}, 60_000);

for (const [runtime, flags] of [["Bun", []], ["Node.js", ["--runtime", "node"]]] as const) {
  test.skipIf(!hasNative || (runtime === "Node.js" && !hasNodeFfi))(`${runtime}: tarve dev (hot reload) exits as a stop signal says`, async () => {
    await stopOnce(directory => [process.execPath, cli, "dev", join(directory, "app.ts"), ...flags], "terminal", TERMINAL_EXIT, {}, { render: true });
  }, 60_000);
}

test.skipIf(!hasNative)("an app whose onQuitRequest keeps it stays running, and a second signal exits at once", async () => {
  const directory = fixture({ vetoes: true });
  const app = await start(appCommand(directory), directory);
  await logged(directory, "ready", app);
  app.stop("terminal");
  expect(await logged(directory, "quitRequest signal", app)).toEqual(["ready", "quitRequest signal"]);
  await afterCopies();
  expect(app.running()).toBe(true);
  app.stop("terminal");
  const exited = await exitCode(app, directory);
  expect({ log: readLog(directory), exited }).toEqual({ log: ["ready", "quitRequest signal", `exit ${TERMINAL_EXIT}`], exited: TERMINAL_EXIT });
}, 60_000);

test.skipIf(!hasNative)("a stop signal after the app closed itself, while its cleanup runs, exits as the signal says once the cleanup ran", async () => {
  const directory = fixture({ closes: true });
  const app = await start(appCommand(directory), directory);
  await logged(directory, "app.closed", app);
  app.stop("terminal");
  const exited = await exitCode(app, directory);
  expect({ log: readLog(directory), exited }).toEqual({ log: [...CLOSED, `exit ${TERMINAL_EXIT}`], exited: TERMINAL_EXIT });
}, 60_000);

test.skipIf(!hasNative)("a second signal while the app shuts down exits at once", async () => {
  const directory = fixture({ hang: true });
  const app = await start(appCommand(directory), directory);
  await logged(directory, "ready", app);
  app.stop("terminal");
  // The cleanup never ends: only the second signal ends the process.
  expect(await logged(directory, "plugin onClosed", app)).toEqual(CLOSED);
  await afterCopies();
  expect(app.running()).toBe(true);
  app.stop("terminal");
  const exited = await exitCode(app, directory);
  expect({ log: readLog(directory), exited }).toEqual({ log: [...CLOSED, `exit ${TERMINAL_EXIT}`], exited: TERMINAL_EXIT });
}, 60_000);

// `bunx tarve` and npm scripts start the CLI with Node.js, which hands a Bun app over to a Bun CLI.
test.skipIf(!hasNative || windows || !node)("a second SIGTERM to the Node.js CLI that handed over to Bun reaches the app", async () => {
  const directory = fixture({ hang: true });
  const bundled = await Bun.build({ entrypoints: [cli], outdir: directory, naming: "cli.js", target: "node", external: ["esbuild", "resedit"] });
  if (!bundled.success) throw new AggregateError(bundled.logs, "Could not bundle the CLI for Node.js");
  // Beside cli.js, as in the npm package (scripts/package.ts): macOS's tarve run preloads it.
  const boot = await Bun.build({ entrypoints: [join(import.meta.dirname, "main-thread-boot.ts")], outdir: directory, naming: "main-thread-boot.js", target: "bun" });
  if (!boot.success) throw new AggregateError(boot.logs, "Could not bundle main-thread-boot");
  const app = await start([node!, join(directory, "cli.js"), "run", join(directory, "app.ts"), "--runtime", "bun"], directory, { TARVE_NATIVE: nativePath() });
  await logged(directory, "ready", app);
  app.stop("SIGTERM");
  expect(await logged(directory, "plugin onClosed", app)).toEqual(CLOSED);
  await afterCopies();
  app.stop("SIGTERM");
  const exited = await exitCode(app, directory);
  expect({ log: readLog(directory), exited }).toEqual({ log: [...CLOSED, "exit 143"], exited: 143 });
}, 60_000);

// While native forwards SIGINT and SIGTERM to the app (macOS, native/src/bridge/main_loop.rs), a
// child the app starts still gets their default action: /bin/sleep keeps what it was given.
const CHILD_SIGTERM = `import { spawn } from "node:child_process";
const child = spawn("/bin/sleep", ["30"], { stdio: "ignore" });
const ended = new Promise(resolve => child.once("exit", (code, signal) => resolve(signal ?? code)));
child.kill("SIGTERM");
console.log("CHILD " + await ended);
`;
const BUN_CHILD_SIGTERM = `const child = Bun.spawn(["/bin/sleep", "30"], { stdio: ["ignore", "ignore", "ignore"] });
child.kill("SIGTERM");
await child.exited;
console.log("CHILD " + (child.signalCode ?? child.exitCode));
`;

/** How its child ended, as the app `source` printed it, run by `command`; else what it wrote to stderr. */
async function childEnd(source: string, command: (file: string, directory: string) => string[] | Promise<string[]>, env: Record<string, string> = {}): Promise<string> {
  const directory = mkdtempSync(join(work, "child-signal-"));
  directories.push(directory);
  const file = join(directory, "app.ts");
  writeFileSync(file, source);
  const child = Bun.spawn(await command(file, directory), { cwd: directory, env: { ...process.env, ...env }, stdout: "pipe", stderr: "pipe" });
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  return stdout.split("\n").find(line => line.startsWith("CHILD ")) ?? stderr;
}

const bunApp = (file: string) => darwin ? [process.execPath, cli, "run", file] : [process.execPath, file];
for (const [name, source, command] of [
  ["Bun: Bun.spawn", BUN_CHILD_SIGTERM, bunApp],
  ["Bun: node:child_process", CHILD_SIGTERM, bunApp],
  ["Node.js: node:child_process", CHILD_SIGTERM, (file: string) => [process.execPath, cli, "run", file, "--runtime", "node"]],
] as const) {
  test.skipIf(!hasNative || windows || (name.startsWith("Node.js") && !hasNodeFfi))(`${name}: a child the app starts dies on SIGTERM`, async () => {
    expect(await childEnd(source, command)).toBe("CHILD SIGTERM");
  }, 120_000);
}

async function txikiApp(file: string, directory: string): Promise<string[]> {
  const { buildTxiki } = await import("./txiki-build");
  const bundle = join(directory, "app.js");
  process.env.TARVE_TXIKI_DEBUG = bundle;
  try {
    await buildTxiki({ entrypoint: file, outfile: join(directory, "app"), nativeLibrary: nativePath() });
  } finally {
    delete process.env.TARVE_TXIKI_DEBUG;
  }
  return [txiki!, "run", bundle];
}

test.skipIf(!hasNative || windows || !txiki)("txiki.js: node:child_process: a child the app starts dies on SIGTERM", async () => {
  expect(await childEnd(CHILD_SIGTERM, txikiApp, { TARVE_NATIVE: nativePath() })).toBe("CHILD SIGTERM");
}, 120_000);

// Elsewhere the process waits for the timer.
test.skipIf(!hasNative || !darwin || !txiki)("txiki.js on macOS: a process that ends with its app still to start says so", async () => {
  const source = "async function main() {\n  await new Promise(resolve => setTimeout(resolve, 60_000));\n  console.log(\"CHILD waited\");\n}\nvoid main();\n";
  expect(await childEnd(source, txikiApp, { TARVE_NATIVE: nativePath() })).toContain("await that function at the entry's top level");
}, 120_000);
