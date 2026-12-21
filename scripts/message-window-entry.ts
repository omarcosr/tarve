// Runs under Bun, as a Node.js executable and as a txiki.js executable (smoke-message-window.ts):
// messageWindow delivering posted and sent messages, copied lParam data and folder changes, the
// same answers everywhere, and the process exiting on its own once the window is disposed.
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { messageWindow, type MessageWindowEvent } from "../packages/core/src/message-window";
import { openPluginLibrary } from "../packages/core/src/plugins/ffi";
import { peekWindow, setWindowPeek, windowThumbnail } from "../packages/core/src/window-dwm";

const results: Record<string, unknown> = {};
const until = async (done: () => boolean) => {
  for (let tries = 0; tries < 300 && !done(); tries++) await new Promise(resolve => setTimeout(resolve, 10));
};
const show = (event: MessageWindowEvent) => JSON.parse(JSON.stringify(event, (_, value) => typeof value === "bigint" ? `${value}n` : value instanceof Uint8Array ? [...value] : value));

if (process.platform !== "win32") {
  try {
    messageWindow({ onMessage() {} });
  } catch (error) {
    results["unsupported"] = (error as Error).name;
  }
} else {
  const user32 = openPluginLibrary("user32.dll", {
    PostMessageW: { args: ["ptr", "u32", "u64", "i64"], returns: "i32" },
    SendMessageW: { args: ["ptr", "u32", "u64", "i64"], returns: "i64" },
    FindWindowExW: { args: ["ptr", "ptr", "buffer", "ptr"], returns: "ptr" },
  });
  // SendMessageW again, its lParam a buffer's address.
  const sendText = openPluginLibrary("user32.dll", {
    SendMessageW: { args: ["ptr", "u32", "u64", "buffer"], returns: "i64" },
  }).symbols.SendMessageW;
  const WM_APP = 0x8000, WM_SETTINGCHANGE = 0x1a;
  const folder = mkdtempSync(join(tmpdir(), "tarve-message-window-"));
  const events: MessageWindowEvent[] = [];
  const window = messageWindow({
    messages: [WM_APP + 1, WM_SETTINGCHANGE, "TarveMessageWindowSmoke"],
    replies: { [WM_APP + 2]: 41 },
    folders: [{ path: folder }],
    onMessage(event) { events.push(event); },
  });
  user32.symbols.PostMessageW(window.hwnd, WM_APP + 1, 7, -1);
  user32.symbols.PostMessageW(window.hwnd, window.messageIds.TarveMessageWindowSmoke!, 8, 9);
  await until(() => events.length >= 2);
  results["table reply"] = Number(user32.symbols.SendMessageW(window.hwnd, WM_APP + 2, 0, 0));
  const text = new Uint8Array(new Uint16Array([..."ImmersiveColorSet"].map(char => char.charCodeAt(0)).concat(0)).buffer);
  sendText(window.hwnd, WM_SETTINGCHANGE, 0, text);
  await until(() => events.filter(event => event.type === "message").length >= 3);
  writeFileSync(join(folder, "changed.txt"), "x");
  await until(() => events.some(event => event.type === "folder"));
  // In arrival order; the registered id and the string's address differ per run.
  results["events"] = events.filter(event => event.type === "message").slice(0, 3).map(show).map(event => ({
    ...event,
    window: event.window.className.startsWith("TarveMessageWindow-") ? "top" : event.window.className,
    ...(event.message === WM_APP + 1 || event.message === WM_SETTINGCHANGE ? {} : { message: "registered" }),
    ...(event.message === WM_SETTINGCHANGE ? { lParam: "address" } : {}),
  }));
  results["folder"] = events.filter(event => event.type === "folder").length > 0;
  window.dispose();
  rmSync(folder, { recursive: true, force: true });
  results["disposed"] = window.disposed;
  // A tray-like tree: children found by FindWindowEx, answered natively per window and by
  // (message, wParam) or WM_COPYDATA dwData, their messages delivered naming the window.
  const WM_COPYDATA = 0x4a;
  const wide = (value: string) => new Uint8Array(new Uint16Array([...value].map(char => char.charCodeAt(0)).concat(0)).buffer);
  const find = (parent: bigint, className: string) => BigInt(user32.symbols.FindWindowExW(parent, 0, wide(className), 0) as number | bigint);
  const treeEvents: MessageWindowEvent[] = [];
  const tray = messageWindow({
    className: "TarveSmokeTray",
    messageOnly: true,
    messages: [WM_COPYDATA, WM_APP + 1],
    keyedReplies: [
      { message: WM_COPYDATA, dwData: 1, value: 1 }, { message: WM_APP + 2, wParam: 4, value: 3 },
      { message: WM_COPYDATA, dwData: 3, when: { offset: 4, equals: 2 }, value: 0x200030 },
    ],
    children: [{ className: "TarveSmokeNotify", children: [{ className: "TarveSmokeToolbar", windowName: "Smoke", replies: { [WM_APP + 3]: 9 } }] }],
    onMessage(event) { treeEvents.push(event); },
  });
  const [notify, toolbar] = tray.children;
  tray.setReply(WM_APP + 4, 6, { hwnd: toolbar!.hwnd, wParam: 2 });
  const copy = new Uint8Array(24);
  copy[0] = 1;
  const nim = Number(sendText(tray.hwnd, WM_COPYDATA, 0, copy));
  user32.symbols.PostMessageW(toolbar!.hwnd, WM_APP + 1, 5, 6);
  await until(() => treeEvents.length >= 2);
  results["tree"] = {
    children: tray.children.map(child => [child.className, child.windowName, child.parent === tray.hwnd ? "top" : child.parent === notify!.hwnd ? "notify" : "other"]),
    found: find(tray.hwnd, "TarveSmokeNotify") === notify!.hwnd && find(notify!.hwnd, "TarveSmokeToolbar") === toolbar!.hwnd,
    replies: [
      Number(user32.symbols.SendMessageW(toolbar!.hwnd, WM_APP + 3, 0, 0)),
      Number(user32.symbols.SendMessageW(tray.hwnd, WM_APP + 3, 0, 0)),
      Number(user32.symbols.SendMessageW(tray.hwnd, WM_APP + 2, 4, 0)),
      Number(user32.symbols.SendMessageW(tray.hwnd, WM_APP + 2, 5, 0)),
      Number(user32.symbols.SendMessageW(toolbar!.hwnd, WM_APP + 4, 2, 0)),
      nim,
    ],
    events: treeEvents.map(event => event.type === "message" && [event.window.className, event.message, String(event.wParam), event.copyData ? "address" : String(event.lParam), event.copyData ? String(event.copyData.dwData) : null]),
  };
  // Shell_NotifyIconGetRect's two requests, WM_COPYDATA dwData 3 both, told apart by dwMessage at
  // offset 4 of their data (1: the position, 2: the size), which lpData addresses in native memory.
  const kernel32 = openPluginLibrary("kernel32.dll", {
    LocalAlloc: { args: ["u32", "u64"], returns: "ptr" },
    LocalFree: { args: ["ptr"], returns: "ptr" },
    RtlMoveMemory: { args: ["ptr", "buffer", "u64"] },
  }).symbols;
  tray.setReply(WM_COPYDATA, 0x140010, { dwData: 3, when: { offset: 4, equals: 1 } });
  const memory = BigInt(kernel32.LocalAlloc(0, 8) as number | bigint);
  const getRect = (dwMessage: number) => {
    const data = new Uint8Array(8);
    new DataView(data.buffer).setUint32(0, 0x34753423, true);
    new DataView(data.buffer).setUint32(4, dwMessage, true);
    kernel32.RtlMoveMemory(memory, data, 8);
    const request = new Uint8Array(24);
    const view = new DataView(request.buffer);
    view.setBigUint64(0, 3n, true);
    view.setUint32(8, data.length, true);
    view.setBigUint64(16, memory, true);
    return Number(sendText(tray.hwnd, WM_COPYDATA, 0, request));
  };
  results["getRect"] = [getRect(1), getRect(2), getRect(9)];
  kernel32.LocalFree(memory);
  tray.dispose();
  // Message ranges with the pixels of the icon they carry (IDI_APPLICATION, a shared system icon),
  // a window kept first of its class, and DWM thumbnails and peek attributes between two of them.
  const icons = openPluginLibrary("user32.dll", { LoadIconW: { args: ["ptr", "u64"], returns: "ptr" } }).symbols;
  const iconEvents: MessageWindowEvent[] = [];
  const host = messageWindow({
    className: "TarveSmokeKeptFirst",
    messageRanges: [[WM_APP + 10, WM_APP + 19]],
    icons: [{ message: WM_APP + 11 }],
    keepFirst: 100,
    onMessage(event) { iconEvents.push(event); },
  });
  const other = messageWindow({ onMessage() {} });
  user32.symbols.SendMessageW(host.hwnd, WM_APP + 11, 0, icons.LoadIconW(0, 32512));
  user32.symbols.SendMessageW(host.hwnd, WM_APP + 12, 0, 0);
  await until(() => iconEvents.length >= 2);
  const thumbnail = windowThumbnail(host.hwnd, other.hwnd, { rect: { x: 0, y: 0, width: 160, height: 90 } });
  thumbnail.update({ opacity: 0.5, clientAreaOnly: true });
  setWindowPeek(host.hwnd, { excluded: true, transitions: false });
  peekWindow(null);
  results["icons"] = {
    events: iconEvents.map(event => event.type === "message" && [event.message - WM_APP, event.icon ? event.icon.rgba.length === event.icon.width * event.icon.height * 4 : null]),
    first: find(0n, "TarveSmokeKeptFirst") === host.hwnd,
    thumbnail: typeof thumbnail.sourceSize.width,
  };
  thumbnail.dispose();
  other.dispose();
  host.dispose();
}

writeFileSync(process.argv.at(-1)!, JSON.stringify(results));
