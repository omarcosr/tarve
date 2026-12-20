// @tarve/plugin-terminal in a window: a shell on the pseudo terminal (cmd.exe on ConPTY, bash on
// Linux) drawn on the canvas, in a text client taking raw keys. On Windows keys typed with
// SendInput reach it (Tab and Escape are the shell's, Ctrl+C interrupts, Up recalls, Ctrl+Tab and
// Ctrl+Shift+Tab leave it; they take the foreground, so verify runs it only with
// TARVE_BACKGROUND=0); everywhere text a soft keyboard commits does too (the scripted text input),
// an IME composes over the cursor and its commit reaches the shell, a drag selects, vim takes the
// alternate screen and gives the shell's back, and one typed character redraws one row. Then
// `cat` (`type`) of a 50 MB file: the time it takes, the frames drawn meanwhile (their intervals,
// rows, shifts, native frame phases) and how long input made during it took to reach the app;
// then the idle terminal: no frames, next to no CPU.
//   bun run build:native && bun run build:plugin-terminal && bun scripts/smoke-terminal.tsx
import { Button, Window, createApp } from "@tarve/core";
import { strict as assert } from "node:assert";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import terminal, { MODE_ALT_SCREEN, Terminal, TerminalSession, type Frame, type FrameRequest } from "../plugins/terminal/src/index";

const windows = process.platform === "win32";
const TITLE = "terminal smoke";
// Waits re-check their condition on what can change it: a frame drawn, an app event, an exit.
const checks = new Set<() => void>();
const recheck = () => { for (const check of [...checks]) check(); };
// Every frame the window draws, as the plugin took it.
const frames: { at: number; rows: number; shift: number; full: boolean; cols: number; gridRows: number; cursorCol: number }[] = [];
const take = TerminalSession.prototype.takeFrame;
TerminalSession.prototype.takeFrame = function (this: TerminalSession, request?: FrameRequest) {
  const frame: Frame = take.call(this, request);
  frames.push({ at: performance.now(), rows: frame.changed.length, shift: frame.shift, full: frame.full, cols: frame.cols, gridRows: frame.rows, cursorCol: frame.cursorCol });
  // Once the view painted it.
  queueMicrotask(recheck);
  return frame;
};
/** Resolves after `ms`: a measurement window, not a wait for something to happen. */
const windowOf = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

let session: TerminalSession | undefined;
const app = createApp(() => (
  <Window title={TITLE} width={820} height={500} level="alwaysOnTop" position="top-left">
    {session ? <Terminal id="term" session={session} autoFocus style={{ flex: 1 }} /> : null}
    <Button id="after">After the terminal</Button>
  </Window>
), { debug: true, plugins: [terminal], onError: event => { console.error(event.error); process.exit(1); } });
await app.ready;
app.onEvent(recheck);
session = await terminal.client(app).open(windows
  ? { program: "cmd.exe", args: ["/d", "/q", "/k", "prompt $g$s"] }
  : { program: "/bin/bash", args: ["--norc", "--noprofile", "-i"], env: { PS1: "> " } });
void session.exited.then(recheck);
app.update();

const screen = () => session!.text(0, 200);
/** Until `predicate` holds, checked now and on every frame, app event and exit; fails after `timeout`. */
function until(label: string, predicate: () => boolean | Promise<boolean>, timeout = 10_000): Promise<void> {
  return new Promise((resolve, reject) => {
    let running = false, again = false;
    const finish = (error?: Error) => {
      clearTimeout(timer);
      checks.delete(check);
      if (error) reject(error); else resolve();
    };
    const check = async () => {
      if (running) { again = true; return; }
      running = true;
      try {
        do {
          again = false;
          if (await predicate()) return finish();
        } while (again);
      } catch (error) {
        finish(error as Error);
      } finally {
        running = false;
      }
    };
    const timer = setTimeout(() => finish(new Error(`${label}: timed out; the screen shows ${JSON.stringify(screen())}`)), timeout);
    checks.add(check);
    void check();
  });
}
const lines = () => screen().split("\n");
const lastLine = () => lines().filter(line => line.trim()).at(-1) ?? "";
/** Until `ms` passed without a frame or an app event: after the view's screen-reader settle (300 ms) when longer. */
function quiet(ms = 400): Promise<void> {
  return new Promise(resolve => {
    let timer = setTimeout(done, ms);
    const restart = () => { clearTimeout(timer); timer = setTimeout(done, ms); };
    checks.add(restart);
    function done() { checks.delete(restart); resolve(); }
  });
}

