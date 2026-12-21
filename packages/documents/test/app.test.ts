import { afterEach, describe, expect, test } from "bun:test";
import { Window, type MenuBarItem, type VNode } from "@tarve/core";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createDocuments, fileMenuAccelerators, type Document, type Documents, type DocumentsOptions } from "../src/index";
import { closeRequest, fakeApp, FakeClock, nativeBuilt, nextTurn, recoveryFiles, tempDirectory, text } from "./helpers";

const folders: { remove(): void }[] = [];
const opened: { dispose(): void }[] = [];
// Their recovery locks go first: Windows deletes no file a lock holds.
afterEach(() => {
  for (const docs of opened.splice(0)) docs.dispose();
  for (const folder of folders.splice(0)) folder.remove();
});

function setup(options: Partial<DocumentsOptions<string>> = {}) {
  const made = tempDirectory();
  folders.push(made);
  const docs = createDocuments({ ...text, directory: join(made.path, "state"), autosave: false, ...options });
  opened.push(docs);
  const app = fakeApp();
  return { docs, app, folder: made.path };
}

const labels = (items: readonly MenuBarItem[] | null | undefined): unknown => (items ?? []).map(item =>
  item.type === "separator" ? "-" : "role" in item ? item.role : item.type !== "radio" && item.items ? [item.label, labels(item.items)] : `${item.label}${item.disabled ? " (off)" : ""}${item.accelerator ? ` ${item.accelerator}` : ""}`);

/** Resolves once `docs` has changed so that `done` holds. */
function until(docs: { subscribe(listener: () => void): () => void }, done: () => boolean): Promise<void> {
  return new Promise(resolve => {
    if (done()) return resolve();
    const stop = docs.subscribe(() => { if (done()) { stop(); resolve(); } });
  });
}

