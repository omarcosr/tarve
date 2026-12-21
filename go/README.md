# tarve-go (experimental)

Go host for the Tarve native renderer: the same Rust library and JSON protocol (`@tarve/protocol`),
loaded with [purego](https://github.com/ebitengine/purego) (no cgo, no C toolchain). Compiles for
Windows, Linux and macOS (`GOOS=…`); run so far on Windows. macOS is not a supported Tarve target:
its native library comes only from a source checkout built on a Mac.

```
cd go
go run ./examples/counter
```

The library is found through `TARVE_NATIVE`, beside the executable (`tarve_native.dll`,
`libtarve_native.so`), or `native/bin/current.json` (`bun run build:native`). `tarve package` takes a
Go executable (`go build -o dist/App.exe ./examples/counter`) and ships the runtime beside it in
every format (zip, tar, deb, msix, setup).

[YouTube Music](https://github.com/omarcosr/youtube-music) has a Go version in its `go/` folder: the
same app as its TypeScript one, node for node, built against this module.

## Same app, node for node

`tarve` ports @tarve/core's reconciler (ids, font inheritance, theme tokens, focus rings, memo,
patch/mutate diffs, style variants `first`/`last`/`odd`/`even`/`sm`…`2xl`/`dark`, inline text runs) and
its components: `Window`, `TitleBar` (glass too), `View`, `Row`, `Column`, `Pressable`, `Scroll`, `Text`,
`Button`, `Svg`/`Icon`, `Image`, `Input`, `TextArea`, `Slider`, `Checkbox`, `Switch`, `RadioGroup`,
`Tabs`, `Accordion`, `Card`, `Badge`, `Separator`, `Progress`, `Link`, `Markdown`, `Code`, `Diff`, `Glass`,
`Modal`, `Tooltip`, `DropdownMenu`, `VirtualList`, `<audio>` (with `controls`) and HTML elements through
`E("div" | "p" | "h1" | "strong" | "a" | "img" …)`; the overlays (`Popover`, `ContextMenu`, `Combobox`,
`Command`, `CommandPalette`, `Flyout`, `Dialog`, `AlertDialog`, `Sheet`, `Drawer`, `HoverCard`, `Menubar`,
`AppMenuBar`, `Toaster`/`ShowToast`), the form and display components (`Alert`, `AspectRatio`, `ButtonGroup`,
`Empty`, `Label`, `Field`, `InputGroup`, `InputOTP`, `Item`, `Kbd`, `Toggle`, `ToggleGroup`, `Typography`,
`Direction`, `Select`, `NativeSelect`, `Skeleton`, `Spinner`, `Avatar`, `Breadcrumb`, `Pagination`,
`Calendar`, `DatePicker`, `Collapsible`, `Table`, `DataTable`, `Carousel`, `Chart`, `NavigationMenu`,
`Resizable`, `Sidebar`, `Questionnaire`, `Attachment`, `Bubble`, `Marker`, `Message`, `MessageScroller`,
`TreeView`, `DataGrid`, `Portal`, `ScrollArea`, `List`, `Overflow`, `AnimatePresence`), the `glass` prop of
`Button`, `Input`, `Switch`, `Toggle`, `ToggleGroup` and `Select`, `<canvas>` with an HTML 2D context
(`Canvas`, `App.Canvas(id)`, `Path2D`, `ImageData`), `<surface>` (`App.Surface`) and `<scene>`; plus the
app API of `AppHandle` (windows: `OpenWindow`, bounds, opacity, AppBar and its notifications (`OnAppBarChange`),
the taskbar state (`TaskbarState`, `SetTaskbarState`), screens, focus and full screen;
`RequestAnimationFrame`, `OnBack`, `Remount`, `ReportError`, `Capture`, `Stats`/`Performance`, notifications, share,
location, biometric authentication, dictation, keep-alive, secure store, `app.Clipboard()` (text, HTML,
images and file lists, sensitive writes and `OnChange`, as `app.clipboard` in TSX), web sign-in,
`OnOpenUrl`/`OnOpenFiles`, `MenuBar` (drawn or native), `TextField`, tray icons with `ID`s, `Rect()` and right
clicks, `PopupMenu`, Edit role menu items and `EditAction`, system media controls, app shortcuts while a
window has focus, file dialogs, close requests, `scrollToItem`), `Options.RememberWindow`, the crash log
of a packaged app (`ReportFatalError`) and plugins (`DefinePlugin`, `Options.Plugins`, `App.Invoke`).

Not in Go, and why:

- `componentAdapters` and `bridge` (AppOptions): adapters turn other JavaScript frameworks' elements
  into Tarve's, which a Go view has none of; `bridge` swaps the JavaScript transport (test bridges,
  Bun on Android over a socket), while the Go host always binds the native library in its process.
