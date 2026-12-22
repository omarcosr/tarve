// End to end over a local HTTP server: an installed app downloads a delta (or, when the delta is
// bad, the whole executable), installs it with rollback and restarts; a release that crashes or
// hangs on its first start is replaced by the previous version again, which then stays on it.
// The "executables" are copies of the running Bun with the version appended: they run the
// app script below, so no Tarve build is needed.
import { afterAll, describe, expect, spyOn, test } from "bun:test";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import * as fs from "node:fs";
import { appendFileSync, chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, rmdirSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, delimiter, dirname, join } from "node:path";
import { updatePlatform, watchdogScript } from "./src/updates";
import { resumeUpdateTrial, shellString, updateFiles, watchdogRuns, windowsCommandLine } from "./src/update-trial";
import { generateUpdateKeys, release } from "./updates-build";

const root = mkdtempSync(join(tmpdir(), "tarve-rollback-"));
const keys = generateUpdateKeys();
const host = updatePlatform();
const suffix = process.platform === "win32" ? ".exe" : "";
const out = join(root, "out");
mkdirSync(out);
const asked: string[] = [];
const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  fetch(request) {
    const name = decodeURIComponent(new URL(request.url).pathname.slice(1));
    asked.push(name);
    const file = join(out, name);
    return existsSync(file) ? new Response(Bun.file(file)) : new Response("missing", { status: 404 });
  },
});
afterAll(() => {
  server.stop(true);
  rmSync(root, { recursive: true, force: true });
});

const script = join(root, "app.ts");
writeFileSync(script, [
  `import { spawn } from "node:child_process";`,
  `import { appendFileSync, closeSync, openSync, readSync, statSync, writeFileSync } from "node:fs";`,
  `import { checkForUpdate, confirmUpdate, downloadUpdate, installUpdate } from ${JSON.stringify(join(import.meta.dir, "src", "updates.ts"))};`,
  `import { resumeUpdateTrial, trialMarker } from ${JSON.stringify(join(import.meta.dir, "src", "update-trial.ts"))};`,
  // First, as update-boot.ts does in a built executable; this copy of Bun runs the script, so the arguments it starts with begin at argv[1].
  `trialMarker();`,
  `resumeUpdateTrial(process.execPath, process.argv.slice(1));`,
  `const [log, url, publicKey, timeoutMs] = process.argv.slice(2);`,
  `const tail = new Uint8Array(16);`,
  `const fd = openSync(process.execPath, "r");`,
  `readSync(fd, tail, 0, 16, statSync(process.execPath).size - 16);`,
  `closeSync(fd);`,
  `const version = new TextDecoder().decode(tail).trim();`,
  `appendFileSync(log, version + "\\n");`,
  `if (version === "1.0.2") process.exit(3);`,
  // A hung release with a helper process of its own in a session of its own (detached), which also keeps the executable in use.
  `if (version === "1.0.3") {`,
  `  const helper = spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore", detached: true });`,
  `  writeFileSync(log + ".pids", JSON.stringify([process.pid, helper.pid]));`,
  `  setInterval(() => {}, 1000);`,
  `} else {`,
  `  confirmUpdate();`,
  `  const update = await checkForUpdate({ url, publicKey, currentVersion: version, name: "Rollback" });`,
  `  if (update) installUpdate(await downloadUpdate(update), { args: process.argv.slice(1), rollback: { timeoutMs: Number(timeoutMs) } });`,
  `  else appendFileSync(log, "current\\n");`,
  `}`,
].join("\n"));

/** This Bun with `version` appended: it still runs as Bun, and the app script reads the version back. */
function build(version: string): string {
  const path = join(root, "builds", version, `App${suffix}`);
  mkdirSync(join(root, "builds", version), { recursive: true });
  copyFileSync(process.execPath, path);
  appendFileSync(path, version.padEnd(16));
  return path;
}

function publish(version: string, from: string) {
  release({ version, name: "Rollback", artifacts: [`${host}=${build(version)}`], deltas: [`${host}=${build(from)}`], privateKey: keys.privateKey, outDir: out });
}

/** Installs `version` in a folder of its own, runs it until its log shows `until`, and returns the log. */
async function run(folder: string, version: string | undefined, until: RegExp, timeoutMs = 4000): Promise<{ log: string; exe: string }> {
  const exe = join(root, folder, `App${suffix}`);
  if (version) {
    mkdirSync(join(root, folder), { recursive: true });
    copyFileSync(join(root, "builds", version, `App${suffix}`), exe);
  }
  const log = join(root, folder, "log.txt");
  writeFileSync(log, "");
  asked.length = 0;
  spawn(exe, [script, log, `http://127.0.0.1:${server.port}/latest.json`, keys.publicKey, String(timeoutMs)], { stdio: "ignore", cwd: join(root, folder) });
  const deadline = Date.now() + 60_000;
  while (!until.test(readFileSync(log, "utf8")) && Date.now() < deadline) await Bun.sleep(100);
  return { log: readFileSync(log, "utf8"), exe };
}

