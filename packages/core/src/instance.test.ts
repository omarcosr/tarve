import { afterAll, describe, expect, mock, test } from "bun:test";
import type { Subprocess } from "bun";
import * as fs from "node:fs";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, watch, writeFileSync } from "node:fs";
import * as net from "node:net";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { createApp } from "./app";
import type { NativeBridge } from "./bridge";
import { nativePath } from "./bridge/runtime";
import { Text, Window } from "./components";
import { desktopQuote, instanceAddress, answeredPid, quote, requestSingleInstance, urlsOf, type InstanceLaunch } from "./instance";
import { jsx } from "./jsx-runtime";
import type { NativeEvent } from "./protocol";

const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const node = Bun.which("node");
const nodeVersion = node ? Bun.spawnSync([node, "--version"]).stdout.toString().trim() : "";
const hasNodeFfi = /^v(?:2[7-9]|[3-9]\d)\.|^v26\.(?:1\d|[2-9]\d)\./.test(nodeVersion);
const txiki = process.env.TARVE_TXIKI ?? Bun.which("tjs");
const cli = resolve(import.meta.dirname, "../cli.ts");
const work = resolve(import.meta.dirname, "../../../work");
const directories: string[] = [];
afterAll(() => { for (const directory of directories) rmSync(directory, { recursive: true, force: true }); });

/**
 * A first instance held until exit whose app (hidden, CPU renderer) closes, then exits once its
 * directory holds `exit`; with TARVE_TEST_LAUNCH it only asks and exits. Each notes in `instance.log`.
 * The entry itself waits for `exit`: on macOS a txiki.js app's process ends once its entry finished
 * and no app holds it (src/main-thread.ts), with a timer still pending.
 */
const HELD_APP = `import { existsSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createApp, requestSingleInstance, Text, Window } from "${import.meta.dirname.replaceAll("\\", "/")}/index.ts";
import { jsx } from "${import.meta.dirname.replaceAll("\\", "/")}/jsx-runtime.ts";
const lines: string[] = [];
const note = (line: string) => { lines.push(line); writeFileSync(join(process.cwd(), "instance.log"), lines.join("\\n")); };
note("asking");
const instance = await requestSingleInstance({ id: process.env.TARVE_TEST_INSTANCE_ID, holdUntilExit: true });
note("primary " + instance.primary);
if (process.env.TARVE_TEST_LAUNCH) process.exit(0);
instance.onSecondInstance(() => note("handed"));
const app = createApp(() => jsx(Window, { width: 240, height: 120, children: jsx(Text, { children: "held" }) }), { headless: true, renderer: "cpu" });
await app.ready;
app.close();
await app.closed;
note("closed");
await new Promise<void>(resolve => setInterval(() => { if (existsSync(join(process.cwd(), "exit"))) resolve(); }, 20));
process.exit(0);
`;

function readLog(directory: string): string[] {
  const file = join(directory, "instance.log");
  return existsSync(file) ? readFileSync(file, "utf8").split("\n").filter(Boolean) : [];
}

/** Settles once `directory`'s log holds `line`; fails when `child` exits first or after 30 s. */
function logged(directory: string, line: string, child: Subprocess): Promise<void> {
  return new Promise((resolveLogged, reject) => {
    let done = false;
    const watcher = watch(directory, () => check());
    const timer = setTimeout(() => finish(new Error(`no "${line}" after 30 s: ${JSON.stringify(readLog(directory))}`)), 30_000);
    void child.exited.then(() => check());
    function finish(error?: Error) {
      if (done) return;
      done = true;
      watcher.close();
      clearTimeout(timer);
      if (error) reject(error); else resolveLogged();
    }
    function check() {
      if (readLog(directory).includes(line)) finish();
      else if (child.exitCode !== null) finish(new Error(`exited before "${line}": ${JSON.stringify(readLog(directory))}`));
    }
    check();
  });
}

