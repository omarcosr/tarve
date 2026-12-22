# @tarve/documents

Document-based apps for [Tarve](https://github.com/omarcosr/tarve): documents with a dirty state that follows undo, open / save / save as / revert / close, atomic autosave, crash recovery, recent files, the standard File menu, a window per document and the "save changes?" prompt on close and quit. Built on `@tarve/core`'s public APIs (files, dialogs, menus, quit); Bun, Node.js and txiki.js.

```tsx
import { createApp, TextArea, Window } from "@tarve/core";
import { createDocuments } from "@tarve/documents";

const docs = createDocuments<string>({
  create: () => "",
  read: bytes => new TextDecoder().decode(bytes),
  write: text => text,
  filters: [{ name: "Text", extensions: ["txt"] }],
});

const app = createApp(() => {
  const doc = docs.active;
  return (
    <Window title={doc ? `${doc.dirty ? "*" : ""}${doc.title}` : "Editor"} onCloseRequest={docs.onCloseRequest}>
      {doc && <TextArea value={doc.content} onChange={text => doc.edit(text, { merge: true })} />}
    </Window>
  );
}, { fileTypes: [{ ext: "txt", name: "Text file" }] });

docs.attach(app, { menu: file => [file, { label: "&Help", items: [{ label: "About" }] }] });
await app.ready;
await docs.offerRecovery();               // what the last run left unsaved
if (!docs.documents.length) docs.create();
```

## Documents

`createDocuments({ create, read, write, ... })` takes the document format: `create()` makes a new document's content, `read(bytes, path)` and `write(content)` turn it into a file and back (strings or bytes; both may be async).

A `Document` has `path` (undefined until an untitled one is saved), `title` (the file name, or "Untitled", "Untitled 2"…), `content`, `dirty`, `version`, `canUndo`/`canRedo`, `recovered`, `closed` and `window`.

- `edit(content, { merge? })` is a new undoable state; `merge: true` joins the previous edit (typing), but never the saved state. `undo()`, `redo()`. The document is dirty exactly when it is not in the state last saved: undoing back to it makes it clean, and an edit made while a save writes keeps it dirty.
- `track("edit" | "undo" | "redo", content)` keeps the dirty state right for an editor with its own undo stack: tell it what the editor did.
- `save()` writes the file (untitled: asks with the Save As dialog first; `false` when cancelled), `saveAs(path?)`, `revert()` reads the file again and drops the changes and the undo steps, `close({ prompt? })` asks about unsaved changes first (`false` when the user cancelled).
- `subscribe(listener)` hears every change.

Saves are atomic: the data goes to a temporary file beside the target, flushed to disk, then takes its place, so a crash or power cut leaves the old file or the new one, never a mix. A failed save leaves the file as it was and the document dirty. The file keeps what it had: a symbolic link stays a link (its file is written); on Windows the file keeps its attributes (hidden, …), ACLs, creation time and streams (`ReplaceFileW`); elsewhere its permission bits and, where the user may set them, its owner and group. A read-only file is not written (`EACCES`/`EPERM`), nor a file with other hard links, which would keep the old content (`EMLINK`): save it under another name. Windows replaces no file another program has open, as an antivirus has a new one for a moment: a save tries again for up to a second, and fails when that program changed the file meanwhile. `writeAtomic(path, data, durable, keep?)` is exported for the app's own files: `keep` is asked right before each try to put the data in the file's place, and `false` leaves the file as it is (the promise then gives `false`).

Each file is one document, whatever path names it (through symbolic links, junctions, `\\?\` paths): opening it again returns the open document, and Save As onto a file another open document has is refused.

The document remembers its file's size and modification time as it read or wrote it. Save to a file another program changed since asks first (Overwrite, Reload, Cancel; Reload reads the file again and drops the unsaved changes); pass `confirmFileChanged(doc, { app })` returning `"overwrite" | "reload" | "cancel"` to ask your own way. Without an app or that option, `save()` rejects with a `FileChangedError`; `saveAs(doc.path)` writes over the file regardless.

`docs.documents`, `docs.active` (the document the File menu acts on: the one last opened, created or focused; settable), `docs.dirty`, `docs.create(content?)`, `docs.open(path?)` (the Open dialog without a path; an open file is returned, not opened twice), `docs.get(path)`, `docs.closeAll()`, `docs.subscribe(listener)` (documents opened, closed, activated, dirty state, paths, the recent list), `docs.dispose()` (stops autosave and lets go of the app; the unsaved documents stay recoverable, as after a crash).

## Autosave and crash recovery

`autosave: { delay = 1000, maxDelay = 10000, mode = "recovery" }` (`false` turns it off). A change waits `delay` ms for the next one; a run of changes is written at most `maxDelay` ms after its first. A timer exists only while a change waits.

- `mode: "recovery"` (default): unsaved changes go to a recovery file of their own under `<directory>/recovery`; the document's file changes only on Save. Saving, reverting, undoing back to the saved state or closing without saving deletes the recovery file.
- `mode: "in-place"`: a document with a file is saved to it; an untitled one still goes to a recovery file, and so do the changes when the file cannot be written (read-only, out of reach) or another program changed it (it is not written over; `onError` hears a `FileChangedError`, and the next Save asks). While a question about the document is open (Close, Revert, quitting, a file another program changed) its file is not written: an autosave that comes due writes the recovery file, and the file waits for the answer, written `delay` later after Cancel and not at all after Don't Save or Revert.

A document's writes (autosaves, Save, Save As) and reverts run one at a time, each writing the content of its start, so the newest one is what stays; a revert drops the autosaves asked for before it that have not written yet. `directory` defaults to `<appConfigDirectory()>/documents`. `docs.flush()` writes every dirty document's autosave now; `attach` does it when the OS ends the session (Windows and Linux, through `app.onSessionEnd`) and when the app closes without asking (`app.close()`).

A run that ends without saving (a crash, a kill, a power cut, the session's end) leaves its recovery files; the next run lists them:

- `docs.offerRecovery()` asks with a message box (Restore, Discard, Later) and returns the documents it restored.
- `docs.recoverable()` returns them (`path`, `title`, `content`, `savedAt`) for the app's own UI; `restore()` opens one again, dirty, with its original path (until saved, its recovery file keeps it safe from another crash), `discard()` deletes it. A file already open takes the recovered content as an edit, which Undo takes back.

A run never offers its own recovery files, and two instances of the app never take each other's documents: each run holds a lock (`lockFile` of `@tarve/core`: a file opened without sharing on Windows, `flock` elsewhere) that the OS releases when the run ends, however it ends, and only the files of runs that are gone are offered. The run that offers them holds them until they are restored, discarded or it ends, so two runs started after a crash do not both restore them.

## Recent documents

Opening and saving put a file first in `docs.recent` (at most `recent.max`, default 10; `recent: false` keeps none), stored in `<directory>/recent.json`. Loaded by `attach` (or `docs.loadRecent()`), dropping files that are gone; one that cannot be checked now (an offline share, no access) stays. A recent file that fails to open because it is gone leaves the list. `docs.removeRecent(paths)`, `docs.clearRecent()`.

On Windows `attach` also shows them in the app's jump list as a "Recent" category (opening one starts the app with its path, which `onOpenFiles` routes to a document); items the user removes there leave the list. Pass `jumpList: { title, tasks }` to name the category and keep the app's own tasks, or `jumpList: false` to leave the jump list alone. Elsewhere (no jump list) nothing is set.

## The File menu

`docs.fileMenu({ document?, quit? })` returns the File menu for the state now: New, Open…, Open Recent (with Clear Recent), Save, Save As…, Revert, Close and Exit (Quit), with the platform's accelerators (`fileMenuAccelerators()`: Ctrl+N/O/S/Shift+S/W and Ctrl+Q; Cmd on macOS; no Exit key on Windows, where Alt+F4 closes the window). Save, Save As and Close are off without a document, Revert without unsaved changes to a file.

`docs.attach(app, { menu: true })` sets it as the window's menu bar and keeps it current; `menu: file => [file, ...yourMenus]` places it among the app's menus, `menuOptions: { native: true }` uses the system's menu bar. The menu is sent again only when what it shows changed.

The menu runs `docs.commands` (`newDocument`, `open`, `openRecent`, `save`, `saveAs`, `revert` (asking first when there are unsaved changes; without an app to ask it reports that and reverts nothing), `close`, `quit`), which toolbars and shortcuts can call too; they report failures to `onError` (default: logged and shown in a message box) instead of throwing. New documents, opened files and restored documents go to `show(doc)`: by default they become `active`.

## Closing and quitting

`attach` makes quitting (`app.quit()`, Ctrl+C, SIGTERM, a relaunch, File > Exit) ask about each dirty document: Save (writes it, asking for a path when untitled), Don't Save, or Cancel, which keeps the app running. While it asks, autosave writes recovery files only, so no file changes before its answer. A quit that does not happen (Cancel, or another `onQuitRequest` handler that prevents it) takes back the Don't Save answers given on the way: those documents are unsaved again, their recovery files written at once. The question is a native message box; pass `confirmClose(doc, { reason, app })` returning `"save" | "discard" | "cancel"` to ask your own way (it is required where there is no message box, such as macOS and Android). `<Window onCloseRequest={docs.onCloseRequest}>` makes the main window's close button quit through those questions.

## A window per document

```tsx
const docs = createDocuments<string>({
  ...format,
  show: doc => docs.openWindow(doc, d => <Window width={640} height={480}><Editor doc={d} /></Window>, { menu: true }),
});
```

`docs.openWindow(doc, view, options)` opens `doc` in a window of its own (`app.openWindow`), or brings its window forward. The window gets the document's title (`*name` while dirty; `windowTitle(doc)` changes it) unless the view sets one, a close button that asks about unsaved changes, and, with `menu`, a File menu acting on its document. Focusing the window makes its document active; closing it closes the document.

## Files the OS opens

With `fileTypes` in `createApp`'s options (and the type registered: `registerFileType`, or `tarve package`), files the app is launched with, and those later launches hand over through `requestSingleInstance`, open as documents (through `show`); a later launch brings the app forward.

## Testing

`clock` replaces autosave's timers (`now`, `setTimeout`, `clearTimeout`), and `onAutosave(doc, { mode, version })` tells when a write reached the disk, so tests drive autosave without sleeping. `labels` replaces every text the package shows.

On Node.js, run apps with `tarve run --runtime node`, which bundles the sources.

On Android's QuickJS runtime it works as on Linux (the app's files are in its private storage); the emulator smoke (`scripts/smoke-android-ci.tsx`) runs the same scenarios as Bun, Node.js and txiki.js. Not with `--runtime bun` on Android, whose native library, which holds the recovery lock, runs in another process.
