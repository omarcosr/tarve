//! The operating-system services commands ask for: tray icons, notifications, the system's media
//! controls, the taskbar button, the jump list, file dialogs, app bars, dragging out, the clipboard
//! API, global hotkeys, the system's state, start at login, the file services, the share sheet,
//! location, biometrics, the secure store and the phone's services. Each sits behind a slot of its
//! own, as the image codecs do (`crate::image_codecs`): the window reaches a service's code only
//! through its slot (`App::serve`), so an app links a service only once something fills it. The
//! call that asks for a service fills its slot as it sends its command (rust/tarve's API, through
//! `crate::host`'s `install_*`), and a host that speaks JSON fills every slot as it starts
//! (`install_all`, `tarve_start`). A command whose slot is empty fails with an error naming what
//! fills it. What a window does unasked stays outside the slots: the tray keeping a hidden window,
//! a notification's click, exit cleanup, a field's copy and paste, drops from other apps.
use super::*;
use std::sync::atomic::{AtomicPtr, Ordering};

/// Runs one of a service's commands on the window.
type Serve = fn(&mut App, &ActiveEventLoop, Command);

/// A slot each, in `SLOTS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Service {
    Tray,
    Notifications,
    SystemMedia,
    Taskbar,
    JumpList,
    FileDialog,
    AppBar,
    DragOut,
    Clipboard,
    GlobalHotkeys,
    SystemState,
    StartAtLogin,
    Files,
    Share,
    Location,
    Authenticate,
    SecureStore,
    Device,
}

const SERVICES: usize = Service::Device as usize + 1;

static SLOTS: [AtomicPtr<Serve>; SERVICES] =
    [const { AtomicPtr::new(std::ptr::null_mut()) }; SERVICES];

impl Service {
    /// What it serves, and the installer `crate::host` exports for it.
    const fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Tray => ("tray icons", "install_tray"),
            Self::Notifications => ("notifications", "install_notifications"),
            Self::SystemMedia => ("the system's media controls", "install_system_media"),
            Self::Taskbar => ("the taskbar button", "install_taskbar"),
            Self::JumpList => ("the jump list", "install_jump_list"),
            Self::FileDialog => ("file dialogs", "install_file_dialog"),
            Self::AppBar => ("app bars", "install_app_bar"),
            Self::DragOut => ("dragging out", "install_drag_out"),
            Self::Clipboard => ("clipboard requests", "install_clipboard"),
            Self::GlobalHotkeys => ("global hotkeys", "install_global_hotkeys"),
            Self::SystemState => ("the system's state", "install_system_state"),
            Self::StartAtLogin => ("start at login", "install_start_at_login"),
            Self::Files => ("the file services", "install_files"),
            Self::Share => ("the share sheet", "install_share"),
            Self::Location => ("location", "install_location"),
            Self::Authenticate => ("biometric authentication", "install_authenticate"),
            Self::SecureStore => ("the secure store", "install_secure_store"),
            Self::Device => ("the phone's services", "install_device"),
        }
    }
}

/// Fills `service`'s slot with `serve`. Each store writes the one value its slot can hold, so
/// stores from any thread, in any order, end the same.
fn fill(service: Service, serve: &'static Serve) {
    SLOTS[service as usize].store(std::ptr::from_ref(serve).cast_mut(), Ordering::Release);
}

/// Tray icons: `tray`, `trayRect`.
pub fn install_tray() {
    static SERVE: Serve = tray;
    fill(Service::Tray, &SERVE);
}

/// Notifications: `notify`, `scheduleNotification`.
pub fn install_notifications() {
    static SERVE: Serve = notifications;
    fill(Service::Notifications, &SERVE);
}

/// The system's media controls: `systemMedia`.
pub fn install_system_media() {
    static SERVE: Serve = system_media;
    fill(Service::SystemMedia, &SERVE);
}

