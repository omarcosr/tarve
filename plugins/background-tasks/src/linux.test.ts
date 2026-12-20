import { expect, spyOn, test } from "bun:test";
import * as processes from "./exec";
import type { DesktopLaunch } from "./launch";
import { constraintsHold, execWord, scheduled, startOf, storedIn, timerWaits, unitDirectory, unitName, units } from "./linux";
import { parseLaunch, type StoredTask } from "./spec";

const NOW = Date.UTC(2026, 0, 2, 3, 4, 5);
const once: StoredTask = { id: "sync", handler: "pull", runAt: NOW + 7500, constraints: { network: true, charging: false, idle: false }, budgetMs: 30_000, retries: 0, generation: "g1" };
const command: DesktopLaunch = { command: ["/opt/Notes/notes"], directory: "/opt/Notes", entry: "/opt/Notes/notes" };
const lines = (unit: string, key: string) => unit.split("\n").filter(line => line.startsWith(`${key}=`)).map(line => line.slice(key.length + 1));

test("the timer elapses at the task's next run by the wall clock, and catches up on one missed while off or asleep", () => {
  const { timer } = units(once, "notes.1", command, NOW);
  expect(lines(timer, "OnCalendar")).toEqual(["2026-01-02 03:04:13 UTC"]);
  expect(lines(timer, "Persistent")).toEqual(["true"]);
  expect(lines(timer, "WantedBy")).toEqual(["timers.target"]);
  for (const monotonic of ["OnActiveSec", "OnUnitActiveSec", "OnBootSec", "OnStartupSec"]) expect(lines(timer, monotonic)).toEqual([]);
  const periodic: StoredTask = { ...once, runAt: undefined, intervalMs: 3_600_000 };
  expect(lines(units(periodic, "a", command, NOW).timer, "OnCalendar")).toEqual(["2026-01-02 04:04:05 UTC"]);
  expect(lines(units({ ...periodic, retries: 1, retryAt: NOW + 30_000 }, "a", command, NOW).timer, "OnCalendar")).toEqual(["2026-01-02 03:04:35 UTC"]);
  // A time already past when a new timer starts would never elapse: it is put just after the registration.
  expect(lines(units({ ...once, runAt: NOW - 60_000 }, "a", command, NOW).timer, "OnCalendar")).toEqual(["2026-01-02 03:04:10 UTC"]);
});

test("a periodic task's timer also repeats by itself, an interval after it starts and after each elapse, so a launch that fails does not end it", () => {
  const periodic: StoredTask = { ...once, runAt: undefined, intervalMs: 3_600_000 };
  const { timer } = units(periodic, "a", command, NOW);
  expect(lines(timer, "OnActiveSec")).toEqual(["3600s"]);
  expect(lines(timer, "OnUnitActiveSec")).toEqual(["3600s"]);
  expect(lines(timer, "OnCalendar")).toEqual(["2026-01-02 04:04:05 UTC"]);
  // A one-off task's timer elapses at its due time only.
  expect(lines(units(once, "a", command, NOW).timer, "OnUnitActiveSec")).toEqual([]);
});

test("a timer waits to elapse while systemd shows it active with a next elapse by either clock, as old and new systemd print them", () => {
  // systemd 259 (Ubuntu 26.04), `show --property=… --value` each: a calendar timer; a periodic one; past its last elapse; stopped.
  expect(timerWaits("active\n", "Tue 2030-01-01 07:00:00 +07\n", "0\n")).toBe(true);
  expect(timerWaits("active\n", "Tue 2030-01-01 07:00:00 +07\n", "1d 10h 16min 27.260522s\n")).toBe(true);
  expect(timerWaits("active\n", "\n", "1d 10h 16min 27.361828s\n")).toBe(true);
  expect(timerWaits("active\n", "\n", "infinity\n")).toBe(false);
  expect(timerWaits("inactive\n", "\n", "infinity\n")).toBe(false);
  // systemd 245-250 leave an unset time out (no line at all), and print spans and n/a.
  expect(timerWaits("active\n", "Wed 2026-01-07 03:04:05 UTC\n", "0\n")).toBe(true);
  expect(timerWaits("active\n", "", "2h 30min\n")).toBe(true);
  expect(timerWaits("active\n", "", "0\n")).toBe(false);
  expect(timerWaits("active\n", "n/a\n", "infinity\n")).toBe(false);
  expect(timerWaits("failed\n", "Wed 2026-01-07 03:04:05 UTC\n", "0\n")).toBe(false);
});

test("a timer's next elapse is read without --timestamp=, which systemd before 251 refuses", async () => {
  // A systemctl of systemd 250: refuses --timestamp=, answers --value per property.
  const values: Record<string, string> = { ActiveState: "active\n", NextElapseUSecRealtime: "Wed 2026-01-07 03:04:05 UTC\n", NextElapseUSecMonotonic: "0\n" };
  const calls: string[][] = [];
  const systemctl = spyOn(processes, "exec").mockImplementation(async (_, args) => {
    calls.push([...args]);
    if (args.some(arg => arg.startsWith("--timestamp"))) return { ok: false, output: "systemctl: unrecognized option '--timestamp=unix'\n" };
    const property = args.find(arg => arg.startsWith("--property="))?.slice("--property=".length) ?? "";
    return args.includes("--value") ? { ok: true, output: values[property] ?? "" } : { ok: true, output: `${property}=${values[property]}` };
  });
  try {
    expect(await scheduled("notes.1", "sync")).toBe(true);
    values.NextElapseUSecRealtime = "";
    expect(await scheduled("notes.1", "sync")).toBe(false);
  } finally {
    systemctl.mockRestore();
  }
  expect(calls.every(args => args[0] === "--user" && args.at(-1) === "tarve-notes.1-sync.timer")).toBe(true);
});