describe("quit and close prompts", () => {
  test("quitting with unsaved documents asks about each; Cancel keeps the app running", async () => {
    const { docs, app } = setup();
    docs.attach(app.handle);
    const a = docs.create();
    a.edit("a");
    app.answers.messageBox.push(2);
    expect(app.handle.quit()).toBe(false);
    await app.until(() => app.boxes.length === 1);
    await nextTurn();
    expect(app.closed).toBe(false);
    expect(app.quitRequests).toHaveLength(1);
    expect(app.boxes.map(box => box.message)).toEqual(['Do you want to save the changes to "Untitled"?']);
    // Asked again, it asks again.
    app.answers.messageBox.push(1);
    app.handle.quit();
    await app.handle.closed;
  });

  test("Don't Save for every document quits; the app is asked once per document", async () => {
    const { docs, app } = setup();
    docs.attach(app.handle);
    docs.create().edit("a");
    docs.create().edit("b");
    docs.create();
    app.answers.messageBox.push(1, 1);
    expect(app.handle.quit()).toBe(false);
    await app.handle.closed;
    expect(app.boxes.map(box => box.message)).toEqual([
      'Do you want to save the changes to "Untitled"?',
      'Do you want to save the changes to "Untitled 2"?',
    ]);
    expect(app.quitRequests).toHaveLength(2);
  });

  test("Save while quitting writes the file, then quits; a cancelled Save As keeps the app", async () => {
    const { docs, app, folder } = setup();
    docs.attach(app.handle);
    const path = join(folder, "q.txt");
    writeFileSync(path, "old");
    (await docs.open(path))!.edit("new");
    const draft = docs.create();
    draft.edit("draft");
    app.answers.messageBox.push(0, 0);
    app.answers.saveFileDialog.push(undefined);
    app.handle.quit();
    await until(docs, () => !docs.get(path)!.dirty);
    expect(readFileSync(path, "utf8")).toBe("new");
    await app.until(() => app.answers.saveFileDialog.length === 0);
    await nextTurn();
    expect(app.closed).toBe(false);
    expect(draft.dirty).toBe(true);
    expect(app.quitRequests).toHaveLength(1);
  });

  test("a clean app quits at once, without a prompt", () => {
    const { docs, app } = setup();
    docs.attach(app.handle);
    docs.create();
    expect(app.handle.quit()).toBe(true);
    expect(app.boxes).toEqual([]);
  });

  test("the main window's close request quits through the prompts when documents are dirty", async () => {
    const { docs, app } = setup();
    docs.attach(app.handle);
    const clean = closeRequest();
    docs.onCloseRequest(clean);
    expect(clean.defaultPrevented).toBe(false);
    docs.create().edit("x");
    app.answers.messageBox.push(1);
    const dirty = closeRequest();
    docs.onCloseRequest(dirty);
    expect(dirty.defaultPrevented).toBe(true);
    await app.handle.closed;
    expect(app.boxes).toHaveLength(1);
  });

  test("confirmClose replaces the message box and hears why it is asked", async () => {
    const reasons: string[] = [];
    const { docs, app } = setup({ confirmClose: (doc, { reason }) => { reasons.push(`${reason} ${doc.title}`); return "discard"; } });
    docs.attach(app.handle);
    const doc = docs.create();
    doc.edit("x");
    expect(await doc.close()).toBe(true);
    docs.create().edit("y");
    app.handle.quit();
    await app.handle.closed;
    expect(reasons).toEqual(["close Untitled", "quit Untitled"]);
    expect(app.boxes).toEqual([]);
  });

  test("Cancel takes back the Don't Save answers given before it: closing that document asks again", async () => {
    const { docs, app } = setup();
    docs.attach(app.handle);
    const a = docs.create();
    a.edit("A unsaved");
    docs.create().edit("B unsaved");
    app.answers.messageBox.push(1, 2);
    expect(app.handle.quit()).toBe(false);
    await app.until(() => app.boxes.length === 2);
    await nextTurn();
    expect(app.closed).toBe(false);
    app.answers.messageBox.push(2);
    expect(await a.close()).toBe(false);
    expect([app.boxes.length, a.closed]).toEqual([3, false]);
  });

  test.skipIf(!nativeBuilt)("in place, nothing is written to a file before quitting's question is answered; Don't Save leaves it as it was", async () => {
    let answer!: (choice: "discard") => void;
    let written!: (mode: string) => void;
    const autosaved = new Promise<string>(resolve => { written = resolve; });
    const { docs, app, folder } = setup({
      recent: false, autosave: { delay: 60_000, mode: "in-place" },
      onAutosave: (_doc, { mode }) => written(mode),
      confirmClose: () => new Promise(resolve => { answer = resolve; }),
    });
    docs.attach(app.handle);
    const path = join(folder, "a.txt");
    writeFileSync(path, "v1");
    (await docs.open(path))!.edit("v2, not wanted");
    expect(app.handle.quit()).toBe(false);
    // Quitting writes what is unsaved at once, while it asks.
    expect(await autosaved).toBe("recovery");
    expect(readFileSync(path, "utf8")).toBe("v1");
    answer("discard");
    await app.handle.closed;
    await docs.flush();
    expect(readFileSync(path, "utf8")).toBe("v1");
  });
});