/// The taskbar button: `taskbarProgress`, `taskbarBadge`, `requestAttention`, `thumbnailButtons`.
pub fn install_taskbar() {
    static SERVE: Serve = taskbar;
    fill(Service::Taskbar, &SERVE);
}

/// The jump list: `jumpList`.
pub fn install_jump_list() {
    static SERVE: Serve = jump_list;
    fill(Service::JumpList, &SERVE);
}

/// File dialogs: `fileDialog`.
pub fn install_file_dialog() {
    static SERVE: Serve = file_dialog;
    fill(Service::FileDialog, &SERVE);
}

/// App bars: `appBar`, `appBarEvents`, `taskbarState`.
pub fn install_app_bar() {
    static SERVE: Serve = app_bar;
    fill(Service::AppBar, &SERVE);
}

/// Dragging out to other apps: `startDrag`.
pub fn install_drag_out() {
    static SERVE: Serve = drag_out;
    fill(Service::DragOut, &SERVE);
}

/// The clipboard API: `clipboard`, `clipboardWatch` (a field's copy and paste need none).
pub fn install_clipboard() {
    static SERVE: Serve = clipboard;
    fill(Service::Clipboard, &SERVE);
}

/// System-wide hotkeys: `globalHotkey`.
pub fn install_global_hotkeys() {
    static SERVE: Serve = global_hotkeys;
    fill(Service::GlobalHotkeys, &SERVE);
}

/// The system's state: `systemWatch`, `systemState`, `keepAwake`.
pub fn install_system_state() {
    static SERVE: Serve = system_state;
    fill(Service::SystemState, &SERVE);
}

/// Starting at sign-in: `startAtLogin`.
pub fn install_start_at_login() {
    static SERVE: Serve = start_at_login;
    fill(Service::StartAtLogin, &SERVE);
}

/// The file services: `showInFolder`, `moveToTrash`, `fileIcon`, `standardDirectories`.
pub fn install_files() {
    static SERVE: Serve = files;
    fill(Service::Files, &SERVE);
}

/// The share sheet: `share`.
pub fn install_share() {
    static SERVE: Serve = share;
    fill(Service::Share, &SERVE);
}

/// Location: `location`.
pub fn install_location() {
    static SERVE: Serve = location;
    fill(Service::Location, &SERVE);
}

/// Biometric authentication: `authenticate`.
pub fn install_authenticate() {
    static SERVE: Serve = authenticate;
    fill(Service::Authenticate, &SERVE);
}

/// The secure store: `secureStore`.
pub fn install_secure_store() {
    static SERVE: Serve = secure_store;
    fill(Service::SecureStore, &SERVE);
}

/// The phone's services: `keepAlive`, `speech`, `vibrate`, `hapticFeedback`, `orientation`,
/// `systemBars`, `pickMedia`, `readContent`, `webSignIn`, `permissions`.
pub fn install_device() {
    static SERVE: Serve = device;
    fill(Service::Device, &SERVE);
}

/// Every service: what a host that speaks JSON fills as it starts, whatever its app asks for, and
/// what a Rust app's own `tarve::send` fills, as its command may be any.
pub fn install_all() {
    install_tray();
    install_notifications();
    install_system_media();
    install_taskbar();
    install_jump_list();
    install_file_dialog();
    install_app_bar();
    install_drag_out();
    install_clipboard();
    install_global_hotkeys();
    install_system_state();
    install_start_at_login();
    install_files();
    install_share();
    install_location();
    install_authenticate();
    install_secure_store();
    install_device();
}

/// The handler behind `service`'s slot, if something filled it.
fn filled(service: Service) -> Option<&'static Serve> {
    #[cfg(test)]
    crate::image_codecs::fill_unasked(install_all);
    let serve = crate::image_codecs::unseen(&SLOTS[service as usize]).load(Ordering::Acquire);
    // SAFETY: the slot holds null or a pointer to a static.
    unsafe { serve.as_ref() }
}

