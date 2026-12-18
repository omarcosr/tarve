// The app's life beyond its windows: a quit its handlers can cancel (`app.quit()`, a stop signal, a
// relaunch), the end of the OS session, the last window closing under `keepRunning`, and starting
// the program again. One per app: the windows `openWindow` opens share their opener's.
import type { NativeCommand, NativeEvent, SessionEndReason } from "../protocol";
import { quitOnSignal } from "./shutdown";
import type { AppErrorSource } from "./types";

/** What asked the app to quit: `app.quit()`, Ctrl+C or SIGTERM (`signal`), or `app.relaunch()`. */
export type QuitReason = "app" | "signal" | "relaunch";

/** `app.onQuitRequest`'s event: `preventDefault()` keeps the app running. */
export interface QuitRequest {
  readonly reason: QuitReason;
  readonly defaultPrevented: boolean;
  preventDefault(): void;
}

/** `app.onSessionEnd`'s event: why the OS ends the session. */
export interface SessionEndEvent {
  readonly reason: SessionEndReason;
  /**
   * Turns true once the session stopped waiting for the handlers (the hold ran out): the app quits
   * and the session goes on ending, so a handler still saving may be cut short.
   */
  readonly expired: boolean;
}

export interface RelaunchOptions {
  /**
   * Runs once the app closed and its plugins cleaned up, before the program starts again. One that
   * throws or rejects is reported to `onError`, and the program starts again all the same, unless
   * a stop signal (Ctrl+C, SIGTERM) quit the app before the relaunch or came during it, or the app
   * ended with an error: the process then exits as the signal says, or with 1, and nothing starts.
   * `app.closed` settles after it: a cleanup that awaits it waits forever.
   */
  cleanup?: () => void | PromiseLike<void>;
}

/** What starts the program again for `app.relaunch()`. */
export interface Relauncher {
  /** The relaunch is under way: the app quits. */
  begin?(): void;
  /** Starts the program again. */
  start(): void;
}

/** A relaunch is under way: it ends the process itself once its cleanup ran. */
let relaunchStarted = false;

/** Whether `app.relaunch()` ends the process (render's exit under `--hot` leaves it to it). */
export function relaunching(): boolean {
  return relaunchStarted;
}

export interface AppLifecycle {
  quit(reason: QuitReason): boolean;
  onQuitRequest(handler: (request: QuitRequest) => void): () => void;
  onLastWindowClosed(listener: () => void): () => void;
  onSessionEnd(handler: (event: SessionEndEvent) => void | PromiseLike<void>): () => void;
  relaunch(options?: RelaunchOptions): boolean;
  /** Settles once a relaunch asked for started the program again (or stopped); undefined without one. */
  relaunchSettled(): Promise<void> | undefined;
  /** The app's `lastWindowClosed`, `sessionEnd` and `sessionEndExpired` events. */
  event(event: NativeEvent): void;
}

export interface LifecycleHost {
  /** Sends a command to the app's native side; false once it closed. */
  send(command: NativeCommand): boolean;
  /** Ends the app and its windows (the `quit` command). */
  quit(): void;
  /** The app closes or has closed: a quit then asks no handler. */
  closing(): boolean;
  update(): void;
  report(error: unknown, source: AppErrorSource, event: string): void;
  /** Settles once the app closed and its cleanup ran. */
  finished(): Promise<void>;
  /** `app.closed`, which a relaunch settles once it started the program again (`relaunchSettled`). */
  closed(): Promise<void>;
  /** Whether the app ended with an error (`app.error`). */
  failed(): boolean;
  /** Starts the program again; undefined where nothing can. */
  relaunch: Relauncher | undefined;
  /** Ends the process with `code`, once a relaunch started the program again (or could not). */
  exit(code: number): void;
  /** `process.platform`: relaunching is Windows' and Linux's. */
  platform: string;
}

