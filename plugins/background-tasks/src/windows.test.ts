import { expect, spyOn, test } from "bun:test";
import * as processes from "./exec";
import type { DesktopLaunch } from "./launch";
import { parseLaunch, type StoredTask } from "./spec";
import { folderPath, idsIn, list, listsProcess, owners, register, removeFolder, sidIn, storedIn, system32, taskPath, taskXml as definition, unregister } from "./windows";

const NOW = Date.UTC(2026, 0, 2, 3, 4, 5);
const SID = "S-1-5-21-3182852463-2355055069-1588319979-1001";
const once: StoredTask = { id: "sync", handler: "pull", runAt: NOW + 60_000, constraints: { network: true, charging: false, idle: true }, budgetMs: 90_000, retries: 0, generation: "g1" };
const exe = "C:\\Program Files\\R&D \"Notes\"\\Notes.exe";
const command: DesktopLaunch = { command: [exe], directory: "C:\\Program Files\\R&D \"Notes\"", entry: exe };
const element = (xml: string, name: string) => [...xml.matchAll(new RegExp(`<${name}>([^<]*)</${name}>`, "g"))].map(match => match[1]);
const taskXml = (task: StoredTask, app: string, launch: DesktopLaunch, now: number) => definition(task, app, launch, now, SID);

test("a one-off task starts when due, repeats every 15 minutes until its run removes it, under its conditions", () => {
  const xml = taskXml(once, "Notes.0a1b2c3d", command, NOW);
  expect(element(xml, "StartBoundary")).toEqual(["2026-01-02T03:05:05Z"]);
  expect(element(xml, "Interval")).toEqual(["PT15M"]);
  expect(element(xml, "RunOnlyIfNetworkAvailable")).toEqual(["true"]);
  expect(element(xml, "DisallowStartIfOnBatteries")).toEqual(["false"]);
  expect(element(xml, "StopIfGoingOnBatteries")).toEqual(["false"]);
  expect(element(xml, "RunOnlyIfIdle")).toEqual(["true"]);
  // The 90 s budget and a minute for the runner.
  expect(element(xml, "ExecutionTimeLimit")).toEqual(["PT3M"]);
  expect(element(xml, "LogonType")).toEqual(["InteractiveToken"]);
});

test("the action launches the app with its run, quoted for CommandLineToArgvW and escaped for XML", () => {
  const xml = taskXml(once, "Notes.0a1b2c3d", command, NOW);
  expect(element(xml, "Command")).toEqual(["C:\\Program Files\\R&amp;D \"Notes\"\\Notes.exe"]);
  const args = element(xml, "Arguments")[0]!.replace(/&amp;/g, "&");
  expect(args.startsWith('"') && args.endsWith('"')).toBe(true);
  expect(parseLaunch([args.slice(1, -1)])).toEqual({ id: "sync", handler: "pull", attempt: 1, budgetMs: 90_000, app: "Notes.0a1b2c3d" });
  const script = taskXml(once, "app.1", { command: ["C:\\bun\\bun.exe", "C:\\work dir\\app.ts"], directory: "C:\\work dir", entry: "C:\\work dir\\app.ts" }, NOW);
  expect(element(script, "Arguments")[0]).toStartWith('"C:\\work dir\\app.ts" "--tarve-background-task=');
  expect(element(script, "WorkingDirectory")).toEqual(["C:\\work dir"]);
});

test("schtasks, whoami, tasklist and powershell start from System32 by their full paths, not from the PATH or the working directory", async () => {
  expect(system32("whoami.exe", { windir: "D:\\WIN" })).toBe("D:\\WIN\\System32\\whoami.exe");
  expect(() => system32("schtasks.exe", {})).toThrow("SystemRoot is not set");
  const saved = process.env.SystemRoot;
  process.env.SystemRoot = "C:\\Windows";
  const started: string[] = [];
  const spawn = spyOn(processes, "exec").mockImplementation(async (program, args) => {
    started.push(program);
    if (program.endsWith("whoami.exe")) return { ok: true, output: `"host\\me","${SID}"\r\n` };
    if (args[0] === "/Query" && args.includes("/XML")) return { ok: true, output: taskXml(once, "a", command, NOW) };
    if (args[0] === "/Query" && args.includes("CSV")) return { ok: true, output: `"${taskPath("a", SID, "sync")}","N/A","Ready"\r\n` };
    return { ok: true, output: "" };
  });
  try {
    await register(once, "a", command, NOW);
    expect(await list("a")).toEqual([once]);
    expect(await unregister("a", "sync")).toBe(true);
    await removeFolder("a");
    await owners.alive({ pid: 4, mark: "system" });
  } finally {
    spawn.mockRestore();
    if (saved === undefined) delete process.env.SystemRoot;
    else process.env.SystemRoot = saved;
  }
  expect([...new Set(started)].sort()).toEqual([
    "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
    "C:\\Windows\\System32\\schtasks.exe",
    "C:\\Windows\\System32\\tasklist.exe",
    "C:\\Windows\\System32\\whoami.exe",
  ]);
});

