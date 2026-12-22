/**
 * The @tarve/update-ui scenarios every runtime runs: Bun and Node.js through scenarios.test.ts
 * (node:test), txiki.js through txiki.ts. They use the package's API, the fakes in fakes.ts and
 * plain thrown errors, so no runner's `expect` is needed (txiki.js has none). Time moves only by
 * the ManualClock and waits are on the updater's own state changes.
 */
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TestRenderer, Window, createApp, type AppHandle } from "@tarve/core";
import { jsx } from "@tarve/core/jsx-runtime";
import { HeadlessBridge, loadHeadlessRuntime } from "@tarve/headless";
import { DAY, HOUR, UpdateSettings, createUpdater, type Updater, type UpdaterOptions, type UpdaterState } from "../src/index";
import { FakeUpdateServer, ManualClock, fakeApp, fakeExecutable, until, type FakeApp } from "./fakes";

export interface Scenario {
  name: string;
  run(): Promise<void>;
}

function equal(actual: unknown, expected: unknown, what: string): void {
  const a = JSON.stringify(actual), e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}: expected ${e}, got ${a}`);
}

function ok(value: unknown, what: string): void {
  if (!value) throw new Error(what);
}

const STARTUP = 1_000;
const EXE = process.platform === "win32" ? "App.exe" : "App";

interface Setup {
  dir: string;
  server: FakeUpdateServer;
  clock: ManualClock;
  app: FakeApp;
  updater: Updater;
  executable: string;
  settingsFile: string;
  download: string;
  /** An updater for the next launch of the app: same settings file and executable, its own fake app. */
  relaunched(currentVersion: string): { app: FakeApp; updater: Updater; clock: ManualClock };
  stored(): Record<string, unknown>;
}

async function withSetup(body: (setup: Setup) => Promise<void>, options: Partial<UpdaterOptions> = {}, settings?: object): Promise<void> {
  await loadHeadlessRuntime();
  const dir = mkdtempSync(join(tmpdir(), "tarve-update-ui-"));
  const server = await FakeUpdateServer.create();
  const clock = new ManualClock();
  const executable = join(dir, EXE);
  writeFileSync(executable, fakeExecutable(4_096, 1));
  const settingsFile = join(dir, "update-ui.json");
  if (settings) writeFileSync(settingsFile, JSON.stringify(settings));
  const download = join(dir, "update.download");
  const make = (currentVersion: string) => createUpdater({
    url: server.url, publicKey: server.publicKey, currentVersion, appName: "Demo", fetch: server.fetch, clock, settingsFile,
    executable, rollback: false, startupDelay: STARTUP, download: { path: download }, ...options,
  });
  const apps: FakeApp[] = [];
  const detach: (() => void)[] = [];
  const launch = (currentVersion: string) => {
    const app = fakeApp();
    const updater = make(currentVersion);
    detach.push(updater.attach(app));
    apps.push(app);
    return { app, updater, clock };
  };
  const first = launch("1.0.0");
  try {
    await body({
      dir, server, clock, app: first.app, updater: first.updater, executable, settingsFile, download,
      relaunched: launch,
      stored: () => JSON.parse(readFileSync(settingsFile, "utf8")) as Record<string, unknown>,
    });
  } finally {
    for (const undo of detach) undo();
    for (const app of apps) for (const window of app.windows) window.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

/** The first frame, then the startup delay: the updater reads its settings and schedules. */
async function start(setup: { app: FakeApp; clock: ManualClock }): Promise<void> {
  setup.app.firstFrame();
  await setup.app.ready;
  setup.clock.advance(STARTUP);
}

/** The update window the updater opened last, once it rendered. */
async function windowOf(app: FakeApp, count = app.windows.length): Promise<TestRenderer> {
  equal(app.windows.length, count, "update windows opened");
  const window = app.windows[count - 1]!;
  await window.ready;
  return new TestRenderer(window);
}

const phase = (name: UpdaterState["phase"]) => (state: UpdaterState) => state.phase === name;
const read = (path: string) => new Uint8Array(readFileSync(path));
const same = (a: Uint8Array, b: Uint8Array) => a.length === b.length && a.every((byte, index) => byte === b[index]);

export const scenarios: Scenario[] = [
  {
    name: "nothing runs before the first frame; the first check comes startupDelay after it",
    run: () => withSetup(async ({ server, clock, app, updater, settingsFile }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      clock.advance(30 * DAY);
      equal(server.requests, [], "requests before the first frame");
      equal(clock.pending(), [], "timers before the first frame");
      equal(existsSync(settingsFile), false, "settings written before the first frame");
      app.firstFrame();
      await app.ready;
      equal(clock.pending(), [STARTUP], "the startup step waits startupDelay after the first frame");
      clock.advance(STARTUP - 1);
      equal(server.requests, [], "requests before startupDelay passed");
      clock.advance(1);
      await until(updater, phase("available"), "the scheduled check to offer 1.0.1");
      equal(server.requests, ["latest.json"], "the first scheduled check");
      equal(app.windows.length, 1, "the update window opens for the new version");
    }),
  },
  {
    name: "automatic checks follow the persisted switch and interval",
    run: () => withSetup(async ({ server, clock, app, updater, stored, relaunched }) => {
      await server.publish({ version: "1.0.0", executable: fakeExecutable(4_096, 1) });
      await start({ app, clock });
      clock.advance(30 * DAY);
      equal(server.requests, [], "no check while automatic checks are off");
      equal(updater.settings.automaticChecks, false, "the persisted switch");

      updater.setAutomaticChecks(true);
      clock.advance(0);
      await until(updater, phase("idle"), "the check that finds no newer version");
      equal(server.requests, ["latest.json"], "a check as soon as they are on");
      equal(app.windows.length, 0, "an automatic check that finds nothing opens no window");
      equal([stored().automaticChecks, stored().lastCheck], [true, clock.now()], "the switch and the check's time are persisted");

      updater.setCheckInterval(HOUR);
      equal(stored().checkInterval, HOUR, "the interval is persisted");
      clock.advance(HOUR - 1);
      equal(server.requests.length, 1, "no check before the interval");
      clock.advance(1);
      await until(updater, phase("idle"), "the next check");
      equal(server.requests.length, 2, "a check once the interval passed");

      const next = relaunched("1.0.0").updater;
      equal([next.settings.automaticChecks, next.settings.checkInterval], [true, HOUR], "the next launch reads the user's settings");
    }, {}, { automaticChecks: false }),
  },
  {
    name: "a new version shows its version, size and notes; Install downloads it; Relaunch Now installs it and the next launch says updated",
    run: () => withSetup(async ({ server, clock, app, updater, executable, stored, relaunched }) => {
      const build = fakeExecutable(120_000, 7);
      const notes = "## Fixes\n\n- Sync is **faster**";
      await server.publish({ version: "1.0.1", executable: build, notes });
      await start({ app, clock });
      await until(updater, phase("available"), "the offer");
      const offer = await windowOf(app, 1);
      await offer.getByText("A new version of Demo is available!").waitFor();
      await offer.getByText("Demo 1.0.1 is now available. You have 1.0.0.").waitFor();
      await offer.getByText("Download size: 120 KB").waitFor();
      const markdown = (await offer.inspect()).nodes.filter(node => node.kind === "markdown");
      equal(markdown.length, 1, "the release notes are rendered as Markdown");

      const progress: number[] = [];
      updater.subscribe(state => { if (state.phase === "downloading") progress.push(state.received); });
      await offer.getById("update-install").click();
      await until(updater, phase("ready"), "the download");
      equal(progress[0], 0, "progress starts at 0");
      equal(progress.at(-1), build.length, "progress ends at the size");
      ok(progress.length >= 4 && progress.every((value, index) => index === 0 || value > progress[index - 1]!), `progress grows in steps: ${progress}`);
      await offer.getByText("Ready to Install").waitFor();

      await offer.getById("update-relaunch").click();
      await until(updater, phase("installing"), "the relaunch");
      await app.relaunched;
      equal(app.cleanupError, undefined, "the install in the relaunch's cleanup");
      ok(same(read(executable), build), "the executable is the new build");
      equal(stored().pending, { from: "1.0.0", to: "1.0.1", notes }, "the install is recorded for the next launch");

      const next = relaunched("1.0.1");
      await start(next);
      equal(next.updater.state, { phase: "updated", version: "1.0.1", from: "1.0.0", notes }, "the next launch's outcome");
      equal(next.updater.launchOutcome, { kind: "updated", version: "1.0.1", from: "1.0.0", notes }, "launchOutcome");
      const updated = await windowOf(next.app, 1);
      await updated.getByText("Demo was updated to 1.0.1").waitFor();
      await updated.getByText("You were running 1.0.0.").waitFor();
      await updated.getById("update-ok").click();
      await until(next.updater, phase("idle"), "OK");

      const again = relaunched("1.0.1");
      await start(again);
      equal(again.updater.launchOutcome, undefined, "a later launch says nothing");
      equal(stored().pending, undefined, "the record is gone");
    }),
  },
  {
    name: "Cancel stops the download and keeps the update offered",
    run: () => withSetup(async ({ server, clock, app, updater, download }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(100_000, 3) });
      const release = server.hold(FakeUpdateServer.fileOf("1.0.1"), 32_768);
      await start({ app, clock });
      await until(updater, phase("available"), "the offer");
      const view = await windowOf(app, 1);
      const downloading = updater.install();
      await until(updater, state => state.phase === "downloading" && state.received > 0, "the first bytes");
      await view.getByText(/^Downloading Demo 1\.0\.1/).waitFor();
      await view.getById("update-cancel").click();
      await until(updater, phase("available"), "the cancel");
      await downloading;
      equal(existsSync(download), false, "the partial download is removed");
      release();
      await view.getById("update-install").waitFor();
      equal(updater.state.phase, "available", "the update is still offered");
    }),
  },
  {
    name: "Install right after Cancel gets the update, though the cancelled download ends later and removes its file",
    run: () => {
      const file = FakeUpdateServer.fileOf("1.0.1");
      let serve: typeof fetch | undefined;
      let endFirst!: () => void;
      const firstEnds = new Promise<void>(resolve => { endFirst = resolve; });
      let first = true;
      // The first download had every byte when Cancel came: its body ends as a whole one does, whatever its signal, once the test says.
      const fetchOf = (async (input: string | URL | Request, init?: RequestInit) => {
        if (!first || !String(input).endsWith(file)) return serve!(input, init);
        first = false;
        const response = await serve!(input, { ...init, signal: undefined });
        const bytes = new Uint8Array(await response.arrayBuffer());
        return new Response(new ReadableStream<Uint8Array>({
          start(controller) { controller.enqueue(bytes); },
          async pull(controller) {
            await firstEnds;
            controller.close();
          },
        }), { headers: response.headers });
      }) as typeof fetch;
      return withSetup(async ({ server, clock, app, updater }) => {
        serve = server.fetch;
        const build = fakeExecutable(100_000, 3);
        await server.publish({ version: "1.0.1", executable: build });
        await start({ app, clock });
        await until(updater, phase("available"), "the offer");
        const cancelled = updater.install();
        await until(updater, state => state.phase === "downloading" && state.received === build.length, "every byte of the first download");
        updater.cancel();
        const second = updater.install();
        // The cancelled download ends at the worst time: once the new one got its file, when it could get it meanwhile.
        if (server.requests.filter(name => name === file).length > 1) await until(updater, phase("ready"), "the new download");
        endFirst();
        await Promise.all([cancelled, second]);
        const state = updater.state;
        ok(state.phase === "ready" && existsSync(state.file) && same(read(state.file), build), `the new download is ready with its file: ${state.phase === "error" ? state.error.message : state.phase}`);
      }, { fetch: fetchOf });
    },
  },
  {
    name: "Cancel stops a check, and the next automatic check comes an interval later",
    run: () => withSetup(async ({ server, clock, app, updater, stored }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      const release = server.hold("latest.json", 0);
      await start({ app, clock });
      equal(updater.state, { phase: "checking", userInitiated: false }, "the first automatic check is under way");
      const checking = updater.checkForUpdates();
      equal(app.windows.length, 1, "Check for Updates shows the check");
      updater.cancel();
      await checking;
      release();
      equal(updater.state.phase, "idle", "Cancel stops the check");
      equal(stored().lastCheck, clock.now(), "the cancelled check counts as a check");
      equal(clock.pending(), [DAY], "the next automatic check is an interval away");
      clock.advance(DAY - 1);
      equal(server.requests, ["latest.json"], "no check before the interval");
      clock.advance(1);
      await until(updater, phase("available"), "the next automatic check");
      equal(server.requests, ["latest.json", "latest.json"], "the next automatic check ran");
    }),
  },
  {
    name: "Check for Updates and an automatic check that overlap make one request and open one window",
    run: () => withSetup(async ({ server, clock, app, updater }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      await start({ app, clock });
      let release = server.hold("latest.json", 0);
      const checking = updater.checkForUpdates();
      clock.advance(DAY);
      equal(server.requests, ["latest.json"], "an automatic check that falls due during Check for Updates waits");
      release();
      await checking;
      equal([updater.state.phase, server.requests.length, app.windows.length], ["available", 1, 1], "one request, one window");
      updater.skipVersion();
      await app.windows[0]!.closed;

      release = server.hold("latest.json", 0);
      clock.advance(DAY);
      equal(updater.state, { phase: "checking", userInitiated: false }, "the next automatic check is under way");
      const joined = [updater.checkForUpdates(), updater.checkForUpdates()];
      equal(updater.state, { phase: "checking", userInitiated: true }, "Check for Updates takes it over");
      release();
      await Promise.all(joined);
      equal([updater.state.phase, server.requests.length, app.windows.length], ["available", 2, 2], "one more request, one more window");
      await (await windowOf(app, 2)).getByText("Demo 1.0.1 is now available. You have 1.0.0.").waitFor();
    }, {}, { lastCheck: Date.UTC(2026, 11, 1) }),
  },
  {
    name: "Check for Updates shows its result after the launch's updated notice came during the check",
    run: () => withSetup(async ({ server, clock, app, updater }) => {
      await server.publish({ version: "1.0.0", executable: fakeExecutable(4_096, 1) });
      const release = server.hold("latest.json", 0);
      app.firstFrame();
      await app.ready;
      const checking = updater.checkForUpdates();
      clock.advance(STARTUP);
      equal(updater.state.phase, "updated", "the launch's notice");
      release();
      await checking;
      equal(updater.state, { phase: "upToDate", version: "1.0.0" }, "the check's result");
      await (await windowOf(app, 1)).getByText("You're up to date!").waitFor();
    }, {}, { pending: { from: "0.9.0", to: "1.0.0" }, lastCheck: Date.UTC(2026, 11, 1) }),
  },
  {
    name: "Skip This Version and Remind Me Later quiet automatic checks of that version, not Check for Updates",
    run: () => withSetup(async ({ server, clock, app, updater, stored }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      await start({ app, clock });
      await until(updater, phase("available"), "the offer of 1.0.1");
      await (await windowOf(app, 1)).getById("update-skip").click();
      await until(updater, phase("idle"), "skip");
      await app.windows[0]!.closed;
      equal(stored().skippedVersion, "1.0.1", "the skipped version is persisted");

      clock.advance(DAY);
      await until(updater, phase("idle"), "the next automatic check");
      equal(server.requests.filter(name => name === "latest.json").length, 2, "the automatic check ran");
      equal(app.windows.length, 1, "an automatic check does not offer a skipped version");

      const item = updater.menuItem();
      equal([item.id, item.label], ["check-for-updates", "Check for Updates…"], "the menu item");
      item.onSelect();
      await until(updater, phase("available"), "Check for Updates offers it all the same");
      equal(app.windows.length, 2, "the window opens for Check for Updates");
      await (await windowOf(app, 2)).getById("update-remind").click();
      await until(updater, phase("idle"), "remind me later");
      equal(stored().remind, { version: "1.0.1", at: clock.now() + 2 * DAY }, "the reminder is persisted");

      await server.publish({ version: "1.0.2", executable: fakeExecutable(8_000, 4) });
      clock.advance(DAY);
      await until(updater, phase("available"), "a newer version than the skipped one");
      equal(app.windows.length, 3, "a newer version is offered");
      await app.windows[2]!.ready;
      app.windows[2]!.close();
      await until(updater, phase("idle"), "closing the offer's window");
      equal((stored().remind as { version: string }).version, "1.0.2", "closing the offer is Remind Me Later");
      clock.advance(DAY);
      await until(updater, state => state.phase === "idle" && server.requests.filter(name => name === "latest.json").length === 5, "the check inside the reminder");
      equal(app.windows.length, 3, "no offer before the reminder");
      clock.advance(DAY);
      await until(updater, phase("available"), "the reminder");
    }, { remindLaterDelay: 2 * DAY }),
  },
  {
    name: "Install on Quit: a quit someone keeps installs nothing; closing the app installs the update",
    run: () => withSetup(async ({ server, clock, app, updater, executable, stored, relaunched }) => {
      const build = fakeExecutable(40_000, 9);
      await server.publish({ version: "1.0.1", executable: build });
      await start({ app, clock });
      await until(updater, phase("available"), "the offer");
      const view = await windowOf(app, 1);
      await view.getById("update-install").click();
      await until(updater, phase("ready"), "the download");
      await view.getById("update-later").waitFor();
      await view.getById("update-later").click();
      await app.windows[0]!.closed;
      ok(!same(read(executable), build), "nothing is installed before the app quits");

      const keep = app.onQuitRequest(request => request.preventDefault());
      equal(app.quit(), false, "a handler keeps the app");
      await Promise.resolve();
      equal(updater.state.phase, "ready", "a kept quit installs nothing");
      ok(!same(read(executable), build), "the executable is unchanged");
      keep();

      app.close();
      await app.closed;
      ok(same(read(executable), build), "closing the app installs the update");
      equal(stored().pending, { from: "1.0.0", to: "1.0.1" }, "the install is recorded");
      const next = relaunched("1.0.1");
      await start(next);
      equal(next.updater.state.phase, "updated", "the next launch says updated");
    }),
  },
  {
    name: "a relaunch that throws or that a quit handler keeps leaves the update ready, and quitting installs it",
    run: () => withSetup(async ({ server, clock, app, updater, executable, stored }) => {
      const build = fakeExecutable(40_000, 12);
      await server.publish({ version: "1.0.1", executable: build });
      await start({ app, clock });
      await until(updater, phase("available"), "the offer");
      await updater.install();
      const view = await windowOf(app, 1);
      await view.getByText("Ready to Install").waitFor();

      const relaunch = app.relaunch;
      app.relaunch = () => { throw new Error("Relaunching is not supported here"); };
      equal(updater.relaunch(), false, "a relaunch that throws");
      const state = updater.state;
      ok(state.phase === "ready" && state.error?.message === "Relaunching is not supported here", `the update stays ready and says why: ${JSON.stringify(state)}`);
      await view.getByText("Relaunching is not supported here").waitFor();
      app.relaunch = relaunch;

      const keep = app.onQuitRequest(request => request.preventDefault());
      equal(updater.relaunch(), false, "a relaunch a quit handler keeps");
      await Promise.resolve();
      equal(updater.state.phase, "ready", "the update stays ready");
      ok(!same(read(executable), build), "nothing is installed");
      keep();

      app.close();
      await app.closed;
      ok(same(read(executable), build), "quitting installs the update");
      equal(stored().pending, { from: "1.0.0", to: "1.0.1" }, "the install is recorded");
    }),
  },
  {
    name: "the app's own relaunch with an update ready starts the new version",
    run: () => withSetup(async ({ server, clock, app, updater, executable, relaunched }) => {
      const build = fakeExecutable(40_000, 11);
      await server.publish({ version: "1.0.1", executable: build });
      await start({ app, clock });
      await until(updater, phase("available"), "the offer");
      await updater.install();
      equal(updater.state.phase, "ready", "downloaded");
      let started: Uint8Array | undefined;
      app.onRestart = () => { started = read(executable); };
      let cleanedUp = false;
      ok(app.relaunch({ cleanup: () => { cleanedUp = true; } }), "the relaunch goes on");
      await app.relaunched;
      ok(cleanedUp, "the app's own cleanup ran");
      ok(started && same(started, build), "the executable was the new build when the program started again");
      const next = relaunched("1.0.1");
      await start(next);
      equal(next.updater.state.phase, "updated", "the new version says updated");
    }),
  },
  {
    name: "the next launch tells a rolled-back update and an install that failed",
    run: () => withSetup(async ({ server, clock, app, updater, executable, stored, relaunched }) => {
      await start({ app, clock });
      equal(updater.state, { phase: "rolledBack", version: "1.0.0", failed: "1.0.1" }, "a launch of the previous version after the update");
      const view = await windowOf(app, 1);
      await view.getByText("Demo 1.0.1 could not start").waitFor();
      await view.getByText("Demo was rolled back to 1.0.0, the version that ran before.").waitFor();
      equal(stored().pending, undefined, "the record is gone");

      // installUpdate refuses while an update of this executable is on trial: the relaunch starts the same version.
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 5) });
      updater.dismiss();
      await updater.checkForUpdates();
      equal(updater.state.phase, "available", "the offer");
      await updater.install();
      equal(updater.state.phase, "ready", "downloaded");
      writeFileSync(`${executable}.update-trial`, "install\n");
      ok(updater.relaunch(), "the relaunch starts");
      await app.relaunched;
      ok(/on trial/.test(String(app.cleanupError)), `the install threw: ${String(app.cleanupError)}`);
      rmSync(`${executable}.update-trial`);
      const next = relaunched("1.0.0");
      await start(next);
      const state = next.updater.state;
      ok(state.phase === "error" && state.stage === "install" && /on trial/.test(state.error.message), `the next launch says the install failed: ${JSON.stringify(state)}`);
      await (await windowOf(next.app, 1)).getByText("The update could not be installed").waitFor();
    }, {}, { pending: { from: "1.0.0", to: "1.0.1" }, lastCheck: Date.UTC(2026, 11, 1) }),
  },
  {
    name: "offline, HTTP errors and bad signatures: shown for Check for Updates, quiet for automatic checks",
    run: () => withSetup(async ({ server, clock, app, updater }) => {
      await start({ app, clock });
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });

      server.fail("latest.json", 500);
      await updater.checkForUpdates();
      equal([updater.state.phase, (updater.state as { offline?: boolean }).offline], ["error", false], "an HTTP error");
      const view = await windowOf(app, 1);
      await view.getByText("Update check failed").waitFor();
      await view.getByText("Update check failed: HTTP 500").waitFor();

      server.fail("latest.json", undefined);
      const stranger = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]) as CryptoKeyPair;
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) }, stranger);
      await view.getById("update-retry").click();
      await until(updater, state => state.phase === "error" && /signature is invalid/.test(state.error.message), "a manifest signed with another key");

      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      server.offline = true;
      await view.getById("update-retry").click();
      await until(updater, state => state.phase === "error" && state.offline, "no network");
      await view.getByText("Can't reach the update server").waitFor();
      await view.getById("update-close").click();
      await until(updater, phase("idle"), "close");

      // Unreachable, the next automatic check comes within the hour, and says nothing when the server is still unreachable.
      const asked = server.requests.length;
      clock.advance(HOUR - 1);
      equal(server.requests.length, asked, "no check before the hour");
      clock.advance(1);
      await until(updater, phase("idle"), "the automatic check");
      equal(server.requests.length, asked + 1, "the automatic check ran");
      equal(app.windows.length, 1, "it opened no window");
      server.offline = false;
      clock.advance(HOUR);
      await until(updater, phase("available"), "the next try");
      equal(app.windows.length, 2, "the offer opens the window");
    }),
  },
  {
    name: "a server that refuses the connection is offline on this runtime's fetch",
    run: () => withSetup(async ({ app, clock, updater }) => {
      await start({ app, clock });
      await updater.checkForUpdates();
      const state = updater.state;
      if (state.phase !== "error" || state.stage !== "check" || !state.offline) throw new Error(`the check is offline: ${JSON.stringify(state)}`);
      ok(/127\.0\.0\.1:1/.test(state.error.message), `the error names the server: ${state.error.message}`);
    }, { url: "http://127.0.0.1:1/latest.json", fetch: undefined }),
  },
  {
    name: "a failed download can be tried again",
    run: () => withSetup(async ({ server, clock, app, updater }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(20_000, 6) });
      server.fail(FakeUpdateServer.fileOf("1.0.1"), 503);
      await start({ app, clock });
      await until(updater, phase("available"), "the offer");
      const view = await windowOf(app, 1);
      await view.getById("update-install").click();
      await until(updater, state => state.phase === "error" && state.stage === "download", "the failed download");
      await view.getByText("The update could not be downloaded").waitFor();
      server.fail(FakeUpdateServer.fileOf("1.0.1"), undefined);
      await view.getById("update-retry").click();
      await until(updater, phase("ready"), "the second download");
    }),
  },
  {
    name: "UpdateSettings shows and persists the switch and the interval",
    run: () => withSetup(async ({ updater, stored }) => {
      const panel: AppHandle = createApp(() => jsx(Window, { width: 480, height: 320, children: jsx(UpdateSettings, { updater }) }), {
        debug: true, bridge: new HeadlessBridge({ width: 480, height: 320 }),
      });
      try {
        await panel.ready;
        const view = new TestRenderer(panel);
        await view.getByText("Last checked: never").waitFor();
        await view.getById("update-settings-automatic").click();
        await until(updater, () => !updater.settings.automaticChecks, "the switch turned off");
        equal(stored().automaticChecks, false, "the switch is persisted");
        await view.getById("update-settings-automatic").click();
        await until(updater, () => updater.settings.automaticChecks, "the switch turned on");
        equal(stored().automaticChecks, true, "on again");
        await view.getById("update-settings-interval").click();
        await view.getByText("Weekly").waitFor();
        await view.getByText("Weekly").click();
        await until(updater, () => updater.settings.checkInterval === 7 * DAY, "the weekly interval");
        equal(stored().checkInterval, 7 * DAY, "the interval is persisted");
      } finally {
        panel.close();
      }
    }),
  },
  {
    name: "UpdateSettings in an app with renderAfterHandlers: false shows what its switch set",
    run: () => withSetup(async ({ updater }) => {
      const panel: AppHandle = createApp(() => jsx(Window, { width: 480, height: 320, children: jsx(UpdateSettings, { updater }) }), {
        debug: true, bridge: new HeadlessBridge({ width: 480, height: 320 }), renderAfterHandlers: false,
      });
      try {
        await panel.ready;
        const view = new TestRenderer(panel);
        await view.getByText("Last checked: never").waitFor();
        await view.getById("update-settings-automatic").click();
        await until(updater, () => !updater.settings.automaticChecks, "the switch turned off");
        // The switch shows off: a second click turns the checks on again.
        await view.getById("update-settings-automatic").click();
        await until(updater, () => updater.settings.automaticChecks, "the switch turned on again");
      } finally {
        panel.close();
      }
    }),
  },
  {
    name: "two running instances keep what the other wrote to the settings",
    run: () => withSetup(async ({ server, clock, app, updater: a, stored, relaunched }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      const b = relaunched("1.0.0");
      await start({ app, clock });
      await until(a, phase("available"), "A's offer");
      await start(b);
      await b.updater.checkForUpdates();
      equal(b.updater.state.phase, "available", "B's offer");

      b.updater.skipVersion();
      a.remindLater();
      const remindAt = clock.now() + DAY;
      b.updater.setAutomaticChecks(false);
      a.setCheckInterval(HOUR);
      await a.checkForUpdates();
      await a.install();
      app.close();
      await app.closed;
      await b.updater.checkForUpdates();

      const settings = stored();
      equal([settings.skippedVersion, settings.remind, settings.automaticChecks, settings.checkInterval, settings.pending, settings.lastCheck],
        ["1.0.1", { version: "1.0.1", at: remindAt }, false, HOUR, { from: "1.0.0", to: "1.0.1" }, clock.now()], "every instance's change is kept");
    }),
  },
  {
    name: "automatic checks another running instance turned off neither run nor offer, scheduled or under way",
    run: () => withSetup(async ({ server, clock, app, updater: a, relaunched }) => {
      await server.publish({ version: "1.0.0", executable: fakeExecutable(4_096, 1) });
      const b = relaunched("1.0.0");
      await start({ app, clock });
      await until(a, phase("idle"), "A's startup check");
      await start(b);
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });

      a.setAutomaticChecks(false);
      clock.advance(DAY);
      equal([b.updater.state.phase, server.requests.length], ["idle", 1], "B's scheduled check, once A turned automatic checks off");

      b.updater.setAutomaticChecks(true);
      const release = server.hold("latest.json", 0);
      clock.advance(0);
      equal(b.updater.state.phase, "checking", "B's check, automatic checks on again");
      a.setAutomaticChecks(false);
      release();
      await until(b.updater, state => state.phase !== "checking", "B's check");
      equal([b.updater.state.phase, b.app.windows.length], ["idle", 0], "B's offer of 1.0.1, once A turned automatic checks off during the check");
    }),
  },
  {
    name: "a cut-off or partly invalid settings file reads as the defaults, field by field",
    run: () => withSetup(async ({ updater, settingsFile, stored, relaunched }) => {
      writeFileSync(settingsFile, "{\"automaticChecks\": false, \"checkInterval\": 36");
      equal(updater.settings, { automaticChecks: true, checkInterval: DAY }, "a cut-off file is the defaults");
      updater.setCheckInterval(HOUR);
      equal(stored(), { checkInterval: HOUR }, "the next change writes a whole file");

      writeFileSync(settingsFile, JSON.stringify({ automaticChecks: "no", checkInterval: -5, lastCheck: 1_000, skippedVersion: 3 }));
      equal(relaunched("1.0.0").updater.settings, { automaticChecks: true, checkInterval: DAY, lastCheck: 1_000 }, "fields of the wrong type read as unset");
    }),
  },
  {
    name: "a confirmUpdate that throws at the first frame is reported, and the checks still run",
    run: () => withSetup(async ({ dir, server, clock, app, updater }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      // The update watchdog's health marker, in a folder that is not there: confirming the update throws.
      const marker = Symbol.for("tarve.updateTrial");
      const global = globalThis as { [key: symbol]: unknown };
      const saved = global[marker];
      global[marker] = join(dir, "missing", "App.update-healthy");
      try {
        app.firstFrame();
        await app.ready;
      } finally {
        global[marker] = saved;
      }
      equal(app.errors.map(({ source, event }) => ({ source, event })), [{ source: "app", event: "update-ui:confirmUpdate" }], "onError hears the failure");
      equal(clock.pending(), [STARTUP], "the startup step is scheduled all the same");
      clock.advance(STARTUP);
      await until(updater, phase("available"), "the scheduled check");
    }),
  },
  {
    name: "a subscriber that throws reaches onError as a listener's error",
    run: () => withSetup(async ({ server, clock, app, updater }) => {
      await server.publish({ version: "1.0.1", executable: fakeExecutable(8_000, 2) });
      updater.subscribe(() => { throw new Error("a subscriber broke"); });
      await start({ app, clock });
      await until(updater, phase("available"), "the scheduled check");
      const heard = { source: "listener", event: "update-ui:subscribe" };
      equal(app.errors.map(({ source, event }) => ({ source, event })), [heard, heard], "onError hears the throws of checking and available");
    }),
  },
];
