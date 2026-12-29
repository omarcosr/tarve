//! Opening windows with native/vendor/winit's changes (TARVE-PATCH.md): the file drop target
//! registered after the first frame, the taskbar buttons winit no longer adds itself, and a window
//! shown keeping the styles and frame it was given hidden; and the CPU renderer's frames, which it
//! draws into the window's bitmap. Each case runs in a process of its own
//! (winit allows one event loop per process), on a desktop of its own: its windows show nowhere the
//! user looks and take no focus.
use super::{App, EventSink, Host};
use crate::protocol::Command;
use crate::renderer::{CHECKED_REDRAWS, NEW_FRAMES, PANIC_BACKGROUND, PANICS_LEFT};
use serde_json::{Value, json};
use std::cell::Cell;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{POINTL, RPC_E_CHANGED_MODE, S_OK};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject,
    CoRevokeClassObject, IBindCtx, IClassFactory, IClassFactory_Impl, IDataObject,
    REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, IDropTarget};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::{
    BHID_DataObject, IShellItem, ITaskbarList, ITaskbarList_Impl, SHCreateItemFromParsingName,
    TaskbarList,
};
use windows::core::{BOOL, GUID, IUnknown, Interface, PCWSTR, Ref, implement};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetPropW, GetWindowLongW,
    GetWindowRect, IsIconic, IsWindowVisible, IsZoomed, MSG, PM_REMOVE, PeekMessageW,
    SWP_FRAMECHANGED, TranslateMessage, WINDOWPOS, WM_STYLECHANGING, WM_WINDOWPOSCHANGING,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use winit::event_loop::EventLoop;
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::platform::windows::{EventLoopBuilderExtWindows, WindowExtWindows};

/// Runs `test`, one of the `#[ignore]` cases below, in a process of its own.
fn alone(test: &str) {
    alone_with(test, &[]);
}

/// `alone`, with `vars` set in the test's process.
fn alone_with(test: &str, vars: &[(&str, &str)]) {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("runtime::window_open_tests::{test}"),
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("TARVE_BACKGROUND", "1")
        .envs(vars.iter().copied())
        .output()
        .unwrap();
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    assert!(
        child.status.success() && output.contains("1 passed"),
        "{output}"
    );
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        mode: *const core::ffi::c_void,
        flags: u32,
        access: u32,
        attributes: *const core::ffi::c_void,
    ) -> *mut core::ffi::c_void;
    fn SetThreadDesktop(desktop: *mut core::ffi::c_void) -> i32;
}

/// Moves the test's thread, which has no window yet, to a desktop of its own.
fn own_desktop() {
    const GENERIC_ALL: u32 = 0x1000_0000;
    let name: Vec<u16> = format!("TarveWindowOpenTest{}\0", std::process::id())
        .encode_utf16()
        .collect();
    let (no_device, no_mode, no_attributes) =
        (std::ptr::null(), std::ptr::null(), std::ptr::null());
    let desktop = unsafe {
        CreateDesktopW(
            name.as_ptr(),
            no_device,
            no_mode,
            0,
            GENERIC_ALL,
            no_attributes,
        )
    };
    assert!(
        !desktop.is_null(),
        "CreateDesktopW: {}",
        std::io::Error::last_os_error()
    );
    assert_ne!(
        unsafe { SetThreadDesktop(desktop) },
        0,
        "SetThreadDesktop: {}",
        std::io::Error::last_os_error()
    );
}

fn document(window: Value) -> crate::protocol::Document {
    let mut options = json!({
        "title": "open", "width": 240, "height": 160, "minWidth": 50, "minHeight": 50,
        "background": "#101418"
    });
    options
        .as_object_mut()
        .unwrap()
        .extend(window.as_object().unwrap().clone());
    serde_json::from_value(json!({
        "version": crate::protocol::VERSION, "renderer": "cpu", "window": options,
        "root": {"id": "root", "kind": "window", "style": {}, "children": []}
    }))
    .expect("document")
}

fn hwnd_of(app: &App) -> Option<HWND> {
    Some(super::activation::window_key(app.window.as_deref()?)? as HWND)
}

