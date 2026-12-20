// DataGrid's columns under real input (Windows; it moves the pointer and types, which only reach
// the foreground window, so verify runs it only with TARVE_BACKGROUND=0): SendInput drags a
// column's header edge to resize it and double-clicks it to fit its text, drags a header onto
// another to move its column, presses Ctrl+Right and Shift+Right on a header, double-clicks, F2s
// and types into cells to edit them (Enter and Tab commit, Escape cancels, a value validate
// refuses stays in the editor), and scrolls sideways under a frozen column, which stays put.
import { CanvasRenderingContext2D, DataGrid, Window, createApp, type DataGridColumn } from "@tarve/core";
import type { NativeEvent } from "@tarve/protocol";
import { strict as assert } from "node:assert";

if (process.platform !== "win32") {
  console.log(`data grid smoke: nothing to run on ${process.platform} (SendInput)`);
  process.exit(0);
}

type Person = { id: number; name: string; city: string; age: number; note: string };
const LONG_CITY = "Llanfairpwllgwyngyllgogerychwyrndrobwll";
const rows: Person[] = Array.from({ length: 200 }, (_, index) => ({
  id: index + 1, name: `Person ${index + 1}`, city: index === 1 ? LONG_CITY : "Rio", age: 20 + index % 50, note: `Note ${index + 1}`,
}));
const all: Record<string, DataGridColumn<Person>> = {
  name: { key: "name", header: "Name", width: 120, frozen: "start" },
  city: { key: "city", header: "City", width: 140, resizable: true, reorderable: true },
  age: { key: "age", header: "Age", width: 90, reorderable: true, editable: true, editValue: row => String(row.age),
    validate: value => /^\d+$/.test(String(value)) ? undefined : "Age must be a whole number" },
  note: { key: "note", header: "Note", width: 320 },
  id: { key: "id", header: "Id", width: 60, frozen: "end" },
};
let order = ["name", "city", "age", "note", "id"];
const widths: Record<string, number> = {};
let offset = 0;
type Seen = NativeEvent | { type: "resize"; column: string; width: number } | { type: "reorder"; order: string[] } | { type: "commit"; key: unknown; column: string; value: unknown };
const seen: Seen[] = [];
const waiters: { done: () => boolean }[] = [];
const record = (entry: Seen) => {
  seen.push(entry);
  for (const waiter of [...waiters]) if (waiter.done()) waiters.splice(waiters.indexOf(waiter), 1);
};
/** Resolves once `found` finds what it looks for among what happened from now on; fails after `timeout` ms. */
function after<T>(label: string, found: (entry: Seen) => T | undefined, timeout = 5000): Promise<T> {
  const from = seen.length;
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${label}: timed out; saw ${JSON.stringify(seen.slice(from))}`)), timeout);
    const done = () => {
      for (const entry of seen.slice(from)) {
        const value = found(entry);
        if (value !== undefined) {
          clearTimeout(timer);
          resolve(value);
          return true;
        }
      }
      return false;
    };
    waiters.push({ done });
  });
}
const focusOf = (id: string) => (entry: Seen) => entry.type === "focus" && (entry as { id: string }).id === id ? true : undefined;

const app = createApp(() => (
  <Window title="data grid smoke" width={560} height={360} level="alwaysOnTop" position="top-left">
    <DataGrid id="g" rows={rows} rowKey={row => row.id} height={320} rowHeight={32} offset={offset} onScroll={next => { offset = next; }}
      selectionMode="single" selectedKeys={[]}
      onColumnResize={(column, width) => { widths[column] = width; record({ type: "resize", column, width }); }}
      onColumnReorder={next => { order = next; record({ type: "reorder", order: next }); }}
      onCommit={({ row, key, column, value }) => {
        if (column === "age") row.age = Number(value);
        record({ type: "commit", key, column, value });
      }}
      columns={order.map(key => widths[key] === undefined ? all[key]! : { ...all[key]!, width: widths[key] })} />
  </Window>
), { debug: true, onError: event => { console.error(event.error); process.exit(1); } });
const errors: string[] = [];
app.onEvent(event => {
  if (event.type === "error") errors.push(event.message);
  record(event);
});
await app.ready;

const { dlopen, FFIType } = await import("bun:ffi");
const user32 = dlopen("user32.dll", {
  FindWindowExW: { args: [FFIType.ptr, FFIType.ptr, FFIType.ptr, FFIType.ptr], returns: FFIType.ptr },
  GetWindowThreadProcessId: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.u32 },
  GetForegroundWindow: { args: [], returns: FFIType.ptr },
  GetDpiForWindow: { args: [FFIType.ptr], returns: FFIType.u32 },
  ClientToScreen: { args: [FFIType.ptr, FFIType.ptr], returns: FFIType.i32 },
  GetSystemMetrics: { args: [FFIType.i32], returns: FFIType.i32 },
  SendInput: { args: [FFIType.u32, FFIType.ptr, FFIType.i32], returns: FFIType.u32 },
});
const u = user32.symbols;
const wide = (text: string) => Buffer.from(text + "\0", "utf16le");
const main = (() => {
  const pid = new Uint32Array(1);
  for (let at = u.FindWindowExW(null, null, null, wide("data grid smoke")); at; at = u.FindWindowExW(null, at, null, wide("data grid smoke"))) {
    u.GetWindowThreadProcessId(at, pid);
    if (pid[0] === process.pid) return at;
  }
  return null;
})();
assert.ok(main, "the window");

// SendInput's INPUT on x64: type, then the MOUSEINPUT or KEYBDINPUT union at offset 8; 40 bytes.
const INPUT = 40;
const mouse = (flags: number, data = 0) => {
  const input = Buffer.alloc(INPUT);
  input.writeUInt32LE(0, 0);
  input.writeInt32LE(data, 16);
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
const send = (...inputs: Buffer[]) => {
  assert.equal(u.GetForegroundWindow(), main, "the window has the foreground");
  assert.equal(u.SendInput(inputs.length, Buffer.concat(inputs), INPUT), inputs.length, "SendInput");
};
const press = (vk: number, ...held: number[]) => send(...held.map(vk => key(vk)), key(vk), key(vk, true), ...held.reverse().map(vk => key(vk, true)));
const [MOVE, LEFT_DOWN, LEFT_UP, HWHEEL] = [0x1, 0x2, 0x4, 0x1000];
const [SHIFT, CONTROL, RIGHT, F2, ENTER, ESCAPE, TAB, A, X, FOUR, TWO, SEVEN] = [0x10, 0x11, 0x27, 0x71, 0x0d, 0x1b, 0x09, 0x41, 0x58, 0x34, 0x32, 0x37];

/**
 * Moves the pointer to the client point `x`, `y` (logical px) through SendInput, so the move is
 * queued in order with the presses around it (SetCursorPos would move it before they land).
 */
const pointer = (x: number, y: number) => {
  const scale = u.GetDpiForWindow(main) / 96;
  const point = new Int32Array([Math.round(x * scale), Math.round(y * scale)]);
  assert.ok(u.ClientToScreen(main, point));
  const [left, top, width, height] = [76, 77, 78, 79].map(index => u.GetSystemMetrics(index)) as [number, number, number, number];
  // MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_ABSOLUTE: dx and dy over 0..65535 of the virtual screen.
  const input = mouse(MOVE | 0x4000 | 0x8000);
  input.writeInt32LE(Math.round(((point[0]! - left) * 65535) / (width - 1)), 8);
  input.writeInt32LE(Math.round(((point[1]! - top) * 65535) / (height - 1)), 12);
  send(input);
};
const box = async (id: string) => {
  const node = (await app.inspect()).nodes.find(node => node.id === id);
  assert.ok(node, id);
  return node;
};
const center = async (id: string) => {
  const node = await box(id);
  return { x: node.x + node.width / 2, y: node.y + node.height / 2 };
};
/**
 * Presses at `from` once the pointer is on `id`, moves to `to` in steps once the press focused
 * `focused`, and releases there; the first step drags `id`. A press takes the pointer where the OS
 * has it when the window reads it, so the moves wait for it to land.
 */
const drag = async (id: string, from: { x: number; y: number }, to: { x: number; y: number }, focused: string) => {
  const on = after(`the pointer on ${id}`, entry => entry.type === "hover" && (entry as { id: string; entered: boolean }).id === id && (entry as { entered: boolean }).entered ? true : undefined);
  pointer(from.x, from.y);
  await on;
  const pressed = after(`the press on ${id}`, focusOf(focused));
  send(mouse(LEFT_DOWN));
  await pressed;
  const started = after(`a drag from ${id}`, entry => entry.type === "dragStart" ? (entry as { id: string }).id : undefined);
  const step = (at: number) => pointer(from.x + (to.x - from.x) * at / 6, from.y + (to.y - from.y) * at / 6);
  step(1);
  assert.equal(await started, id, "the first move drags what was pressed");
  for (let at = 2; at <= 6; at++) step(at);
  send(mouse(LEFT_UP));
};
/** The node once a frame shows it as `wanted`, looked at again after each frame. */
const shown = async (id: string, wanted: (node: Awaited<ReturnType<typeof box>>) => boolean) => {
  for (;;) {
    const painted = after(`a frame showing ${id}`, entry => entry.type === "frame" ? true : undefined);
    const node = await box(id);
    if (wanted(node)) {
      painted.catch(() => {});
      return node;
    }
    await painted;
  }
};
const doubleClick = async (id: string) => {
  const at = await center(id);
  pointer(at.x, at.y);
  send(mouse(LEFT_DOWN), mouse(LEFT_UP), mouse(LEFT_DOWN), mouse(LEFT_UP));
};

if (u.GetForegroundWindow() !== main) {
  const active = after("the window active", entry => entry.type === "windowFocus" && (entry as { focused: boolean }).focused ? true : undefined);
  app.activate();
  await active;
}
const steps: string[] = [];

// The City header's end edge dragged 50 px wider: it follows the pointer from where it was taken.
{
  const edge = await center("g-resize-city");
  const last = after("the drag resize", entry => entry.type === "resize" && entry.width >= 188 ? entry.width : undefined);
  await drag("g-resize-city", edge, { x: edge.x + 50, y: edge.y }, "g-head-city");
  const width = await last;
  assert.ok(width <= 192, `City dragged to ${width} px, not about 190`);
  steps.push(`drag resize ${width}`);
}

// A double click on the edge fits the widest text of the header and the rows in view.
{
  const context = new CanvasRenderingContext2D(1, 1);
  context.font = "13px system-ui";
  const fitted = Math.ceil(context.measureText(LONG_CITY).width) + 20;
  const fit = after("the fit", entry => entry.type === "resize" && entry.column === "city" && entry.width === fitted ? true : undefined);
  await doubleClick("g-resize-city");
  await fit;
  steps.push(`fit ${fitted}`);
}

// The Age header dragged onto City's moves Age before City.
{
  const moved = after("the drag reorder", entry => entry.type === "reorder" ? entry.order : undefined);
  await drag("g-head-age", await center("g-head-age"), await center("g-head-city"), "g-head-age");
  assert.deepEqual(await moved, ["name", "age", "city", "note", "id"]);
  steps.push("drag reorder");
}

// Ctrl+Right on the City header widens it 10 px; Shift+Right moves it after Note.
{
  const focused = after("the City header's focus", focusOf("g-head-city"));
  app.focus("g-head-city");
  await focused;
  const before = widths.city!;
  const wider = after("Ctrl+Right", entry => entry.type === "resize" ? entry.width : undefined);
  press(RIGHT, CONTROL);
  assert.equal(await wider, before + 10);
  const moved = after("Shift+Right", entry => entry.type === "reorder" ? entry.order : undefined);
  press(RIGHT, SHIFT);
  assert.deepEqual(await moved, ["name", "age", "note", "city", "id"]);
  steps.push("keyboard resize and reorder");
}

// A double click edits a cell; Enter commits and goes down.
{
  const editing = after("the editor from a double click", focusOf("g-editor"));
  await doubleClick("g-cell-3-age");
  await editing;
  const committed = after("Enter's commit", entry => entry.type === "commit" ? entry : undefined);
  const down = after("the cell below", focusOf("g-cell-4-age"));
  press(A, CONTROL);
  press(FOUR);
  press(TWO);
  press(ENTER);
  assert.deepEqual(await committed, { type: "commit", key: 3, column: "age", value: "42" });
  await down;
  steps.push("double click, Enter");
}

// F2 edits; a value validate refuses stays in the editor; Escape cancels back to the cell.
{
  const editing = after("the editor from F2", focusOf("g-editor"));
  press(F2);
  await editing;
  press(A, CONTROL);
  press(X);
  press(ENTER);
  const back = after("the cell after Escape", focusOf("g-cell-4-age"));
  press(ESCAPE);
  await back;
  assert.equal(seen.filter(entry => entry.type === "commit").length, 1, "the refused value was not committed");
  steps.push("F2, refused, Escape");
}

// Typing on a cell edits it with what was typed; Tab commits and goes to the next cell.
{
  const editing = after("the editor from typing", focusOf("g-editor"));
  press(SEVEN);
  await editing;
  const committed = after("Tab's commit", entry => entry.type === "commit" ? entry : undefined);
  const next = after("the next cell", focusOf("g-cell-4-note"));
  press(TAB);
  assert.deepEqual(await committed, { type: "commit", key: 4, column: "age", value: "7" });
  await next;
  steps.push("typing, Tab");
}

// Scrolled sideways, the frozen Name column stays at the grid's left while Age goes under it.
{
  const [name, age] = [await box("g-head-name"), await box("g-head-age")];
  const at = await center("g-cell-5-note");
  pointer(at.x, at.y);
  send(mouse(HWHEEL, 240));
  // Sideways the rows are all there: native moves them without asking the app.
  await shown("g-head-age", node => node.x < age.x);
  const [nameNow, idNow] = [await box("g-head-name"), await box("g-head-id")];
  assert.equal(nameNow.x, name.x, "the frozen column stays");
  const grid = await box("g");
  assert.ok(idNow.x + idNow.width <= grid.x + grid.width, "the end column stays in view");
  steps.push("frozen while scrolled sideways");
}

app.close();
await app.closed;
assert.deepEqual(errors, []);
console.log(`data grid smoke OK: ${steps.join(", ")}`);
process.exit(0);