// Showing windows through the real native library (Windows), in child processes: one native app
// per process. Windows open in the background (TARVE_BACKGROUND=1): off every monitor, never
// taking the foreground. What a window shows is read as DWM composes it (PrintWindow).
import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "../bridge/runtime";

const root = resolve(import.meta.dirname, "../../../..");
const core = resolve(import.meta.dirname, "..").replaceAll("\\", "/");
// Unit-test jobs run before `build:native`; these need the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
const run = process.platform === "win32" && hasNative ? test : test.skip;
const RED = 0xff0000, GREEN = 0x00ff00, BLUE = 0x0000ff;

const prelude = `import { dlopen, FFIType } from "bun:ffi";
import { createTestRenderer, darkTheme, Window, type AppHandle } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
const { u64, i32, u32 } = FFIType;
const user32 = dlopen("user32.dll", {
  ShowWindow: { args: [u64, i32], returns: i32 },
  IsIconic: { args: [u64], returns: i32 },
  IsZoomed: { args: [u64], returns: i32 },
  GetWindowLongW: { args: [u64, i32], returns: i32 },
  PrintWindow: { args: [u64, u64, u32], returns: i32 },
  GetDC: { args: [u64], returns: u64 },
  ReleaseDC: { args: [u64, u64], returns: i32 },
}).symbols;
const gdi32 = dlopen("gdi32.dll", {
  CreateCompatibleDC: { args: [u64], returns: u64 },
  CreateCompatibleBitmap: { args: [u64, i32, i32], returns: u64 },
  SelectObject: { args: [u64, u64], returns: u64 },
  GetPixel: { args: [u64, i32, i32], returns: u32 },
  DeleteObject: { args: [u64], returns: i32 },
  DeleteDC: { args: [u64], returns: i32 },
}).symbols;
const SW_HIDE = 0, SW_SHOWNOACTIVATE = 4, SW_SHOWMINNOACTIVE = 7, SW_SHOWNA = 8, GWL_STYLE = -16, WS_VISIBLE = 0x10000000;
const visible = (hwnd: bigint) => (user32.GetWindowLongW(hwnd, GWL_STYLE) & WS_VISIBLE) !== 0;
/** The client area's pixel at 8, 8 (0xRRGGBB) as DWM composes the window (PW_CLIENTONLY | PW_RENDERFULLCONTENT). */
const pixel = (hwnd: bigint): number => {
  const screen = user32.GetDC(0n);
  const dc = gdi32.CreateCompatibleDC(screen);
  const bitmap = gdi32.CreateCompatibleBitmap(screen, 16, 16);
  const old = gdi32.SelectObject(dc, bitmap);
  user32.PrintWindow(hwnd, dc, 3);
  const bgr = gdi32.GetPixel(dc, 8, 8);
  gdi32.SelectObject(dc, old);
  gdi32.DeleteObject(bitmap);
  gdi32.DeleteDC(dc);
  user32.ReleaseDC(0n, screen);
  return ((bgr & 0xff) << 16) | (bgr & 0xff00) | ((bgr >> 16) & 0xff);
};
/** Polls value until done(value) or 5 s pass; the last value. */
const until = async <T>(value: () => T | Promise<T>, done: (value: T) => boolean): Promise<T> => {
  const end = Date.now() + 5000;
  let last = await value();
  while (!done(last) && Date.now() < end) {
    await Bun.sleep(20);
    last = await value();
  }
  return last;
};
const red = () => jsx(Window, { width: 240, height: 160, style: { background: "#ff0000" } });
`;