fn visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) != 0 }
}

/// The app on its event loop, as `run_app` drives it.
struct Opened {
    event_loop: EventLoop<Command>,
    host: Host,
    events: Arc<crate::bridge::Events>,
    seen: Vec<Value>,
}

impl Opened {
    /// The app, its main window opened with `window` (its document's window options).
    fn new(window: Value) -> Self {
        let mut opened = Self::before_its_window(window);
        opened.until("the main window shows", |opened| {
            opened.hwnd("main").is_some_and(visible)
        });
        opened
    }

    /// The app, its loop not yet run: no window yet.
    fn before_its_window(window: Value) -> Self {
        let event_loop = EventLoop::<Command>::with_user_event()
            .with_any_thread(true)
            .build()
            .expect("event loop");
        let events = Arc::new(crate::bridge::Events::new(false).expect("wake pipe"));
        let main = App::new(
            document(window),
            EventSink {
                events: events.clone(),
                window: None,
            },
            event_loop.create_proxy(),
            crate::stats::MemoryStages::default(),
            true,
        );
        let host = Host {
            main,
            others: Vec::new(),
            windows_open: true,
            occlusion: None,
            held_blur: None,
            collection_owed: false,
        };
        Self {
            event_loop,
            host,
            events,
            seen: Vec::new(),
        }
    }

    fn hwnd(&self, id: &str) -> Option<HWND> {
        if id == "main" {
            return hwnd_of(&self.host.main);
        }
        let (_, app) = self.host.others.iter().find(|(key, _)| key == id)?;
        hwnd_of(app)
    }

    /// Runs the loop until `done`, keeping the app's events in `seen`.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.seen.extend(self.events.take_json(Duration::ZERO));
            if done(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "waited too long for {what}: {:?}",
                self.seen
            );
            self.event_loop
                .pump_app_events(Some(Duration::from_millis(10)), &mut self.host);
        }
    }

    /// Opens window `id` with `window` (its document's window options), once its window exists.
    fn open(&mut self, id: &str, window: Value) -> HWND {
        self.event_loop
            .create_proxy()
            .send_event(Command::OpenWindow {
                window: id.into(),
                document: Box::new(document(window)),
            })
            .expect("event loop");
        self.until(id, |opened| opened.hwnd(id).is_some());
        self.hwnd(id).unwrap()
    }
}

/// The drop target registered for `hwnd` (OLE keeps it in this window property).
fn drop_target(hwnd: HWND) -> Option<IDropTarget> {
    let name: Vec<u16> = "OleDropTargetInterface\0".encode_utf16().collect();
    let raw = unsafe { GetPropW(hwnd, name.as_ptr()) };
    unsafe { IDropTarget::from_raw_borrowed(&raw) }.cloned()
}

#[test]
fn every_window_gets_its_drop_target_after_its_first_frame() {
    alone("drop_targets_of_the_app_s_windows");
}

#[test]
#[ignore = "run by every_window_gets_its_drop_target_after_its_first_frame: one event loop per process"]
fn drop_targets_of_the_app_s_windows() {
    own_desktop();
    let mut app = Opened::new(json!({}));
    let main = app.hwnd("main").unwrap();
    let second = app.open("second", json!({}));
    app.until("the second window shows", |_| visible(second));
    let hidden = app.open("hidden", json!({"visible": false}));
    // Registered as its window was made, hidden.
    let hidden_while_hidden = drop_target(hidden).is_some();
    app.event_loop
        .create_proxy()
        .send_event(Command::ToWindow {
            window: "hidden".into(),
            command: Box::new(Command::Window {
                action: "show".into(),
                activate: false,
            }),
        })
        .expect("event loop");
    app.until("the hidden window shows", |_| visible(hidden));
    let owned = app.open("owned", json!({"owner": "main"}));
    app.until("the owned window shows", |_| visible(owned));
    let registered = [main, second, hidden, owned].map(|hwnd| drop_target(hwnd).is_some());
    assert_eq!(
        (registered, hidden_while_hidden),
        ([true; 4], true),
        "drop targets of the main, second, hidden then shown and owned windows (and of the hidden one while hidden)"
    );
}