await until("the prompt", () => lastLine().startsWith(">"));
const focusIs = async (id: string) => (await app.inspect()).focused === id;
await until("the terminal's focus", () => focusIs("term"));

// The canvas shows the prompt: once a frame with the cursor past "> " is drawn, the first column
// (narrower than a cell: cols cells of more than width / (cols + 1) fit) is not all one colour.
const bitmap = app.canvas("term-canvas").getContext("2d");
const firstColumnColours = () => {
  const drawn = frames.at(-1);
  if (!drawn || drawn.cursorCol < 2) return 0;
  const band = bitmap.getImageData(0, 0, Math.max(1, Math.floor(bitmap.width / (drawn.cols + 1))), bitmap.height).data;
  const seen = new Set<number>();
  for (let at = 0; at < band.length; at += 4) seen.add(band[at]! << 16 | band[at + 1]! << 8 | band[at + 2]!);
  return seen.size;
};
await until("the prompt drawn on the canvas", () => firstColumnColours() > 1);

/** Text as a soft keyboard commits it: to the focused text client, which hands it on. */
const commit = (text: string) => app.debug({ type: "input", action: "text", text });

// Windows: real keys (SendInput) into the foreground window.
type Keys = { press(...vks: number[]): void; type(text: string): void };
let keys: Keys | undefined;
const [TAB, ENTER, SHIFT, CONTROL, ESCAPE, UP, C] = [0x09, 0x0d, 0x10, 0x11, 0x1b, 0x26, 0x43];
if (windows) {
  const { dlopen, FFIType } = await import("bun:ffi");
  const u = dlopen("user32.dll", {
    FindWindowExW: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.ptr], returns: FFIType.ptr },
    GetWindowThreadProcessId: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.u32 },
    GetForegroundWindow: { args: [], returns: FFIType.ptr },
    SendInput: { args: [FFIType.u32, FFIType.ptr, FFIType.i32], returns: FFIType.u32 },
  }).symbols;
  const wide = (text: string) => Buffer.from(text + "\0", "utf16le");
  let main: ReturnType<typeof u.FindWindowExW> = null;
  for (let at = u.FindWindowExW(null, null, null, wide(TITLE)), pid = new Uint32Array(1); at; at = u.FindWindowExW(null, at, null, wide(TITLE))) {
    u.GetWindowThreadProcessId(at, pid);
    if (pid[0] === process.pid) main = at;
  }
  assert.ok(main, "the window");
  app.activate();
  await until("the window in the foreground", () => u.GetForegroundWindow() === main);
  // KEYBDINPUT in a 40-byte INPUT: wVk at 8, wScan at 10, dwFlags at 12 (2 up, 4 Unicode).
  const keyInput = (vk: number, scan: number, flags: number) => {
    const input = Buffer.alloc(40);
    input.writeUInt32LE(1, 0);
    input.writeUInt16LE(vk, 8);
    input.writeUInt16LE(scan, 10);
    input.writeUInt32LE(flags, 12);
    return input;
  };
  const send = (...inputs: Buffer[]) => assert.equal(u.SendInput(inputs.length, Buffer.concat(inputs), 40), inputs.length, "SendInput");
  keys = {
    press: (...vks) => send(...vks.map(vk => keyInput(vk, 0, 0)), ...[...vks].reverse().map(vk => keyInput(vk, 0, 2))),
    type: text => send(...[...text].flatMap(ch => [keyInput(0, ch.charCodeAt(0), 4), keyInput(0, ch.charCodeAt(0), 4 | 2)])),
  };
}
const enter = () => keys ? keys.press(ENTER) : session!.write("\r");
const typeText = (text: string) => keys ? keys.type(text) : commit(text);

