// @tarve/documents on real windows (Windows). The File menu as a Win32 menu: its items, their
// accelerators and enabled state follow the documents (Save off with none open, Open Recent
// listing the file opened); the keyboard picks File > Save (Alt, F, S) and Ctrl+S saves. A window
// per document gets the drawn File menu, whose Save a click runs, and the document's title (`*`
// while dirty). The save-changes prompt (a task dialog answered through UI Automation): the
// document window's close button with Save writes the file and closes it; quitting with Cancel
// keeps the app (asked again on the next quit), with Don't Save quits and leaves no recovery file.
//   bun scripts/smoke-documents.tsx   (TARVE_BACKGROUND=0: it sends real keys to its window)
import { createApp, Text, Window } from "@tarve/core";
import { createDocuments, type Document } from "@tarve/documents";
import { strict as assert } from "node:assert";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

if (process.platform !== "win32") {
  console.log("smoke:documents checks the Win32 menu and task dialog; skipped on", process.platform);
  process.exit(0);
}

const work = mkdtempSync(join(tmpdir(), "tarve-documents-smoke-"));
const notes = join(work, "notes.txt");
const other = join(work, "other.txt");
writeFileSync(notes, "first");
writeFileSync(other, "other");
const errors: string[] = [];
const docs = createDocuments<string>({
  create: () => "",
  read: bytes => new TextDecoder().decode(bytes),
  write: content => content,
  directory: join(work, "state"),
  filters: [{ name: "Text", extensions: ["txt"] }],
  autosave: { delay: 100 },
  onError: (error, context) => errors.push(`${context.action}: ${error instanceof Error ? error.message : String(error)}`),
});
const app = createApp(() => (
  <Window title="Documents smoke" width={480} height={300} onCloseRequest={docs.onCloseRequest}>
    <Text>{docs.active ? `${docs.active.title}: ${docs.active.content}` : "no document"}</Text>
  </Window>
), { debug: true, onError: event => errors.push(event.error.message) });
let closed = false;
void app.closed.then(() => { closed = true; });

/** Settles once `done` holds for `doc`, failing after 20 s instead of hanging. */
function until(doc: Document<string>, what: string, done: (doc: Document<string>) => boolean): Promise<void> {
  return new Promise((resolve, reject) => {
    if (done(doc)) return resolve();
    const timer = setTimeout(() => { stop(); reject(new Error(`timed out waiting for ${what}`)); }, 20_000);
    const stop = doc.subscribe(() => {
      if (!done(doc)) return;
      clearTimeout(timer);
      stop();
      resolve();
    });
  });
}