thread_local! {
    /// The next `App::prepare` on this thread fails as on a lost device (`RecoverDevice`).
    pub(super) static PREPARE_LOSES_DEVICE: Cell<bool> = const { Cell::new(false) };
}

/// The app in the turn that makes its window, a command sent meanwhile (as the app's thread sends
/// them) handled before the loop first waits, entering the multithreaded apartment first, as
/// notification.rs (`show`) and smtc.rs (`SystemMedia::new`) do.
struct CommandEntersMta<'a> {
    host: &'a mut Host,
    proxy: winit::event_loop::EventLoopProxy<Command>,
    waited: bool,
    /// At the first command: whether the loop had waited, whether the main window had its drop
    /// target, and what `RoInitialize(RO_INIT_MULTITHREADED)` answered.
    first_command: Option<(bool, bool, windows::core::HRESULT)>,
}

impl winit::application::ApplicationHandler<Command> for CommandEntersMta<'_> {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.proxy
            .send_event(Command::DragWake)
            .expect("event loop");
        self.host.resumed(event_loop);
        // What anything in `resumed` that pumps messages does (a call into another apartment,
        // a modal loop): winit keeps the command and hands it over as `resumed` returns, before
        // the loop waits.
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    fn suspended(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.host.suspended(event_loop);
    }
    fn exiting(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.host.exiting(event_loop);
    }
    fn about_to_wait(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        self.waited = true;
        self.host.about_to_wait(event_loop);
    }
    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        self.host.window_event(event_loop, id, event);
    }
    fn user_event(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, command: Command) {
        if self.first_command.is_none() {
            let registered =
                hwnd_of(&self.host.main).is_some_and(|hwnd| drop_target(hwnd).is_some());
            let entered = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            self.first_command = Some((
                self.waited,
                registered,
                entered.map_or_else(|error| error.code(), |()| S_OK),
            ));
        }
        self.host.user_event(event_loop, command);
    }
}

#[test]
fn a_window_whose_first_frame_fails_has_its_drop_target_before_any_command() {
    alone("first_frame_failing");
}

#[test]
#[ignore = "run by a_window_whose_first_frame_fails_has_its_drop_target_before_any_command: one event loop per process"]
fn first_frame_failing() {
    own_desktop();
    PREPARE_LOSES_DEVICE.set(true);
    let mut app = Opened::before_its_window(json!({}));
    let mut turn = CommandEntersMta {
        host: &mut app.host,
        proxy: app.event_loop.create_proxy(),
        waited: false,
        first_command: None,
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while turn.first_command.is_none() || !turn.waited {
        assert!(Instant::now() < deadline, "waited too long for the command");
        app.event_loop
            .pump_app_events(Some(Duration::from_millis(10)), &mut turn);
    }
    let first_command = turn.first_command;
    app.until("the device made again", |opened| {
        matches!(opened.host.main.graphics, super::GraphicsState::Ready(_))
    });
    let registered = app.hwnd("main").and_then(drop_target).is_some();
    assert!(!PREPARE_LOSES_DEVICE.get(), "the first frame failed");
    assert_eq!(
        (first_command, registered),
        (Some((false, true, RPC_E_CHANGED_MODE)), true),
        "the command came before the loop waited, the drop target before it (the thread in OLE's \
         apartment, which the command takes), and it stays"
    );
}

#[test]
fn a_file_dropped_on_a_window_reaches_the_app() {
    alone("dropping_a_file");
}

#[test]
#[ignore = "run by a_file_dropped_on_a_window_reaches_the_app: one event loop per process"]
fn dropping_a_file() {
    own_desktop();
    let file = std::env::temp_dir().join(format!("tarve-drop-{}.txt", std::process::id()));
    std::fs::write(&file, "dropped").unwrap();
    let mut app = Opened::new(json!({}));
    let target = drop_target(app.hwnd("main").unwrap()).expect("the window's drop target");
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // What a file dragged from Explorer carries: the shell's data object for it.
    let path: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
    let item: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None::<&IBindCtx>) }
            .expect("the file's shell item");
    let data: IDataObject =
        unsafe { item.BindToHandler(None::<&IBindCtx>, &BHID_DataObject) }.expect("its data");
    let point = POINTL { x: 0, y: 0 };
    let mut effect = DROPEFFECT_COPY;
    unsafe { target.DragEnter(&data, MK_LBUTTON, point, &mut effect) }.expect("DragEnter");
    let over = effect;
    unsafe { target.Drop(&data, MK_LBUTTON, point, &mut effect) }.expect("Drop");
    app.until("the drop", |opened| {
        opened.seen.iter().any(|event| event["type"] == "fileDrop")
    });
    let _ = std::fs::remove_file(&file);
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let drops: Vec<&Value> = app
        .seen
        .iter()
        .filter(|event| event["type"] == "fileDrop")
        .collect();
    assert_eq!(over, DROPEFFECT_COPY, "a file over the window is copied");
    assert_eq!(drops.len(), 1, "{drops:?}");
    let paths = drops[0]["paths"].as_array().expect("paths");
    assert!(
        paths.len() == 1 && paths[0].as_str().is_some_and(|path| path.ends_with(&name)),
        "{drops:?}"
    );
}

