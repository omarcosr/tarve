// A terminal of the native library: its screen model and, once spawned, the program on its
// pseudo terminal. The plugin makes them (`terminal.client(app).open()`); `<Terminal>` shows one.
import type { AppHandle } from "@tarve/core";
import { decodeFrame, type Frame } from "./frame";
import { encodePaste } from "./input";
import { BELL_RANG, EVENT_CLIPBOARD, EVENT_EXIT, EVENT_ROOM, EVENT_WAKE, FAILED, FRAME_CURSOR_OFF, FRAME_FOCUSED, FRAME_FULL, FULL, TITLE_CHANGED, bytesOut, spawnSpec, textOut, utf8, type TerminalLibrary } from "./native";

/** What screen readers read of rows of the view (`TerminalSession.access`): offsets are UTF-16, in `text`. */
export interface TerminalAccess {
  text: string;
  /** The cursor, while it shows on those rows. */
  cursor?: number;
  /** The selection cut to those rows, `end` past its last character. */
  selection?: { start: number; end: number };
}

/** Colours the program did not set, as `#rgb` or `#rrggbb`. */
export interface TerminalTheme {
  foreground?: string;
  background?: string;
  cursor?: string;
  cursorText?: string;
  selectionBackground?: string;
  selectionForeground?: string;
  /** The 16 ANSI colours: black, red, green, yellow, blue, magenta, cyan, white, then their bright ones. */
  ansi?: readonly string[];
  /** Bold text in one of the 8 normal colours shows its bright one (default true). */
  boldIsBright?: boolean;
}

export interface TerminalSessionEvents {
  /** The screen changed: a frame is waiting (`takeFrame`). Once until the next frame is taken. */
  frame: () => void;
  /** The program set its title (OSC 0/2), or reset it (undefined): with a `frame` event, once for all it set since the last one. */
  title: (title: string | undefined) => void;
  /** With a `frame` event, once however often the bell rang since the last one. */
  bell: () => void;
  /** The program exited and its last output was read. */
  exit: (code: number) => void;
  /** The program asked to copy text (OSC 52). */
  clipboard: (text: string) => void;
}

export interface FrameRequest {
  /** The canvas was cleared: every row comes. */
  full?: boolean;
  /** The blinking cursor's off phase. */
  cursorOff?: boolean;
  /** The terminal has keyboard focus (an unfocused block cursor is hollow). */
  focused?: boolean;
}

export type SelectionKind = "cell" | "word" | "line" | "block";
const SELECTION_KINDS: Record<SelectionKind, number> = { cell: 1, word: 2, line: 3, block: 4 };
/** Input goes to the native queue in chunks of at most this many bytes (cut between characters). */
const INPUT_CHUNK = 64 * 1024;
/** Input waiting here for the program to read it at most: past it `write` and `paste` fail. */
export const INPUT_WAITING_CAP = 16 * 1024 * 1024;

const decoder = new TextDecoder();

function themeWord(color: string | undefined, name: string): number {
  if (color === undefined) return 0;
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color)?.[1];
  if (!hex) throw new TypeError(`terminal theme: ${name} must be #rgb or #rrggbb, not ${JSON.stringify(color)}`);
  const full = hex.length === 3 ? [...hex].map(digit => digit + digit).join("") : hex;
  return (0x01000000 | parseInt(full, 16)) >>> 0;
}

/** The `tt_palette` words of a theme (lib.rs documents them). */
export function paletteWords(theme: TerminalTheme): Uint8Array {
  const ansi = theme.ansi ?? [];
  if (ansi.length > 16) throw new TypeError(`terminal theme: ansi holds 16 colours, not ${ansi.length}`);
  const words = new Uint32Array(23);
  words[0] = theme.boldIsBright === false ? 0 : 1;
  const named = [theme.foreground, theme.background, theme.cursor, theme.cursorText, theme.selectionBackground, theme.selectionForeground];
  const names = ["foreground", "background", "cursor", "cursorText", "selectionBackground", "selectionForeground"];
  named.forEach((color, index) => { words[1 + index] = themeWord(color, names[index]!); });
  ansi.forEach((color, index) => { words[7 + index] = themeWord(color, `ansi[${index}]`); });
  return new Uint8Array(words.buffer);
}

export interface SpawnRequest {
  program: string;
  args: readonly string[];
  cwd: string | undefined;
  env: Readonly<Record<string, string>>;
}

export class TerminalSession {
  /** The program's title (OSC 0/2), undefined while it set none. */
  title: string | undefined;
  /** The program's exit code once it exited. */
  exitCode: number | undefined;
  /** Settles with the exit code once the program exited and its output was read; never for a terminal running none. */
  readonly exited: Promise<number>;
  #library: TerminalLibrary;
  #closed = false;
  #frame = new Uint8Array(64 * 1024);
  #listeners: { [K in keyof TerminalSessionEvents]: Set<TerminalSessionEvents[K]> } = { frame: new Set(), title: new Set(), bell: new Set(), exit: new Set(), clipboard: new Set() };
  /** Input the native queue refused until the program reads (`EVENT_ROOM`), in order; a paste's last chunk settles it. */
  #waiting: { bytes: Uint8Array; done?: () => void; fail?: (error: Error) => void }[] = [];
  #waitingBytes = 0;
  #exited!: (code: number) => void;
  #forget: () => void;

