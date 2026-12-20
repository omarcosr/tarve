// @tarve/plugin-terminal: a terminal emulator drawn on a canvas. The native library (./native)
// parses the program's output into alacritty_terminal's screen model and runs the program on a
// pseudo terminal (ConPTY on Windows, posix_openpt on Linux and Android).
//
//   import terminal, { Terminal } from "@tarve/plugin-terminal";
//   const app = createApp(View, { plugins: [terminal] });
//   const session = await terminal.client(app).open();
//   function View() { return <Window><Terminal session={session} style={{ flex: 1 }} /></Window>; }
import { dirname } from "node:path";
import { PluginFfiUnsupportedError, definePlugin } from "@tarve/core";
import manifest from "../package.json" with { type: "json" };
import { ABI_VERSION, TERMINAL_SYMBOLS } from "./native";
import { TerminalSession, type TerminalTheme } from "./session";

export { Terminal, type TerminalProps } from "./view";
export { TerminalSession, paletteWords, type FrameRequest, type SelectionKind, type TerminalAccess, type TerminalSessionEvents, type TerminalTheme } from "./session";
export * from "./frame";
export { encodeKey, encodeMouse, encodePaste, wheelKeys, type KeyPress, type MouseAction, type MouseReport } from "./input";
export { TERMINAL_SYMBOLS } from "./native";

export interface TerminalOptions {
  /** Columns and rows until a `<Terminal>` sizes it to its box (default 80 × 24). */
  cols?: number;
  rows?: number;
  /** Lines of history kept above the screen (default 10000). */
  scrollback?: number;
  theme?: TerminalTheme;
}

export interface OpenOptions extends TerminalOptions {
  /** The program (default: the user's shell). */
  program?: string;
  args?: readonly string[];
  /** Its working directory (default: the app's). */
  cwd?: string;
  /** Added to the app's environment; `TERM=xterm-256color` and `COLORTERM=truecolor` outside Windows unless set. */
  env?: Readonly<Record<string, string>>;
}

const NAME = manifest.name;

/** The shell `open` runs without a `program`: `%COMSPEC%` on Windows, `$SHELL` on Linux, `/system/bin/sh` on Android. */
export function defaultShell(target: string | undefined): string {
  if (target?.startsWith("win32")) return process.env.COMSPEC || "cmd.exe";
  if (target?.startsWith("android")) return "/system/bin/sh";
  return process.env.SHELL || "/bin/sh";
}

const terminal = definePlugin({
  name: NAME,
  version: manifest.version,
  namespace: "terminal",
  tarvePluginApi: 1,
  // package.json (its `tarve.native` paths) sits above src/.
  root: dirname(import.meta.dirname),
  setup(ctx) {
    if (ctx.target?.startsWith("darwin")) throw new PluginFfiUnsupportedError(`${NAME} runs on Windows, Linux and Android; macOS is not supported`);
    const library = ctx.loadLibrary(TERMINAL_SYMBOLS);
    const abi = library.symbols.tt_abi_version();
    if (abi !== ABI_VERSION) throw new Error(`${NAME}: native ABI ${abi}, expected ${ABI_VERSION}`);
    const sessions = new Map<number, TerminalSession>();
    const emit = ctx.emitAddress();
    ctx.events("terminal").on(data => {
      const id = new DataView(data.buffer, data.byteOffset, data.byteLength).getUint32(4, true);
      sessions.get(id)?.handle(data[0]!, data.subarray(8));
    });
    ctx.onClosed(() => { for (const session of [...sessions.values()]) session.close(); });
    const create = (options: TerminalOptions = {}): TerminalSession => {
      const id = library.symbols.tt_create(emit, options.cols ?? 80, options.rows ?? 24, options.scrollback ?? 10000);
      if (!id) throw new Error(`${NAME}: the terminal could not be made`);
      const session = new TerminalSession(library, ctx.app, id, () => sessions.delete(id));
      sessions.set(id, session);
      if (options.theme) session.setTheme(options.theme);
      return session;
    };
    return {
      /** A terminal running no program: `feed` it output (a recording, a log). */
      create,
      /** A terminal running `program` (default: the user's shell) on a pseudo terminal. */
      open(options: OpenOptions = {}): TerminalSession {
        const session = create(options);
        const unix = !ctx.target?.startsWith("win32");
        try {
          session.spawn({
            program: options.program ?? defaultShell(ctx.target),
            args: options.args ?? [],
            cwd: options.cwd,
            env: { ...(unix ? { TERM: "xterm-256color", COLORTERM: "truecolor" } : {}), ...options.env },
          });
        } catch (error) {
          session.close();
          throw error;
        }
        return session;
      },
    };
  },
});

export default terminal;
