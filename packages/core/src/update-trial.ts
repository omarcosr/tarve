// The files of an update installed with rollback (installUpdate's `rollback`, go/tarve/updates'
// InstallUpdate with Rollback: the same files, the same watchdog), and what an executable that
// uses the update API does about them when it starts (update-boot.ts, which tarve build puts
// first in such an executable): it takes TARVE_UPDATE_TRIAL out of its environment, so that only
// the process on trial (and not its children) can confirm the trial, it hands a launch made while
// the watchdog runs to the watchdog, and it picks up a trial whose watchdog is gone (the machine
// restarted, the watchdog was killed) by starting the watchdog again, or, when none can start, ends
// that trial and says why. Without a trial that costs one stat.
import { spawnSync } from "node:child_process";
import { closeSync, existsSync, fsyncSync, openSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { writeFileDurably } from "./embedded-assets";

export const TRIAL_ENV = "TARVE_UPDATE_TRIAL";
/** The SHA-256 of the build on trial, in the environment of the app on trial and of what it starts (inside the watchdog's job or scope). */
export const WATCHED_ENV = "TARVE_UPDATE_WATCHED";
/** The watchdog rewrites `alive` every second; older than this, it is gone. */
export const WATCHDOG_STALE_MS = 10_000;
const MARKER = /* @__PURE__ */ Symbol.for("tarve.updateTrial");
const SHA256 = /^[0-9a-f]{64}$/;

/**
 * Beside the executable while an update is installed: the previous build (`old`), the new one until
 * the watchdog swaps it in (`fresh`), the record of the build on trial (`trial`: its SHA-256; an
 * install or cleanup also holds it, exclusively created, while it changes these files, so while it
 * exists nothing else touches them), the heartbeat of the watchdog or of that install (`alive`),
 * the lock a watchdog holds for its whole life (`lock`: an exclusive handle on Windows, flock on
 * Linux; it stays), the watchdog script, the confirmation the build on trial writes (`healthy`),
 * the builds rolled back (`bad`, one SHA-256 per line) and the start of the name of each launch
 * handed to the watchdog (`launch`, then the process id of the start that asked and a random part:
 * Windows reuses process ids).
 */
export function updateFiles(executable: string) {
  return {
    old: `${executable}.old`, fresh: `${executable}.update-new`, trial: `${executable}.update-trial`, alive: `${executable}.update-alive`,
    lock: `${executable}.update-lock`, watchdog: `${executable}.update-watchdog`, healthy: `${executable}.update-healthy`, bad: `${executable}.update-bad`,
    launch: `${executable}.update-launch-`,
  };
}

/** The health marker the watchdog gave this process, taken out of the environment the first time it is asked for. */
export function trialMarker(): string | undefined {
  const global = globalThis as { [MARKER]?: string | null };
  if (global[MARKER] === undefined) {
    const marker = process.env[TRIAL_ENV];
    if (marker !== undefined) delete process.env[TRIAL_ENV];
    global[MARKER] = marker || null;
  }
  return global[MARKER] ?? undefined;
}

/** Forgets the marker once the trial is confirmed. */
export function clearTrialMarker(): void {
  (globalThis as { [MARKER]?: string | null })[MARKER] = null;
}

/** Replaces `path` with `text` through a flushed temporary file and a rename: a crash leaves the old content or the new. */
export function replaceFileDurably(path: string, text: string): void {
  const temporary = `${path}.${process.pid}.tmp`;
  rmSync(temporary, { force: true });
  try {
    writeFileDurably(temporary, new TextEncoder().encode(text));
    renameSync(temporary, path);
  } catch (error) {
    rmSync(temporary, { force: true });
    throw error;
  }
  syncDirectory(dirname(path));
}

/** Flushes a file already written. */
export function syncFile(path: string): void {
  const fd = openSync(path, "r+");
  try {
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

interface FlushableFile {
  sync(): Promise<void>;
  close(): Promise<void>;
}

/** Flushes a file already written (and closed) on the file system's threads, not the app's. */
export async function syncFileAsync(path: string): Promise<void> {
  // txiki.js's node:fs/promises shim has no open (every app using the shim would carry it): its own file API instead.
  const tjs = (globalThis as { tjs?: { open(path: string, flags: string): Promise<FlushableFile> } }).tjs;
  const handle: FlushableFile = tjs ? await tjs.open(path, "r+") : await (await import("node:fs/promises")).open(path, "r+");
  try {
    await handle.sync();
  } finally {
    await handle.close();
  }
}

/** Flushes a directory's entries (renames, new files) on Linux; Windows has no handle for it here (the watchdog renames write-through). */
export function syncDirectory(directory: string): void {
  if (process.platform === "win32") return;
  const fd = openSync(directory, "r");
  try {
    fsyncSync(fd);
  } finally {
    closeSync(fd);
  }
}

const fresh = (path: string) => {
  try {
    return Date.now() - statSync(path).mtimeMs < WATCHDOG_STALE_MS;
  } catch {
    return false;
  }
};

function onTrial(executable: string): Error {
  return new Error(`An update of ${basename(executable)} is on trial (installed with rollback) or being installed: its watchdog keeps or rolls it back before another update can be installed`);
}

/**
 * Holds the update files of `executable` for a change: a live heartbeat (so no start takes the
 * record for one an install left behind), then the trial record, created exclusively with
 * `content`; throws while a trial, install or cleanup holds it.
 */
export function holdUpdateFiles(executable: string, content: string): void {
  const files = updateFiles(executable);
  writeFileSync(files.alive, "");
  try {
    writeFileDurably(files.trial, new TextEncoder().encode(content));
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EEXIST") throw onTrial(executable);
    rmSync(files.alive, { force: true });
    throw error;
  }
}

/** Lets go of what holdUpdateFiles took. */
export function releaseUpdateFiles(executable: string): void {
  const files = updateFiles(executable);
  rmSync(files.trial, { force: true });
  rmSync(files.alive, { force: true });
}

/** Throws while an update of `executable` is on trial or being installed. */
export function assertNoTrial(executable: string): void {
  if (existsSync(updateFiles(executable).trial)) throw onTrial(executable);
}

/** Windows command-line quoting (CommandLineToArgvW rules). */
export function windowsCommandLine(args: readonly string[]): string {
  return args.map(arg => arg && !/[\s"]/.test(arg) ? arg : `"${arg.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, "$1$1")}"`).join(" ");
}

/** A POSIX shell single-quoted string literal. */
export function shellString(value: string): string {
  return `'${value.replaceAll("'", `'\\''`)}'`;
}

// Windows PowerShell started detached (spawn's `detached`) has no console and exits at once, and
// a plain child dies with this process (libuv's job object): a hidden PowerShell checks that it
// may run the watchdog (not in Constrained Language mode) and starts it in a hidden console of its
// own, outside the job. The watchdog reads its script from the file the variable names.
const WINDOWS_LAUNCHER = "if ($ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage') { exit 3 }; " +
  "Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -WindowStyle Hidden -ArgumentList '-NoProfile','-NonInteractive','-Command','Invoke-Expression ([IO.File]::ReadAllText($env:TARVE_UPDATE_SCRIPT, [Text.Encoding]::UTF8))'";
// The watchdog takes its lock with flock and leaves this process's session with setsid (both
// util-linux); "$@" is the script and the app's arguments.
export const LINUX_LAUNCHER = 'command -v flock >/dev/null 2>&1 && command -v setsid >/dev/null 2>&1 || exit 4; setsid /bin/sh "$@" </dev/null >/dev/null 2>&1 &';

const windowsPowerShell = () => join(process.env.SystemRoot ?? "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");

/**
 * Starts the watchdog script beside `executable`: it waits for this process to exit, then takes
 * over, and starts the app with `args` in `directory`. Throws when it cannot start.
 */
export function launchWatchdog(executable: string, args: readonly string[], directory: string): void {
  const { watchdog } = updateFiles(executable);
  const env: NodeJS.ProcessEnv = { ...process.env, TARVE_UPDATE_PARENT: String(process.pid), TARVE_UPDATE_SCRIPT: watchdog, TARVE_UPDATE_DIRECTORY: directory };
  delete env[TRIAL_ENV];
  if (process.platform === "win32") {
    env.TARVE_UPDATE_ARGUMENTS = windowsCommandLine(args);
    const started = spawnSync(windowsPowerShell(), ["-NoProfile", "-NonInteractive", "-Command", WINDOWS_LAUNCHER], { stdio: "ignore", windowsHide: true, env });
    if (started.status === 3) {
      throw new Error("Windows PowerShell runs in Constrained Language mode here (an application control policy), where the update watchdog cannot run: install without rollback");
    }
    if (started.error || started.status !== 0) throw new Error(`Could not start the update watchdog (PowerShell): ${started.error?.message ?? `exit ${started.status}`}`);
    return;
  }
  const started = spawnSync("/bin/sh", ["-c", LINUX_LAUNCHER, "sh", watchdog, ...args], { stdio: "ignore", env });
  if (started.status === 4) throw new Error("The update watchdog needs flock and setsid (util-linux), which are not installed here: install without rollback");
  if (started.error || started.status !== 0) throw new Error(`Could not start the update watchdog (/bin/sh): ${started.error?.message ?? `exit ${started.status}`}`);
}

/**
 * Runs `change` while no watchdog can take the lock of `executable`'s update (on Windows a shared
 * handle keeps a watchdog's exclusive one out, on Linux `flock -n -s` runs `command` itself under a
 * shared lock); false, without running it, while a watchdog holds the lock. Two of these at once do
 * not keep each other out.
 */
function withoutWatchdog(executable: string, change: () => void, command: readonly string[]): boolean {
  const { lock } = updateFiles(executable);
  if (process.platform === "win32") {
    let fd: number;
    try {
      fd = openSync(lock, "a");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "EBUSY") return false;
      throw error;
    }
    try {
      change();
    } finally {
      closeSync(fd);
    }
    return true;
  }
  const locked = spawnSync("flock", ["-n", "-s", lock, ...command], { stdio: "ignore" });
  // Without flock no watchdog can hold the lock: none can run here.
  if ((locked.error as NodeJS.ErrnoException | undefined)?.code === "ENOENT") {
    change();
    return true;
  }
  if (locked.error) throw locked.error;
  return locked.status === 0;
}

/**
 * Whether a watchdog holds the lock of `executable`'s update: it is alive, whatever its heartbeat
 * says. False when the lock cannot be checked, as when none runs.
 */
export function watchdogRuns(executable: string): boolean {
  try {
    return !withoutWatchdog(executable, () => {}, ["true"]);
  } catch {
    return false;
  }
}

/**
 * How long an install waits for a watchdog to let go of the lock, in steps of 100 ms (600: 60 s):
 * twice the 300 steps a watchdog waits for its parent before it reads the record, the longest it
 * holds the lock beside another install's record (watchdogScript). Counted in steps as that wait
 * is, it stretches as that one does on a loaded machine.
 */
const WATCHDOG_CLOSE_STEPS = 600;

// Check the lock as a watchdog's Request-Launch and request_launch do every 100 ms, rewriting the
// heartbeat every second: exit 0 once no watchdog holds it (on Windows, opening it no longer fails
// with ERROR_SHARING_VIOLATION, 32), 1 while one still holds it after the steps they are given
// (WATCHDOG_CLOSE_STEPS). Plain literals that take the steps as they take the lock: esbuild keeps a
// top-level template substitution in every bundle, even one not using it, which would then count
// as holding the update API (bundlesUpdateApi).
const WINDOWS_LOCK_WAIT = "for ($i = 1; ; $i++) { " +
  "try { [IO.File]::Open($env:TARVE_UPDATE_LOCK, 'OpenOrCreate', 'ReadWrite', 'ReadWrite').Dispose(); exit 0 } catch { if (($_.Exception.InnerException.HResult -band 0xFFFF) -ne 32) { exit 0 } }; " +
  "if ($i -gt [int]$env:TARVE_UPDATE_STEPS) { exit 1 }; Start-Sleep -Milliseconds 100; if ($i % 10 -eq 0) { try { [IO.File]::WriteAllText($env:TARVE_UPDATE_ALIVE, '') } catch {} } }";
// "$1" is the lock, "$2" the heartbeat, "$3" the steps; `true` and not `:`, a special built-in
// whose failing redirection would end the shell.
const LINUX_LOCK_WAIT = 'i=1; until flock -n -s "$1" true; do [ $i -le "$3" ] || exit 1; sleep 0.1; [ $((i % 10)) -ne 0 ] || true > "$2"; i=$((i+1)); done';

/**
 * Waits while a watchdog holds the lock of `executable`'s update, rewriting the heartbeat every
 * second meanwhile, as an install holding the update files does (copyDurably); returns at once when
 * the lock is free or cannot be checked, as when none runs (watchdogRuns). Throws when one still
 * holds it after WATCHDOG_CLOSE_STEPS. A heartbeat it cannot rewrite does not end the wait: while
 * the lock is held a start goes by whether the heartbeat is there, not by its age
 * (resumeUpdateTrial). A shell or PowerShell waits: txiki.js cannot block its main thread.
 */
export function waitWhileWatchdogRuns(executable: string): void {
  if (!watchdogRuns(executable)) return;
  const { lock, alive } = updateFiles(executable);
  const waited = process.platform === "win32"
    ? spawnSync(windowsPowerShell(), ["-NoProfile", "-NonInteractive", "-Command", WINDOWS_LOCK_WAIT], { stdio: "ignore", windowsHide: true, env: { ...process.env, TARVE_UPDATE_LOCK: lock, TARVE_UPDATE_ALIVE: alive, TARVE_UPDATE_STEPS: String(WATCHDOG_CLOSE_STEPS) } })
    : spawnSync("/bin/sh", ["-c", LINUX_LOCK_WAIT, "sh", lock, alive, String(WATCHDOG_CLOSE_STEPS)], { stdio: "ignore" });
  if (waited.status === 1) {
    throw new Error(`${basename(lock)} is still held after ${WATCHDOG_CLOSE_STEPS / 10} s, longer than the watchdog of an earlier update holds it while it closes: the update was undone, install it again later`);
  }
}

/**
 * Ends a trial nothing can finish, keeping the executable in place: drops the new build it did not
 * swap in, the watchdog script, the confirmation, the launches a watchdog that is gone was handed
 * (they do not start), and the heartbeat, then the record (`<exe>.old` stays for cleanupUpdate).
 * False when a watchdog took the trial meanwhile.
 */
export function endTrial(executable: string): boolean {
  const files = updateFiles(executable);
  const folder = dirname(executable), prefix = basename(files.launch);
  const launches = readdirSync(folder).filter(name => name.startsWith(prefix)).map(name => join(folder, name));
  const paths = [files.fresh, files.watchdog, files.healthy, ...launches, files.alive, files.trial];
  return withoutWatchdog(executable, () => {
    for (const path of paths) rmSync(path, { force: true });
  }, ["rm", "-f", "--", ...paths]);
}

/** Takes back a launch handed to the watchdog; false when the watchdog took it first (it is gone). Any other failure throws. */
function withdraw(request: string): boolean {
  try {
    renameSync(request, `${request}.tmp`);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return false;
    throw error;
  }
  rmSync(`${request}.tmp`, { force: true });
  return true;
}

/**
 * Hands a start of `executable` with `args` in `directory` to the watchdog holding its lock, which
 * starts it once the trial is decided (watchdogScript). False when no watchdog held the lock by
 * then, or the one holding it has begun to close (its heartbeat is gone): the request is taken
 * back, unless the watchdog took it first.
 */
function handOver(executable: string, args: readonly string[], directory: string): boolean {
  const files = updateFiles(executable);
  const request = `${files.launch}${process.pid}-${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`;
  writeFileSync(`${request}.tmp`, process.platform === "win32"
    ? `${directory}\n${windowsCommandLine(args)}`
    : `directory=${shellString(directory)}\nset --${args.map(arg => ` ${shellString(arg)}`).join("")}\n`, { flag: "wx" });
  try {
    renameSync(`${request}.tmp`, request);
  } catch (error) {
    rmSync(`${request}.tmp`, { force: true });
    throw error;
  }
  let handed: boolean;
  try {
    handed = !withoutWatchdog(executable, () => {}, ["true"]) && existsSync(files.alive);
  } catch (error) {
    if (!withdraw(request)) return true;
    throw error;
  }
  return handed || !withdraw(request);
}

/**
 * At startup, while an update of `executable` is on trial: a start beside its live watchdog
 * (another launch of the app) hands its arguments (`args`) and working directory to it and exits
 * with 0, so that no copy of the build on trial runs outside the watchdog's job or scope; the
 * watchdog starts it once the trial is decided, with the watchdog's environment, without a console
 * or standard streams, not elevated, and nobody sees its exit code. When the watchdog is gone,
 * starts it again with them and exits; it finishes the swap, puts the build on trial again (or
 * rolls it back when it failed before), starts the app and the launches the one gone was handed.
 * When no watchdog can start, or the record is one an install or cleanup left when it was cut
 * short, ends the trial (endTrial) and says so on stderr, or that it could not. A lock it cannot
 * check counts as no watchdog (watchdogRuns). The start the watchdog made, what it starts, a start
 * beside an install or cleanup and one beside a watchdog that has decided carry on.
 */
export function resumeUpdateTrial(executable = process.execPath, args: readonly string[] = process.argv.slice(2)): void {
  if (process.platform !== "win32" && process.platform !== "linux") return;
  const files = updateFiles(executable);
  if (!existsSync(files.trial) || trialMarker() !== undefined) return;
  let record: string;
  for (;;) {
    try {
      record = readFileSync(files.trial, "utf8").trim();
    } catch {
      return;
    }
    if (record && process.env[WATCHED_ENV] === record) return;
    if (!watchdogRuns(executable)) {
      if (fresh(files.alive)) return;
      break;
    }
    // The watchdog has decided and is closing: the build in place is the one it kept.
    if (!existsSync(files.alive)) return;
    let handed: boolean;
    try {
      handed = handOver(executable, args, process.cwd());
    } catch (error) {
      console.error(`Tarve: could not hand this start of ${basename(executable)} to its update watchdog, starting outside it: ${(error as Error).message}`);
      return;
    }
    if (handed) process.exit(0);
  }
  let reason = "the install or cleanup that held it was cut short";
  if (SHA256.test(record) && existsSync(files.watchdog)) {
    try {
      launchWatchdog(executable, args, process.cwd());
      process.exit(0);
    } catch (error) {
      reason = (error as Error).message;
    }
  }
  let ended: boolean;
  try {
    ended = endTrial(executable);
  } catch (error) {
    console.error(`Tarve: the update trial of ${basename(executable)} could not end without its watchdog (${reason}), keeping the build in place: ${(error as Error).message}`);
    return;
  }
  if (ended) console.error(`Tarve: the update trial of ${basename(executable)} ended without its watchdog, keeping the build in place: ${reason}`);
}
