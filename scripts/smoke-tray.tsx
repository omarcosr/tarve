// Drives a real tray icon end to end: Windows posts the shell callback messages
// and keyboard input to the native popup menu; Linux calls the StatusNotifierItem
// and dbusmenu methods over the session bus, exactly as a panel host does.
// Linux: run under `dbus-run-session`. Without a tray host the item still goes on the bus
// and the tray reports `available: false` (checked below), never an error.
import { Text, Window, createApp, type TrayAvailability } from "@tarve/core";
import { strict as assert } from "node:assert";

const errors: string[] = [];
const seen: string[] = [];
const availability: TrayAvailability[] = [];
const app = createApp(() => <Window title="tray smoke"><Text>tray</Text></Window>, {
  headless: true,
  onError: event => errors.push(event.error.message),
});
app.onEvent(event => { if (event.type === "error") errors.push(event.message); });
await app.ready;

const icon = new URL("./assets/tray-icon.png", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");
const tray = app.tray({
  icon,
  tooltip: "Tarve smoke",
  onClick: () => seen.push("click"),
  onDoubleClick: () => seen.push("secondary"),
  onMenu: id => seen.push(`menu:${id}`),
  onAvailability: state => availability.push(state),
  menu: [
    { id: "open", label: "Open" },
    { type: "separator" },
    { id: "more", label: "More", items: [{ id: "mute", label: "Mute", checked: false }] },
    { id: "quit", label: "Quit" },
  ],
});

async function until(label: string, predicate: () => boolean | Promise<boolean>, timeout = 5000): Promise<void> {
  const end = Date.now() + timeout;
  while (!(await predicate())) {
    if (errors.length) throw new Error(`${label}: ${errors.join(" | ")}`);
    if (Date.now() > end) throw new Error(`${label}: timed out; seen ${JSON.stringify(seen)}`);
    await Bun.sleep(20);
  }
}
/** The icon is gone from the shell or the bus (set below where that can be seen). */
let trayGone = async () => true;

if (process.platform === "win32") {
  const { dlopen, FFIType } = await import("bun:ffi");
  const user32 = dlopen("user32.dll", {
    FindWindowW: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.ptr },
    FindWindowExW: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.ptr], returns: FFIType.ptr },
    GetWindowThreadProcessId: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.u32 },
    PostMessageW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.i64], returns: FFIType.i32 },
    keybd_event: { args: [FFIType.u8, FFIType.u8, FFIType.u32, FFIType.u64], returns: FFIType.void },
  });
  const wide = (text: string) => Buffer.from(text + "\0", "utf16le");
  let hwnd = null as ReturnType<typeof user32.symbols.FindWindowW>;
  // This process's own tray window: another Tarve app in the tray has one too.
  const ownTrayWindow = () => {
    const pid = new Uint32Array(1);
    for (let at = user32.symbols.FindWindowExW(null, null, wide("TarveTrayWindow"), null); at; at = user32.symbols.FindWindowExW(null, at, wide("TarveTrayWindow"), null)) {
      user32.symbols.GetWindowThreadProcessId(at, pid);
      if (pid[0] === process.pid) return at;
    }
    return null;
  };
  await until("tray window", () => (hwnd = ownTrayWindow()) !== null);
  const CALLBACK = 0x8000 + 0x7a1;
  // As the shell sends it with NOTIFYICON_VERSION_4: lParam the message and, in its high word,
  // the icon's uID (1 for the app's first icon); wParam the screen point.
  const post = (message: number, uid = 1) => assert.ok(user32.symbols.PostMessageW(hwnd, CALLBACK, (40 << 16) | 30, (uid << 16) | message));
  post(0x0202);
  await until("click", () => seen.includes("click"));
  post(0x0203);
  await until("double click", () => seen.includes("secondary"));
  // Those 16 bits are all of an icon's uID the callbacks carry: a removed icon's uID goes to the
  // next icon shown, so showing and removing icons never outgrows them.
  const second = app.tray({ id: "second", icon, tooltip: "Tarve smoke 2", onClick: () => seen.push("click:second") });
  const third = app.tray({ id: "third", icon, tooltip: "Tarve smoke 3", onClick: () => seen.push("click:third") });
  await until("the third icon shown", () => third.availability()?.available === true);
  post(0x0202, 3);
  await until("a click on the third icon", () => seen.includes("click:third"));
  second.remove();
  const fourth = app.tray({ id: "fourth", icon, tooltip: "Tarve smoke 4", onClick: () => seen.push("click:fourth") });
  await until("the fourth icon shown", () => fourth.availability()?.available === true);
  post(0x0202, 2);
  await until("a click on the icon shown in the second one's place", () => seen.includes("click:fourth"));
  third.remove();
  fourth.remove();
  // The menu runs a modal loop on the event-loop thread. Keystrokes go straight to
  // the popup menu window (class #32768): synthetic global input would need the
  // foreground lock that the shell grants a real tray click.
  const choose = async (keys: number[]) => {
    // WM_CONTEXTMENU: a right click or the keyboard asking for the icon's menu.
    post(0x007b);
    let menu = null as ReturnType<typeof user32.symbols.FindWindowW>;
    await until("popup menu", () => (menu = user32.symbols.FindWindowW(wide("#32768"), null)) !== null);
    for (const vk of keys) assert.ok(user32.symbols.PostMessageW(menu, 0x0100, vk, 0));
  };
  await choose([0x28, 0x0d]);
  await until("menu item", () => seen.includes("menu:open"));
  await choose([0x26, 0x0d]);
  await until("last menu item", () => seen.includes("menu:quit"));
  // The balloon itself is shell UI; this checks the shell accepted it.
  app.notify({ title: "Tarve smoke", body: "notification" });
  await choose([0x1b]);
  await until("Escape dismissing the menu", () => user32.symbols.FindWindowW(wide("#32768"), null) === null);
  trayGone = async () => /no tray icon/.test((await tray.rect()).reason ?? "");
} else if (process.platform === "linux") {
  // A bare session bus has no tray host: the tray says so, shows once one starts and
  // says so again when it stops (scripts/fake-sni-watcher.py plays the host).
  await until("availability", () => availability.length > 0);
  if (!availability[0]!.available) {
    const watcher = Bun.spawn(["python3", new URL("fake-sni-watcher.py", import.meta.url).pathname], { stdout: "inherit", stderr: "inherit" });
    await until("a tray host starting", () => availability.at(-1)!.available);
    watcher.kill();
    await until("the tray host stopping", () => !availability.at(-1)!.available);
  }
  const gdbus = async (...args: string[]) => {
    const at = args.indexOf("--method") + 2;
    // "--" keeps negative method arguments such as -1 from parsing as options.
    const argv = [...args.slice(0, at), "--", ...args.slice(at)];
    const child = Bun.spawn(["gdbus", "call", "--session", ...argv], { stdout: "pipe", stderr: "pipe" });
    const [out, err, code] = [await new Response(child.stdout).text(), await new Response(child.stderr).text(), await child.exited];
    if (code !== 0) throw new Error(`gdbus ${args.join(" ")}: ${err}`);
    return out;
  };
  const busName = async () => {
    const names = await gdbus("--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.ListNames");
    return names.match(new RegExp(`'(org\\.kde\\.StatusNotifierItem-${process.pid}-[^']+)'`))?.[1] ?? "";
  };
  let name = "";
  await until("the tray's StatusNotifierItem bus name", async () => (name = await busName()) !== "");
  const title = await gdbus("--dest", name, "--object-path", "/StatusNotifierItem", "--method", "org.freedesktop.DBus.Properties.Get", "org.kde.StatusNotifierItem", "Title");
  assert.match(title, /Tarve smoke/);
  const pixmap = await gdbus("--dest", name, "--object-path", "/StatusNotifierItem", "--method", "org.freedesktop.DBus.Properties.Get", "org.kde.StatusNotifierItem", "IconPixmap");
  assert.match(pixmap, /\(16, 16,/, "the icon is published as pixmaps");
  await gdbus("--dest", name, "--object-path", "/StatusNotifierItem", "--method", "org.kde.StatusNotifierItem.Activate", "0", "0");
  await until("activate", () => seen.includes("click"));
  const layout = await gdbus("--dest", name, "--object-path", "/MenuBar", "--method", "com.canonical.dbusmenu.GetLayout", "0", "-1", "[]");
  const idOf = (label: string) => Number(layout.match(new RegExp(`\\((\\d+), \\{[^}]*'label': <'${label}'>`))?.[1]);
  for (const [label, expected] of [["Open", "menu:open"], ["Mute", "menu:mute"]] as const) {
    const id = idOf(label);
    assert.ok(Number.isInteger(id), `menu layout has ${label}: ${layout}`);
    await gdbus("--dest", name, "--object-path", "/MenuBar", "--method", "com.canonical.dbusmenu.Event", String(id), "clicked", "<0>", "0");
    await until(label, () => seen.includes(expected));
  }
  if (process.env.TARVE_SMOKE_NOTIFY === "1") {
    // Needs a notification server; CI starts scripts/fake-notification-server.py.
    app.notify({ title: "Tarve smoke", body: "notification", onClick: () => seen.push("notificationClick") });
    await until("notification click", () => seen.includes("notificationClick"));
  }
  tray.update({ tooltip: "Tarve smoke 2" });
  const title2 = () => gdbus("--dest", name, "--object-path", "/StatusNotifierItem", "--method", "org.freedesktop.DBus.Properties.Get", "org.kde.StatusNotifierItem", "Title");
  await until("the updated title", async () => /Tarve smoke 2/.test(await title2()));
  trayGone = async () => (await busName()) === "";
}

app.hide();
app.show();
app.minimize();
tray.remove();
await until("the icon removed", trayGone);
app.close();
await app.closed;
assert.deepEqual(errors, []);
assert.ok(availability.length > 0, "the tray reported whether it can be seen");
console.log(`tray smoke OK (${process.platform}): ${seen.join(", ")}; availability ${JSON.stringify(availability)}`);