#[test]
fn a_service_command_whose_slot_is_empty_fails_naming_its_installer() {
    alone_with(
        "service_slot_empty",
        &[(crate::image_codecs::EMPTY_IN_TESTS, "1")],
    );
}

#[test]
#[ignore = "run by a_service_command_whose_slot_is_empty_fails_naming_its_installer: one event loop per process"]
fn service_slot_empty() {
    own_desktop();
    let mut app = Opened::new(json!({}));
    let ask = |app: &Opened| {
        let check =
            br#"{"type":"permissions","action":"check","permissions":["CAMERA"],"requestId":"p"}"#;
        let command = Command::from_json(check).expect("permissions");
        app.event_loop
            .create_proxy()
            .send_event(command)
            .expect("event loop");
    };
    let refusals = |opened: &Opened| -> Vec<Value> {
        opened
            .seen
            .iter()
            .filter(|event| {
                event["type"] == "error"
                    && event["message"]
                        .as_str()
                        .is_some_and(|message| message.contains("not installed"))
            })
            .cloned()
            .collect()
    };
    ask(&app);
    app.until("the error", |opened| !refusals(opened).is_empty());
    let errors = refusals(&app);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(
        errors[0]["message"],
        "the phone's services: not installed in this app; call tarve::host::install_device(), which tarve's API for them calls"
    );
    assert!(
        !app.seen.iter().any(|event| event["type"] == "permissions"),
        "nothing answered it"
    );
    // What tarve's `check_permissions` calls first.
    super::services::install_device();
    ask(&app);
    app.until("the answer", |opened| {
        opened
            .seen
            .iter()
            .any(|event| event["type"] == "permissions")
    });
    let answer = app.seen.iter().find(|event| event["type"] == "permissions");
    assert_eq!(
        answer.unwrap()["results"]["CAMERA"],
        "granted",
        "{answer:?}"
    );
}

/// The main window's (or, with `window`, another window's) tree: two boxes, the second `color`.
fn boxes(window: Option<&str>, color: &str) -> Command {
    let root = format!(
        r##"{{"id":"root","kind":"window","style":{{}},"children":[
            {{"id":"a","kind":"view","style":{{"width":40,"height":30,"background":"#ff0000"}},"children":[]}},
            {{"id":"b","kind":"view","style":{{"width":40,"height":30,"background":"{color}"}},"children":[]}}]}}"##
    );
    let update = format!(r#"{{"type":"update","root":{root}}}"#);
    let command = Command::from_json(update.as_bytes()).expect("update");
    match window {
        Some(window) => Command::ToWindow {
            window: window.into(),
            command: Box::new(command),
        },
        None => command,
    }
}