describe.skipIf(!nativeBuilt)("in-place autosave while a question about the document is open", () => {
  /**
   * A document autosaved in place whose file holds "v1" and which holds "v2"; the next message
   * box waits for `answer`. `writes`: the content of each write begun, in place or to a recovery file.
   */
  async function asking() {
    const clock = new FakeClock();
    let autosaved: ((mode: string) => void) | undefined;
    const writes: string[] = [];
    const { docs, app, folder } = setup({
      recent: false, clock, autosave: { delay: 1000, mode: "in-place" },
      write: content => { writes.push(content); return content; },
      onAutosave: (_doc, { mode }) => autosaved?.(mode),
    });
    docs.attach(app.handle);
    const path = join(folder, "a.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    doc.edit("v2");
    let answer!: (button: number) => void;
    app.answers.messageBox.push(() => new Promise<number>(resolve => { answer = resolve; }));
    /** Settles with the mode of the next autosave that reached the disk. */
    const next = () => new Promise<string>(resolve => { autosaved = mode => { autosaved = undefined; resolve(mode); }; });
    return { docs, app, clock, doc, path, folder, writes, answer: (button: number) => answer(button), next };
  }

  /** What a run started after `folder`'s crashed offers to restore. */
  async function recoveredAfterCrash(folder: string): Promise<string[]> {
    const next = createDocuments({ ...text, directory: join(folder, "state"), recent: false, clock: new FakeClock(), autosave: { delay: 1000 } });
    opened.push(next);
    return (await next.recoverable()).map(item => item.content).sort();
  }

  const closers: [string, (docs: Documents<string>, doc: Document<string>) => Promise<boolean>][] = [
    ["close()", (_docs, doc) => doc.close()],
    ["commands.close", (docs, doc) => docs.commands.close(doc)],
  ];
  for (const [how, close] of closers) {
    test(`${how}: an autosave due while Close asks leaves the file alone; Don't Save leaves it as it was`, async () => {
      const { docs, app, clock, doc, path, folder, answer } = await asking();
      const closing = close(docs, doc);
      await app.until(() => app.boxes.length === 1);
      clock.advance(1000);
      answer(1);
      expect(await closing).toBe(true);
      expect([readFileSync(path, "utf8"), clock.pending, recoveryFiles(join(folder, "state"))]).toEqual(["v1", 0, []]);
    });
  }

  test("an autosave due while Close asks writes the recovery file: a crash before the answer loses no edit", async () => {
    const { docs, app, clock, doc, path, folder, writes, next } = await asking();
    void doc.close();
    await app.until(() => app.boxes.length === 1);
    const copied = next();
    clock.advance(1000);
    expect(writes).toEqual(["v2"]);
    expect(await copied).toBe("recovery");
    docs.dispose();
    expect(readFileSync(path, "utf8")).toBe("v1");
    expect(await recoveredAfterCrash(folder)).toEqual(["v2"]);
  });

  test("an autosave due while quitting asks about another document writes the recovery file: a crash before the answer loses no edit", async () => {
    const { docs, app, clock, folder, writes, next } = await asking();
    const otherPath = join(folder, "b.txt");
    writeFileSync(otherPath, "b1");
    const other = (await docs.open(otherPath))!;
    const flushed = next();
    expect(app.handle.quit()).toBe(false);
    expect(await flushed).toBe("recovery");
    await app.until(() => app.boxes.length === 1);
    other.edit("typed while quitting asks");
    const copied = next();
    clock.advance(1000);
    expect(writes).toEqual(["v2", "typed while quitting asks"]);
    expect(await copied).toBe("recovery");
    docs.dispose();
    expect(readFileSync(otherPath, "utf8")).toBe("b1");
    expect(await recoveredAfterCrash(folder)).toEqual(["typed while quitting asks", "v2"]);
  });

  test("an autosave due while Revert asks writes nothing: Revert reads back the file as it was", async () => {
    const { docs, app, clock, doc, path, answer } = await asking();
    const reverting = docs.commands.revert(doc);
    await app.until(() => app.boxes.length === 1);
    clock.advance(1000);
    answer(0);
    expect(await reverting).toBe(true);
    // Closing waits for the document's writes under way.
    await doc.close({ prompt: false });
    expect([doc.content, readFileSync(path, "utf8")]).toEqual(["v1", "v1"]);
  });

  test("Cancel lets the autosave that came due meanwhile run, `delay` later", async () => {
    const { app, clock, doc, path, answer, next } = await asking();
    const closing = doc.close();
    await app.until(() => app.boxes.length === 1);
    const copied = next();
    clock.advance(1000);
    expect(await copied).toBe("recovery");
    answer(2);
    expect(await closing).toBe(false);
    expect([readFileSync(path, "utf8"), clock.pending]).toEqual(["v1", 1]);
    const saved = next();
    clock.advance(1000);
    expect(await saved).toBe("in-place");
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["v2", false]);
  });

  test("an autosave due while Save asks about a file another program changed keeps the edits in a recovery file; the file waits for the answer", async () => {
    const { docs, app, clock, path, folder, doc, answer, next } = await asking();
    writeFileSync(path, "theirs");
    const saving = docs.commands.save(doc);
    await app.until(() => app.boxes.length === 1);
    const copied = next();
    clock.advance(1000);
    expect(await copied).toBe("recovery");
    expect([readFileSync(path, "utf8"), recoveryFiles(join(folder, "state"))]).toEqual(["theirs", [expect.any(String)]]);
    answer(2);
    expect(await saving).toBe(false);
    expect([readFileSync(path, "utf8"), clock.pending]).toEqual(["theirs", 1]);
  });

  test("a quit that is cancelled saves the file in place after all, though quitting wrote its recovery file", async () => {
    const { docs, app, clock, doc, path, folder, answer, next } = await asking();
    const copied = next();
    expect(app.handle.quit()).toBe(false);
    expect(await copied).toBe("recovery");
    await app.until(() => app.boxes.length === 1);
    answer(2);
    await nextTurn();
    expect([readFileSync(path, "utf8"), clock.pending]).toEqual(["v1", 1]);
    const saved = next();
    clock.advance(1000);
    expect(await saved).toBe("in-place");
    await docs.flush();
    expect([readFileSync(path, "utf8"), doc.dirty, recoveryFiles(join(folder, "state"))]).toEqual(["v2", false, []]);
  });
});

