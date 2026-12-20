/** @jsxImportSource ../packages/core/src */
// The taskbar button, message boxes, notification clicks across runs, the jump list and the
// thumbnail toolbar, on real windows.
// - Taskbar: every progress state, a badge (with 99+), attention and its stop. Windows: the
//   badge and the error bar are read back from the taskbar button's pixels (found through UI
//   Automation); Linux (under `dbus-run-session`): the LauncherEntry update is read with
//   dbus-monitor. Attention has no read-back on either.
// - Windows: a message box answered through UI Automation (checkbox toggled, a button pressed),
//   one dismissed, and one held open while a second window of the app takes a command and draws
//   it, a request is answered and the process stays idle (CPU time over a measured window); a
//   box over the second window then opens, and the held box, answered first, settles first.
// - Windows: a notification click after the app exited. A child process shows a notification and
//   exits; the smoke reads that toast's launch arguments from the notification history and hands
//   them to the activator Windows recorded for the app (HKCU ...\AppUserModelId\<id>\
//   CustomActivator) exactly as a click on the toast does (CoCreateInstance +
//   INotificationActivationCallback::Activate). COM starts the app with its notification flag,
//   and that run must receive the notification's id and args in onNotificationClick.
// - Windows: the jump list is written (its file under Recent\CustomDestinations holds the task
//   and the category), its task's link is run the way the shell runs it and starts this script
//   with the task's arguments, `null` and the installer's DeleteList remove it again; of two
//   lists set without waiting (the later through the second window's handle) the later stays.
// - Windows: thumbnail buttons are set, and a click arrives as Explorer sends it (WM_COMMAND with
//   THBN_CLICKED and the button's slot) and reaches onThumbnailButton.
// Every registry entry, toast history, jump list and work file the run makes is removed in a
// `finally`.
//   bun scripts/smoke-taskbar.tsx
import { Text, View, Window, createApp, readPngRgba, type NotificationClick } from "@tarve/core";
import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { defaultSystem } from "../packages/core/setup/install";

const TITLE = "Tarve taskbar smoke";
/** The main window's identity on Windows: a known id for its jump list. */
const IDENTITY = "Tarve.TaskbarSmoke";
const WORK = join(resolve(import.meta.dir, ".."), "work");
const ACTIVATED = join(WORK, "taskbar-smoke-activation.json");
const ACTIVATED_LOG = join(WORK, "taskbar-smoke-activation.log");
const JUMPED = join(WORK, "taskbar-smoke-jump.json");
const PNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
const windows = process.platform === "win32";