/** Runs `source` in a Bun child of its own and returns what it prints after "RESULT ". */
async function child<T>(name: string, source: string): Promise<T> {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, `${name}-`));
  try {
    const file = join(directory, `${name}.ts`);
    writeFileSync(file, prelude + source);
    const process_ = Bun.spawn([process.execPath, file], { cwd: root, env: { ...process.env, TARVE_BACKGROUND: "1" }, stdout: "pipe", stderr: "pipe" });
    const timer = setTimeout(() => process_.kill(), 60_000);
    const [output, errors] = await Promise.all([new Response(process_.stdout).text(), new Response(process_.stderr).text(), process_.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    if (!line) throw new Error(`${name} failed: ${errors}`);
    return JSON.parse(line.slice(7)) as T;
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

// Hidden with SW_HIDE by another caller, or with app.hide() (its renderer given back), its view
// changed while hidden, then shown with SW_SHOWNA by another caller: the window shows the new
// view, and app.hide(), minimize() and setMaximized() act on it as on one app.show() showed. GPU
// only: off every monitor, PrintWindow reads the CPU renderer's GDI frame as white even
// as the window opens.
run("a window shown by another caller than app.show paints its content", async () => {
  const result = await child<Record<string, unknown>>("window-show-paint", `let background = "#ff0000";
const renderer = await createTestRenderer(() => jsx(Window, { width: 240, height: 160, style: { background } }), { renderer: "gpu" });
const app = renderer.app;
const hwnd = BigInt(app.nativeHandle()!);
const changes: string[] = [];
app.onWindowChange(({ change }) => { changes.push(change); });
const painted = (color: number) => until(() => pixel(hwnd), shown => shown === color);
const result: Record<string, unknown> = { opened: await painted(${RED}) };
user32.ShowWindow(hwnd, SW_HIDE);
background = "#0000ff";
app.update();
app.flush();
await Bun.sleep(100);
user32.ShowWindow(hwnd, SW_SHOWNA);
result.afterOtherHide = await painted(${BLUE});
app.hide();
result.released = await until(async () => (await renderer.inspect() as { renderer?: string }).renderer, name => name === "");
background = "#00ff00";
app.update();
app.flush();
await Bun.sleep(100);
changes.length = 0;
user32.ShowWindow(hwnd, SW_SHOWNA);
result.afterHide = await painted(${GREEN});
result.toldShown = await until(() => changes.includes("show"), Boolean);
app.hide();
result.hiddenAgain = await until(() => visible(hwnd), shown => !shown) === false;
user32.ShowWindow(hwnd, SW_SHOWNA);
await painted(${GREEN});
const state = () => ({ visible: visible(hwnd), minimized: user32.IsIconic(hwnd) !== 0, maximized: user32.IsZoomed(hwnd) !== 0 });
app.minimize();
result.minimized = await until(state, now => now.minimized);
app.setMaximized(true);
result.maximized = await until(state, now => now.maximized);
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result.opened, "the window as it opened").toBe(RED);
  expect(result.afterOtherHide, "shown after another caller's SW_HIDE").toBe(BLUE);
  expect(result.released, "renderer after app.hide()").toBe("");
  expect(result.afterHide, "shown after app.hide()").toBe(GREEN);
  expect(result.toldShown, "a show windowChange as it was shown").toBe(true);
  expect(result.hiddenAgain, "hidden by app.hide() once shown by another caller").toBe(true);
  expect(result.minimized, "minimized once shown by another caller").toEqual({ visible: true, minimized: true, maximized: false });
  expect(result.maximized, "maximized from minimized").toEqual({ visible: true, minimized: false, maximized: true });
}, 60_000);

// Opened hidden, then shown by another caller: app.hide() hides it and minimize() keeps it
// shown. Hidden by app.hide(), then shown minimized by another caller: it stays minimized and
// app.hide() hides it; restored by another caller, it paints and setMaximized() keeps it shown.
run("a window opened hidden or shown minimized by another caller stays the app's to hide", async () => {
  const result = await child<Record<string, unknown>>("window-show-other", `const renderer = await createTestRenderer(() => jsx(Window, { width: 240, height: 160, visible: false, style: { background: "#ff0000" } }), { renderer: "gpu" });
const app = renderer.app;
const hwnd = BigInt(app.nativeHandle()!);
const changes: string[] = [];
app.onWindowChange(({ change }) => { changes.push(change); });
const state = () => ({ visible: visible(hwnd), minimized: user32.IsIconic(hwnd) !== 0, maximized: user32.IsZoomed(hwnd) !== 0 });
const painted = () => until(() => pixel(hwnd), shown => shown === ${RED});
const result: Record<string, unknown> = {};
user32.ShowWindow(hwnd, SW_SHOWNA);
result.painted = await painted();
app.hide();
result.hidden = await until(state, now => !now.visible);
user32.ShowWindow(hwnd, SW_SHOWNA);
await painted();
app.minimize();
result.minimized = await until(state, now => now.minimized);
user32.ShowWindow(hwnd, SW_SHOWNOACTIVATE);
await painted();
app.hide();
await until(state, now => !now.visible);
changes.length = 0;
user32.ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
result.toldShown = await until(() => changes.includes("show"), Boolean);
result.shownMinimized = state();
app.hide();
result.hiddenMinimized = await until(state, now => !now.visible);
user32.ShowWindow(hwnd, SW_SHOWNOACTIVATE);
result.restored = await painted();
app.setMaximized(true);
result.maximized = await until(state, now => now.maximized);
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result.painted, "painted as another caller showed it").toBe(RED);
  expect(result.hidden, "hidden by app.hide()").toEqual({ visible: false, minimized: false, maximized: false });
  expect(result.minimized, "minimized").toEqual({ visible: true, minimized: true, maximized: false });
  expect(result.toldShown, "a show windowChange as it was shown minimized").toBe(true);
  expect(result.shownMinimized, "shown minimized by another caller").toEqual({ visible: true, minimized: true, maximized: false });
  expect(result.hiddenMinimized, "hidden by app.hide() while minimized").toEqual({ visible: false, minimized: true, maximized: false });
  expect(result.restored, "painted as another caller restored it").toBe(RED);
  expect(result.maximized, "maximized once restored").toEqual({ visible: true, minimized: false, maximized: true });
}, 60_000);

// Every stop of these gradients is clear: what shows is the colour under them, the one the Window
// has without a background, as it opens and after a colour or a theme (native clears the window
// with its root's colour, else with the window's as it opened).
const gradients = `const CLEAR = "bg-gradient-to-b from-transparent to-transparent";
let props: Record<string, unknown> = OPENED;
const renderer = await createTestRenderer(() => jsx(Window, { width: 240, height: 160, ...props }), { renderer: "gpu" });
const app = renderer.app;
const hwnd = BigInt(app.nativeHandle()!);
const result: Record<string, number> = {};
/** What the window shows once it rendered \`next\` (or as it opened): \`want\` as soon as it shows it. */
const shown = async (step: string, want: number, next?: Record<string, unknown>) => {
  if (next) {
    props = next;
    app.update();
  }
  result[step] = await until(() => pixel(hwnd), value => value === want);
};
`;
const FAFAFA = 0xfafafa, DARK = 0x09090b, RED_500 = 0xfb2c36, BLUE_500 = 0x2b7fff;

run("under a gradient a window shows the colour it has without one, after a colour and a theme", async () => {
  const result = await child<Record<string, number>>("window-gradient-change", `${gradients.replace("OPENED", `{ className: "bg-red-500" }`)}
await shown("red", ${RED_500});
await shown("gradient", ${FAFAFA}, { className: CLEAR });
await shown("dark", ${DARK}, { className: CLEAR, theme: darkTheme });
await shown("blue", ${BLUE_500}, { className: "bg-blue-500" });
await shown("light", ${FAFAFA}, { className: CLEAR });
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result).toEqual({ red: RED_500, gradient: FAFAFA, dark: DARK, blue: BLUE_500, light: FAFAFA });
}, 60_000);

run("a gradient written as CSS shows the colour the window has without one", async () => {
  const result = await child<Record<string, number>>("window-gradient-css", `${gradients.replace("OPENED", `{ style: { background: "linear-gradient(#ff000000, #0000ff00)" } }`)}
await shown("style", ${FAFAFA});
await shown("class", ${FAFAFA}, { className: "bg-[linear-gradient(#ff000000,#0000ff00)]" });
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result).toEqual({ style: FAFAFA, class: FAFAFA });
}, 60_000);

// Where the window is clear, PrintWindow reads black.
run("under a gradient a see-through window shows as it does without one", async () => {
  const result = await child<Record<string, number>>("window-gradient-clear", `${gradients.replace("OPENED", `{ backdrop: "transparent", className: CLEAR }`)}
await shown("gradient", 0);
await shown("own", 0, { backdrop: "transparent" });
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result.gradient).toBe(result.own!);
}, 60_000);

// A background window never activates: its `inactive` state shows. A state's colour takes the
// gradient's place, as on a div; maximized, a frameless window's root drops its chrome and still
// paints the gradient (its layers).
run("a state's colour takes the place of a window's gradient, which shows maximized", async () => {
  const result = await child<Record<string, number>>("window-gradient-state", `${gradients.replace("OPENED", `{ frameless: true, className: "bg-gradient-to-b from-blue-500 to-blue-500" }`)}
await shown("gradient", ${BLUE_500});
await shown("inactive", ${RED_500}, { frameless: true, className: "bg-gradient-to-b from-blue-500 to-blue-500 inactive:bg-red-500" });
props = { frameless: true, className: "bg-gradient-to-b from-blue-500 to-blue-500" };
app.update();
app.setMaximized(true);
await shown("maximized", ${BLUE_500});
console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result).toEqual({ gradient: BLUE_500, inactive: RED_500, maximized: BLUE_500 });
}, 60_000);

// Background windows never activate, so what activation does is left to os_window_tests.
run("show({ activate: false }) restores a minimized window, the main one and another", async () => {
  const result = await child<Record<string, unknown>>("window-show-restore", `const renderer = await createTestRenderer(red);
const app = renderer.app;
const other = app.openWindow(red, { id: "other" });
await other.ready;
const iconic = (handle: AppHandle) => user32.IsIconic(BigInt(handle.nativeHandle()!)) !== 0;
const result: Record<string, unknown> = {};
for (const [name, handle] of [["main", app], ["other", other]] as const) {
  handle.minimize();
  result[name + "Minimized"] = await until(() => iconic(handle), Boolean);
  handle.show({ activate: false });
  result[name + "Restored"] = await until(() => iconic(handle), minimized => !minimized) === false;
  // winit's state follows: minimize() minimizes it again.
  handle.minimize();
  result[name + "MinimizedAgain"] = await until(() => iconic(handle), Boolean);
  handle.show({ activate: false });
  await until(() => iconic(handle), minimized => !minimized);
}
console.log("RESULT " + JSON.stringify(result));
other.close();
renderer.close();
await app.closed;
process.exit(0);
`);
  expect(result).toEqual({
    mainMinimized: true,
    mainRestored: true,
    mainMinimizedAgain: true,
    otherMinimized: true,
    otherRestored: true,
    otherMinimizedAgain: true,
  });
}, 60_000);
