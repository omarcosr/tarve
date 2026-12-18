// System-wide hotkeys end to end on Windows: the app's window stays hidden while a window of
// another process has the foreground, and SendInput presses the chords there. A registered
// hotkey's handler runs; keys another process holds come back as a conflict until it lets them
// go; an unregistered hotkey runs nothing and its keys are free for others again.
// Linux X11 grabs are checked against Xvfb by scripts/test-linux-hotkeys.sh (XTEST input).
import { Text, Window, createApp, type GlobalHotkeyResult } from "@tarve/core";
import { strict as assert } from "node:assert";

if (process.platform === "linux") {
  console.log("smoke:global-hotkeys drives Win32 input; on Linux run scripts/test-linux-hotkeys.sh (X11 grabs, XTEST input)");
  process.exit(0);
}

// Every step below fails on its own within a minute. Silence longer than that, or a run longer
// than the steps' bounds add up to, means the smoke's own timers stopped: this process, which runs
// it as a child, then ends it and everything it started, and names the last line it printed.
const SILENCE_MS = 120_000;
const TOTAL_MS = 300_000;
if (!process.argv.includes("--run")) {
  const child = Bun.spawn([process.execPath, import.meta.path, "--run"], { stdout: "pipe", stderr: "pipe" });
  let last = "(nothing)";
  const started = Date.now();
  let heard = started;
  const relay = async (stream: ReadableStream<Uint8Array>, out: NodeJS.WriteStream) => {
    const decoder = new TextDecoder();
    for await (const chunk of stream) {
      const text = decoder.decode(chunk, { stream: true });
      out.write(text);
      heard = Date.now();
      last = text.split(/\r?\n/).filter(line => line.trim()).at(-1) ?? last;
    }
  };
  const done = Promise.all([child.exited, relay(child.stdout, process.stdout), relay(child.stderr, process.stderr)]);
  const stuck = await new Promise<string | undefined>(resolve => {
    const timer = setInterval(() => {
      if (Date.now() - heard > SILENCE_MS) resolve(`nothing printed for ${SILENCE_MS / 1000} s after "${last}"`);
      else if (Date.now() - started > TOTAL_MS) resolve(`still running after ${TOTAL_MS / 1000} s, last printed "${last}"`);
    }, 1000);
    void done.then(() => { clearInterval(timer); resolve(undefined); });
  });
  if (stuck === undefined) {
    const code = await child.exited;
    if (code !== 0) console.error(`smoke:global-hotkeys: its run exited with ${code} after "${last}"`);
    process.exit(code);
  }
  if (process.platform === "win32") Bun.spawnSync(["taskkill", "/PID", String(child.pid), "/T", "/F"], { stdout: "inherit", stderr: "inherit" });
  else child.kill("SIGKILL");
  console.error(`smoke:global-hotkeys failed: ${stuck} (${child.exitCode === null ? "its own step timers did not fire" : `it exited with ${child.exitCode}, a process it started still held its output`}); ended it and what it started`);
  process.exit(1);
}

/** The PowerShell processes the smoke started: none outlives it. */
const helpers = new Set<{ kill(): void }>();
process.on("exit", () => { for (const helper of helpers) helper.kill(); });
/** A PowerShell process running `script`; what it reports and its errors go straight to this smoke's stderr. */
function powershell<In extends "pipe" | "ignore" = "ignore">(script: string, stdin = "ignore" as In) {
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", script], { stdin, stdout: "pipe", stderr: "inherit" });
  helpers.add(child);
  void child.exited.then(() => helpers.delete(child));
  return child;
}

const pressed: string[] = [];
const step = (label: string) => console.log(`smoke:global-hotkeys: ${label}`);

/** Ends the smoke at its first failure. */
function fail(what: string, error: unknown): never {
  console.error(`smoke:global-hotkeys failed: ${what}: ${error instanceof Error ? error.stack ?? error.message : String(error)}\n  handlers that ran: ${JSON.stringify(pressed)}`);
  process.exit(1);
}

/** `promise`, or a failure naming `label` once `ms` pass: a step that never ends fails the smoke instead of holding the desktop queue. */
async function within<T>(label: string, promise: Promise<T>, ms = 10_000, onTimeout?: () => void): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      onTimeout?.();
      reject(new Error(`${label}: no answer in ${ms} ms`));
    }, ms);
  });
  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
}