test("a lock's owner runs while tasklist lists its pid with its program", () => {
  const answer = '"bun.exe","4242","Console","1","51,200 K"\r\n';
  expect(listsProcess(answer, { pid: 4242, mark: "bun.exe" })).toBe(true);
  expect(listsProcess(answer, { pid: 4242, mark: "node.exe" })).toBe(false);
  expect(listsProcess("INFO: No tasks are running which match the specified criteria.\r\n", { pid: 4242, mark: "bun.exe" })).toBe(false);
});

test("a periodic task repeats per interval in whole minutes; a pending retry adds a one-time trigger", () => {
  const periodic: StoredTask = { id: "hourly", handler: "pull", intervalMs: 90_000, constraints: { network: false, charging: true, idle: false }, budgetMs: 1000, retries: 2, retryAt: NOW + 120_000, generation: "g1" };
  const xml = taskXml(periodic, "a", command, NOW);
  expect(element(xml, "StartBoundary")).toEqual(["2026-01-02T03:05:35Z", "2026-01-02T03:06:05Z"]);
  expect(element(xml, "Interval")).toEqual(["PT2M"]);
  expect(element(xml, "DisallowStartIfOnBatteries")).toEqual(["true"]);
  expect(parseLaunch([element(xml, "Arguments")[0]!.replace(/&amp;/g, "&").slice(1, -1)])?.attempt).toBe(3);
});

test("a start already due is put just after the registration, where a one-time trigger still fires", () => {
  expect(element(taskXml({ ...once, runAt: NOW - 5000 }, "a", command, NOW), "StartBoundary")).toEqual(["2026-01-02T03:04:07Z"]);
});

test("the definition keeps the task, which reads back", () => {
  const task = { ...once, retries: 1, retryAt: NOW + 30_000 };
  expect(storedIn(taskXml(task, "a", command, NOW))).toEqual(task);
  expect(storedIn("<Task><RegistrationInfo><Description>someone else's</Description></RegistrationInfo></Task>")).toBeUndefined();
});

test("the registering user may replace and delete the task, which its least-privilege run does even when an elevated process registered it", () => {
  expect(element(taskXml(once, "a", command, NOW), "SecurityDescriptor")).toEqual([`D:(A;;FA;;;${SID})`]);
  expect(element(taskXml(once, "a", command, NOW), "RunLevel")).toEqual(["LeastPrivilege"]);
  expect(sidIn(`"marcos\\marco","${SID}"\r\n`)).toBe(SID);
  expect(() => sidIn("ERROR: Access denied.")).toThrow("whoami /user answered no SID");
});

test("the app's ids are the task names directly in its folder for the user, whatever case schtasks lists it in", () => {
  const other = "S-1-5-21-1-2-3-1002";
  const listing = [
    `"${taskPath("Notes.1", SID, "sync")}","N/A","Ready"`,
    `"${taskPath("Notes.1", SID, "hourly").toUpperCase().replace("HOURLY", "hourly")}","1/2/2026 3:00:00 AM","Ready"`,
    `"${taskPath("Notes.1", other, "theirs")}","N/A","Ready"`,
    `"${taskPath("Notes.12", SID, "other")}","N/A","Ready"`,
    `"${folderPath("Notes.1", SID)}\\nested\\x","N/A","Ready"`,
    `"\\Microsoft\\Windows\\Defrag\\ScheduledDefrag","N/A","Ready"`,
    "",
  ].join("\r\n");
  expect(idsIn(listing, folderPath("Notes.1", SID))).toEqual(["sync", "hourly"]);
  expect(folderPath("Notes.1", SID)).not.toBe(folderPath("Notes.1", other));
});
