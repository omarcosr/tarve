import { mkdirSync, rmSync } from "node:fs";
import { basename, dirname, extname, resolve } from "node:path";

export interface SnapshotOptions {
  outfile?: string;
  script?: string;
  tree?: string;
  keep?: boolean;
}

/**
 * `tarve snapshot` runs the app with the automation variables that `readAutomation` reads (src/app/automation.ts).
 * Only the flags decide them: automation variables already in `base` are dropped.
 */
export function snapshotEnvironment(
  entrypoint: string,
  options: SnapshotOptions,
  base: Record<string, string | undefined> = {},
): { outfile: string; tree?: string; env: Record<string, string | undefined> } {
  const outfile = resolve(options.outfile ?? `${basename(entrypoint, extname(entrypoint))}.png`);
  const tree = options.tree === undefined ? undefined : resolve(options.tree);
  const env: Record<string, string | undefined> = { ...base, TARVE_SNAPSHOT: outfile };
  for (const key of ["TARVE_SCRIPT", "TARVE_INSPECT", "TARVE_KEEP"]) delete env[key];
  if (options.script !== undefined) env.TARVE_SCRIPT = options.script;
  if (tree !== undefined) env.TARVE_INSPECT = tree;
  if (options.keep) env.TARVE_KEEP = "1";
  return { outfile, ...(tree === undefined ? {} : { tree }), env };
}

/** The native PNG and tree writers do not create folders, and a leftover PNG must not pass for this run's result. */
export function prepareSnapshotOutputs(paths: readonly (string | undefined)[]): void {
  for (const path of paths) {
    if (path === undefined) continue;
    mkdirSync(dirname(path), { recursive: true });
    rmSync(path, { force: true });
  }
}