describe("File menu", () => {
  test("has the standard items with the platform's accelerators, enabled for the document's state", async () => {
    const { docs, folder } = setup();
    expect(labels([docs.fileMenu()])).toEqual([["&File", [
      "&New Ctrl+N", "&Open… Ctrl+O", "Open &Recent (off)", "-",
      "&Save (off) Ctrl+S", "Save &As… (off) Ctrl+Shift+S", "Re&vert (off)", "-", "&Close (off) Ctrl+W", "-",
      `${process.platform === "win32" ? "E&xit" : "&Quit"}${process.platform === "win32" ? "" : " Ctrl+Q"}`,
    ]]]);
    const path = join(folder, "a&b.txt");
    writeFileSync(path, "x");
    const doc = (await docs.open(path))!;
    doc.edit("y");
    const menu = labels([docs.fileMenu({ quit: false })]) as [string, unknown[]][];
    expect(menu[0]![1]).toEqual([
      "&New Ctrl+N", "&Open… Ctrl+O", ["Open &Recent", ["&1 a&&b.txt", "-", "&Clear Recent"]], "-",
      "&Save Ctrl+S", "Save &As… Ctrl+Shift+S", "Re&vert", "-", "&Close Ctrl+W",
    ]);
  });

  test("accelerators follow the platform: Cmd on macOS, no Exit key on Windows", () => {
    expect(fileMenuAccelerators("darwin")).toEqual({ new: "Cmd+N", open: "Cmd+O", save: "Cmd+S", saveAs: "Cmd+Shift+S", close: "Cmd+W", quit: "Cmd+Q" });
    expect(fileMenuAccelerators("win32").quit).toBeUndefined();
    expect(fileMenuAccelerators("linux").quit).toBe("Ctrl+Q");
  });

  test("attach keeps the window's menu bar in step with the documents, sending it only when it changed", async () => {
    const { docs, app } = setup({ recent: false });
    docs.attach(app.handle, { menu: file => [file, { label: "&Help", items: [{ id: "about", label: "About" }] }] });
    expect(app.menus).toHaveLength(1);
    expect(labels(app.menus[0]) as unknown[]).toHaveLength(2);
    expect(app.menuItem("documents-save")?.disabled).toBe(true);
    const doc = docs.create();
    expect(app.menuItem("documents-save")?.disabled).toBe(false);
    const sent = app.menus.length;
    doc.edit("a");
    doc.edit("ab");
    doc.edit("abc");
    expect(app.menus.length).toBe(sent);
  });

  test("its items run the commands: New, Open…, Save As…, Revert (asking first), Close", async () => {
    const { docs, app, folder } = setup({ recent: false });
    docs.attach(app.handle, { menu: true });
    app.menuItem("documents-new")!.onSelect!();
    expect(docs.documents).toHaveLength(1);
    const path = join(folder, "o.txt");
    writeFileSync(path, "opened");
    app.answers.openFileDialog.push(path);
    app.menuItem("documents-open")!.onSelect!();
    await until(docs, () => docs.active?.path === path);
    const doc = docs.active!;
    doc.edit("edited");
    app.answers.messageBox.push(0);
    app.menuItem("documents-revert")!.onSelect!();
    await until(docs, () => !doc.dirty);
    expect(doc.content).toBe("opened");
    const saveAs = join(folder, "copy.txt");
    app.answers.saveFileDialog.push(saveAs);
    app.menuItem("documents-save-as")!.onSelect!();
    await until(docs, () => doc.path === saveAs);
    expect(readFileSync(saveAs, "utf8")).toBe("opened");
    app.menuItem("documents-close")!.onSelect!();
    await until(docs, () => doc.closed);
    expect(docs.documents).toHaveLength(1);
  });

  test("the app's File menu acts on the document active when an item is chosen, also when the menu was not sent again", async () => {
    const { docs, app } = setup({ recent: false });
    docs.attach(app.handle, { menu: true });
    const a = docs.create();
    const b = docs.create();
    const sent = app.menus.length;
    docs.active = a;
    expect(app.menus.length).toBe(sent);
    app.menuItem("documents-close")!.onSelect!();
    await until(docs, () => a.closed);
    expect(b.closed).toBe(false);
  });

  test("a failed command is reported, not thrown", async () => {
    const errors: string[] = [];
    let reported!: () => void;
    const failed = new Promise<void>(resolve => { reported = resolve; });
    const { docs, app, folder } = setup({ onError: (error, context) => { errors.push(`${context.action}: ${(error as NodeJS.ErrnoException).code}`); reported(); } });
    docs.attach(app.handle, { menu: true });
    await docs.loadRecent();
    expect(await docs.commands.openRecent(join(folder, "gone.txt"))).toBeUndefined();
    await failed;
    expect(errors).toEqual(["open: ENOENT"]);
  });

  test("Save of a file another program changed asks: Cancel keeps both, Overwrite writes, Reload reads it again", async () => {
    const { docs, app, folder } = setup({ recent: false });
    docs.attach(app.handle);
    const path = join(folder, "c.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    doc.edit("mine");
    writeFileSync(path, "theirs, longer");
    app.answers.messageBox.push(2);
    expect(await docs.commands.save(doc)).toBe(false);
    expect(app.boxes[0]).toMatchObject({ message: '"c.txt" was changed by another program. Do you want to overwrite it?', buttons: ["Overwrite", "Reload", "Cancel"] });
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["theirs, longer", true]);
    app.answers.messageBox.push(0);
    expect(await docs.commands.save(doc)).toBe(true);
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["mine", false]);
    // Saved, the file is the document's again: no question.
    doc.edit("mine 2");
    expect(await docs.commands.save(doc)).toBe(true);
    expect(app.boxes).toHaveLength(2);
    writeFileSync(path, "theirs again");
    doc.edit("dropped");
    app.answers.messageBox.push(1);
    expect(await docs.commands.save(doc)).toBe(false);
    expect([doc.content, doc.dirty, readFileSync(path, "utf8")]).toEqual(["theirs again", false, "theirs again"]);
  });

  test("Revert with unsaved changes and no app to ask reports it and reverts nothing", async () => {
    const errors: string[] = [];
    const { docs, folder } = setup({ recent: false, onError: (error, context) => { errors.push(`${context.action}: ${(error as Error).message}`); } });
    const path = join(folder, "r.txt");
    writeFileSync(path, "disk");
    const doc = (await docs.open(path))!;
    doc.edit("unsaved");
    expect(await docs.commands.revert(doc)).toBe(false);
    expect([doc.content, doc.dirty]).toEqual(["unsaved", true]);
    expect(errors).toEqual(['revert: "r.txt" has unsaved changes and nothing to ask with: attach an app, or ask your own way and call revert()']);
  });
});

