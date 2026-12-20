// Linux: a systemd user timer (realtime, persistent) and the oneshot service it starts, per task,
// in the user's unit directory: tarve-<app>-<id>.timer / .service. The service's [X-Tarve]
// section (systemd skips X- sections) keeps the task, so listing reads the files.
import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { isAbsolute, join } from "node:path";
import { exec } from "./exec";
import type { DesktopLaunch } from "./launch";
import { withLock, type Owners } from "./lock";
import type { Launch, StoredTask } from "./spec";
import { BackgroundTasksUnsupportedError, KILL_MARGIN_MS, launchArgument, readStored } from "./spec";

export function unitDirectory(env: Record<string, string | undefined> = process.env): string {
  const config = env.XDG_CONFIG_HOME;
  return join(config && isAbsolute(config) ? config : join(homedir(), ".config"), "systemd", "user");
}

export function unitName(app: string, id: string): string {
  return `tarve-${app}-${id}`;
}

/**
 * An ExecStart= word: quoted, `\` and `"` escaped, `%` (specifiers) and `$` (variables) doubled,
 * a line break written as its C escape (a raw one would end the line).
 */
export function execWord(word: string): string {
  return `"${word.replace(/[\\"]/g, "\\$&").replace(/\n/g, "\\n").replace(/\r/g, "\\r").replace(/%/g, "%%").replace(/\$/g, "$$$$")}"`;
}

/** A path as the value of a unit setting that takes no escapes: `%` doubled; a line break cannot be written. */
export function pathValue(path: string): string {
  if (/[\r\n]/.test(path)) throw new TypeError(`Background tasks on Linux cannot launch from a path with a line break: ${JSON.stringify(path)}`);
  return path.replace(/%/g, "%%");
}

const seconds = (ms: number) => Math.max(1, Math.ceil(ms / 1000));
/** An OnCalendar= time: whole seconds, in UTC. */
const calendar = (ms: number) => `${new Date(Math.ceil(ms / 1000) * 1000).toISOString().replace("T", " ").replace(/\.\d{3}Z$/, "")} UTC`;
/**
 * The earliest time a timer registered now gets: a timer that never elapsed before (no stamp
 * file yet) skips a time already past when it starts, and registering takes a few systemctl calls.
 */
const START_MARGIN_MS = 5000;

/**
 * The timer and service for `task` of `app`, launched as `launch` says, written at `now`. The
 * timer elapses at the next run (a retry, a one-off's due time, or one interval from now) by the
 * wall clock, and persists: a time that passed while the machine was off or asleep, or the user
 * signed out, elapses as soon as the timer runs again. The run registers the one after. A periodic
 * task's timer also repeats by itself, an interval after it starts and after each time it elapses
 * (time the machine is up), so a launch that fails (the app moved, its directory gone) does not end it.
 */
export function units(task: StoredTask, app: string, launch: DesktopLaunch, now: number): { timer: string; service: string } {
  const run: Launch = { id: task.id, handler: task.handler, attempt: task.retries + 1, budgetMs: task.budgetMs, app };
  const next = task.retryAt ?? task.runAt ?? now + task.intervalMs!;
  const [executable] = launch.command;
  const timer = [
    "[Unit]",
    `Description=Tarve background task ${task.id} (${app})`,
    "",
    "[Timer]",
    `OnCalendar=${calendar(Math.max(next, now + START_MARGIN_MS))}`,
    "Persistent=true",
    ...task.intervalMs === undefined ? [] : [`OnActiveSec=${seconds(task.intervalMs)}s`, `OnUnitActiveSec=${seconds(task.intervalMs)}s`],
    "AccuracySec=1s",
    "",
    "[Install]",
    "WantedBy=timers.target",
    "",
  ].join("\n");
  const service = [
    "[Unit]",
    `Description=Tarve background task ${task.id} (${app})`,
    // Uninstalled: the timer still fires, the service does not start.
    ...[...new Set([executable!, launch.entry])].map(path => `ConditionPathExists=${pathValue(path)}`),
    "",
    "[Service]",
    "Type=oneshot",
    `WorkingDirectory=${pathValue(launch.directory)}`,
    `ExecStart=${[...launch.command, launchArgument(run)].map(execWord).join(" ")}`,
    // A retry (75) is rescheduled by the run itself: not a failed unit.
    "SuccessExitStatus=75",
    // The runner ends the run at its budget; this ends a runner that does not.
    `TimeoutStartSec=${seconds(task.budgetMs + KILL_MARGIN_MS)}s`,
    "",
    "[X-Tarve]",
    `App=${app}`,
    `Task=${JSON.stringify(task)}`,
    "",
  ].join("\n");
  return { timer, service };
}

