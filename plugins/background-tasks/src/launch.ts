import { basename, dirname, posix, resolve, win32 } from "node:path";
import { appKey } from "./spec";

/** What the OS scheduler launches to run a task (Windows, Linux). */
export interface DesktopLaunch {
  command: string[];
  /** Its working directory. */
  directory: string;
  /** The app's executable, script, or entry under `tarve run`: it names the app's tasks. */
  entry: string;
}

const RUNTIMES = /^(bun|node|tjs|txiki)(\.exe)?$/i;

/** What `tarve run` and `tarve dev` give their app process in TARVE_RUN_COMMAND: `command` starts the app again from `cwd`. */
export interface RunCommand {
  command: string[];
  cwd: string;
  entry: string;
}

/** Takes TARVE_RUN_COMMAND out of `env`: read once, so a process the app starts does not take this app's command for its own. */
export function takeRunCommand(env: Record<string, string | undefined> = process.env): RunCommand | undefined {
  const text = env.TARVE_RUN_COMMAND;
  if (text === undefined) return undefined;
  delete env.TARVE_RUN_COMMAND;
  return JSON.parse(text) as RunCommand;
}

// Taken as the app starts, when this module first loads; kept for a `tarve dev` reload, which loads it again.
const TAKEN = Symbol.for("tarve.backgroundTasks.runCommand");
const taken = globalThis as { [TAKEN]?: RunCommand | null };
if (!(TAKEN in taken)) taken[TAKEN] = takeRunCommand() ?? null;

/**
 * This app's launch. Under `tarve run` or `tarve dev`, which give it in TARVE_RUN_COMMAND (on
 * Node.js the app runs a temporary bundle): the CLI's `tarve run` of the same entry and flags,
 * from the project's directory. Otherwise this executable, and its script (absolute) when a
 * runtime runs one (txiki.js as `tjs run <script>`), from the script's directory.
 */
export function desktopLaunch(execPath = process.execPath, argv: readonly string[] = process.argv, run: RunCommand | undefined = taken[TAKEN] ?? undefined): DesktopLaunch {
  if (run) return { command: run.command, directory: run.cwd, entry: run.entry };
  const runtime = RUNTIMES.exec(basename(execPath))?.[1]?.toLowerCase();
  if (!runtime) return { command: [execPath], directory: dirname(execPath), entry: execPath };
  const script = resolve(argv[1] ?? "");
  return { command: runtime === "tjs" || runtime === "txiki" ? [execPath, "run", script] : [execPath, script], directory: dirname(script), entry: script };
}

/**
 * The key that names an app's tasks on Windows and Linux: its entry's name and a hash of its
 * path, so a launch by the scheduler, the app and its uninstaller agree on it whatever identity
 * `createApp` gives the app.
 */
export function desktopAppKey(entry: string, platform = process.platform): string {
  const text = platform === "win32" ? entry.toLowerCase() : entry;
  // FNV-1a over UTF-16 code units.
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index++) hash = Math.imul(hash ^ text.charCodeAt(index), 0x01000193) >>> 0;
  const name = (platform === "win32" ? win32 : posix).basename(entry);
  return `${appKey(name.replace(/\.[^.]+$/, "")).slice(0, 60)}.${hash.toString(16).padStart(8, "0")}`;
}