test("a lock's owner is its pid and its start, which a later process of that pid does not share", () => {
  // proc(5): field 22, starttime; the command name in parentheses may hold spaces and parentheses.
  expect(startOf("4242 (we (ird) name) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 987654 12345678 678 18446744073709551615")).toBe("987654");
});

test("the oneshot service launches the app with its run, from its directory, skipped once the app is gone, ended past its budget", () => {
  const script: DesktopLaunch = { command: ["/usr/bin/node", "/home/me/100% $HOME/app.mjs"], directory: "/home/me/100% $HOME", entry: "/home/me/100% $HOME/app.mjs" };
  const { service } = units({ ...once, retries: 1 }, "notes.1", script, NOW);
  expect(lines(service, "Type")).toEqual(["oneshot"]);
  expect(lines(service, "SuccessExitStatus")).toEqual(["75"]);
  expect(lines(service, "ConditionPathExists")).toEqual(["/usr/bin/node", "/home/me/100%% $HOME/app.mjs"]);
  expect(lines(service, "WorkingDirectory")).toEqual(["/home/me/100%% $HOME"]);
  expect(lines(service, "TimeoutStartSec")).toEqual(["90s"]);
  const [exec] = lines(service, "ExecStart");
  expect(exec).toStartWith('"/usr/bin/node" "/home/me/100%% $$HOME/app.mjs" "--tarve-background-task=');
  const argument = /"(--tarve-background-task=[^"]*)"$/.exec(exec!)![1]!;
  expect(parseLaunch([argument])).toEqual({ id: "sync", handler: "pull", attempt: 2, budgetMs: 30_000, app: "notes.1" });
  expect(execWord('a "b" \\c')).toBe('"a \\"b\\" \\\\c"');
  expect(lines(units(once, "notes.1", command, NOW).service, "ConditionPathExists")).toEqual(["/opt/Notes/notes"]);
});

test("a line break cannot end a unit line: escaped in ExecStart, refused in a path setting", () => {
  expect(execWord("a\nb\rc")).toBe('"a\\nb\\rc"');
  const flag: DesktopLaunch = { ...command, command: ["/opt/Notes/notes", "--name", "two\nlines"] };
  expect(units(once, "notes.1", flag, NOW).service.split("\n").filter(line => line.startsWith("ExecStart="))).toHaveLength(1);
  expect(() => units(once, "notes.1", { ...command, directory: "/opt/new\nline" }, NOW)).toThrow(TypeError);
  expect(() => units(once, "notes.1", { command: ["/usr/bin/node", "/opt/a\nb.mjs"], directory: "/opt", entry: "/opt/a\nb.mjs" }, NOW)).toThrow("line break");
});

test("the service keeps the task for its app only", () => {
  const task = { ...once, retries: 3, retryAt: NOW + 1 };
  const { service } = units(task, "notes.1", command, NOW);
  expect(storedIn(service, "notes.1")).toEqual(task);
  expect(storedIn(service, "notes.12")).toBeUndefined();
  expect(storedIn("[Service]\nExecStart=/bin/true\n", "notes.1")).toBeUndefined();
  expect(unitName("notes.1", "sync")).toBe("tarve-notes.1-sync");
});

test("units go to the user's systemd directory", () => {
  expect(unitDirectory({ XDG_CONFIG_HOME: "/home/me/.cfg" }).replace(/\\/g, "/")).toBe("/home/me/.cfg/systemd/user");
  expect(unitDirectory({ XDG_CONFIG_HOME: "relative" }).replace(/\\/g, "/")).toEndWith("/.config/systemd/user");
});

test("network and charging constraints read the routes and the power supplies", () => {
  const files: Record<string, string> = {
    "/proc/net/route": "Iface\tDestination\tGateway\neth0\t0000A8C0\t00000000\n",
    "/proc/net/ipv6_route": `${"0".repeat(32)} 00 ${"0".repeat(32)} 00 ${"0".repeat(32)} 00000000 00000001 00000000 00200200       lo\n`,
  };
  const supplies: Record<string, string[]> = { "/sys/class/power_supply": [] };
  const read = (path: string) => {
    const text = files[path.replace(/\\/g, "/")];
    if (text === undefined) throw new Error(`ENOENT ${path}`);
    return text;
  };
  const entries = (path: string) => supplies[path] ?? [];
  const both: StoredTask = { ...once, constraints: { network: true, charging: true, idle: false } };
  expect(constraintsHold(both, read, entries)).toBe(false);
  files["/proc/net/route"] += "wlan0\t00000000\t0101A8C0\n";
  // No battery: mains.
  expect(constraintsHold(both, read, entries)).toBe(true);
  supplies["/sys/class/power_supply"] = ["BAT0", "AC"];
  files["/sys/class/power_supply/BAT0/type"] = "Battery\n";
  files["/sys/class/power_supply/BAT0/status"] = "Discharging\n";
  files["/sys/class/power_supply/AC/type"] = "Mains\n";
  files["/sys/class/power_supply/AC/online"] = "0\n";
  expect(constraintsHold(both, read, entries)).toBe(false);
  files["/sys/class/power_supply/AC/online"] = "1\n";
  expect(constraintsHold(both, read, entries)).toBe(true);
  expect(constraintsHold(once, () => { throw new Error("no proc"); }, entries)).toBe(false);
  expect(constraintsHold({ ...once, constraints: { network: false, charging: false, idle: false } }, () => { throw new Error("no proc"); }, entries)).toBe(true);
});
