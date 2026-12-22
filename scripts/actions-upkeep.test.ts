import { expect, test } from "bun:test";
import { onlyLackedRunners, replacedCaches, retryCandidates, type Cache, type Job, type Run } from "./actions-upkeep";

const NONE = "The job was not acquired by Runner of type hosted even after multiple attempts";
const ran = (id: number, conclusion: string): Job => ({ id, name: `job ${id}`, conclusion, runner_id: 7, steps: [{}] });
const lacked = (id: number): Job => ({ id, name: `job ${id}`, conclusion: "cancelled", runner_id: 0, steps: [] });
const skipped: Job = { ...lacked(9), conclusion: "skipped" };

test("a run is re-run only when every job that did not pass never got a machine", () => {
  const none = () => [NONE, "Due to capacity constraints, jobs may experience longer queue times."];
  expect(onlyLackedRunners([ran(1, "success"), lacked(2), skipped], none)).toBe(true);
  expect(onlyLackedRunners([ran(1, "success")], none)).toBe(false);
  // A test failed beside it.
  expect(onlyLackedRunners([lacked(2), ran(4, "failure")], none)).toBe(false);
  // Its own step printed the message.
  expect(onlyLackedRunners([ran(4, "failure")], none)).toBe(false);
  // A newer push cancelled it in the queue.
  expect(onlyLackedRunners([lacked(2)], () => ["Canceling since a higher priority waiting request exists"])).toBe(false);
});

test("a run that a newer one of its branch follows is left alone", () => {
  const run = (id: number, hour: number, over: Partial<Run> = {}): Run => ({
    id, name: "CI", workflow_id: 1, status: "completed", conclusion: "failure", run_attempt: 1,
    created_at: `2026-12-22T${hour}:00:00Z`, head_branch: "main", head_repository: { id: 1 }, ...over,
  });
  const runs = [
    run(1, 10), run(2, 11, { status: "in_progress", conclusion: null }),
    run(3, 10, { head_branch: "topic" }), run(4, 11, { head_branch: "topic", head_repository: { id: 2 } }),
    run(5, 12, { name: "macOS", workflow_id: 2 }), run(6, 12, { name: "Tarve Release", workflow_id: 3 }),
    run(7, 12, { head_branch: "green", conclusion: "success" }),
  ];
  expect(retryCandidates(runs).map(({ id }) => id)).toEqual([3, 4, 5]);
});

test("only main's caches that a newer one of the same job replaced are deleted", () => {
  const cache = (id: number, key: string, day: number, over: Partial<Cache> = {}): Cache =>
    ({ id, key, ref: "refs/heads/main", created_at: `2026-12-${day}T00:00:00Z`, last_accessed_at: `2026-12-${day}T00:00:00Z`, size_in_bytes: 1, ...over });
  const windows = "v1-rust-windows-x64-Windows_NT-x64-40524fec", full = "v1-rust-windows-x64-native-full-Windows_NT-x64-40524fec";
  const caches = [
    cache(1, `${windows}-9a7fa4fe`, 21), cache(2, `${windows}-0b4e7c46`, 20),
    // Another job's cache, whose name starts alike; the older one main went back to.
    cache(3, `${full}-0f6ba16c`, 19), cache(4, `${full}-0f6ba16d`, 18, { last_accessed_at: "2026-12-20T00:00:00Z" }),
    cache(5, `bun-Linux-${"a".repeat(64)}`, 10), cache(6, `bun-Linux-${"b".repeat(64)}`, 11),
    cache(7, "bun-ujRaukayypsULA1b/JYn6tHF+5A=", 10),
    cache(8, `${windows}-11111111`, 10, { ref: "refs/pull/9/merge" }),
  ];
  expect(replacedCaches(caches).map(({ id }) => id)).toEqual([2, 5]);
});