/** For state outside the app (Win32 windows and menus), read until it holds; 20 s at most. */
async function poll<T>(what: string, read: () => Promise<T> | T, done: (value: T) => boolean): Promise<T> {
  const deadline = Date.now() + 20_000;
  for (;;) {
    const value = await read();
    if (done(value)) return value;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what} (last: ${JSON.stringify(value)})`);
    await sleep(100);
  }
}

const KEYS = `public static class K {
 [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h); [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
 [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId(); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string c, string t);
 [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, int f, int e);
 static IntPtr target; static readonly List<byte> held = new List<byte>();
 public static IntPtr Find(uint pid, string cls, string title) {
  IntPtr h = IntPtr.Zero;
  while ((h = FindWindowEx(IntPtr.Zero, h, cls, title)) != IntPtr.Zero) { uint owner; GetWindowThreadProcessId(h, out owner); if (owner == pid) return h; }
  return IntPtr.Zero;
 }
 public static void Front(IntPtr h) {
  target = h;
  for (int i = 0; i < 20 && GetForegroundWindow() != h; i++) {
   uint pid; uint self = GetCurrentThreadId(); uint front = GetWindowThreadProcessId(GetForegroundWindow(), out pid); uint owner = GetWindowThreadProcessId(h, out pid);
   AttachThreadInput(self, front, true); AttachThreadInput(self, owner, true);
   BringWindowToTop(h); SetForegroundWindow(h);
   AttachThreadInput(self, owner, false); AttachThreadInput(self, front, false);
   Thread.Sleep(100);
  }
  if (GetForegroundWindow() != h) throw new Exception("the smoke window did not come to the foreground; no keys were sent");
 }
 public static void Down(byte k) {
  if (GetForegroundWindow() != target) { foreach (var key in held) keybd_event(key, 0, 2, 0); held.Clear(); throw new Exception("the smoke window lost the foreground; the remaining keys were not sent"); }
  keybd_event(k, 0, 0, 0); held.Add(k);
 }
 public static void Up(byte k) { keybd_event(k, 0, 2, 0); held.Remove(k); }
 public static void Key(byte k) { Down(k); Thread.Sleep(40); Up(k); Thread.Sleep(150); }
}
public static class M {
 [DllImport("user32.dll")] public static extern IntPtr GetMenu(IntPtr h); [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr m);
 [DllImport("user32.dll")] public static extern IntPtr GetSubMenu(IntPtr m, int i); [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr m, uint i, uint f);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetMenuString(IntPtr m, uint i, StringBuilder s, int n, uint f);
 public static string Items(IntPtr m) {
  var parts = new List<string>();
  for (int i = 0; i < GetMenuItemCount(m); i++) { var s = new StringBuilder(256); GetMenuString(m, (uint)i, s, 256, 0x400); uint state = GetMenuState(m, (uint)i, 0x400); parts.Add((state & 0x800) != 0 ? "-" : s.ToString().Replace("\\t", " ") + ((state & 3) != 0 ? " (off)" : "")); }
  return string.Join("|", parts);
 }
}`;

/** powershell.exe running `body` after the helper classes; resolves with its output. */
async function powershell(body: string): Promise<string> {
  const script = `$ErrorActionPreference='Stop'; [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type @"
using System; using System.Collections.Generic; using System.Text; using System.Threading; using System.Runtime.InteropServices;
${KEYS}
"@
${body}`;
  // Its own waits end within 30 s; one that hangs fails the smoke instead of holding the desktop.
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")], { stdout: "pipe", stderr: "pipe", timeout: 90_000, killSignal: "SIGKILL" });
  const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  if (child.signalCode) throw new Error(`PowerShell gave no answer in 90 s: ${err.trim() || out.trim()}`);
  if (code !== 0) throw new Error(`PowerShell exited with ${code}: ${err.trim() || out.trim()}`);
  return out.trim();
}

const hwnd = () => app.nativeHandle()!;
const fileMenu = () => powershell(`$m=[M]::GetMenu([IntPtr]${hwnd()}); $f=[M]::GetSubMenu($m,0); $r=[M]::GetSubMenu($f,2)
"$([M]::Items($f))#$(if ($r -ne [IntPtr]::Zero) { [M]::Items($r) })"`);
const keys = (body: string) => powershell(`[K]::Front([IntPtr]${hwnd()}); Start-Sleep -Milliseconds 300; ${body}`);

/**
 * Presses `button` in the save-changes task dialog of this process (class #32770) through UI
 * Automation, once it shows; resolves with the names the dialog showed.
 */
const answer = (button: string) => powershell(`Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$A = [System.Windows.Automation.AutomationElement]; $S = [System.Windows.Automation.TreeScope]
$box = $null
for ($i = 0; $i -lt 200 -and -not $box; $i++) { $h = [K]::Find(${process.pid}, '#32770', [NullString]::Value); if ($h -ne [IntPtr]::Zero) { $box = $A::FromHandle($h) } else { Start-Sleep -Milliseconds 100 } }
if (-not $box) { throw 'no message box' }
$condition = New-Object System.Windows.Automation.AndCondition((New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, '${button.replaceAll("'", "''")}')), (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Pane)))
$found = $null
for ($i = 0; $i -lt 100 -and -not $found; $i++) { $found = $box.FindFirst($S::Descendants, $condition); if (-not $found) { Start-Sleep -Milliseconds 100 } }
if (-not $found) { throw 'no ${button.replaceAll("'", "''")} button' }
$names = @($box.FindAll($S::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join '|'
$invoke = $null
if ($found.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) { $invoke.Invoke() } else { Add-Type -AssemblyName System.Windows.Forms; $found.SetFocus(); [System.Windows.Forms.SendKeys]::SendWait(' ') }
for ($i = 0; $i -lt 100 -and [K]::Find(${process.pid}, '#32770', [NullString]::Value) -ne [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100 }
$names`);

const windowTitled = (title: string) => powershell(`"$([int64][K]::Find(${process.pid}, [NullString]::Value, '${title.replaceAll("'", "''")}'))"`).then(h => h !== "0");

const recoveryRoot = join(work, "state", "recovery");
const recoveryFiles = () => existsSync(recoveryRoot) ? readdirSync(recoveryRoot, { withFileTypes: true }).filter(entry => entry.isDirectory()).flatMap(entry => readdirSync(join(recoveryRoot, entry.name))) : [];

try {
  await app.ready;
  docs.attach(app, { menu: true, menuOptions: { native: true }, jumpList: false });

  const before = await poll("the File menu", fileMenu, value => value.startsWith("&New"));
  assert.equal(before, "&New Ctrl+N|&Open… Ctrl+O|Open &Recent (off)|-|&Save Ctrl+S (off)|Save &As… Ctrl+Shift+S (off)|Re&vert (off)|-|&Close Ctrl+W (off)|-|E&xit#", "with no document Save, Revert and Close are off");

  const doc = (await docs.open(notes))!;
  const opened = await poll("the menu to follow the open document", fileMenu, value => value.includes("|&Save Ctrl+S|"));
  assert.equal(opened, "&New Ctrl+N|&Open… Ctrl+O|Open &Recent|-|&Save Ctrl+S|Save &As… Ctrl+Shift+S|Re&vert (off)|-|&Close Ctrl+W|-|E&xit#&1 notes.txt|-|&Clear Recent", "Save is on and Open Recent lists the file");

  doc.edit("second");
  await poll("Revert to turn on", fileMenu, value => value.includes("|Re&vert|"));
  await keys("[K]::Key(0x12); Start-Sleep -Milliseconds 200; [K]::Key(0x46); Start-Sleep -Milliseconds 200; [K]::Key(0x53)");
  await until(doc, "File > Save from the keyboard", d => !d.dirty);
  assert.equal(readFileSync(notes, "utf8"), "second", "Alt, F, S saved the file");

  doc.edit("third");
  await keys("[K]::Down(0x11); Start-Sleep -Milliseconds 40; [K]::Key(0x53); [K]::Up(0x11)");
  await until(doc, "Ctrl+S", d => !d.dirty);
  assert.equal(readFileSync(notes, "utf8"), "third", "Ctrl+S saved the file");

  // A window per document, with the drawn File menu.
  const second = (await docs.open(other))!;
  const window = docs.openWindow(second, d => <Window width={420} height={260}><Text>{d.content}</Text></Window>, { menu: true, debug: true });
  await window.ready;
  assert.ok(await poll("the document window", () => windowTitled("other.txt"), Boolean), "the window is titled after the document");
  second.edit("edited in its window");
  assert.ok(await poll("the dirty title", () => windowTitled("*other.txt"), Boolean), "a dirty document's window title starts with *");
  const click = async (id: string) => {
    const box = await poll(`${id} laid out`, () => window.layoutAsync([id]).then(boxes => boxes?.[id]), Boolean);
    const at = { x: box!.x + box!.width / 2, y: box!.y + box!.height / 2 };
    window.debug({ type: "input", action: "move", ...at });
    window.debug({ type: "input", action: "down", ...at } as never);
    window.debug({ type: "input", action: "up", ...at } as never);
  };
  await click("tarve-menubar-menu-0");
  await click("tarve-menubar-item-0-4");
  await until(second, "the drawn File > Save", d => !d.dirty);
  assert.equal(readFileSync(other, "utf8"), "edited in its window", "the drawn menu's Save saved the window's document");

  // The window's close button with unsaved changes asks; Save writes the file and the window closes.
  second.edit("saved from the prompt");
  const { dlopen } = await import("bun:ffi");
  const user32 = dlopen("user32.dll", { PostMessageW: { args: ["u64", "u32", "u64", "i64"], returns: "i32" } }).symbols;
  user32.PostMessageW(BigInt(window.nativeHandle()!), 0x10, 0n, 0n);
  const shown = await answer("Save");
  assert.match(shown, /Do you want to save the changes to "other\.txt"\?/, "the prompt names the document");
  assert.match(shown, /Don't Save/, "the prompt offers Don't Save");
  await until(second, "the document to close after Save", d => d.closed);
  await window.closed;
  assert.equal(readFileSync(other, "utf8"), "saved from the prompt", "Save in the prompt wrote the file");

  // Quitting with unsaved changes: Cancel keeps the app, Don't Save quits without writing.
  doc.edit("never saved");
  await poll("the recovery file", recoveryFiles, files => files.length === 1);
  assert.equal(app.quit(), false, "the documents kept the app to ask");
  await answer("Cancel");
  assert.equal(closed, false, "Cancel kept the app running");
  assert.equal(doc.dirty && !doc.closed, true, "and the document open, unsaved");
  assert.equal(app.quit(), false, "the next quit asks again");
  await answer("Don't Save");
  await app.closed;
  assert.equal(readFileSync(notes, "utf8"), "third", "Don't Save left the file as saved");
  // Shut down, the run leaves nothing behind: no recovery file, no folder of its own, no lock file.
  await poll("the recovery folder to empty", () => existsSync(recoveryRoot) ? readdirSync(recoveryRoot) : [], names => names.length === 0);
  assert.deepEqual(errors, []);
  console.log(`[smoke:documents] PASS ${JSON.stringify({ menuItems: before.split("|").length, prompts: 3 })}`);
} catch (error) {
  console.error("[smoke:documents] FAIL", error);
  process.exitCode = 1;
} finally {
  if (!closed) {
    app.close();
    // Lets go of the recovery lock, which Windows keeps from being deleted while held.
    docs.dispose();
  }
  rmSync(work, { recursive: true, force: true });
}
process.exit(process.exitCode ?? 0);
