// DataGrid's column features through the real native library (CPU renderer, hidden window), in a
// child process (one native app per process) at a system text size of 1.5: native's type-ahead,
// hit testing, layout and focus, and the keys it gives a grid's cells, a Calendar's days among them.
import { expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { nativePath } from "./bridge/runtime";

const root = resolve(import.meta.dirname, "../../..");
// Unit-test jobs run before `build:native`; this test needs the built library.
const hasNative = (() => { try { return existsSync(nativePath()); } catch { return false; } })();
/** An app file on its own; on macOS through tarve run, which gives its window the main thread (src/main-thread.ts). */
const appCommand = (file: string) => process.platform === "darwin" ? [process.execPath, resolve(import.meta.dirname, "../cli.ts"), "run", file] : [process.execPath, file];

const entry = (core: string) => `import { Calendar, Column, DataGrid, Text, VirtualList, Window, createTestRenderer, viewport } from "${core}/index.ts";
import { jsx } from "${core}/jsx-runtime.ts";
type Person = { id: number; name: string; city: string; age: number; note: string };
const LONG_CITY = "Llanfairpwllgwyngyll";
let rows: Person[] = Array.from({ length: 80 }, (_, i) => ({ id: i + 1, name: "Person " + (i + 1), city: i === 1 ? LONG_CITY : "Rio", age: 20 + i, note: "Note " + (i + 1) }));
const widths: Record<string, number> = {};
let offset = 0, listOffset = 0;
const seen: any[] = [];
const waiters = new Set<() => boolean>();
const record = (entry: any) => { seen.push(entry); for (const done of [...waiters]) if (done()) waiters.delete(done); };
const renderer = await createTestRenderer(() => jsx(Window, { width: 460, height: 1100, children: jsx(Column, { style: { gap: 8 }, children: [
  jsx(DataGrid, { id: "g", rows, rowKey: (row: Person) => row.id, height: 280, rowHeight: 30, offset,
    onScroll: (next: number) => { offset = next; },
    onColumnResize: (column: string, width: number) => { widths[column] = width; record({ type: "resize", column, width }); },
    onCommit: ({ key, column, value }: any) => record({ type: "commit", commit: [key, column, value] }),
    columns: [
      { key: "name", header: "Name", width: 100, frozen: "start" },
      { key: "city", header: "City", width: widths.city ?? 90, resizable: true, reorderable: true },
      { key: "age", header: "Age", width: 70, reorderable: true, editable: true, editValue: (row: Person) => String(row.age),
        validate: (value: unknown) => /^\\d+$/.test(String(value)) ? undefined : "Age must be a whole number" },
      { key: "note", header: "Note", width: 260 },
      { key: "id", header: "Id", width: 50, frozen: "end" },
    ] }),
  jsx(DataGrid, { id: "r", rows: rows.slice(0, 3), rowKey: (row: Person) => row.id, height: 120, rowHeight: 30,
    columns: [{ key: "name", header: "Name", reorderable: true }, { key: "city", header: "City", reorderable: true }] }),
  jsx(DataGrid, { id: "e", rows: [], rowKey: (row: Person) => row.id, height: 100, columns: [
    { key: "name", header: "Name", width: 100, frozen: "start" },
    { key: "city", header: "City", width: 140, resizable: true },
    { key: "note", header: "Note", width: 260 },
    { key: "id", header: "Id", width: 60, frozen: "end" },
  ] }),
  jsx(VirtualList, { id: "v", items: Array.from({ length: 50 }, (_, i) => i), itemHeight: 20, height: 100, offset: listOffset, contentWidth: 600, keepMounted: 0,
    onScroll: (next: number) => { listOffset = next; }, renderItem: (i: number) => jsx(Text, { id: "v-" + i, children: "Item " + i }) }),
  jsx(Text, { id: "measure", size: 13, style: { alignSelf: "flex-start" }, children: LONG_CITY }),
  jsx(Calendar, { id: "c", month: "2026-03", value: "2026-03-18" }),
] }) }), { headless: true, renderer: "cpu" });
const app = renderer.app;
app.onEvent(record);
/** What found finds among what happens from now on; fails after 5 s. */
function after(label: string, found: (entry: any) => unknown): Promise<any> {
  const from = seen.length;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(label + ": timed out; saw " + JSON.stringify(seen.slice(from).filter(entry => entry.type !== "frame").slice(-12)))), 5000);
    waiters.add(() => {
      for (const entry of seen.slice(from)) {
        const value = found(entry);
        if (value !== undefined) { clearTimeout(timer); resolve(value); return true; }
      }
      return false;
    });
  });
}
const focusOf = (id: string) => (entry: any) => entry.type === "focus" && entry.id === id ? true : undefined;
const nextFocus = () => after("a focus", (entry: any) => entry.type === "focus" ? entry.id : undefined);
const key = (text: string) => app.debug({ type: "input", action: "key", text });
const type = (text: string) => app.debug({ type: "input", action: "text", text });
const move = (x: number, y: number) => app.debug({ type: "input", action: "move", x, y });
const press = (...actions: string[]) => { for (const action of actions) app.debug({ type: "input", action }); };
// A hidden window sends no frame events: each step waits for the event its input brings, and what
// the app renders for it reaches native before the snapshot asked for after it.
const nodes = async () => { app.flush(); return (await renderer.inspect()).nodes as any[]; };
async function byId(id: string): Promise<any> {
  const node = (await nodes()).find(n => n.id === id);
  if (!node) throw new Error(id + " is not there");
  return node;
}
const focus = async (id: string) => { const focused = after("focus on " + id, focusOf(id)); app.focus(id); await focused; };
const commit = () => after("a commit", (entry: any) => entry.type === "commit" ? entry.commit : undefined);
/** Turns the wheel over a list and waits for the vertical scroll it makes. */
async function wheel(id: string, deltaY: number) {
  const list = await byId(id);
  move(list.x + list.width / 2, list.y + list.height / 2);
  const scrolled = after(id + " scrolled", (entry: any) => entry.type === "scroll" && entry.id === id ? true : undefined);
  app.debug({ type: "input", action: "wheel", deltaX: 0, deltaY });
  await scrolled;
}
const result: Record<string, unknown> = {};
async function step(name: string, run: () => Promise<unknown>) {
  try { result[name] = await run(); } catch (error) { result[name] = "failed: " + (error as Error).message; }
}
await byId("g-cell-3-age");

// "5⏎6⏎7⏎" typed as fast as the editor takes the focus.
await step("typed", async () => {
  await focus("g-cell-3-age");
  const commits = [];
  for (const [digit, below] of [["5", 4], ["6", 5], ["7", 6]]) {
    const editing = after("the editor", focusOf("g-editor"));
    type(digit as string);
    await editing;
    const committed = commit(), down = after("the cell below", focusOf("g-cell-" + below + "-age"));
    key("Enter");
    commits.push(await committed);
    await down;
  }
  return commits;
});

// "56" typed before the editor takes the focus: native's string runs on to "56" on the cell.
await step("fast", async () => {
  await focus("g-cell-7-age");
  const editing = after("the editor", focusOf("g-editor"));
  type("5");
  type("6");
  await editing;
  const text = (await byId("g-editor")).text;
  const committed = commit();
  key("Enter");
  return { text, commit: await committed };
});

// An edit scrolled out of view and back keeps its field, focus and draft.
await step("scrolled", async () => {
  await focus("g-cell-1-age");
  const editing = after("the editor", focusOf("g-editor"));
  key("F2");
  await editing;
  const changed = after("the draft", (entry: any) => entry.type === "change" && entry.id === "g-editor" ? true : undefined);
  type("9");
  await changed;
  const look = async (row: number) => {
    app.flush();
    const snapshot = await renderer.inspect();
    return [snapshot.focused, snapshot.nodes.find((n: any) => n.id === "g-editor")?.text, snapshot.nodes.some((n: any) => n.id === "g-cell-" + row + "-age")];
  };
  await wheel("g-body", 1500);
  const away = await look(60);
  await wheel("g-body", -3000);
  const back = await look(2);
  const committed = commit();
  key("Enter");
  return { away, back, commit: await committed };
});

// A refused value shows its message by the editor; a press elsewhere ends the edit.
await step("refused", async () => {
  await focus("g-cell-2-age");
  const editing = after("the editor", focusOf("g-editor"));
  key("F2");
  await editing;
  key("SelectAll");
  type("x");
  const submitted = after("the refusal", (entry: any) => entry.type === "submit" && entry.id === "g-editor" ? true : undefined);
  key("Enter");
  await submitted;
  const bubble = await byId("g-editor-error");
  const all = await nodes();
  const editor = all.find(n => n.id === "g-editor");
  const message = all.some(n => n.text === "Age must be a whole number");
  const cell = all.find(n => n.id === "g-cell-5-name");
  const pressed = after("the pressed cell", focusOf("g-cell-5-name"));
  move(cell.x + cell.width / 2, cell.y + cell.height / 2);
  press("down", "up");
  await pressed;
  const ended = !(await nodes()).some(n => n.id === "g-editor");
  return { message, under: bubble.y >= editor.y + editor.height - 1, ended, commits: seen.filter(entry => entry.type === "commit").length };
});

await step("ctrlHomeEnd", async () => {
  await focus("g-cell-5-city");
  let next = nextFocus();
  key("ModHome");
  const home = await next;
  next = nextFocus();
  key("ModEnd");
  return [home, await next];
});

// A day gives no column: Ctrl+Home and Ctrl+End are its Home and End, its week's first and last day.
await step("calendar", async () => {
  await focus("c-day-2026-03-18");
  let next = nextFocus();
  key("ModHome");
  const home = await next;
  next = nextFocus();
  key("ModEnd");
  return [home, await next];
});

// A press 1 px past City's end edge, on Age's header, takes City's resize handle.
await step("dragFrom", async () => {
  if ((await byId("g-body")).scroll > 0) await wheel("g-body", -5000);
  const [city, handle] = [await byId("g-head-city"), await byId("g-resize-city")];
  const y = city.y + city.height / 2, x = city.x + city.width + 1;
  const started = after("a drag", (entry: any) => entry.type === "dragStart" ? entry.id : undefined);
  const ended = after("the drop", (entry: any) => entry.type === "drop" || entry.type === "dragCancel" ? true : undefined);
  move(x, y);
  press("down");
  for (let i = 1; i <= 6; i++) move(x + i * 5, y);
  const id = await started;
  press("up");
  await ended;
  return { id, handle: [handle.x, handle.width], edge: city.x + city.width };
});

// A double click on City's edge fits its widest text in view as the system's text size lays it out.
await step("fit", async () => {
  const handle = await byId("g-resize-city");
  const fitted = after("the fit", (entry: any) => entry.type === "resize" && entry.column === "city" ? entry.width : undefined);
  move(handle.x + handle.width / 2, handle.y + handle.height / 2);
  press("down", "up", "down", "up");
  return { width: await fitted, text: (await byId("measure")).width, scale: viewport().fontScale };
});

await step("tabFromHeader", async () => {
  await focus("r-head-name");
  const next = nextFocus();
  key("Tab");
  return await next;
});

// A grid without rows scrolls its header sideways under its frozen columns, as it would its rows.
await step("emptyHeader", async () => {
  const [grid, name, city, note, id] = [await byId("e"), await byId("e-head-name"), await byId("e-head-city"), await byId("e-head-note"), await byId("e-head-id")];
  move(city.x + city.width / 2, city.y + city.height / 2);
  app.debug({ type: "input", action: "wheel", deltaX: 100, deltaY: 0 });
  const [nameAfter, noteAfter, idAfter] = [await byId("e-head-name"), await byId("e-head-note"), await byId("e-head-id")];
  return { left: name.x - grid.x, right: grid.x + grid.width - (id.x + id.width), sideways: note.x - noteAfter.x, frozen: [nameAfter.x - name.x, idAfter.x - id.x] };
});

// A list wider than its viewport scrolls sideways; the item it keeps mounted stays scrolled away.
await step("list", async () => {
  const [list, first] = [await byId("v"), await byId("v-0")];
  move(list.x + list.width / 2, list.y + list.height / 2);
  app.debug({ type: "input", action: "wheel", deltaX: 100, deltaY: 0 });
  const moved = await byId("v-0");
  await wheel("v", 400);
  const all = await nodes();
  return { sideways: first.x - moved.x, down: all.some(n => n.id === "v-24"), kept: all.some(n => n.id === "v-0") };
});

// The row being edited, scrolled away below the view, goes: the focus goes to the same column's
// cell in the next row, which the grid's body shows under its header.
await step("removed", async () => {
  if ((await byId("g-body")).scroll > 0) await wheel("g-body", -100000);
  await wheel("g-body", 1400);
  const row = Math.floor((await byId("g-body")).scroll / 30) + 3;
  await focus("g-cell-" + row + "-age");
  const editing = after("the editor", focusOf("g-editor"));
  key("F2");
  await editing;
  await wheel("g-body", -100000);
  const moved = after("the next row's cell", focusOf("g-cell-" + (row + 1) + "-age"));
  rows = rows.filter(entry => entry.id !== row);
  app.update();
  await moved;
  const all = await nodes();
  const [body, head, cell] = ["g-body", "g-head-age", "g-cell-" + (row + 1) + "-age"].map(id => all.find(n => n.id === id));
  return { editor: all.some(n => n.id === "g-editor"), inBody: cell.y >= head.y + head.height - 0.5 && cell.y + cell.height <= body.y + body.height + 0.5 };
});

console.log("RESULT " + JSON.stringify(result));
renderer.close();
await app.closed;
process.exit(0);
`;

test.skipIf(!hasNative)("DataGrid's column features under native input, layout and focus at a text size of 1.5", async () => {
  const work = join(root, "work");
  mkdirSync(work, { recursive: true });
  const directory = mkdtempSync(join(work, "data-grid-native-"));
  try {
    const file = join(directory, "data-grid-native.ts");
    writeFileSync(file, entry(resolve(import.meta.dirname).replaceAll("\\", "/")));
    const child = Bun.spawn(appCommand(file), { cwd: root, stdout: "pipe", stderr: "pipe", env: { ...process.env, TARVE_FONT_SCALE: "1.5" } });
    const timer = setTimeout(() => child.kill(), 60_000);
    const [output, errors] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
    clearTimeout(timer);
    const line = output.split("\n").find(text => text.startsWith("RESULT "));
    expect(line, errors).toBeDefined();
    const result = JSON.parse(line!.slice(7));
    expect(result.typed).toEqual([[3, "age", "5"], [4, "age", "6"], [5, "age", "7"]]);
    expect(result.fast).toEqual({ text: "56", commit: [7, "age", "56"] });
    // Scrolled to row 60 and back to row 2, the editor keeps the focus and the draft.
    expect(result.scrolled).toEqual({ away: ["g-editor", "209", true], back: ["g-editor", "209", true], commit: [1, "age", "209"] });
    expect(result.refused).toEqual({ message: true, under: true, ended: true, commits: 5 });
    expect(result.ctrlHomeEnd).toEqual(["g-cell-1-name", "g-cell-80-id"]);
    // Wednesday 18 March 2026: its week runs Sunday 15 to Saturday 21.
    expect(result.calendar).toEqual(["c-day-2026-03-15", "c-day-2026-03-21"]);
    expect(result.dragFrom.id).toBe("g-resize-city");
    // The handle straddles the edge, at least 8 px wide.
    expect(result.dragFrom.handle[0]).toBeLessThan(result.dragFrom.edge);
    expect(result.dragFrom.handle[0] + result.dragFrom.handle[1]).toBeGreaterThan(result.dragFrom.edge);
    expect(result.dragFrom.handle[1]).toBeGreaterThanOrEqual(8);
    // The widest value as a Text of it lays out at that size, and the cell's 10 px padding each side.
    expect(result.fit.scale).toBe(1.5);
    expect(Math.abs(result.fit.width - 20 - result.fit.text)).toBeLessThanOrEqual(1);
    // The grid, its headers and rows one Tab stop: Tab goes on to the next grid's.
    expect(result.tabFromHeader).toBe("e-head-city");
    // The header of a grid without rows stays inside it, its frozen columns at its edges as the rest scrolls.
    expect(result.emptyHeader.left).toBeGreaterThanOrEqual(0);
    expect(result.emptyHeader.right).toBeGreaterThanOrEqual(0);
    expect(result.emptyHeader.right).toBeLessThanOrEqual(2);
    expect(result.emptyHeader.sideways).toBe(100);
    expect(result.emptyHeader.frozen).toEqual([0, 0]);
    expect(result.list).toEqual({ sideways: 100, down: true, kept: true });
    expect(result.removed).toEqual({ editor: false, inBody: true });
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 90_000);
