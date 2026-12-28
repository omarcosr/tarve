// Jump-list tasks on Linux: package.json `tarve.jumpList.tasks` (and `tarve.apps["<entry>"].jumpList`
// for one entry of a multi-app package; a Rust app's Cargo.toml `[package.metadata.tarve]`), which
// `tarve package` writes into the app's desktop entry as actions (deb, tar): the launcher's and
// dock's right-click menu. A running app cannot change them; `app.setJumpList` is Windows only.
import { relative, resolve } from "node:path";
import { appManifest } from "./app-manifest";
import { desktopQuote } from "./src/associations";

/** A task: starts the app with `args`. */
export interface DesktopAction { title: string; args: string[] }

function readTasks(value: unknown, where: string): DesktopAction[] {
  if (value === undefined) return [];
  const tasks = (value as { tasks?: unknown } | null)?.tasks;
  if (!Array.isArray(tasks)) throw new TypeError(`${where} must be { tasks: [{ title, args? }] }`);
  return tasks.map((task, index) => {
    const { title, args = [] } = (task ?? {}) as { title?: unknown; args?: unknown };
    if (typeof title !== "string" || !title.trim()) throw new TypeError(`${where}.tasks[${index}] needs a "title" string`);
    if (!Array.isArray(args) || args.some(arg => typeof arg !== "string")) throw new TypeError(`${where}.tasks[${index}].args must be strings`);
    return { title: title.trim(), args: [...args as string[]] };
  });
}

/** The jump-list tasks package.json declares for `entrypoint`'s app (the nearest package.json). */
export function resolveDesktopActions(entrypoint: string): DesktopAction[] {
  const entry = resolve(entrypoint);
  const found = appManifest(entry);
  if (!found) return [];
  const tarve = found.manifest.tarve as Record<string, unknown> | undefined;
  const key = relative(found.root, entry).replaceAll("\\", "/");
  const apps = tarve?.apps as Record<string, Record<string, unknown>> | undefined;
  const own = apps?.[key] ?? apps?.["./" + key];
  return [...readTasks(tarve?.jumpList, `${found.source} tarve.jumpList`), ...readTasks(own?.jumpList, `${found.source} tarve.apps["${key}"].jumpList`)];
}

/** Desktop entry actions for `tasks`, run by `program` (an `Exec` program, already escaped). */
export function desktopActions(tasks: readonly DesktopAction[], program: string): { id: string; name: string; exec: string }[] {
  return tasks.map((task, index) => ({
    id: `task${index + 1}`,
    name: task.title,
    exec: [program, ...task.args.map(desktopQuote)].join(" "),
  }));
}