let keyChecks = "real keys are sent on Windows only";
if (keys) {
  // Typed keys reach cmd: the line is echoed, Enter runs it.
  keys.type("echo tarve-keys");
  await until("the typed line", () => lastLine().includes("echo tarve-keys"));
  keys.press(ENTER);
  await until("the command's output", () => lines().some(line => line.trim() === "tarve-keys"));
  // Tab completes in cmd and keeps the focus in the terminal.
  keys.press(TAB);
  await quiet();
  assert.equal((await app.inspect()).focused, "term", "Tab leaves the focus in the terminal");
  keys.press(ESCAPE);
  // Ctrl+Tab and Ctrl+Shift+Tab are the way out.
  keys.press(CONTROL, TAB);
  await until("Ctrl+Tab leaves the terminal", () => focusIs("after"));
  app.focus("term");
  await until("the terminal's focus again", () => focusIs("term"));
  keys.press(CONTROL, SHIFT, TAB);
  await until("Ctrl+Shift+Tab leaves the terminal", async () => !(await focusIs("term")));
  app.focus("term");
  await until("the terminal's focus once more", () => focusIs("term"));
  // Ctrl+C interrupts a running program; Up recalls the last command line; Escape clears it.
  keys.type("ping -n 30 127.0.0.1");
  keys.press(ENTER);
  await until("ping running", () => screen().includes("127.0.0.1:"));
  keys.press(CONTROL, C);
  await until("ping interrupted", () => lastLine().startsWith(">") && screen().includes("^C"));
  keys.press(UP);
  await until("the command recalled", () => lastLine().includes("ping -n 30 127.0.0.1"));
  keys.press(ESCAPE);
  await until("the line cleared", () => lastLine().trim() === ">");
  keyChecks = "typing, Enter, Tab (focus kept), Ctrl+C, Up and Escape reached cmd; Ctrl+Tab and Ctrl+Shift+Tab left the terminal";
} else {
  commit("echo tarve-keys");
  await until("the committed line", () => lastLine().includes("echo tarve-keys"));
  enter();
  await until("the command's output", () => lines().some(line => line.trim() === "tarve-keys"));
}

// An IME composes over the cursor; what it commits comes to the program.
typeText("echo ");
await until("the typed text", () => lastLine().includes("echo"));
app.debug({ type: "input", action: "imeEnable" });
app.debug({ type: "input", action: "imePreedit", text: "日本語", cursor: [9, 9] });
await until("the composition over the cursor", async () => (await app.inspect()).nodes.some(node => node.id === "term-composition"));
assert.ok(!lastLine().includes("日本語"), "a composition reaches the program only when committed");
app.debug({ type: "input", action: "imeCommit", text: "日本語" });
await until("the committed text", () => lastLine().includes("echo 日本語"));
app.debug({ type: "input", action: "imeDisable" });
await until("the composition gone", async () => !(await app.inspect()).nodes.some(node => node.id === "term-composition"));
enter();
await until("its output", () => lines().some(line => line.trim() === "日本語"));

// A drag along the row of the command's output selects its text.
const outputRow = lines().findIndex(line => line.trim() === "tarve-keys");
const canvasBox = (await app.inspect()).nodes.find(node => node.id === "term-canvas")!;
const rowY = canvasBox.y + (outputRow + 0.5) * canvasBox.height / frames.at(-1)!.gridRows;
app.debug({ type: "input", action: "move", x: canvasBox.x + 2, y: rowY });
app.debug({ type: "input", action: "down" });
app.debug({ type: "input", action: "move", x: canvasBox.x + canvasBox.width - 4, y: rowY });
app.debug({ type: "input", action: "up" });
await until("the selection", () => session!.selection().length > 0);
const selected = session.selection();
assert.equal(selected.trim(), "tarve-keys", "the drag selected the row's text");
session.clearSelection();