/// The error of a command whose service's slot nothing filled.
#[cold]
fn not_installed(service: Service) -> String {
    let (what, installer) = service.names();
    format!(
        "{what}: not installed in this app; call tarve::host::{installer}(), which tarve's API for them calls"
    )
}

impl App {
    /// Runs `command`, one of `service`'s, through its slot; one nothing filled fails.
    pub(super) fn serve(
        &mut self,
        service: Service,
        event_loop: &ActiveEventLoop,
        command: Command,
    ) {
        match filled(service) {
            Some(serve) => serve(self, event_loop, command),
            None => self.events.push(crate::protocol::nonfatal_error(not_installed(service))),
        }
    }
}

fn tray(app: &mut App, _: &ActiveEventLoop, command: Command) {
    match command {
        Command::Tray { id, tray } => {
            let proxy = app.event_proxy.clone();
            let result = app
                .tray
                .get_or_insert_with(|| crate::tray::Tray::new(proxy))
                .apply(id.as_deref().unwrap_or(crate::tray::DEFAULT_ID), tray);
            // Ok carries the trayAvailability event (no tray host is a state, not an error).
            let event = result.unwrap_or_else(|message| Some(error(message)));
            event.into_iter().for_each(|event| app.events.push(event));
        }
        Command::TrayRect { request_id, id } => {
            let tray = id.as_deref().unwrap_or(crate::tray::DEFAULT_ID);
            let rect = match &app.tray {
                Some(icons) => icons.rect(tray),
                None => Err((true, format!("no tray icon \"{tray}\" is shown"))),
            };
            app.events
                .push(crate::tray::rect_answer(&request_id, tray, rect));
        }
        #[cfg(target_os = "windows")]
        Command::TrayRecreate => {
            if let Some(tray) = app.tray.as_mut() {
                for event in tray.publish(true) {
                    app.events.push(event);
                }
            }
        }
        _ => {}
    }
}

fn notifications(app: &mut App, _: &ActiveEventLoop, command: Command) {
    match command {
        Command::Notify(request) => app.notify(request),
        Command::ScheduleNotification(request) => app.schedule_notification(request),
        _ => {}
    }
}

fn system_media(app: &mut App, _: &ActiveEventLoop, command: Command) {
    let Command::SystemMedia { session } = command else {
        return;
    };
    #[cfg(target_os = "windows")]
    {
        if app.system_media.is_none()
            && session.is_some()
            && let Some(window) = app.window.as_ref()
        {
            match crate::smtc::SystemMedia::new(window, app.event_proxy.clone()) {
                Ok(controls) => app.system_media = Some(controls),
                Err(message) => app.events.push(error(format!("system media: {message}"))),
            }
        }
        if let Some(controls) = app.system_media.as_mut()
            && let Err(message) = controls.update(session.as_ref())
        {
            app.events.push(error(format!("system media: {message}")));
        }
    }
    #[cfg(target_os = "android")]
    crate::android::media::set_session(session);
    #[cfg(target_os = "linux")]
    match session {
        Some(session) if session.title.trim().is_empty() => app
            .events
            .push(error("system media: the title must not be empty")),
        Some(session) => {
            if app.media_player.is_none() {
                match app.start_media_player() {
                    Ok(player) => app.media_player = Some(player),
                    Err(message) => app.events.push(error(format!("system media: {message}"))),
                }
            }
            if let Some(player) = &app.media_player {
                player.update(session);
            }
        }
        None => app.media_player = None,
    }
    #[cfg(not(any(target_os = "windows", target_os = "android", target_os = "linux")))]
    let _ = session;
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = app;
}

fn taskbar(app: &mut App, _: &ActiveEventLoop, command: Command) {
    match command {
        Command::TaskbarProgress { state, value } => {
            app.taskbar.set_progress(state, value);
            app.apply_taskbar();
        }
        Command::TaskbarBadge { count, description } => {
            app.taskbar.set_badge(count, description);
            app.apply_taskbar();
        }
        Command::RequestAttention { kind } => {
            if let Some(window) = &app.window
                && let Err(message) = crate::taskbar::request_attention(window, kind)
            {
                app.events
                    .push(error(format!("requestAttention: {message}")));
            }
        }
        Command::ThumbnailButtons { buttons } => app.set_thumbnail_buttons(buttons),
        _ => {}
    }
}