- `OffscreenCanvas`, `ImageBitmap` and `createImageBitmap`: canvas-module classes outside `AppHandle`,
  its options and the components; a Go `CanvasContext` draws a mounted `<canvas>` or an `onDraw`
  list, and `GetImageData` reads a mounted one.
- A plugin's `ctx.loadLibrary()` without a path: its library comes from package.json `tarve.native` or
  what `tarve build` embeds, npm packaging a Go module has not; `PluginContext.LoadLibrary` takes a
  path, or one per `PluginTargets` entry. `loadPlugins`/`discoverPlugins` find npm packages.
- `Circle`, `Ellipse`, `Line`, `Polyline`, `Polygon` and `SvgRect` are `SvgEl("circle", …)`,
  `SvgEl("ellipse", …)` and so on.
- `DevErrorOverlay`: TypeScript exports the dev error screen as a component that takes an
  `AppErrorEvent`; a Go app reports errors as `OnError(source, err)`, and the host puts the same
  overlay up itself in dev mode (`Options.Dev`, `TARVE_DEV=1`).
- The visual inspector (`dev: { inspector: true }`, `TARVE_INSPECTOR=1`): a TypeScript window fed
  by the TypeScript reconciler's component trace (component tree, props, render counts), which the
  Go compiler does not record; `App.Inspect` returns native's snapshot of the nodes.

`App.MenuBar(items)` draws the bar in the window, as `app.menuBar` does, Edit role items (`Role`)
running `EditAction` and radio items (`Radio`) showing a dot; `MenuBarOptions{Native: true}` shows the
system menu bar on Windows; elsewhere native reports an error, as it does for TypeScript.

