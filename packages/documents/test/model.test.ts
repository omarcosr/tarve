import { afterEach, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { chmodSync, linkSync, lstatSync, mkdirSync, readdirSync, readFileSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { openPluginLibrary } from "@tarve/core";
import { createDocuments, FileChangedError, writeAtomic, type DocumentsOptions } from "../src/index";
import { writeOwnFile } from "../src/files";
import { fakeApp, tempDirectory, text } from "./helpers";

const folders: { remove(): void }[] = [];
const opened: { dispose(): void }[] = [];
// Their recovery locks go first: Windows deletes no file a lock holds.
afterEach(() => {
  for (const docs of opened.splice(0)) docs.dispose();
  for (const folder of folders.splice(0)) folder.remove();
});

/** Whether this account may make file symbolic links (Windows asks for Developer Mode or admin). */
const symlinks = (() => {
  const { path, remove } = tempDirectory();
  try {
    writeFileSync(join(path, "t"), "");
    symlinkSync(join(path, "t"), join(path, "l"), "file");
    return true;
  } catch {
    return false;
  } finally {
    remove();
  }
})();

function setup(options: Partial<DocumentsOptions<string>> = {}) {
  const folder = tempDirectory();
  folders.push(folder);
  const docs = createDocuments({ ...text, directory: join(folder.path, "state"), autosave: false, recent: false, ...options });
  opened.push(docs);
  return { docs, folder: folder.path };
}

describe("document model", () => {
  test("a new document is untitled and clean until edited; undo back to the saved state makes it clean", () => {
    const { docs } = setup();
    const doc = docs.create();
    expect([doc.title, doc.path, doc.dirty, doc.canUndo]).toEqual(["Untitled", undefined, false, false]);
    doc.edit("a");
    doc.edit("ab");
    expect([doc.content, doc.dirty, doc.canUndo, doc.canRedo]).toEqual(["ab", true, true, false]);
    expect(doc.undo()).toBe(true);
    expect([doc.content, doc.dirty]).toEqual(["a", true]);
    expect(doc.undo()).toBe(true);
    expect([doc.content, doc.dirty, doc.canUndo, doc.canRedo]).toEqual(["", false, false, true]);
    expect(doc.undo()).toBe(false);
    expect(doc.redo()).toBe(true);
    expect([doc.content, doc.dirty]).toEqual(["a", true]);
  });

  test("untitled documents are numbered among those open, reusing a freed number", async () => {
    const { docs } = setup();
    const first = docs.create();
    const second = docs.create();
    expect([first.title, second.title]).toEqual(["Untitled", "Untitled 2"]);
    await first.close();
    expect(docs.create().title).toBe("Untitled");
    expect(docs.documents.map(doc => doc.title)).toEqual(["Untitled 2", "Untitled"]);
  });

  test("open reads the file through the format; opening it again returns the same document", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "notes.txt");
    writeFileSync(path, "hello");
    const doc = await docs.open(path);
    expect([doc?.title, doc?.content, doc?.dirty]).toEqual(["notes.txt", "hello", false]);
    expect(await docs.open(path)).toBe(doc);
    expect(docs.get(path)).toBe(doc);
    expect(docs.documents).toHaveLength(1);
    expect(docs.active).toBe(doc);
  });

  test("save writes the file atomically and leaves no temporary file; the document is clean", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "notes.txt");
    writeFileSync(path, "old");
    const doc = (await docs.open(path))!;
    doc.edit("new content");
    expect(await doc.save()).toBe(true);
    expect(readFileSync(path, "utf8")).toBe("new content");
    expect(readdirSync(folder).filter(name => name !== "state")).toEqual(["notes.txt"]);
    expect(doc.dirty).toBe(false);
    doc.undo();
    expect([doc.content, doc.dirty]).toEqual(["old", true]);
  });

  test("a save that fails keeps the file as it was and the document dirty", async () => {
    let fail = false;
    const { docs, folder } = setup({ write: content => { if (fail) throw new Error("encoder failed"); return content; } });
    const path = join(folder, "notes.txt");
    writeFileSync(path, "kept");
    const doc = (await docs.open(path))!;
    doc.edit("lost");
    fail = true;
    await expect(doc.save()).rejects.toThrow("encoder failed");
    expect(readFileSync(path, "utf8")).toBe("kept");
    expect(doc.dirty).toBe(true);
    const missing = docs.create("x");
    await expect(missing.saveAs(join(folder, "no-such-folder", "x.txt"))).rejects.toThrow();
    expect(missing.path).toBeUndefined();
  });

  test("an edit made while a save writes keeps the document dirty, also one merged into the last undo step", async () => {
    let release!: () => void;
    let started!: () => void;
    const gate = new Promise<void>(resolve => { release = resolve; });
    const writing = new Promise<void>(resolve => { started = resolve; });
    const { docs, folder } = setup({ write: async content => { started(); await gate; return content; } });
    const doc = docs.create();
    doc.edit("one");
    const saving = doc.saveAs(join(folder, "a.txt"));
    await writing;
    doc.edit("one two", { merge: true });
    release();
    await saving;
    expect(readFileSync(join(folder, "a.txt"), "utf8")).toBe("one");
    expect([doc.dirty, doc.title]).toEqual([true, "a.txt"]);
  });

  test("merged edits are one undo step, but never merge into the saved state", async () => {
    const { docs, folder } = setup();
    const doc = docs.create();
    doc.edit("a");
    doc.edit("ab", { merge: true });
    doc.edit("abc", { merge: true });
    doc.undo();
    expect(doc.content).toBe("");
    doc.redo();
    await doc.saveAs(join(folder, "m.txt"));
    doc.edit("abcd", { merge: true });
    expect(doc.dirty).toBe(true);
    doc.undo();
    expect([doc.content, doc.dirty]).toEqual(["abc", false]);
  });

  test("track keeps the dirty state right for an editor with its own undo", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "t.txt");
    writeFileSync(path, "base");
    const doc = (await docs.open(path))!;
    doc.track("edit", "base1");
    doc.track("edit", "base12");
    expect(doc.dirty).toBe(true);
    doc.track("undo", "base1");
    doc.track("undo", "base");
    expect([doc.content, doc.dirty]).toEqual(["base", false]);
    doc.track("redo", "base1");
    expect(doc.dirty).toBe(true);
    // Past the states known here (the editor's history is longer): a state of its own, dirty.
    doc.track("undo", "base");
    doc.track("undo", "older");
    expect(doc.dirty).toBe(true);
  });

  test("the undo history keeps `history.limit` steps", () => {
    const { docs } = setup({ history: { limit: 2 } });
    const doc = docs.create();
    for (const content of ["a", "b", "c"]) doc.edit(content);
    expect(doc.undo()).toBe(true);
    expect(doc.undo()).toBe(true);
    expect(doc.undo()).toBe(false);
    expect([doc.content, doc.dirty]).toEqual(["a", true]);
  });

  test("revert reads the file again and drops the unsaved changes", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "r.txt");
    writeFileSync(path, "disk");
    const doc = (await docs.open(path))!;
    doc.edit("changed");
    writeFileSync(path, "disk 2");
    await doc.revert();
    expect([doc.content, doc.dirty, doc.canUndo]).toEqual(["disk 2", false, false]);
  });

  test("Save As asks for a path through the app, named after the document and the first filter", async () => {
    const { docs, folder } = setup({ filters: [{ name: "Text", extensions: ["txt"] }] });
    const app = fakeApp();
    docs.attach(app.handle);
    const doc = docs.create("body");
    const asked: unknown[] = [];
    app.handle.saveFileDialog = async options => { asked.push(options); return join(folder, "picked.txt"); };
    expect(await doc.save()).toBe(true);
    expect(asked).toEqual([{ fileName: "Untitled.txt", filters: [{ name: "Text", extensions: ["txt"] }] }]);
    expect([doc.path, doc.title, readFileSync(join(folder, "picked.txt"), "utf8")]).toEqual([join(folder, "picked.txt"), "picked.txt", "body"]);
    app.handle.saveFileDialog = async () => undefined;
    expect(await doc.saveAs()).toBe(false);
    expect(doc.path).toBe(join(folder, "picked.txt"));
  });

  test("closing a dirty document asks; Cancel keeps it, Don't Save closes it, Save writes it first", async () => {
    const { docs, folder } = setup();
    const app = fakeApp();
    docs.attach(app.handle);
    const path = join(folder, "c.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    expect(await doc.close()).toBe(true);
    const again = (await docs.open(path))!;
    again.edit("v2");
    app.answers.messageBox.push(2);
    expect(await again.close()).toBe(false);
    expect(app.boxes.at(-1)).toMatchObject({ message: 'Do you want to save the changes to "c.txt"?', buttons: ["Save", "Don't Save", "Cancel"], cancelId: 2 });
    expect(again.closed).toBe(false);
    app.answers.messageBox.push(0);
    expect(await again.close()).toBe(true);
    expect(readFileSync(path, "utf8")).toBe("v2");
    const third = (await docs.open(path))!;
    third.edit("v3");
    app.answers.messageBox.push(1);
    expect(await third.close()).toBe(true);
    expect(readFileSync(path, "utf8")).toBe("v2");
    expect(docs.documents).toEqual([]);
    expect(app.boxes).toHaveLength(3);
  });

  test("close({ prompt: false }) discards without asking; a closed document takes no edits", async () => {
    const { docs } = setup();
    const doc = docs.create();
    doc.edit("x");
    expect(await doc.close({ prompt: false })).toBe(true);
    expect(() => doc.edit("y")).toThrow("closed");
  });

  test("subscribe hears document state; the documents' listeners hear opening, activation and closing", async () => {
    const { docs } = setup();
    let changes = 0;
    docs.subscribe(() => changes++);
    const doc = docs.create();
    const seen: boolean[] = [];
    doc.subscribe(d => seen.push(d.dirty));
    doc.edit("a");
    doc.edit("ab");
    expect(seen).toEqual([true, true]);
    const before = changes;
    doc.edit("abc");
    expect(changes).toBe(before);
    doc.undo(); doc.undo(); doc.undo();
    expect(changes).toBeGreaterThan(before);
    await doc.close();
    expect(docs.active).toBeUndefined();
  });

  test("Save As onto the file another open document has is refused; both stay as they were", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "a.txt");
    writeFileSync(path, "A on disk");
    const a = (await docs.open(path))!;
    const b = docs.create();
    b.edit("B work");
    await expect(b.saveAs(path)).rejects.toThrow('"a.txt" is open as another document');
    expect([b.path, b.dirty, a.dirty, readFileSync(path, "utf8")]).toEqual([undefined, true, false, "A on disk"]);
    expect(docs.documents.filter(doc => doc.path === path)).toEqual([a]);
  });

  test("one file is one document, whatever path names it: through a linked folder, and (Windows) a \\\\?\\ path", async () => {
    const { docs, folder } = setup();
    mkdirSync(join(folder, "real"));
    const path = join(folder, "real", "x.txt");
    writeFileSync(path, "x");
    // A junction on Windows (no privilege needed), a symbolic link elsewhere.
    symlinkSync(join(folder, "real"), join(folder, "linked"), "junction");
    const doc = (await docs.open(path))!;
    expect(await docs.open(join(folder, "linked", "x.txt"))).toBe(doc);
    if (process.platform === "win32") {
      expect(await docs.open(`\\\\?\\${path}`)).toBe(doc);
      expect(docs.get(`\\\\?\\${path.toUpperCase()}`)).toBe(doc);
    }
    expect(docs.documents).toHaveLength(1);
    const other = docs.create("other");
    await expect(other.saveAs(join(folder, "linked", "x.txt"))).rejects.toThrow("is open as another document");
  });

  test("Save of a file another program changed throws FileChangedError without an app to ask; saveAs(path) writes over it", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "c.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    doc.edit("mine");
    writeFileSync(path, "theirs, longer");
    await expect(doc.save()).rejects.toThrow(FileChangedError);
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["theirs, longer", true]);
    expect(await doc.saveAs(path)).toBe(true);
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["mine", false]);
    doc.edit("mine again");
    expect(await doc.save()).toBe(true);
  });

  test("a file with other hard links is not saved over (they would keep the old content): EMLINK, nothing written", async () => {
    const { docs, folder } = setup();
    const path = join(folder, "linked.txt");
    writeFileSync(path, "old");
    linkSync(path, join(folder, "other-name.txt"));
    const doc = (await docs.open(path))!;
    doc.edit("new");
    await expect(doc.save()).rejects.toMatchObject({ code: "EMLINK" });
    expect([readFileSync(path, "utf8"), readFileSync(join(folder, "other-name.txt"), "utf8"), doc.dirty]).toEqual(["old", "old", true]);
  });

  test.skipIf(!symlinks)("writeAtomic writes through a symbolic link to its file, which stays a link", async () => {
    const { folder } = setup();
    const target = join(folder, "target.txt");
    writeFileSync(target, "old");
    symlinkSync(target, join(folder, "link.txt"), "file");
    await writeAtomic(join(folder, "link.txt"), "new", true);
    expect([lstatSync(join(folder, "link.txt")).isSymbolicLink(), readFileSync(target, "utf8")]).toEqual([true, "new"]);
  });

  test("writeAtomic asks `keep` once the data is ready: false leaves the file as it was and nothing beside it", async () => {
    const { folder } = setup();
    const path = join(folder, "kept.txt");
    writeFileSync(path, "old");
    const beside = readdirSync(folder);
    let ready: string[] = [];
    expect(await writeAtomic(path, "new", true, () => { ready = readdirSync(folder); return false; })).toBe(false);
    expect(ready.length).toBe(beside.length + 1);
    expect([readFileSync(path, "utf8"), readdirSync(folder)]).toEqual(["old", beside]);
    expect(await writeAtomic(path, "new", true, () => true)).toBe(true);
    expect(readFileSync(path, "utf8")).toBe("new");
  });

  test.skipIf(process.platform !== "win32")("Windows: a save waits for a program that has the file open, and fails when it changed the file", async () => {
    const { folder } = setup();
    const path = join(folder, "held.txt");
    const { symbols, close } = openPluginLibrary("kernel32.dll", {
      CreateFileW: { args: ["buffer", "u32", "u32", "ptr", "u32", "u32", "ptr"], returns: "u64" },
      CloseHandle: { args: ["u64"], returns: "i32" },
    } as const, "test");
    // Open for reading, shared for reading and writing but not for deleting, as many programs open files.
    const hold = () => symbols.CreateFileW(new Uint8Array(Buffer.from(`${path}\0`, "utf16le")), 0x80000000, 3, null, 3, 0, null);
    try {
      for (const changed of [false, true]) {
        writeFileSync(path, "old");
        const beside = readdirSync(folder);
        const handle = hold();
        let tries = 0;
        const saving = writeAtomic(path, "new", true, () => {
          if (++tries === 2) {
            if (changed) writeFileSync(path, "theirs, longer");
            else symbols.CloseHandle(handle);
          }
          return true;
        });
        if (changed) {
          await expect(saving).rejects.toMatchObject({ syscall: "replace" });
          symbols.CloseHandle(handle);
        } else {
          expect(await saving).toBe(true);
        }
        expect([readFileSync(path, "utf8"), readdirSync(folder)]).toEqual([changed ? "theirs, longer" : "new", beside]);
      }
    } finally {
      close();
    }
  });

  test.skipIf(process.platform !== "win32")("Windows: a folder or a read-only file in the way of the package's own files fails at once", async () => {
    const { folder } = setup();
    const path = join(folder, "read-only.json");
    writeFileSync(path, "old");
    chmodSync(path, 0o444);
    mkdirSync(join(folder, "folder.json"));
    try {
      for (const target of [path, join(folder, "folder.json")]) {
        const start = performance.now();
        await expect(writeOwnFile(target, "new")).rejects.toMatchObject({ code: "EPERM" });
        // Held files are waited for up to 1 s.
        expect(performance.now() - start).toBeLessThan(500);
      }
      expect(readdirSync(folder).filter(name => name.endsWith(".tmp"))).toEqual([]);
    } finally {
      chmodSync(path, 0o666);
    }
  });

  test.skipIf(process.platform !== "win32")("Windows: a saved file keeps its attributes (hidden) and creation time", async () => {
    const { folder } = setup();
    const path = join(folder, "hidden.txt");
    writeFileSync(path, "old");
    expect(spawnSync("attrib", ["+h", path], { timeout: 10_000 }).status).toBe(0);
    const created = statSync(path).birthtimeMs;
    await writeAtomic(path, "new", true);
    expect(readFileSync(path, "utf8")).toBe("new");
    const attrib = spawnSync("attrib", [path], { encoding: "utf8", timeout: 10_000 });
    expect(attrib.status).toBe(0);
    const shown = attrib.stdout;
    expect(shown.slice(0, shown.indexOf(path)).split(/\s+/)).toContain("H");
    expect(statSync(path).birthtimeMs).toBe(created);
  });
});