// A full-screen program on the alternate screen.
const vim = windows ? "C:\\Program Files\\Git\\usr\\bin\\vim.exe" : "/usr/bin/vim";
let fullScreen = `${vim} is not installed: the full-screen check did not run`;
if (existsSync(vim)) {
  session.write(`"${vim}" -u NONE -N -i NONE -n\r`);
  await until("vim's screen", () => lines().filter(line => line.startsWith("~")).length > 5);
  const alternate = (session.mode & MODE_ALT_SCREEN) !== 0;
  // Typed text reaches vim through the field, after bytes written directly: each step waits for the last.
  typeText("ihello from vim");
  await until("vim's text", () => screen().startsWith("hello from vim"));
  session.write("\x1b");
  await until("vim's normal mode", () => !lastLine().includes("-- INSERT --"));
  typeText(":q!");
  await until("vim's command line", () => lastLine().startsWith(":q!"));
  enter();
  await until("back from vim", () => (session!.mode & MODE_ALT_SCREEN) === 0 && lastLine().startsWith(">"));
  assert.ok(screen().includes("tarve-keys"), "the shell's screen came back as it was");
  fullScreen = alternate ? "vim drew on the alternate screen and the shell's came back" : "vim drew its screen (no alternate screen switch reached the terminal) and the shell's came back";
}

let otherShell = "";
if (windows) {
  // PowerShell on its own pseudo terminal.
  const pwsh = await terminal.client(app).open({ program: "powershell.exe", args: ["-NoLogo", "-NoProfile", "-Command", "Write-Output tarve-pwsh; exit 3"] });
  assert.equal(await pwsh.exited, 3);
  assert.ok(pwsh.text(0, 10).includes("tarve-pwsh"), pwsh.text(0, 10));
  pwsh.close();
  otherShell = "PowerShell ran and exited with its code";
}

// One character typed redraws one row.
await quiet();
const before = frames.length;
typeText("x");
await until("the typed character drawn", () => frames.length > before && lastLine().endsWith("x"));
await quiet();
// Output can leave every row as it was: its frame has no rows and draws nothing.
const typedFrames = frames.slice(before);
const typedRows = typedFrames.map(frame => frame.rows);
session.write(windows ? "\x1b" : "\x15");
await until("the line cleared", () => lastLine().trim() === ">");

// `cat` of a 50 MB file.
const directory = mkdtempSync(join(tmpdir(), "tarve-terminal-"));
const file = join(directory, "big.txt");
const text: string[] = [];
let size = 0;
for (let n = 0; size < 50 * 1024 * 1024; n++) {
  const line = `${String(n).padStart(8, "0")} ${"the quick brown fox jumps over the lazy dog ".repeat(2)}\r\n`;
  text.push(line);
  size += line.length;
}
writeFileSync(file, text.join(""));
await quiet();
await app.stats({ reset: true });
const startFrame = frames.length;
const intervals: number[] = [];
let lastTick = 0, ticking = true;
const tick = (time: number) => { if (lastTick) intervals.push(time - lastTick); lastTick = time; if (ticking) app.requestAnimationFrame(tick); };
app.requestAnimationFrame(tick);
// Input during the output: on Windows Shift alone (it writes nothing) from SendInput to the
// terminal's `textKey`; elsewhere a zero-width space committed until its `textInput` (the shell
// reads them once the file is out).
const inputLatency: number[] = [];
let sentAt = 0;
const offInput = app.onEvent(event => {
  const arrived = windows ? event.type === "textKey" && event.id === "term" && event.phase === "down" && event.key === "Shift" : event.type === "textInput" && event.id === "term";
  if (arrived && sentAt) { inputLatency.push(performance.now() - sentAt); sentAt = 0; }
});
const started = performance.now();
session.write(windows ? `type "${file}" & echo TARVE-DONE\r` : `cat '${file}'; echo TARVE-DONE\r`);
const probe = setInterval(() => {
  sentAt = performance.now();
  if (keys) keys.press(SHIFT);
  else commit("\u200b");
}, 250);
await until("the file's end", () => lines().some(line => line.trim() === "TARVE-DONE") && lastLine().startsWith(">"), 600_000);
const elapsed = performance.now() - started;
clearInterval(probe);
ticking = false;
offInput();
const stats = await app.stats();
const catFrames = frames.slice(startFrame);
rmSync(directory, { recursive: true, force: true });