const same = (a: string, b: string) => readFileSync(a).equals(readFileSync(b));
/** Resolves once `ready` holds, polling; rejects after `ms`. */
async function until(ready: () => boolean, ms = 60_000): Promise<void> {
  const deadline = Date.now() + ms;
  while (!ready()) {
    if (Date.now() > deadline) throw new Error(`still waiting after ${ms} ms`);
    await Bun.sleep(100);
  }
}
const lines = (log: string) => readFileSync(log, "utf8").split("\n").filter(Boolean);

/** Stops the helper the hung release started in `folder`, should it outlive the rollback. */
function stopHelper(folder: string): void {
  const [, helper] = JSON.parse(readFileSync(join(root, folder, "log.txt.pids"), "utf8")) as number[];
  try {
    process.kill(helper!, "SIGKILL");
  } catch {}
}
const deltaOf = (version: string) => `App-${version}-${host}-from-`;

// Delta updates and rollback are for Windows and Linux (README): `tarve release` refuses a delta
// for darwin-*, and the rollback watchdog needs flock and setsid (util-linux), which macOS lacks.
const darwin = process.platform === "darwin";
describe.skipIf(darwin)(`updates end to end${darwin ? " (skipped: macOS updates replace the whole .app, with no delta or rollback)" : ""}`, () => {
  test("a bad delta falls back to the whole executable", async () => {
    publish("1.0.1", "1.0.0");
    const deltaFile = (JSON.parse(JSON.parse(readFileSync(join(out, "latest.json"), "utf8")).payload).platforms[host].deltas[0].url) as string;
    expect(deltaFile.startsWith(deltaOf("1.0.1"))).toBe(true);
    const good = readFileSync(join(out, deltaFile));
    writeFileSync(join(out, deltaFile), Buffer.from(good).fill(1, good.length - 8));
    try {
      const { log, exe } = await run("fallback", "1.0.0", /current/);
      expect(log).toBe("1.0.0\n1.0.1\ncurrent\n");
      expect(asked.filter(name => name !== "latest.json")).toEqual([deltaFile, `App-1.0.1-${host}${suffix}`]);
      expect(same(exe, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    } finally {
      writeFileSync(join(out, deltaFile), good);
    }
  }, 120_000);

  test("the delta rebuilds the new version, which confirms its trial and stays", async () => {
    const { log, exe } = await run("delta", "1.0.0", /current/);
    expect(log).toBe("1.0.0\n1.0.1\ncurrent\n");
    expect(asked.filter(name => name !== "latest.json").every(name => name.startsWith(deltaOf("1.0.1")))).toBe(true);
    expect(same(exe, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    const deadline = Date.now() + 10_000;
    while (existsSync(`${exe}.update-trial`) && Date.now() < deadline) await Bun.sleep(100);
    expect(existsSync(`${exe}.update-trial`)).toBe(false);
    expect(existsSync(`${exe}.update-bad`)).toBe(false);
  }, 120_000);

  test("a release that crashes on its first start is rolled back and not offered again", async () => {
    publish("1.0.2", "1.0.1");
    const { log, exe } = await run("delta", undefined, /current/);
    expect(log).toBe("1.0.1\n1.0.2\n1.0.1\ncurrent\n");
    expect(same(exe, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    expect(existsSync(`${exe}.update-bad`)).toBe(true);
  }, 120_000);

  test("a release that does not confirm within the trial time is stopped with what it started and rolled back", async () => {
    publish("1.0.3", "1.0.1");
    // Quotes, typographic quotes, a $ and non-ASCII letters in the path reach the watchdog intact.
    const folder = "hang it's ‘ünï’ $HOME";
    const { log, exe } = await run(folder, "1.0.1", /current/, 3000);
    expect(log).toBe("1.0.1\n1.0.3\n1.0.1\ncurrent\n");
    expect(same(exe, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    const [app, helper] = JSON.parse(readFileSync(join(root, folder, "log.txt.pids"), "utf8")) as number[];
    expect(() => process.kill(app!, 0)).toThrow();
    // The helper left the app's session and process group, but runs the failed build: the restore ends it, user scope or not.
    expect(() => process.kill(helper!, 0)).toThrow();
    expect(readFileSync(`${exe}.update-bad`, "utf8")).toBe(`${sha(join(root, "builds", "1.0.3", `App${suffix}`))}\n`);
    // The watchdog starts the previous version before the trial's files go, the record last.
    await until(() => !existsSync(updateFiles(exe).trial));
    for (const file of ["old", "fresh", "alive", "watchdog", "healthy"] as const) expect(existsSync(updateFiles(exe)[file])).toBe(false);
  }, 120_000);

  /**
   * What a restart (or a killed watchdog) leaves mid-update in `folder`: the trial record, the
   * watchdog script (unless `script` is false), a heartbeat gone stale, and the builds as the step
   * it stopped at left them. The start that picks it up passes its own arguments on.
   */
  function interrupted(folder: string, state: { exe: string; old?: string; fresh?: string; trial?: string; bad?: string[]; script?: boolean }): string {
    const exe = join(root, folder, `App${suffix}`);
    mkdirSync(join(root, folder), { recursive: true });
    const files = updateFiles(exe);
    copyFileSync(builtAs(state.exe), exe);
    if (state.old) copyFileSync(builtAs(state.old), files.old);
    if (state.fresh) copyFileSync(builtAs(state.fresh), files.fresh);
    const trial = sha(builtAs(state.trial ?? "1.0.3"));
    writeFileSync(files.trial, `${trial}\n`);
    if (state.bad) writeFileSync(files.bad, state.bad.map(version => `${sha(builtAs(version))}\n`).join(""));
    if (state.script !== false) writeFileSync(files.watchdog, watchdogScript(exe, trial, 3000));
    writeFileSync(files.alive, "");
    const stale = new Date(Date.now() - 60_000);
    utimesSync(files.alive, stale, stale);
    return exe;
  }

  /** The app's arguments in `folder` (its script, log, update URL, key and trial time). */
  const appArgs = (folder: string) => [script, join(root, folder, "log.txt"), `http://127.0.0.1:${server.port}/latest.json`, keys.publicKey, "3000"];

  /** Runs the startup check of `exe` with `args` in this process, as update-boot.ts does; true when it handed the start over (and would have exited with 0). */
  function handedFromHere(exe: string, args: string[]): boolean {
    const exit = process.exit;
    let code: number | undefined;
    process.exit = ((value?: number) => {
      code = value ?? 0;
      throw new Error("exit");
    }) as typeof process.exit;
    try {
      resumeUpdateTrial(exe, args);
    } catch (error) {
      if (code === undefined) throw error;
    } finally {
      process.exit = exit;
    }
    return code === 0;
  }

  /** A launch of the app in `folder` handed to a watchdog, as a start writes it. */
  const launchRequest = (folder: string) => {
    const directory = join(root, folder), args = appArgs(folder);
    return process.platform === "win32" ? `${directory}\n${windowsCommandLine(args)}` : `directory=${shellString(directory)}\nset --${args.map(arg => ` ${shellString(arg)}`).join("")}\n`;
  };
  const launchesIn = (exe: string) => readdirSync(dirname(exe)).filter(name => name.startsWith(basename(updateFiles(exe).launch)));

  /** Runs `command`, which says something once it holds what it holds, until the result is called. */
  async function holding(command: string, args: string[]): Promise<() => Promise<void>> {
    const holder = spawn(command, args, { stdio: ["pipe", "pipe", "ignore"], windowsHide: true });
    const exited = new Promise(resolve => holder.once("exit", resolve));
    await new Promise<void>((resolve, reject) => {
      holder.stdout!.once("data", () => resolve());
      holder.once("exit", () => reject(new Error(`${command} ended before it held anything`)));
    });
    return async () => {
      holder.stdin!.end();
      await exited;
    };
  }
  /** Opens `path` from another process on Windows, sharing `share` (a FileShare name), until the result is called. */
  const windowsHolding = (path: string, share: string) =>
    holding("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", `$h = [IO.File]::Open('${path}', 'OpenOrCreate', 'Read', '${share}'); [Console]::Out.WriteLine('held'); [void][Console]::In.ReadToEnd(); $h.Close()`]);

  test("two watchdogs of one trial: the second hands its launch to the first, which tries the release once and then starts both", async () => {
    const exe = interrupted("two watchdogs", { exe: "1.0.1", old: "1.0.1", fresh: "1.0.3" });
    const log = join(root, "two watchdogs", "log.txt");
    writeFileSync(log, "");
    // Each from a start that exits at once, as a start that finds the watchdog gone does.
    const launch = `import { launchWatchdog } from ${JSON.stringify(join(import.meta.dir, "src", "update-trial.ts"))}; launchWatchdog(${JSON.stringify(exe)}, ${JSON.stringify(appArgs("two watchdogs"))}, ${JSON.stringify(join(root, "two watchdogs"))});`;
    const starts = [0, 1].map(() => new Promise(resolve => spawn(process.execPath, ["-e", launch], { stdio: "ignore" }).once("exit", resolve)));
    await Promise.all(starts);
    await until(() => lines(log).filter(line => line === "current").length === 2);
    stopHelper("two watchdogs");
    // The release once, then the previous version for each launch.
    expect(lines(log)[0]).toBe("1.0.3");
    expect(lines(log).sort()).toEqual(["1.0.1", "1.0.1", "1.0.3", "current", "current"]);
    expect(same(exe, builtAs("1.0.1"))).toBe(true);
    expect(readFileSync(`${exe}.update-bad`, "utf8")).toBe(`${sha(builtAs("1.0.3"))}\n`);
    await until(() => !existsSync(updateFiles(exe).trial));
    for (const file of ["fresh", "watchdog", "healthy"] as const) expect(existsSync(updateFiles(exe)[file])).toBe(false);
  }, 120_000);

  test("a launch during a trial is handed to the watchdog and starts once the trial is decided; the restore ends the failed build wherever it runs", async () => {
    const folder = join(root, "second launch");
    const exe = interrupted("second launch", { exe: "1.0.1", old: "1.0.1", fresh: "1.0.3" });
    const log = join(folder, "log.txt");
    writeFileSync(log, "");
    spawn(exe, appArgs("second launch"), { stdio: "ignore", cwd: folder });
    await until(() => lines(log).includes("1.0.3"));
    // A second launch, as from a second click: it leaves at once, before the verdict, without running the release.
    const second = spawn(exe, appArgs("second launch"), { stdio: "ignore", cwd: folder });
    expect(await Promise.race([new Promise(resolve => second.once("exit", resolve)), Bun.sleep(15_000).then(() => "still running")])).toBe(0);
    expect(existsSync(updateFiles(exe).trial)).toBe(true);
    // Two more from one process id, as Windows hands a later start the id of one gone: neither replaces the other.
    expect([handedFromHere(exe, appArgs("second launch")), handedFromHere(exe, appArgs("second launch"))]).toEqual([true, true]);
    // The release running outside the watchdog's job or scope, without the startup check (as a process that left the job).
    const stray = spawn(exe, ["-e", "setInterval(() => {}, 1000)"], { stdio: "ignore" });
    const strayEnded = new Promise(resolve => stray.once("exit", () => resolve("ended")));
    try {
      await until(() => lines(log).filter(line => line === "current").length === 4);
      stopHelper("second launch");
      expect(lines(log)[0]).toBe("1.0.3");
      expect(lines(log).sort()).toEqual(["1.0.1", "1.0.1", "1.0.1", "1.0.1", "1.0.3", "current", "current", "current", "current"]);
      expect(same(exe, builtAs("1.0.1"))).toBe(true);
      expect(await Promise.race([strayEnded, Bun.sleep(5000).then(() => "still running")])).toBe("ended");
      await until(() => !existsSync(updateFiles(exe).trial));
      for (const file of ["fresh", "watchdog", "healthy"] as const) expect(existsSync(updateFiles(exe)[file])).toBe(false);
      expect(launchesIn(exe)).toEqual([]);
    } finally {
      stray.kill("SIGKILL");
    }
  }, 120_000);

  test("a start checking for the watchdog while another start checks sees none, and one a watchdog holds", async () => {
    const exe = join(root, "checks", `App${suffix}`);
    mkdirSync(dirname(exe), { recursive: true });
    const { lock } = updateFiles(exe);
    writeFileSync(lock, "");
    // The lock held from another process, shared as a start's check holds it or exclusively as a watchdog does.
    const held = (shared: boolean) => process.platform === "win32"
      ? windowsHolding(lock, shared ? "ReadWrite" : "None")
      : holding("flock", [shared ? "-s" : "-x", lock, "sh", "-c", "echo held; cat >/dev/null"]);
    let release = await held(true);
    try {
      expect(watchdogRuns(exe)).toBe(false);
    } finally {
      await release();
    }
    release = await held(false);
    try {
      expect(watchdogRuns(exe)).toBe(true);
    } finally {
      await release();
    }
  }, 60_000);

  const windows = process.platform === "win32";
  test.skipIf(windows)(`a start whose check fails once its launch is handed over takes the launch back and runs itself${windows ? " (skipped: on Windows the check is one open of the lock, which fails after the one before it only in a race)" : ""}`, () => {
    const folder = join(root, "check fails");
    const exe = join(folder, `App${suffix}`);
    mkdirSync(folder, { recursive: true });
    const files = updateFiles(exe);
    writeFileSync(files.trial, `${"0".repeat(64)}\n`);
    writeFileSync(files.alive, "");
    // A flock that says a watchdog holds the lock, then cannot run (its interpreter is a folder): the check before the hand-over
    // passes, the one after it throws.
    const bin = join(folder, "bin"), flock = join(bin, "flock");
    mkdirSync(bin);
    writeFileSync(flock, `#!/bin/sh\nprintf '#!/\\n' > "$0.next"; chmod +x "$0.next"; mv "$0.next" "$0"\nexit 1\n`, { mode: 0o755 });
    const path = process.env.PATH, error = console.error, said: string[] = [];
    process.env.PATH = `${bin}:${path}`;
    console.error = (message: string) => said.push(message);
    try {
      expect(handedFromHere(exe, [])).toBe(false);
    } finally {
      process.env.PATH = path;
      console.error = error;
    }
    expect(said).toEqual([expect.stringContaining("could not hand this start of App to its update watchdog, starting outside it")]);
    expect(launchesIn(exe)).toEqual([]);
  });

  test("a start that cannot check the lock carries on as when no watchdog runs, and says so when it cannot end the trial either", () => {
    const folder = join(root, "check broken");
    const exe = join(folder, `App${suffix}`);
    mkdirSync(folder, { recursive: true });
    const files = updateFiles(exe);
    writeFileSync(files.trial, `${"0".repeat(64)}\n`);
    writeFileSync(files.alive, "");
    // A lock the check cannot open (read-only, on Windows) or a flock that cannot run (its interpreter is a folder).
    const bin = join(folder, "bin");
    if (windows) {
      writeFileSync(files.lock, "");
      chmodSync(files.lock, 0o444);
    } else {
      mkdirSync(bin);
      writeFileSync(join(bin, "flock"), "#!/\n", { mode: 0o755 });
    }
    const path = process.env.PATH, error = console.error, said: string[] = [];
    if (!windows) process.env.PATH = `${bin}:${path}`;
    console.error = (message: string) => said.push(message);
    try {
      // Its heartbeat fresh: an install or cleanup holds the record, and the start carries on.
      expect(handedFromHere(exe, [])).toBe(false);
      expect(said).toEqual([]);
      // Its heartbeat stale: the trial cannot end either, which the start says, and carries on.
      const stale = new Date(Date.now() - 60_000);
      utimesSync(files.alive, stale, stale);
      expect(handedFromHere(exe, [])).toBe(false);
    } finally {
      process.env.PATH = path;
      console.error = error;
      if (windows) chmodSync(files.lock, 0o666);
    }
    expect(said).toEqual([expect.stringContaining(`the update trial of ${basename(exe)} could not end without its watchdog`)]);
    expect(existsSync(files.trial)).toBe(true);
  });

  test("a start that cannot take its launch back from a watchdog that began to close says why and runs itself", async () => {
    const folder = join(root, "withdraw fails");
    const exe = join(folder, `App${suffix}`);
    mkdirSync(folder, { recursive: true });
    const files = updateFiles(exe);
    writeFileSync(files.trial, `${"0".repeat(64)}\n`);
    writeFileSync(files.alive, "");
    writeFileSync(files.lock, "");
    const release = await (windows ? windowsHolding(files.lock, "None") : holding("flock", ["-x", files.lock, "sh", "-c", "echo held; cat >/dev/null"]));
    // Once the launch is handed over the watchdog begins to close (its heartbeat goes), and a scanner opened the launch
    // without letting it be renamed.
    const rename = fs.renameSync;
    const renames = spyOn(fs, "renameSync").mockImplementation((from: fs.PathLike, to: fs.PathLike) => {
      if (String(from).startsWith(files.launch) && String(to).endsWith(".tmp")) throw Object.assign(new Error(`EPERM: operation not permitted, rename '${from}'`), { code: "EPERM" });
      rename(from, to);
      if (String(to).startsWith(files.launch)) rmSync(files.alive);
    });
    const error = console.error, said: string[] = [];
    console.error = (message: string) => said.push(message);
    try {
      expect(handedFromHere(exe, [])).toBe(false);
    } finally {
      renames.mockRestore();
      console.error = error;
      await release();
    }
    expect(said).toEqual([expect.stringContaining(`could not hand this start of ${basename(exe)} to its update watchdog, starting outside it: EPERM`)]);
  }, 60_000);

  test("a restore that keeps failing keeps the lock and its heartbeat, takes launches meanwhile, and starts them with its own once the previous build is back", async () => {
    const folder = join(root, "stuck restore");
    const exe = interrupted("stuck restore", { exe: "1.0.1", old: "1.0.1", fresh: "1.0.3" });
    const files = updateFiles(exe);
    const log = join(folder, "log.txt");
    writeFileSync(log, "");
    spawn(exe, appArgs("stuck restore"), { stdio: "ignore", cwd: folder });
    await until(() => existsSync(`${log}.pids`));
    // Nothing a watchdog could see or end keeps the previous build out: on Windows a handle that does not share deleting (a
    // scanner's), on Linux, where only a failing rename can, a folder standing where it was.
    let release: () => Promise<void>;
    if (process.platform === "win32") release = await windowsHolding(files.old, "Read");
    else {
      const parked = join(folder, "parked");
      renameSync(files.old, parked);
      mkdirSync(files.old);
      release = async () => {
        rmdirSync(files.old);
        renameSync(parked, files.old);
      };
    }
    try {
      const failed = sha(builtAs("1.0.3"));
      await until(() => existsSync(files.bad) && readFileSync(files.bad, "utf8").includes(failed));
      const recorded = statSync(files.bad).mtimeMs;
      // Past twice the 10 s a Windows restore tries for in one go: still holding the lock and beating.
      await until(() => existsSync(files.alive) && statSync(files.alive).mtimeMs > recorded + 25_000, 45_000);
      expect(watchdogRuns(exe)).toBe(true);
      expect(existsSync(files.trial)).toBe(true);
      expect(lines(log)).toEqual(["1.0.3"]);
      // A launch meanwhile hands itself over and leaves at once.
      const second = spawn(exe, appArgs("stuck restore"), { stdio: "ignore", cwd: folder });
      expect(await Promise.race([new Promise(resolve => second.once("exit", resolve)), Bun.sleep(15_000).then(() => "still running")])).toBe(0);
    } finally {
      await release();
    }
    await until(() => lines(log).filter(line => line === "current").length === 2);
    stopHelper("stuck restore");
    expect(lines(log).sort()).toEqual(["1.0.1", "1.0.1", "1.0.3", "current", "current"]);
    expect(same(exe, builtAs("1.0.1"))).toBe(true);
    await until(() => !existsSync(files.trial));
    for (const file of ["old", "fresh", "alive", "watchdog", "healthy"] as const) expect(existsSync(files[file])).toBe(false);
  }, 120_000);

  test("launches a stopped watchdog was handed, one it had already taken too, start with the watchdog the next start launches", async () => {
    // Restored but not yet closed, with two launches waiting, as a watchdog stopped while starting them leaves them.
    const exe = interrupted("orphans", { exe: "1.0.1", bad: ["1.0.3"] });
    const { launch } = updateFiles(exe);
    writeFileSync(`${launch}1234-waiting`, launchRequest("orphans"));
    writeFileSync(`${launch}1234-taken.taken`, launchRequest("orphans"));
    const log = join(root, "orphans", "log.txt");
    writeFileSync(log, "");
    spawn(exe, appArgs("orphans"), { stdio: "ignore", cwd: join(root, "orphans") });
    await until(() => lines(log).filter(line => line === "current").length === 3, 30_000);
    expect(lines(log).sort()).toEqual(["1.0.1", "1.0.1", "1.0.1", "current", "current", "current"]);
    await until(() => !existsSync(updateFiles(exe).trial));
    expect(launchesIn(exe)).toEqual([]);
  }, 120_000);

  /** The app at 1.0.1 in a folder of its own, its update lock held from another process as a watchdog holds it, until the result is called. */
  async function lockedApp(name: string): Promise<{ folder: string; exe: string; release: () => Promise<void> }> {
    const folder = join(root, name);
    const exe = join(folder, `App${suffix}`);
    mkdirSync(folder, { recursive: true });
    copyFileSync(builtAs("1.0.1"), exe);
    writeFileSync(join(folder, "log.txt"), "");
    const { lock } = updateFiles(exe);
    return { folder, exe, release: await (windows ? windowsHolding(lock, "None") : holding("flock", ["-x", lock, "sh", "-c", "echo held; cat >/dev/null"])) };
  }

  test("an update installed while the previous trial's watchdog closes waits for it to let go of the lock, then is tried under a watchdog of its own", async () => {
    // The watchdog of the trial before, its record and heartbeat gone, still holding the lock through its last flush.
    const { folder, exe, release } = await lockedApp("closing watchdog");
    const files = updateFiles(exe);
    const log = join(folder, "log.txt");
    let handed: string[];
    try {
      spawn(exe, appArgs("closing watchdog"), { stdio: "ignore", cwd: folder });
      await until(() => existsSync(files.fresh));
      const staged = statSync(files.alive).mtimeMs;
      // Waiting, the install keeps its heartbeat; a watchdog started at once hands its launch to the closing one.
      await until(() => launchesIn(exe).length > 0 || statSync(files.alive).mtimeMs > staged);
      handed = launchesIn(exe);
    } finally {
      await release();
    }
    expect(handed).toEqual([]);
    await until(() => lines(log).includes("current"));
    stopHelper("closing watchdog");
    expect(readFileSync(log, "utf8")).toBe("1.0.1\n1.0.3\n1.0.1\ncurrent\n");
    expect(same(exe, builtAs("1.0.1"))).toBe(true);
    expect(readFileSync(files.bad, "utf8")).toBe(`${sha(builtAs("1.0.3"))}\n`);
  }, 120_000);

  test("an update installed while the lock stays held longer than a watchdog closes in is undone, and the install throws without launching a watchdog", async () => {
    // A watchdog frozen while it closes, or another process holding the lock.
    const { folder, exe, release } = await lockedApp("lock kept");
    let stderr: string;
    try {
      stderr = await stderrOf("lock kept", {});
    } finally {
      await release();
    }
    expect(stderr).toContain(`${basename(updateFiles(exe).lock)} is still held after`);
    expect(readFileSync(join(folder, "log.txt"), "utf8")).toBe("1.0.1\n");
    expect(same(exe, builtAs("1.0.1"))).toBe(true);
    for (const file of ["trial", "fresh", "alive", "watchdog", "old"] as const) expect(existsSync(updateFiles(exe)[file])).toBe(false);
  }, 180_000);

  test("an update whose trial a watchdog of the trial before ends while the install waits for the lock fails without launching its watchdog", async () => {
    const { folder, exe, release } = await lockedApp("ended while waiting");
    const files = updateFiles(exe);
    const child = spawn(exe, appArgs("ended while waiting"), { stdio: ["ignore", "ignore", "pipe"], cwd: folder });
    let stderr = "";
    child.stderr!.on("data", data => stderr += data);
    const exited = new Promise(resolve => child.once("exit", resolve));
    try {
      await until(() => existsSync(files.fresh));
      const staged = statSync(files.alive).mtimeMs;
      await until(() => statSync(files.alive).mtimeMs > staged);
      // Waiting: as a second watchdog of the trial before does once it holds the lock and finds a record not its own.
      for (const path of [files.fresh, files.watchdog, files.trial]) rmSync(path);
    } finally {
      await release();
    }
    expect(await exited).not.toBe(0);
    expect(stderr).toContain("ended this update's trial while the install waited for it to close");
    expect(same(exe, builtAs("1.0.1"))).toBe(true);
  }, 120_000);

  /** Starts the app installed in `folder` with `env` added, and resolves its stderr once it exits. */
  async function stderrOf(folder: string, env: Record<string, string>): Promise<string> {
    writeFileSync(join(root, folder, "log.txt"), "");
    const child = spawn(join(root, folder, `App${suffix}`), appArgs(folder), { stdio: ["ignore", "ignore", "pipe"], cwd: join(root, folder), env: { ...process.env, ...env } });
    let stderr = "";
    child.stderr!.on("data", data => stderr += data);
    await new Promise(resolve => child.once("exit", resolve));
    return stderr;
  }

  test("a trial nothing can finish ends at the next start, which says why and keeps the build in place", async () => {
    // Cut short before its watchdog script: the release staged, the record without a script.
    const unscripted = interrupted("unscripted", { exe: "1.0.1", old: "1.0.1", fresh: "1.0.3", bad: ["1.0.3"], script: false });
    // A launch some watchdog was handed: it goes with the trial, without starting.
    writeFileSync(`${updateFiles(unscripted).launch}1234-waiting`, launchRequest("unscripted"));
    expect(await stderrOf("unscripted", {})).toContain("ended without its watchdog, keeping the build in place: the install or cleanup that held it was cut short");
    expect(readFileSync(join(root, "unscripted", "log.txt"), "utf8")).toBe("1.0.1\ncurrent\n");
    expect(same(unscripted, builtAs("1.0.1"))).toBe(true);
    for (const file of ["fresh", "trial", "watchdog", "alive"] as const) expect(existsSync(updateFiles(unscripted)[file])).toBe(false);
    expect(launchesIn(unscripted)).toEqual([]);
    // A watchdog that cannot start: the error reaches stderr, the trial ends, nothing blocks the next install.
    const stranded = interrupted("stranded", { exe: "1.0.1", old: "1.0.0", trial: "1.0.1", bad: ["1.0.3"] });
    const stderr = await stderrOf("stranded", process.platform === "win32" ? { SystemRoot: join(root, "no windows") } : { PATH: join(root, "no tools") });
    expect(stderr).toContain(`the update trial of App${suffix} ended without its watchdog, keeping the build in place: ${process.platform === "win32" ? "Could not start the update watchdog (PowerShell)" : "The update watchdog needs flock and setsid"}`);
    expect(same(stranded, builtAs("1.0.1"))).toBe(true);
    for (const file of ["fresh", "trial", "watchdog", "alive"] as const) expect(existsSync(updateFiles(stranded)[file])).toBe(false);
  }, 120_000);

  test("the next start picks up a trial whose watchdog is gone, at whichever step it stopped", async () => {
    // Before the swap: the next start (the previous version) has the watchdog swap, try and roll back the release.
    const beforeSwap = interrupted("before swap", { exe: "1.0.1", old: "1.0.1", fresh: "1.0.3" });
    expect((await run("before swap", undefined, /current/)).log).toBe("1.0.3\n1.0.1\ncurrent\n");
    stopHelper("before swap");
    expect(same(beforeSwap, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    // During the trial: the release, started again, is supervised again and rolled back.
    const during = interrupted("during trial", { exe: "1.0.3", old: "1.0.1" });
    expect((await run("during trial", undefined, /current/)).log).toBe("1.0.3\n1.0.1\ncurrent\n");
    stopHelper("during trial");
    expect(same(during, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    // Recorded as failed but not yet restored: rolled back at once, without running it again.
    const recorded = interrupted("recorded", { exe: "1.0.3", old: "1.0.1", bad: ["1.0.3"] });
    expect((await run("recorded", undefined, /current/)).log).toBe("1.0.1\ncurrent\n");
    expect(same(recorded, join(root, "builds", "1.0.1", `App${suffix}`))).toBe(true);
    expect(readFileSync(`${recorded}.update-bad`, "utf8")).toBe(`${sha(join(root, "builds", "1.0.3", `App${suffix}`))}\n`);
    // Restored but not yet closed: the previous version carries on.
    const restored = interrupted("restored", { exe: "1.0.1", bad: ["1.0.3"] });
    expect((await run("restored", undefined, /current/)).log).toBe("1.0.1\ncurrent\n");
    await until(() => !existsSync(`${restored}.update-trial`));
  }, 180_000);

  test("a start from pwsh, whose PSModulePath names PowerShell 7's modules first, still has the watchdog check the build in place", async () => {
    // Restored but not yet closed: the watchdog checks which build is in place, then starts it.
    const exe = interrupted("from pwsh", { exe: "1.0.1", bad: ["1.0.3"] });
    // Microsoft.PowerShell.Utility as PowerShell 7 ships it, which Windows PowerShell cannot use.
    const modules = join(root, "pwsh modules");
    mkdirSync(join(modules, "Microsoft.PowerShell.Utility"), { recursive: true });
    writeFileSync(join(modules, "Microsoft.PowerShell.Utility", "Microsoft.PowerShell.Utility.psd1"), "@{ ModuleVersion = '7.0.0.0'; CompatiblePSEditions = @('Core'); PowerShellVersion = '3.0'; CmdletsToExport = @('Get-FileHash'); NestedModules = @('Microsoft.PowerShell.Commands.Utility.dll') }");
    expect(await stderrOf("from pwsh", { PSModulePath: [modules, process.env.PSModulePath].filter(Boolean).join(delimiter) })).toBe("");
    const log = join(root, "from pwsh", "log.txt");
    await until(() => lines(log).includes("current"), 30_000);
    expect(readFileSync(log, "utf8")).toBe("1.0.1\ncurrent\n");
    await until(() => !existsSync(updateFiles(exe).trial));
  }, 120_000);

  test("a release that cannot start at all is rolled back like one that crashes", async () => {
    const broken = builtAs("broken");
    mkdirSync(dirname(broken), { recursive: true });
    writeFileSync(broken, Buffer.concat([Buffer.from(process.platform === "win32" ? "MZ" : "\x7fELF", "latin1"), Buffer.alloc(4096, "Z")]));
    const exe = interrupted("unstartable", { exe: "1.0.1", old: "1.0.1", fresh: "broken", trial: "broken", bad: ["1.0.3"] });
    expect((await run("unstartable", undefined, /current/)).log).toBe("1.0.1\ncurrent\n");
    expect(same(exe, builtAs("1.0.1"))).toBe(true);
    expect(readFileSync(`${exe}.update-bad`, "utf8")).toBe(`${sha(builtAs("1.0.3"))}\n${sha(broken)}\n`);
  }, 120_000);
});

function builtAs(version: string): string {
  return join(root, "builds", version, `App${suffix}`);
}

function sha(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}
