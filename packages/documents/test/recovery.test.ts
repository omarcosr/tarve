import { afterEach, describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { createDocuments, type DocumentsOptions } from "../src/index";
import { fakeApp, FakeClock, nativeBuilt, nextTurn, recoveryFiles, tempDirectory, text } from "./helpers";

const folders: { remove(): void }[] = [];
const opened: { dispose(): void }[] = [];
// Their recovery locks go first: Windows deletes no file a lock holds.
afterEach(() => {
  for (const docs of opened.splice(0)) docs.dispose();
  for (const folder of folders.splice(0)) folder.remove();
});

function folder(): string {
  const made = tempDirectory();
  folders.push(made);
  return made.path;
}

function run(directory: string, options: Partial<DocumentsOptions<string>> = {}) {
  const clock = new FakeClock();
  let next: (() => void) | undefined;
  const docs = createDocuments({
    ...text, directory, recent: false, clock, autosave: { delay: 1000 },
    onAutosave: () => next?.(),
    ...options,
  });
  opened.push(docs);
  const autosaved = () => new Promise<void>(done => { next = done; });
  return { docs, clock, autosaved };
}

/** The run ends without closing anything, as a crash ends it: dispose() lets go of what it held. */
function crash(ended: { docs: { dispose(): void } }): void {
  ended.docs.dispose();
}

describe.skipIf(!nativeBuilt)("crash recovery", () => {
  test("a run that ends without closing leaves its unsaved documents for the next one, with content and path", async () => {
    const root = folder();
    const state = join(root, "state");
    const path = join(root, "report.txt");
    writeFileSync(path, "saved text");
    const crashed = run(state);
    crashed.docs.create().edit("a new draft");
    await crashed.docs.flush();
    crashed.clock.advance(5000);
    const opened = (await crashed.docs.open(path))!;
    opened.edit("unsaved text");
    await crashed.docs.flush();
    crash(crashed);

    const next = run(state);
    const found = await next.docs.recoverable();
    // Oldest first.
    expect(found.map(item => [item.path, item.title, item.content, item.savedAt.getTime()])).toEqual([
      [undefined, "Untitled", "a new draft", 0],
      [path, "report.txt", "unsaved text", 5000],
    ]);
    const restored = await found[1]!.restore();
    expect([restored.path, restored.content, restored.dirty, restored.recovered]).toEqual([path, "unsaved text", true, true]);
    expect(readFileSync(path, "utf8")).toBe("saved text");
    await found[0]!.discard();
    // The restored document's copy is the next run's own now.
    expect(recoveryFiles(state)).toHaveLength(1);
    await restored.save();
    expect(readFileSync(path, "utf8")).toBe("unsaved text");
    await next.docs.flush();
    expect(recoveryFiles(state)).toEqual([]);
    crash(next);
    expect(await run(state).docs.recoverable()).toEqual([]);
  });

  test("a restored document stays recoverable after a second crash", async () => {
    const state = join(folder(), "state");
    const first = run(state);
    first.docs.create().edit("draft");
    await first.docs.flush();
    crash(first);
    const second = run(state);
    const [entry] = await second.docs.recoverable();
    await entry!.restore();
    crash(second);
    const third = run(state);
    expect((await third.docs.recoverable()).map(item => item.content)).toEqual(["draft"]);
  });

  test("a running instance's documents are not offered to another; once it is gone, to one run at a time", async () => {
    const state = join(folder(), "state");
    const first = run(state);
    first.docs.create().edit("first instance, still open");
    await first.docs.flush();
    const second = run(state);
    expect(await second.docs.recoverable()).toEqual([]);
    expect(recoveryFiles(state)).toHaveLength(1);
    crash(first);
    expect((await second.docs.recoverable()).map(item => item.content)).toEqual(["first instance, still open"]);
    // The second run offers them: a third does not, until the second is gone too.
    const third = run(state);
    expect(await third.docs.recoverable()).toEqual([]);
    crash(second);
    expect((await third.docs.recoverable()).map(item => item.content)).toEqual(["first instance, still open"]);
  });

  test("a clean shutdown keeps no recovery files; a run's own files are not offered to itself", async () => {
    const state = join(folder(), "state");
    const app = fakeApp();
    const session = run(state);
    session.docs.attach(app.handle);
    const doc = session.docs.create();
    doc.edit("x");
    await session.docs.flush();
    expect(await session.docs.recoverable()).toEqual([]);
    app.answers.messageBox.push(1);
    expect(await doc.close()).toBe(true);
    app.handle.close();
    await app.handle.closed;
    await session.docs.flush();
    expect(recoveryFiles(state)).toEqual([]);
    expect(await run(state).docs.recoverable()).toEqual([]);
  });

  test("Don't Save while quitting deletes the recovery file before the app closes, so an app that exits at once leaves none", async () => {
    const state = join(folder(), "state");
    const app = fakeApp();
    const session = run(state);
    session.docs.attach(app.handle);
    session.docs.create().edit("not wanted");
    await session.docs.flush();
    expect(recoveryFiles(state)).toHaveLength(1);
    app.answers.messageBox.push(1);
    app.handle.quit();
    await app.handle.closed;
    // Read at once, as the process would end: no cleanup after `closed` has run yet.
    expect(recoveryFiles(state)).toEqual([]);
  });

  test("a quit another handler cancels takes back its Don't Save: the recovery file is written again and closing asks", async () => {
    const state = join(folder(), "state");
    const app = fakeApp();
    const session = run(state);
    session.docs.attach(app.handle);
    const doc = session.docs.create();
    doc.edit("wanted after all");
    await session.docs.flush();
    // Registered after the documents' handler: it cancels the quit their answers approved.
    let cancel!: () => void;
    const cancelled = new Promise<void>(resolve => { cancel = resolve; });
    app.handle.onQuitRequest(request => {
      if (app.quitRequests.length !== 2) return;
      request.preventDefault();
      cancel();
    });
    app.answers.messageBox.push(1);
    expect(app.handle.quit()).toBe(false);
    await cancelled;
    await nextTurn();
    await session.docs.flush();
    expect(app.closed).toBe(false);
    app.answers.messageBox.push(2);
    expect(await doc.close()).toBe(false);
    expect(app.boxes).toHaveLength(2);
    crash(session);
    expect((await run(state).docs.recoverable()).map(item => item.content)).toEqual(["wanted after all"]);
  });

  for (const mode of ["recovery", "in-place"] as const) {
    test(`${mode}: Don't Save while quitting writes the recovery file, then a quit another handler cancels: the file is written again, its own file left as it was`, async () => {
      const root = folder();
      const state = join(root, "state");
      const path = join(root, "draft.txt");
      writeFileSync(path, "saved text");
      let writing!: () => void;
      const written = new Promise<void>(resolve => { writing = resolve; });
      const app = fakeApp();
      const session = run(state, { autosave: { delay: 1000, mode }, write: content => { writing(); return content; } });
      session.docs.attach(app.handle);
      const doc = (await session.docs.open(path))!;
      doc.edit("wanted after all");
      let cancel!: () => void;
      const cancelled = new Promise<void>(resolve => { cancel = resolve; });
      app.handle.onQuitRequest(request => {
        if (app.quitRequests.length !== 2) return;
        request.preventDefault();
        cancel();
      });
      // Answered while quitting's autosave writes the recovery file.
      app.answers.messageBox.push(() => written.then(() => 1));
      expect(app.handle.quit()).toBe(false);
      await cancelled;
      // Joins the autosave the cancelled quit asked for.
      await session.docs.flush();
      expect(readFileSync(path, "utf8")).toBe("saved text");
      crash(session);
      expect((await run(state).docs.recoverable()).map(item => item.content)).toEqual(["wanted after all"]);
    });

    for (const edited of [false, true]) {
      test(`${mode}: Cancel on a later document after a Don't Save that let go of its recovery file${edited ? ", then an edit of it" : ""}: the file is written again at once, the files left as they were`, async () => {
        const root = folder();
        const state = join(root, "state");
        const paths = [join(root, "one.txt"), join(root, "two.txt")] as const;
        for (const path of paths) writeFileSync(path, "saved text");
        let writing!: () => void;
        const written = new Promise<void>(resolve => { writing = resolve; });
        const app = fakeApp();
        const session = run(state, { autosave: { delay: 1000, mode }, write: content => { if (content === "one") writing(); return content; } });
        session.docs.attach(app.handle);
        const one = (await session.docs.open(paths[0]))!;
        const two = (await session.docs.open(paths[1]))!;
        one.edit("one");
        two.edit("two");
        let cancel!: () => void;
        const cancelled = new Promise<void>(resolve => { cancel = resolve; });
        app.answers.messageBox.push(
          // Answered while quitting's autosave writes its recovery file, which that autosave then deletes.
          () => written.then(() => 1),
          async () => {
            // Joins that write, then the deletion it queues.
            await session.docs.recoverable();
            await nextTurn();
            await session.docs.recoverable();
            if (edited) one.edit("one more");
            cancel();
            return 2;
          },
        );
        app.handle.quit();
        await cancelled;
        await nextTurn();
        // Joins the recovery files the cancelled quit writes, writing none itself.
        await session.docs.recoverable();
        expect(app.closed).toBe(false);
        for (const path of paths) expect(readFileSync(path, "utf8")).toBe("saved text");
        crash(session);
        expect((await run(state).docs.recoverable()).map(item => item.content).sort()).toEqual([edited ? "one more" : "one", "two"]);
      });
    }
  }

  test("after a quit cancelled past a Don't Save, the session's end and the app's close keep both documents", async () => {
    const state = join(folder(), "state");
    const app = fakeApp();
    const session = run(state);
    session.docs.attach(app.handle);
    session.docs.create().edit("A unsaved");
    session.docs.create().edit("B unsaved");
    await session.docs.flush();
    app.answers.messageBox.push(1, 2);
    app.handle.quit();
    await app.until(() => app.boxes.length === 2);
    await nextTurn();
    expect(app.closed).toBe(false);
    await app.endSession();
    app.handle.close();
    await app.handle.closed;
    // What the app's close started (its last autosaves, the files it deletes) is queued by now.
    await nextTurn();
    await session.docs.flush();
    crash(session);
    expect((await run(state).docs.recoverable()).map(item => item.content).sort()).toEqual(["A unsaved", "B unsaved"]);
  });

  test("the session's end writes the recovery files, kept when the app then closes", async () => {
    const state = join(folder(), "state");
    const app = fakeApp();
    const session = run(state, { autosave: { delay: 60_000 } });
    session.docs.attach(app.handle);
    session.docs.create().edit("written at logoff");
    await app.endSession();
    app.handle.close();
    await app.handle.closed;
    crash(session);
    expect((await run(state).docs.recoverable()).map(item => item.content)).toEqual(["written at logoff"]);
  });

  test("offerRecovery asks once; Restore reopens every document, Discard deletes them, Later keeps them", async () => {
    const state = join(folder(), "state");
    const crashed = run(state);
    crashed.docs.create().edit("one");
    crashed.docs.create().edit("two");
    await crashed.docs.flush();
    crash(crashed);

    const later = run(state);
    const app = fakeApp();
    later.docs.attach(app.handle);
    app.answers.messageBox.push(2);
    expect(await later.docs.offerRecovery()).toEqual([]);
    expect(app.boxes[0]).toMatchObject({ message: "2 documents were not saved when the app last closed.", buttons: ["Restore", "Discard", "Later"] });
    crash(later);

    const restoring = run(state);
    const app2 = fakeApp();
    restoring.docs.attach(app2.handle);
    app2.answers.messageBox.push(0);
    const restored = await restoring.docs.offerRecovery();
    expect(restored.map(doc => doc.content).sort()).toEqual(["one", "two"]);
    expect(restoring.docs.documents).toHaveLength(2);
    // Crashes with them restored and unsaved: offered again, then discarded.
    crash(restoring);
    const discarding = run(state);
    const app3 = fakeApp();
    discarding.docs.attach(app3.handle);
    app3.answers.messageBox.push(1);
    expect(await discarding.docs.offerRecovery()).toEqual([]);
    expect(await run(state).docs.recoverable()).toEqual([]);
    expect(recoveryFiles(state)).toEqual([]);
  });

  test("restoring a file that is open already makes the recovered content an undoable edit of it", async () => {
    const root = folder();
    const state = join(root, "state");
    const path = join(root, "a.txt");
    writeFileSync(path, "disk");
    const crashed = run(state);
    (await crashed.docs.open(path))!.edit("recovered");
    await crashed.docs.flush();
    crash(crashed);
    const next = run(state);
    const doc = (await next.docs.open(path))!;
    const [entry] = await next.docs.recoverable();
    expect(await entry!.restore()).toBe(doc);
    expect([doc.content, doc.dirty, next.docs.documents.length]).toEqual(["recovered", true, 1]);
    doc.undo();
    expect([doc.content, doc.dirty]).toEqual(["disk", false]);
  });

  test("restored into the open document, the recovered content keeps its copy: a crash before the next autosave loses nothing", async () => {
    const root = folder();
    const state = join(root, "state");
    const path = join(root, "a.txt");
    writeFileSync(path, "disk");
    const crashed = run(state);
    (await crashed.docs.open(path))!.edit("recovered work");
    await crashed.docs.flush();
    crash(crashed);
    const next = run(state);
    await next.docs.open(path);
    const [entry] = await next.docs.recoverable();
    await entry!.restore();
    // Before the 1000 ms autosave.
    crash(next);
    expect((await run(state).docs.recoverable()).map(item => item.content)).toEqual(["recovered work"]);
  });

  test("a recovery file that is not one (or is cut short) is skipped", async () => {
    const state = join(folder(), "state");
    const crashed = run(state);
    crashed.docs.create().edit("good");
    await crashed.docs.flush();
    crash(crashed);
    const session = dirname(recoveryFiles(state)[0]!);
    writeFileSync(join(session, "junk.recovery"), "not json\nbody");
    writeFileSync(join(session, "cut.recovery"), '{"format":"tarve-documents-recovery"');
    expect((await run(state).docs.recoverable()).map(item => item.content)).toEqual(["good"]);
  });

  test("a process killed after an autosave leaves the document for the next run", () => {
    const state = join(folder(), "state");
    const child = spawnSync(process.execPath, [resolve(import.meta.dir, "crash-child.ts"), state], { encoding: "utf8", timeout: 60_000 });
    expect(child.error).toBeUndefined();
    expect(child.stdout.trim()).toBe("autosaved");
    expect(child.status).not.toBe(0);
    const check = spawnSync(process.execPath, [resolve(import.meta.dir, "crash-child.ts"), state, "--recover"], { encoding: "utf8", timeout: 60_000 });
    expect(check.stdout.trim()).toBe(JSON.stringify([{ title: "Untitled", content: "typed before the crash" }]));
  });

  test("a process that is still running keeps its documents from a run started beside it", async () => {
    const state = join(folder(), "state");
    const writer = run(state);
    writer.docs.create().edit("open in this process");
    await writer.docs.flush();
    const check = spawnSync(process.execPath, [resolve(import.meta.dir, "crash-child.ts"), state, "--recover"], { encoding: "utf8", timeout: 60_000 });
    expect(check.stdout.trim()).toBe("[]");
    crash(writer);
  });
});