describe("single instance", () => {
  test("links are picked out of the arguments, not paths or drives", () => {
    const args = ["--flag", "C:\\notes.txt", "file:///tmp/a", "myapp://open/1", "https://example.com", "other://x"];
    expect(urlsOf(args, ["myapp"])).toEqual(["myapp://open/1"]);
    expect(urlsOf(args)).toEqual(["myapp://open/1", "https://example.com", "other://x"]);
  });

  test("launch commands are quoted for the Windows command line and desktop entries", () => {
    expect(quote("C:\\Program Files\\app.exe")).toBe('"C:\\Program Files\\app.exe"');
    expect(quote('say "hi"')).toBe('"say \\"hi\\""');
    expect(quote("C:\\dir\\")).toBe('"C:\\dir\\\\"');
    // The desktop entry spec: `$` inside quotes is `\$` for Exec, `\\$` in the key file.
    expect(desktopQuote('/opt/my app/$x "y" 100%')).toBe('"/opt/my app/\\\\$x \\\\"y\\\\" 100%%"');
    // A line break stays on the key file's line, as its `\n`/`\r` escapes.
    expect(desktopQuote("a\nb\r\nc")).toBe('"a\\nb\\r\\nc"');
  });

  test("a first instance's answer gives its pid only when it is one", () => {
    expect(answeredPid(`${process.pid}`)).toBe(process.pid);
    expect(answeredPid("")).toBeUndefined();
    expect(answeredPid("0")).toBeUndefined();
    expect(answeredPid("-4")).toBeUndefined();
    expect(answeredPid("garbage")).toBeUndefined();
    expect(answeredPid("1.5")).toBeUndefined();
  });

  test("the address is per app and stable", () => {
    expect(instanceAddress("a")).toBe(instanceAddress("a"));
    expect(instanceAddress("a")).not.toBe(instanceAddress("b"));
  });

  test("a second request hands its launch to the first", async () => {
    const id = `tarve-test-${process.pid}-${Math.random()}`;
    const first = await requestSingleInstance({ id, schemes: ["myapp"] });
    expect(first.primary).toBe(true);
    const handed = new Promise(resolve => first.onSecondInstance(resolve));
    const second = await requestSingleInstance({ id, schemes: ["myapp"] });
    expect(second.primary).toBe(false);
    expect(await handed).toMatchObject({ args: second.launch.args, cwd: process.cwd() });
    first.release();
    const after = await requestSingleInstance({ id });
    expect(after.primary).toBe(true);
    after.release();
  });

  test.skipIf(process.platform === "win32")("a first instance's release leaves the socket of a launch that took its place", async () => {
    const id = `tarve-test-${process.pid}-${Math.random()}`;
    const first = await requestSingleInstance({ id });
    expect(first.primary).toBe(true);
    // What a launch the first instance did not answer in time does: it removes the socket and listens itself.
    rmSync(instanceAddress(id));
    const second = await requestSingleInstance({ id });
    expect(second.primary).toBe(true);
    first.release();
    const later = await requestSingleInstance({ id });
    expect(later.primary).toBe(false);
    second.release();
  });

  test.skipIf(process.platform === "win32" || !hasNative)("two launches that find a crashed instance's socket: the later one leaves the socket of the one that took its place", async () => {
    const id = `tarve-test-${process.pid}-${Math.random()}`;
    const address = instanceAddress(id);
    // A socket nobody listens on any more, as a killed first instance leaves it.
    const crashed = createServer();
    await new Promise<void>(done => crashed.listen(`${address}.crashed`, done));
    fs.linkSync(`${address}.crashed`, address);
    await new Promise(done => crashed.close(done));
    mkdirSync(work, { recursive: true });
    const directory = mkdtempSync(join(work, "instance-"));
    directories.push(directory);
    const taken = join(directory, "taken");
    const app = join(directory, "app.ts");
    writeFileSync(app, `import { writeFileSync } from "node:fs";
import { requestSingleInstance } from "${import.meta.dirname}/instance.ts";
const { primary } = await requestSingleInstance({ id: ${JSON.stringify(id)} });
writeFileSync(${JSON.stringify(taken)}, String(primary));
`);
    const real = { ...net };
    let other: Subprocess | undefined;
    // This launch finds nobody at the socket in the way: the other one takes its place before it goes on.
    mock.module("node:net", () => ({
      ...real,
      connect(...args: Parameters<typeof net.connect>) {
        const socket = real.connect(...args);
        socket.prependOnceListener("error", () => {
          if (other) return;
          other = Bun.spawn([process.execPath, app], { env: { ...process.env, TARVE_NATIVE: nativePath() }, stdio: ["ignore", "inherit", "inherit"] });
          for (const deadline = Date.now() + 20_000; !existsSync(taken) && Date.now() < deadline;) Bun.sleepSync(5);
        });
        return socket;
      },
    }));
    try {
      const later = await requestSingleInstance({ id });
      later.release();
      expect({ other: readFileSync(taken, "utf8"), later: later.primary }).toEqual({ other: "true", later: false });
    } finally {
      mock.module("node:net", () => real);
      other?.kill();
      await other?.exited;
      rmSync(address, { force: true });
    }
  }, 40_000);

  test.skipIf(process.platform === "win32")("where the file system makes no hard link, the first instance still takes later launches", async () => {
    const real = { ...fs };
    mock.module("node:fs", () => ({ ...real, linkSync: () => { throw Object.assign(new Error("EPERM: operation not permitted, link"), { code: "EPERM" }); } }));
    try {
      const id = `tarve-test-${process.pid}-${Math.random()}`;
      const first = await requestSingleInstance({ id });
      expect(first.primary).toBe(true);
      const second = await requestSingleInstance({ id });
      expect(second.primary).toBe(false);
      first.release();
      const after = await requestSingleInstance({ id });
      expect(after.primary).toBe(true);
      after.release();
    } finally {
      mock.module("node:fs", () => real);
    }
  });

  test("held until exit, a closed app's first instance neither takes a later launch nor lets it become first until released", async () => {
    const id = `tarve-test-${process.pid}-${Math.random()}`;
    const first = await requestSingleInstance({ id, holdUntilExit: true });
    expect(first.primary).toBe(true);
    const handed: InstanceLaunch[] = [];
    first.onSecondInstance(launch => { handed.push(launch); });
    let native: (event: NativeEvent) => void = () => {};
    const bridge: NativeBridge = { start(_document, onEvent) { native = onEvent; onEvent({ type: "ready" }); }, send() {}, join() {} };
    const app = createApp(() => jsx(Window, { children: jsx(Text, { children: "held" }) }), { bridge });
    await app.ready;
    native({ type: "closed" });
    await app.closed;
    let settled = false;
    const later = requestSingleInstance({ id }).finally(() => { settled = true; });
    // Nothing to wait on for what must not happen: time for several of its tries (two at once, then 50, 100, 200 ms apart).
    await Bun.sleep(500);
    expect({ settled, handed }).toEqual({ settled: false, handed: [] });
    first.release();
    const after = await later;
    expect(after.primary).toBe(true);
    after.release();
    expect(handed).toEqual([]);
  });

  for (const [runtime, skip, command] of [
    // On macOS an app starts through tarve run, which gives its window the main thread (src/main-thread.ts).
    ["Bun", !hasNative, async (app: string) => process.platform === "darwin" ? [process.execPath, cli, "run", app] : [process.execPath, app]],
    ["Node.js", !hasNative || !hasNodeFfi, async (app: string) => [process.execPath, cli, "run", app, "--runtime", "node"]],
    // The bundle `tarve build --runtime txiki` compiles (TARVE_TXIKI_DEBUG keeps it), run by tjs.
    ["txiki.js", !hasNative || !txiki, async (app: string) => {
      const { buildTxiki } = await import("../txiki-build");
      const bundle = app.replace(/\.ts$/, ".js");
      process.env.TARVE_TXIKI_DEBUG = bundle;
      try {
        await buildTxiki({ entrypoint: app, outfile: app.replace(/\.ts$/, process.platform === "win32" ? ".exe" : ""), nativeLibrary: nativePath() });
      } finally {
        delete process.env.TARVE_TXIKI_DEBUG;
      }
      return [txiki!, "run", bundle];
    }],
  ] as const) {
    test.skipIf(skip)(`${runtime}: held until exit, a closed app's first instance makes a later launch wait for its process to end`, async () => {
      mkdirSync(work, { recursive: true });
      const directory = mkdtempSync(join(work, "instance-"));
      directories.push(directory);
      const app = join(directory, "app.ts");
      writeFileSync(app, HELD_APP);
      const argv = await command(app);
      const env = { ...process.env, TARVE_TEST_INSTANCE_ID: `tarve-test-${process.pid}-${Math.random()}`, TARVE_NATIVE: nativePath() };
      const [firstDirectory, laterDirectory] = [join(directory, "first"), join(directory, "later")];
      mkdirSync(firstDirectory);
      mkdirSync(laterDirectory);
      const first = Bun.spawn([...argv], { cwd: firstDirectory, env, stdio: ["ignore", "inherit", "inherit"] });
      let later: Subprocess | undefined;
      try {
        await logged(firstDirectory, "closed", first);
        later = Bun.spawn([...argv], { cwd: laterDirectory, env: { ...env, TARVE_TEST_LAUNCH: "1" }, stdio: ["ignore", "inherit", "inherit"] });
        await logged(laterDirectory, "asking", later);
        // Nothing to wait on for what must not happen: time for several of its tries (two at once, then 50 to 400 ms apart).
        await Bun.sleep(1000);
        expect(readLog(laterDirectory)).toEqual(["asking"]);
        writeFileSync(join(firstDirectory, "exit"), "");
        expect(await first.exited).toBe(0);
        expect(await later.exited).toBe(0);
        expect({ first: readLog(firstDirectory), later: readLog(laterDirectory) }).toEqual({ first: ["asking", "primary true", "closed"], later: ["asking", "primary true"] });
      } finally {
        first.kill();
        later?.kill();
      }
    }, 120_000);
  }
});
