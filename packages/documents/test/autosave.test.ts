import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createDocuments, type Document, type DocumentsOptions } from "../src/index";
import { FakeClock, nativeBuilt, nextTurn, recoveryFiles as listRecoveryFiles, tempDirectory, text } from "./helpers";

const folders: { remove(): void }[] = [];
const opened: { dispose(): void }[] = [];
// Their recovery locks go first: Windows deletes no file a lock holds.
afterEach(() => {
  for (const docs of opened.splice(0)) docs.dispose();
  for (const folder of folders.splice(0)) folder.remove();
});

function setup(options: Partial<DocumentsOptions<string>> = {}) {
  const folder = tempDirectory();
  folders.push(folder);
  const clock = new FakeClock();
  const writes: string[] = [];
  const saved: { doc: Document<string>; mode: string; version: number }[] = [];
  let next: (() => void) | undefined;
  const docs = createDocuments({
    ...text,
    write: content => { writes.push(content); return content; },
    directory: join(folder.path, "state"),
    recent: false,
    clock,
    autosave: { delay: 1000, maxDelay: 5000 },
    onAutosave: (doc, info) => { saved.push({ doc, ...info }); next?.(); },
    ...options,
  });
  opened.push(docs);
  /** Settles once the next autosave reached the disk. */
  const autosaved = () => new Promise<void>(resolve => { next = () => { next = undefined; resolve(); }; });
  const recoveryFiles = () => listRecoveryFiles(join(folder.path, "state"));
  return { docs, clock, writes, saved, autosaved, recoveryFiles, folder: folder.path };
}

