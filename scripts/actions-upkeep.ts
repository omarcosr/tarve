/**
 * Upkeep of GitHub Actions itself (.github/workflows/actions-upkeep.yml), through `gh api`:
 *
 *   bun scripts/actions-upkeep.ts retry   re-run the last day's runs that failed only because GitHub had no machine for some jobs
 *   bun scripts/actions-upkeep.ts prune   delete main's caches a newer one of the same job replaced
 *
 * --dry-run prints what it would do. GH_REPO names the repository.
 */
import { parseArgs } from "node:util";

export interface Job { id: number; name: string; conclusion: string | null; runner_id: number | null; steps: readonly unknown[] }
export interface Run {
  id: number; name: string; workflow_id: number; status: string; conclusion: string | null; run_attempt: number;
  created_at: string; head_branch: string | null; head_repository: { id: number } | null;
}
export interface Cache { id: number; key: string; ref: string; created_at: string; last_accessed_at: string; size_in_bytes: number }

const WORKFLOWS = new Set(["CI", "macOS", "Android", "Perf"]);

/** A run waits about 15 minutes for each try to get a machine. */
export const MAX_ATTEMPTS = 8;
const NO_RUNNER = /^The job was not acquired by Runner of type hosted/;

/**
 * The finished runs that did not pass, leaving out those a newer run of the same workflow and branch
 * follows: re-running one would cancel the newer (each workflow's concurrency group is its ref).
 */
export function retryCandidates(runs: readonly Run[]): Run[] {
  const key = (run: Run) => `${run.workflow_id} ${run.head_repository?.id} ${run.head_branch}`;
  const newest = new Map<string, Run>();
  for (const run of runs) if (Date.parse(run.created_at) > Date.parse(newest.get(key(run))?.created_at ?? "1970-01-01")) newest.set(key(run), run);
  return [...newest.values()].filter(run => WORKFLOWS.has(run.name) && run.status === "completed" && run.conclusion !== "success" && run.conclusion !== "skipped");
}

/**
 * Whether every job that did not pass never got a machine; `messages` reads a job's annotations.
 * A job's own step can print the same message, so it must have had no machine and no step either.
 */
export function onlyLackedRunners(jobs: readonly Job[], messages: (job: Job) => readonly string[]): boolean {
  const failed = unfinished(jobs);
  return failed.length > 0
    && failed.every(job => !job.runner_id && !job.steps.length)
    && failed.every(job => messages(job).some(message => NO_RUNNER.test(message)));
}

/** A job that needs one without a machine is skipped, so only these say why the run failed. */
export function unfinished(jobs: readonly Job[]): Job[] {
  return jobs.filter(job => job.conclusion !== "success" && job.conclusion !== "skipped");
}

/** rust-cache ends its keys with a hash of the lockfiles, the workflows' Bun cache with one of bun.lock. */
function family(key: string): string | undefined {
  return /^(v\d+-rust-.+)-[0-9a-f]{8}$/.exec(key)?.[1] ?? /^(bun-(?:Linux|Windows|macOS))-[0-9a-f]{64}$/.exec(key)?.[1];
}

/**
 * main's caches that a newer one of the same family replaced. One read since the newer was saved is
 * main's again: a lockfile put back to what it was restores its old cache and saves none.
 */
export function replacedCaches(caches: readonly Cache[], ref = "refs/heads/main"): Cache[] {
  const newest = new Map<string, Cache>();
  const known = caches.filter(cache => cache.ref === ref && family(cache.key));
  for (const cache of known) {
    const current = newest.get(family(cache.key)!);
    if (!current || Date.parse(cache.created_at) > Date.parse(current.created_at)) newest.set(family(cache.key)!, cache);
  }
  return known.filter(cache => {
    const current = newest.get(family(cache.key)!)!;
    return current !== cache && Date.parse(cache.last_accessed_at) < Date.parse(current.created_at);
  });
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
  const [command] = positionals;
  const api = `repos/${repository}/actions`;
  if (positionals.length === 1 && command === "retry") {
    const since = new Date(Date.now() - 24 * 3600_000).toISOString().slice(0, 19);
    for (const run of retryCandidates(pages<Run>(`${api}/runs?per_page=100&created=${encodeURIComponent(`>=${since}Z`)}`, "workflow_runs"))) {
      // One run GitHub refuses to list or re-run leaves the others their turn.
      try {
        const jobs = pages<Job>(`${api}/runs/${run.id}/jobs?per_page=100`, "jobs");
        const messages = (job: Job) => (JSON.parse(gh("api", `repos/${repository}/check-runs/${job.id}/annotations`)) as { message: string }[]).map(annotation => annotation.message);
        if (!onlyLackedRunners(jobs, messages)) continue;
        const what = `${run.name} ${run.id} (${run.head_branch}), attempt ${run.run_attempt}: no machine for ${unfinished(jobs).map(job => job.name).join(", ")}`;
        if (run.run_attempt >= MAX_ATTEMPTS) console.log(`::warning::${what}. Re-run it by hand.`);
        else {
          console.log(`${what}. Re-running.`);
          if (!values["dry-run"]) gh("api", "--method", "POST", `${api}/runs/${run.id}/rerun-failed-jobs`);
        }
      } catch (error) {
        console.log(`::warning::${run.name} ${run.id} (${run.head_branch}): ${error instanceof Error ? error.message : error}`);
      }
    }
  } else if (positionals.length === 1 && command === "prune") {
    for (const cache of replacedCaches(pages<Cache>(`${api}/caches?per_page=100`, "actions_caches"))) {
      console.log(`${cache.key}: ${(cache.size_in_bytes / 1048576).toFixed(0)} MiB, replaced`);
      if (!values["dry-run"]) gh("api", "--method", "DELETE", `${api}/caches/${cache.id}`);
    }
  } else throw new Error("Usage: bun scripts/actions-upkeep.ts retry | prune [--dry-run]");
}
