/**
 * Upkeep of GitHub Actions itself (.github/workflows/actions-upkeep.yml), through `gh api`:
 *
 *   bun scripts/actions-upkeep.ts retry <run-id>   re-run a run that failed only because GitHub had no machine for some jobs
 *   bun scripts/actions-upkeep.ts prune            delete main's caches a newer one of the same job replaced
 *
 * --dry-run prints what it would do. GH_REPO names the repository.
 */
import { parseArgs } from "node:util";

export interface Job { id: number; name: string; conclusion: string | null }
export interface Cache { id: number; key: string; ref: string; created_at: string; size_in_bytes: number }

/** A run waits about 15 minutes for each try to get a machine. */
export const MAX_ATTEMPTS = 8;
const NO_RUNNER = /^The job was not acquired by Runner of type hosted/;

/** Whether every job that did not pass never got a machine; `annotations` are each such job's messages. */
export function onlyLackedRunners(jobs: readonly Job[], annotations: ReadonlyMap<number, readonly string[]>): boolean {
  const failed = unfinished(jobs);
  return failed.length > 0 && failed.every(job => annotations.get(job.id)?.some(message => NO_RUNNER.test(message)));
}

/** A job that needs one without a machine is skipped, so only these say why the run failed. */
export function unfinished(jobs: readonly Job[]): Job[] {
  return jobs.filter(job => job.conclusion !== "success" && job.conclusion !== "skipped");
}

/** rust-cache ends its keys with a hash of the lockfiles, ci.yml's Bun cache with one of bun.lock. */
function family(key: string): string | undefined {
  return /^(v\d+-rust-.+)-[0-9a-f]{8}$/.exec(key)?.[1] ?? /^(bun-(?:Linux|Windows|macOS))-[0-9a-f]{64}$/.exec(key)?.[1];
}

/** main's caches that a newer one of the same family replaced; no job restores them once it exists. */
export function replacedCaches(caches: readonly Cache[], ref = "refs/heads/main"): Cache[] {
  const newest = new Map<string, Cache>();
  const known = caches.filter(cache => cache.ref === ref && family(cache.key));
  for (const cache of known) {
    const current = newest.get(family(cache.key)!);
    if (!current || Date.parse(cache.created_at) > Date.parse(current.created_at)) newest.set(family(cache.key)!, cache);
  }
  return known.filter(cache => newest.get(family(cache.key)!) !== cache);
}

function gh(...args: string[]): string {
  const result = Bun.spawnSync(["gh", ...args], { stderr: "inherit" });
  if (result.exitCode !== 0) throw new Error(`gh ${args.join(" ")} failed (exit ${result.exitCode})`);
  return result.stdout.toString();
}

function pages<T>(path: string, field: string): T[] {
  return gh("api", "--paginate", path, "--jq", `.${field}[] | tojson`).split("\n").filter(Boolean).map(line => JSON.parse(line) as T);
}

if (import.meta.main) {
  const { values, positionals } = parseArgs({ allowPositionals: true, options: { "dry-run": { type: "boolean" } } });
  const repository = process.env.GH_REPO;
  if (!repository) throw new Error("GH_REPO is not set.");
  const [command, id] = positionals;
  if (command === "retry" && /^\d+$/.test(id ?? "")) {
    const run = JSON.parse(gh("api", `repos/${repository}/actions/runs/${id}`)) as { run_attempt: number; status: string };
    const jobs = pages<Job>(`repos/${repository}/actions/runs/${id}/jobs?per_page=100`, "jobs");
    const failed = unfinished(jobs);
    const annotations = new Map(failed.map(job => [
      job.id,
      (JSON.parse(gh("api", `repos/${repository}/check-runs/${job.id}/annotations`)) as { message: string }[]).map(annotation => annotation.message),
    ]));
    const names = failed.map(job => job.name).join(", ");
    if (run.status !== "completed") console.log(`Run ${id} is running again: nothing to do.`);
    else if (!onlyLackedRunners(jobs, annotations)) console.log(`Run ${id} is not re-run: its failures are its own (${names || "none"}).`);
    else if (run.run_attempt >= MAX_ATTEMPTS) console.log(`::warning::Run ${id} got no machine for ${names} in ${run.run_attempt} attempts: re-run it by hand.`);
    else {
      console.log(`Run ${id}, attempt ${run.run_attempt}: no machine for ${names}. Re-running.`);
      if (!values["dry-run"]) gh("api", "--method", "POST", `repos/${repository}/actions/runs/${id}/rerun-failed-jobs`);
    }
  } else if (command === "prune" && id === undefined) {
    for (const cache of replacedCaches(pages<Cache>(`repos/${repository}/actions/caches?per_page=100`, "actions_caches"))) {
      console.log(`${cache.key}: ${(cache.size_in_bytes / 1048576).toFixed(0)} MiB, replaced`);
      if (!values["dry-run"]) gh("api", "--method", "DELETE", `repos/${repository}/actions/caches/${cache.id}`);
    }
  } else throw new Error("Usage: bun scripts/actions-upkeep.ts retry <run-id> | prune [--dry-run]");
}
