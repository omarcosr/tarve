import { describe, expect, test } from "bun:test";
import { backoff, BackgroundTasksUnsupportedError, launchArgument, newGeneration, parseLaunch, platformOf, publicTask, readStored, taskFor, type BackgroundTaskRequest, type Platform } from "./spec";

const NOW = 1_700_000_000_000;
const none = { network: false, charging: false, idle: false };
const task = (request: BackgroundTaskRequest, platform: Platform) => taskFor(request, platform, NOW, "g1");

describe("taskFor", () => {
  test("a one-off task is due its delay from now; a periodic one keeps its interval", () => {
    expect(task({ id: "sync", handler: "pull", delayMs: 5000 }, "win32")).toEqual({ id: "sync", handler: "pull", runAt: NOW + 5000, constraints: none, budgetMs: 60_000, retries: 0, generation: "g1" });
    expect(task({ id: "now", handler: "pull" }, "linux").runAt).toBe(NOW);
    expect(task({ id: "hourly", handler: "pull", intervalMs: 3_600_000, constraints: { network: true, charging: true }, budgetMs: 30_000 }, "android"))
      .toEqual({ id: "hourly", handler: "pull", intervalMs: 3_600_000, constraints: { network: true, charging: true, idle: false }, budgetMs: 30_000, retries: 0, generation: "g1" });
  });

  test("intervals below the platform's floor are refused, not stretched", () => {
    expect(() => task({ id: "a", handler: "h", intervalMs: 14 * 60_000 }, "android")).toThrow("at least 900000 on android");
    expect(task({ id: "a", handler: "h", intervalMs: 60_000 }, "win32").intervalMs).toBe(60_000);
    expect(() => task({ id: "a", handler: "h", intervalMs: 59_999 }, "linux")).toThrow("at least 60000 on linux");
  });

  test("intervals past Task Scheduler's longest repetition, 31 days, are refused on Windows", () => {
    const days = (count: number) => count * 24 * 60 * 60_000;
    expect(task({ id: "a", handler: "h", intervalMs: days(31) }, "win32").intervalMs).toBe(days(31));
    expect(() => task({ id: "a", handler: "h", intervalMs: days(31) + 1 }, "win32")).toThrow(TypeError);
    expect(() => task({ id: "a", handler: "h", intervalMs: days(31) + 1 }, "win32")).toThrow("at most 2678400000 (31 days");
    expect(task({ id: "a", handler: "h", intervalMs: days(60) }, "linux").intervalMs).toBe(days(60));
  });

  test("malformed requests name what is wrong", () => {
    expect(() => task({ id: "a b", handler: "h" }, "win32")).toThrow("id must be");
    expect(() => task({ id: "a", handler: "../h" }, "win32")).toThrow("handler must be");
    expect(() => task({ id: "a", handler: "h", delayMs: 1, intervalMs: 60_000 }, "win32")).toThrow("not both");
    expect(() => task({ id: "a", handler: "h", delayMs: -1 }, "win32")).toThrow("delayMs");
    expect(() => task({ id: "a", handler: "h", budgetMs: 600_001 }, "win32")).toThrow("budgetMs");
    expect(() => task({ id: "a", handler: "h", constraints: { wifi: true } as never }, "win32")).toThrow("unknown constraint wifi");
  });

  test("the idle constraint is refused on Linux, kept elsewhere", () => {
    expect(() => task({ id: "a", handler: "h", constraints: { idle: true } }, "linux")).toThrow(BackgroundTasksUnsupportedError);
    expect(task({ id: "a", handler: "h", constraints: { idle: true } }, "win32").constraints.idle).toBe(true);
  });
});

test("each registration has a generation of its own, which listing leaves out", () => {
  expect(newGeneration()).not.toBe(newGeneration());
  const registered = { ...task({ id: "a", handler: "h", delayMs: 1 }, "win32"), retryAt: NOW };
  expect(publicTask(registered)).toEqual({ id: "a", handler: "h", runAt: NOW + 1, constraints: none, budgetMs: 60_000, retries: 0 });
});

test("macOS answers unsupported", () => {
  expect(() => platformOf("darwin")).toThrow(BackgroundTasksUnsupportedError);
  expect(platformOf("android")).toBe("android");
});

test("the launch argument carries the run and reads back", () => {
  const launch = { id: "sync-1", handler: "pull_all", attempt: 3, budgetMs: 45_000, app: "Notes.0a1b2c3d" };
  expect(parseLaunch(["/usr/bin/notes", launchArgument(launch)])).toEqual(launch);
  const android = { id: "x", handler: "h", attempt: 1, budgetMs: 1000 };
  expect(parseLaunch(["app", "app.js", launchArgument(android)])).toEqual(android);
  expect(parseLaunch(["app", "--other"])).toBeUndefined();
  expect(() => parseLaunch(["--tarve-background-task=id=x&handler=h&attempt=0&budget=1"])).toThrow("Malformed");
});

test("retries back off from 30 s, doubling up to 5 hours", () => {
  expect([1, 2, 3, 4].map(backoff)).toEqual([30_000, 60_000, 120_000, 240_000]);
  expect(backoff(30)).toBe(5 * 60 * 60_000);
});

test("stored records that are not this plugin's read as nothing", () => {
  const stored = task({ id: "a", handler: "h", delayMs: 1 }, "win32");
  expect(readStored(JSON.stringify(stored))).toEqual(stored);
  expect(readStored("not json")).toBeUndefined();
  expect(readStored(JSON.stringify({ ...stored, intervalMs: 60_000 }))).toBeUndefined();
  expect(readStored(JSON.stringify({ ...stored, constraints: { network: "yes" } }))).toBeUndefined();
  expect(readStored(JSON.stringify({ ...stored, generation: undefined }))).toBeUndefined();
});
