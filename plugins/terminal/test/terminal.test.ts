// The native library through the runtime's FFI: recorded output parsed into the screen model and
// read back as frames, and programs on a pseudo terminal. Needs the library built:
//   bun run --cwd plugins/terminal build:native
import { afterAll, afterEach, describe, expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { hostPluginTarget, openPluginLibrary, readPluginManifest } from "@tarve/core";
import {
  MODE_ALT_SCREEN, MODE_BRACKETED_PASTE, MODE_SGR_MOUSE, RUN_BOLD, RUN_CELL, RUN_ITALIC, RUN_LINK, RUN_STRIKEOUT, RUN_UNDERCURL, RUN_UNDERLINE,
  TERMINAL_SYMBOLS, TerminalSession, type Frame,
} from "../src/index";
import { EVENT_ROOM, EVENT_WAKE, FULL, type TerminalLibrary } from "../src/native";
import { INPUT_WAITING_CAP } from "../src/session";

const root = join(import.meta.dirname, "..");
const target = hostPluginTarget();
const declared = target && readPluginManifest(root)?.native[target];
const path = declared ? resolve(root, declared) : undefined;
if (!path || !existsSync(path)) throw new Error(`the terminal's native library for ${target} is not built (${path}): bun run --cwd plugins/terminal build:native`);
const library = openPluginLibrary(path, TERMINAL_SYMBOLS);
afterAll(() => library.close());

const open: TerminalSession[] = [];
afterEach(() => { for (const session of open.splice(0)) session.close(); });

/** A terminal of the library with no app around it (no events: `emit` 0). */
function terminal(cols: number, rows: number, scrollback = 100): TerminalSession {
  const id = library.symbols.tt_create(0, cols, rows, scrollback);
  expect(id).toBeGreaterThan(0);
  const session = new TerminalSession(library, undefined as never, id, () => {});
  open.push(session);
  return session;
}

const recording = (name: string) => new Uint8Array(readFileSync(join(root, "test/recordings", name)));
/** `#rrggbb` as a frame's RGBA word (R in the low byte). */
const rgba = (hex: string) => {
  const value = parseInt(hex.slice(1), 16);
  return ((value >> 16) | (value & 0xff00) | ((value & 0xff) << 16) | 0xff000000) >>> 0;
};
/** A row of a frame as text, runs placed at their columns. */
function rowText(frame: Frame, row: number): string {
  const runs = frame.changed.find(changed => changed.row === row)?.runs;
  if (!runs) throw new Error(`row ${row} is not in the frame`);
  let text = "";
  for (const run of runs) text = text.padEnd(run.col, " ") + run.text;
  return text.trimEnd();
}
const runOf = (frame: Frame, row: number, text: string) => frame.changed.find(changed => changed.row === row)?.runs.find(run => run.text === text);

describe("recorded output", () => {
  test("a shell session shows its prompt colours, its title and the cursor after the prompt", () => {
    const session = terminal(40, 6);
    session.feed(recording("bash-prompt.vt"));
    expect(session.text(0, 3)).toBe("user@host:~/src$ ls\nCargo.toml  README.md  src\nuser@host:~/src$");
    expect(library.symbols.tt_title(session.id, new Uint8Array(64), 64)).toBe("user@host: ~/src".length);
    const frame = session.takeFrame({ focused: true });
    expect(frame.full).toBe(true);
    expect(frame.changed.map(row => row.row)).toEqual([0, 1, 2, 3, 4, 5]);
    expect([frame.cols, frame.rows, frame.cursorCol, frame.cursorRow]).toEqual([40, 6, 17, 2]);
    expect(frame.mode & MODE_BRACKETED_PASTE).toBe(MODE_BRACKETED_PASTE);
    // Bold green and bold blue, bright as bold makes the eight normal colours (Campbell's).
    const user = frame.changed[0]!.runs.find(run => run.text.startsWith("user@host"))!;
    expect([user.fg, user.flags & RUN_BOLD]).toEqual([rgba("#16c60c"), RUN_BOLD]);
    expect(frame.changed[0]!.runs.find(run => run.text.startsWith("~/src"))!.fg).toBe(rgba("#3b78ff"));
    expect(runOf(frame, 1, "src")!.fg).toBe(rgba("#3b78ff"));
    expect(frame.background).toBe(rgba("#0c0c0c"));
    expect(frame.foreground).toBe(rgba("#cccccc"));
  });

  test("a full-screen program draws on the alternate screen and leaves the shell's screen as it was", () => {
    const session = terminal(20, 3);
    session.feed(recording("vim-alternate.vt"));
    let frame = session.takeFrame();
    expect(frame.mode & MODE_ALT_SCREEN).toBe(MODE_ALT_SCREEN);
    expect([rowText(frame, 0), rowText(frame, 1), rowText(frame, 2)]).toEqual(["~ hello", "~", "-- INSERT --"]);
    expect(runOf(frame, 2, "-- INSERT --")!.flags & RUN_BOLD).toBe(RUN_BOLD);
    expect([frame.cursorCol, frame.cursorRow]).toEqual([7, 0]);
    session.feed("\x1b[?1049l");
    frame = session.takeFrame();
    expect(frame.mode & MODE_ALT_SCREEN).toBe(0);
    expect(rowText(frame, 0)).toBe("$ vim");
  });
});

// Recorded with util-linux `script` on Ubuntu (WSL), TERM=xterm-256color, its header and trailer cut.
describe("output recorded from real programs", () => {
  const until = (bytes: Uint8Array, marker: string) => {
    const at = Buffer.from(bytes).indexOf(marker);
    if (at < 0) throw new Error(`${JSON.stringify(marker)} is not in the recording`);
    return [bytes.subarray(0, at), bytes.subarray(at)] as const;
  };

  test("vim (40 × 8) edits on the alternate screen, answers its queries, and gives the shell's screen back", () => {
    const session = terminal(40, 8);
    // Up to where vim clears its ruler for the `:q!` it is about to show.
    const [editing, quitting] = until(recording("wsl-vim.vt"), "\x1b[8;23H\x1b[K\x1b[8;1H:q!");
    session.feed("$ vim notes.txt\r\n");
    session.feed(editing);
    const frame = session.takeFrame({ focused: true });
    expect(frame.mode & (MODE_ALT_SCREEN | MODE_BRACKETED_PASTE)).toBe(MODE_ALT_SCREEN | MODE_BRACKETED_PASTE);
    expect([rowText(frame, 0), rowText(frame, 1), rowText(frame, 2), rowText(frame, 6)]).toEqual(["hello!", "world", "~", "~"]);
    expect(rowText(frame, 7)).toBe(`${" ".repeat(22)}1,6${" ".repeat(11)}All`);
    // `ESC [ 94 m`: the bright blue of the 16 colours.
    expect(runOf(frame, 2, "~")!.fg).toBe(rgba("#3b78ff"));
    expect([frame.cursorCol, frame.cursorRow]).toEqual([5, 0]);
    // vim asked where the cursor is (after an ambiguous-width ▽, which takes one cell), for the
    // device attributes and for the default colours.
    const replies = session.takeReplies();
    expect(replies).toContain("\x1b[2;2R");
    expect(replies).toContain("\x1b[3;1R");
    expect(replies).toContain("\x1b[>");
    expect(replies).toContain("\x1b]10;rgb:cccc/cccc/cccc");
    expect(replies).toContain("\x1b]11;rgb:0c0c/0c0c/0c0c");
    session.feed(quitting);
    const back = session.takeFrame();
    expect(back.mode & (MODE_ALT_SCREEN | MODE_BRACKETED_PASTE)).toBe(0);
    expect(session.text(0, 3)).toBe("$ vim notes.txt\n\n");
    expect([back.cursorCol, back.cursorRow]).toEqual([0, 1]);
  });

  test("bash (60 × 10): prompt and ls colours, 256 and true colour, wide CJK and emoji", () => {
    const session = terminal(60, 10);
    session.feed(recording("wsl-bash-colors.vt"));
    expect(session.text(0, 6)).toBe("u@h:tarve-rec$\na.txt  b.sh*\nu@h:tarve-rec$\nbold red 208 true 漢字 🙂\nu@h:tarve-rec$\nexit");
    const frame = session.takeFrame();
    const executable = runOf(frame, 1, "b.sh")!;
    expect([executable.fg, executable.flags & RUN_BOLD]).toEqual([rgba("#16c60c"), RUN_BOLD]);
    expect(runOf(frame, 3, "bold red")!.fg).toBe(rgba("#e74856"));
    expect(runOf(frame, 3, "208")!.fg).toBe(rgba("#ff8700"));
    expect(runOf(frame, 3, "true")!.bg).toBe(rgba("#005f87"));
    const wide = frame.changed.find(row => row.row === 3)!.runs.filter(run => run.flags & RUN_CELL).map(run => [run.text, run.col, run.width]);
    expect(wide).toEqual([["漢", 18, 2], ["字", 20, 2], ["🙂", 23, 2]]);
  });

  test("less (30 × 6) pages on the alternate screen and leaves it on quitting", () => {
    const session = terminal(30, 6);
    // Up to where less clears its prompt on quitting.
    const [paging, quitting] = until(recording("wsl-less.vt"), "\x1b[K\r\x1b[K\x1b[?1l");
    session.feed("$ less numbers.txt\r\n");
    session.feed(paging);
    const frame = session.takeFrame();
    expect(frame.mode & MODE_ALT_SCREEN).toBe(MODE_ALT_SCREEN);
    expect([0, 1, 2, 3, 4, 5].map(row => rowText(frame, row))).toEqual(["6", "7", "8", "9", "10", ":"]);
    session.feed(quitting);
    const back = session.takeFrame();
    expect(back.mode & MODE_ALT_SCREEN).toBe(0);
    expect([rowText(back, 0), rowText(back, 1)]).toEqual(["$ less numbers.txt", ""]);
  });
});

describe("frames", () => {
  test("only rows that changed come again, and output scrolling the screen moves the rows drawn", () => {
    const session = terminal(20, 5);
    session.feed("one\r\ntwo\r\nthree\r\nfour\r\nfive");
    expect(session.takeFrame().changed).toHaveLength(5);
    expect(session.takeFrame().changed).toEqual([]);
    session.feed("!");
    const typed = session.takeFrame();
    expect(typed.changed.map(row => row.row)).toEqual([4]);
    expect(rowText(typed, 4)).toBe("five!");
    session.feed("\r\nsix\r\nseven");
    const scrolled = session.takeFrame();
    expect(scrolled.shift).toBe(2);
    expect(scrolled.changed.map(row => row.row)).toEqual([2, 3, 4]);
    expect([rowText(scrolled, 3), rowText(scrolled, 4)]).toEqual(["six", "seven"]);
    // A full frame, as after the canvas was cleared, holds every row.
    expect(session.takeFrame({ full: true }).changed).toHaveLength(5);
  });

  test("true colour, the 256-colour palette and text attributes reach the runs", () => {
    const session = terminal(30, 2);
    session.feed("\x1b[38;2;10;20;30;48;5;196mA\x1b[0m\x1b[1;3;4mB\x1b[0m\x1b[4:3;58;2;1;2;3mC\x1b[0m\x1b[9mD\x1b[0m\x1b[7mE");
    const frame = session.takeFrame();
    const run = (text: string) => runOf(frame, 0, text)!;
    expect([run("A").fg, run("A").bg]).toEqual([rgba("#0a141e"), rgba("#ff0000")]);
    expect(run("B").flags & (RUN_BOLD | RUN_ITALIC | RUN_UNDERLINE)).toBe(RUN_BOLD | RUN_ITALIC | RUN_UNDERLINE);
    expect([run("C").flags & RUN_UNDERCURL, run("C").deco]).toEqual([RUN_UNDERCURL, rgba("#010203")]);
    expect(run("D").flags & RUN_STRIKEOUT).toBe(RUN_STRIKEOUT);
    expect([run("E").fg, run("E").bg]).toEqual([rgba("#0c0c0c"), rgba("#cccccc")]);
  });

  test("wide CJK and emoji take two cells, a combining mark stays in its letter's", () => {
    const session = terminal(20, 2);
    session.feed("a漢字b🙂e\u0301x");
    const cells = session.takeFrame().changed[0]!.runs.filter(run => run.text).map(run => [run.col, run.width, run.text, (run.flags & RUN_CELL) !== 0]);
    expect(cells).toEqual([[0, 1, "a", false], [1, 2, "漢", true], [3, 2, "字", true], [5, 1, "b", false], [6, 2, "🙂", true], [8, 1, "e\u0301", true], [9, 1, "x", false]]);
  });

  test("the theme gives the colours a program did not set", () => {
    const session = terminal(10, 2);
    session.setTheme({ foreground: "#102030", background: "#fff", ansi: ["#000000", "#aa0000"] });
    session.feed("plain \x1b[31mred");
    const frame = session.takeFrame();
    expect([frame.background, frame.foreground]).toEqual([rgba("#ffffff"), rgba("#102030")]);
    expect(runOf(frame, 0, "plain")!.fg).toBe(rgba("#102030"));
    expect(runOf(frame, 0, "red")!.fg).toBe(rgba("#aa0000"));
    expect(() => session.setTheme({ foreground: "red" })).toThrow("#rgb or #rrggbb");
  });
});

describe("session", () => {
  test("selection by cells and words, and its text", () => {
    const session = terminal(20, 3);
    session.feed("hello world\r\nsecond line");
    session.select("cell", 6, 0);
    session.select("cell", 5, 1, { right: true, extend: true });
    expect(session.selection()).toBe("world\nsecond");
    session.select("word", 1, 0);
    expect(session.selection()).toBe("hello");
    session.clearSelection();
    expect(session.selection()).toBe("");
  });

  test("an OSC 8 link belongs to its cells", () => {
    const session = terminal(30, 2);
    session.feed("see \x1b]8;id=1;https://tarve.dev/docs\x1b\\the docs\x1b]8;;\x1b\\ now");
    expect(session.linkAt(5, 0)).toBe("https://tarve.dev/docs");
    expect(session.linkAt(2, 0)).toBeUndefined();
    expect(runOf(session.takeFrame(), 0, "the docs")!.flags & RUN_LINK).toBe(RUN_LINK);
  });

  test("scrollback keeps its limit and the view scrolls into it", () => {
    const session = terminal(10, 3, 5);
    for (let line = 0; line < 20; line++) session.feed(`${line}\r\n`);
    expect(session.text(-5, 8)).toBe("13\n14\n15\n16\n17\n18\n19\n");
    expect(session.scrollTo("top")).toBe(5);
    const frame = session.takeFrame();
    expect([frame.displayOffset, frame.history, frame.cursorRow]).toEqual([5, 5, -1]);
    expect(rowText(frame, 0)).toBe("13");
    expect(session.scroll(-2)).toBe(3);
    expect(session.scrollTo("bottom")).toBe(0);
  });

  test("a resize reflows the lines", () => {
    const session = terminal(10, 3);
    session.feed("0123456789abcdef");
    expect(session.text(0, 2)).toBe("0123456789\nabcdef");
    session.resize(20, 3, 8, 16);
    expect(session.text(0, 1)).toBe("0123456789abcdef");
    const frame = session.takeFrame();
    expect([frame.full, frame.cols]).toEqual([true, 20]);
  });

  test("screen readers get the cursor and the selection as UTF-16 offsets in the view's text", () => {
    const session = terminal(20, 3);
    session.feed("a漢😀b\r\nsecond line\r\n$ ");
    expect(session.access(0, 3)).toEqual({ text: "a漢😀b\nsecond line\n$", cursor: 19 });
    session.select("cell", 3, 0);
    session.select("cell", 2, 1, { right: true, extend: true });
    const { text, selection } = session.access(0, 3);
    expect(text.slice(selection!.start, selection!.end)).toBe("😀b\nsec");
    expect(session.access(2, 1)).toEqual({ text: "$", cursor: 1 });
  });

  test("a paste is bracketed once the program asks, and queries are answered", () => {
    const session = terminal(20, 2);
    session.paste("ls\n");
    expect(session.takeReplies()).toBe("ls\r");
    session.feed("\x1b[?2004h\x1b[?1000;1006h");
    expect(session.mode & (MODE_BRACKETED_PASTE | MODE_SGR_MOUSE)).toBe(MODE_BRACKETED_PASTE | MODE_SGR_MOUSE);
    session.paste("echo a\r\necho b");
    expect(session.takeReplies()).toBe("\x1b[200~echo a\recho b\x1b[201~");
    session.feed("ab\x1b[6n");
    expect(session.takeReplies()).toBe("\x1b[1;3R");
  });
});

describe("events", () => {
  test("a flood of titles and bells reaches listeners once a wake, the latest title winning", () => {
    const session = terminal(20, 2);
    const titles: (string | undefined)[] = [];
    let bells = 0, frames = 0;
    session.on("title", title => titles.push(title));
    session.on("bell", () => bells++);
    session.on("frame", () => frames++);
    const flood: string[] = [];
    for (let n = 0; n < 100_000; n++) flood.push(`\x07\x1b]2;title ${n}\x07`);
    session.feed(flood.join(""));
    session.handle(EVENT_WAKE, new Uint8Array());
    expect([titles, bells, frames, session.title]).toEqual([["title 99999"], 1, 1, "title 99999"]);
    // Nothing new since: the next wake brings the frame alone.
    session.handle(EVENT_WAKE, new Uint8Array());
    expect([titles.length, bells, frames]).toEqual([1, 1, 2]);
  });
});

describe("input the program does not read yet", () => {
  /** A library whose program has room for `room` bytes, and reads more when the test says. */
  function slowProgram(room: number) {
    let free = room;
    const written: string[] = [];
    const symbols = {
      tt_write: (_id: number, bytes: Uint8Array, length: number) => {
        if (length > free) return FULL;
        free -= length;
        written.push(new TextDecoder().decode(bytes.subarray(0, length)));
        return 0;
      },
      tt_mode: () => MODE_BRACKETED_PASTE,
      tt_close: () => 0,
    };
    return { library: { symbols } as unknown as TerminalLibrary, written, read: (bytes: number) => { free += bytes; } };
  }

  test("a paste waits for the program to read it, chunk by chunk, and what is typed meanwhile follows it", async () => {
    const program = slowProgram(100 * 1024);
    const session = new TerminalSession(program.library, undefined as never, 1, () => {});
    // 3 bytes a character: chunks of 64 KiB end between characters.
    const text = "€".repeat(100_000);
    let pasted = false;
    const paste = session.paste(text).then(() => { pasted = true; });
    session.write("x");
    await Promise.resolve();
    expect([program.written.length, pasted]).toEqual([1, false]);
    program.read(1 << 20);
    session.handle(EVENT_ROOM, new Uint8Array());
    await paste;
    expect(program.written.join("")).toBe(`\x1b[200~${text}\x1b[201~x`);
    expect(program.written.length).toBeGreaterThan(3);
    expect(program.written.some(chunk => chunk.includes("\ufffd"))).toBe(false);
  });

  test("past the waiting limit input fails clearly, and a paste never read fails as the terminal closes", async () => {
    const program = slowProgram(0);
    const session = new TerminalSession(program.library, undefined as never, 1, () => {});
    const first = session.paste("a".repeat(INPUT_WAITING_CAP - 100));
    await expect(session.paste("b".repeat(100))).rejects.toThrow("the program is not reading its input");
    expect(() => session.write("c".repeat(100))).toThrow("the program is not reading its input");
    session.close();
    await expect(first).rejects.toThrow("closed before its program read the paste");
    expect(program.written).toEqual([]);
  });
});

describe("programs", () => {
  const windows = process.platform === "win32";

  test("a program's output reaches the screen and its exit code follows", async () => {
    const session = terminal(60, 5);
    session.spawn(windows
      ? { program: "cmd.exe", args: ["/d", "/c", "echo tarve-pty&& exit 7"], cwd: undefined, env: {} }
      : { program: "/bin/sh", args: ["-c", "printf 'tarve-pty %s\\n' \"$(tty | cut -c1-8)\"; exit 7"], cwd: undefined, env: {} });
    expect(await session.wait(20_000)).toBe(7);
    expect(session.text(0, 5)).toContain(windows ? "tarve-pty" : "tarve-pty /dev/pts");
    expect(() => session.spawn({ program: windows ? "cmd.exe" : "/bin/sh", args: [], cwd: undefined, env: {} })).toThrow("already ran a program");
  });

  test("typed input reaches the program, in the environment and directory it was given", async () => {
    // Wide enough for the directory's path on one row.
    const session = terminal(400, 6);
    session.spawn(windows
      ? { program: "cmd.exe", args: ["/d", "/q", "/k", "prompt $g"], cwd: root, env: { TARVE_TERMINAL_TEST: "from-env" } }
      : { program: "/bin/sh", args: ["-i"], cwd: root, env: { TARVE_TERMINAL_TEST: "from-env" } });
    session.write(windows ? "echo %TARVE_TERMINAL_TEST% & cd & exit 5\r" : "echo $TARVE_TERMINAL_TEST; pwd; exit 5\r");
    expect(await session.wait(20_000)).toBe(5);
    const text = session.text(0, 6);
    // The echoed command line holds the variable's name only; a Unix shell may echo it before its prompt.
    expect(text).toContain("from-env");
    expect(text.replaceAll("\\", "/").toLowerCase()).toContain(root.replaceAll("\\", "/").toLowerCase());
  });

  test("a program that does not exist is reported", () => {
    const session = terminal(20, 2);
    expect(() => session.spawn({ program: windows ? "tarve-no-such-program.exe" : "/tarve/no/such/program", args: [], cwd: undefined, env: {} })).toThrow("could not start");
  });

  test("a closed terminal takes no more calls", () => {
    const id = library.symbols.tt_create(0, 40, 5, 10);
    let forgotten = false;
    const session = new TerminalSession(library, undefined as never, id, () => { forgotten = true; });
    session.spawn(windows ? { program: "cmd.exe", args: ["/d", "/q", "/k"], cwd: undefined, env: {} } : { program: "/bin/sh", args: ["-i"], cwd: undefined, env: {} });
    session.close();
    expect([session.closed, forgotten]).toEqual([true, true]);
    expect(() => session.write("exit\r")).toThrow("closed");
    // The library no longer knows the id.
    expect(library.symbols.tt_close(id)).toBe(-1);
  });
});
