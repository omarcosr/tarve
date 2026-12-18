import { describe, expect, test } from "bun:test";
import { EventEmitter } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { Text, Window } from "../components";
import { appFinished, createApp } from "../app";
import type { NativeBridge } from "../bridge";
import type { NativeCommand, NativeEvent, SceneDocument } from "../protocol";
import { createAppLifecycle, type QuitRequest } from "./quit";
import { runRelaunched } from "../../supervise";

class FakeBridge implements NativeBridge {
  commands: NativeCommand[] = [];
  document?: SceneDocument;
  /** What happened, in order: commands by type, `join`, `relaunch`. */
  log: string[] = [];
  /** The directory each relaunch started the program from. */
  relaunched: string[] = [];
  onEvent!: (event: NativeEvent) => void;
  start(document: SceneDocument, onEvent: (event: NativeEvent) => void): void { this.document = document; this.onEvent = onEvent; onEvent({ type: "ready" }); }
  send(command: NativeCommand): void {
    this.commands.push(command);
    this.log.push(command.type);
    // Native answers a request on its own: here, as soon as it is out of the way.
    if (command.type === "layout") queueMicrotask(() => this.onEvent({ type: "layout", requestId: command.requestId, boxes: {} }));
  }
  join(): void { this.log.push("join"); }
  relaunch(cwd: string): void { this.log.push("relaunch"); this.relaunched.push(cwd); }
  emit(event: NativeEvent & { window?: string }): void { this.onEvent(event); }
  sent(type: NativeCommand["type"]): NativeCommand[] { return this.commands.filter(command => command.type === type); }
}

const view = () => <Window title="Main"><Text>main</Text></Window>;

/** Runs `body` with the process's exits noted instead of ending the test run; `exited(n)` settles once n were. */
async function withExitsNoted(body: (exits: number[], exited: (count: number) => Promise<void>) => Promise<void>): Promise<void> {
  const exit = process.exit;
  const exits: number[] = [];
  const waiting: { count: number; resolve: () => void }[] = [];
  process.exit = ((code?: number) => {
    exits.push(code ?? 0);
    for (const waiter of waiting) if (exits.length >= waiter.count) waiter.resolve();
  }) as typeof process.exit;
  const exited = (count: number) => new Promise<void>(resolve => {
    if (exits.length >= count) resolve();
    else waiting.push({ count, resolve });
  });
  try {
    await body(exits, exited);
  } finally {
    process.exit = exit;
  }
}

const core = resolve(import.meta.dirname, "..").replaceAll("\\", "/");

/** An app on a fake native side that runs `body`, noting each line in `log` after `label`. */
const appScript = (body: string, log: string, label = "") => `import { appendFileSync } from "node:fs";
import { createApp, Text, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const note = (line: string) => appendFileSync(${JSON.stringify(log)}, ${JSON.stringify(label)} + line + "\\n");
/** The \`helper\` app of inOwnProcess. */
const helper = import.meta.dirname + "/helper.ts";
process.on("exit", code => note("exit " + code));
let native: (event: object) => void = () => {};
const bridge = {
  start(_document: unknown, onEvent: (event: object) => void) { native = onEvent; onEvent({ type: "ready" }); },
  send() {},
  join() {},
  relaunch() { note("started again"); },
};
const app = createApp(() => jsx(Window, { children: jsx(Text, { children: "app" }) }), { bridge: bridge as never });
await app.ready;
/** A turn of the event loop: a cleanup that awaits it is cut short by an exit meanwhile. */
const turn = () => new Promise(resolve => setImmediate(resolve));
${body}
`;

/**
 * Runs `body` in a process of its own once an app on a fake native side started there (`app`,
 * `native(event)` for what native tells it, `note(line)`), and returns what it noted, its exit
 * noted last, and its exit code. A stop signal there is `process.emit("SIGINT")`: Tarve's
 * listeners hear it as they hear Ctrl+C. With `shim` a process between starts it, as Volta's and
 * Scoop's node.exe start node; `helper` is the body of another such app, whose file `helper`
 * names there, noting after "helper: ".
 */