step("starting the app");
const app = createApp(() => <Window title="Global hotkey smoke"><Text>hidden</Text></Window>, {
  headless: true,
  // With onError, what the smoke throws (a failed assertion, a step out of time) is the app's
  // uncaught error, and the app would keep the process running: it ends the smoke instead.
  onError: event => fail(`${event.source}${event.event ? ` ${event.event}` : ""}`, event.error),
});
app.onEvent(event => { if (event.type === "error") fail("native error", event.message); });
await within("app.ready", app.ready, 30_000);

const register = async (accelerator: string): Promise<GlobalHotkeyResult> => {
  step(`registering ${accelerator}`);
  return within(`registerGlobalHotkey(${accelerator})`,
    app.registerGlobalHotkey(accelerator, () => { pressed.push(accelerator); step(`${accelerator} ran its handler`); }, { description: `smoke ${accelerator}` }));
};

if (process.platform !== "win32") {
  // macOS is not a shipped target: it answers, explicitly, that it has none.
  const result = await register("Ctrl+Alt+Shift+F23");
  assert.deepEqual([result.supported, result.registered, result.code], [false, false, "unsupported"], JSON.stringify(result));
  app.close();
  await within("app.closed", app.closed);
  console.log(`smoke:global-hotkeys: ${process.platform} answers unsupported (${result.error})`);
  process.exit(0);
}

async function until(label: string, predicate: () => boolean, timeout = 5000): Promise<void> {
  const end = Date.now() + timeout;
  while (!predicate()) {
    if (Date.now() > end) throw new Error(`${label}: none in ${timeout} ms`);
    await Bun.sleep(20);
  }
}

