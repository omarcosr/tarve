// Windows: a per-user Task Scheduler task per background task, \Tarve\<app>.<user SID>\<id>,
// registered from XML with schtasks.exe. Its Description keeps the task, so listing reads it back.
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, win32 } from "node:path";
import { exec } from "./exec";
import type { DesktopLaunch } from "./launch";
import { withLock, type Owner, type Owners } from "./lock";
import type { Launch, StoredTask } from "./spec";
import { DEFER_MS, KILL_MARGIN_MS, launchArgument, readStored } from "./spec";

export const ROOT = "\\Tarve";

/** The app's folder for the user `sid`: users of one machine running the same app each have theirs. */
export function folderName(app: string, sid: string): string {
  return `${app}.${sid}`;
}

export function folderPath(app: string, sid: string): string {
  return `${ROOT}\\${folderName(app, sid)}`;
}

export function taskPath(app: string, sid: string, id: string): string {
  return `${folderPath(app, sid)}\\${id}`;
}

/** A Windows command-line argument, quoted for CommandLineToArgvW. */
export function quote(part: string): string {
  return `"${part.replace(/(\\*)"/g, '$1$1\\"').replace(/(\\+)$/, "$1$1")}"`;
}

const xml = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const unxml = (text: string) => text.replace(/&(lt|gt|quot|apos|amp);/g, (_, name: string) => ({ lt: "<", gt: ">", quot: '"', apos: "'", amp: "&" })[name]!);
/** xs:dateTime in UTC, whole seconds. */
const time = (ms: number) => new Date(Math.ceil(ms / 1000) * 1000).toISOString().replace(/\.\d{3}Z$/, "Z");
const minutes = (ms: number) => `PT${Math.max(1, Math.ceil(ms / 60_000))}M`;
/**
 * The earliest a trigger registered now can start: schtasks registers it well within this,
 * and a one-time boundary already past when it is registered never fires.
 */
const START_MARGIN_MS = 2000;

/**
 * The task definition for `task` of `app`, launched as `launch` says, registered at `now` by the
 * user `sid`. A one-off task's trigger repeats every 15 minutes (DEFER_MS) until its run removes
 * it, so a run its conditions held back comes later; a periodic one repeats per interval (in
 * whole minutes) from one interval after now, plus a one-time trigger for a pending retry.
 * The user gets full access: a task an elevated process registers is owned by Administrators,
 * and its run, at the least privilege, could otherwise not reschedule or remove it.
 */
export function taskXml(task: StoredTask, app: string, launch: DesktopLaunch, now: number, sid: string): string {
  const run: Launch = { id: task.id, handler: task.handler, attempt: task.retries + 1, budgetMs: task.budgetMs, app };
  const at = (ms: number) => time(Math.max(ms, now + START_MARGIN_MS));
  const trigger = (start: number, every?: number) => [
    "    <TimeTrigger>",
    ...every === undefined ? [] : [`      <Repetition><Interval>${minutes(every)}</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition>`],
    `      <StartBoundary>${at(start)}</StartBoundary>`,
    "      <Enabled>true</Enabled>",
    "    </TimeTrigger>",
  ];
  const triggers = task.intervalMs === undefined
    ? trigger(task.retryAt ?? task.runAt!, DEFER_MS)
    : [...trigger(now + task.intervalMs, task.intervalMs), ...task.retryAt === undefined ? [] : trigger(task.retryAt)];
  const flag = (value: boolean) => String(value);
  const [executable, ...args] = launch.command;
  return [
    '<?xml version="1.0" encoding="UTF-16"?>',
    '<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">',
    "  <RegistrationInfo>",
    "    <Author>Tarve</Author>",
    `    <Description>${xml(JSON.stringify(task))}</Description>`,
    `    <SecurityDescriptor>D:(A;;FA;;;${sid})</SecurityDescriptor>`,
    "  </RegistrationInfo>",
    "  <Triggers>",
    ...triggers,
    "  </Triggers>",
    '  <Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>',
    "  <Settings>",
    "    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
    `    <DisallowStartIfOnBatteries>${flag(task.constraints.charging)}</DisallowStartIfOnBatteries>`,
    `    <StopIfGoingOnBatteries>${flag(task.constraints.charging)}</StopIfGoingOnBatteries>`,
    "    <StartWhenAvailable>true</StartWhenAvailable>",
    `    <RunOnlyIfNetworkAvailable>${flag(task.constraints.network)}</RunOnlyIfNetworkAvailable>`,
    "    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>",
    `    <RunOnlyIfIdle>${flag(task.constraints.idle)}</RunOnlyIfIdle>`,
    "    <AllowStartOnDemand>true</AllowStartOnDemand>",
    "    <Enabled>true</Enabled>",
    // The runner ends the run at its budget; this ends a runner that does not.
    `    <ExecutionTimeLimit>${minutes(task.budgetMs + KILL_MARGIN_MS)}</ExecutionTimeLimit>`,
    "    <Priority>7</Priority>",
    "  </Settings>",
    '  <Actions Context="Author">',
    "    <Exec>",
    `      <Command>${xml(executable!)}</Command>`,
    `      <Arguments>${xml([...args.map(quote), quote(launchArgument(run))].join(" "))}</Arguments>`,
    `      <WorkingDirectory>${xml(launch.directory)}</WorkingDirectory>`,
    "    </Exec>",
    "  </Actions>",
    "</Task>",
  ].join("\r\n");
}

