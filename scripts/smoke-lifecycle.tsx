// The app's lifecycle on real windows. Under keepRunning, closing the window (Windows: WM_CLOSE, as
// its close button sends; elsewhere app.close()) closes the window but not the process: nothing is
// drawn, lastWindowClosed comes once the app's second window closed too, show() opens the window
// again as it was, and the app quits only through quit(), whose first request its handler refuses.
// Child processes check the session's end (Windows: a WM_ENDSESSION waits for the app's save, a
// native request it makes meanwhile answered, then the app quits; a handler that outlasts the hold
// hears it ran out) and relaunch (the program starts again with the same arguments after the app's
// cleanup, and the old process ends, open handles and all, also one that exits on app.closed;
// under `tarve dev` the CLI starts it again).
import { Column, createApp, render, Spinner, Text, Window, type AppHandle } from "@tarve/core";
import { strict as assert } from "node:assert";
import { appendFileSync, existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const WM_CLOSE = 0x10;
const WM_ENDSESSION = 0x16;
const ENDSESSION_LOGOFF = 0x8000_0000;
/** How long native holds WM_ENDSESSION for the app's answer (session_end.rs `WINDOWS_HOLD`). */
const WINDOWS_HOLD_MS = 4000;

const [mode, file] = process.env.TARVE_LIFECYCLE_SMOKE
  ? [process.env.TARVE_LIFECYCLE_SMOKE, process.env.TARVE_LIFECYCLE_LOG]
  : process.argv.slice(2);
try {
  if (mode === "--session") await sessionApp(file!, false);
  else if (mode === "--session-expires") await sessionApp(file!, true);
  else if (mode === "--relaunch") await relaunchApp(file!);
  else if (mode === "--dev-relaunch") await devRelaunchApp(file!);
  else await main();
} catch (error) {
  // An app with onError takes unhandled rejections, which would leave a failed smoke running.
  console.error("[tarve smoke:lifecycle] FAIL", error);
  process.exit(1);
}

async function user32() {
  const { dlopen } = await import("bun:ffi");
  return dlopen("user32.dll", {
    IsWindowVisible: { args: ["u64"], returns: "i32" },
    PostMessageW: { args: ["u64", "u32", "u64", "i64"], returns: "i32" },
  }).symbols;
}

async function waitFor(done: () => boolean, what: string, ms = 30_000): Promise<void> {
  const until = Date.now() + ms;
  while (!done()) {
    if (Date.now() > until) throw new Error(`timed out waiting for ${what}`);
    await sleep(50);
  }
}

function lines(path: string): string[] {
  return existsSync(path) ? readFileSync(path, "utf8").split("\n").filter(Boolean) : [];
}

async function main(): Promise<void> {
  const windows = process.platform === "win32";
  const errors: string[] = [];
  let label = "open";
  const app = createApp(() => (
    <Window title="Lifecycle smoke" width={320} height={200}>
      <Column flex={1} align="center" justify="center" gap={8}>
        <Spinner size={32} />
        <Text id="label">{label}</Text>
      </Column>
    </Window>
  ), { debug: true, keepRunning: true, onError: event => errors.push(event.error.message) });
  const lastClosed: number[] = [];
  app.onLastWindowClosed(() => lastClosed.push(Date.now()));
  const asked: string[] = [];
  let refuse = true;
  app.onQuitRequest(request => {
    asked.push(request.reason);
    if (refuse) { refuse = false; request.preventDefault(); }
  });
  let closed = false;
  void app.closed.then(() => { closed = true; });
  const native = windows ? await user32() : undefined;
  const visible = () => native!.IsWindowVisible(BigInt(app.nativeHandle()!)) !== 0;

  await app.ready;
  await sleep(1000);
  assert.ok((await app.inspect()).fps > 10, "an animating window draws");
  const second = app.openWindow(() => <Window title="Second" width={200} height={120}><Text>second</Text></Window>, { id: "second" });
  await second.ready;

  // The window closes as the user closes it; the second one stays open.
  if (native) native.PostMessageW(BigInt(app.nativeHandle()!), WM_CLOSE, 0n, 0n);
  else app.close();
  // `fps` counts the frames of the last second.
  await sleep(1500);
  const shut = await app.inspect();
  assert.equal(shut.fps, 0, "the closed window draws nothing");
  if (native) assert.equal(visible(), false, "the closed window is off the screen");
  assert.deepEqual(lastClosed, [], "the second window is still open");
  second.close();
  await second.closed;
  await waitFor(() => lastClosed.length === 1, "lastWindowClosed once the last window closed");

  // No window open: the process runs on, its native side answering, drawing nothing.
  label = "while closed";
  app.update();
  await sleep(1500);
  const idle = await app.inspect();
  assert.equal(idle.frames, shut.frames, "no frames with no window open");
  assert.equal(closed, false, "the app keeps running with no window open");

  // show() opens it again as it was, with what changed meanwhile; closed again, it tells again.
  app.show();
  await sleep(1000);
  const again = await app.inspect();
  assert.ok(again.frames > idle.frames && again.fps > 10, `opened again, it draws (fps ${again.fps})`);
  assert.equal(again.nodes.find(node => node.id === "label")?.text, "while closed", "what changed while closed shows");
  if (native) assert.equal(visible(), true, "opened again, the window is on the screen");
  app.close();
  await waitFor(() => lastClosed.length === 2, "lastWindowClosed after closing it again");

  // The cancelable quit: the handler refuses the first request, the app runs on; the next one quits.
  assert.equal(app.quit(), false, "the handler kept the app");
  await sleep(500);
  assert.equal(closed, false, "a refused quit leaves the app running");
  assert.ok((await app.inspect()).nodes.length > 0, "and its native side answering");
  assert.equal(app.quit(), true);
  await app.closed;
  assert.deepEqual(asked, ["app", "app"]);
  assert.deepEqual(errors, []);

  const work = mkdtempSync(join(tmpdir(), "tarve-lifecycle-"));
  try {
    if (windows) {
      const session = async (mode: string) => {
        const log = join(work, `${mode}.log`);
        const child = Bun.spawn([process.execPath, import.meta.path, mode, log], { stdio: ["ignore", "inherit", "inherit"] });
        const timer = setTimeout(() => child.kill(), 30_000);
        const code = await child.exited;
        clearTimeout(timer);
        return { code, log: lines(log) };
      };
      assert.deepEqual(
        await session("--session"),
        { code: 0, log: ["ready", "sessionEnd logoff", "requested a box within the hold", "saved", "closed"] },
        "the session's end waited for the save, answering the app's request meanwhile, then the app quit",
      );
      assert.deepEqual(
        await session("--session-expires"),
        { code: 0, log: ["ready", "sessionEnd logoff", "requested a box within the hold", "closed", "expired true"] },
        "a handler that outlasts the hold hears that it ran out, and the app quits",
      );
    } else {
      console.log("[tarve smoke:lifecycle] session end: logind's PrepareForShutdown comes from the system bus, which a test cannot send; native's session_end tests cover it");
    }
    if (windows || process.platform === "linux") {
      const log = join(work, "relaunch.log");
      const child = Bun.spawn([process.execPath, import.meta.path, "--relaunch", log], { stdio: ["ignore", "inherit", "inherit"] });
      const timer = setTimeout(() => child.kill(), 30_000);
      assert.equal(await child.exited, 0, "the first process quit");
      clearTimeout(timer);
      await waitFor(() => lines(log).some(line => line.startsWith("second ")), "the relaunched process");
      const [first, cleanup, relaunched] = lines(log);
      const [, firstPid, firstArgs] = /^first (\d+) (.*)$/.exec(first!)!;
      const [, secondPid, secondArgs] = /^second (\d+) (.*)$/.exec(relaunched!)!;
      assert.equal(cleanup, "cleanup", "the cleanup ran before the program started again");
      assert.notEqual(secondPid, firstPid, "a new process");
      assert.equal(secondArgs, firstArgs, "with the same arguments");
      await waitFor(() => { try { process.kill(Number(secondPid), 0); return false; } catch { return true; } }, "the relaunched process to quit");
      await devRelaunch(work);
    }
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  console.log(`[tarve smoke:lifecycle] PASS ${JSON.stringify({ fpsAgain: again.fps, lastWindowClosed: lastClosed.length, quitRequests: asked.length })}`);
}

/** `tarve dev` runs the app (render(), under --hot) in a child that a relaunch ends, then runs it again. */
async function devRelaunch(work: string): Promise<void> {
  const log = join(work, "dev.log");
  const cli = join(import.meta.dir, "../packages/core/cli.ts");
  const child = Bun.spawn([process.execPath, cli, "dev", import.meta.path], {
    env: { ...process.env, TARVE_LIFECYCLE_SMOKE: "--dev-relaunch", TARVE_LIFECYCLE_LOG: log },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const timer = setTimeout(() => child.kill(), 60_000);
  const code = await child.exited;
  clearTimeout(timer);
  const [first, cleanup, relaunched] = lines(log);
  assert.equal(code, 0, `tarve dev ended with the relaunched app (log ${JSON.stringify(lines(log))})`);
  assert.equal(cleanup, "cleanup", "the cleanup ran before tarve dev started the app again");
  assert.notEqual(/^second (\d+)/.exec(relaunched ?? "")?.[1], /^first (\d+)/.exec(first ?? "")?.[1], "tarve dev started the app in a new process");
}

/** The app `devRelaunch` runs: the first run relaunches, the one tarve dev starts again quits. */
async function devRelaunchApp(log: string): Promise<void> {
  await render(() => <Window title="Dev relaunch smoke" width={240} height={120}><Text>dev</Text></Window>, { debug: true });
  // render()'s app, which `tarve dev` remounts on a reload (app/render.ts).
  const DEV_APP_KEY = Symbol.for("tarve.devApp");
  const app = (globalThis as { [DEV_APP_KEY]?: AppHandle })[DEV_APP_KEY]!;
  if (!lines(log).some(line => line.startsWith("first "))) {
    appendFileSync(log, `first ${process.pid}\n`);
    assert.equal(app.relaunch({ cleanup: () => appendFileSync(log, "cleanup\n") }), true);
  } else {
    appendFileSync(log, `second ${process.pid}\n`);
    app.quit();
  }
}

/**
 * Windows: the OS ends the session while the app has an onSessionEnd handler that saves, or one
 * that outlasts the hold (`expires`: it waits for the app to close, which the hold's end brings).
 */
async function sessionApp(log: string, expires: boolean): Promise<void> {
  const app = createApp(() => <Window title="Session smoke" width={240} height={120}><Text id="label">session</Text></Window>, { debug: true });
  app.onSessionEnd(async event => {
    appendFileSync(log, `sessionEnd ${event.reason}\n`);
    // Native answers it on the window's thread, which WM_ENDSESSION holds.
    const asked = performance.now();
    const boxes = await app.layoutAsync(["label"]);
    const answered = boxes?.label && performance.now() - asked < WINDOWS_HOLD_MS;
    appendFileSync(log, answered ? "requested a box within the hold\n" : `requested ${JSON.stringify(boxes)} in ${performance.now() - asked} ms\n`);
    if (expires) {
      await app.closed;
      appendFileSync(log, `expired ${event.expired}\n`);
      return;
    }
    await sleep(300);
    appendFileSync(log, "saved\n");
  });
  void app.closed.then(() => appendFileSync(log, "closed\n"));
  await app.ready;
  // Native has taken the handler once it answered a later request.
  await app.inspect();
  appendFileSync(log, "ready\n");
  // As Windows sends it at logoff; posted, so this thread is free to save while the window's waits.
  (await user32()).PostMessageW(BigInt(app.nativeHandle()!), WM_ENDSESSION, 1n, BigInt(ENDSESSION_LOGOFF));
}

/** The first run relaunches the program after its cleanup; the relaunched one, with the same arguments, quits. */
async function relaunchApp(log: string): Promise<void> {
  const app = createApp(() => <Window title="Relaunch smoke" width={240} height={120}><Text>relaunch</Text></Window>, { debug: true });
  await app.ready;
  const args = JSON.stringify(process.argv.slice(1));
  if (!lines(log).some(line => line.startsWith("first "))) {
    appendFileSync(log, `first ${process.pid} ${args}\n`);
    // An open handle would keep the process: the relaunch ends it all the same.
    setInterval(() => {}, 60_000);
    // As examples/notes does: app.closed settles once the program started again.
    void app.closed.then(() => process.exit(0));
    assert.equal(app.relaunch({ cleanup: () => appendFileSync(log, "cleanup\n") }), true);
  } else {
    appendFileSync(log, `second ${process.pid} ${args}\n`);
    app.quit();
  }
}