/** powershell.exe arguments that run `script` as written (no command-line quoting of its quotes). */
const powershellArgs = (script: string) =>
  ["powershell.exe", "-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(`$ErrorActionPreference = 'Stop'; ${script}`, "utf16le").toString("base64")];

const powershell = (script: string): string => {
  const [command, ...args] = powershellArgs(script);
  const run = spawnSync(command!, args, { encoding: "utf8", timeout: 60_000 });
  if (run.status !== 0) throw new Error(`powershell failed (${run.status}): ${run.stderr || run.stdout}`);
  return run.stdout.trim();
};

/** `text` inside a PowerShell single-quoted string. */
const ps = (text: string) => `'${text.replaceAll("'", "''")}'`;

/** The last failed check, for the watchdog's message. */
let lastProblem = "";

/** Calls `check` until it returns a value (not undefined), at most `ms`; each call is real work, no fixed waits. */
async function until<T>(what: string, ms: number, check: () => T | undefined | Promise<T | undefined>): Promise<T> {
  const start = Date.now();
  const end = start + ms;
  let last: unknown;
  for (;;) {
    const tried = Date.now();
    try {
      const value = await check();
      if (value !== undefined) return value;
      lastProblem = `${what}: not yet (the check took ${Date.now() - tried} ms, ${Date.now() - start} ms in all)`;
    } catch (error) {
      last = error;
      lastProblem = `${what}: ${error instanceof Error ? error.message : String(error)} (the check took ${Date.now() - tried} ms, ${Date.now() - start} ms in all)`;
    }
    if (Date.now() > end) throw new Error(`${what}: not within ${ms} ms${last ? ` (${last instanceof Error ? last.message : String(last)})` : ""}`);
    await new Promise(resolve => setImmediate(resolve));
  }
}

if (process.argv.includes("--tarve-jump-task")) {
  // Started by the jump list's task link: report the arguments it carried.
  mkdirSync(WORK, { recursive: true });
  writeFileSync(JUMPED, JSON.stringify(process.argv.slice(2)));
  process.exit(0);
}

if (process.argv.includes("--tarve-notification-activated")) {
  // Started by COM for the click (no console): report what reached onNotificationClick, and
  // leave a trace of the run for the smoke to show when the click never arrives.
  const trace = (line: string) => appendFileSync(ACTIVATED_LOG, `${new Date().toISOString()} ${line}\n`);
  trace(`started: ${JSON.stringify(process.argv)} cwd=${process.cwd()}`);
  process.on("uncaughtException", error => { trace(`uncaught: ${error.stack ?? error}`); process.exit(1); });
  const app = createApp(() => <Window title={TITLE}><Text>activated</Text></Window>);
  app.onEvent(event => { if (event.type === "error") trace(`error: ${event.message}`); });
  app.ready.then(() => trace("ready"), error => trace(`not ready: ${error}`));
  const timeout = setTimeout(() => { trace("no click within 30 s"); app.close(); }, 30_000);
  app.onNotificationClick(click => {
    writeFileSync(ACTIVATED, JSON.stringify(click));
    clearTimeout(timeout);
    app.close();
  });
  await app.closed;
  process.exit(0);
}

if (process.argv.includes("--show-notification")) {
  // The earlier run (no appIdentity: the id comes from bun.exe and this script): show the
  // notification, then exit (its activator goes with it).
  const errors: string[] = [];
  const app = createApp(() => <Window title={TITLE}><Text>notify</Text></Window>, { headless: true });
  app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
  await app.ready;
  app.notify({ id: "smoke-note", title: "Tarve taskbar smoke", body: "Click handling across runs", silent: true, tag: "smoke", args: "open=42" });
  await app.close();
  await app.closed;
  if (errors.length) { console.error(errors.join("\n")); process.exit(1); }
  process.exit(0);
}

let stage = "start";
const step = (name: string) => { stage = name; console.log(`[smoke-taskbar] ${name}`); };
let presser: { kill(): void } | undefined;
const watchdog = setTimeout(() => {
  console.error(`[smoke-taskbar] stuck at: ${stage}${lastProblem ? `\nlast failed check: ${lastProblem}` : ""}`);
  presser?.kill();
  void cleanUp().finally(() => process.exit(1));
}, 300_000);

/** Removes what the run made: activators of this script, the app ids' keys and toast histories, the jump list and the work files. */
async function cleanUp(): Promise<void> {
  if (!windows) return;
  const script = import.meta.path;
  try {
    const left = powershell([
      `$script = ${ps(script)}`,
      "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null",
      "$root = 'HKCU:\\Software\\Classes\\AppUserModelId'",
      "Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue | ForEach-Object {",
      "  $name = $_.PSChildName; $clsid = $_.GetValue('CustomActivator'); $mine = $name -eq " + ps(IDENTITY) + " -or $name -like 'Tarve.smoke_taskbar.*'",
      "  if ($clsid) { $server = Get-Item -LiteralPath \"HKCU:\\Software\\Classes\\CLSID\\$clsid\\LocalServer32\" -ErrorAction SilentlyContinue; if ($server -and ([string]$server.GetValue('')).Contains($script)) { $mine = $true; Remove-Item -LiteralPath \"HKCU:\\Software\\Classes\\CLSID\\$clsid\" -Recurse -Force } }",
      "  if ($mine) {",
      "    try { [Windows.UI.Notifications.ToastNotificationManager]::History.Clear($name) } catch { \"toast history of ${name}: $($_.Exception.Message)\" }",
      "    Remove-Item -LiteralPath $_.PSPath -Recurse -Force",
      "  }",
      "}",
    ].join("\n"));
    if (left) console.error(`[smoke-taskbar] cleanup: ${left}`);
  } catch (error) {
    console.error(`[smoke-taskbar] registry cleanup: ${error instanceof Error ? error.message : String(error)}`);
  }
  await defaultSystem().deleteJumpList(IDENTITY).catch(() => { /* none written */ });
  for (const file of [ACTIVATED, ACTIVATED_LOG, JUMPED]) rmSync(file, { force: true });
}

/** Windows: whether Explorer's taskbar is shown on this desktop (a hidden one has no buttons to read back). */
function taskbarShown(): boolean {
  return powershell([
    `Add-Type -Namespace Smoke -Name Tray -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string className, string title); [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);'`,
    "$tray = [Smoke.Tray]::FindWindowW('Shell_TrayWnd', $null)",
    "($tray -ne [IntPtr]::Zero -and [Smoke.Tray]::IsWindowVisible($tray))",
  ].join("; ")) === "True";
}

/** Windows: the taskbar button of the window titled `TITLE`, as UI Automation finds it, and its red pixels. */
function taskbarButtonRed(): { red: number; area: number } {
  const out = powershell([
    "Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing",
    "$A = [System.Windows.Automation.AutomationElement]; $S = [System.Windows.Automation.TreeScope]",
    "$tray = $A::RootElement.FindFirst($S::Children, (New-Object System.Windows.Automation.PropertyCondition($A::ClassNameProperty, 'Shell_TrayWnd')))",
    "if (-not $tray) { throw 'no taskbar (Shell_TrayWnd)' }",
    "$buttons = $tray.FindAll($S::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)))",
    `$button = @($buttons | Where-Object { $_.Current.Name -like ${ps(`${TITLE}*`)} })[0]`,
    "if (-not $button) { throw ('no taskbar button; buttons: ' + (@($buttons | ForEach-Object { $_.Current.Name }) -join '|')) }",
    "$r = $button.Current.BoundingRectangle",
    "$w = [int]$r.Width; $h = [int]$r.Height",
    "$bitmap = New-Object System.Drawing.Bitmap $w, $h",
    "$g = [System.Drawing.Graphics]::FromImage($bitmap); $g.CopyFromScreen([int]$r.X, [int]$r.Y, 0, 0, $bitmap.Size); $g.Dispose()",
    "$red = 0; for ($y = 0; $y -lt $h; $y++) { for ($x = 0; $x -lt $w; $x++) { $p = $bitmap.GetPixel($x, $y); if ($p.R -gt 160 -and $p.G -lt 100 -and $p.B -lt 100) { $red++ } } }",
    "\"$red $($w * $h)\"",
  ].join("; "));
  const [red, area] = out.split(" ").map(Number);
  return { red: red!, area: area! };
}

/** Windows: posts `message` to window `hwnd`, as another process (Explorer) would. */
function postMessage(hwnd: string, message: string, wparam: number): void {
  powershell([
    `Add-Type -Namespace Smoke -Name Post -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern uint RegisterWindowMessageW(string name); [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, UIntPtr wparam, IntPtr lparam);'`,
    `$message = ${/^\d+$/.test(message) ? message : `[Smoke.Post]::RegisterWindowMessageW(${ps(message)})`}`,
    `if (-not [Smoke.Post]::PostMessageW([IntPtr]${hwnd}, $message, [UIntPtr][uint64]${wparam}, [IntPtr]::Zero)) { throw 'PostMessage failed' }`,
  ].join("; "));
}

const errors: string[] = [];
await cleanUp();
try {
  step("open the window");
  const app = createApp(() => <Window title={TITLE} width={360} height={200}><Text>taskbar</Text></Window>, {
    onError: event => errors.push(event.error.message),
    ...process.platform === "linux" ? { appIdentity: { id: "dev.tarve.TaskbarSmoke", name: TITLE } } : windows ? { appIdentity: { id: IDENTITY, name: TITLE } } : {},
  });
  app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
  await app.ready;
  const hwnd = windows ? await until("the window's handle", 10_000, () => app.nativeHandle()) : undefined;

  // Linux: what docks receive, read once dbus-monitor is listening (its first output).
  const monitor = process.platform === "linux"
    ? Bun.spawn(["dbus-monitor", "--session", "interface='com.canonical.Unity.LauncherEntry'"], { stdout: "pipe", stderr: "ignore" })
    : undefined;
  const monitored = monitor?.stdout.getReader();
  let seen = "";
  /** Reads the monitor's output until `done` holds for it, at most 10 s. */
  const readMonitor = async (done: (text: string) => boolean) => {
    const stop = setTimeout(() => monitor!.kill(), 10_000);
    while (!done(seen)) {
      const chunk = await monitored!.read();
      if (chunk.done) break;
      seen += new TextDecoder().decode(chunk.value);
    }
    clearTimeout(stop);
  };
  if (monitor) await readMonitor(text => text.length > 0);

  step("taskbar states");
  const shown = windows && taskbarShown();
  if (windows && !shown) console.warn("[smoke-taskbar] the Windows taskbar is hidden on this desktop: its button cannot be read back, only that every state was taken without errors");
  const baseline = shown ? await until("the taskbar button", 20_000, () => taskbarButtonRed()) : undefined;
  assert.deepEqual(app.setTaskbarProgress(0.3), { supported: true });
  for (const state of ["paused", "indeterminate", "normal"] as const) app.setTaskbarProgress(0.6, { state });
  let taskbarReadBack: unknown = windows ? "not read back: the Windows taskbar is hidden on this desktop" : "linux: dbus-monitor";
  if (baseline) {
    // An error bar and a badge are red on the button; without them it is back to its own colours.
    const reddened = (what: string) => until(what, 15_000, () => { const now = taskbarButtonRed(); return now.red > baseline.red + 30 ? now.red : undefined; });
    const cleared = (what: string) => until(what, 15_000, () => { const now = taskbarButtonRed(); return now.red <= baseline.red + 10 ? now.red : undefined; });
    app.setTaskbarProgress(1, { state: "error" });
    const errorBar = await reddened("the error bar shows");
    app.setTaskbarProgress(null);
    await cleared("the bar goes");
    app.setBadge(5, { description: "5 unread" });
    const badge = await reddened("the badge shows");
    app.setBadge(120);
    app.setBadge(null);
    await cleared("the badge goes");
    taskbarReadBack = { baselineRed: baseline.red, errorBarRed: errorBar, badgeRed: badge };
  } else {
    app.setTaskbarProgress(1, { state: "error" });
    app.setBadge(5, { description: "5 unread" });
    app.setBadge(120);
  }
  app.requestAttention("informational");
  app.requestAttention(null);
  app.requestAttention("critical");
  app.requestAttention(null);
  app.setBadge(5);
  if (monitor) {
    const entry = /application:\/\/dev\.tarve\.TaskbarSmoke\.desktop/;
    const count = /"count"\s+variant\s+int64 5/;
    await readMonitor(text => entry.test(text) && count.test(text));
    monitor.kill();
    assert.match(seen, entry, "LauncherEntry names the desktop entry");
    assert.match(seen, count, "the badge count reached the bus");
  }
  assert.deepEqual(errors, [], "the taskbar button took every state");
  const taskbar = { progressStates: 5, badges: [5, 120], attention: ["informational", "critical", null], readBack: taskbarReadBack };

  let messageBoxes: unknown = "linux: not answered automatically (no UI Automation)";
  let activation: unknown = "windows only";
  let jumpList: unknown = "windows only";
  let thumbnails: unknown = "windows only";
  if (!windows) {
    assert.deepEqual(await app.setJumpList({ tasks: [{ title: "Smoke task", args: ["--x"] }] }), { supported: false, removed: [] });
    assert.deepEqual(app.setThumbnailButtons([{ id: "play", tooltip: "Play" }]), { supported: false });
  }
  if (windows) {
    /**
     * Answers the message box `title` of this process through UI Automation. The box is found by
     * its window (a task dialog, class #32770), not through the app window's UI Automation tree.
     */
    const answer = (title: string, action: { toggle?: string; press?: string }) => presser = Bun.spawn(powershellArgs([
      "Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes",
      `Add-Type -Namespace Smoke -Name User32 -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string className, string title); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);'`,
      "$A = [System.Windows.Automation.AutomationElement]; $S = [System.Windows.Automation.TreeScope]",
      "$box = $null; $owner = [uint32]0",
      `for ($i = 0; $i -lt 200 -and -not $box; $i++) { $window = [Smoke.User32]::FindWindowW('#32770', ${ps(title)}); if ($window -ne [IntPtr]::Zero -and [Smoke.User32]::GetWindowThreadProcessId($window, [ref]$owner) -and $owner -eq ${process.pid}) { $box = $A::FromHandle($window) } else { Start-Sleep -Milliseconds 100 } }`,
      "if (-not $box) { 'no message box'; exit 1 }",
      // The box's window exists before its content: the controls are waited for.
      "function Control($name, $type) { $condition = New-Object System.Windows.Automation.AndCondition((New-Object System.Windows.Automation.PropertyCondition($A::NameProperty, $name)), (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $type))); for ($i = 0; $i -lt 100; $i++) { $found = $box.FindFirst($S::Descendants, $condition); if ($found) { return $found }; Start-Sleep -Milliseconds 100 }; $seen = @($box.FindAll($S::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.ControlType.ProgrammaticName + ' ' + $_.Current.Name }) -join '|'; throw \"no $($type.ProgrammaticName) '$name' in the box: $seen\" }",
      ...action.toggle ? [`(Control ${ps(action.toggle)} ([System.Windows.Automation.ControlType]::CheckBox)).GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()`] : [],
      // TaskDialog draws its push buttons with DirectUI, which exposes them as named panes.
      ...action.press ? [`$button = Control ${ps(action.press)} ([System.Windows.Automation.ControlType]::Pane)`] : [],
      "$names = @($box.FindAll($S::Descendants, [System.Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }) -join '|'",
      action.press
        ? "$invoke = $null; if ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) { $invoke.Invoke() } else { Add-Type -AssemblyName System.Windows.Forms; $button.SetFocus(); [System.Windows.Forms.SendKeys]::SendWait(' ') }"
        : "$box.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()",
      "$names",
    ].join("; ")), { stdout: "pipe", stderr: "inherit" });
    /** The box's answer, or a failure as soon as UI Automation gives up on it. */
    const answered = async <T,>(box: Promise<T>, presser: ReturnType<typeof answer>): Promise<[T, string]> => {
      const failed = presser.exited.then(async code => {
        if (code === 0) return new Promise<never>(() => {});
        throw new Error(`UI Automation could not answer the message box (${code}): ${await new Response(presser.stdout).text()}`);
      });
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<never>((_, reject) => {
        timer = setTimeout(() => { presser.kill(); reject(new Error("UI Automation did not answer the message box within 30 s")); }, 30_000);
      });
      const result = await Promise.race([box, failed, late]).catch(async (error: unknown) => {
        console.error(`[smoke-taskbar] ${error instanceof Error ? error.message : String(error)}`);
        await cleanUp();
        process.exit(1);
      });
      clearTimeout(timer);
      await presser.exited;
      return [result, (await new Response(presser.stdout).text()).trim()];
    };

    step("message box answered through UI Automation");
    const pressed = app.messageBox({
      title: "Taskbar smoke question", message: "Keep the changes?", detail: "Answered through UI Automation.",
      buttons: ["Keep", "Later", "Discard"], defaultId: 0, cancelId: 2, kind: "warning", checkbox: { label: "Remember this" },
    });
    const [pressedResult, names] = await answered(pressed, answer("Taskbar smoke question", { toggle: "Remember this", press: "Later" }));
    assert.match(names, /Keep the changes\?/, "the message shows");
    assert.match(names, /Answered through UI Automation\./, "the detail shows");
    assert.deepEqual(pressedResult, { button: 1, checked: true, supported: true });

    step("message box dismissed through UI Automation");
    const dismissed = app.messageBox({ title: "Taskbar smoke dismissal", message: "Close me", buttons: ["OK", "Cancel"], cancelId: 1, kind: "question" });
    const [dismissedResult] = await answered(dismissed, answer("Taskbar smoke dismissal", {}));
    assert.deepEqual(dismissedResult, { button: 1, checked: false, supported: true });

    step("an open message box leaves the app working");
    const boxOpen = (title: string) => powershell(
      `Add-Type -Namespace Smoke -Name Find -MemberDefinition '[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string className, string title);'; [Smoke.Find]::FindWindowW('#32770', ${ps(title)})`,
    ) !== "0";
    let colour = "#ff0000";
    const second = app.openWindow(() => <Window title="Taskbar smoke second" width={160} height={100}><View style={{ width: 160, height: 100, background: colour }} /></Window>, { debug: true });
    await second.ready;
    const held = app.messageBox({ title: "Taskbar smoke held", message: "Open while the app works", buttons: ["OK"], cancelId: 0 });
    await until("the held box opens", 20_000, () => boxOpen("Taskbar smoke held") ? true : undefined);
    // A request goes through and is answered while the box is open.
    const screens = await Promise.race([app.screens(), new Promise<never>((_, reject) => setTimeout(() => reject(new Error("no screens answer while the box is open")), 10_000))]);
    assert.ok(screens.screens.length > 0, "screens answered");
    // The other window takes the new colour and draws it.
    colour = "#0000ff";
    second.update();
    const capture = join(WORK, "taskbar-smoke-second.png");
    mkdirSync(WORK, { recursive: true });
    await Promise.race([second.capture(capture), new Promise<never>((_, reject) => setTimeout(() => reject(new Error("no capture while the box is open")), 10_000))]);
    const image = await readPngRgba(capture);
    const centre = ((image.height >> 1) * image.width + (image.width >> 1)) * 4;
    assert.deepEqual([...image.rgba.subarray(centre, centre + 3)], [0, 0, 255], "the second window drew its new colour");
    rmSync(capture, { force: true });
    // Nothing to do: the process sleeps (CPU time over a measured window).
    const before = process.cpuUsage();
    const measured = 2000;
    await new Promise(resolve => setTimeout(resolve, measured));
    const used = process.cpuUsage(before);
    const cpuShare = (used.user + used.system) / 1000 / measured;
    assert.ok(cpuShare < 0.1, `idle while the box is open: ${(cpuShare * 100).toFixed(1)} % of a core`);
    // A second box, over the other window: the first one answered settles first, the other still open.
    const over = second.messageBox({ title: "Taskbar smoke over", message: "Over the second window", buttons: ["OK"], cancelId: 0 });
    await until("the second box opens", 20_000, () => boxOpen("Taskbar smoke over") ? true : undefined);
    const [heldResult] = await answered(held, answer("Taskbar smoke held", {}));
    assert.deepEqual(heldResult, { button: 0, checked: false, supported: true });
    assert.ok(boxOpen("Taskbar smoke over"), "the other box stays open");
    const [overResult] = await answered(over, answer("Taskbar smoke over", {}));
    assert.deepEqual(overResult, { button: 0, checked: false, supported: true });
    messageBoxes = { pressed: pressedResult, dismissed: dismissedResult, held: { screens: screens.screens.length, drewWhileOpen: true, cpuPercent: Number((cpuShare * 100).toFixed(1)) }, firstAnsweredFirst: true };

    step("jump list");
    const customDestinations = join(process.env.APPDATA!, "Microsoft", "Windows", "Recent", "CustomDestinations");
    const utf16 = (text: string) => Buffer.from(text, "utf16le");
    /** The jump list file holding `text`, if one does. */
    const listFile = (text: string) => existsSync(customDestinations)
      ? readdirSync(customDestinations).map(name => join(customDestinations, name)).filter(path => path.endsWith(".customDestinations-ms") && readFileSync(path).includes(utf16(text)))
        .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0]
      : undefined;
    const taskArgs = ["--tarve-jump-task", "jump=7 & more"];
    const list = { tasks: [{ title: "Smoke task", args: taskArgs, description: "Starts the smoke" }, { separator: true as const }, { title: "Smoke settings", args: ["--tarve-jump-task", "settings"] }],
      categories: [{ title: "Smoke projects", items: [{ title: "Smoke alpha", args: ["--tarve-jump-task", "alpha"] }] }] };
    // "Show recently opened items" off (Start_TrackDocs 0; on when absent) hides every category.
    const categoriesHidden = powershell("(Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced' -ErrorAction SilentlyContinue).Start_TrackDocs") === "0";
    assert.deepEqual(await app.setJumpList(list), { supported: true, removed: [], ...categoriesHidden ? { categoriesHidden: true } : {} });
    const file = await until("the jump list file", 10_000, () => listFile("Smoke task"));
    assert.equal(readFileSync(file).includes(utf16("Smoke projects")), !categoriesHidden, "the custom category is in the list exactly when categories show");
    // Each item is a shell link: run the task's as the shell runs it.
    const bytes = readFileSync(file);
    const header = Buffer.from([0x4c, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const starts: number[] = [];
    for (let at = bytes.indexOf(header); at >= 0; at = bytes.indexOf(header, at + 1)) starts.push(at);
    const links = starts.map((start, index) => {
      const path = join(WORK, `taskbar-smoke-link-${index}.lnk`);
      writeFileSync(path, bytes.subarray(start, starts[index + 1] ?? bytes.length));
      return path;
    });
    const described = JSON.parse(powershell(`$shell = New-Object -ComObject WScript.Shell; ConvertTo-Json -Compress @(${links.map(path => `($shell.CreateShortcut(${ps(path)}) | Select-Object TargetPath, Arguments, FullName)`).join(", ")})`) || "[]") as { TargetPath: string; Arguments: string; FullName: string }[];
    const task = described.find(link => link.Arguments.includes("jump=7"));
    assert.ok(task, `the task's link is in the list: ${JSON.stringify(described)}`);
    assert.equal(task.TargetPath.toLowerCase(), process.execPath.toLowerCase(), "the task starts this runtime");
    rmSync(JUMPED, { force: true });
    powershell(`Invoke-Item -LiteralPath ${ps(task.FullName)}`);
    const jumped = await until("the task's run", 30_000, () => existsSync(JUMPED) ? JSON.parse(readFileSync(JUMPED, "utf8")) as string[] : undefined);
    assert.deepEqual(jumped, taskArgs, "the task started the app with its arguments");
    for (const path of links) rmSync(path, { force: true });
    assert.deepEqual(await app.setJumpList(null), { supported: true, removed: [] });
    await until("null removes the list", 10_000, () => listFile("Smoke task") ? undefined : true);
    // Two lists set without waiting, the later one through the other window: written one after the
    // other, so the later one stays, and each handle has its answer.
    const stale = app.setJumpList({ tasks: [{ title: "Smoke stale", args: ["--tarve-jump-task", "stale"] }] });
    assert.deepEqual(await second.setJumpList(list), { supported: true, removed: [], ...categoriesHidden ? { categoriesHidden: true } : {} });
    assert.deepEqual(await stale, { supported: true, removed: [] });
    const latest = await until("the list again", 10_000, () => listFile("Smoke task"));
    assert.ok(!readFileSync(latest).includes(utf16("Smoke stale")), "the later list stays");
    second.close();
    await second.closed;
    await defaultSystem().deleteJumpList(IDENTITY);
    await until("the installer's DeleteList removes it", 10_000, () => listFile("Smoke task") ? undefined : true);
    jumpList = { file, categoriesHidden, links: described.length, task: { target: task.TargetPath, arguments: task.Arguments }, started: jumped };

    step("thumbnail buttons");
    const clicks: string[] = [];
    app.onThumbnailButton(id => clicks.push(id));
    let played = 0;
    assert.deepEqual(app.setThumbnailButtons([
      { id: "play", tooltip: "Play", icon: PNG, onClick: () => played++ },
      { id: "next", tooltip: "Next", icon: PNG, dismissOnClick: true },
    ]), { supported: true });
    // Explorer's click: WM_COMMAND (0x111) with THBN_CLICKED (0x1800) and the button's slot.
    postMessage(hwnd!, "273", (0x1800 << 16) | 1);
    postMessage(hwnd!, "273", (0x1800 << 16) | 0);
    await until("the clicks arrive", 10_000, () => clicks.length >= 2 ? true : undefined);
    assert.deepEqual(clicks, ["next", "play"]);
    assert.equal(played, 1, "the button's onClick ran");
    // Fewer buttons later: the rest are hidden, a click on a slot past them is none.
    app.setThumbnailButtons([{ id: "stop", tooltip: "Stop", icon: PNG }]);
    postMessage(hwnd!, "273", (0x1800 << 16) | 0);
    await until("the new button's click", 10_000, () => clicks.length >= 3 ? true : undefined);
    assert.equal(clicks[2], "stop");
    assert.deepEqual(errors, [], "the thumbnail toolbar took every set");
    thumbnails = { clicks, onClick: played };
  }
  assert.deepEqual(errors, []);
  app.close();
  await app.closed;

  if (windows) {
    mkdirSync(WORK, { recursive: true });
    rmSync(ACTIVATED, { force: true });
    step("an earlier run shows a notification");
    const shown = spawnSync(process.execPath, [import.meta.path, "--show-notification"], { encoding: "utf8", timeout: 60_000 });
    assert.equal(shown.status, 0, `the earlier run showed its notification: ${shown.stderr}`);
    // The id that run had: the AppUserModelId whose activator starts this script.
    const found = powershell([
      `$script = ${ps(import.meta.path)}`,
      "Get-ChildItem -LiteralPath 'HKCU:\\Software\\Classes\\AppUserModelId' | ForEach-Object { $clsid = $_.GetValue('CustomActivator'); if ($clsid) { $server = Get-Item -LiteralPath \"HKCU:\\Software\\Classes\\CLSID\\$clsid\\LocalServer32\" -ErrorAction SilentlyContinue; if ($server -and ([string]$server.GetValue('')).Contains($script)) { $_.PSChildName + '|' + $clsid + '|' + $server.GetValue('') + '|' + $_.GetValue('DisplayName') } } }",
    ].join("; ")).split(/\r?\n/).filter(Boolean);
    assert.equal(found.length, 1, `one app id runs this script: ${found.join(" / ")}`);
    const [appId, clsid, server, displayName] = found[0]!.split("|") as [string, string, string, string];
    assert.match(appId, /^Tarve\.smoke_taskbar\.[0-9a-f]{16}$/, "the id comes from the script, not the window title");
    assert.equal(displayName, TITLE, "the id shows under the app's name");
    assert.match(clsid, /^\{[0-9A-F-]{36}\}$/i, "the app id names its activator");
    assert.ok(server.endsWith("--tarve-notification-activated"), `the activator starts this app: ${server}`);
    step("activate the notification after the app exited");
    // The toast's own launch arguments, as Windows keeps them.
    const launches = powershell([
      "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null",
      `[Windows.UI.Notifications.ToastNotificationManager]::History.GetHistory(${ps(appId)}) | ForEach-Object { $_.Content.DocumentElement.GetAttribute('launch') }`,
    ].join("; ")).split(/\r?\n/).filter(Boolean);
    const launch = launches.find(text => text.includes("id=smoke-note"));
    assert.ok(launch, `the toast is in the notification history: ${JSON.stringify(launches)}`);
    rmSync(ACTIVATED_LOG, { force: true });
    const activatedLog = () => existsSync(ACTIVATED_LOG) ? readFileSync(ACTIVATED_LOG, "utf8") : "(the started app left no trace)\n";
    try {
      powershell([
        // The cast is C#'s (a QueryInterface through the system's proxy); PowerShell's own
        // conversion of a __ComObject to an interface does not query it.
        `Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; [ComImport, Guid("53E31837-6600-4a81-9395-75CFFE746F94"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] public interface INotificationActivationCallback { void Activate([MarshalAs(UnmanagedType.LPWStr)] string appUserModelId, [MarshalAs(UnmanagedType.LPWStr)] string invokedArgs, IntPtr data, uint count); } public static class Toast { public static void Click(Guid clsid, string appId, string args) { object activator = Activator.CreateInstance(Type.GetTypeFromCLSID(clsid)); ((INotificationActivationCallback)activator).Activate(appId, args, IntPtr.Zero, 0); } }'`,
        `[Toast]::Click([Guid]${ps(clsid)}, ${ps(appId)}, ${ps(launch)})`,
      ].join("; "));
    } catch (error) {
      throw new Error(`${error instanceof Error ? error.message : String(error)}\nthe started app:\n${activatedLog()}`);
    }
    const click = await until("the started app reports the click", 30_000, () => existsSync(ACTIVATED) ? JSON.parse(readFileSync(ACTIVATED, "utf8")) as NotificationClick : undefined)
      .catch(error => { throw new Error(`${error.message}\nthe started app:\n${activatedLog()}`); });
    assert.deepEqual(click, { id: "smoke-note", args: "open=42" });
    activation = { appId, clsid, launch, click };
  }
  clearTimeout(watchdog);
  console.log(JSON.stringify({ result: "PASS", taskbar, messageBoxes, jumpList, thumbnails, activation }, null, 2));
} catch (error) {
  // The app's window keeps the process alive: a rejection alone would leave it to the watchdog.
  console.error(`[smoke-taskbar] failed at: ${stage}\n${error instanceof Error ? error.stack ?? error.message : String(error)}`);
  process.exitCode = 1;
} finally {
  await cleanUp();
}
process.exit(process.exitCode ?? 0);