// A PowerShell process of its own: its own window comes to the foreground, then SendInput presses
// the chords there, each key only while that window is still in front (else the keys held are
// released and it fails). It also holds keys with RegisterHotKey for the conflict checks. It
// reports each step on stderr, which is the smoke's: what it reached shows even if the smoke stalls.
// It ends when the smoke ends, however that happens, with no key left down.
const OTHER = String.raw`
using System; using System.Collections.Generic; using System.Text; using System.Threading; using System.Runtime.InteropServices;
public static class Other {
 [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort Vk; public ushort Scan; public uint Flags; public uint Time; public IntPtr Extra; }
 [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int X; public int Y; public uint Data; public uint Flags; public uint Time; public IntPtr Extra; }
 [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public MOUSEINPUT Mouse; [FieldOffset(0)] public KEYBDINPUT Key; }
 [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint Type; public UNION U; }
 [DllImport("user32.dll", SetLastError=true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
 [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h); [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
 [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId(); [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll", SetLastError=true)] public static extern bool RegisterHotKey(IntPtr h, int id, uint modifiers, uint vk);
 [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr h, int id);
 [DllImport("user32.dll", SetLastError=true)] static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
 [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint thread); [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr h);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern bool GetUserObjectInformation(IntPtr h, int index, StringBuilder info, int bytes, out int needed);
 [StructLayout(LayoutKind.Sequential)] struct MSG { public IntPtr Hwnd; public uint Message; public IntPtr WParam; public IntPtr LParam; public uint Time; public int X; public int Y; public uint Private; }
 [DllImport("user32.dll")] static extern bool PeekMessage(out MSG message, IntPtr h, uint first, uint last, uint remove);
 static IntPtr target; static readonly List<ushort> held = new List<ushort>();
 /** Ends this process, its keys let go, when the smoke that started it ends, however it ends. */
 public static void Guard(int smoke) {
  var parent = System.Diagnostics.Process.GetProcessById(smoke);
  var watch = new Thread(() => { parent.WaitForExit(); Release(); Report("the smoke (pid " + smoke + ") ended, so this process ends too"); Environment.Exit(3); });
  watch.IsBackground = true; watch.Start();
 }
 /** Whether this desktop turns injected keys into a hotkey press at all: a hotkey of this process's own, apart from the app under test. */
 public static void SelfCheck() {
  if (!RegisterHotKey(IntPtr.Zero, 9, 0x4007, 0x87)) throw new Exception("Ctrl+Alt+Shift+F24, for its own check, is taken (Windows error " + Marshal.GetLastWin32Error() + ")");
  try {
   Chord(new ushort[] { 0x11, 0x12, 0x10, 0x87 });
   MSG message; var end = DateTime.UtcNow.AddSeconds(2);
   while (!PeekMessage(out message, IntPtr.Zero, 0x312, 0x312, 1)) {
    if (DateTime.UtcNow > end) throw new Exception("its own Ctrl+Alt+Shift+F24 hotkey saw no press in 2 s: this desktop does not turn injected keys into hotkey presses, so no app's can fire");
    Thread.Sleep(10);
   }
   Report("its own Ctrl+Alt+Shift+F24 hotkey saw the injected chord");
  } finally { UnregisterHotKey(IntPtr.Zero, 9); }
 }
 static string Describe(IntPtr h) { var s = new StringBuilder(256); GetWindowText(h, s, 256); uint pid; GetWindowThreadProcessId(h, out pid); return "'" + s + "' of pid " + pid; }
 static string DesktopName(IntPtr desk) { var s = new StringBuilder(128); int needed; GetUserObjectInformation(desk, 2, s, 256, out needed); return s.ToString(); }
 /** SendInput reaches only the input desktop: a locked session or a UAC prompt has its own. */
 static void CheckInputDesktop() {
  string own = DesktopName(GetThreadDesktop(GetCurrentThreadId()));
  IntPtr input = OpenInputDesktop(0, false, 1);
  if (input == IntPtr.Zero) throw new Exception("the input desktop cannot be opened (Windows error " + Marshal.GetLastWin32Error() + "; locked, a UAC prompt, or a session without one), so SendInput cannot reach this process's desktop '" + own + "'; no keys were sent");
  string name = DesktopName(input); CloseDesktop(input);
  if (name != own) throw new Exception("the input desktop is '" + name + "', not this process's '" + own + "' (locked or a UAC prompt); no keys were sent");
  Report("session " + System.Diagnostics.Process.GetCurrentProcess().SessionId + ", input desktop '" + name + "', foreground " + Describe(GetForegroundWindow()));
 }
 public static void Front(IntPtr h) {
  CheckInputDesktop();
  target = h;
  for (int i = 0; i < 20 && GetForegroundWindow() != h; i++) {
   uint pid; uint self = GetCurrentThreadId(); uint front = GetWindowThreadProcessId(GetForegroundWindow(), out pid); uint owner = GetWindowThreadProcessId(h, out pid);
   AttachThreadInput(self, front, true); AttachThreadInput(self, owner, true);
   BringWindowToTop(h); SetForegroundWindow(h);
   AttachThreadInput(self, owner, false); AttachThreadInput(self, front, false);
   System.Windows.Forms.Application.DoEvents(); Thread.Sleep(100);
  }
  if (GetForegroundWindow() != h) throw new Exception("the other window did not come to the foreground (" + Describe(GetForegroundWindow()) + " is there); no keys were sent");
  Report("in front: " + Describe(h));
 }
 public static void Report(string what) { Console.Error.WriteLine("smoke:global-hotkeys: the other process: " + what); Console.Error.Flush(); }
 static void Send(ushort vk, bool up) {
  var input = new INPUT { Type = 1 };
  input.U.Key = new KEYBDINPUT { Vk = vk, Flags = up ? 2u : 0u };
  if (SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT))) != 1) throw new Exception("SendInput failed: " + Marshal.GetLastWin32Error());
 }
 static void Release() {
  lock (held) {
   Exception failed = null;
   for (int i = held.Count - 1; i >= 0; i--) { try { Send(held[i], true); } catch (Exception e) { failed = e; } }
   held.Clear();
   if (failed != null) throw failed;
  }
 }
 public static void Chord(ushort[] keys) {
  try {
   foreach (var key in keys) {
    if (GetForegroundWindow() != target) throw new Exception("the other window lost the foreground to " + Describe(GetForegroundWindow()) + "; the remaining keys were not sent");
    lock (held) { Send(key, false); held.Add(key); }
    Thread.Sleep(30);
   }
  } finally { Release(); }
  Report("pressed and released " + string.Join("+", keys));
  Thread.Sleep(50);
 }
}`;

const CTRL = 0x11, SHIFT = 0x10, ALT = 0x12, F22 = 0x85, F23 = 0x86, J = 0x4a;
const MOD_ALT = 1, MOD_CONTROL = 2, MOD_SHIFT = 4, MOD_NOREPEAT = 0x4000;

/** Runs `body` in the other process, after its window came to the foreground; resolves with what it printed. */
async function other(body: string): Promise<string> {
  step(`the other process runs ${body}`);
  const child = powershell(`$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @"
${OTHER}
"@
[Other]::Guard(${process.pid})
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Global hotkey smoke: another app'
$form.Show(); [System.Windows.Forms.Application]::DoEvents()
try { [Other]::Front($form.Handle); ${body} } finally { $form.Close() }`);
  const [out, code] = await within("the other process (its window in front, then the chords)", Promise.all([new Response(child.stdout).text(), child.exited]), 60_000, () => child.kill());
  if (code !== 0) throw new Error(`the other process exited with ${code} (its errors are above): ${out.trim()}`);
  return out.trim();
}
const chord = (...keys: number[]) => `[Other]::Chord([uint16[]]@(${keys.join(",")}))`;

