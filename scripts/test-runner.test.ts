import { describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { DEFAULT_TIMEOUT_MS, OPT_IN_TAGS, SCENARIOS, SLOW_TIMEOUT_MS, timeoutFor, type Scenario } from "./test-registry";
import { acquireLock, allTags, classify, formatDuration, formatTable, parseArgs, planSetup, scenarioArgv, selectScenarios, tail } from "./test-runner";

const root = resolve(import.meta.dir, "..");
const windows = { platform: "win32", background: true };
const linux = { platform: "linux", background: true };
const names = (scenarios: Scenario[]) => scenarios.map(scenario => scenario.name);

function scenario(name: string, tags: string[], extra: Partial<Scenario> = {}): Scenario {
  return { name, command: ["bun", `scripts/${name}.ts`], tags, needsNative: false, needsExamples: false, ...extra };
}

const fixture = [
  scenario("a", ["window"], { needsNative: true }),
  scenario("b", ["glass", "window"], { platforms: ["win32"] }),
  scenario("c", ["video"], { needsExamples: true, setup: ["build:wasm"] }),
  scenario("d", ["android"]),
  scenario("e", ["manual", "window"]),
  scenario("f", ["accessibility"], { foreground: true, setup: ["build:wasm"] }),
];

describe("registry", () => {
  test("names are unique and every scenario has a command and tags", () => {
    expect(new Set(names(SCENARIOS)).size).toBe(SCENARIOS.length);
    for (const item of SCENARIOS) {
      expect(item.command.length).toBeGreaterThan(0);
      expect(item.tags.length).toBeGreaterThan(0);
    }
  });

  test("every script file exists", () => {
    for (const item of SCENARIOS) {
      const file = item.command.find(part => /\.(tsx?|ps1|sh)$/.test(part));
      expect(file, item.name).toBeDefined();
      expect(existsSync(resolve(root, file!)), file).toBe(true);
    }
  });

  test("package scripts it names exist and run the same file", () => {
    const scripts: Record<string, string> = JSON.parse(readFileSync(resolve(root, "package.json"), "utf8")).scripts;
    for (const item of SCENARIOS.filter(entry => entry.script)) {
      const body = scripts[item.script!];
      expect(body, item.script).toBeDefined();
      const file = item.command.find(part => part.startsWith("scripts/") || part.startsWith("plugins/"))!;
      expect(body).toContain(file);
      if (body!.includes("build:native")) expect(item.needsNative, item.name).toBe(true);
      if (body!.includes("setup:examples")) expect(item.needsExamples, item.name).toBe(true);
      for (const step of item.setup ?? []) expect(body).toContain(step);
    }
  });

  test("every smoke:* package script is covered", () => {
    const scripts: Record<string, string> = JSON.parse(readFileSync(resolve(root, "package.json"), "utf8")).scripts;
    const covered = new Set(SCENARIOS.map(entry => entry.script));
    const missing = Object.keys(scripts).filter(name => /^smoke(:|$)/.test(name) && !covered.has(name));
    expect(missing).toEqual([]);
  });

  test("scenarios driving the real keyboard or mouse stay out of background runs", () => {
    for (const item of SCENARIOS.filter(entry => entry.tags.includes("os-input"))) expect(item.foreground, item.name).toBe(true);
    expect(names(selectScenarios(SCENARIOS, { tags: ["os-input"], only: [] }, windows).selected)).toEqual([]);
    const onScreen = names(selectScenarios(SCENARIOS, { tags: ["os-input"], only: [] }, { platform: "win32", background: false }).selected);
    expect(onScreen).toEqual(expect.arrayContaining(["menu-bar", "file-drop", "svelte-input", "accessibility"]));
  });

  test("windows-only scenarios carry the tag", () => {
    for (const item of SCENARIOS.filter(entry => entry.platforms?.join() === "win32")) expect(item.tags, item.name).toContain("windows-only");
  });
});

describe("parseArgs", () => {
  test("reads every flag, comma lists and repeated flags", () => {
    expect(parseArgs(["--tag", "window,glass", "--tag=video", "--only", "a", "--list", "--skip-build", "--bail", "--json", "out.json"])).toEqual({
      tags: ["window", "glass", "video"], only: ["a"], list: true, skipBuild: true, bail: true, json: "out.json",
    });
  });

  test("rejects unknown flags and missing values", () => {
    expect(() => parseArgs(["--nope"])).toThrow("Unknown argument");
    expect(() => parseArgs(["--tag"])).toThrow("--tag needs a value");
    expect(() => parseArgs(["--json", "--bail"])).toThrow("--json needs a path");
    expect(() => parseArgs(["--timeout", "soon"])).toThrow("--timeout needs a number");
    expect(parseArgs(["--timeout", "90"]).timeoutSec).toBe(90);
  });
});

describe("selectScenarios", () => {
  test("no filter: everything but opt-in tags, host filters reported as skipped", () => {
    const { selected, skipped } = selectScenarios(fixture, { tags: [], only: [] }, linux);
    expect(names(selected)).toEqual(["a", "c"]);
    expect(skipped.map(item => item.scenario.name)).toEqual(["b", "f"]);
    expect(skipped[0]!.reason).toContain("win32");
    expect(skipped[1]!.reason).toContain("TARVE_BACKGROUND=0");
  });

  test("tags match any of the requested tags and keep opt-in scenarios out", () => {
    expect(names(selectScenarios(fixture, { tags: ["window"], only: [] }, windows).selected)).toEqual(["a", "b"]);
    expect(names(selectScenarios(fixture, { tags: ["glass", "video"], only: [] }, windows).selected)).toEqual(["b", "c"]);
  });

  test("an opt-in tag asked for by name selects its scenarios", () => {
    expect(names(selectScenarios(fixture, { tags: ["android"], only: [] }, windows).selected)).toEqual(["d"]);
    expect(names(selectScenarios(fixture, { tags: ["manual", "window"], only: [] }, windows).selected)).toEqual(["a", "b", "e"]);
  });

  test("--only picks names regardless of tags, opt-in included", () => {
    expect(names(selectScenarios(fixture, { tags: ["video"], only: ["e", "a"] }, windows).selected)).toEqual(["a", "e"]);
  });

  test("foreground scenarios run when windows are not in the background", () => {
    expect(names(selectScenarios(fixture, { tags: [], only: ["f"] }, { platform: "win32", background: false }).selected)).toEqual(["f"]);
  });

  test("unknown names and tags are errors", () => {
    expect(() => selectScenarios(fixture, { tags: [], only: ["zz"] }, windows)).toThrow("Unknown scenario(s): zz");
    expect(() => selectScenarios(fixture, { tags: ["wndow"], only: [] }, windows)).toThrow("Unknown tag(s): wndow");
  });

  test("the real registry: --tag window on Windows needs native and no examples", () => {
    const { selected, skipped } = selectScenarios(SCENARIOS, { tags: ["window"], only: [] }, windows);
    expect(names(selected)).toContain("windows");
    expect(names(selected)).toContain("window-state");
    expect(skipped.map(item => item.scenario.name)).toContain("menu-bar");
    expect(selected.every(item => !item.tags.some(tag => (OPT_IN_TAGS as readonly string[]).includes(tag)))).toBe(true);
    expect(planSetup(selected, false)).toEqual(["build:native"]);
    const onLinux = names(selectScenarios(SCENARIOS, { tags: ["window"], only: [] }, linux).selected);
    expect(onLinux).not.toContain("menu-bar");
  });

  test("allTags lists the opt-in tags too", () => {
    expect(allTags()).toEqual(expect.arrayContaining(["window", "glass", "video", "text", "runtime", "mcp", "tray", "android", "windows-only", "slow", "manual"]));
  });
});

describe("timeouts", () => {
  test("slow scenarios get the long timeout, an explicit one wins", () => {
    expect(timeoutFor(scenario("x", ["window"]))).toBe(DEFAULT_TIMEOUT_MS);
    expect(timeoutFor(scenario("x", ["slow"]))).toBe(SLOW_TIMEOUT_MS);
    expect(timeoutFor(scenario("x", ["slow"], { timeoutMs: 5 }))).toBe(5);
  });
});

describe("running", () => {
  test("Bun scenarios get the exit-on-error preload; package scripts and other programs do not", () => {
    expect(scenarioArgv(["bun", "scripts/a.ts", "--x"], "B", "P")).toEqual(["B", "--preload", "P", "scripts/a.ts", "--x"]);
    expect(scenarioArgv(["bun", "run", "build:native"], "B", "P")).toEqual(["B", "run", "build:native"]);
    expect(scenarioArgv(["bash", "x.sh"], "B", "P")).toEqual(["bash", "x.sh"]);
    expect(existsSync(resolve(root, "scripts/test-runner-preload.ts"))).toBe(true);
  });

  test("a known failure does not fail the run; passing again is flagged", () => {
    const known = scenario("k", ["window"], { knownFailure: "why" });
    expect(classify(known, { exitCode: 1, timedOut: false })).toEqual({ status: "known-fail", reason: "failed as known: why" });
    expect(classify(known, { exitCode: null, timedOut: true }).status).toBe("known-fail");
    expect(classify(known, { exitCode: 0, timedOut: false }).reason).toContain("drop knownFailure");
    expect(classify(fixture[0]!, { exitCode: 3, timedOut: false })).toEqual({ status: "fail" });
    expect(classify(fixture[0]!, { exitCode: null, timedOut: true })).toEqual({ status: "timeout" });
  });
});

describe("planSetup", () => {
  test("native once, examples once, extra steps deduplicated in order", () => {
    expect(planSetup(fixture, false)).toEqual(["build:native", "setup:examples", "build:wasm"]);
    expect(planSetup(fixture, true)).toEqual(["setup:examples", "build:wasm"]);
    expect(planSetup([fixture[3]!], false)).toEqual([]);
  });
});

describe("acquireLock", () => {
  test("one runner at a time; a dead runner's lock is taken over", () => {
    const path = resolve(mkdtempSync(resolve(tmpdir(), "tarve-runner-lock-")), "test-runner.lock");
    writeFileSync(path, String(process.ppid));
    expect(() => acquireLock(path)).toThrow(`Another test runner (pid ${process.ppid})`);
    writeFileSync(path, "99999999");
    const release = acquireLock(path);
    expect(readFileSync(path, "utf8")).toBe(String(process.pid));
    release();
    expect(existsSync(path)).toBe(false);
  });
});

describe("formatting", () => {
  test("tail keeps the last non-empty lines", () => {
    expect(tail("a\r\nb\nc\n\n", 2)).toBe("b\nc");
  });

  test("table columns line up", () => {
    expect(formatTable([["name", "x"], ["long-name", "1"]])).toBe("name       x\n---------  -\nlong-name  1");
  });

  test("durations", () => {
    expect(formatDuration(1234)).toBe("1.2s");
    expect(formatDuration(125_000)).toBe("2m05s");
  });
});
