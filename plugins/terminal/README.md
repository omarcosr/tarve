# @tarve/plugin-terminal

A terminal emulator for Tarve apps. `<Terminal session>` draws a terminal on a `<canvas>`; the
plugin's native library parses the program's output into [alacritty_terminal](https://crates.io/crates/alacritty_terminal)'s
screen model (Apache-2.0) and runs the program on a pseudo terminal: ConPTY on Windows,
`posix_openpt` on Linux and Android. macOS is not supported: the plugin's setup fails with
`PluginFfiUnsupportedError` there, and its commands reject with that error.

```tsx
import { Window, createApp } from "@tarve/core";
import terminal, { Terminal, type TerminalSession } from "@tarve/plugin-terminal";

let session: TerminalSession | undefined;
const app = createApp(() => (
  <Window title="Terminal">
    {session ? <Terminal session={session} autoFocus style={{ flex: 1 }} /> : null}
  </Window>
), { plugins: [terminal] });
session = await terminal.client(app).open();           // the user's shell
// await terminal.client(app).open({ program: "pwsh.exe", args: ["-NoLogo"], cwd, env });
app.update();
```

`plugins/terminal/example/terminal.tsx` is a complete window
(`bun packages/core/cli.ts run plugins/terminal/example/terminal.tsx [program args…]`).

## Commands

- `open(options?)`: a terminal running `program` (default: `%COMSPEC%` on Windows, `$SHELL` or
  `/bin/sh` on Linux, `/system/bin/sh` on Android) with `args`, `cwd` and `env` added to the
  app's environment (`TERM=xterm-256color` and `COLORTERM=truecolor` outside Windows unless set).
- `create(options?)`: a terminal running no program; `feed` it output (a recording, a log).

Both take `cols`/`rows` (80 × 24 until a `<Terminal>` sizes it to its box), `scrollback`
(lines of history, default 10000) and `theme`.

## TerminalSession

| Member | What |
| --- | --- |
| `write(data)` | Input for the program (a string as UTF-8, or bytes); throws once 16 MiB wait for a program that does not read |
| `paste(text)` | A paste: line breaks as Enter sends them, bracketed once the program asked (`CSI ? 2004 h`) with every ESC and C0 control but Tab and line breaks left out, so the text cannot end the bracket. A promise: it settles once the program took all of it, which waits for the program to read; it fails past 16 MiB waiting, or when the terminal closes first |
| `feed(data)` | Output to parse, for a terminal running no program |
| `resize(cols, rows, cellWidth?, cellHeight?)` | The program gets the new size (`SIGWINCH`, ConPTY resize) |
| `takeFrame(request?)` | The rows whose drawing changed since the last frame (`decodeFrame` documents the shape) |
| `text(first, count)` | Lines of the view; a negative `first` reaches into the history |
| `access(first, count)` | Those lines with the cursor and the selection as UTF-16 offsets in them (what screen readers read) |
| `select(kind, col, row, { right, extend })`, `clearSelection()`, `selection()` | Cell, word, line and block selection and its text |
| `linkAt(col, row)` | The OSC 8 link under a cell |
| `scroll(lines)`, `scrollTo("top" \| "bottom")` | The view in the history |
| `setTheme(theme)` | Default colours: `foreground`, `background`, `cursor`, `cursorText`, `selectionBackground`, `selectionForeground`, the 16 `ansi` colours (`#rgb`/`#rrggbb`), `boldIsBright` |
| `focus(focused)` | Focus reports for programs that ask (`CSI ? 1004 h`) |
| `mode` | The modes the program set (`MODE_*`) |
| `title`, `exitCode`, `exited` | The OSC 0/2 title; the exit code and a promise of it once the program exited and its last output was read |
| `on("frame" \| "title" \| "bell" \| "exit" \| "clipboard", listener)` | Events from the library's threads, on the app's JS thread; `title` (the latest) and `bell` come with a `frame` event, at most once each a frame |
| `close()` | Hangs the program up (on Windows its console closes and it ends) |

## `<Terminal>`

Props: `session`, `id`, `fontFamily` (default `monospace`), `fontSize` (14), `lineHeight` (1.2),
`cursorBlink` (default false: the cursor a program asks to blink stays steady and no timer runs),
`copyOnSelect`, `allowClipboardWrite` (OSC 52; default false), `autoFocus`, `ariaLabel`,
`onLink` (Ctrl+click on a link, whatever its scheme; without it Ctrl+click opens only `http(s)`
and `mailto` links with the system's handler: `file:` and other links do nothing unless the app
takes them), `style`.

- **Keys.** The terminal is a text client taking raw keys (`textClient={{ keys: "raw" }}`, see
  TEXT_EDITING.md): keys reach the program as they go down, as xterm sends them (application
  cursor keys, modifiers as `CSI 1;m`, Ctrl letters by their place on the keyboard, Alt as an
  Escape prefix, AltGr text), Tab and Escape included. Ctrl+Shift+C / Ctrl+Insert copy,
  Ctrl+Shift+V / Shift+Insert paste, Ctrl+C copies while text is selected, Shift+PageUp/PageDown
  scroll the history. Ctrl+Tab and Ctrl+Shift+Tab move the focus out, and the app's hotkeys and
  menu accelerators run instead of the key, as Tarve keeps them for every raw client. The edit
  menus' Copy and Paste (context menu, the menu bar's Edit role) copy the selection and paste.