/// Sends the main window's (or, with `window`, another window's) `boxes`; then runs the loop until
/// a partial redraw was found equal to a whole one.
fn redrawn(app: &mut Opened, what: &str, window: Option<&str>, color: &str) {
    let checked = CHECKED_REDRAWS.load(Relaxed);
    app.event_loop
        .create_proxy()
        .send_event(boxes(window, color))
        .expect("event loop");
    app.until(what, |opened| {
        CHECKED_REDRAWS.load(Relaxed) > checked || !failures(opened).is_empty()
    });
    assert_eq!(failures(app), Vec::<String>::new(), "{what}");
}

/// The errors that ended the app's windows (a partial redraw unlike a whole one among them).
fn failures(app: &Opened) -> Vec<String> {
    std::iter::once(&app.host.main)
        .chain(app.host.others.iter().map(|(_, other)| other))
        .filter_map(|window| window.fatal.clone())
        .collect()
}

#[test]
fn cpu_windows_draw_their_frames_into_their_bitmaps() {
    alone_with("cpu_frames", &[("TARVE_CPU_DAMAGE_CHECK", "1")]);
}

#[test]
#[ignore = "run by cpu_windows_draw_their_frames_into_their_bitmaps: one event loop per process"]
fn cpu_frames() {
    own_desktop();
    let mut app = Opened::new(json!({}));
    // A partial redraw draws over the frame kept in the window's bitmap.
    redrawn(&mut app, "the boxes drawn", None, "#00ff00");
    redrawn(&mut app, "the second box recoloured", None, "#0000ff");
    // A new size (none a scale factor gives 240 × 160) makes a new bitmap, drawn whole, and partial
    // redraws go on in it.
    let new_frames = NEW_FRAMES.load(Relaxed);
    let window = app.host.main.window.clone().unwrap();
    let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(333, 222));
    app.until("the resized window drawn whole", |_| {
        NEW_FRAMES.load(Relaxed) > new_frames
    });
    redrawn(
        &mut app,
        "the resized window's box recoloured",
        None,
        "#ffff00",
    );
    // A second window has a bitmap of its own, and leaves the main window's as it was.
    let new_frames = NEW_FRAMES.load(Relaxed);
    app.open("second", json!({}));
    app.until("the second window drawn whole", |_| {
        NEW_FRAMES.load(Relaxed) > new_frames
    });
    redrawn(
        &mut app,
        "the second window's boxes drawn",
        Some("second"),
        "#00ff00",
    );
    redrawn(
        &mut app,
        "the second window's box recoloured",
        Some("second"),
        "#0000ff",
    );
    redrawn(
        &mut app,
        "the main window's box recoloured",
        None,
        "#00ffff",
    );
    assert_eq!(failures(&app), Vec::<String>::new());
}

/// The graphics generation of the main window (or of `window`), one more each time they are made
/// again; none while they are not ready.
fn generation(app: &Opened, window: Option<&str>) -> Option<u64> {
    let app = match window {
        None => &app.host.main,
        Some(id) => &app.host.others.iter().find(|(key, _)| key == id)?.1,
    };
    match &app.graphics {
        super::GraphicsState::Ready(graphics) => Some(graphics.generation()),
        _ => None,
    }
}

/// The main window's (or `window`'s) next frame, on `background`, panics on its raster thread;
/// runs the loop until its graphics were made again and drew a frame whole.
fn drawn_again(app: &mut Opened, window: Option<&str>, background: [u8; 4], color: &str) {
    let before = generation(app, window).expect("the window's graphics");
    let new_frames = NEW_FRAMES.load(Relaxed);
    PANIC_BACKGROUND.store(u32::from_le_bytes(background), Relaxed);
    PANICS_LEFT.store(1, Relaxed);
    app.event_loop
        .create_proxy()
        .send_event(boxes(window, color))
        .expect("event loop");
    app.until("the window drawn again after the panic", |opened| {
        (generation(opened, window).is_some_and(|now| now > before)
            && NEW_FRAMES.load(Relaxed) > new_frames)
            || !failures(opened).is_empty()
    });
    assert_eq!(
        (failures(app), PANICS_LEFT.load(Relaxed)),
        (Vec::<String>::new(), 0),
        "the frame panicked and the window went on"
    );
}

#[test]
fn a_panic_on_a_cpu_raster_thread_leaves_the_windows_usable() {
    alone_with("raster_panics", &[("TARVE_CPU_DAMAGE_CHECK", "1")]);
}

