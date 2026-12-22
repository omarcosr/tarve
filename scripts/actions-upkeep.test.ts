import { expect, test } from "bun:test";
import { onlyLackedRunners, replacedCaches, type Cache, type Job } from "./actions-upkeep";

const NONE = "The job was not acquired by Runner of type hosted even after multiple attempts";
const job = (id: number, conclusion: string): Job => ({ id, name: `job ${id}`, conclusion });

test("a run is re-run only when every job that did not pass never got a machine", () => {
  const jobs = [job(1, "success"), job(2, "cancelled"), job(3, "skipped")];
  expect(onlyLackedRunners(jobs, new Map([[2, [NONE, "Due to capacity constraints, jobs may queue."]]]))).toBe(true);
  // A test that failed beside it, and a run a newer push cancelled.
  expect(onlyLackedRunners([...jobs, job(4, "failure")], new Map([[2, [NONE]], [4, ["Process completed with exit code 1."]]]))).toBe(false);
  expect(onlyLackedRunners(jobs, new Map([[2, ["Canceling since a higher priority waiting request exists"]]]))).toBe(false);
  expect(onlyLackedRunners([job(1, "success")], new Map())).toBe(false);
});

test("only main's caches that a newer one of the same job replaced are deleted", () => {
  const cache = (id: number, key: string, day: number, ref = "refs/heads/main"): Cache =>
    ({ id, key, ref, created_at: `2026-12-${day}T00:00:00Z`, size_in_bytes: 1 });
  const caches = [
    cache(1, "v1-rust-windows-x64-Windows_NT-x64-40524fec-9a7fa4fe", 21),
    cache(2, "v1-rust-windows-x64-Windows_NT-x64-40524fec-0b4e7c46", 20),
    // Another job's cache, whose name starts alike.
    cache(3, "v1-rust-windows-x64-native-full-Windows_NT-x64-40524fec-0f6ba16c", 19),
    cache(4, `bun-Linux-${"a".repeat(64)}`, 10),
    cache(5, `bun-Linux-${"b".repeat(64)}`, 11),
    cache(6, "bun-ujRaukayypsULA1b/JYn6tHF+5A=", 1),
    cache(7, "v1-rust-windows-x64-Windows_NT-x64-40524fec-11111111", 1, "refs/pull/9/merge"),
  ];
  expect(replacedCaches(caches).map(({ id }) => id)).toEqual([2, 4]);
});