- **IME and soft keyboards.** An IME composes over the cursor (its candidates there too) and its
  commit, like a soft keyboard's text, goes to the program.
- **Mouse.** Drag to select (double click: word, triple: line, Alt: block, Shift: extend); right
  click copies the selection, or pastes; middle click pastes. A program that asks for the mouse
  (1000/1002/1003, SGR 1006, UTF-8 1005) gets presses, releases, moves and the wheel; Shift keeps
  them for selection. The wheel scrolls the history, or sends arrows to a full-screen program in
  alternate scroll mode.
- **Accessibility.** Screen readers read the terminal as a multi-line text box: its value is the
  view's text, its caret the cursor (or the selection), and new output is announced politely
  (while it has focus), both once output has been quiet for 300 ms. Only the lines new on the program's screen are announced: rows the output
  scrolled up are matched where they moved to, and a resize announces nothing.

## Performance

- The library's threads read the pseudo terminal (64 KiB reads, at most 8 ahead of the parser, so a
  fast writer is held back rather than buffered) and parse it, holding the screen for at most
  256 KiB at a time; the JS thread only takes frames.
- One `frame` event per terminal until the next frame is taken: output faster than the display
  costs one frame per display frame. A frame holds only the rows whose drawing changed (compared by
  a hash of their runs); output that scrolls the screen moves the rows drawn with one copy of the
  canvas and sends only the new rows.
- Input waits for the program: at most 256 KiB queue in the library, and a paste goes there in
  64 KiB chunks as the program reads; what is typed meanwhile follows it.
- A program setting its title or ringing the bell in a loop costs one `title` and one `bell`
  event a frame.
- An idle terminal runs no timer and draws nothing (unless `cursorBlink` is set and it has focus).

## Building

The native library is a standalone crate (`native/`, its own `[workspace]`):

```sh
bun run --cwd plugins/terminal build:native     # native/target/release (the tarve.native paths)
cd plugins/terminal/native && cargo ndk -t arm64-v8a -t x86_64 -P 26 build --release --target-dir target   # Android
```

`tarve build` embeds it in executables. Tests: `bun run test:plugins terminal` (the library, the
crate's tests, then the TypeScript tests over it: recorded output in `test/recordings`, frames,
programs on the pseudo terminal); `bun run smoke:terminal` drives the component in a window
(real keys on Windows, committed text elsewhere), measures `type`/`cat` of a 50 MB file (frame
intervals, rows per frame, input latency) and checks that the idle terminal presents nothing and
takes under 2% of a core.

## Limits

- The kitty keyboard protocol is off (alacritty_terminal's default): programs get xterm's keys.
- The numeric keypad sends what the digits and operators type, also in application keypad mode.
- Box-drawing and block characters are drawn as font glyphs centred in their cells.
- The canvas follows the window's scale as `app.inspect()` reports it when the terminal mounts,
  resizes or the zoom changes.
