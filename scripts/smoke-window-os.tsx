// The OS window features on a real window: windowChange events for the app's and the system's
// minimize, restore, maximize, move, hide and show; maximum size and aspect ratio as Windows
// resizes; the window's own icon; click-through, capture protection and every-workspace styles;
// the TitleBar maximize button answering Windows' hit test as HTMAXBUTTON (snap layouts), after a
// layout outside a frame too, with its clicks reaching the app; content zoom, from the API and
// from Ctrl+-, with presses, the IME's candidate window and assistive technology's bounds where
// it draws; child and modal windows (owner
// disabled, input blocked) and popups placed at their anchor and closed as they lose the focus.
// Windows: the checks read the window back through Win32. Elsewhere it checks what the app's own
// API reports (on Wayland, without the changes Wayland does not report).
import { createApp, Input, Pressable, Text, TitleBar, Window, type WindowChange } from "@tarve/core";
import { strict as assert } from "node:assert";
import { writeSync } from "node:fs";
import { fileURLToPath } from "node:url";
import type { Pointer } from "bun:ffi";

const TITLE = "Window OS smoke";
// Written at once, so a run stopped from outside still shows the step it stopped at.
const step = (label: string) => writeSync(2, `window-os: ${label}\n`);
const errors: string[] = [];
// The app takes the process's uncaught exceptions while it runs, so a failed check ends up here.
const fail = (error: Error) => {
  step(`failed: ${error.stack ?? error.message}`);
  process.exit(1);
};
let clicks = 0;
let props: { aspectRatio?: number; clickThrough?: boolean; contentProtection?: boolean; allWorkspaces?: boolean; wideButtons?: boolean } = {};
step("open");
const app = createApp(() => (
  <Window title={TITLE} width={480} height={300} frameless maxWidth={900} maxHeight={700} zoomShortcuts
    aspectRatio={props.aspectRatio} clickThrough={props.clickThrough} contentProtection={props.contentProtection} allWorkspaces={props.allWorkspaces}>
    <TitleBar title={TITLE} buttonStyle={props.wideButtons ? { width: 80 } : undefined} />
    <Pressable id="hit" onClick={() => { clicks++; }} style={{ width: 120, height: 60, background: "#3366ff" }}><Text>hit</Text></Pressable>
    <Input id="field" style={{ width: 160 }} />
  </Window>
), { debug: true, onError: event => fail(event.error) });
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });

async function until(label: string, predicate: () => boolean, timeout = 4000): Promise<void> {
  step(label);
  const end = Date.now() + timeout;
  while (!predicate()) {
    if (errors.length) throw new Error(`${label}: ${errors.join(" | ")}`);
    if (Date.now() > end) throw new Error(`${label}: timed out`);
    await Bun.sleep(20);
  }
}
async function within<T>(label: string, promise: Promise<T>, timeout = 10_000): Promise<T> {
  step(label);
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => { timer = setTimeout(() => reject(new Error(`${label}: timed out${errors.length ? `: ${errors.join(" | ")}` : ""}`)), timeout); });
  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
}
await within("ready", app.ready);
function render(next: typeof props): void {
  step(`render ${JSON.stringify(next)}`);
  props = next;
  app.update();
  app.flush();
}

const changes: WindowChange[] = [];
const stopChanges = app.onWindowChange(change => changes.push(change));
const change = async (kind: WindowChange["change"], act: () => void): Promise<WindowChange> => {
  const from = changes.length;
  act();
  await until(`windowChange ${kind}`, () => changes.slice(from).some(seen => seen.change === kind));
  return changes.slice(from).find(seen => seen.change === kind)!;
};
// Wayland tells a window neither that it is minimized nor where it is, and the app is told so as
// it listens: those changes are left out there, the rest are checked.
await within("windowEvents applied", app.inspect());
const waylandLimit = errors.findIndex(message => /not reported on Wayland/.test(message));
if (waylandLimit >= 0) {
  step(`Wayland: ${errors.splice(waylandLimit, 1)[0]}`);
} else {
  const moved = await change("move", () => app.setBounds({ x: 160, y: 140, physical: true }));
  assert.deepEqual([moved.x, moved.y], [160, 140], "move reports the outer top-left in screen px");
  await change("minimize", () => app.minimize());
  await change("restore", () => app.activate());
}
await change("maximize", () => app.setMaximized(true));
await change("unmaximize", () => app.setMaximized(false));
await change("hide", () => app.hide());
await change("show", () => app.show());

