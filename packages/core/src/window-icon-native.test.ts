// Window icons through the real native library (CPU renderer, hidden windows), in a child process:
// one native app per process.
import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "./bridge/runtime";

const root = resolve(import.meta.dirname, "../../..");
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();

const entry = (core: string) => `import { createApp, Text, Window } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
import { encodePng } from "${core}/png.ts";
import { openPluginLibrary } from "${core}/plugins/ffi.ts";
const user32 = openPluginLibrary("user32.dll", {
  SendMessageW: { args: ["ptr", "u32", "u64", "i64"], returns: "i64" },
  GetIconInfo: { args: ["ptr", "buffer"], returns: "i32" },
  GetDpiForWindow: { args: ["ptr"], returns: "u32" },
  GetSystemMetricsForDpi: { args: ["i32", "u32"], returns: "i32" },
  GetWindowRect: { args: ["ptr", "buffer"], returns: "i32" },
});
const sendRect = openPluginLibrary("user32.dll", { SendMessageW: { args: ["ptr", "u32", "u64", "buffer"], returns: "i64" } }).symbols.SendMessageW;
const gdi32 = openPluginLibrary("gdi32.dll", {
  GetObjectW: { args: ["ptr", "i32", "buffer"], returns: "i32" },
  DeleteObject: { args: ["ptr"], returns: "i32" },
});
const WM_GETICON = 0x7f, ICON_SMALL = 0, ICON_BIG = 1, SM_CXICON = 11, SM_CXSMICON = 49, WM_DPICHANGED = 0x2e0;
// 300 px squares, larger than either icon size at any common DPI.
const icon = (red: number) => "data:image/png;base64," + Buffer.from(encodePng(new Uint8Array(300 * 300 * 4).map((_, at) => at % 4 === 0 ? red : 255), 300, 300)).toString("base64");
const handle = (window: bigint, which: number) => BigInt(user32.symbols.SendMessageW(window, WM_GETICON, which, 0));
/** The width and height of the window's ICON_SMALL or ICON_BIG, from its colour bitmap. */
const size = (window: bigint, which: number) => {
  const info = new Uint8Array(32);
  if (!user32.symbols.GetIconInfo(handle(window, which), info)) return null;
  const view = new DataView(info.buffer);
  const mask = view.getBigUint64(16, true), colour = view.getBigUint64(24, true);
  const bitmap = new Uint8Array(32);
  gdi32.symbols.GetObjectW(colour, bitmap.length, bitmap);
  gdi32.symbols.DeleteObject(mask);
  gdi32.symbols.DeleteObject(colour);
  const read = new DataView(bitmap.buffer);
  return [read.getInt32(4, true), read.getInt32(8, true)];
};
const icons = (window: bigint, dpi: number) => ({
  small: size(window, ICON_SMALL),
  big: size(window, ICON_BIG),
  metrics: [user32.symbols.GetSystemMetricsForDpi(SM_CXSMICON, dpi), user32.symbols.GetSystemMetricsForDpi(SM_CXICON, dpi)],
});
const view = () => jsx(Window, { width: 200, height: 100, visible: false, children: jsx(Text, { children: "icon" }) });
const app = createApp(view, { headless: true, renderer: "cpu", icon: icon(200) });
await app.ready;
const main = BigInt(app.nativeHandle()!);
const dpi = user32.symbols.GetDpiForWindow(main);
const result: Record<string, unknown> = { created: icons(main, dpi) };
const first = handle(main, ICON_BIG);
app.setIcon(icon(20));
// Answered after the icon command before it.
await app.layoutAsync([]);
result.changed = { ...icons(main, dpi), replaced: handle(main, ICON_BIG) !== first };
const tool = app.openWindow(view, { id: "tool", icon: icon(120) });
await tool.ready;
const toolWindow = BigInt(tool.nativeHandle()!);
result.opened = icons(toolWindow, user32.symbols.GetDpiForWindow(toolWindow));
// What Windows sends a window moved to a monitor at another DPI: the new DPI and a suggested rectangle.
const next = dpi + 48;
const rect = new Uint8Array(16);
user32.symbols.GetWindowRect(main, rect);
sendRect(main, WM_DPICHANGED, next | next << 16, rect);
result.rescaled = icons(main, next);
console.log("RESULT " + JSON.stringify(result));
app.close();
await app.closed;
process.exit(0);
`;

test.skipIf(process.platform !== "win32" || !hasNative)("window icons take the system's icon sizes at the window's DPI, as it opens, as the icon changes and as the DPI does", async () => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "window-icon-native-"));
  try {
    const file = join(directory, "window-icon-native.ts");
    writeFileSync(file, entry(resolve(import.meta.dirname).replaceAll("\\", "/")));
    const child = Bun.spawn([process.execPath, file], { cwd: root, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => child.kill(), 30_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    type Icons = { small: number[] | null; big: number[] | null; metrics: [number, number] };
    const result = JSON.parse(line!.slice(7)) as Record<"created" | "changed" | "opened" | "rescaled", Icons> & { changed: { replaced: boolean } };
    const sizes = ({ small, big }: Icons) => ({ small, big });
    const system = ({ metrics: [small, big] }: Icons) => ({ small: [small, small], big: [big, big] });
    const steps = ["created", "changed", "opened", "rescaled"] as const;
    expect(Object.fromEntries(steps.map(step => [step, sizes(result[step])])))
      .toEqual(Object.fromEntries(steps.map(step => [step, system(result[step])])));
    expect(result.changed.replaced).toBe(true);
    expect(result.rescaled.metrics).not.toEqual(result.created.metrics);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 40_000);