fn jump_list(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::JumpList(list) = command {
        app.jump_list(list);
    }
}

fn file_dialog(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::FileDialog(crate::protocol::requests::FileDialog {
        mode,
        options,
        request_id,
    }) = command
    {
        app.file_dialog(request_id, &mode, options);
    }
}

fn app_bar(app: &mut App, _: &ActiveEventLoop, command: Command) {
    match command {
        Command::AppBar {
            edge,
            size,
            overlap,
        } => {
            if let Some(window) = &app.window
                && let Err(message) = crate::window_ext::app_bar(
                    window,
                    edge,
                    size.unwrap_or(48.0),
                    overlap.unwrap_or(0.0),
                )
            {
                app.events.push(error(format!("appBar: {message}")));
            }
        }
        Command::AppBarEvents { enabled } => {
            if let Some(window) = &app.window {
                let events = app.events.clone();
                let listener = enabled.then(|| -> crate::window_ext::AppBarListener {
                    Arc::new(move |event: Event| events.push(event))
                });
                if let Err(message) = crate::window_ext::app_bar_events(window, listener) {
                    app.events.push(crate::protocol::nonfatal_error(format!(
                        "appBarEvents: {message}"
                    )));
                }
            }
        }
        Command::TaskbarState {
            request_id,
            auto_hide,
            always_on_top,
        } => {
            let events = app.events.clone();
            crate::window_ext::taskbar_state(
                app.window.as_deref(),
                request_id,
                auto_hide,
                always_on_top,
                move |answer| events.push(answer),
            );
        }
        _ => {}
    }
}

fn drag_out(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::StartDrag {
        request_id,
        id,
        data,
        drag_image,
        effects,
    } = command
    {
        app.start_system_drag(request_id, &id, data, drag_image, &effects);
    }
}

fn clipboard(app: &mut App, _: &ActiveEventLoop, command: Command) {
    match command {
        Command::Clipboard(request) => app.clipboard_request(request),
        Command::ClipboardWatch { watching } => app.watch_clipboard(watching),
        _ => {}
    }
}

fn global_hotkeys(app: &mut App, _: &ActiveEventLoop, command: Command) {
    let Command::GlobalHotkey(request) = command else {
        return;
    };
    let events = app.events.clone();
    let app_id = app
        .document
        .app_identity
        .as_ref()
        .map(|identity| identity.id.clone());
    app.global_hotkeys
        .get_or_insert_with(|| {
            crate::global_hotkeys::GlobalHotkeys::new(
                Arc::new(move |event| events.push(event)),
                app_id,
            )
        })
        .request(request);
}

fn system_state(app: &mut App, event_loop: &ActiveEventLoop, command: Command) {
    match command {
        Command::SystemWatch { topics } => {
            // Linux follows the monitors on a thread of its own, which wakes the loop.
            #[cfg(target_os = "linux")]
            let (wake, wayland): (crate::system_state::Wake, _) = {
                use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
                let proxy = std::sync::Mutex::new(app.event_proxy.clone());
                let wake = move || {
                    if let Ok(proxy) = proxy.lock() {
                        let _ = proxy.send_event(Command::ScreensChanged);
                    }
                };
                let wayland = match event_loop.display_handle().map(|handle| handle.as_raw()) {
                    Ok(RawDisplayHandle::Wayland(handle)) => {
                        Some(crate::system_state::WaylandDisplay(handle.display))
                    }
                    _ => None,
                };
                (Arc::new(wake), wayland)
            };
            #[cfg(not(target_os = "linux"))]
            let (wake, wayland): (crate::system_state::Wake, _) = {
                let _ = event_loop;
                (Arc::new(|| {}), None)
            };
            app.system.watch(&topics, &app.events, &wake, wayland);
        }
        Command::SystemState(request) => app.system.state(request, &app.events),
        Command::KeepAwake(request) => app.system.keep_awake(request, &app.events),
        _ => {}
    }
}