#[test]
#[ignore = "run by a_panic_on_a_cpu_raster_thread_leaves_the_windows_usable: one event loop per process"]
fn raster_panics() {
    own_desktop();
    // A thread waiting for ever fails the test instead of holding it.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(90));
        let _ = writeln!(std::io::stderr(), "the windows' thread is stuck");
        std::process::exit(1);
    });
    let mut app = Opened::new(json!({}));
    redrawn(&mut app, "the main window's boxes drawn", None, "#00ff00");
    // One window: its graphics are made again after the panic, and its next frames draw as before.
    drawn_again(&mut app, None, [0x10, 0x14, 0x18, 0xff], "#ffff00");
    redrawn(&mut app, "the main window's next frame", None, "#0000ff");
    // Two windows: the second's panic leaves the main window's graphics alone.
    let new_frames = NEW_FRAMES.load(Relaxed);
    app.open("second", json!({"background": "#203040"}));
    app.until("the second window drawn whole", |_| {
        NEW_FRAMES.load(Relaxed) > new_frames
    });
    redrawn(
        &mut app,
        "the second window drawn",
        Some("second"),
        "#00ff00",
    );
    let main = generation(&app, None);
    drawn_again(
        &mut app,
        Some("second"),
        [0x20, 0x30, 0x40, 0xff],
        "#ffff00",
    );
    redrawn(
        &mut app,
        "the second window's next frame",
        Some("second"),
        "#0000ff",
    );
    redrawn(&mut app, "the main window's next frame", None, "#ff00ff");
    assert_eq!(
        generation(&app, None),
        main,
        "the main window kept its graphics"
    );
    // The window closes after it.
    app.event_loop
        .create_proxy()
        .send_event(Command::ToWindow {
            window: "second".into(),
            command: Box::new(Command::Close),
        })
        .expect("event loop");
    app.until("the second window closed", |opened| {
        opened.hwnd("second").is_none()
    });
    // A window whose every frame panics fails with the panic's message; the other goes on.
    app.open("third", json!({"background": "#203040"}));
    PANICS_LEFT.store(usize::MAX, Relaxed);
    app.event_loop
        .create_proxy()
        .send_event(boxes(Some("third"), "#00ff00"))
        .expect("event loop");
    let fatal = |opened: &Opened| {
        opened
            .seen
            .iter()
            .find(|event| event["type"] == "error" && event["fatal"] == true)
            .and_then(|event| event["message"].as_str().map(str::to_owned))
    };
    app.until("the third window failed", |opened| {
        fatal(opened).is_some() && opened.hwnd("third").is_none()
    });
    PANICS_LEFT.store(0, Relaxed);
    let message = fatal(&app).unwrap();
    assert!(message.contains("raster test panic"), "{message}");
    redrawn(&mut app, "the main window after it", None, "#00ffff");
    // The app closes after it.
    app.event_loop
        .create_proxy()
        .send_event(Command::Close)
        .expect("event loop");
    let deadline = Instant::now() + Duration::from_secs(10);
    let closed = loop {
        if let PumpStatus::Exit(code) = app
            .event_loop
            .pump_app_events(Some(Duration::from_millis(10)), &mut app.host)
        {
            break code;
        }
        assert!(Instant::now() < deadline, "the app did not close");
    };
    assert_eq!((closed, failures(&app)), (0, Vec::<String>::new()));
}