export function createAppLifecycle(host: LifecycleHost): AppLifecycle {
  const quitHandlers = new Set<(request: QuitRequest) => void>();
  const lastWindowListeners = new Set<() => void>();
  const sessionHandlers = new Set<(event: SessionEndEvent) => void | PromiseLike<void>>();
  let quitting = false;
  let relaunchDone: Promise<void> | undefined;
  /** A stop signal came before or during the relaunch: it ends the process, and nothing starts. */
  let stopped = false;
  /** The session's end under way: `sessionEndExpired` marks it. */
  let session: { expired: boolean } | undefined;

  function quit(reason: QuitReason): boolean {
    if (quitting || host.closing()) return true;
    let prevented = false;
    const request: QuitRequest = {
      reason,
      get defaultPrevented() { return prevented; },
      preventDefault() { prevented = true; },
    };
    for (const handler of [...quitHandlers]) {
      try {
        handler(request);
      } catch (error) {
        // A handler that cannot decide keeps the app, as a failed onCloseRequest keeps the window.
        prevented = true;
        host.report(error, "event-handler", "quitRequest");
      }
    }
    if (prevented) {
      host.update();
      return false;
    }
    quitting = true;
    host.quit();
    return true;
  }

  function sessionEnd(reason: SessionEndReason): void {
    const current = { expired: false };
    session = current;
    const event: SessionEndEvent = { reason, get expired() { return current.expired; } };
    const settled = [...sessionHandlers].map(handler => {
      try {
        return Promise.resolve(handler(event));
      } catch (error) {
        return Promise.reject(error);
      }
    });
    host.update();
    void Promise.allSettled(settled).then(results => {
      for (const result of results) if (result.status === "rejected") host.report(result.reason, "event-handler", "sessionEnd");
      host.send({ type: "sessionEndReady" });
    });
  }

  return {
    quit,
    onQuitRequest(handler) {
      if (typeof handler !== "function") throw new TypeError("onQuitRequest needs a function");
      quitHandlers.add(handler);
      return () => { quitHandlers.delete(handler); };
    },
    onLastWindowClosed(listener) {
      if (typeof listener !== "function") throw new TypeError("onLastWindowClosed needs a function");
      lastWindowListeners.add(listener);
      return () => { lastWindowListeners.delete(listener); };
    },
    onSessionEnd(handler) {
      if (typeof handler !== "function") throw new TypeError("onSessionEnd needs a function");
      sessionHandlers.add(handler);
      if (sessionHandlers.size === 1) host.send({ type: "sessionEnd", watch: true });
      return () => {
        if (sessionHandlers.delete(handler) && sessionHandlers.size === 0) host.send({ type: "sessionEnd", watch: false });
      };
    },
    relaunch(options = {}) {
      const platform = host.platform;
      if (platform !== "win32" && platform !== "linux") throw new Error(`relaunch: not supported on ${platform}`);
      const relauncher = host.relaunch;
      if (!relauncher) throw new Error("relaunch: this app's bridge cannot start the program again");
      if (relaunchDone) return !stopped;
      if (!quit("relaunch")) return false;
      relaunchStarted = true;
      let settle!: () => void;
      relaunchDone = new Promise<void>(resolve => { settle = resolve; });
      // A stop signal, also one that quit the app already (it is asked at once then), lets the
      // cleanup finish, then the process exits as it says (shutdown.ts, once the relaunch settled)
      // instead of starting the program again.
      quitOnSignal(() => { stopped = true; return true; }, relaunchDone);
      if (!stopped) relauncher.begin?.();
      void host.finished().then(async () => {
        try {
          await options.cleanup?.();
        } catch (error) {
          host.report(error, "event-handler", "relaunch:cleanup");
        }
        // The error that ended the app was reported as it came: it ends the process, with no restart.
        let code = stopped ? undefined : host.failed() ? 1 : 0;
        if (code === 0) {
          try {
            relauncher.start();
          } catch (error) {
            host.report(error, "bridge", "relaunch");
            code = 1;
          }
        }
        settle();
        // What the app runs once `app.closed` settles (an exit of its own among it) comes first.
        await host.closed();
        if (code !== undefined) host.exit(code);
      });
      return !stopped;
    },
    relaunchSettled: () => relaunchDone,
    event(event) {
      if (event.type === "lastWindowClosed") {
        for (const listener of [...lastWindowListeners]) {
          try { listener(); } catch (error) { host.report(error, "listener", "lastWindowClosed"); }
        }
        host.update();
      } else if (event.type === "sessionEnd") {
        sessionEnd(event.reason);
      } else if (event.type === "sessionEndExpired" && session) {
        session.expired = true;
      }
    },
  };
}
