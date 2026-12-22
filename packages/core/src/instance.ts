import { createHash } from "node:crypto";
import { connect, createServer, type Server, type Socket } from "node:net";
import { chmodSync, existsSync, linkSync, mkdirSync, rmSync, statSync, type Stats } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { basename, join } from "node:path";
import { runtimeAppMetadata } from "./app-metadata";
import { urlsOf } from "./associations";
import { openLibrary } from "./bridge/binding";
import { lockFile } from "./file-lock";
import { nativePath } from "#tarve/runtime";

/** How the app was launched: its arguments, working directory and the URLs among them. */
export interface InstanceLaunch {
  args: string[];
  cwd: string;
  /** Arguments that are URLs of the app's schemes (`myapp://…`), as an OS opens a link. */
  urls: string[];
}

export interface SingleInstanceOptions {
  /** Names the app across processes. Default: package.json `tarve.appId`, else the app name, else the executable. */
  id?: string;
  /** URL schemes whose links are picked out of the arguments (`urls`); default every `scheme://` argument. */
  schemes?: string[];
  /**
   * Keeps the first instance after the app closes, until `release()` or until the process exits,
   * for an app that still has work to do then (restoring what it changed on the desktop): a
   * launch meanwhile is not handed to the closing app, nor does it become the first instance;
   * it waits and becomes the first instance once this process is gone, or, when that takes more
   * than about 10 s, throws "Could not reach or become the app's first instance". The
   * cost: the held listener keeps the process alive until `release()` or `process.exit()`, on
   * Bun, Node.js and txiki.js alike, so such an app ends with one of them. Ignored on Android.
   */
  holdUntilExit?: boolean;
}

export interface SingleInstance {
  /** This process is the app's first instance. When false, its launch went to that one: exit. */
  readonly primary: boolean;
  /** This launch (arguments after the script, working directory, URLs). */
  readonly launch: InstanceLaunch;
  /**
   * Another launch of the app (opening a file or a link, a second click on the icon) was
   * forwarded here. Typically `app.activate()` and then handle `urls`/`args`.
   */
  onSecondInstance(listener: (launch: InstanceLaunch) => void): () => void;
  /** Stops answering later launches (they become first instances themselves), also once held (`holdUntilExit`). */
  release(): void;
}

/**
 * The arguments after the program and its script. Compiled executables keep that
 * shape too: Bun puts the embedded entry at `argv[1]`, a Node.js SEA repeats the
 * executable there.
 */
function launchArgs(argv = process.argv): string[] {
  return argv.slice(2);
}

const RUNTIMES = /^(bun|node|tjs|txiki)(\.exe)?$/i;

/** A `tarve build` executable, not a runtime running a script (`bun`, `node`, `tjs`). */
function compiled(): boolean {
  return !RUNTIMES.test(basename(process.execPath));
}

export { desktopQuote, quote, urlsOf } from "./associations";

type LaunchListener = (launch: InstanceLaunch) => void;
const FORWARDED_KEY = Symbol.for("tarve.forwardedLaunches");

/** Every launch a primary instance of this process hears (what `app.onOpenUrl`/`onOpenFiles` follow). */
function forwardedListeners(): Set<LaunchListener> {
  const registry = globalThis as { [FORWARDED_KEY]?: Set<LaunchListener> };
  return registry[FORWARDED_KEY] ??= new Set();
}

const RELEASE_KEY = Symbol.for("tarve.singleInstanceRelease");

/** What each first instance this process holds does when the app closes. */
function heldInstances(): Set<() => void> {
  const registry = globalThis as { [RELEASE_KEY]?: Set<() => void> };
  return registry[RELEASE_KEY] ??= new Set();
}

/**
 * Stops answering later launches: what the app does when it closes, so its listener does not
 * keep the process alive (the same in every runtime; txiki.js cannot unref a listener). A first
 * instance held until exit (`holdUntilExit`) turns them away instead, until `release()` or exit.
 */
export function releaseSingleInstance(): void {
  for (const release of [...heldInstances()]) release();
}

/** Hears launches forwarded to this process by `requestSingleInstance`, whoever asked for it. */
export function onForwardedLaunch(listener: LaunchListener): () => void {
  forwardedListeners().add(listener);
  return () => { forwardedListeners().delete(listener); };
}

function appId(id?: string): string {
  const metadata = runtimeAppMetadata();
  return id ?? metadata.appId ?? metadata.name ?? basename(compiled() ? process.execPath : (process.argv[1] ?? process.execPath));
}

/** Where the first instance listens: a named pipe (Windows) or a Unix socket, per app and user. */
export function instanceAddress(id: string): string {
  let user = "user";
  try { user = userInfo().username; } catch {}
  const key = createHash("sha256").update(`${id}\0${user}`).digest("hex").slice(0, 24);
  return process.platform === "win32" ? `\\\\.\\pipe\\tarve-${key}` : join(privateSocketDirectory(), `tarve-${key}.sock`);
}