// Idle, measured as smoke-idle does: once the output's after-work (the screen reader's settle and
// the render it asks for) is over, no frames are taken or presented and the process takes next
// to no CPU.
await quiet(1000);
const idleMs = Number(process.env.TARVE_IDLE_SECONDS ?? 10) * 1000;
const cpuMax = Number(process.env.TARVE_IDLE_CPU_MAX ?? 0.02);
const idleFrames = frames.length;
const presentedBefore = (await app.inspect()).frames;
const cpuBefore = process.cpuUsage();
const idleStart = performance.now();
await windowOf(idleMs);
const cpu = process.cpuUsage(cpuBefore);
const idleWallMs = performance.now() - idleStart;
const presented = (await app.inspect()).frames - presentedBefore;
const idleCpuMs = (cpu.user + cpu.system) / 1000;
const idleCpuShare = idleCpuMs / idleWallMs;

const percentile = (values: number[], p: number) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted.length ? Math.round(sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))]! * 10) / 10 : NaN;
};
const summary = (values: number[]) => ({ count: values.length, p50: percentile(values, 0.5), p95: percentile(values, 0.95), p99: percentile(values, 0.99), max: percentile(values, 1) });
const report = {
  platform: process.platform,
  keyChecks,
  selected,
  fullScreen,
  otherShell,
  typedRows,
  cat: {
    megabytes: Math.round(size / 1024 / 1024),
    seconds: Math.round(elapsed / 100) / 10,
    framesDrawn: catFrames.length,
    rowsPerFrame: summary(catFrames.map(frame => frame.rows)),
    framesShifted: catFrames.filter(frame => frame.shift !== 0).length,
    frameIntervalMs: summary(intervals),
    inputToAppMs: summary(inputLatency),
    native: stats.native.phases && { frame: stats.native.phases.frame, present: stats.native.phases.present, eventWait: stats.native.phases.eventWait },
  },
  idle: { seconds: idleMs / 1000, frames: frames.length - idleFrames, presented, cpuMs: Math.round(idleCpuMs), cpuPercentOfCore: Math.round(idleCpuShare * 10000) / 100 },
};
console.log(JSON.stringify(report, null, 2));
assert.ok(typedFrames.every(frame => !frame.full && frame.shift === 0) && typedRows.reduce((sum, rows) => sum + rows, 0) === 1, "one typed character redraws its row alone");
assert.equal(report.idle.frames, 0, "an idle terminal takes no frames");
assert.equal(presented, 0, "an idle terminal presents nothing");
assert.ok(idleCpuShare <= cpuMax, `an idle terminal takes next to no CPU: ${(idleCpuShare * 100).toFixed(2)}% of a core (${Math.round(idleCpuMs)} ms) exceeds ${(cpuMax * 100).toFixed(2)}%`);
assert.ok(inputLatency.length > 0 && report.cat.inputToAppMs.p95 < 100, "input reaches the app quickly during the output");
session.close();
app.close();
console.log("terminal smoke: ok");
process.exit(0);