/// `ITaskbarList` calls, by kind and window, and whether the window was a tool window then.
type TaskbarCalls = Arc<Mutex<Vec<(&'static str, usize, bool)>>>;

/// Stands in for the shell's taskbar list (`CLSID_TaskbarList`), noting what it is asked.
#[implement(ITaskbarList)]
struct Taskbar(TaskbarCalls);

impl Taskbar_Impl {
    fn note(&self, call: &'static str, hwnd: windows::Win32::Foundation::HWND) {
        let tool = unsafe { GetWindowLongW(hwnd.0, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW != 0;
        self.0.lock().unwrap().push((call, hwnd.0 as usize, tool));
    }
}

impl ITaskbarList_Impl for Taskbar_Impl {
    fn HrInit(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn AddTab(&self, hwnd: windows::Win32::Foundation::HWND) -> windows::core::Result<()> {
        self.note("AddTab", hwnd);
        Ok(())
    }
    fn DeleteTab(&self, hwnd: windows::Win32::Foundation::HWND) -> windows::core::Result<()> {
        self.note("DeleteTab", hwnd);
        Ok(())
    }
    fn ActivateTab(&self, _: windows::Win32::Foundation::HWND) -> windows::core::Result<()> {
        Ok(())
    }
    fn SetActiveAlt(&self, _: windows::Win32::Foundation::HWND) -> windows::core::Result<()> {
        Ok(())
    }
}

#[implement(IClassFactory)]
struct TaskbarFactory(TaskbarCalls);

impl IClassFactory_Impl for TaskbarFactory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut core::ffi::c_void,
    ) -> windows::core::Result<()> {
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(windows::Win32::Foundation::CLASS_E_NOAGGREGATION.into());
        }
        let taskbar: ITaskbarList = Taskbar(self.0.clone()).into();
        unsafe { taskbar.query(iid, object) }.ok()
    }
    fn LockServer(&self, _: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

#[test]
fn taskbar_buttons_come_as_before() {
    alone("taskbar_list_calls");
}

#[test]
#[ignore = "run by taskbar_buttons_come_as_before: one event loop per process"]
fn taskbar_list_calls() {
    own_desktop();
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let calls = TaskbarCalls::default();
    let factory: IClassFactory = TaskbarFactory(calls.clone()).into();
    let cookie = unsafe {
        CoRegisterClassObject(
            &TaskbarList,
            &factory,
            CLSCTX_INPROC_SERVER,
            REGCLS_MULTIPLEUSE,
        )
    }
    .expect("the taskbar list stand-in");
    let mut app = Opened::new(json!({}));
    let main = app.hwnd("main").unwrap();
    let owned = app.open("owned", json!({"owner": "main"}));
    let skip = app.open("skip", json!({"skipTaskbar": true}));
    let tool = app.open("tool", json!({"allWorkspaces": true}));
    app.until("the windows show", |_| {
        [owned, skip, tool].into_iter().all(visible)
    });
    let opened = std::mem::take(&mut *calls.lock().unwrap());
    let window = app.host.main.window.clone().unwrap();
    window.set_skip_taskbar(true);
    window.set_skip_taskbar(false);
    let later = std::mem::take(&mut *calls.lock().unwrap());
    let ex_style = |hwnd: HWND| unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    let (main_on_taskbar, tool_window) = (
        ex_style(main) & WS_EX_APPWINDOW != 0,
        ex_style(tool) & WS_EX_TOOLWINDOW != 0,
    );
    drop(app);
    unsafe { CoRevokeClassObject(cookie) }.expect("revoke");
    let [main, owned, skip, tool] = [main, owned, skip, tool].map(|hwnd| hwnd as usize);
    assert_eq!(
        opened,
        [
            ("AddTab", owned, false),
            ("DeleteTab", skip, false),
            ("AddTab", tool, false),
        ],
        "the owned window is added, the skip-taskbar one removed, the tool window added before it becomes one; the main window is the shell's"
    );
    assert_eq!(
        later,
        [("DeleteTab", main, false), ("AddTab", main, false)],
        "skipTaskbar changed later"
    );
    assert!(
        main_on_taskbar && tool_window,
        "the main window keeps WS_EX_APPWINDOW (its button), the tool window became one"
    );
}

/// Counts, through a subclass, the style rewrites and frame recomputations a window goes through.
#[derive(Default)]
struct Rewrites {
    styles: Cell<u32>,
    frames: Cell<u32>,
}

unsafe extern "system" fn count_rewrites(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    let rewrites = unsafe { &*(data as *const Rewrites) };
    match message {
        WM_STYLECHANGING => rewrites.styles.set(rewrites.styles.get() + 1),
        WM_WINDOWPOSCHANGING
            if unsafe { (*(lparam as *const WINDOWPOS)).flags } & SWP_FRAMECHANGED != 0 =>
        {
            rewrites.frames.set(rewrites.frames.get() + 1)
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// A window's styles, outer and client rectangles, and whether it shows, zoomed or minimized.
fn shape(hwnd: HWND) -> (u32, u32, [i32; 4], [i32; 2], [bool; 3]) {
    unsafe {
        let mut outer: RECT = std::mem::zeroed();
        let mut client: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut outer);
        GetClientRect(hwnd, &mut client);
        (
            GetWindowLongW(hwnd, GWL_STYLE) as u32,
            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32,
            [outer.left, outer.top, outer.right, outer.bottom],
            [client.right, client.bottom],
            [visible(hwnd), IsZoomed(hwnd) != 0, IsIconic(hwnd) != 0],
        )
    }
}

struct Idle;

impl winit::application::ApplicationHandler for Idle {
    fn resumed(&mut self, _: &winit::event_loop::ActiveEventLoop) {}
    fn window_event(
        &mut self,
        _: &winit::event_loop::ActiveEventLoop,
        _: winit::window::WindowId,
        _: winit::event::WindowEvent,
    ) {
    }
}

#[test]
fn a_shown_window_has_the_frame_winit_would_give_it() {
    alone("showing_windows");
}

#[test]
#[ignore = "run by a_shown_window_has_the_frame_winit_would_give_it: one event loop per process"]
fn showing_windows() {
    use winit::dpi::{LogicalPosition, LogicalSize};
    use winit::window::{Fullscreen, Window};
    own_desktop();
    let mut event_loop = EventLoop::builder()
        .with_any_thread(true)
        .build()
        .expect("event loop");
    let pump = |event_loop: &mut EventLoop<()>| {
        for _ in 0..3 {
            event_loop.pump_app_events(Some(Duration::from_millis(5)), &mut Idle);
        }
    };
    type Case = (&'static str, fn(&Window), bool);
    let cases: [Case; 6] = [
        ("shown", |_| {}, true),
        (
            "decorations changed while hidden",
            |window| window.set_decorations(false),
            true,
        ),
        (
            "minimized while hidden",
            |window| window.set_minimized(true),
            false,
        ),
        (
            "maximized while hidden",
            |window| window.set_maximized(true),
            false,
        ),
        (
            "full screen while hidden",
            |window| window.set_fullscreen(Some(Fullscreen::Borderless(None))),
            false,
        ),
        ("hidden again", |_| {}, false),
    ];
    let mut failures = Vec::new();
    for (case, before, kept) in cases {
        #[allow(deprecated)]
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title(case)
                    .with_inner_size(LogicalSize::new(240.0, 160.0))
                    .with_position(LogicalPosition::new(80.0, 80.0))
                    .with_visible(false)
                    .with_active(false),
            )
            .expect("window");
        let hwnd = super::activation::window_key(&window).unwrap() as HWND;
        before(&window);
        pump(&mut event_loop);
        if case == "hidden again" {
            window.set_visible(true);
            pump(&mut event_loop);
        }
        let rewrites = Rewrites::default();
        unsafe {
            SetWindowSubclass(
                hwnd,
                Some(count_rewrites),
                1,
                &rewrites as *const _ as usize,
            )
        };
        window.set_visible(case != "hidden again");
        unsafe { RemoveWindowSubclass(hwnd, Some(count_rewrites), 1) };
        pump(&mut event_loop);
        let shown = shape(hwnd);
        // winit's own path: two style changes, each written and its frame recomputed.
        let resizable = window.is_resizable();
        window.set_resizable(!resizable);
        window.set_resizable(resizable);
        pump(&mut event_loop);
        let rewritten = shape(hwnd);
        let skipped = rewrites.styles.get() == 0 && rewrites.frames.get() == 0;
        if skipped != kept || shown != rewritten || shown.4[0] != (case != "hidden again") {
            failures.push(format!(
                "{case}: kept without rewriting {skipped} (expected {kept}), shown {shown:?}, as winit writes it {rewritten:?}"
            ));
        }
    }
    assert_eq!(failures, Vec::<String>::new());
}
