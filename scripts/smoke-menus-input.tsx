// The native popup menu under real input (Windows; it takes the pointer and the foreground, so
// verify runs it only with TARVE_BACKGROUND=0): SendInput's secondary press and release on a
// node whose onContextMenu opens `app.popupMenu`, then Shift+F10 in a field, which must still
// open the edit menu; the secondary button held while Alt+Tab leaves the window and released
// elsewhere, after which a button's popup menu must still open; and a popup menu from a tray
// click while another window of the app is active, which must take the foreground so a click
// outside it closes it; then a tray icon given the keyboard focus, where Enter must be one click
// and hovering it must show its tooltip (UI Automation).
import { Input, Pressable, Text, Window, createApp } from "@tarve/core";
import { strict as assert } from "node:assert";

if (process.platform !== "win32") {
  console.log(`menus input smoke: nothing to run on ${process.platform} (SendInput and Windows' own menus)`);
  process.exit(0);
}

const errors: string[] = [];
const seen: string[] = [];
const items = [{ id: "one", label: "One" }, { id: "two", label: "Two" }];
let fromContext: Promise<string | null> | null = null;
let fromButton: Promise<string | null> | null = null;
// The app takes the script's uncaught errors too (its failed checks among them): they end the run.
const app = createApp(() => (
  <Window title="menus input smoke" width={420} height={240} level="alwaysOnTop" position="top-left">
    <Pressable
      id="pad"
      style={{ width: 200, height: 80 }}
      onContextMenu={() => { seen.push("context"); fromContext = app.popupMenu(items); }}
      onPointerDown={event => seen.push(`down:${event.button}`)}
      onPointerUp={event => seen.push(`up:${event.button}`)}
      onPointerCancel={event => seen.push(`cancel:${event.button}`)}
    >
      <Text>pad</Text>
    </Pressable>
    <Input id="field" value="hello" />
    <Pressable id="button" style={{ width: 120, height: 36 }} onClick={() => { fromButton = app.popupMenu(items); }}>
      <Text>menu</Text>
    </Pressable>
  </Window>
), { debug: true, onError: event => { console.error(event.error); process.exit(1); } });
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
await app.ready;