/** The task a definition's Description keeps. */
export function storedIn(definition: string): StoredTask | undefined {
  const description = /<Description>([^<]*)<\/Description>/.exec(definition)?.[1];
  return description === undefined ? undefined : readStored(unxml(description));
}

/** A program of System32 by its full path, so no program of the PATH or the working directory stands in for it. */
export function system32(name: string, env: Readonly<Record<string, string | undefined>> = process.env): string {
  const root = env.SystemRoot ?? env.windir;
  if (!root) throw new Error(`Background tasks on Windows run ${name} from %SystemRoot%\\System32, and SystemRoot is not set`);
  return win32.join(root, "System32", name);
}

const schtasks = (args: string[]) => exec(system32("schtasks.exe"), args);

async function run(args: string[]): Promise<string> {
  const result = await schtasks(args);
  if (!result.ok) throw new Error(`schtasks ${args.join(" ")} failed: ${result.output.trim()}`);
  return result.output;
}

/** The user's SID in a `whoami /user /fo csv /nh` answer: `"<domain>\<name>","<sid>"`. */
export function sidIn(answer: string): string {
  const sid = /"(S-1-[\d-]+)"$/.exec(answer.trim())?.[1];
  if (!sid) throw new Error(`whoami /user answered no SID: ${answer.trim()}`);
  return sid;
}

let userSid: Promise<string> | undefined;

/** The SID of the user this process runs as: asked once. */
function sid(): Promise<string> {
  userSid ??= exec(system32("whoami.exe"), ["/user", "/fo", "csv", "/nh"]).then(whoami => {
    if (!whoami.ok) throw new Error(`whoami /user failed: ${whoami.output.trim()}`);
    return sidIn(whoami.output);
  });
  return userSid;
}

