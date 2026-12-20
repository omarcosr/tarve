// The file work of @tarve/documents, as each runtime runs it: atomic saves, autosave on a
// controlled clock, recovery after a run that never closed, in-place autosave, revert and the
// recent list. scripts/run-scenarios.ts runs them under Bun, Node.js and as a txiki.js executable
// (scripts/smoke-documents-runtimes.ts), and the Android emulator smoke on QuickJS
// (scripts/smoke-android-ci.tsx).
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { stat } from "node:fs/promises";
import { join } from "node:path";
import { createDocuments, FileChangedError, writeAtomic, type Documents, type DocumentsOptions } from "../src/index";
import { FakeClock, tempDirectory, text } from "../test/helpers";

const versions = process.versions as Record<string, string | undefined>;
const runtime = typeof Bun !== "undefined" ? "bun" : versions.tjs ? "txiki" : versions.quickjs ? "quickjs" : "node";
let checks = 0;
function check(condition: boolean, what: string): void {
  checks++;
  if (!condition) throw new Error(`${runtime}: ${what}`);
}
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
/** The links the scenario of file identity saves through (see runScenarios). */
let fixtures = "";
/** The runs of the scenario going on, disposed when it ends: Windows deletes no file their locks hold. */
const runs: Documents<string>[] = [];

function setup(folder: string, options: Partial<DocumentsOptions<string>> = {}) {
  const clock = new FakeClock();
  let next: (() => void) | undefined;
  const docs = createDocuments({ ...text, directory: join(folder, "state"), clock, autosave: { delay: 1000 }, onAutosave: () => next?.(), ...options });
  runs.push(docs);
  const autosaved = () => new Promise<void>(resolve => { next = resolve; });
  return { docs, clock, autosaved };
}

const scenarios: Record<string, (folder: string) => Promise<void>> = {
  async "save is atomic and leaves no temporary file"(folder) {
    const path = join(folder, "notes.txt");
    writeFileSync(path, "first");
    const { docs } = setup(folder, { autosave: false });
    const doc = (await docs.open(path))!;
    doc.edit("second");
    check(await doc.save(), "save returns true");
    check(readFileSync(path, "utf8") === "second", "the file holds the saved content");
    check(same(readdirSync(folder).sort(), ["notes.txt", "state"]), `no temporary file is left: ${readdirSync(folder)}`);
    check(!doc.dirty, "saved, the document is clean");
    doc.undo();
    check(doc.dirty && doc.content === "first", "undo past the save makes it dirty");
    writeFileSync(path, "changed outside");
    await doc.revert();
    check(doc.content === "changed outside" && !doc.dirty, "revert reads the file again");
  },

  async "autosave writes a recovery file the next run restores"(folder) {
    const path = join(folder, "report.txt");
    writeFileSync(path, "saved");
    const first = setup(folder);
    const doc = (await first.docs.open(path))!;
    doc.edit("unsaved");
    first.clock.advance(999);
    const written = first.autosaved();
    first.clock.advance(1);
    await written;
    check(readFileSync(path, "utf8") === "saved", "recovery mode leaves the file alone");
    const beside = setup(folder);
    check((await beside.docs.recoverable()).length === 0, "a run still going keeps its documents from another");
    beside.docs.dispose();
    // The run ends here without closing anything, as a crash does.
    first.docs.dispose();
    const second = setup(folder);
    const found = await second.docs.recoverable();
    check(same(found.map(item => [item.path, item.content]), [[path, "unsaved"]]), `the next run finds it: ${JSON.stringify(found.map(item => [item.path, item.content]))}`);
    const restored = await found[0]!.restore();
    check(restored.dirty && restored.path === path, "restored dirty, with its path");
    await restored.save();
    await second.docs.flush();
    check(readFileSync(path, "utf8") === "unsaved", "saving the restored document writes its file");
    second.docs.dispose();
    check((await setup(folder).docs.recoverable()).length === 0, "saved, it is no longer offered");
  },

  async "a file is one document, keeps what it had, and is not written over behind the user's back"(folder) {
    const path = join(fixtures, "real", "kept.txt");
    const { docs } = setup(folder, { autosave: false });
    const doc = (await docs.open(path))!;
    check((await docs.open(join(fixtures, "linked", "kept.txt"))) === doc, "a linked folder's path opens the same document");
    doc.edit("v2");
    check(await doc.save(), "saved");
    check(readFileSync(path, "utf8") === "v2", "the file holds the saved content");
    const mode = (await stat(path)).mode & 0o777;
    if (process.platform !== "win32") check(mode === 0o640, `the permission bits stay: ${mode.toString(8)}`);
    writeFileSync(path, "another program's");
    doc.edit("v3");
    let changed: unknown;
    await doc.save().catch(error => { changed = error; });
    check(changed instanceof FileChangedError && readFileSync(path, "utf8") === "another program's", "a file changed by another program is not written over");
    let linked: unknown;
    await writeAtomic(join(fixtures, "twin.txt"), "split", true).catch(error => { linked = error; });
    check((linked as { code?: string } | undefined)?.code === "EMLINK" && readFileSync(join(fixtures, "twin-link.txt"), "utf8") === "shared", "a hard-linked file is not split");
  },

  async "in-place autosave saves the file"(folder) {
    const path = join(folder, "draft.txt");
    writeFileSync(path, "v1");
    const { docs, clock, autosaved } = setup(folder, { autosave: { delay: 500, mode: "in-place" } });
    const doc = (await docs.open(path))!;
    doc.edit("v2");
    const written = autosaved();
    clock.advance(500);
    await written;
    check(readFileSync(path, "utf8") === "v2" && !doc.dirty, "the file was saved in place");
    const recovery = join(folder, "state", "recovery");
    check(!existsSync(recovery) || readdirSync(recovery).length === 0, "no recovery file");
  },

  async "the recent list persists and drops files that vanished"(folder) {
    const paths = ["a.txt", "b.txt", "c.txt"].map(name => join(folder, name));
    for (const path of paths) writeFileSync(path, path);
    const { docs } = setup(folder, { autosave: false });
    for (const path of paths) await docs.open(path);
    check(same(docs.recent, [...paths].reverse()), "newest first");
    rmSync(paths[1]!);
    const next = setup(folder, { autosave: false });
    check(same(await next.docs.loadRecent(), [paths[2], paths[0]]), "the next run drops the file that is gone");
    const menu = next.docs.fileMenu();
    check(menu.type !== "separator" && !("role" in menu) && menu.label === "&File", "the File menu builds");
  },
};

/**
 * Runs every scenario, each in a folder of its own: how many ran and checked, or the first
 * failure, named after the runtime and the scenario. `links` is a folder the runner made, since
 * not every runtime's node:fs makes links (txiki.js, Android's QuickJS): `real/kept.txt` holding
 * "v1" (mode 0640 on POSIX), `linked`, a link to `real` (a junction on Windows), and `twin.txt`
 * holding "shared", hard-linked as `twin-link.txt`.
 */
export async function runScenarios(links: string): Promise<{ runtime: string; scenarios: number; checks: number }> {
  fixtures = links;
  checks = 0;
  for (const [name, run] of Object.entries(scenarios)) {
    const folder = tempDirectory();
    try {
      await run(folder.path);
    } catch (error) {
      throw new Error(`${name}: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
    } finally {
      for (const docs of runs.splice(0)) docs.dispose();
      folder.remove();
    }
  }
  return { runtime, scenarios: Object.keys(scenarios).length, checks };
}