const base = await within("inspect", app.inspect());
const zooms: number[] = [];
app.onZoomChange(zoom => zooms.push(zoom));
app.setZoom(2);
await until("zoom event", () => zooms.includes(2));
const zoomed = await within("inspect at zoom 2", app.inspect());
assert.equal(app.zoom(), 2);
assert.equal(zoomed.zoom, 2);
assert.ok(Math.abs(zoomed.scale - base.scale * 2) < 1e-6, `zoom 2 doubles the px per layout px (${base.scale} -> ${zoomed.scale})`);
assert.ok(Math.abs(zoomed.width - base.width / 2) <= 1, `zoom 2 halves the layout width (${base.width} -> ${zoomed.width})`);

if (process.platform === "win32") {
  const { dlopen, ptr } = await import("bun:ffi");
  const user32 = dlopen("user32.dll", {
    GetWindowRect: { args: ["ptr", "ptr"], returns: "i32" },
    GetClientRect: { args: ["ptr", "ptr"], returns: "i32" },
    ClientToScreen: { args: ["ptr", "ptr"], returns: "i32" },
    SendMessageTimeoutW: { args: ["ptr", "u32", "u64", "i64", "u32", "u32", "ptr"], returns: "i64" },
    PostMessageW: { args: ["ptr", "u32", "u64", "i64"], returns: "i32" },
    SetWindowPos: { args: ["ptr", "i64", "i32", "i32", "i32", "i32", "u32"], returns: "i32" },
    ShowWindowAsync: { args: ["ptr", "i32"], returns: "i32" },
    IsWindowVisible: { args: ["ptr"], returns: "i32" },
    IsWindowEnabled: { args: ["ptr"], returns: "i32" },
    GetWindow: { args: ["ptr", "u32"], returns: "u64" },
    GetWindowLongPtrW: { args: ["ptr", "i32"], returns: "i64" },
    GetWindowDisplayAffinity: { args: ["ptr", "ptr"], returns: "i32" },
    WindowFromPoint: { args: ["i64"], returns: "u64" },
    GetAncestor: { args: ["u64", "u32"], returns: "u64" },
    GetForegroundWindow: { args: [], returns: "u64" },
    GetCursorPos: { args: ["ptr"], returns: "i32" },
    SetCursorPos: { args: ["i32", "i32"], returns: "i32" },
    SystemParametersInfoW: { args: ["u32", "u32", "ptr", "u32"], returns: "i32" },
    GetSystemMetrics: { args: ["i32"], returns: "i32" },
    keybd_event: { args: ["u8", "u8", "u32", "u64"], returns: "void" },
  }).symbols;
  const imm32 = dlopen("imm32.dll", {
    ImmGetContext: { args: ["ptr"], returns: "u64" },
    ImmReleaseContext: { args: ["ptr", "u64"], returns: "i32" },
    ImmGetCandidateWindow: { args: ["u64", "u32", "ptr"], returns: "i32" },
  }).symbols;
  const handle = (of: { nativeHandle(): string | undefined }) => Number(of.nativeHandle()) as Pointer;
  const hwnd = handle(app);
  const rect = (window: Pointer, client = false) => {
    const r = new Int32Array(4);
    assert.ok(client ? user32.GetClientRect(window, ptr(r)) : user32.GetWindowRect(window, ptr(r)));
    return r;
  };
  const exStyle = (window: Pointer) => Number(user32.GetWindowLongPtrW(window, -20));
  const screenPoint = (window: Pointer, x: number, y: number) => {
    const p = new Int32Array([0, 0]);
    assert.ok(user32.ClientToScreen(window, ptr(p)));
    return [p[0]! + x, p[1]! + y] as const;
  };
  const packed = (x: number, y: number) => (y & 0xffff) << 16 | (x & 0xffff);
  // The window runs on Tarve's window thread: a message sent from here waits for it, so it is
  // sent with a deadline and the calls that would send one go asynchronously.
  const send = (window: Pointer, message: number, wparam: number, lparam: number) => {
    step(`message 0x${message.toString(16)}`);
    const result = new BigInt64Array(1);
    assert.ok(user32.SendMessageTimeoutW(window, message, wparam, lparam, 0x2, 5000, ptr(result)), `message 0x${message.toString(16)}: the window did not answer`);
    return result[0]!;
  };
  // Topmost (not activated): the points read below are over this window, not another.
  assert.ok(user32.SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x1 | 0x2 | 0x10 | 0x4000));
  await until("topmost", () => (exStyle(hwnd) & 0x8) !== 0);

  // A press hit-tests where the system cursor is, so the cursor is put there before it.
  const savedCursor = new Int32Array(2);
  assert.ok(user32.GetCursorPos(ptr(savedCursor)));
  const clickClient = (x: number, y: number) => {
    const [sx, sy] = screenPoint(hwnd, x, y);
    assert.ok(user32.SetCursorPos(sx, sy));
    user32.PostMessageW(hwnd, 0x0201, 1, packed(x, y));
    user32.PostMessageW(hwnd, 0x0202, 0, packed(x, y));
  };

  // The system's own minimize and restore are reported as the app's are.
  await change("minimize", () => user32.ShowWindowAsync(hwnd, 6));
  await change("restore", () => user32.ShowWindowAsync(hwnd, 9));
  // At zoom 2 a press lands on what is drawn under it, twice as far from the corner.
  const zoomedHit = zoomed.nodes.find(node => node.id === "hit")!;
  clickClient(Math.round((zoomedHit.x + zoomedHit.width / 2) * zoomed.scale), Math.round((zoomedHit.y + zoomedHit.height / 2) * zoomed.scale));
  await until("a click at zoom 2 reaches the box drawn there", () => clicks === 1);
  clicks = 0;
  // The IME's candidate window goes by the caret drawn at zoom 2: Windows hears where as a
  // composition starts in the focused field (WM_IME_STARTCOMPOSITION, as an input method sends).
  assert.ok(user32.GetSystemMetrics(82), "Windows has its input method manager");
  const field = zoomed.nodes.find(node => node.id === "field")!;
  const candidateArea = () => {
    const context = imm32.ImmGetContext(hwnd);
    if (!context) return undefined;
    const form = new Int32Array(8);
    const read = imm32.ImmGetCandidateWindow(context, 0, ptr(form));
    imm32.ImmReleaseContext(hwnd, context);
    return read ? form.slice(4) : undefined;
  };
  const inField = (area: Int32Array) =>
    area[0]! >= field.x * zoomed.scale - 2 && area[0]! <= (field.x + field.width) * zoomed.scale + 2
    && area[1]! >= field.y * zoomed.scale - 2 && area[3]! <= (field.y + field.height) * zoomed.scale + 2;
  app.focus("field");
  let area: Int32Array | undefined;
  await until("the IME candidate area is at the caret drawn at zoom 2", () => {
    area = candidateArea();
    if (area && inField(area)) return true;
    user32.PostMessageW(hwnd, 0x010d, 0, 0);
    return false;
  }).catch(error => { throw new Error(`${error.message}: ${area ? [...area] : "none"}, the field at ${[field.x, field.y, field.width, field.height]} x ${zoomed.scale}`); });
  user32.PostMessageW(hwnd, 0x010e, 0, 0);
  app.blur("field");
  app.setZoom(1);
  await until("zoom back to 1", () => app.zoom() === 1);

  // Assistive technology reads the TitleBar's maximize button where it is drawn, before and after
  // the zoom: a UI Automation client (PowerShell) stays connected through it. It reports its
  // own screen px, so the bounds are compared as parts of the client area.
  const MAXIMIZE = "Maximize or restore window";
  const automation = Bun.spawn(["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(`
    $ErrorActionPreference = 'Stop'
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    Add-Type -Namespace Smoke -Name User32 -MemberDefinition '
      public struct POINT { public int X, Y; }
      public struct RECT { public int Left, Top, Right, Bottom; }
      [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr window, ref POINT point);
      [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr window, out RECT rect);'
    $window = [IntPtr]::new(${Number(hwnd)})
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $named = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, '${MAXIMIZE}')
    while (($line = [Console]::In.ReadLine()) -ne $null) {
      try {
        $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $named)
        $origin = New-Object Smoke.User32+POINT
        [void][Smoke.User32]::ClientToScreen($window, [ref]$origin)
        $client = New-Object Smoke.User32+RECT
        [void][Smoke.User32]::GetClientRect($window, [ref]$client)
        if ($element) {
          $bounds = $element.Current.BoundingRectangle
          [Console]::Out.WriteLine("$($bounds.X) $($bounds.Y) $($bounds.Width) $($bounds.Height) $($origin.X) $($origin.Y) $($client.Right)")
        } else {
          [Console]::Out.WriteLine('none')
        }
      } catch {
        [Console]::Out.WriteLine("error: $($_.Exception.Message -replace '\\s+', ' ')")
      }
      [Console]::Out.Flush()
    }`, "utf16le").toString("base64")], { stdin: "pipe", stdout: "pipe", stderr: "pipe" });
  const lines = (async function* () {
    const decoder = new TextDecoder();
    let buffer = "";
    for await (const chunk of automation.stdout) {
      buffer += decoder.decode(chunk, { stream: true });
      for (let end = buffer.indexOf("\n"); end >= 0; end = buffer.indexOf("\n")) {
        yield buffer.slice(0, end).trim();
        buffer = buffer.slice(end + 1);
      }
    }
  })();
  const automationBounds = async () => {
    automation.stdin.write("read\n");
    await automation.stdin.flush();
    const next = await lines.next();
    if (next.done) throw new Error(`the UI Automation client ended: ${await new Response(automation.stderr).text()}`);
    return next.value;
  };
  const clientPx = rect(hwnd, true)[2]!;
  const boundsMatch = (label: string, of: typeof zoomed) => within(label, (async () => {
    const node = of.nodes.find(node => node.control?.label === MAXIMIZE)!;
    const drawn = [node.x, node.y, node.width, node.height].map(value => value * of.scale);
    for (const end = Date.now() + 8000; ;) {
      const read = await automationBounds();
      const values = read.split(" ").map(Number);
      if (values.length === 7 && values.every(Number.isFinite)) {
        const px = clientPx / values[6]!;
        const relative = [(values[0]! - values[4]!) * px, (values[1]! - values[5]!) * px, values[2]! * px, values[3]! * px];
        if (relative.every((value, index) => Math.abs(value - drawn[index]!) <= 3)) return;
      }
      if (Date.now() > end) throw new Error(`${label}: UI Automation reads ${read}, drawn at ${drawn} of ${clientPx} px`);
      await Bun.sleep(100);
    }
  })(), 30_000);
  await boundsMatch("assistive technology bounds at zoom 1", base);
  app.setZoom(2);
  await until("zoom 2 again", () => app.zoom() === 2);
  await boundsMatch("assistive technology bounds at zoom 2", zoomed);
  automation.stdin.end();
  await within("the UI Automation client ends", automation.exited);
  app.setZoom(1);
  await until("zoom 1 again", () => app.zoom() === 1);

  // Maximum size: Windows asks the window how large the user may make it.
  const minmax = new Int32Array(10);
  send(hwnd, 0x0024, 0, ptr(minmax) as unknown as number);
  const frame = (() => { const w = rect(hwnd), c = rect(hwnd, true); return [w[2]! - w[0]! - c[2]!, w[3]! - w[1]! - c[3]!]; })();
  assert.ok(Math.abs(minmax[8]! - frame[0]! - 900 * base.scale) <= 2 && Math.abs(minmax[9]! - frame[1]! - 700 * base.scale) <= 2,
    `WM_GETMINMAXINFO caps the client at 900x700 (outer ${minmax[8]}x${minmax[9]}, frame ${frame}, scale ${base.scale})`);

  // Aspect ratio: a user drag of the right edge (WM_SIZING) keeps width / height at 2.
  render({ aspectRatio: 2 });
  await Bun.sleep(200);
  const window = rect(hwnd);
  const sizing = new Int32Array([window[0]!, window[1]!, window[2]! + 120, window[3]!]);
  send(hwnd, 0x0214, 2, ptr(sizing) as unknown as number);
  const [clientWidth, clientHeight] = [sizing[2]! - sizing[0]! - frame[0]!, sizing[3]! - sizing[1]! - frame[1]!];
  assert.ok(Math.abs(clientWidth / clientHeight - 2) < 0.02, `WM_SIZING keeps the ratio: ${clientWidth}x${clientHeight}`);
  assert.equal(sizing[0], window[0], "the left edge stays as the right one is dragged");
  render({});

  // The window's own icon.
  const icon = () => send(hwnd, 0x007f, 1, 0);
  const before = icon();
  app.setIcon(fileURLToPath(new URL("./assets/tray-icon.png", import.meta.url)));
  await until("icon", () => icon() !== 0n && icon() !== before);

  // Snap layouts: Windows' hit test over the TitleBar's maximize button answers HTMAXBUTTON.
  const snapshot = await within("inspect the TitleBar", app.inspect());
  const button = snapshot.nodes.find(node => node.control?.label === "Maximize or restore window");
  assert.ok(button, "the TitleBar has a maximize button");
  const [bx, by] = screenPoint(hwnd, Math.round((button.x + button.width / 2) * snapshot.scale), Math.round((button.y + button.height / 2) * snapshot.scale));
  assert.equal(send(hwnd, 0x0084, 0, packed(bx, by)), 9n, "WM_NCHITTEST over the maximize button is HTMAXBUTTON");
  const hit = snapshot.nodes.find(node => node.id === "hit")!;
  const [hx, hy] = screenPoint(hwnd, Math.round((hit.x + 4) * snapshot.scale), Math.round((hit.y + 4) * snapshot.scale));
  assert.equal(send(hwnd, 0x0084, 0, packed(hx, hy)), 1n, "elsewhere it stays HTCLIENT");
  // A layout outside a frame (a hidden window lays out as updates come; `app.layout` asks for one)
  // moves the button: the hit test follows it with no frame drawn.
  const buttonAt = () => {
    const box = app.layout([button.id])?.[button.id];
    assert.ok(box, "the maximize button's box");
    return screenPoint(hwnd, Math.round((box.x + box.borderWidth / 2) * snapshot.scale), Math.round((box.y + box.borderHeight / 2) * snapshot.scale));
  };
  await change("hide", () => app.hide());
  render({ wideButtons: true });
  const [wx, wy] = buttonAt();
  assert.ok(Math.abs(wx - bx) > 20, `wider buttons moved the maximize button (${bx} -> ${wx})`);
  assert.equal(send(hwnd, 0x0084, 0, packed(wx, wy)), 9n, "WM_NCHITTEST follows a layout outside a frame");
  render({});
  await change("show", () => app.show());
  // Its click reaches the app through the non-client messages Windows sends over HTMAXBUTTON:
  // it maximizes the window, and the next one, where the maximized layout puts it, restores it.
  const clickButton = ([x, y]: readonly [number, number]) => {
    assert.ok(user32.SetCursorPos(x, y));
    for (const message of [0x00a0, 0x00a1, 0x00a2]) user32.PostMessageW(hwnd, message, 9, packed(x, y));
  };
  await change("maximize", () => clickButton(buttonAt()));
  const maximizedButton = buttonAt();
  assert.equal(send(hwnd, 0x0084, 0, packed(...maximizedButton)), 9n, "WM_NCHITTEST over the maximized window's button");
  await change("unmaximize", () => clickButton(maximizedButton));
  assert.equal(clicks, 0, "the button's clicks went to it alone");

  // Click-through, capture protection, every workspace.
  const center = () => { const r = rect(hwnd); return BigInt(Math.round((r[0]! + r[2]!) / 2)) & 0xffffffffn | BigInt(Math.round((r[1]! + r[3]!) / 2)) << 32n; };
  const under = () => Number(user32.GetAncestor(user32.WindowFromPoint(center() as unknown as number), 2));
  assert.equal(under(), hwnd, "the window is under its own centre");
  render({ clickThrough: true, contentProtection: true, allWorkspaces: true });
  await Bun.sleep(300);
  assert.equal(exStyle(hwnd) & 0x80020, 0x80020, "click-through makes it a transparent layered window");
  assert.notEqual(under(), hwnd, "the pointer goes through it");
  const affinity = new Uint32Array(1);
  assert.ok(user32.GetWindowDisplayAffinity(hwnd, ptr(affinity)));
  assert.equal(affinity[0], 0x11, "capture protection is WDA_EXCLUDEFROMCAPTURE");
  assert.equal(exStyle(hwnd) & 0x80, 0x80, "every workspace makes it a tool window");
  render({});
  await Bun.sleep(300);
  assert.equal(exStyle(hwnd) & 0xa0, 0, "off again: neither transparent nor a tool window");
  assert.equal(under(), hwnd, "the pointer reaches it again");
  assert.ok(user32.GetWindowDisplayAffinity(hwnd, ptr(affinity)));
  assert.equal(affinity[0], 0, "capture protection off");

  // Zoom keys: Ctrl+- zooms out, as in browsers.
  app.activate();
  await until("foreground (another window holds it)", () => Number(user32.GetForegroundWindow()) === hwnd);
  const keys = (vk: number) => { user32.keybd_event(0x11, 0, 0, 0); user32.keybd_event(vk, 0, 0, 0); user32.keybd_event(vk, 0, 2, 0); user32.keybd_event(0x11, 0, 2, 0); };
  keys(0xbd);
  await until("Ctrl+- zooms out", () => app.zoom() < 1);
  keys(0x30);
  await until("Ctrl+0 resets the zoom", () => app.zoom() === 1);

  // A child window is owned by the main one: it hides as the main window minimizes.
  const child = app.openWindow(() => <Window title="child" width={260} height={160}><Text>child</Text></Window>, { id: "child", child: true });
  await within("child ready", child.ready);
  const childHwnd = handle(child);
  assert.equal(Number(user32.GetWindow(childHwnd, 4)), hwnd, "the child's owner is the main window");
  await change("minimize", () => app.minimize());
  await until("the child hides with its owner", () => !user32.IsWindowVisible(childHwnd));
  await change("restore", () => app.activate());
  await until("the child shows again", () => !!user32.IsWindowVisible(childHwnd));
  child.close();
  await within("child closed", child.closed);

  // A modal window disables its owner, and the owner's input is dropped until it closes.
  const click = () => clickClient(Math.round((hit.x + 10) * snapshot.scale), Math.round((hit.y + 10) * snapshot.scale));
  const modal = app.openWindow(() => <Window title="modal" width={260} height={160}><Text>modal</Text></Window>, { id: "modal", modal: true });
  await within("modal ready", modal.ready);
  assert.equal(Number(user32.GetWindow(handle(modal), 4)), hwnd, "the modal window's owner is the main window");
  assert.equal(user32.IsWindowEnabled(hwnd), 0, "the owner is disabled");
  click();
  await Bun.sleep(400);
  assert.equal(clicks, 0, "a click on the owner does not reach it");
  modal.close();
  await within("modal closed", modal.closed);
  await until("the owner is enabled again", () => !!user32.IsWindowEnabled(hwnd));
  click();
  await until("the owner's click after the modal closed", () => clicks === 1);
  user32.SetCursorPos(savedCursor[0]!, savedCursor[1]!);

  // A popup at a point opens below it, above other windows, and closes as it loses the focus.
  const popup = app.openWindow(() => <Window title="popup" width={200} height={120}><Text>popup</Text></Window>,
    { id: "popup", popup: { anchor: { x: 300, y: 200, width: 40, height: 20, physical: true } } });
  await within("popup ready", popup.ready);
  let popupClosed = false;
  void popup.closed.then(() => { popupClosed = true; });
  const popupHwnd = handle(popup);
  const placed = rect(popupHwnd);
  assert.ok(Math.abs(placed[0]! - 300) <= 8 && Math.abs(placed[1]! - 220) <= 8, `the popup opens below its anchor: ${placed[0]},${placed[1]}`);
  assert.equal(exStyle(popupHwnd) & 0x8, 0x8, "the popup is topmost");
  popup.activate();
  await until("the popup has the focus", () => Number(user32.GetForegroundWindow()) === popupHwnd);
  app.activate();
  await until("the popup closes as it loses the focus", () => popupClosed);

  // A tray popup opens inside the work area, by the tray icon.
  app.tray({ icon: fileURLToPath(new URL("./assets/tray-icon.png", import.meta.url)), tooltip: TITLE });
  await Bun.sleep(300);
  const trayPopup = app.openWindow(() => <Window title="tray popup" width={200} height={120}><Text>tray</Text></Window>, { id: "tray-popup", popup: { anchor: "tray" } });
  await within("tray popup ready", trayPopup.ready);
  const work = new Int32Array(4);
  assert.ok(user32.SystemParametersInfoW(0x0030, 0, ptr(work), 0));
  const trayPlaced = rect(handle(trayPopup));
  assert.ok(trayPlaced[0]! >= work[0]! - 8 && trayPlaced[1]! >= work[1]! - 8 && trayPlaced[2]! <= work[2]! + 8 && trayPlaced[3]! <= work[3]! + 8,
    `the tray popup is inside the work area: ${[...trayPlaced]} in ${[...work]}`);
  trayPopup.close();
  await within("tray popup closed", trayPopup.closed);
}

stopChanges();
assert.deepEqual(errors, []);
step("close");
app.close();
await within("closed", app.closed);
console.log("smoke:window-os passed");
process.exit(0);