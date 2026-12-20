// Raw keys (`textClient={{ keys: "raw" }}`, Windows): the real keyboard reaches a focused raw
// client as `onTextKey` presses and releases. F10 and Alt+F open no menu, neither Windows' native
// bar (its SC_KEYMENU) nor the drawn one; Escape and Ctrl+C are keys, not a close or a copy; the
// bar's accelerator still runs instead of the key, and Ctrl+Tab moves focus on.
import { Button, createApp, View, Window, type MenuBarItem, type TextKeyEvent } from "@tarve/core";
import { strict as assert } from "node:assert";

if (process.platform !== "win32") throw new Error("smoke-raw-keys drives Windows' keyboard and menu bar");

const keys: string[] = [];
const commands: string[] = [];
const selected: string[] = [];
const focused: string[] = [];
const listeners = new Set<() => void>();
const changed = (): void => { for (const listener of [...listeners]) listener(); };
const heard = (event: TextKeyEvent): void => {
  const modifiers = `${event.ctrlKey ? "Ctrl+" : ""}${event.altKey ? "Alt+" : ""}${event.shiftKey ? "Shift+" : ""}`;
  keys.push(`${event.phase} ${modifiers}${event.key}${event.text === undefined ? "" : ` "${event.text}"`}`);
  changed();
};
/** Resolves once `ready()` holds after an event; fails after 5 s with what arrived. */
function until(what: string, ready: () => boolean): Promise<void> {
  if (ready()) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const check = (): void => {
      if (!ready()) return;
      listeners.delete(check);
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      listeners.delete(check);
      reject(new Error(`${what}: keys [${keys.join(", ")}], commands [${commands.join(", ")}], selected [${selected.join(", ")}], focus [${focused.join(", ")}]`));
    }, 5000);
    listeners.add(check);
  });
}
const terminal = (id: string) => (
  <View id={id} textClient={{ keys: "raw" }} onTextKey={heard}
    onTextCommand={event => { commands.push(event.command); changed(); }}
    onFocus={() => { focused.push(id); changed(); }} onBlur={() => { focused.push(`-${id}`); changed(); }}
    style={{ width: 300, height: 120, shrink: 0 }} />
);
const fileMenu: MenuBarItem[] = [{ label: "&File", items: [
  { id: "new", label: "&New", onSelect: () => { selected.push("new"); changed(); } },
  { id: "save", label: "&Save", accelerator: "Ctrl+S", onSelect: () => { selected.push("save"); changed(); } },
] }];