Source changes from earlier versions: `App.Stats` returns `AppStats` (the host's update phases in `JS`,
native's snapshot in `Native`, as `app.stats()`) instead of native's map; `App.OnEvent` returns the func
that removes the listener; `App.Debug` panics without `Options.Debug`, as `app.debug()` throws without
`debug`.

Props are named as in TSX, children follow JSX (one child, or a list):

```go
Row(Props{"gap": 10},
	Button(Props{"variant": "outline", "onClick": func() { count-- }}, "- Decrease"),
	Button(Props{"onClick": func() { count++ }}, "Increase +"))
```

`onClick` takes `func()` or `func(PointerEvent)`; `onPointerDown`, `onPointerUp`, `onPointerCancel` and
`onDoubleClick` take `func(PointerEvent)` (position, button, `ClickCount`, `PointerType`, pressure, pen tilt,
modifiers), and `onWheel` takes `func(*WheelEvent)`, whose `PreventDefault()` keeps the turn from scrolling.
`onContextMenu` takes `func(*ContextMenuEvent)` (or `func(Point)`), with `X`/`Y` in the window; it runs for a
secondary click, and for the Menu key or Shift+F10 on the focused node (with nothing focused, on the text the
page's selection ends in). When no edit menu is asked for, it runs on the nearest node that has one, from the
deepest under the pointer (or the focused node) out to those holding it, without leaving a portal or the open
modal: a secondary click on a card's label, padding or buttons reaches the card's. Its `PreventDefault()` keeps the built-in
edit menu of a text field or selectable text (Undo, Redo, Cut, Copy, Paste, Delete, Select All) shut.
A `draggable` node takes `onDragStart` (`func(DragPosition)`), `onDragMove` (`func(DragMoveEvent)`) and
`onDragEnd` (`func(DragEndEvent)`), and a drop target `onDragEnter`/`onDragLeave` (`func(source string)`) and
`onDrop` (`func(DropEvent)`), as in TypeScript.

Typing while an item of an open `DropdownMenu` or of a `VirtualList` with `typeAheadLabel` (`func(int) string`)
and `itemFocusId` (`func(int) string`) has focus moves focus to the next item whose name starts with the text,
as in TypeScript; a container's `onTypeAhead` takes `func(TypeAheadEvent)` for your own lists, and
`TypeAheadMatch` does the matching.

Handlers, renders and `Post`ed functions run on the goroutine in `app.Run()`; network work runs in
goroutines that `app.Post` their results back.

After a handler, hotkey, menu item, tray or notification click, thumbnail button, Escape or Back ran,
the app renders again. `Options{NoRenderAfterHandlers: true}` (TSX `renderAfterHandlers: false`;
`OpenWindowOptions.NoRenderAfterHandlers` overrides the opener's, which a window takes) drops that
render, so a hover that changes nothing costs no render of the whole view: the app calls `Update`
(or a component's `Rerender`) when it changes what the view shows. A text field's or value
control's edit still renders (a controlled field shows what its handler kept), as do the built-in
controls' own state (an uncontrolled `Select`, `Tooltip`, the menu bar, `DataGrid` editing, `Image`
`fallbackSrc`, `AnimatePresence`, `Overflow`, variable `VirtualList`) and a focus a component asks
for; a held click or key whose handlers changed nothing is answered at once. In TSX,
`@tarve/ui-extra`'s command components (`EditableText`, `FindBar`, `GridView`, `ShortcutRecorder`,
`SplitButton`, `Toolbar`) keep their uncontrolled state in plain variables: control their values,
or leave the option on.

On Android (`tarve build <package> --target android`) the phone services follow @tarve/core:
`app.Vibrate(200, 100, 200)`, `app.HapticFeedback("confirm")`, `app.LockOrientation("landscape")` /
`app.UnlockOrientation()`, `app.SetSystemBars(tarve.SystemBarsOptions{…})` (the bars show the app's
own pixels on every Android version, so pick `Icons` that read on them: `"light"` over a light app
does not), `app.PickMedia(…)` (the
system photo picker's `content://` URIs) and `app.ReadContent(uri)`, each returning `DeviceResult`
(`Supported` false, with `Error`, on Windows, Linux and macOS); `tarve.Viewport().SafeArea` and
`.Insets` (system bars, display cutout, keyboard), which render a view that read them again when they
move; and `app.OnOpenUrl` (protocols and App Links), `app.OnOpenFiles` (`content://` documents,
copied into the app's cache; `file://` ones are refused) and `app.OnShareReceived` (package.json
`tarve.android.shareTargets`), the launch's own replayed to listeners added later (`OpenEvent.Initial`
for links and files, `ShareReceivedEvent.Initial` for shares, as `{ initial }` in TSX). The APK declares
`VIBRATE` when a package of the app's module names `Vibrate` or `HapticFeedback`; list it in
package.json `tarve.android.permissions` when another module vibrates for the app.
`PickMedia` and `ReadContent` wait for the user: call them from a goroutine.
`app.Lifecycle()` is `"active"` while the Android activity is resumed, `"inactive"` from its pause
or start, `"background"` from its stop, from the app's start on (always `"active"` on desktops for
now); `app.OnLifecycleChange(func(state string))` hears the current state right after it is added,
then each change.

Components with an instance, refs and error boundaries follow @tarve/core: `NewComponent(setup)`
runs `setup(props)` once per instance (keyed items by key) and the `Component` it returns on every
render; in setup, `OnMount(func() func())`, `OnCleanup`, `Effect` and `Expose(props["ref"], handle)`
register with the instance (mounted children first after the render that shows it, cleaned up
children first when removed or replaced and when the app closes). `ClosestProps(t)`, called while
rendering, gives the props of the nearest instance of `t` around (a context) as they are then, in
apps rendering at once on other goroutines too: a plain read, which a `Memo` reused as it is does
not read again (nor a provider put around it or taken away: keep it rendered, a prop turning it
off). `refresh := Rerender()` in setup renders that instance again in the next render, in a
reused `Memo` too (only the memos holding it compile); calls before the render render once, do
nothing once it is removed, wait for the next render when the one rendering it panics past every
boundary, and are safe from any goroutine. A `"ref"` prop takes a
`*Ref[*Element]` (`NewRef[*Element]()`) or a `func(*Element)`; the `*Element` (`Focus`, `Blur`,
`Measure`, `ScrollIntoView`, `ScrollTo`, `ScrollToItem`, `Media`) is set once the node is on screen and
cleared once it is gone. A render passing another func is another ref, as in React (the old one gets
nil, the new one the element): make the callback once, in setup or outside the view, not in it.
`ErrorBoundary(Props{"fallback": func(err error, reset func()) Child{…}}, kids…)` recovers a panic of
its children's render, setup, effects, `OnMount` or ref callbacks and shows the fallback (its own
instances; the failing subtree's later panics are absorbed and it mounts no more); handler panics
still go to `OnError`. `NewSignal`, `NewComputed`, `Effect` and `Batch` are the
signals of @tarve/core for the app's own logic: a Go view is not bound to them node by node, it
renders again on `Update`.

The app's lifecycle is @tarve/core's: `app.Quit()` asks every `app.OnQuitRequest(func(r *tarve.QuitRequest))`
handler (`r.Reason` is `"app"`, `"signal"` or `"relaunch"`; `r.PreventDefault()` keeps the app) and
then quits; `Options{KeepRunning: true}` (Windows, Linux) leaves the app running when its window
closes (`Show`/`Activate` open it again) and `app.OnLastWindowClosed(func())` hears it close;
`app.OnSessionEnd(func(tarve.SessionEnd))` (Windows, Linux) hears the OS end the session, which
waits until the handlers returned (save there; Windows waits 4 s at most, and native requests such as
`app.Request` are answered meanwhile, ahead of input that came before them), then the app quits;
`SessionEnd.Expired` closes when the hold ran out, and a request native has not answered by the time
the app quits fails. `app.Relaunch(tarve.RelaunchOptions{Cleanup: …})`
(Windows, Linux) quits, and once `Run`'s app finished, runs `Cleanup` (one that panics is reported and
the relaunch goes on), releases the single-instance lock and starts the program again with the same
arguments, from the directory it started in (on Linux a program whose file is gone, as `go run`'s,
through /proc/self/exe); `Closed()` closes then, and `Run` returns nil, and the old process ends as
`main` returns (it returns an error on macOS and Android, before anything quits; `Run` returns the error
of a start that failed). A stop signal during the relaunch, or an error that ended the app (which `Run`
returns), lets `Cleanup` run and starts nothing; after a stop signal that quit the app, `Relaunch`
returns false, and `Cleanup` runs all the same. `Closed()` closes after `Cleanup` and the components'
`OnCleanup`: one that waits for it never returns. `Quit` on an app that already closes or has closed
returns true without asking.

