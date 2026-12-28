# winit 0.30.13, patched for Tarve

The crates.io release of winit 0.30.13 (git e9809ef54b18499bb4f2cac945719ecc2a61061b), unchanged
but for the lines below, all in Windows-only files: Android, Linux, macOS and the WebAssembly
build compile the same code as upstream. `docs/`, `FEATURES.md` and upstream's `Cargo.lock` are
left out; nothing builds from them. Every change is listed below by line; the added functions, the
handler's `RefCell` and the two skipped calls carry a "Tarve patch" comment in the source.

Why: opening a window on Windows spent ~9.7 ms in window creation and ~2.3 ms in showing it before
its first frame could be presented. Three parts of that need not come before the first frame.
Measured on the Rust counter (warm, median of 30 in alternating rounds, first presented frame since
process creation): 44.0 → 33.7 ms; window creation 9.7 → 2.0 ms, accessibility 2.3 → 0.5 ms,
showing 2.3 → 1.6 ms; memory at rest 76.5 → 74.7 MB private, two threads fewer. The probe before
it measured 63.7 → 56.5 ms for TypeScript (txiki) and 47.5 → 39.8 ms for Go.

## 1. The drop target can be registered after the window is created

With `with_drag_and_drop(true)` (the default) winit runs `OleInitialize` and `RegisterDragDrop`
while it creates the window: ~5.5 ms (OLE's first marshalling in the process, the drop target's
registration) and ~1 ms more for UI Automation's start, which costs more on a thread OLE already
made an apartment. Tarve creates its windows with `with_drag_and_drop(false)` and registers the
same drop target, winit's `FileDropHandler`, right after the window's first frame, or at once
when that frame cannot be prepared, so that the thread is OLE's apartment before any command runs
(native/src/runtime/system_drag.rs, `register_drop_target`). The events (`HoveredFile`,
`DroppedFile`, `HoveredFileCancelled`) are the same.

- `src/platform/windows.rs` 276–282: `WindowExtWindows::register_file_drop`, documented.
- `src/platform/windows.rs` 384–388: its implementation for `Window`.
- `src/platform_impl/windows/event_loop.rs` 5: `RefCell` imported.
- `src/platform_impl/windows/event_loop.rs` 122–123: `WindowData::_file_drop_handler` is a
  `RefCell<Option<FileDropHandler>>`, so that a handler can be stored after creation.
- `src/platform_impl/windows/window.rs` 3: `RefCell` imported.
- `src/platform_impl/windows/window.rs` 984–1000: `Window::register_file_drop`: on the window's
  thread (`execute_in_thread`, as `set_visible`), registers the handler unless the window has one;
  nothing once the window is destroyed (its `GWL_USERDATA` is null then).
- `src/platform_impl/windows/window.rs` 1184–1195 (`InitData::create_window_data`): the window
  data is made first, then, for `drag_and_drop`, the handler registered by the function below
  instead of inline (upstream 1167–1200, 1204, 1207).
- `src/platform_impl/windows/window.rs` 1493–1525: `register_file_drop`, upstream's inline code
  moved into a function, unchanged: the same `OleInitialize` panics on `OLE_E_WRONGCOMPOBJ` and
  `RPC_E_CHANGED_MODE`, the same `assert_eq!` on `RegisterDragDrop`'s `S_OK`.

## 2. No `ITaskbarList` call for a window the shell gives a taskbar button

winit called `set_skip_taskbar(skip)` for every window it created: COM initialized on the thread,
`CoCreateInstance(CLSID_TaskbarList)`, `HrInit` and `AddTab` (~1.1 ms, ~2 ms when it is the first
COM use on the thread). A window winit gives `WS_EX_APPWINDOW` (`ON_TASKBAR`: neither owned nor a
child) gets its button from the shell as it shows, so the call is left out for it when it does not
skip the taskbar. An owned or child window is still added and a skip-taskbar window still removed;
`set_skip_taskbar` later and the `TaskbarCreated` message (Explorer restarted) are unchanged. Tarve
adds a window to the taskbar itself before making it a tool window (`allWorkspaces`,
native/src/runtime/os_window.rs, `set_all_workspaces`), as winit had done when creating it.

- `src/platform_impl/windows/window.rs` 1237–1244 (`InitData::on_create`): the call, upstream
  1249, made only for `skip_taskbar` or a window without `ON_TASKBAR`.

## 3. A window that is only shown keeps its styles and frame

`set_visible(true)` showed the window, then wrote its styles again (`SetWindowLongW`) and
recomputed its frame (`SetWindowPos` with `SWP_FRAMECHANGED`), ~1.1 ms before the first frame.
When becoming visible is the only change, the styles are the ones written while the window was
hidden (every change of its flags writes them) and `ShowWindow` has set `WS_VISIBLE`, so both are
left out. A minimized, maximized or full screen window keeps winit's path (the `SetWindowPos`
activates a full screen window above the taskbar), and so does hiding.

- `src/platform_impl/windows/window_state.rs` 398–411 (`WindowFlags::apply_diff`): `shown_only`,
  and the block that writes the styles skipped for it (upstream 398).

## Tests

native/src/runtime/window_open_tests.rs: the drop targets of the main, a second, a hidden then
shown and an owned window, and of a window whose first frame fails, before the turn's first
command; a file dropped through the registered `IDropTarget` reaching the app;
the `ITaskbarList` calls for owned, skip-taskbar and tool windows and a skip-taskbar change later
(against a stand-in taskbar list); shown, decorated-then-undecorated, minimized, maximized, full
screen and hidden-again windows against winit's own style and frame writing.