export function storedIn(service: string, app: string): StoredTask | undefined {
  const section = service.split(/^\[X-Tarve\]$/m)[1];
  if (!section) return undefined;
  const value = (key: string) => new RegExp(`^${key}=(.*)$`, "m").exec(section)?.[1];
  return value("App") === app ? readStored(value("Task") ?? "") : undefined;
}

const systemctl = (args: string[]) => exec("systemctl", ["--user", ...args]);

async function run(args: string[]): Promise<void> {
  const result = await systemctl(args);
  if (!result.ok) throw new Error(`systemctl --user ${args.join(" ")} failed: ${result.output.trim()}`);
}

/** Throws BackgroundTasksUnsupportedError when this session has no systemd user manager. */
export async function requireUserSystemd(): Promise<void> {
  const result = await systemctl(["show-environment"]);
  if (!result.ok) {
    throw new BackgroundTasksUnsupportedError(`Background tasks on Linux need a systemd user manager (systemctl --user), which this session does not have: ${result.output.trim()}`);
  }
}

function write(path: string, text: string): void {
  const temporary = `${path}.${process.pid}.tmp`;
  writeFileSync(temporary, text);
  renameSync(temporary, path);
}

/**
 * A timer's next elapse by one clock, as `systemctl show --value` prints it (a time, a span): none
 * when empty (or the line left out, as systemd before 251 does), 0, n/a or infinity.
 */
export function elapses(value: string): boolean {
  return !["", "0", "n/a", "infinity"].includes(value.trim());
}

/** A timer whose `systemctl show --value` of ActiveState and its next elapses say it waits to elapse again: active, with a next elapse by either clock. */
export function timerWaits(activeState: string, realtime: string, monotonic: string): boolean {
  return activeState.trim() === "active" && (elapses(realtime) || elapses(monotonic));
}

/** The task's timer waits to elapse again. */
export async function scheduled(app: string, id: string): Promise<boolean> {
  // A property per call: --value prints no names, in systemd's order, not the asked one.
  const [active, realtime, monotonic] = await Promise.all(["ActiveState", "NextElapseUSecRealtime", "NextElapseUSecMonotonic"]
    .map(property => systemctl(["show", `--property=${property}`, "--value", `${unitName(app, id)}.timer`])));
  return active!.ok && realtime!.ok && monotonic!.ok && timerWaits(active!.output, realtime!.output, monotonic!.output);
}

/** A process's start in clock ticks after boot (/proc/<pid>/stat): with its pid, it tells it from a later process of that pid. */
export function startOf(stat: string): string | undefined {
  return stat.slice(stat.lastIndexOf(")") + 2).split(" ")[19];
}

const started = (pid: number | "self") => {
  try {
    return startOf(readFileSync(`/proc/${pid}/stat`, "utf8"));
  } catch {
    return undefined;
  }
};

export const owners: Owners = {
  self: () => ({ pid: process.pid, mark: started("self") ?? "" }),
  alive: async owner => started(owner.pid) === owner.mark,
};

/** Runs `body` holding the task's lock, beside its units. */
export function locked<T>(app: string, id: string, body: () => Promise<T>, directory = unitDirectory()): Promise<T> {
  return withLock(join(directory, `${unitName(app, id)}.lock`), owners, body);
}