While `app.Run()` runs, Ctrl+C and SIGTERM (on Windows Ctrl+C, Ctrl+Break and the console's close)
ask the app to quit as `app.Quit()` does: unless an `OnQuitRequest` handler keeps it, `Run` returns nil
and the program ends when `main` returns. A second signal exits at once with 128 + its number (130 for
Ctrl+C or, on Windows, Ctrl+Break), also after a handler kept the app; one within 100 ms of the first
is a copy of it (npm passing Ctrl+C on), not a second.

## Updates

A Go app updates itself from the same signed `latest.json` `tarve release` writes, as @tarve/core's
updater does, through the package `github.com/omarcosr/tarve/go/tarve/updates` (an app that does
not import it links none of it and runs nothing of it at startup):
`CheckForUpdate(CheckForUpdateOptions{URL, PublicKey, CurrentVersion})` verifies the
Ed25519 signature and returns the newer release for `UpdatePlatform()`, `DownloadUpdate` rebuilds
it from a binary delta of the installed executable (`tarve release --delta-from`) when there is one
and falls back to the whole file when the delta is missing or its result fails the SHA-256 check,
and `InstallUpdate(file, InstallUpdateOptions{Rollback: true})` swaps the executable and restarts
through a watchdog (PowerShell on Windows, `/bin/sh` on Linux) that, when the new version exits
with an error, cannot start or does not call `ConfirmUpdate()` within `RollbackTimeout` (30 s by
default, whole milliseconds), stops it and every process it started (a job object on Windows; on
Linux a user systemd scope, else its process group), ends every other process of the same user
still running it (on Windows those started before the restore began), and puts the previous
version back; the failed build is then not offered again. A process of another user, or one the
watchdog may not open, it neither sees nor ends; while putting the previous version back fails (on
Windows such a process or a handle without delete sharing keeps the file; on Linux the rename
itself fails), the watchdog keeps its lock and heartbeat and tries again. The trial files and the
watchdog script are the ones @tarve/core writes, byte for byte, with the same rules: only the
process on trial confirms (the package takes `TARVE_UPDATE_TRIAL` out of the environment when it
loads), no install or cleanup touches a pending trial, one watchdog holds a trial
(`<exe>.update-lock`, checked with a shared lock), a start while it runs hands its arguments to it
and exits with 0, and the watchdog starts it once the trial is decided with the watchdog's
environment, without a console or standard streams, not elevated, its exit code unseen (a launch
handed to a watchdog that is stopped starts with the next one, or goes with a trial that ends), and
a trial whose watchdog is gone is picked up by the next start with that start's arguments, or ended
with a message on stderr when no watchdog can start. With no trial pending that check is a file lookup
when the package loads (Windows and Linux), but importing the package also initialises `net/http`,
`crypto/tls` and `os/exec`: package initialisation took 3.3 ms instead of 1.3 ms (mean of 60
starts on Windows) in an app that imports it.
Go executables carry no version of their own, so pass `CurrentVersion`. Rollback returns an error
on macOS, on Linux without `flock` and `setsid`, and on Windows where PowerShell is in Constrained
Language mode. `go test ./tarve/updates` releases with the TypeScript `tarve release` (through bun)
and updates, falls back and rolls back against it.

```go
import "github.com/omarcosr/tarve/go/tarve/updates"

updates.ConfirmUpdate()
if update, err := updates.CheckForUpdate(updates.CheckForUpdateOptions{URL: url, PublicKey: key, CurrentVersion: "1.2.0"}); err == nil && update != nil {
	if file, err := updates.DownloadUpdate(update, updates.DownloadUpdateOptions{}); err == nil {
		err = updates.InstallUpdate(file, updates.InstallUpdateOptions{Rollback: true}) // exits on success
	}
}
```

`go test ./...` renders the counter and `go/parity/fixtures.tsx` views in Go and in TypeScript
(`go/parity/dump.tsx`, through bun) over their states and handler sequences and requires identical
native documents.

## Where Go is faster

- Unchanged nodes are reused from the last render, so the diff only looks at the nodes compiled anew
  (and the ones native edited): 0 ms instead of ~3 ms for 2,000 rows.
- Lists of 256+ plain elements compile on all cores; caches are per goroutine and merged after.
- Styles are interned: equal styles share one object, compared by pointer and encoded to JSON once.

## Go vs TypeScript

```
bun go/bench/compare.ts updates auto 3   # scene: empty | fixed | updates
go test ./tarve -bench .                 # one update of 2,000 rows, without a window
```