/**
 * A directory only this user can enter, for the instance socket: anyone who can reach
 * it could hand the app arguments. $XDG_RUNTIME_DIR (0700 by spec), else a 0700
 * directory of this user under the temporary directory.
 */
function privateSocketDirectory(): string {
  const runtime = process.env.XDG_RUNTIME_DIR;
  if (runtime && existsSync(runtime)) return runtime;
  const uid = typeof process.getuid === "function" ? process.getuid() : undefined;
  const directory = join(tmpdir(), `tarve-${uid ?? "user"}`);
  mkdirSync(directory, { recursive: true, mode: 0o700 });
  const stat = statSync(directory);
  if (uid !== undefined && stat.uid !== uid) throw new Error(`${directory} belongs to another user`);
  if ((stat.mode & 0o077) !== 0) chmodSync(directory, 0o700);
  return directory;
}

/** Lets the first instance take the foreground for the launch handed to it (Windows). */
function allowForeground(pid: number): void {
  if (process.platform !== "win32" || !Number.isInteger(pid) || pid <= 0) return;
  // Through the native library, so Bun, Node.js and txiki.js behave the same.
  try {
    const library = openLibrary(nativePath());
    try { library.symbols.tarve_allow_foreground(pid); } finally { library.close(); }
  } catch {}
}

/**
 * The pid in a first instance's answer, when it is one (a positive integer): only used to let it
 * take the foreground. Any full answer line means the first instance took the launch.
 */
export function answeredPid(answer: string): number | undefined {
  const pid = Number(answer.trim());
  return Number.isInteger(pid) && pid > 0 ? pid : undefined;
}

/**
 * Hands this launch to a running first instance: `{ pid }` once it answered (pid undefined
 * when the answer carries none), `"declined"` when it closed the connection without an answer
 * (held until its process exits, `holdUntilExit`), or undefined when none answers.
 */
function forward(address: string, launch: InstanceLaunch, timeoutMs = 2000): Promise<{ pid: number | undefined } | "declined" | undefined> {
  return new Promise(resolve => {
    let reply = "";
    let settled = false;
    let connected = false;
    const done = (answer?: { pid: number | undefined } | "declined") => { if (settled) return; settled = true; clearTimeout(timer); socket.destroy(); resolve(answer); };
    const timer = setTimeout(() => done(), timeoutMs);
    const socket: Socket = connect(address, () => {
      connected = true;
      socket.write(JSON.stringify(launch) + "\n");
    });
    socket.setEncoding("utf8");
    socket.on("data", chunk => {
      reply += chunk;
      const line = reply.indexOf("\n");
      if (line >= 0) done({ pid: answeredPid(reply.slice(0, line)) });
    });
    socket.on("error", () => done(connected ? "declined" : undefined));
    socket.on("close", () => done(connected ? "declined" : undefined));
  });
}

/** `declines`: launches get no answer (a first instance held after its app closed). */
function listen(address: string, onLaunch: (launch: InstanceLaunch) => void, declines: () => boolean): Promise<Server | undefined> {
  return new Promise(resolve => {
    const server = createServer(socket => {
      let data = "";
      socket.setEncoding("utf8");
      socket.on("error", () => {});
      socket.on("data", chunk => {
        data += chunk;
        const line = data.indexOf("\n");
        if (line < 0) {
          if (data.length > 1 << 20) socket.destroy();
          return;
        }
        socket.removeAllListeners("data");
        if (declines()) {
          socket.destroy();
          return;
        }
        // The pid first, so the launcher can let this process take the foreground.
        socket.end(`${process.pid}\n`);
        try {
          const launch = JSON.parse(data.slice(0, line)) as Partial<InstanceLaunch>;
          if (!Array.isArray(launch.args) || !launch.args.every(arg => typeof arg === "string")) return;
          onLaunch({ args: launch.args, cwd: typeof launch.cwd === "string" ? launch.cwd : "", urls: Array.isArray(launch.urls) ? launch.urls.filter(url => typeof url === "string") : [] });
        } catch {}
      });
    });
    server.on("error", () => resolve(undefined));
    server.listen(address, () => resolve(server));
  });
}

/**
 * Links the Unix socket bound at `bound` to `address` and gives its device and inode, or "taken"
 * when a socket is there already (as listening there would fail); undefined when the file system
 * makes no such link. Node.js and txiki.js unlink the path a server listens on when it closes, and
 * by then `address` may hold the socket of another first instance.
 */
function claim(bound: string, address: string): { dev: number; ino: number } | "taken" | undefined {
  try {
    const { dev, ino } = statSync(bound);
    linkSync(bound, address);
    return { dev, ino };
  } catch (error) {
    return (error as { code?: unknown }).code === "EEXIST" ? "taken" : undefined;
  } finally {
    rmSync(bound, { force: true });
  }
}

/**
 * Removes the Unix socket at `address` if it is still `tried`, the one that did not answer. One
 * launch at a time does this (while another does, it stays), so none removes the socket of a
 * launch that took the place of the one it tried.
 */
