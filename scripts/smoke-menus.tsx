// Native menus end to end: two tray icons (a click on each reaches its own handlers with the screen
// point, a right click opens the icon's menu), the native popup menu (`app.popupMenu`), and the Edit
// role in a tray menu, a popup menu and the native menu bar acting on the focused field.
// Windows: posts the shell's callback messages to the tray window and keys straight to the popup
// menu window (class #32768), whose items it reads back (MN_GETHMENU): no foreground or real input
// needed. Linux (under `dbus-run-session`; the items go on the bus with or without a tray host):
// calls the StatusNotifierItem and dbusmenu methods as a panel does, and drives the popup menu the
// window draws with the window's own input.
import { Input, Window, createApp, type TrayPointerEvent } from "@tarve/core";
import { strict as assert } from "node:assert";

const errors: string[] = [];
const seen: string[] = [];
const changes: string[] = [];
const clicks: TrayPointerEvent[] = [];
let value = "hello world";
const app = createApp(() => (
  <Window title="menus smoke" width={420} height={240}>
    <Input id="field" value={value} onChange={(next: string) => { value = next; changes.push(next); }} />
  </Window>
), { debug: true, onError: event => errors.push(event.error.message) });
app.onEvent(event => {
  if (event.type === "error") errors.push(event.message);
  if (event.type === "tray" || event.type === "trayMenu") seen.push(`${event.type}:${"action" in event ? event.action : event.id}:${event.tray ?? "tray"}`);
});
await app.ready;

async function until(label: string, predicate: () => boolean | Promise<boolean>, timeout = 5000): Promise<void> {
  const end = Date.now() + timeout;
  while (!(await predicate())) {
    if (errors.length) throw new Error(`${label}: ${errors.join(" | ")}`);
    if (Date.now() > end) throw new Error(`${label}: timed out; seen ${JSON.stringify(seen)}, changes ${JSON.stringify(changes)}`);
    await Bun.sleep(20);
  }
}