let uiAutomation = "";
async function until(label: string, predicate: () => boolean | Promise<boolean>, timeout = 5000): Promise<void> {
  const end = Date.now() + timeout;
  while (!(await predicate())) {
    if (errors.length) throw new Error(`${label}: ${errors.join(" | ")}`);
    if (Date.now() > end) throw new Error(`${label}: timed out; seen ${JSON.stringify(seen)}${uiAutomation && `; UI Automation said ${uiAutomation}`}`);
    await Bun.sleep(20);
  }
}
/** What `promise` settles to within `timeout` ms, else a failure naming `label`. */
async function within<T>(label: string, promise: Promise<T> | null, timeout = 5000): Promise<T> {
  assert.ok(promise, label);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${label}: timed out; seen ${JSON.stringify(seen)}`)), timeout);
  });
  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
}

const { dlopen, FFIType } = await import("bun:ffi");
const user32 = dlopen("user32.dll", {
  FindWindowExW: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.ptr], returns: FFIType.ptr },
  GetWindowThreadProcessId: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.u32 },
  GetForegroundWindow: { args: [], returns: FFIType.ptr },
  WindowFromPoint: { args: [FFIType.i64], returns: FFIType.ptr },
  GetDpiForWindow: { args: [FFIType.ptr], returns: FFIType.u32 },
  ClientToScreen: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.i32 },
  SetCursorPos: { args: [FFIType.i32, FFIType.i32], returns: FFIType.i32 },
  SendInput: { args: [FFIType.u32, FFIType.ptr, FFIType.i32], returns: FFIType.u32 },
  PostMessageW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.i64], returns: FFIType.i32 },
  SendMessageW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.i64], returns: FFIType.ptr },
  GetMenuItemCount: { args: [FFIType.ptr], returns: FFIType.i32 },
  GetSystemMetrics: { args: [FFIType.i32], returns: FFIType.i32 },
});
const u = user32.symbols;
const wide = (text: string) => Buffer.from(text + "\0", "utf16le");
type Handle = ReturnType<typeof u.FindWindowExW>;
const ownWindow = (className: string | null, title: string | null): Handle => {
  const pid = new Uint32Array(1);
  const cls = className === null ? null : wide(className), name = title === null ? null : wide(title);
  for (let at = u.FindWindowExW(null, null, cls, name); at; at = u.FindWindowExW(null, at, cls, name)) {
    u.GetWindowThreadProcessId(at, pid);
    if (pid[0] === process.pid) return at;
  }
  return null;
};
const main = ownWindow(null, "menus input smoke");
assert.ok(main, "the window");

// SendInput's INPUT on x64: type, then the MOUSEINPUT or KEYBDINPUT union at offset 8; 40 bytes.
const INPUT = 40;
const mouse = (flags: number) => {
  const input = Buffer.alloc(INPUT);
  input.writeUInt32LE(0, 0);
  input.writeUInt32LE(flags, 20);
  return input;
};
const key = (vk: number, up = false) => {
  const input = Buffer.alloc(INPUT);
  input.writeUInt32LE(1, 0);
  input.writeUInt16LE(vk, 8);
  input.writeUInt32LE(up ? 2 : 0, 12);
  return input;
};
const send = (...inputs: Buffer[]) => assert.equal(u.SendInput(inputs.length, Buffer.concat(inputs), INPUT), inputs.length, "SendInput");
const [LEFT_DOWN, LEFT_UP, RIGHT_DOWN, RIGHT_UP] = [0x2, 0x4, 0x8, 0x10];
const [SHIFT, F10, DOWN, ENTER, ESCAPE, ALT, TAB, WIN, B] = [0x10, 0x79, 0x28, 0x0d, 0x1b, 0x12, 0x09, 0x5b, 0x42];

/** Puts the pointer on the client point `x`, `y` (logical px) of `window`. */
const pointer = (window: Handle, x: number, y: number) => {
  const scale = u.GetDpiForWindow(window) / 96;
  const point = new Int32Array([Math.round(x * scale), Math.round(y * scale)]);
  assert.ok(u.ClientToScreen(window, point));
  assert.ok(u.SetCursorPos(point[0]!, point[1]!));
  // POINT by value: x in the low half, y in the high half.
  return u.WindowFromPoint(BigInt.asIntN(64, BigInt(point[0]! >>> 0) | (BigInt(point[1]! >>> 0) << 32n)));
};
/** Puts the pointer on the middle of node `id`. */
const pointAt = async (id: string) => {
  const node = (await app.inspect()).nodes.find(node => node.id === id);
  assert.ok(node, id);
  pointer(main, node.x + node.width / 2, node.y + node.height / 2);
};
let menu: Handle = null;
const menuOpen = (label: string) => until(label, () => (menu = ownWindow("#32768", null)) !== null);
const menuClosed = () => until("the menu closing", () => ownWindow("#32768", null) === null);
const menuKeys = (...vks: number[]) => { for (const vk of vks) assert.ok(u.PostMessageW(menu, 0x0100, vk, 0)); };

// A secondary press opens the app's menu from onContextMenu: it shows once the button is up, and
// the release still reaches the node.
await pointAt("pad");
send(mouse(RIGHT_DOWN));
await until("the context event", () => seen.includes("context"));
send(mouse(RIGHT_UP));
await menuOpen("the popup menu");
await until("the release", () => seen.includes("up:2") || seen.includes("cancel:2"));
menuKeys(DOWN, ENTER);
assert.equal(await within("the item chosen from the popup menu", fromContext), "one");
await menuClosed();

// The keyboard still opens the edit menu: the secondary button is up for the window too.
app.focus("field");
await until("the field's focus", () => app.textField("field").selection() !== null);
send(key(SHIFT), key(F10), key(F10, true), key(SHIFT, true));
await menuOpen("the edit menu from Shift+F10");
// MN_GETHMENU: Undo, Redo, Cut, Copy, Paste, Delete and Select All, with two separators.
assert.equal(u.GetMenuItemCount(u.SendMessageW(menu, 0x01e1, 0, 0)), 9);
menuKeys(ESCAPE);
await menuClosed();

// The secondary button held over the pad (its menu waiting for the release) while Alt+Tab
// leaves the window, then released over another window: the waiting menu is dismissed, and the
// release the window never saw does not hold back the next menu.
const other = app.openWindow(() => <Window title="menus input other" width={200} height={120} position="top-right"><Text>other</Text></Window>);
await within("the other window ready", other.ready);
const otherWindow = ownWindow(null, "menus input other");
assert.ok(otherWindow, "the other window");
other.activate();
await until("the other window active", () => u.GetForegroundWindow() === otherWindow);
app.activate();
await until("the window active again", () => u.GetForegroundWindow() === main);
// A popup menu asked for right as its window is activated stays open until an item is chosen.
other.activate();
await until("the other window active", () => u.GetForegroundWindow() === otherWindow);
app.activate();
const afterActivate = app.popupMenu(items, { x: 300, y: 150 });
await menuOpen("the popup menu right after activating its window");
menuKeys(DOWN, ENTER);
assert.equal(await within("the item chosen right after activating the window", afterActivate), "one");
await menuClosed();
await pointAt("pad");
const contexts = seen.filter(entry => entry === "context").length;
send(mouse(RIGHT_DOWN));
await until("the held press's context event", () => seen.filter(entry => entry === "context").length > contexts);
send(key(ALT), key(TAB), key(TAB, true), key(ALT, true));
await until("Alt+Tab to the other window", () => u.GetForegroundWindow() === otherWindow);
assert.equal(await within("the waiting menu dismissed by leaving the window", fromContext), null);
assert.equal(pointer(otherWindow, 100, 60), otherWindow, "the release lands on the other window");
send(mouse(RIGHT_UP));
await pointAt("button");
send(mouse(LEFT_DOWN), mouse(LEFT_UP));
await menuOpen("the button's popup menu after the release elsewhere");
menuKeys(ESCAPE);
assert.equal(await within("the button's popup menu dismissed", fromButton), null);
await menuClosed();

// A popup menu from a tray click while another window of the app is active takes the
// foreground, so a click outside it closes it.
let fromTray: Promise<string | null> | null = null;
const icon = new URL("./assets/tray-icon.png", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");
const tray = app.tray({
  icon,
  tooltip: "Tarve menus input smoke",
  onClick: () => {
    seen.push("icon click");
    fromTray = app.popupMenu(items, { x: 300, y: 150 });
    fromTray.then(chosen => seen.push(`icon menu:${chosen}`), error => seen.push(`icon menu failed: ${error}`));
  },
});
other.activate();
await until("the other window active", () => u.GetForegroundWindow() === otherWindow);
let trayWindow: Handle = null;
await until("the tray window", () => (trayWindow = ownWindow("TarveTrayWindow", null)) !== null);
// NOTIFYICON_VERSION_4: the click and the icon's uID in lParam, the point in wParam.
assert.ok(u.PostMessageW(trayWindow, 0x8000 + 0x7a1, (100 << 16) | 100, (1 << 16) | 0x0202));
await menuOpen("the popup menu from the tray");
assert.equal(u.GetForegroundWindow(), main, "the menu's window took the foreground");
await pointAt("pad");
send(mouse(LEFT_DOWN), mouse(LEFT_UP));
assert.equal(await within("the tray's popup menu closed by a click outside", fromTray), null);
await menuClosed();

// A tray icon with the keyboard focus (UI Automation's): Enter on it is one click, and hovering
// it shows its tooltip.
tray.remove();
const TIP = "Tarve menus input keyboard tray";
const keyboardTray = app.tray({ icon, tooltip: TIP, onClick: () => seen.push("tray:click"), onRightClick: () => seen.push("tray:rightClick") });
// A per-monitor aware PowerShell reads the shell's rectangles in physical px, as this process
// places the pointer; the script goes encoded, since its command line would lose the quotes.
const uia = async (body: string) => {
  const script = `$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -Namespace Smoke -Name Dpi -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(System.IntPtr value);'
$null = [Smoke.Dpi]::SetProcessDpiAwarenessContext([IntPtr](-4))
Add-Type -AssemblyName UIAutomationClient; Add-Type -AssemblyName UIAutomationTypes
$AE = [System.Windows.Automation.AutomationElement]; $raw = [System.Windows.Automation.TreeWalker]::RawViewWalker
$ctl = [System.Windows.Automation.TreeWalker]::ControlViewWalker
${body}`;
  const child = Bun.spawn(["powershell.exe", "-NoProfile", "-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")], { stdout: "pipe", stderr: "pipe" });
  const timer = setTimeout(() => child.kill(), 15000);
  try {
    const [out, err, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    if (code !== 0) throw new Error(`PowerShell exited with ${code}: ${err.trim() || out.trim()}`);
    return (uiAutomation = out.trim());
  } finally {
    clearTimeout(timer);
  }
};
// Win+B puts the keyboard focus in the notification area; the icon is then looked up among the
// focused element's siblings and in the hidden-icons flyout (opened with Enter on its chevron
// when the shell keeps the icon there). Searches walk the tree, since the taskbar's XAML is not
// reached by FindFirst from its window. The shell's name for the icon may hold tooltips it had
// before. Elements that vanish while the shell redraws are read again next time.
const ICON = `function Search($e, $depth) {
  for ($k = $ctl.GetFirstChild($e); $k; $k = $ctl.GetNextSibling($k)) {
    $c = $k.Current
    if ($c.Name -like '*${TIP}*' -and -not $c.IsOffscreen) { return $k }
    if ($depth -lt 6) { $found = Search $k ($depth + 1); if ($found) { return $found } }
  }
}
function Icon {
  for ($top = $raw.GetFirstChild($AE::RootElement); $top; $top = $raw.GetNextSibling($top)) {
    if ($top.Current.ClassName -match 'Overflow') { $found = Search $top 0; if ($found) { return $found } }
  }
  $focused = $AE::FocusedElement
  if ($focused.Current.ClassName -like 'SystemTray.*') { Search ($ctl.GetParent($focused)) 0 }
}`;
const FOCUS = `${ICON}
try {
  $focused = $AE::FocusedElement; $c = $focused.Current
  if ($c.Name -like '*${TIP}*') { 'focused'; return }
  $icon = Icon
  if ($icon) { $icon.SetFocus(); 'focusing'; return }
  $chevron = { param($e) $e.Current.AutomationId -eq 'SystemTrayIcon' -and $e.Current.ClassName -eq 'SystemTray.NormalButton' }
  if (& $chevron $focused) { 'chevron'; return }
  if ($c.ClassName -like 'SystemTray.*') {
    for ($k = $ctl.GetFirstChild($ctl.GetParent($focused)); $k; $k = $ctl.GetNextSibling($k)) { if (& $chevron $k) { $k.SetFocus(); 'focusing the chevron'; return } }
  }
  'away; focused ' + $c.AutomationId + ' [' + $c.ClassName + '] ' + $c.Name
} catch { 'retry: ' + $_.Exception.Message }`;
const CENTER = `${ICON}
try { $r = (Icon).Current.BoundingRectangle; 'center ' + [int]($r.X + $r.Width / 2) + ' ' + [int]($r.Y + $r.Height / 2) } catch { 'retry: ' + $_.Exception.Message }`;
// The shell's tooltip is a XAML ToolTip, in a popup inside the taskbar's or the flyout's window.
const TOOLTIP = `try {
  $tooltip = New-Object System.Windows.Automation.PropertyCondition($AE::ControlTypeProperty, [System.Windows.Automation.ControlType]::ToolTip)
  $names = @($AE::RootElement.FindAll([System.Windows.Automation.TreeScope]::Descendants, $tooltip) | ForEach-Object { $_.Current.Name })
  if ($names -like '*${TIP}*') { 'shown' } else { 'none; tooltips ' + ($names -join ', ') }
} catch { 'retry: ' + $_.Exception.Message }`;
/** SendInput's move of the pointer to the screen point `x`, `y` (physical px). */
const moveTo = (x: number, y: number) => {
  const [left, top, width, height] = [76, 77, 78, 79].map(index => u.GetSystemMetrics(index)) as [number, number, number, number];
  // MOUSEEVENTF_MOVE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_ABSOLUTE, over 0..65535.
  const input = mouse(0x0001 | 0x4000 | 0x8000);
  input.writeInt32LE(Math.round(((x - left) * 65535) / (width - 1)), 8);
  input.writeInt32LE(Math.round(((y - top) * 65535) / (height - 1)), 12);
  return input;
};
// The chevron toggles the flyout, so Enter goes to it once per focusing.
const focusIcon = () => {
  let open = false;
  return until("the tray icon focused", async () => {
    const answer = await uia(FOCUS);
    if (answer.startsWith("away")) send(key(WIN), key(B), key(B, true), key(WIN, true));
    else if (answer === "chevron" && !open) {
      open = true;
      send(key(ENTER), key(ENTER, true));
    }
    return answer === "focused";
  }, 20000);
};
const trayEvents = () => seen.filter(entry => entry.startsWith("tray:"));
await focusIcon();
send(key(ENTER), key(ENTER, true));
await until("the click from Enter on the icon", () => trayEvents().length > 0);
// The shell reports in order: Shift+F10's rightClick comes after any second click of that Enter.
await focusIcon();
send(key(SHIFT), key(F10), key(F10, true), key(SHIFT, true));
await until("the rightClick from Shift+F10 on the icon", () => trayEvents().includes("tray:rightClick"));
assert.deepEqual(trayEvents(), ["tray:click", "tray:rightClick"], "Enter on the icon is one click");
await focusIcon();
let center: number[] = [];
await until("the icon's place", async () => {
  const match = /^center (-?\d+) (-?\d+)$/.exec(await uia(CENTER));
  if (match) center = [Number(match[1]), Number(match[2])];
  return match !== null;
});
// The pointer comes onto the icon from beside it.
send(moveTo(center[0]! - 30, center[1]!), moveTo(center[0]!, center[1]!));
await until("the icon's tooltip on hover", async () => (await uia(TOOLTIP)) === "shown", 20000);
seen.push("tray:tooltip");
send(key(ESCAPE), key(ESCAPE, true));
keyboardTray.remove();

other.close();
await within("the other window closed", other.closed);
app.close();
await within("the app closed", app.closed);
assert.deepEqual(errors, []);
console.log(`menus input smoke OK: ${seen.join(", ")}`);
process.exit(0);