async function inOwnProcess(body: string, env: Record<string, string> = {}, options: { shim?: boolean; helper?: string } = {}): Promise<{ log: string[]; code: number }> {
  const directory = mkdtempSync(join(tmpdir(), "tarve-quit-"));
  const log = join(directory, "log");
  const app = join(directory, "app.ts");
  const shim = join(directory, "shim.ts");
  try {
    writeFileSync(app, appScript(body, log));
    if (options.helper !== undefined) writeFileSync(join(directory, "helper.ts"), appScript(options.helper, log, "helper: "));
    if (options.shim) writeFileSync(shim, `const ran = Bun.spawnSync(process.argv.slice(2), { stdio: ["inherit", "inherit", "inherit"] });
process.exit(ran.exitCode ?? 1);
`);
    const command = options.shim ? [process.execPath, shim, process.execPath, app] : [process.execPath, app];
    const child = Bun.spawn(command, { cwd: directory, env: { ...process.env, ...env }, stdio: ["ignore", "inherit", "inherit"], timeout: 20_000 });
    const code = await child.exited;
    return { log: existsSync(log) ? readFileSync(log, "utf8").split("\n").filter(Boolean) : [], code };
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

describe("app.quit", () => {
  test("every quit handler is asked; one that prevents it keeps the app until a later quit", async () => {
    const bridge = new FakeBridge();
    const app = createApp(view, { bridge });
    await app.ready;
    const reasons: string[] = [];
    let keep = true;
    app.onQuitRequest(request => { reasons.push(`first ${request.reason}`); if (keep) request.preventDefault(); });
    app.onQuitRequest(request => { reasons.push(`second ${request.defaultPrevented}`); });
    expect(app.quit()).toBe(false);
    expect(reasons).toEqual(["first app", "second true"]);
    expect(bridge.sent("quit")).toEqual([]);
    keep = false;
    expect(app.quit()).toBe(true);
    expect(bridge.sent("quit")).toEqual([{ type: "quit" }]);
    // Already quitting: no second request, no second command.
    expect(app.quit()).toBe(true);
    expect(reasons).toEqual(["first app", "second true", "first app", "second false"]);
    expect(bridge.sent("quit")).toHaveLength(1);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("a quit handler that throws keeps the app and reports the error", async () => {
    const bridge = new FakeBridge();
    const errors: string[] = [];
    const app = createApp(view, { bridge, onError: event => errors.push(`${event.source}:${event.event}:${event.error.message}`) });
    await app.ready;
    const stop = app.onQuitRequest(() => { throw new Error("cannot decide"); });
    expect(app.quit()).toBe(false);
    expect(errors).toEqual(["event-handler:quitRequest:cannot decide"]);
    expect(bridge.sent("quit")).toEqual([]);
    stop();
    expect(app.quit()).toBe(true);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("a quit while the app closes asks no handler and answers that the app quits", async () => {
    const bridge = new FakeBridge();
    const app = createApp(view, { bridge });
    await app.ready;
    const asked: string[] = [];
    app.onQuitRequest(request => { asked.push(request.reason); request.preventDefault(); });
    app.close();
    expect(app.quit()).toBe(true);
    bridge.emit({ type: "closed" });
    await app.closed;
    // Closed, its cleanup maybe still running: a stop signal's quit is answered the same.
    expect(app.quit()).toBe(true);
    expect({ asked, quits: bridge.sent("quit") }).toEqual({ asked: [], quits: [] });
  });

  test("a window opened with openWindow quits the whole app through the app's handlers", async () => {
    const bridge = new FakeBridge();
    const app = createApp(view, { bridge });
    await app.ready;
    const child = app.openWindow(() => <Window><Text>child</Text></Window>, { id: "settings" });
    bridge.emit({ type: "ready", window: "settings" });
    await child.ready;
    const asked: QuitRequest["reason"][] = [];
    child.onQuitRequest(request => asked.push(request.reason));
    expect(child.quit()).toBe(true);
    expect(asked).toEqual(["app"]);
    // The app's own command, not one for the window.
    expect(bridge.sent("quit")).toEqual([{ type: "quit" }]);
    expect(bridge.sent("toWindow").some(command => command.type === "toWindow" && command.command.type === "quit")).toBe(false);
    bridge.emit({ type: "closed" });
    await app.closed;
    await child.closed;
  });
});

describe("keepRunning", () => {
  test("closing the window leaves the app running, tells lastWindowClosed, and only quit ends it", async () => {
    const bridge = new FakeBridge();
    let label = "before";
    const app = createApp(() => <Window title="Tray app"><Text id="label">{label}</Text></Window>, { bridge, keepRunning: true });
    await app.ready;
    expect(bridge.document?.keepRunning).toBe(true);
    const closedWindows: string[] = [];
    app.onLastWindowClosed(() => closedWindows.push("last"));
    // The OS close button, with no onCloseRequest: native closes the window itself (no
    // closeRequest), the app does not close, and it hears that no window is left.
    bridge.emit({ type: "lastWindowClosed" });
    expect(closedWindows).toEqual(["last"]);
    expect(bridge.sent("close")).toEqual([]);
    // Still rendering and opening windows: it is not closing.
    const sentBefore = bridge.commands.length;
    label = "after";
    app.update();
    app.flush();
    expect(bridge.commands.length).toBeGreaterThan(sentBefore);
    const again = app.openWindow(() => <Window><Text>again</Text></Window>, { id: "again" });
    bridge.emit({ type: "ready", window: "again" });
    await again.ready;
    // A programmatic close is the window's too.
    app.close();
    expect(bridge.sent("close")).toEqual([{ type: "close" }]);
    expect(bridge.sent("quit")).toEqual([]);
    expect(app.quit()).toBe(true);
    expect(bridge.sent("quit")).toEqual([{ type: "quit" }]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("onCloseRequest still decides for the window, and a close it makes itself is not sent twice", async () => {
    const bridge = new FakeBridge();
    let prevent = true;
    let app!: ReturnType<typeof createApp>;
    app = createApp(() => <Window onCloseRequest={event => { if (prevent) event.preventDefault(); else app.close(); }}><Text>x</Text></Window>, { bridge, keepRunning: true });
    await app.ready;
    bridge.emit({ type: "closeRequest" });
    expect(bridge.sent("cancelCloseRequest")).toHaveLength(1);
    expect(bridge.sent("close")).toEqual([]);
    prevent = false;
    bridge.emit({ type: "closeRequest" });
    expect(bridge.sent("close")).toHaveLength(1);
    expect(bridge.sent("cancelCloseRequest")).toHaveLength(1);
    expect(app.quit()).toBe(true);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("without keepRunning the document does not ask for it and closing ends the app", async () => {
    const bridge = new FakeBridge();
    const app = createApp(view, { bridge });
    await app.ready;
    expect(bridge.document?.keepRunning).toBeUndefined();
    app.close();
    expect(() => app.openWindow(() => <Window><Text>x</Text></Window>)).toThrow(/closed/);
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});

describe("app.onSessionEnd", () => {
  test("native follows the session while a handler is registered, and hears the answer once every handler settled", async () => {
    const bridge = new FakeBridge();
    const app = createApp(view, { bridge });
    await app.ready;
    const heard: string[] = [];
    let saved!: () => void;
    const stopFirst = app.onSessionEnd(event => { heard.push(`first ${event.reason}`); return new Promise<void>(resolve => { saved = resolve; }); });
    const stopSecond = app.onSessionEnd(event => { heard.push(`second ${event.reason}`); });
    expect(bridge.sent("sessionEnd")).toEqual([{ type: "sessionEnd", watch: true }]);
    bridge.emit({ type: "sessionEnd", reason: "logoff" });
    expect(heard).toEqual(["first logoff", "second logoff"]);
    await Bun.sleep(0);
    // The first handler still saves: the session waits.
    expect(bridge.sent("sessionEndReady")).toEqual([]);
    saved();
    await Bun.sleep(0);
    expect(bridge.sent("sessionEndReady")).toEqual([{ type: "sessionEndReady" }]);
    stopFirst();
    expect(bridge.sent("sessionEnd")).toHaveLength(1);
    stopSecond();
    expect(bridge.sent("sessionEnd")).toEqual([{ type: "sessionEnd", watch: true }, { type: "sessionEnd", watch: false }]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("a handler can wait for native requests: the session hears the answer once they came", async () => {
    const bridge = new FakeBridge();
    const app = createApp(() => <Window title="Main"><Text id="label">main</Text></Window>, { bridge });
    await app.ready;
    let measured: unknown;
    app.onSessionEnd(async () => {
      measured = await app.layoutAsync(["label"]);
      bridge.log.push("saved");
    });
    bridge.emit({ type: "sessionEnd", reason: "shutdown" });
    await Bun.sleep(0);
    expect(measured).toEqual({});
    const order = bridge.log.filter(entry => ["layout", "saved", "sessionEndReady"].includes(entry));
    expect(order).toEqual(["layout", "saved", "sessionEndReady"]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("a handler can tell that the session stopped waiting for it", async () => {
    const bridge = new FakeBridge();
    const app = createApp(view, { bridge });
    await app.ready;
    let expire!: () => void;
    const expiring = new Promise<void>(resolve => { expire = resolve; });
    const seen: boolean[] = [];
    const handled = new Promise<void>(resolve => {
      app.onSessionEnd(async event => {
        seen.push(event.expired);
        await expiring;
        seen.push(event.expired);
        resolve();
      });
    });
    bridge.emit({ type: "sessionEnd", reason: "logoff" });
    bridge.emit({ type: "sessionEndExpired" });
    expire();
    await handled;
    expect(seen).toEqual([false, true]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });

  test("a handler that fails is reported and the session still ends", async () => {
    const bridge = new FakeBridge();
    const errors: string[] = [];
    const app = createApp(view, { bridge, onError: event => errors.push(`${event.event}:${event.error.message}`) });
    await app.ready;
    app.onSessionEnd(() => { throw new Error("disk full"); });
    app.onSessionEnd(async () => { throw new Error("network down"); });
    bridge.emit({ type: "sessionEnd", reason: "shutdown" });
    await Bun.sleep(0);
    await Bun.sleep(0);
    expect(errors.sort()).toEqual(["sessionEnd:disk full", "sessionEnd:network down"]);
    expect(bridge.sent("sessionEndReady")).toEqual([{ type: "sessionEndReady" }]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});

const relaunches = process.platform === "win32" || process.platform === "linux";

describe("app.relaunch", () => {
  test.skipIf(!relaunches)("quits through the handlers, starts the program again from where it started once the app finished and cleanup ran, then exits", async () => {
    await withExitsNoted(async exits => {
      const started = process.cwd();
      const bridge = new FakeBridge();
      const app = createApp(view, { bridge });
      await app.ready;
      const reasons: string[] = [];
      let keep = true;
      app.onQuitRequest(request => { reasons.push(request.reason); if (keep) request.preventDefault(); });
      expect(app.relaunch({ cleanup: () => { bridge.log.push("cleanup"); } })).toBe(false);
      keep = false;
      let cleaned!: () => void;
      expect(app.relaunch({ cleanup: () => new Promise<void>(resolve => { cleaned = () => { bridge.log.push("cleanup"); resolve(); }; }) })).toBe(true);
      // Asked once: a second relaunch joins the first.
      expect(app.relaunch()).toBe(true);
      expect(reasons).toEqual(["relaunch", "relaunch"]);
      // The directory the app runs in changes meanwhile.
      process.chdir(tmpdir());
      try {
        bridge.emit({ type: "closed" });
        await appFinished(app);
        await Bun.sleep(0);
        expect({ relaunched: bridge.relaunched, exits }).toEqual({ relaunched: [], exits: [] });
        cleaned();
        await Bun.sleep(0);
      } finally {
        process.chdir(started);
      }
      const order = bridge.log.filter(entry => ["quit", "join", "cleanup", "relaunch"].includes(entry));
      expect(order).toEqual(["quit", "join", "cleanup", "relaunch"]);
      // The old process ends once the new one started: one instance runs.
      expect({ relaunched: bridge.relaunched, exits }).toEqual({ relaunched: [started], exits: [0] });
    });
  });

  test.skipIf(!relaunches)("a cleanup that fails is reported and the program starts again all the same", async () => {
    await withExitsNoted(async exits => {
      const bridge = new FakeBridge();
      const errors: string[] = [];
      const app = createApp(view, { bridge, onError: event => errors.push(`${event.source}:${event.event}:${event.error.message}`) });
      await app.ready;
      expect(app.relaunch({ cleanup: async () => { throw new Error("disk full"); } })).toBe(true);
      bridge.emit({ type: "closed" });
      await appFinished(app);
      await Bun.sleep(0);
      expect({ errors, relaunched: bridge.relaunched.length, exits }).toEqual({ errors: ["event-handler:relaunch:cleanup:disk full"], relaunched: 1, exits: [0] });
    });
  });

  test.skipIf(!relaunches)("a program that cannot start again is reported and the process exits with 1", async () => {
    await withExitsNoted(async exits => {
      const bridge = new FakeBridge();
      bridge.relaunch = () => { throw new Error("relaunch: access denied"); };
      const errors: string[] = [];
      const app = createApp(view, { bridge, onError: event => errors.push(`${event.source}:${event.event}:${event.error.message}`) });
      await app.ready;
      expect(app.relaunch()).toBe(true);
      bridge.emit({ type: "closed" });
      await appFinished(app);
      await Bun.sleep(0);
      expect({ errors, exits }).toEqual({ errors: ["bridge:relaunch:relaunch: access denied"], exits: [1] });
    });
  });

  test.skipIf(!relaunches)("an app that ended with an error meanwhile runs the cleanup, then exits with 1 and nothing starts", async () => {
    await withExitsNoted(async (exits, exited) => {
      const bridge = new FakeBridge();
      const errors: string[] = [];
      const app = createApp(view, { bridge, onError: event => errors.push(`${event.source}:${event.event}:${event.error.message}`) });
      await app.ready;
      expect(app.relaunch({ cleanup: () => { bridge.log.push("cleanup"); } })).toBe(true);
      bridge.emit({ type: "error", message: "GPU device lost", fatal: true });
      bridge.emit({ type: "closed" });
      await exited(1);
      expect({ errors, cleaned: bridge.log.includes("cleanup"), relaunched: bridge.relaunched, exits })
        .toEqual({ errors: ["native:error:GPU device lost"], cleaned: true, relaunched: [], exits: [1] });
    });
  });

  test.skipIf(!relaunches)("an app that exits once app.closed settles (examples/notes) leaves the program started again", async () => {
    await withExitsNoted(async (exits, exited) => {
      const bridge = new FakeBridge();
      const app = createApp(view, { bridge });
      await app.ready;
      void app.closed.then(() => { bridge.log.push("app.closed"); process.exit(0); });
      expect(app.relaunch({ cleanup: async () => { bridge.log.push("cleanup"); } })).toBe(true);
      bridge.emit({ type: "closed" });
      // The app's exit, then the relaunch's.
      await exited(2);
      const order = bridge.log.filter(entry => ["quit", "join", "cleanup", "relaunch", "app.closed"].includes(entry));
      expect({ order, exits }).toEqual({ order: ["quit", "join", "cleanup", "relaunch", "app.closed"], exits: [0, 0] });
    });
  });

  describe.skipIf(!relaunches)("a stop signal during the relaunch lets its cleanup finish, then exits as it says, and nothing starts", () => {
    test("one before the app finished", async () => {
      expect(await inOwnProcess(`app.relaunch(); process.emit("SIGINT"); native({ type: "closed" });`))
        .toEqual({ log: ["exit 130"], code: 130 });
    });

    test("one before the app finished, with a cleanup that takes a while", async () => {
      expect(await inOwnProcess(`app.relaunch({ cleanup: async () => { note("cleanup"); await turn(); note("cleaned up"); } });
process.emit("SIGINT");
native({ type: "closed" });`)).toEqual({ log: ["cleanup", "cleaned up", "exit 130"], code: 130 });
    });

    test("one while the cleanup runs", async () => {
      expect(await inOwnProcess(`app.relaunch({ cleanup: async () => { note("cleanup"); process.emit("SIGINT"); await turn(); note("cleaned up"); } });
native({ type: "closed" });`)).toEqual({ log: ["cleanup", "cleaned up", "exit 130"], code: 130 });
    });
  });

  test.skipIf(!relaunches)("a stop signal before the relaunch, which a handler kept the app through, does not stop it", async () => {
    expect(await inOwnProcess(`app.onQuitRequest(request => { if (request.reason === "signal") request.preventDefault(); });
process.emit("SIGINT");
app.relaunch();
native({ type: "closed" });`)).toEqual({ log: ["started again", "exit 0"], code: 0 });
  });

  test.skipIf(!relaunches)("a stop signal that quit the app before the relaunch wins: relaunch() answers false, its cleanup finishes, then the process exits as the signal says and nothing starts", async () => {
    expect(await inOwnProcess(`process.emit("SIGINT");
note("relaunch " + app.relaunch({ cleanup: async () => { note("cleanup"); await turn(); note("cleaned up"); } }));
native({ type: "closed" });`)).toEqual({ log: ["relaunch false", "cleanup", "cleaned up", "exit 130"], code: 130 });
  });

  test.skipIf(!relaunches)("under tarve run and tarve dev the CLI starts the app again, also through a shim between them, and a Tarve app the app starts with the CLI's variable relaunches on its own", async () => {
    const runs: { log: string[]; code: number }[] = [];
    const code = await runRelaunched(async env => {
      const variable = env.TARVE_RELAUNCH!;
      const ran = await inOwnProcess(runs.length ? `native({ type: "closed" });` : `note("the app sees " + (process.env.TARVE_RELAUNCH ?? "nothing"));
// Given the variable all the same, as Bun.spawn passes the environment the process started with.
Bun.spawnSync([process.execPath, helper], { env: { ...process.env, TARVE_RELAUNCH: ${JSON.stringify(variable)} }, stdio: ["ignore", "inherit", "inherit"] });
app.relaunch();
native({ type: "closed" });`, { TARVE_RELAUNCH: variable }, { shim: true, helper: `app.relaunch(); native({ type: "closed" });` });
      runs.push(ran);
      return ran.code;
    }, {}, new EventEmitter());
    expect({ code, runs }).toEqual({
      code: 0,
      runs: [
        { log: ["the app sees nothing", "helper: started again", "helper: exit 0", "exit 0"], code: 0 },
        { log: ["exit 0"], code: 0 },
      ],
    });
  }, 30_000);

  test("is refused before anything quits where it is not supported", () => {
    for (const platform of ["darwin", "android"]) {
      const log: string[] = [];
      const lifecycle = createAppLifecycle({
        send: command => { log.push(command.type); return true; },
        quit: () => log.push("quit"),
        closing: () => false,
        update: () => {},
        report: () => {},
        finished: () => Promise.resolve(),
        closed: () => Promise.resolve(),
        failed: () => false,
        relaunch: { start: () => log.push("relaunch") },
        exit: code => log.push(`exit ${code}`),
        platform,
      });
      let asked = false;
      lifecycle.onQuitRequest(() => { asked = true; });
      expect(() => lifecycle.relaunch()).toThrow(`relaunch: not supported on ${platform}`);
      expect({ asked, log }).toEqual({ asked: false, log: [] });
    }
  });

  test.skipIf(!relaunches)("a bridge that cannot start the program again refuses it", async () => {
    const bridge = new FakeBridge();
    (bridge as { relaunch?: (cwd: string) => void }).relaunch = undefined;
    const app = createApp(view, { bridge });
    await app.ready;
    expect(() => app.relaunch()).toThrow(/cannot start the program again/);
    expect(bridge.sent("quit")).toEqual([]);
    bridge.emit({ type: "closed" });
    await app.closed;
  });
});