describe("recent documents", () => {
  test("opening and saving put files first, persisted across runs, at most `max`", async () => {
    const { docs, folder } = setup({ recent: { max: 2 } });
    const paths = ["a.txt", "b.txt", "c.txt"].map(name => join(folder, name));
    for (const path of paths) writeFileSync(path, path);
    for (const path of paths) await docs.open(path);
    expect(docs.recent).toEqual([paths[2], paths[1]]);
    await docs.open(paths[1]!);
    expect(docs.recent).toEqual([paths[2], paths[1]]);
    const draft = docs.create("d");
    await draft.saveAs(join(folder, "d.txt"));
    expect(docs.recent).toEqual([join(folder, "d.txt"), paths[2]]);
    const next = createDocuments({ ...text, directory: join(folder, "state"), autosave: false, recent: { max: 2 } });
    expect(await next.loadRecent()).toEqual([join(folder, "d.txt"), paths[2]]);
  });

  test("files that vanished are pruned when the list loads, and dropped when opening them fails", async () => {
    const { docs, folder, app } = setup();
    const keep = join(folder, "keep.txt");
    const gone = join(folder, "gone.txt");
    const later = join(folder, "later.txt");
    for (const path of [keep, gone, later]) writeFileSync(path, "x");
    for (const path of [keep, gone, later]) await docs.open(path);
    rmSync(gone);
    const next = createDocuments({ ...text, directory: join(folder, "state"), autosave: false, onError: () => {} });
    expect(await next.loadRecent()).toEqual([later, keep]);
    rmSync(later);
    next.attach(app.handle);
    expect(await next.commands.openRecent(later)).toBeUndefined();
    expect(next.recent).toEqual([keep]);
    const third = createDocuments({ ...text, directory: join(folder, "state"), autosave: false });
    expect(await third.loadRecent()).toEqual([keep]);
    await third.clearRecent();
    expect(third.recent).toEqual([]);
  });

  test("Windows: the recent files fill a jump list category after the app's tasks; removed items leave the list", async () => {
    const { docs, app, folder } = setup();
    const path = join(folder, "j.txt");
    writeFileSync(path, "x");
    docs.attach(app.handle, { jumpList: { tasks: [{ title: "New window", args: ["--new"] }] } });
    await docs.open(path);
    const expected = {
      tasks: [{ title: "New window", args: ["--new"] }],
      categories: [{ title: "Recent", items: [{ title: "j.txt", args: [path], description: path }] }],
    };
    await app.until(() => JSON.stringify(app.jumpLists.at(-1)) === JSON.stringify(expected));
    // The user removed it from the jump list: the next list (after the next change) leaves it out of the recent files.
    app.jumpListResult = { supported: true, removed: [{ title: "j.txt", args: [path] }] };
    const other = join(folder, "k.txt");
    writeFileSync(other, "y");
    await docs.open(other);
    await until(docs, () => docs.recent.length === 1);
    expect(docs.recent).toEqual([other]);
  });

  test("a recent list loaded before attach fills the jump list, once", async () => {
    const { docs, app, folder } = setup();
    const path = join(folder, "j.txt");
    writeFileSync(path, "x");
    await createDocuments({ ...text, directory: join(folder, "state"), autosave: false }).open(path);
    await docs.loadRecent();
    docs.attach(app.handle);
    await nextTurn();
    expect(app.jumpLists).toEqual([{ categories: [{ title: "Recent", items: [{ title: "j.txt", args: [path], description: path }] }] }]);
  });

  test("a recent file whose check fails for another reason than being gone (offline, no access) stays; the list keeps working", async () => {
    const { docs, folder } = setup();
    const local = join(folder, "local.txt");
    writeFileSync(local, "x");
    // A name no file system takes: checking it fails, but not with "not found".
    const unreachable = join(folder, "out\0of reach.txt");
    mkdirSync(join(folder, "state"));
    writeFileSync(join(folder, "state", "recent.json"), JSON.stringify({ version: 1, paths: [local, unreachable] }));
    expect(await docs.loadRecent()).toEqual([local, unreachable]);
    const other = join(folder, "other.txt");
    writeFileSync(other, "y");
    await docs.open(other);
    expect(docs.recent).toEqual([other, local, unreachable]);
  });

  test("where there is no jump list the package stops setting it", async () => {
    const { docs, app, folder } = setup();
    app.jumpListResult = { supported: false, removed: [] };
    docs.attach(app.handle);
    await docs.loadRecent();
    await app.until(() => app.jumpLists.length === 1);
    writeFileSync(join(folder, "x.txt"), "x");
    await docs.open(join(folder, "x.txt"));
    await nextTurn();
    expect(app.jumpLists).toHaveLength(1);
  });
});