describe("autosave", () => {
  test.skipIf(!nativeBuilt)("waits `delay` after the last change; each change starts the wait again", async () => {
    const { docs, clock, writes, autosaved, recoveryFiles } = setup();
    const doc = docs.create();
    doc.edit("a");
    clock.advance(999);
    expect(writes).toEqual([]);
    doc.edit("ab");
    clock.advance(999);
    expect(writes).toEqual([]);
    const done = autosaved();
    clock.advance(1);
    expect(writes).toEqual(["ab"]);
    await done;
    const files = recoveryFiles();
    expect(files).toHaveLength(1);
    expect(readFileSync(files[0]!, "utf8")).toEndWith("\nab");
    expect(clock.pending).toBe(0);
  });

  test.skipIf(!nativeBuilt)("a run of changes is written at most `maxDelay` after its first", async () => {
    const { docs, clock, writes, autosaved } = setup();
    const doc = docs.create();
    let done = autosaved();
    for (let i = 1; i <= 10; i++) {
      doc.edit(`v${i}`);
      clock.advance(600);
    }
    // Changes every 600 ms never leave 1000 ms of quiet: the 5000 ms cap wrote v9 at 5000 ms.
    expect(writes).toEqual(["v9"]);
    await done;
    done = autosaved();
    clock.advance(1000);
    expect(writes).toEqual(["v9", "v10"]);
    await done;
  });

  test("no timer while nothing waits: a clean document, or one saved or undone back before the delay", async () => {
    const { docs, clock, writes, folder } = setup();
    const doc = docs.create();
    expect(clock.pending).toBe(0);
    doc.edit("x");
    expect(clock.pending).toBe(1);
    doc.undo();
    expect(clock.pending).toBe(0);
    doc.edit("y");
    await doc.saveAs(join(folder, "y.txt"));
    expect(clock.pending).toBe(0);
    clock.advance(10_000);
    expect(writes).toEqual(["y"]);
  });

  test.skipIf(!nativeBuilt)("recovery mode leaves the document's file alone; saving deletes the recovery file", async () => {
    const { docs, clock, autosaved, recoveryFiles, folder } = setup();
    const path = join(folder, "doc.txt");
    writeFileSync(path, "on disk");
    const doc = (await docs.open(path))!;
    doc.edit("unsaved");
    const done = autosaved();
    clock.advance(1000);
    await done;
    expect(readFileSync(path, "utf8")).toBe("on disk");
    expect(recoveryFiles()).toHaveLength(1);
    expect(doc.dirty).toBe(true);
    await doc.save();
    await docs.flush();
    expect(recoveryFiles()).toEqual([]);
  });

  test.skipIf(!nativeBuilt)("in-place mode saves a document with a file to it; an untitled one still goes to a recovery file", async () => {
    const { docs, clock, autosaved, saved, recoveryFiles, folder } = setup({ autosave: { delay: 500, mode: "in-place" } });
    const path = join(folder, "doc.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    doc.edit("v2");
    let done = autosaved();
    clock.advance(500);
    await done;
    expect(readFileSync(path, "utf8")).toBe("v2");
    expect(doc.dirty).toBe(false);
    expect(recoveryFiles()).toEqual([]);
    const untitled = docs.create();
    untitled.edit("draft");
    done = autosaved();
    clock.advance(500);
    await done;
    expect(saved.map(entry => [entry.doc.title, entry.mode])).toEqual([["doc.txt", "in-place"], ["Untitled", "recovery"]]);
    expect(recoveryFiles()).toHaveLength(1);
  });

  test("autosave: false writes nothing and keeps no timer", async () => {
    const { docs, clock, writes, recoveryFiles } = setup({ autosave: false });
    const doc = docs.create();
    doc.edit("x");
    expect(clock.pending).toBe(0);
    await docs.flush();
    expect(writes).toEqual([]);
    expect(recoveryFiles()).toEqual([]);
  });

  test.skipIf(!nativeBuilt)("flush writes every dirty document's recovery file now, once per version", async () => {
    const { docs, clock, writes, recoveryFiles } = setup();
    docs.create().edit("one");
    docs.create().edit("two");
    await docs.flush();
    expect(writes.sort()).toEqual(["one", "two"]);
    expect(recoveryFiles()).toHaveLength(2);
    expect(clock.pending).toBe(0);
    await docs.flush();
    expect(writes).toHaveLength(2);
  });

  test.skipIf(!nativeBuilt)("a failed autosave is reported and the next change tries again", async () => {
    let fail = true;
    const errors: string[] = [];
    let reported!: () => void;
    const failed = new Promise<void>(resolve => { reported = resolve; });
    const { docs, clock, autosaved } = setup({
      write: content => { if (fail) throw new Error("disk full"); return content; },
      onError: (error, context) => { errors.push(`${context.action}: ${(error as Error).message}`); reported(); },
    });
    const doc = docs.create();
    doc.edit("a");
    clock.advance(1000);
    await failed;
    expect(errors).toEqual(["autosave: disk full"]);
    fail = false;
    doc.edit("ab");
    const done = autosaved();
    clock.advance(1000);
    await done;
  });

  test.skipIf(!nativeBuilt)("autosaves run one at a time: writes that would finish newest first still leave the newest copy", async () => {
    const waiting: (() => void)[] = [];
    const { docs, clock, saved, autosaved, recoveryFiles } = setup({ write: async content => { await new Promise<void>(resolve => waiting.push(resolve)); return content; } });
    const doc = docs.create();
    doc.edit("v1");
    clock.advance(1000);
    doc.edit("v1 v2");
    clock.advance(1000);
    // A slow disk: of the writes under way, the newest finishes first.
    while (waiting.length) {
      const done = autosaved();
      waiting.pop()!();
      await done;
      await nextTurn();
    }
    expect(readFileSync(recoveryFiles()[0]!, "utf8")).toEndWith("\nv1 v2");
    expect(saved.at(-1)?.version).toBe(doc.version);
    expect(clock.pending).toBe(0);
  });

  test.skipIf(!nativeBuilt)("in-place autosave does not write over a change another program made: the recovery file keeps the edits", async () => {
    const errors: unknown[] = [];
    const { docs, clock, autosaved, saved, recoveryFiles, folder } = setup({ autosave: { delay: 500, mode: "in-place" }, onError: error => { errors.push(error); } });
    const path = join(folder, "doc.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    writeFileSync(path, "written by another program");
    doc.edit("mine");
    const done = autosaved();
    clock.advance(500);
    await done;
    expect(readFileSync(path, "utf8")).toBe("written by another program");
    expect(errors.map(error => (error as Error).name)).toEqual(["FileChangedError"]);
    expect(saved.map(entry => entry.mode)).toEqual(["recovery"]);
    expect(recoveryFiles()).toHaveLength(1);
    expect(doc.dirty).toBe(true);
  });

  test.skipIf(!nativeBuilt)("in-place autosave that cannot write the file (read-only) writes the recovery file instead, also when flushed", async () => {
    const errors: string[] = [];
    const { docs, saved, recoveryFiles, folder } = setup({ autosave: { delay: 500, mode: "in-place" }, onError: error => { errors.push((error as NodeJS.ErrnoException).code ?? String(error)); } });
    const path = join(folder, "read-only.txt");
    writeFileSync(path, "v1");
    const doc = (await docs.open(path))!;
    chmodSync(path, 0o444);
    try {
      doc.edit("unsaved work");
      await docs.flush();
      expect(readFileSync(path, "utf8")).toBe("v1");
      expect(errors).toHaveLength(1);
      expect(saved.map(entry => entry.mode)).toEqual(["recovery"]);
      expect(recoveryFiles()).toHaveLength(1);
      expect(doc.dirty).toBe(true);
    } finally {
      chmodSync(path, 0o666);
    }
  });

  test("Save chosen while an in-place autosave starts leaves the file with what was saved and the document clean", async () => {
    // Which of the two first reaches the file varies from run to run: many rounds.
    for (let round = 0; round < 50; round++) {
      const { docs, clock, autosaved, folder } = setup({ autosave: { delay: 100, mode: "in-place" } });
      const path = join(folder, "doc.txt");
      writeFileSync(path, "v0");
      const doc = (await docs.open(path))!;
      doc.edit("v1");
      const done = autosaved();
      clock.advance(100);
      doc.edit("v2");
      await doc.save();
      await done;
      expect([readFileSync(path, "utf8"), doc.dirty, clock.pending]).toEqual(["v2", false, 0]);
    }
  }, 30_000);

  test("a revert asked for as an in-place autosave comes due drops that autosave: file and document stay as on disk", async () => {
    const { docs, clock, folder } = setup({ autosave: { delay: 100, mode: "in-place" } });
    const path = join(folder, "doc.txt");
    writeFileSync(path, "on disk");
    const doc = (await docs.open(path))!;
    doc.edit("thrown away");
    clock.advance(100);
    await doc.revert();
    // Closing waits for the document's writes under way.
    await doc.close({ prompt: false });
    expect([readFileSync(path, "utf8"), doc.content, doc.dirty]).toEqual(["on disk", "on disk", false]);
  });

  test.skipIf(!nativeBuilt).each(["discard", "cancel"] as const)("a question opened while an in-place autosave is under way leaves the file as it was until the answer (%s)", async answer => {
    let writing!: () => void;
    const started = new Promise<void>(resolve => { writing = resolve; });
    let release!: () => void;
    const released = new Promise<void>(resolve => { release = resolve; });
    let reply!: (answer: "discard" | "cancel") => void;
    let slow = true;
    const { docs, clock, autosaved, saved, recoveryFiles, folder } = setup({
      autosave: { delay: 100, mode: "in-place" },
      write: async content => {
        if (slow) {
          slow = false;
          writing();
          await released;
        }
        return content;
      },
      confirmClose: () => new Promise(resolve => { reply = resolve; }),
    });
    const path = join(folder, "doc.txt");
    writeFileSync(path, "on disk");
    const doc = (await docs.open(path))!;
    doc.edit("edited");
    const copied = autosaved();
    clock.advance(100);
    await started;
    const closing = doc.close();
    release();
    // The changes go to the recovery file meanwhile.
    await copied;
    expect([saved[0]!.mode, readFileSync(path, "utf8"), recoveryFiles().length]).toEqual(["recovery", "on disk", 1]);
    reply(answer);
    expect(await closing).toBe(answer === "discard");
    if (answer === "discard") {
      expect([readFileSync(path, "utf8"), clock.pending, recoveryFiles()]).toEqual(["on disk", 0, []]);
      return;
    }
    // Kept open: the file gets the changes `delay` after the answer.
    const written = autosaved();
    clock.advance(100);
    await written;
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["edited", false]);
  });

  test.skipIf(!nativeBuilt).each(["answered Don't Save", "without asking"])("a document closed without saving while an in-place autosave is under way leaves its file as it was (%s)", async how => {
    let writing!: () => void;
    const started = new Promise<void>(resolve => { writing = resolve; });
    let release!: () => void;
    const released = new Promise<void>(resolve => { release = resolve; });
    const { docs, clock, recoveryFiles, folder } = setup({
      autosave: { delay: 100, mode: "in-place" },
      write: async content => {
        writing();
        await released;
        return content;
      },
      confirmClose: () => "discard",
    });
    const path = join(folder, "doc.txt");
    writeFileSync(path, "on disk");
    const doc = (await docs.open(path))!;
    doc.edit("edited");
    clock.advance(100);
    await started;
    const gone = new Promise<void>(resolve => { doc.subscribe(() => { if (doc.closed) resolve(); }); });
    const closing = doc.close(how === "without asking" ? { prompt: false } : {});
    // The document is closed before the autosave's write goes on.
    await gone;
    release();
    expect(await closing).toBe(true);
    expect([readFileSync(path, "utf8"), recoveryFiles()]).toEqual(["on disk", []]);
  });

  test("a revert that fails leaves the changes it would have dropped to the next autosave", async () => {
    let unreadable = false;
    const { docs, clock, autosaved, folder } = setup({
      autosave: { delay: 100, mode: "in-place" },
      read: bytes => {
        if (unreadable) throw new Error("unreadable");
        return new TextDecoder().decode(bytes);
      },
    });
    const path = join(folder, "doc.txt");
    writeFileSync(path, "on disk");
    const doc = (await docs.open(path))!;
    doc.edit("kept");
    clock.advance(100);
    unreadable = true;
    await expect(doc.revert()).rejects.toThrow("unreadable");
    expect([readFileSync(path, "utf8"), clock.pending]).toEqual(["on disk", 1]);
    const done = autosaved();
    clock.advance(100);
    await done;
    expect([readFileSync(path, "utf8"), doc.dirty]).toEqual(["kept", false]);
  });
});