function removeUnanswered(address: string, tried: Stats): void {
  const lock = lockFile(`${address}.lock`);
  if (!lock) return;
  try {
    // A new socket can get the inode of the one removed, but not its time.
    const now = statSync(address, { throwIfNoEntry: false });
    if (now && now.dev === tried.dev && now.ino === tried.ino && now.mtimeMs === tried.mtimeMs) rmSync(address, { force: true });
  } finally {
    lock.remove();
  }
}

/**
 * Keeps the app to one process per user, like a desktop app: the first launch gets
 * `primary: true` and hears later ones through `onSecondInstance`; a later launch
 * hands its arguments (files, links) to the first and gets `primary: false`, and
 * should exit. Call it before `createApp`. The first instance answers until `release()`,
 * until the app (`createApp`/`render`, not a window it opened) closes, or until the process
 * exits; while it answers, it keeps the process alive. With `holdUntilExit`, it is still held
 * after the app closed, until `release()` or exit: launches meanwhile wait for this process to end.
 *
 * ```ts
 * const instance = await requestSingleInstance({ schemes: ["myapp"] });
 * if (!instance.primary) process.exit(0);
 * const app = createApp(view);
 * instance.onSecondInstance(({ urls }) => { app.activate(); open(urls); });
 * ```
 */
export async function requestSingleInstance(options: SingleInstanceOptions = {}): Promise<SingleInstance> {
  const args = launchArgs();
  const launch: InstanceLaunch = { args, cwd: process.cwd(), urls: urlsOf(args, options.schemes) };
  // Android starts one process per app and brings its activity back on a later launch.
  if ((process.platform as string) === "android") return { primary: true, launch, onSecondInstance: () => () => {}, release() {} };
  const address = instanceAddress(appId(options.id));
  const listeners = new Set<(launch: InstanceLaunch) => void>();
  const deliver = (next: InstanceLaunch) => {
    const urls = urlsOf(next.args, options.schemes);
    for (const listener of [...listeners, ...forwardedListeners()]) {
      try { listener({ ...next, urls }); } catch (error) { console.error("[tarve] onSecondInstance", error); }
    }
  };
  // A first instance that was just killed or is still quitting (`App.exe --quit` then a new
  // launch) can leave its pipe or socket behind for a while: nobody answers, yet listening fails
  // too. Retry with a growing pause until it is gone (up to about 10 s) instead of giving up early.
  const deadline = Date.now() + 10_000;
  for (let attempt = 0; attempt < 2 || Date.now() < deadline; attempt++) {
    if (attempt > 1) await new Promise(resolve => setTimeout(resolve, Math.min(50 * 2 ** (attempt - 2), 800)));
    const unix = process.platform !== "win32";
    const tried = unix ? statSync(address, { throwIfNoEntry: false }) : undefined;
    const answer = await forward(address, launch);
    // Nobody answered: a Unix socket left by a crashed instance is in the way.
    if (!answer && tried) removeUnanswered(address, tried);
    // A first instance held until its process exits: neither hand it the launch nor take its place.
    if (answer === "declined") continue;
    if (answer) {
      if (answer.pid !== undefined) allowForeground(answer.pid);
      return { primary: false, launch, onSecondInstance: () => () => {}, release() {} };
    }
    let declining = false;
    const bound = unix ? `${address}.${process.pid}` : address;
    if (unix) rmSync(bound, { force: true });
    let server = await listen(bound, deliver, () => declining);
    const claimed = server && unix ? claim(bound, address) : undefined;
    const owned = typeof claimed === "object" ? claimed : undefined;
    if (server && unix && !owned) {
      server.close();
      // No hard link here: listen at the address itself, and its release removes whatever is there.
      server = claimed === "taken" ? undefined : await listen(address, deliver, () => declining);
    }
    if (server) {
      let released = false;
      const release = () => {
        if (released) return;
        released = true;
        heldInstances().delete(appClosed);
        server!.close();
        // Only this server's socket: a launch it did not answer in time may have put its own there.
        const now = owned && statSync(address, { throwIfNoEntry: false });
        if (unix && (!owned || (now && now.dev === owned.dev && now.ino === owned.ino))) rmSync(address, { force: true });
      };
      const appClosed = options.holdUntilExit ? () => { declining = true; } : release;
      heldInstances().add(appClosed);
      process.once("exit", release);
      return {
        primary: true,
        launch,
        onSecondInstance(listener) { listeners.add(listener); return () => { listeners.delete(listener); }; },
        release,
      };
    }
    // Another first launch won the race to listen: hand the launch to it.
  }
  throw new Error("Could not reach or become the app's first instance");
}

/** Options of `registerUrlScheme` (the same as `registerProtocol`'s). */
export type { RegistrationOptions as UrlSchemeOptions } from "./associations";
/** The earlier names of `registerProtocol` / `unregisterProtocol` (see associations.ts). */
export { registerProtocol as registerUrlScheme, unregisterProtocol as unregisterUrlScheme } from "./associations";