export async function register(task: StoredTask, app: string, launch: DesktopLaunch, now: number, directory = unitDirectory()): Promise<void> {
  await requireUserSystemd();
  const name = unitName(app, task.id);
  const { timer, service } = units(task, app, launch, now);
  mkdirSync(directory, { recursive: true });
  write(join(directory, `${name}.service`), service);
  write(join(directory, `${name}.timer`), timer);
  await run(["daemon-reload"]);
  await run(["enable", `${name}.timer`]);
  // Started again, the timer takes its new time.
  await run(["restart", `${name}.timer`]);
}

/** Removes the task's units: true, or false when it had none. Never stops the service: a run removes its own task. */
export async function unregister(app: string, id: string, directory = unitDirectory()): Promise<boolean> {
  await requireUserSystemd();
  const name = unitName(app, id);
  const service = join(directory, `${name}.service`);
  const timer = join(directory, `${name}.timer`);
  if (!existsSync(timer) && !existsSync(service)) return false;
  if (existsSync(timer)) {
    await run(["disable", "--now", `${name}.timer`]);
    // Its Persistent= stamp file.
    await run(["clean", "--what=state", `${name}.timer`]);
  }
  rmSync(timer, { force: true });
  rmSync(service, { force: true });
  await run(["daemon-reload"]);
  return true;
}

export function read(app: string, id: string, directory = unitDirectory()): StoredTask | undefined {
  const path = join(directory, `${unitName(app, id)}.service`);
  return existsSync(path) ? storedIn(readFileSync(path, "utf8"), app) : undefined;
}

export async function list(app: string, directory = unitDirectory()): Promise<StoredTask[]> {
  await requireUserSystemd();
  if (!existsSync(directory)) return [];
  const prefix = `tarve-${app}-`;
  return readdirSync(directory)
    .filter(file => file.startsWith(prefix) && file.endsWith(".service"))
    .map(file => ({ file, task: storedIn(readFileSync(join(directory, file), "utf8"), app) }))
    .filter((entry): entry is { file: string; task: StoredTask } => entry.task !== undefined && entry.file === `${unitName(app, entry.task.id)}.service`)
    .map(entry => entry.task)
    .sort((a, b) => a.id.localeCompare(b.id));
}

/** The task's constraints hold now: a default route (network), external power (charging). */
export function constraintsHold(task: StoredTask, readText = (path: string) => readFileSync(path, "utf8"), entries: (path: string) => string[] = path => readdirSync(path)): boolean {
  if (task.constraints.network && !hasDefaultRoute(readText)) return false;
  if (task.constraints.charging && !onExternalPower(readText, entries)) return false;
  return true;
}

function hasDefaultRoute(read: (path: string) => string): boolean {
  const text = (path: string) => { try { return read(path); } catch { return ""; } };
  // /proc/net/route: Iface Destination(hex) ...; ipv6_route: destination(32 hex) prefix-length(2 hex) ... iface last.
  const v4 = text("/proc/net/route").split("\n").slice(1).some(line => line.split(/\s+/)[1] === "00000000");
  const v6 = text("/proc/net/ipv6_route").split("\n").some(line => {
    const fields = line.trim().split(/\s+/);
    return fields[0] === "0".repeat(32) && fields[1] === "00" && fields.at(-1) !== "lo";
  });
  return v4 || v6;
}

function onExternalPower(read: (path: string) => string, entries: (path: string) => string[]): boolean {
  const base = "/sys/class/power_supply";
  let supplies: string[];
  try { supplies = entries(base); } catch { return true; }
  const value = (supply: string, key: string) => { try { return read(join(base, supply, key)).trim(); } catch { return ""; } };
  const batteries = supplies.filter(supply => value(supply, "type") === "Battery");
  if (supplies.some(supply => value(supply, "type") !== "Battery" && value(supply, "online") === "1")) return true;
  // A machine with no battery runs on mains; a battery reports what feeds it.
  return !batteries.length || batteries.some(supply => ["Charging", "Full", "Not charging"].includes(value(supply, "status")));
}