fn start_at_login(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::StartAtLogin(request) = command {
        crate::system_state::start_at_login(request, &app.events);
    }
}

fn files(app: &mut App, _: &ActiveEventLoop, command: Command) {
    let events = app.events.clone();
    match command {
        Command::ShowInFolder(request) => crate::files::show_in_folder(request, events),
        Command::MoveToTrash(request) => crate::files::move_to_trash(request, events),
        Command::FileIcon(request) => crate::files::file_icon(request, events),
        Command::StandardDirectories { request_id } => {
            crate::files::standard_directories(request_id, events);
        }
        _ => {}
    }
}

fn share(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::Share(request) = command {
        app.share(request);
    }
}

fn location(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::Location(request) = command {
        app.location(request);
    }
}

fn authenticate(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::Authenticate(request) = command {
        app.authenticate(request);
    }
}

fn secure_store(app: &mut App, _: &ActiveEventLoop, command: Command) {
    if let Command::SecureStore(request) = command {
        crate::device::secure_store_request(request, app.events.clone());
    }
}

fn device(app: &mut App, _: &ActiveEventLoop, command: Command) {
    match command {
        Command::KeepAlive(request) => app.events.push(crate::device::keep_alive(&request)),
        Command::Speech(request) => app.speech(request),
        Command::Vibrate(request) => app.events.push(crate::device::vibrate(&request)),
        Command::HapticFeedback(request) => {
            app.events.push(crate::device::haptic_feedback(&request));
        }
        Command::Orientation(request) => {
            app.events.push(crate::device::orientation(&request));
        }
        Command::SystemBars(request) => app.system_bars(&request),
        Command::PickMedia(request) => crate::device::pick_media(request, app.events.clone()),
        Command::ReadContent(request) => {
            // A document can be a video of hundreds of MB: frames and input go on meanwhile.
            let events = app.events.clone();
            let id = request.request_id.clone();
            let read = std::thread::Builder::new()
                .name("tarve-read-content".into())
                .spawn(move || events.push(crate::device::read_content(&request)));
            if let Err(error) = read {
                app.events.push(crate::event::Event::ReadContent(
                    crate::event::BytesAnswer {
                        data: None,
                        error: Some(format!("could not start reading: {error}")),
                        request_id: id,
                        supported: true,
                    },
                ));
            }
        }
        Command::WebSignIn(request) => app.web_sign_in(request),
        Command::Permissions(request) => app.permissions(request),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_codecs::EMPTY_IN_TESTS;

    fn filled_slots() -> usize {
        SLOTS
            .iter()
            .filter(|slot| !slot.load(Ordering::Acquire).is_null())
            .count()
    }

    /// Runs in the process `a_slot_holds_what_its_installer_filled` starts with the slots kept
    /// empty, as an app that asked for no service has them.
    #[test]
    fn with_the_slots_empty() {
        if std::env::var_os(EMPTY_IN_TESTS).is_none() {
            return;
        }
        assert!(filled(Service::Device).is_none());
        assert_eq!(filled_slots(), 0);
        assert_eq!(
            not_installed(Service::Tray),
            "tray icons: not installed in this app; call tarve::host::install_tray(), which tarve's API for them calls"
        );
        install_device();
        assert!(filled(Service::Device).is_some());
        assert!(filled(Service::Share).is_none());
        assert_eq!(filled_slots(), 1);
        install_all();
        assert_eq!(filled_slots(), SERVICES);
    }

    #[test]
    fn a_slot_holds_what_its_installer_filled() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime::services::tests::with_the_slots_empty",
                "--test-threads",
                "1",
            ])
            .env(EMPTY_IN_TESTS, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