export async function register(task: StoredTask, app: string, launch: DesktopLaunch, now: number): Promise<void> {
  const user = await sid();
  const directory = mkdtempSync(join(tmpdir(), "tarve-task-"));
  try {
    const file = join(directory, "task.xml");
    writeFileSync(file, Buffer.from(`\ufeff${taskXml(task, app, launch, now, user)}`, "utf16le"));
    await run(["/Create", "/TN", taskPath(app, user, task.id), "/XML", file, "/F"]);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

export async function read(app: string, id: string): Promise<StoredTask | undefined> {
  const result = await schtasks(["/Query", "/TN", taskPath(app, await sid(), id), "/XML"]);
  return result.ok ? storedIn(result.output) : undefined;
}

/** Removes the task: true, or false when there was none. A running instance runs on. */
export async function unregister(app: string, id: string): Promise<boolean> {
  const path = taskPath(app, await sid(), id);
  if (!(await schtasks(["/Query", "/TN", path])).ok) return false;
  await run(["/Delete", "/TN", path, "/F"]);
  return true;
}

/**
 * Deletes the app's folder once it has no tasks, then \Tarve once it has no folders: through
 * Task Scheduler's COM API, as schtasks.exe deletes no folders. A folder still holding tasks stays.
 */
export async function removeFolder(app: string): Promise<void> {
  const leaf = ROOT.slice(1);
  const name = folderName(app, await sid());
  const script = [
    "$ErrorActionPreference = 'Stop'",
    "$service = New-Object -ComObject Schedule.Service; $service.Connect()",
    `if (-not ($service.GetFolder('\\').GetFolders(0) | Where-Object Name -eq '${leaf}')) { exit 0 }`,
    `$root = $service.GetFolder('${ROOT}')`,
    `$folder = $root.GetFolders(0) | Where-Object Name -eq '${name}'`,
    "if ($folder -and $folder.GetTasks(1).Count -eq 0) { $root.DeleteFolder($folder.Name, 0) }",
    `if ($root.GetFolders(0).Count -eq 0 -and $root.GetTasks(1).Count -eq 0) { $service.GetFolder('\\').DeleteFolder('${leaf}', 0) }`,
  ].join("; ");
  const result = await exec(system32("WindowsPowerShell\\v1.0\\powershell.exe"), ["-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")]);
  if (!result.ok) throw new Error(`Removing the Task Scheduler folder ${ROOT}\\${name} failed: ${result.output.trim()}`);
}

/** A process by its pid and its program's file name, which tasklist reads back while it runs. */
export const owners: Owners = {
  self: () => ({ pid: process.pid, mark: win32.basename(process.execPath).toLowerCase() }),
  async alive(owner) {
    const result = await exec(system32("tasklist.exe"), ["/FI", `PID eq ${owner.pid}`, "/FO", "CSV", "/NH"]);
    if (!result.ok) throw new Error(`tasklist failed: ${result.output.trim()}`);
    return listsProcess(result.output, owner);
  },
};

/** A `tasklist /FO CSV /NH` answer lists `owner`: `"<image>","<pid>",…`. */
export function listsProcess(answer: string, owner: Owner): boolean {
  return answer.split(/\r?\n/).some(line => {
    const match = /^"([^"]*)","(\d+)"/.exec(line);
    return !!match && Number(match[2]) === owner.pid && match[1]!.toLowerCase() === owner.mark;
  });
}

/** Runs `body` holding the task's lock, in the user's local application data. */
export async function locked<T>(app: string, id: string, body: () => Promise<T>, env: Readonly<Record<string, string | undefined>> = process.env): Promise<T> {
  const data = env.LOCALAPPDATA;
  if (!data) throw new Error("Background tasks on Windows keep their locks in %LOCALAPPDATA%, and LOCALAPPDATA is not set");
  return withLock(win32.join(data, "Tarve", "background-tasks", `${app}.${id}.lock`), owners, body);
}

/** The ids directly in `folder` (`\Tarve\…`, any case, as Task Scheduler's names are) of a `schtasks /Query /FO CSV /NH` listing. */
export function idsIn(listing: string, folder: string): string[] {
  const prefix = `"${folder}\\`.toLowerCase();
  const ids = new Set<string>();
  for (const line of listing.split(/\r?\n/)) {
    if (!line.toLowerCase().startsWith(prefix)) continue;
    const id = line.slice(prefix.length, line.indexOf('"', prefix.length));
    if (!id.includes("\\")) ids.add(id);
  }
  return [...ids];
}

/** The app's tasks: the names in its folder, each definition read back. */
export async function list(app: string): Promise<StoredTask[]> {
  const ids = idsIn(await run(["/Query", "/FO", "CSV", "/NH"]), folderPath(app, await sid()));
  const tasks = await Promise.all(ids.map(id => read(app, id)));
  return tasks.filter((task): task is StoredTask => task !== undefined).sort((a, b) => a.id.localeCompare(b.id));
}
