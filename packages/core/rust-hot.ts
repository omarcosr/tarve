// Hot reload of a Rust app under `tarve dev`: the app is built with the tarve crate's `hot` feature
// (rust/tarve/src/hot.rs), which reads the literals of its `view!` markup through slots and listens
// on the pipe `TARVE_DEV_HOT` names. A save that changes nothing but the markup of `view!` calls is
// compared with the source the running app was built from by the macro crate itself
// (`tarve_macros::__hot!`, which rustc runs on a scratch file) and sent to the app, which applies it
// on its own thread. Anything else rebuilds and restarts the app, which opens where the last one was
// (`TARVE_DEV_STATE`). Node.js and Bun alike: node: modules only.
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { connect, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { CargoMessage, RustInputs } from "./rust-app";
import type { RustDevSteps } from "./rust-build";

/** A token of Rust source: its text and where it is (UTF-16 offsets). */
export interface RustToken { text: string; start: number; end: number }

const IDENT = /r#[A-Za-z_][A-Za-z0-9_]*|[\p{XID_Start}_][\p{XID_Continue}]*/uy;
const NUMBER = /[0-9](?:[eE][+-]|[0-9A-Za-z_]|\.(?=[0-9]))*/y;
const CHAR = /b?'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]{1,6}\}|[^\n])|[^\\'\n\r\t])'/uy;
const LIFETIME = /'(?:r#)?[\p{XID_Start}_][\p{XID_Continue}]*/uy;
const RAW_STRING = /(?:b|c)?r(#*)"/y;
const STRING = /(?:b|c)?"/y;

const at = (pattern: RegExp, source: string, index: number) => {
  pattern.lastIndex = index;
  return pattern.exec(source);
};

/**
 * The tokens of `source` as rustc reads them, closely enough to compare two versions: comments and
 * whitespace dropped (doc comments kept: they are attributes), each punctuation character a token.
 * Throws on an unterminated literal or comment.
 */
export function rustTokens(source: string): RustToken[] {
  const tokens: RustToken[] = [];
  const push = (start: number, end: number) => tokens.push({ text: source.slice(start, end), start, end });
  let i = 0;
  while (i < source.length) {
    const c = source[i]!;
    if (c === " " || c === "\n" || c === "\r" || c === "\t" || /\s/u.test(c)) { i++; continue; }
    if (source.startsWith("//", i)) {
      const end = source.indexOf("\n", i);
      const stop = end < 0 ? source.length : end;
      if ((source.startsWith("///", i) && !source.startsWith("////", i)) || source.startsWith("//!", i)) push(i, stop);
      i = stop;
      continue;
    }
    if (source.startsWith("/*", i)) {
      const start = i;
      let depth = 1;
      i += 2;
      while (depth > 0) {
        if (i >= source.length) throw new Error("an unterminated block comment");
        if (source.startsWith("/*", i)) { depth++; i += 2; } else if (source.startsWith("*/", i)) { depth--; i += 2; } else i++;
      }
      const doc = (source.startsWith("/**", start) && !source.startsWith("/***", start) && i - start > 4) || source.startsWith("/*!", start);
      if (doc) push(start, i);
      continue;
    }
    const raw = at(RAW_STRING, source, i);
    if (raw) {
      const close = `"${raw[1]}`;
      const end = source.indexOf(close, i + raw[0].length);
      if (end < 0) throw new Error("an unterminated raw string");
      push(i, end + close.length);
      i = end + close.length;
      continue;
    }
    const string = at(STRING, source, i);
    if (string) {
      let j = i + string[0].length;
      while (j < source.length && source[j] !== '"') j += source[j] === "\\" ? 2 : 1;
      if (j >= source.length) throw new Error("an unterminated string");
      j++;
      const suffix = at(IDENT, source, j);
      if (suffix) j += suffix[0].length;
      push(i, j);
      i = j;
      continue;
    }
    const char = at(CHAR, source, i) ?? (c === "'" ? at(LIFETIME, source, i) : null);
    if (char) { push(i, i + char[0].length); i += char[0].length; continue; }
    const word = at(IDENT, source, i) ?? at(NUMBER, source, i);
    if (word) { push(i, i + word[0].length); i += word[0].length; continue; }
    const width = c.codePointAt(0)! > 0xffff ? 2 : 1;
    push(i, i + width);
    i += width;
  }
  return tokens;
}

const OPEN: Record<string, string> = { "(": ")", "[": "]", "{": "}" };

/** A `view!` call: where it starts (`tarve::view!` from `tarve`) and its body's tokens. */
export interface ViewCall {
  /** The index of its first token and of its body's first and closing ones. */
  first: number;
  open: number;
  close: number;
}

/** The `view!` calls of `tokens`, a call inside another's body after it. Throws on unbalanced delimiters. */
export function viewCalls(tokens: RustToken[]): ViewCall[] {
  const calls: ViewCall[] = [];
  const closing: number[] = new Array(tokens.length).fill(-1);
  const stack: number[] = [];
  tokens.forEach((token, index) => {
    if (OPEN[token.text]) stack.push(index);
    else if (token.text === ")" || token.text === "]" || token.text === "}") {
      const open = stack.pop();
      if (open === undefined || OPEN[tokens[open]!.text] !== token.text) throw new Error(`an unbalanced \`${token.text}\``);
      closing[open] = index;
    }
  });
  if (stack.length) throw new Error(`an unclosed \`${tokens[stack.pop()!]!.text}\``);
  for (let index = 0; index + 2 < tokens.length; index++) {
    if (tokens[index]!.text !== "view" || tokens[index + 1]!.text !== "!" || !OPEN[tokens[index + 2]!.text]) continue;
    let first = index;
    const colons = (k: number) => k >= 2 && tokens[k - 1]!.text === ":" && tokens[k - 2]!.text === ":";
    while (colons(first) && first >= 3 && /^(?:r#)?[\p{XID_Start}_]/u.test(tokens[first - 3]!.text)) first -= 3;
    if (colons(first)) first -= 2;
    calls.push({ first, open: index + 2, close: closing[index + 2]! });
  }
  return calls;
}

/** The 1-based line and column (in characters, as rustc counts) of `offset` in `source`. */
export function lineColumn(source: string, offset: number): { line: number; column: number } {
  const before = source.slice(0, offset);
  const lineStart = before.lastIndexOf("\n") + 1;
  return { line: before.split("\n").length, column: [...source.slice(lineStart, offset)].length + 1 };
}

/** A file's `view!` calls whose markup an edit changed, as built and as saved. */
export interface ViewEdit {
  line: number;
  column: number;
  built: { body: string; column: number };
  saved: { body: string; column: number };
}

/**
 * What an edit of one file changed: `views` (with markup changed) when only the bodies of `view!`
 * calls differ, else the reason a rebuild is needed. An edit of comments or spacing alone changes
 * no view.
 */
export function viewEdits(built: string, saved: string): { views: ViewEdit[] } | { rebuild: string } {
  let before: RustToken[], after: RustToken[], callsBefore: ViewCall[], callsAfter: ViewCall[];
  try {
    before = rustTokens(built);
    callsBefore = viewCalls(before);
  } catch (error) {
    return { rebuild: `the source as built does not read: ${(error as Error).message}` };
  }
  try {
    after = rustTokens(saved);
    callsAfter = viewCalls(after);
  } catch (error) {
    return { rebuild: `${(error as Error).message} (outside the markup the app can take as it runs)` };
  }
  if (callsBefore.length !== callsAfter.length) return { rebuild: "a `view!` call was added or taken out" };
  const outside = (tokens: RustToken[], calls: ViewCall[]) => {
    const texts: string[] = [];
    let skipUntil = -1;
    tokens.forEach((token, index) => {
      if (index > skipUntil) {
        texts.push(token.text);
        const call = calls.find(each => each.open === index);
        if (call) skipUntil = call.close - 1;
      }
    });
    return texts;
  };
  const a = outside(before, callsBefore), b = outside(after, callsAfter);
  if (a.length !== b.length || a.some((text, index) => text !== b[index])) return { rebuild: "code outside the markup of `view!` changed" };
  const views: ViewEdit[] = [];
  callsBefore.forEach((call, index) => {
    const other = callsAfter[index]!;
    const body = (tokens: RustToken[], each: ViewCall) => tokens.slice(each.open + 1, each.close).map(token => token.text);
    const x = body(before, call), y = body(after, other);
    if (x.length === y.length && x.every((text, k) => text === y[k])) return;
    const { line, column } = lineColumn(built, before[call.first]!.start);
    const part = (source: string, tokens: RustToken[], each: ViewCall) => ({
      body: source.slice(tokens[each.open]!.end, tokens[each.close]!.start),
      column: lineColumn(source, tokens[each.open]!.end).column,
    });
    views.push({ line, column, built: part(built, before, call), saved: part(saved, after, other) });
  });
  if (views.some(view => /\$/.test(view.saved.body) || /\$/.test(view.built.body))) return { rebuild: "a `view!` in a macro's definition changed" };
  return { views };
}

interface Snapshot { mtimeMs: number; size: number; content: Buffer }

/** What `__hot!` answers for one view. */
interface ViewResult { file: string; line: number; column: number; result: { rebuild?: string } & Record<string, unknown> }

/** The app's answers on its pipe. */
type AppLine = { id?: number; ok?: boolean; rebuild?: string; frame?: number };

/** One connection to the app that runs now, opened when an edit is sent. */
class AppPipe {
  private socket: Socket | undefined;
  private pending = new Map<number, (line: AppLine) => void>();
  private buffer = "";
  constructor(readonly address: string, private readonly heard: (line: AppLine) => void) {}

  private open(): Promise<Socket> {
    if (this.socket && !this.socket.destroyed) return Promise.resolve(this.socket);
    return new Promise((resolveSocket, reject) => {
      const socket = connect(this.address);
      socket.setEncoding("utf8");
      socket.once("error", reject);
      socket.once("connect", () => {
        socket.off("error", reject);
        socket.on("error", () => socket.destroy());
        socket.on("close", () => {
          for (const answer of this.pending.values()) answer({ rebuild: "the app closed its pipe" });
          this.pending.clear();
        });
        socket.on("data", (chunk: string) => {
          this.buffer += chunk;
          const lines = this.buffer.split("\n");
          this.buffer = lines.pop()!;
          for (const text of lines) {
            if (!text.trim()) continue;
            const line = JSON.parse(text) as AppLine;
            const answer = line.id !== undefined && line.frame === undefined ? this.pending.get(line.id) : undefined;
            if (answer) {
              this.pending.delete(line.id!);
              answer(line);
            } else this.heard(line);
          }
        });
        this.socket = socket;
        resolveSocket(socket);
      });
    });
  }

  async send(id: number, views: ViewResult[]): Promise<AppLine> {
    const socket = await this.open();
    return new Promise(answer => {
      this.pending.set(id, answer);
      socket.write(`${JSON.stringify({ id, views })}\n`);
    });
  }

  close() {
    this.socket?.destroy();
  }
}

export interface RustHotOptions {
  /** The rustc command that compares views (default: `RUSTC`, else rustc as the app's folder picks it); tests run a stand-in. */
  rustc?: readonly [string, ...string[]];
  log?: (line: string) => void;
  error?: (line: string) => void;
}

export interface RustHot {
  /** Cargo's arguments that build the app with hot reload (the tarve dependency's `hot` feature). */
  args: string[];
  /** Reads Cargo's messages for the macro crate's library. */
  message(message: CargoMessage): void;
  /** `tarve dev`'s steps with hot reload: a save first tries the running app. */
  steps(steps: RustDevSteps): RustDevSteps;
  close(): void;
}

/** Hot reload for `tarve dev` of the app `manifest` names; `crate` is its name for the tarve dependency. */
export function rustHot(manifest: string, crate: string, options: RustHotOptions = {}): RustHot {
  const log = options.log ?? ((line: string) => console.log(line));
  const error = options.error ?? ((line: string) => console.error(line));
  const directory = mkdtempSync(join(tmpdir(), "tarve-rust-hot-"));
  const state = join(directory, "window.json");
  let macros: string | undefined;
  /** The inputs as the running app was built from them. */
  let built = new Map<string, Snapshot>();
  /** A save landed while a build read its inputs: what it read is not known. */
  let uncertain = false;
  /** The app asked for a rebuild (an edit that a view built after it could not take). */
  let asked: string | undefined;
  let pipe: AppPipe | undefined;
  let edits = 0;
  const packages = new Map<string, string | undefined>();
  const frames = new Map<number, number>();

  const heard = (line: AppLine) => {
    if (line.frame !== undefined) {
      const savedAt = frames.get(line.frame);
      frames.delete(line.frame);
      if (savedAt !== undefined) log(`tarve dev: hot reload on screen ${Math.round(Date.now() - savedAt)} ms after the save`);
    } else if (line.rebuild) {
      asked = line.rebuild;
      log(`tarve dev: ${line.rebuild}; rebuilding`);
      request?.();
    }
  };
  let request: (() => void) | undefined;

  /** The name of the package `file` is in: its nearest Cargo.toml's `[package] name`. */
  const packageOf = (file: string): string | undefined => {
    for (let directory = dirname(file); dirname(directory) !== directory; directory = dirname(directory)) {
      if (packages.has(directory)) return packages.get(directory);
      let text: string;
      try {
        text = readFileSync(join(directory, "Cargo.toml"), "utf8");
      } catch {
        continue;
      }
      const name = /^\[package\][^[]*?^\s*name\s*=\s*"([^"]+)"/m.exec(text)?.[1];
      packages.set(directory, name);
      if (name) return name;
    }
    return undefined;
  };

  const snapshot = (inputs: RustInputs, since: number) => {
    const next = new Map<string, Snapshot>();
    uncertain = false;
    for (const file of inputs.files) {
      try {
        const stat = statSync(file);
        if (stat.mtimeMs >= since) uncertain = true;
        next.set(file, { mtimeMs: stat.mtimeMs, size: stat.size, content: readFileSync(file) });
      } catch {
        // A file gone since the build: a save of it comes as a change.
      }
    }
    built = next;
  };

  /** Runs `__hot!` on the edited views: what each takes, from the macro crate the app was built with. */
  const compare = async (edited: { file: string; views: ViewEdit[] }[]): Promise<ViewResult[]> => {
    const n = ++edits;
    const source = join(directory, `edit${n}.rs`);
    const out = join(directory, `edit${n}.json`);
    const pad = (column: number) => " ".repeat(Math.max(0, column - 1));
    let text = `::tarve_macros::__hot!(${JSON.stringify(out)}\n`;
    for (const { file, views } of edited) {
      for (const view of views) {
        text += `[${JSON.stringify(file)} ${view.line} ${view.column} {\n${pad(view.built.column)}${view.built.body}\n} {\n${pad(view.saved.column)}${view.saved.body}\n}]\n`;
      }
    }
    writeFileSync(source, `${text});\n`);
    const [rustc, ...leading] = options.rustc ?? [process.env.RUSTC ?? "rustc"];
    const args = [...leading, "--edition", "2021", "--crate-type", "lib", "--crate-name", `tarve_hot_edit${n}`, "--emit=metadata", "-o", join(directory, `edit${n}.rmeta`), "--cap-lints", "allow", "-L", `dependency=${dirname(macros!)}`, "--extern", `tarve_macros=${macros}`, source];
    const child = spawn(rustc, args, { cwd: dirname(manifest), stdio: ["ignore", "ignore", "pipe"], windowsHide: true });
    let stderr = "";
    child.stderr!.setEncoding("utf8").on("data", (chunk: string) => { stderr += chunk; });
    const code = await new Promise<number | null>((done, fail) => {
      child.once("error", fail);
      child.once("close", done);
    });
    if (code !== 0) throw new Error(`rustc could not compare the views: ${stderr.trim().split("\n").slice(0, 6).join("\n")}`);
    const results = JSON.parse(readFileSync(out, "utf8")) as ViewResult[];
    rmSync(source, { force: true });
    rmSync(out, { force: true });
    rmSync(join(directory, `edit${n}.rmeta`), { force: true });
    return results;
  };

  /** Applies the saved edits to the running app; false when a rebuild must. */
  const tryHot = async (): Promise<boolean> => {
    const begun = performance.now();
    const rebuild = (reason: string) => {
      log(`tarve dev: ${reason}; rebuilding`);
      return false;
    };
    if (asked) {
      asked = undefined;
      return false;
    }
    if (uncertain) return rebuild("a file was saved while the app was building");
    if (!macros || !pipe) return false;
    const edited: { file: string; views: ViewEdit[] }[] = [];
    let newest = 0;
    for (const [file, was] of built) {
      let stat;
      try {
        stat = statSync(file);
      } catch {
        return rebuild(`${file} is gone`);
      }
      if (stat.mtimeMs === was.mtimeMs && stat.size === was.size) continue;
      const content = readFileSync(file);
      if (content.equals(was.content)) continue;
      newest = Math.max(newest, stat.mtimeMs);
      if (!file.endsWith(".rs")) return rebuild(`${file} changed`);
      const change = viewEdits(was.content.toString("utf8"), content.toString("utf8"));
      if ("rebuild" in change) return rebuild(`${file}: ${change.rebuild}`);
      if (!change.views.length) continue;
      if (packageOf(file) === "tarve") return rebuild(`${file}: the tarve crate's own markup changed`);
      edited.push({ file: realpathSync.native(file), views: change.views });
    }
    if (!edited.length) {
      if (newest > 0) log("tarve dev: only comments or spacing changed; the app keeps running");
      return newest > 0;
    }
    let results: ViewResult[];
    try {
      results = await compare(edited);
    } catch (failure) {
      return rebuild((failure as Error).message);
    }
    const compared = performance.now();
    const broken = results.filter(view => view.result.rebuild?.startsWith("the view has errors: "));
    if (broken.length) {
      for (const view of broken) error(`tarve dev: ${view.file}:${view.line}:${view.column}: ${view.result.rebuild!.slice("the view has errors: ".length)}`);
      error("tarve dev: the app keeps running as it was.");
      return true;
    }
    const refused = results.find(view => view.result.rebuild);
    if (refused) return rebuild(`${refused.file}:${refused.line}: ${refused.result.rebuild}`);
    const id = edits;
    frames.set(id, newest);
    let answer: AppLine;
    try {
      answer = await pipe.send(id, results);
    } catch (failure) {
      frames.delete(id);
      return rebuild(`the app's pipe: ${(failure as Error).message}`);
    }
    if (!answer.ok) {
      frames.delete(id);
      return rebuild(answer.rebuild ?? "the app did not take the edit");
    }
    const views = `${results.length} view${results.length === 1 ? "" : "s"}`;
    log(`tarve dev: hot reloaded ${views} in ${Math.round(performance.now() - begun)} ms (compared in ${Math.round(compared - begun)} ms, applied in ${Math.round(performance.now() - compared)} ms)`);
    return true;
  };

  const address = () => process.platform === "win32"
    ? `\\\\.\\pipe\\tarve-hot-${process.pid}-${randomBytes(8).toString("hex")}`
    : join(directory, `${randomBytes(4).toString("hex")}.sock`);

  return {
    args: ["--features", `${crate}/hot`],
    message(message) {
      if (message.reason !== "compiler-artifact" || message.target?.name !== "tarve_macros" || !message.target.kind.includes("proc-macro")) return;
      macros = message.filenames?.find(file => /\.(dll|so|dylib)$/.test(file)) ?? macros;
    },
    steps(steps) {
      let started = 0;
      return {
        build: async () => {
          started = Date.now();
          return steps.build();
        },
        inputs: executable => {
          const inputs = steps.inputs(executable);
          snapshot(inputs, started);
          return inputs;
        },
        start: (executable, env) => {
          pipe?.close();
          pipe = new AppPipe(address(), heard);
          return steps.start(executable, { ...env, TARVE_DEV_HOT: pipe.address, TARVE_DEV_STATE: state });
        },
        hot: async ask => {
          request = ask;
          return tryHot();
        },
      };
    },
    close() {
      pipe?.close();
      rmSync(directory, { recursive: true, force: true });
    },
  };
}