// The real keyboard reaches whatever window is in front: keys go only to the smoke's own window,
// each press checking it is still in front (releasing what it holds and failing otherwise).
const KEYS = `public static class K {
 [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h); [DllImport("user32.dll")] static extern bool AttachThreadInput(uint a, uint b, bool attach);
 [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId(); [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string c, string t);
 [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, int f, int e);
 static IntPtr target; static readonly List<byte> held = new List<byte>();
 public static void Front(uint pid, string title) {
  IntPtr h = IntPtr.Zero;
  while ((h = FindWindowEx(IntPtr.Zero, h, null, title)) != IntPtr.Zero) { uint owner; GetWindowThreadProcessId(h, out owner); if (owner == pid) break; }
  if (h == IntPtr.Zero) throw new Exception("no '" + title + "' window to send keys to");
  target = h;
  for (int i = 0; i < 20 && GetForegroundWindow() != h; i++) {
   uint pid2; uint self = GetCurrentThreadId(); uint front = GetWindowThreadProcessId(GetForegroundWindow(), out pid2); uint owner2 = GetWindowThreadProcessId(h, out pid2);
   AttachThreadInput(self, front, true); AttachThreadInput(self, owner2, true);
   BringWindowToTop(h); SetForegroundWindow(h);
   AttachThreadInput(self, owner2, false); AttachThreadInput(self, front, false);
   Thread.Sleep(100);
  }
  if (GetForegroundWindow() != h) throw new Exception("'" + title + "' did not come to the foreground; no keys were sent");
 }
 public static void Down(byte k) {
  if (GetForegroundWindow() != target) { foreach (var key in held) keybd_event(key, 0, 2, 0); held.Clear(); throw new Exception("the smoke window lost the foreground"); }
  keybd_event(k, 0, 0, 0); held.Add(k); Thread.Sleep(30);
 }
 public static void Up(byte k) { keybd_event(k, 0, 2, 0); held.Remove(k); Thread.Sleep(30); }
 public static void Key(byte k) { Down(k); Up(k); }
}`;
async function press(title: string, body: string): Promise<void> {
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-Command", `$ErrorActionPreference='Stop'
Add-Type @"
using System; using System.Collections.Generic; using System.Threading; using System.Runtime.InteropServices;
${KEYS}
"@
[K]::Front(${process.pid}, '${title}')
${body}`], { stdout: "pipe", stderr: "pipe" });
  const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
  if (code !== 0) throw new Error(`PowerShell exited with ${code}: ${err.trim() || out.trim()}`);
}
const [F10, ALT, CTRL, TAB, ESCAPE, F, N, C, S] = ["0x79", "0x12", "0x11", "0x09", "0x1B", "0x46", "0x4E", "0x43", "0x53"];
const chord = (modifier: string, key: string): string => `[K]::Down(${modifier}); [K]::Key(${key}); [K]::Up(${modifier})`;
const since = (from: number): string[] => keys.slice(from);

// Windows' native menu bar.
const app = createApp(() => <Window title="Raw keys smoke" width={420} height={240}>{terminal("term")}<Button id="after">After</Button></Window>, { debug: true });
await app.ready;
app.menuBar(fileMenu, { native: true });
app.focus("term");
await until("the client takes focus", () => focused.includes("term"));

let from = keys.length;
await press("Raw keys smoke", `[K]::Key(${F10}); [K]::Key(${F}); [K]::Key(${N})`);
await until("F10, F and N reach the client", () => since(from).includes("up n"));
assert.deepEqual(since(from), ["down F10", "up F10", 'down f "f"', "up f", 'down n "n"', "up n"], "F10 opened no menu: F and N were keys too");

from = keys.length;
await press("Raw keys smoke", `${chord(ALT, F)}; [K]::Key(${N})`);
await until("Alt+F and N reach the client", () => since(from).includes("up n"));
assert.deepEqual(since(from), ["down Alt+Alt", 'down Alt+f "f"', "up Alt+f", "up Alt", 'down n "n"', "up n"], "Alt+F and Alt's release opened no menu");

from = keys.length;
await press("Raw keys smoke", `[K]::Key(${ESCAPE}); ${chord(CTRL, C)}`);
await until("Escape and Ctrl+C reach the client", () => since(from).includes("up Control"));
assert.deepEqual(since(from), ["down Escape", "up Escape", "down Ctrl+Control", "down Ctrl+c", "up Ctrl+c", "up Control"], "Escape and Ctrl+C are keys");

from = keys.length;
await press("Raw keys smoke", chord(CTRL, S));
await until("Ctrl+S runs Save", () => selected.includes("save") && since(from).includes("up Control"));
assert.deepEqual(since(from), ["down Ctrl+Control", "up Control"], "the accelerator took S");

await press("Raw keys smoke", chord(CTRL, TAB));
await until("Ctrl+Tab leaves the client", () => focused.includes("-term"));
assert.deepEqual(commands, [], "no key became a command");
assert.deepEqual(selected, ["save"], "only the accelerator ran an item");

// The drawn menu bar, in a window of its own.
const drawn = app.openWindow(() => <Window title="Raw keys drawn smoke" width={420} height={240}>{terminal("drawn-term")}</Window>, { id: "drawn", debug: true });
await drawn.ready;
drawn.menuBar(fileMenu);
drawn.focus("drawn-term");
await until("the drawn window's client takes focus", () => focused.includes("drawn-term"));
from = keys.length;
await press("Raw keys drawn smoke", `[K]::Key(${F10}); ${chord(ALT, F)}`);
await until("F10 and Alt+F reach the client", () => since(from).includes("up Alt"));
assert.deepEqual(since(from), ["down F10", "up F10", "down Alt+Alt", 'down Alt+f "f"', "up Alt+f", "up Alt"]);
assert.equal((await drawn.inspect()).focused, "drawn-term", "no drawn menu took focus");
assert.deepEqual(selected, ["save"]);

drawn.close();
await drawn.closed;
app.close();
await app.closed;
console.log("smoke:raw-keys passed");
process.exit(0);