  /** @internal The plugin makes sessions. */
  constructor(library: TerminalLibrary, readonly app: AppHandle, readonly id: number, forget: () => void) {
    this.#library = library;
    this.#forget = forget;
    this.exited = new Promise(resolve => { this.#exited = resolve; });
  }

  get closed(): boolean { return this.#closed; }

  #live(): number {
    if (this.#closed) throw new Error(`terminal ${this.id} is closed`);
    return this.id;
  }

  /** @internal Starts the program; once per terminal. */
  spawn(request: SpawnRequest): void {
    const spec = spawnSpec(request.program, request.args, request.cwd, request.env);
    const error = new Uint8Array(1024);
    const result = this.#library.symbols.tt_spawn(this.#live(), spec, spec.length, error, error.length);
    if (result === FAILED) {
      const end = error.indexOf(0);
      throw new Error(`terminal: could not start ${request.program}: ${decoder.decode(error.subarray(0, end < 0 ? error.length : end))}`);
    }
    if (result !== 0) throw new Error(`terminal: could not start ${request.program} (${result})`);
  }

  /**
   * Input for the program: what a key sends, text it should read. Dropped once it exited. While
   * the program does not read, it waits behind what came before; past `INPUT_WAITING_CAP`
   * waiting bytes this throws.
   */
  write(data: string | Uint8Array): void {
    const refused = this.#input(utf8(data));
    if (refused) throw refused;
  }

  /**
   * Text pasted into the program: bracketed when it asked for that (`CSI ? 2004 h`). Settles once
   * all of it is queued for the program, which takes as long as the program takes to read it;
   * fails past `INPUT_WAITING_CAP` waiting bytes, or when the terminal closes first.
   */
  paste(text: string): Promise<void> {
    return new Promise((resolve, reject) => {
      const refused = this.#input(utf8(encodePaste(text, this.mode)), { done: resolve, fail: reject });
      if (refused) reject(refused);
    });
  }

  /** Queues input behind what waits; the error, queuing nothing, past `INPUT_WAITING_CAP`. */
  #input(bytes: Uint8Array, settle?: { done: () => void; fail: (error: Error) => void }): Error | undefined {
    const id = this.#live();
    if (this.#waitingBytes + bytes.length > INPUT_WAITING_CAP) {
      const mib = (count: number) => (count / 1024 / 1024).toFixed(1);
      return new Error(`terminal ${id}: the program is not reading its input: ${mib(this.#waitingBytes)} MiB wait for it, and ${mib(bytes.length)} MiB more would pass the ${mib(INPUT_WAITING_CAP)} MiB limit`);
    }
    if (!bytes.length) return void settle?.done();
    for (let at = 0; at < bytes.length;) {
      let end = Math.min(bytes.length, at + INPUT_CHUNK);
      while (end < bytes.length && (bytes[end]! & 0xc0) === 0x80) end--;
      this.#waiting.push({ bytes: bytes.subarray(at, end) });
      at = end;
    }
    Object.assign(this.#waiting.at(-1)!, settle);
    this.#waitingBytes += bytes.length;
    this.#pump();
    return undefined;
  }

  /** Hands waiting input to the native queue until it refuses some (the program is not reading). */
  #pump(): void {
    while (this.#waiting.length) {
      const next = this.#waiting[0]!;
      if (this.#library.symbols.tt_write(this.id, next.bytes, next.bytes.length) === FULL) return;
      this.#waiting.shift();
      this.#waitingBytes -= next.bytes.length;
      next.done?.();
    }
  }

  /** Parses `data` as the program's output: for a terminal running no program (a recording, a log). */
  feed(data: string | Uint8Array): void {
    const bytes = utf8(data);
    if (bytes.length) this.#library.symbols.tt_feed(this.#live(), bytes, bytes.length);
  }

  /** What the terminal answered to queries in what was fed, and what was written, while no program runs. */
  takeReplies(): string {
    const id = this.#live();
    return textOut((out, cap) => this.#library.symbols.tt_replies(id, out, cap)) ?? "";
  }

  /** A new size in cells; the cell size in pixels answers `CSI 14 t`. */
  resize(cols: number, rows: number, cellWidth = 0, cellHeight = 0): void {
    this.#library.symbols.tt_resize(this.#live(), cols, rows, Math.round(cellWidth), Math.round(cellHeight));
  }

  /** The modes the program set (`MODE_*` of the frame module). */
  get mode(): number {
    return this.#library.symbols.tt_mode(this.#live());
  }

  /** Whether the terminal has keyboard focus: a program that asked hears it (`CSI ? 1004 h`). */
  focus(focused: boolean): void {
    this.#library.symbols.tt_focus(this.#live(), focused ? 1 : 0);
  }

  setTheme(theme: TerminalTheme): void {
    const words = paletteWords(theme);
    this.#library.symbols.tt_palette(this.#live(), words, words.length);
  }

  /** The rows whose drawing changed since the frame taken last. */
  takeFrame(request: FrameRequest = {}): Frame {
    const flags = (request.full ? FRAME_FULL : 0) | (request.cursorOff ? FRAME_CURSOR_OFF : 0) | (request.focused ? FRAME_FOCUSED : 0);
    const id = this.#live();
    for (;;) {
      const length = this.#library.symbols.tt_frame(id, this.#frame, this.#frame.length, flags);
      if (length < 0) throw new Error(`terminal ${id}: no frame (${length})`);
      if (length <= this.#frame.length) return decodeFrame(this.#frame, length);
      this.#frame = new Uint8Array(2 ** Math.ceil(Math.log2(length)));
    }
  }

  /** Scrolls the view `lines` into the history (negative: back down). Returns the lines scrolled back. */
  scroll(lines: number): number {
    return this.#library.symbols.tt_scroll(this.#live(), Math.max(-0x7fffffff, Math.min(0x7ffffffe, Math.trunc(lines))));
  }

  scrollTo(where: "top" | "bottom"): number {
    return this.#library.symbols.tt_scroll(this.#live(), where === "top" ? 0x7fffffff : -0x80000000);
  }

  /** Starts a selection at a cell of the view (`right`: the cell's right half), or extends the current one to it. */
  select(kind: SelectionKind, col: number, row: number, options: { right?: boolean; extend?: boolean } = {}): void {
    this.#library.symbols.tt_select(this.#live(), SELECTION_KINDS[kind], col, row, (options.right ? 1 : 0) | (options.extend ? 2 : 0));
  }

  clearSelection(): void {
    this.#library.symbols.tt_select(this.#live(), 0, 0, 0, 0);
  }

  /** The selected text ("" when nothing is). */
  selection(): string {
    const id = this.#live();
    return textOut((out, cap) => this.#library.symbols.tt_selection(id, out, cap)) ?? "";
  }

  /** The OSC 8 link under a cell of the view. */
  linkAt(col: number, row: number): string | undefined {
    const id = this.#live();
    return textOut((out, cap) => this.#library.symbols.tt_link(id, col, row, out, cap), 256);
  }

  /** `count` lines from row `first` of the view (negative: the history above it), trailing blanks cut. */
  text(first: number, count: number): string {
    const id = this.#live();
    return textOut((out, cap) => this.#library.symbols.tt_text(id, first, count, out, cap)) ?? "";
  }

  /** `text(first, count)` with the cursor and the selection placed in it. */
  access(first: number, count: number): TerminalAccess {
    const id = this.#live();
    const bytes = bytesOut((out, cap) => this.#library.symbols.tt_access(id, first, count, out, cap));
    if (!bytes || bytes.length < 12) return { text: "" };
    const header = new DataView(bytes.buffer, bytes.byteOffset, 12);
    const [cursor, start, end] = [0, 4, 8].map(at => header.getInt32(at, true));
    const access: TerminalAccess = { text: decoder.decode(bytes.subarray(12)) };
    if (cursor! >= 0) access.cursor = cursor;
    if (start! >= 0) access.selection = { start: start!, end: end! };
    return access;
  }

  /** Resolves with the exit code once the program exited, or undefined after `timeoutMs` (a worker thread waits). */
  async wait(timeoutMs: number): Promise<number | undefined> {
    const code = await this.#library.symbols.tt_wait(this.#live(), timeoutMs);
    return code === -0x80000000 ? undefined : code;
  }

  on<K extends keyof TerminalSessionEvents>(event: K, listener: TerminalSessionEvents[K]): () => void {
    const listeners = this.#listeners[event] as Set<TerminalSessionEvents[K]>;
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  }

  /** Ends the terminal: its program is hung up (on Windows its console closes). A paste still waiting fails. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#forget();
    this.#library.symbols.tt_close(this.id);
    const waiting = this.#waiting.splice(0);
    this.#waitingBytes = 0;
    for (const input of waiting) input.fail?.(new Error(`terminal ${this.id} closed before its program read the paste`));
  }

  /** @internal An event of the native library about this terminal. */
  handle(kind: number, payload: Uint8Array): void {
    switch (kind) {
      case EVENT_WAKE: {
        const events = Math.max(0, this.#library.symbols.tt_events(this.id));
        if (events & TITLE_CHANGED) {
          this.title = textOut((out, cap) => this.#library.symbols.tt_title(this.id, out, cap));
          for (const listener of [...this.#listeners.title]) listener(this.title);
        }
        if (events & BELL_RANG) for (const listener of [...this.#listeners.bell]) listener();
        for (const listener of [...this.#listeners.frame]) listener();
        break;
      }
      case EVENT_ROOM:
        this.#pump();
        break;
      case EVENT_EXIT: {
        const code = new DataView(payload.buffer, payload.byteOffset, payload.byteLength).getInt32(0, true);
        this.exitCode = code;
        this.#exited(code);
        for (const listener of [...this.#listeners.exit]) listener(code);
        break;
      }
      case EVENT_CLIPBOARD:
        for (const listener of [...this.#listeners.clipboard]) listener(decoder.decode(payload));
        break;
    }
  }
}