const icon = new URL("./assets/tray-icon.png", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");
const main = app.tray({
  icon, tooltip: "Tarve menus smoke",
  onRightClick: event => seen.push(`right:${event.tray}`),
  onMenu: id => seen.push(`menu:${id}`),
  menu: [
    { id: "open", label: "&Open", accelerator: "Ctrl+O" },
    { type: "separator" },
    { type: "radio", id: "small", label: "Small", group: "size" },
    { type: "radio", id: "large", label: "Large", group: "size", checked: true },
    { id: "off", label: "Off", disabled: true },
    { role: "edit" },
  ],
});
const second = app.tray({ id: "second", icon, tooltip: "Tarve menus smoke 2", onClickAt: event => clicks.push(event) });
const field = app.textField("field");
const popupItems = [
  { id: "copy", label: "Copy", accelerator: "Ctrl+C", onSelect: () => seen.push("popup-select:copy") },
  { type: "separator" as const },
  { id: "more", label: "More", items: [{ id: "a", label: "A" }, { type: "radio" as const, id: "b", label: "B", group: "g", checked: true, onSelect: () => seen.push("popup-select:b") }] },
  { role: "selectAll" as const },
];
/** The field holds the selection `start`–`end`. */
const selected = (start: number, end: number) => () => {
  const selection = field.selection();
  return selection?.start === start && selection.end === end;
};
/** The icons are gone from the shell or the bus (set below where that can be seen). */
let trayGone = async () => true;

if (process.platform === "win32") {
  const { dlopen, FFIType } = await import("bun:ffi");
  const user32 = dlopen("user32.dll", {
    FindWindowExW: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.ptr], returns: FFIType.ptr },
    GetWindowThreadProcessId: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.u32 },
    PostMessageW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.i64], returns: FFIType.i32 },
    SendMessageW: { args: [FFIType.ptr, FFIType.u32, FFIType.u64, FFIType.i64], returns: FFIType.ptr },
    GetMenu: { args: [FFIType.ptr], returns: FFIType.ptr },
    GetSubMenu: { args: [FFIType.ptr, FFIType.i32], returns: FFIType.ptr },
    GetMenuItemCount: { args: [FFIType.ptr], returns: FFIType.i32 },
    GetMenuItemID: { args: [FFIType.ptr, FFIType.i32], returns: FFIType.u32 },
    GetMenuState: { args: [FFIType.ptr, FFIType.u32, FFIType.u32], returns: FFIType.u32 },
    GetMenuStringW: { args: [FFIType.ptr, FFIType.u32, FFIType.ptr, FFIType.i32, FFIType.u32], returns: FFIType.i32 },
    GetWindowRect: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.i32 },
  });
  const u = user32.symbols;
  const wide = (text: string) => Buffer.from(text + "\0", "utf16le");
  type Handle = ReturnType<typeof u.FindWindowExW>;
  // This process's own window of `className` (`title`): other apps have menus and tray windows too.
  const ownWindow = (className: string | null, title: string | null): Handle => {
    const pid = new Uint32Array(1);
    const cls = className === null ? null : wide(className), name = title === null ? null : wide(title);
    for (let at = u.FindWindowExW(null, null, cls, name); at; at = u.FindWindowExW(null, at, cls, name)) {
      u.GetWindowThreadProcessId(at, pid);
      if (pid[0] === process.pid) return at;
    }
    return null;
  };
  const BY_POSITION = 0x400;
  const text = (menu: Handle, index: number) => {
    const buffer = Buffer.alloc(512);
    const length = u.GetMenuStringW(menu, index, buffer, 256, BY_POSITION);
    return buffer.toString("utf16le", 0, length * 2);
  };
  /** Each item of `menu`: its text and state (`C` checked, `R` radio, `D` disabled, `>` submenu, `-` separator). */
  const shape = (menu: Handle) => Array.from({ length: u.GetMenuItemCount(menu) }, (_, index) => {
    const raw = u.GetMenuState(menu, index, BY_POSITION);
    // A submenu's item count is the high byte; its flags the low one.
    const state = raw & 0x10 ? raw & 0xff : raw;
    if (state & 0x800) return "-";
    const flags = (state & 0x10 ? ">" : "") + (state & 0x8 ? "C" : "") + (state & 0x200 ? "R" : "") + (state & 0x3 ? "D" : "");
    return flags ? `${text(menu, index)} ${flags}` : text(menu, index);
  });
  let popup: Handle = null;
  const openMenu = async (label: string) => {
    await until(label, () => (popup = ownWindow("#32768", null)) !== null);
    // MN_GETHMENU: the menu the window shows.
    return u.SendMessageW(popup, 0x01e1, 0, 0);
  };
  const keys = (...vks: number[]) => { for (const vk of vks) assert.ok(u.PostMessageW(popup, 0x0100, vk, 0)); };
  const menuClosed = () => until("the menu closing", () => ownWindow("#32768", null) === null);
  const [DOWN, UP, RIGHT, ENTER, ESCAPE] = [0x28, 0x26, 0x27, 0x0d, 0x1b];

  let tray: Handle = null;
  await until("tray window", () => (tray = ownWindow("TarveTrayWindow", null)) !== null);
  const CALLBACK = 0x8000 + 0x7a1;
  // As the shell sends them with NOTIFYICON_VERSION_4: lParam the message and, in its high word,
  // the icon's uID (1 for the first icon shown, 2 for the second); wParam the screen point.
  const post = (uid: number, message: number, [x, y] = [120, 90]) => assert.ok(u.PostMessageW(tray, CALLBACK, (y << 16) | x, (uid << 16) | message));
  const [CLICK, CONTEXT_MENU] = [0x0202, 0x007b];
  post(2, CLICK, [130, 70]);
  await until("a click on the second icon", () => clicks.length === 1);
  assert.deepEqual(clicks[0], { tray: "second", x: 130, y: 70 }, "the click has the point the shell gave");
  const rect = await second.rect();
  assert.equal(rect.supported, true);
  assert.ok(rect.rect ? rect.rect.width > 0 && rect.rect.height > 0 : /Shell_NotifyIconGetRect/.test(rect.reason ?? ""), `the icon's rectangle: ${JSON.stringify(rect)}`);

  // Shift+F10 or the Menu key on a focused icon: its menu opens at the point the shell gives
  // (the icon), not at the pointer.
  post(1, CONTEXT_MENU, [200, 160]);
  await openMenu("the menu from the keyboard");
  const box = new Int32Array(4);
  assert.ok(u.GetWindowRect(popup, box));
  assert.ok([box[0], box[2]].some(x => Math.abs(x! - 200) <= 8) && [box[1], box[3]].some(y => Math.abs(y! - 160) <= 8), `the menu at the icon: ${box.join(",")}`);
  keys(ESCAPE);
  await menuClosed();

  post(1, CONTEXT_MENU);
  const trayMenu = await openMenu("the first icon's menu");
  assert.deepEqual(shape(trayMenu), ["&Open\tCtrl+O", "-", "Small R", "Large CR", "Off D", "&Edit >"], "the tray menu shows accelerators, radio items, disabled items and the Edit submenu");
  const edit = u.GetSubMenu(trayMenu, 5);
  assert.equal(shape(edit).length, 9, `the Edit submenu: ${JSON.stringify(shape(edit))}`);
  assert.match(shape(edit)[0]!, /\tCtrl\+Z$/);
  keys(DOWN, DOWN, ENTER);
  await until("the radio item", () => seen.includes("menu:small"));
  await menuClosed();
  assert.ok(seen.indexOf("tray:rightClick:tray") >= 0 && seen.indexOf("tray:rightClick:tray") < seen.indexOf("trayMenu:small:tray"), `right click, then the item: ${JSON.stringify(seen)}`);
  assert.ok(seen.includes("right:tray"), "onRightClick ran for the first icon");

  // Edit > Delete in the tray menu deletes the field's selection.
  field.setSelectionRange(0, 5);
  await until("the field's selection", selected(0, 5));
  post(1, CONTEXT_MENU);
  await openMenu("the tray menu again");
  keys(UP, RIGHT, DOWN, DOWN, DOWN, DOWN, DOWN, ENTER);
  await until("Edit > Delete from the tray", () => changes.includes(" world"));
  await menuClosed();

  // The native popup menu: its items, a submenu's radio item, Escape and an Edit role.
  const chosen = app.popupMenu(popupItems, { x: 20, y: 20 });
  const popupMenu = await openMenu("the popup menu");
  const popupShape = shape(popupMenu);
  assert.deepEqual(popupShape.slice(0, 3), ["Copy\tCtrl+C", "-", "More >"], `popup menu items: ${JSON.stringify(popupShape)}`);
  assert.match(popupShape[3]!, /\tCtrl\+A$/, "the Select All role shows its shortcut");
  assert.deepEqual(shape(u.GetSubMenu(popupMenu, 2)), ["A", "B CR"]);
  keys(DOWN, DOWN, RIGHT, DOWN, ENTER);
  assert.equal(await chosen, "b");
  assert.ok(seen.includes("popup-select:b"), "the chosen item's onSelect ran");
  await menuClosed();
  const dismissed = app.popupMenu(popupItems);
  await openMenu("a popup menu at the pointer");
  await assert.rejects(app.popupMenu(popupItems), /another popup menu is open/, "a second one is refused while it is open");
  keys(ESCAPE);
  assert.equal(await dismissed, null, "Escape dismisses it with nothing chosen");
  await menuClosed();
  field.setSelectionRange(0, 0);
  const selectAll = app.popupMenu([{ role: "selectAll" }], { x: 30, y: 30 });
  await openMenu("the Select All popup");
  keys(DOWN, ENTER);
  assert.equal(await selectAll, null, "an Edit role answers no id");
  await until("Select All from the popup", () => field.selection()?.end === value.length);

  // The native menu bar's Edit role: Edit > Delete deletes the selection Select All made.
  app.menuBar([{ label: "&File", items: [{ id: "new", label: "&New", onSelect: () => seen.push("bar:new") }] }, { role: "edit" }], { native: true });
  const window = ownWindow(null, "menus smoke");
  let bar: Handle = null;
  await until("the menu bar", () => (bar = u.GetMenu(window)) !== null);
  const barEdit = u.GetSubMenu(bar, 1);
  assert.equal(text(bar, 1), "&Edit");
  assert.ok(u.PostMessageW(window, 0x0111, u.GetMenuItemID(barEdit, 6), 0), "WM_COMMAND of Edit > Delete");
  await until("Edit > Delete from the menu bar", () => changes.at(-1) === "");
  assert.ok(u.PostMessageW(window, 0x0111, u.GetMenuItemID(u.GetSubMenu(bar, 0), 0), 0));
  await until("File > New", () => seen.includes("bar:new"));
  trayGone = async () => [await main.rect(), await second.rect()].every(rect => /no tray icon/.test(rect.reason ?? ""));
} else if (process.platform === "linux") {
  const gdbus = async (...args: string[]) => {
    const at = args.indexOf("--method") + 2;
    const argv = [...args.slice(0, at), "--", ...args.slice(at)];
    const child = Bun.spawn(["gdbus", "call", "--session", ...argv], { stdout: "pipe", stderr: "pipe" });
    const [out, err, code] = [await new Response(child.stdout).text(), await new Response(child.stderr).text(), await child.exited];
    if (code !== 0) throw new Error(`gdbus ${args.join(" ")}: ${err}`);
    return out;
  };
  let names: string[] = [];
  await until("two StatusNotifierItems", async () => {
    const list = await gdbus("--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.ListNames");
    names = [...list.matchAll(new RegExp(`'(org\\.kde\\.StatusNotifierItem-${process.pid}-\\d+)'`, "g"))].map(match => match[1]!).sort();
    return names.length === 2;
  });
  const titleOf = async (name: string) => await gdbus("--dest", name, "--object-path", "/StatusNotifierItem", "--method", "org.freedesktop.DBus.Properties.Get", "org.kde.StatusNotifierItem", "Title");
  const [first, other] = (await titleOf(names[0]!)).includes("smoke 2") ? [names[1]!, names[0]!] : [names[0]!, names[1]!];
  await gdbus("--dest", other, "--object-path", "/StatusNotifierItem", "--method", "org.kde.StatusNotifierItem.Activate", "120", "-5");
  await until("a click on the second icon", () => clicks.length === 1);
  assert.deepEqual(clicks[0], { tray: "second", x: 120, y: -5 });
  assert.equal((await second.rect()).supported, false, "StatusNotifierItem hosts keep the icon's place to themselves");
  await gdbus("--dest", first, "--object-path", "/MenuBar", "--method", "com.canonical.dbusmenu.AboutToShow", "0");
  await until("the host opening the menu", () => seen.includes("right:tray"));
  const layout = await gdbus("--dest", first, "--object-path", "/MenuBar", "--method", "com.canonical.dbusmenu.GetLayout", "0", "-1", "[]");
  const idOf = (label: string) => Number(layout.match(new RegExp(`\\((\\d+), \\{[^}]*'label': <'${label}'>`))?.[1]);
  assert.match(layout, /'toggle-type': <'radio'>/, `radio items: ${layout}`);
  assert.match(layout, /'shortcut': <\[\['Control', 'O'\]\]>/, "the accelerator is a dbusmenu shortcut");
  const click = (id: number) => gdbus("--dest", first, "--object-path", "/MenuBar", "--method", "com.canonical.dbusmenu.Event", String(id), "clicked", "<0>", "0");
  await click(idOf("Small"));
  await until("the radio item", () => seen.includes("menu:small"));
  field.setSelectionRange(0, 5);
  await until("the field's selection", selected(0, 5));
  await click(idOf("Delete"));
  await until("Edit > Delete from the tray", () => changes.includes(" world"));

  // The popup menu the window draws: the pointer chooses in a submenu, Escape dismisses, the keyboard runs an Edit role.
  const chosen = app.popupMenu(popupItems, { x: 20, y: 20 });
  const levels = async () => (await app.inspect()).popupMenu?.levels ?? [];
  await until("the popup menu", async () => (await levels()).length === 1);
  const centre = async (level: number, index: number) => {
    const item = (await levels())[level]!.items[index]!;
    return { x: item.x + item.width / 2, y: item.y + item.height / 2 };
  };
  app.debug({ type: "input", action: "move", ...(await centre(0, 2)) });
  await until("the submenu", async () => (await levels()).length === 2);
  const b = await centre(1, 1);
  app.debug({ type: "input", action: "move", ...b });
  app.debug({ type: "input", action: "down", ...b } as never);
  app.debug({ type: "input", action: "up", ...b } as never);
  assert.equal(await chosen, "b");
  const dismissed = app.popupMenu(popupItems);
  await until("a popup menu at the pointer", async () => (await levels()).length === 1);
  await assert.rejects(app.popupMenu(popupItems), /another popup menu is open/, "a second one is refused while it is open");
  app.debug({ type: "input", action: "key", text: "Escape" });
  assert.equal(await dismissed, null);
  field.setSelectionRange(0, 0);
  const selectAll = app.popupMenu([{ role: "selectAll" }], { x: 30, y: 30 });
  await until("the Select All popup", async () => (await levels()).length === 1);
  app.debug({ type: "input", action: "key", text: "ArrowDown" });
  app.debug({ type: "input", action: "key", text: "Enter" });
  assert.equal(await selectAll, null);
  await until("Select All from the popup", () => field.selection()?.end === value.length);

  // Drawn in the window, a popup menu cannot wait unseen: hiding the window closes it, and one
  // asked for while it is hidden is refused.
  const hidden = app.popupMenu(popupItems, { x: 20, y: 20 });
  await until("a popup menu before hiding", async () => (await levels()).length === 1);
  app.hide();
  assert.equal(await hidden, null, "hiding the window closed it with nothing chosen");
  await assert.rejects(app.popupMenu(popupItems), /hidden or minimized/);
  app.show();

  const ours = async () => (await gdbus("--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method", "org.freedesktop.DBus.ListNames")).includes(`StatusNotifierItem-${process.pid}-`);
  trayGone = async () => !(await ours());
} else {
  const answer = await app.popupMenu(popupItems).then(() => "resolved", (error: Error) => error.message);
  assert.match(answer, /not supported/, "where there is no popup menu the call says so");
  assert.equal((await main.rect()).supported, false);
}

main.remove();
second.remove();
await until("the icons removed", trayGone);
app.close();
await app.closed;
assert.deepEqual(errors, []);
console.log(`menus smoke OK (${process.platform}): ${seen.join(", ")}; changes ${JSON.stringify(changes)}`);
process.exit(0);