// A chord pressed in the other app's window reaches the hidden app's handler (once the desktop
// shows it turns injected keys into a hotkey press at all).
const f23 = await register("ctrl+alt+shift+f23");
assert.deepEqual(f23, { accelerator: "Ctrl+Alt+Shift+F23", supported: true, registered: true }, JSON.stringify(f23));
const j = await register("Ctrl+Alt+Shift+J");
assert.equal(j.registered, true, `Ctrl+Alt+Shift+J: ${JSON.stringify(j)}`);
await other(`[Other]::SelfCheck(); ${chord(CTRL, ALT, SHIFT, F23)}; ${chord(CTRL, ALT, SHIFT, J)}`);
await until("the presses", () => pressed.length >= 2);
assert.deepEqual(pressed, ["ctrl+alt+shift+f23", "Ctrl+Alt+Shift+J"], "each chord ran its handler once, in order");

// Keys the other process holds are a conflict, reported, until it lets them go.
step("a holder process takes Ctrl+Alt+Shift+F22");
let stopHolder = () => {};
const conflict = await within("the holder", new Promise<GlobalHotkeyResult>((resolve, reject) => {
  const holder = powershell(`$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @"
${OTHER}
"@
[Other]::Guard(${process.pid})
if (-not [Other]::RegisterHotKey([IntPtr]::Zero, 1, ${MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT}, ${F22})) { throw 'the holder could not take Ctrl+Alt+Shift+F22' }
[Console]::Out.WriteLine('held'); [Console]::Out.Flush()
if (-not [Console]::In.ReadLineAsync().Wait(30000)) { throw 'the holder: the smoke did not tell it to let go within 30 s' }
[void][Other]::UnregisterHotKey([IntPtr]::Zero, 1)`, "pipe" as const);
  stopHolder = () => holder.kill();
  void (async () => {
    const reader = holder.stdout.getReader();
    let text = "";
    while (!text.includes("held")) {
      const { value, done } = await reader.read();
      if (done) return reject(new Error(`the holder ended before it held Ctrl+Alt+Shift+F22 (its errors are above): ${text.trim()}`));
      text += new TextDecoder().decode(value);
    }
    const refused = await register("Ctrl+Alt+Shift+F22");
    holder.stdin.write("\n");
    holder.stdin.end();
    await holder.exited;
    resolve(refused);
  })().catch(reject);
}), 60_000, () => stopHolder());
assert.equal(conflict.registered, false, JSON.stringify(conflict));
assert.equal(conflict.code, "conflict", JSON.stringify(conflict));
assert.match(conflict.error ?? "", /already registered by another app/);
const free = await register("Ctrl+Alt+Shift+F22");
assert.equal(free.registered, true, `once the other process let go: ${JSON.stringify(free)}`);
const again = await register("Ctrl+Alt+Shift+F22");
assert.deepEqual([again.registered, again.code], [false, "conflict"], `this app's own second registration: ${JSON.stringify(again)}`);

// Unregistered, a chord runs nothing (the next handler to run is the chord pressed after it),
// and its keys are free for another process.
step("unregistering Ctrl+Alt+Shift+F23");
await within("unregisterGlobalHotkey", app.unregisterGlobalHotkey("Ctrl+Alt+Shift+F23"));
await other(`${chord(CTRL, ALT, SHIFT, F23)}; ${chord(CTRL, ALT, SHIFT, F22)}`);
await until("the press after the unregistered chord", () => pressed.length >= 3);
assert.deepEqual(pressed.slice(2), ["Ctrl+Alt+Shift+F22"], "the unregistered chord ran nothing");
step("unregistering all");
await within("unregisterAllGlobalHotkeys", app.unregisterAllGlobalHotkeys());
const released = await other(`if ([Other]::RegisterHotKey([IntPtr]::Zero, 2, ${MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT}, ${J})) { [void][Other]::UnregisterHotKey([IntPtr]::Zero, 2); 'free' } else { 'taken' }`);
assert.equal(released, "free", "unregisterAll let Ctrl+Alt+Shift+J go");

step("closing");
app.close();
await within("app.closed", app.closed);
console.log(`smoke:global-hotkeys passed: ${pressed.join(", ")}`);
process.exit(0);