describe("files the OS opens and windows per document", () => {
  test("files the app is asked to open become documents; a later launch brings the app forward", async () => {
    const { docs, app, folder } = setup();
    docs.attach(app.handle);
    const path = join(folder, "opened.txt");
    writeFileSync(path, "from the shell");
    app.openFiles([path], false);
    await until(docs, () => docs.get(path) !== undefined);
    expect(docs.active?.content).toBe("from the shell");
    await app.until(() => app.activations === 1);
  });

  test("openWindow opens the document in a window titled after it, which asks before closing a dirty document", async () => {
    const shown: Document<string>[] = [];
    const { docs, app } = setup({ show: doc => shown.push(doc) });
    docs.attach(app.handle);
    const view = (doc: Document<string>): VNode => ({ type: Window, props: { children: doc.content } });
    const doc = docs.create();
    const handle = docs.openWindow(doc, view, { menu: true });
    expect(docs.openWindow(doc, view)).toBe(handle);
    const window = app.windows[0]!;
    expect(window.activations).toBe(1);
    expect(window.view().props.title).toBe("Untitled");
    doc.edit("typed");
    expect(window.view().props.title).toBe("*Untitled");
    expect(window.updates).toBeGreaterThan(0);
    expect(window.menus.length).toBeGreaterThan(0);
    app.answers.messageBox.push(2);
    expect(window.requestClose().defaultPrevented).toBe(true);
    await app.until(() => app.boxes.length === 1);
    await nextTurn();
    expect(window.closed).toBe(false);
    app.answers.messageBox.push(1);
    expect(window.requestClose().defaultPrevented).toBe(true);
    await until(docs, () => doc.closed);
    expect(window.closed).toBe(true);
    expect(docs.documents).toEqual([]);
    expect(shown).toEqual([]);
  });

  test("closing a clean document's window closes the document; focusing a window makes its document active", async () => {
    const { docs, app } = setup();
    docs.attach(app.handle);
    const view = (): VNode => ({ type: Window, props: {} });
    const a = docs.create();
    const b = docs.create();
    docs.openWindow(a, view);
    docs.openWindow(b, view);
    app.windows[0]!.focus();
    expect(docs.active).toBe(a);
    expect(app.windows[1]!.requestClose().defaultPrevented).toBe(false);
    await until(docs, () => b.closed);
    expect(docs.documents).toEqual([a]);
  });
});
