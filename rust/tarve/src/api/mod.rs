//! The app's API, typed (@tarve/core's `AppHandle`, its app functions): `use_app()` gives the
//! `AppHandle` of the window a component is in. Everything goes to native as `host::Command`s and
//! comes back as `host::Event`s, on the app thread: a request's answer completes its `Request`
//! there (a `Future` `spawn_local` drives, a callback `then` runs, or `wait` off the app thread).
//!
//! Pay as you go: nothing here starts a thread, a watch or a timer until the app calls what needs
//! one, and an app that calls nothing pays a table lookup per answer-shaped event.
mod associations;
pub mod canvas;
mod clipboard;
mod content;
mod device;
mod dialogs;
mod executor;
mod files;
mod image_source;
mod instance;
pub(crate) mod json_text;
mod lifecycle;
mod listeners;
mod media_sessions;
mod message_window;
pub(crate) mod options;
mod request;
mod shell;
mod signals;
mod system;
#[cfg(test)]
mod tests;
mod text_layout;
#[cfg(feature = "updates")]
pub mod updates;
mod version;
mod window;
mod window_dwm;
mod window_state;

pub use associations::{
    FileTypeAssociation, FileTypeRegistrationOptions, OpenArgsOptions, OpenEvent, OpenRequest,
    RegistrationOptions, SharedContent, file_type_prog_id, file_type_registry_commands,
    parse_open_args, protocol_registry_commands, register_file_type, register_protocol,
    register_url_scheme, unregister_file_type, unregister_protocol, unregister_url_scheme,
};
#[cfg(all(windows, feature = "installer"))]
pub(crate) use associations::{
    file_type_unregistry_commands, powershell_string, protocol_unregistry_commands, quote,
};
pub use canvas::{
    CanvasGradient, CanvasPattern, CanvasRenderingContext2D, ImageBitmap, ImageData,
    OffscreenCanvas, Path2D, create_image_bitmap,
};
pub use clipboard::{AppClipboard, CLIPBOARD, ClipboardChange, ClipboardImage, ClipboardWrite};
pub use content::{
    AppPerformance, AppStats, CanvasController, DragDataInput, DragOutData, DragOutOptions,
    DragOutResult, EditAction, EventCounts, FocusOptions, GlGetProcAddress, MediaController,
    PhaseSummary, Politeness, ScrollAlignment, ScrollAxis, ScrollIntoViewOptions, ScrollToOptions,
    SurfaceController, SurfaceGl, SurfaceGlFrame, SyncRequestStats, SystemDragAction,
    TextFieldHandle, TextSelection, TextSelectionRange, UpdateStats, system_drag_input, text_field,
};
pub use device::{
    AuthenticateResult, DeviceResult, GeoPosition, HapticFeedback, HapticFeedbackResult, KeepAlive,
    KeepAliveOptions, KeepAliveResult, OrientationLock, PickMediaKind, PickMediaOptions,
    PickMediaResult, PositionOptions, PositionResult, ReadContentResult, SECURE_STORE, SecureStore,
    SecureStoreOpenResult, SecureStoreResult, ShareOptions, SpeechOptions, SpeechResult,
    SpeechSession, SystemBarIcons, SystemBarsBehavior, SystemBarsOptions, authenticate,
    get_current_position, haptic_feedback, keep_alive, lock_orientation, move_to_background,
    on_share_received, pick_media, read_content, recognize_speech, set_system_bars, share,
    unlock_orientation, vibrate, watch_position,
};
pub use dialogs::{FileDialogFilter, FileDialogOptions, PermissionState, WebSignInOptions};
pub use executor::spawn_local;
pub use files::{
    Directories, FileIcon, FileIconOptions, FileIconResult, FileLock, FileResult,
    StandardDirectories, StandardDirectoriesResult, file_icon, lock_file, move_to_trash,
    open_external, show_in_folder, standard_directories,
};
pub use image_source::{ImageHttpCacheMode, LoadImageSourceOptions, load_image_source};
pub use instance::{
    InstanceLaunch, SecondInstanceListener, SingleInstance, SingleInstanceOptions,
    request_single_instance,
};
pub use lifecycle::{
    AppLifecycleState, BackOptions, QuitReason, QuitRequest, RelaunchOptions, ReportErrorOptions,
    SessionEndEvent, SessionEndHold,
};
pub use listeners::Subscription;
pub use media_sessions::{
    ExternalMediaSession, MediaArtwork, SystemMediaSessionAction, control_system_media_session,
    on_system_media_sessions_change, system_media_sessions,
};
pub use message_window::{
    MessageHandler, MessageWindow, MessageWindowChild, MessageWindowChildInfo,
    MessageWindowCopyData, MessageWindowDataMatch, MessageWindowEvent, MessageWindowFolderWatch,
    MessageWindowForward, MessageWindowIcon, MessageWindowIconSource, MessageWindowIconWhen,
    MessageWindowKeyedReply, MessageWindowMessage, MessageWindowOptions, MessageWindowRange,
    MessageWindowRegistryWatch, MessageWindowReply, MessageWindowReplyTarget, MessageWindowTarget,
    MessageWindowWinEvent, message_window,
};
pub use options::{
    AppIdentity, CloseBehavior, ErrorListener, IconSource, MaxFps, RememberWindow, TextRendering,
};
pub use request::Request;
pub use shell::{
    AttentionKind, GlobalHotkeyOptions, GlobalHotkeyResult, HotkeyOptions, JumpList,
    JumpListCategory, JumpListItem, JumpListResult, JumpListTask, MenuBarOptions, MenuEntry,
    MenuHandler, MenuItem, MenuRoleItem, MessageBoxKind, MessageBoxOptions, MessageBoxResult,
    NotificationClick, NotificationPlace, NotifyOptions, NotifyResult, PopupMenuOptions,
    ScreenRect, SystemMediaAction, SystemMediaSession, TaskbarProgressState, TaskbarResult,
    TaskbarState, ThumbnailButton, TrayAvailability, TrayHandle, TrayIconRect, TrayOptions,
    TrayPointerEvent,
};
pub use system::{
    BatteryStatus, KeepAwakeHold, KeepAwakeOptions, KeepAwakeResult, Locale, MemoryPressure,
    NetworkStatus, PowerChange, PowerState, ScreenInfo, Screens, StartAtLoginOptions,
    StartAtLoginResult, SystemAppearance, SystemLocale, Viewport, ViewportInsets,
    ViewportOrientation, ViewportPointer, on_system_appearance_change, system_appearance, viewport,
};
pub use text_layout::{
    CaretAffinity, MoveDirection, MoveUnit, TextHit, TextLayout, TextLayoutOptions, TextLayoutRun,
    TextLine, TextPosition, TextRect, layout_text,
};
pub use version::{compare_versions, is_valid_version};
pub use window::{
    AppBarChange, AppBarOptions, Bounds, OpenWindowOptions, ShowOptions, WindowChange,
    WindowFocusChange,
};
pub use window_dwm::{
    PeekWindowOptions, WindowHandle, WindowPeekOptions, WindowRect, WindowSize, WindowThumbnail,
    WindowThumbnailProperties, peek_window, set_window_peek, window_thumbnail,
};
#[cfg(all(windows, feature = "installer"))]
pub(crate) use window_state::BAKED_WIZARD_ICON;
pub use window_state::{RuntimeAppMetadata, app_config_directory, runtime_app_metadata};

pub(crate) use canvas::{
    frame_end as canvas_frame_end, frame_start as canvas_frame_start, turn_end as canvas_turn_end,
};
pub(crate) use content::{stats_start, stats_turn};
pub(crate) use lifecycle::{after_run, back, escape_unhandled};
pub(crate) use options::{close_command, dev_overlay, document, renderer, window_options};
pub(crate) use window::{
    View, answer_held, current_window, event_window, node_window, opening, other_windows,
    remounted, root_of, rooted_at, route, routes_windows, take_remount, view_owner, window_changes,
    window_replaced,
};

use crate::app::{AppError, AppOptions, Message, OnError};
use crate::reactive::Owner;
use request::Resolver;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use tarve_native::host::{Command, Event, Host};

/// Why a request ended without its answer, or an API call could not be made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The app ended (or the window that would answer closed) before the answer came.
    Closed,
    /// Native could not: its message.
    Native(String),
    /// The platform (or this system) has none: why.
    Unsupported(String),
    /// What the call was given is not valid.
    Invalid(String),
    /// A file could not be read or written.
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => f.write_str("the app closed before native answered"),
            Self::Native(message)
            | Self::Unsupported(message)
            | Self::Invalid(message)
            | Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// `Err(Error::Invalid(message))`.
pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(message.into()))
}

/// The app (or one of its windows, `open_window`), from components (`use_app()`), handlers and
/// other threads. Clones are the same handle. On the app thread its calls act at once (commands
/// go after the changes of the turn, so the nodes they name exist); from other threads they are
/// posted to the app thread. What takes a listener or a callback that is not `Send` (`on_*`,
/// `register_hotkey`, `tray`, ...) works on the app thread only.
#[derive(Clone)]
pub struct AppHandle {
    window: Option<Arc<str>>,
    sender: Sender<Message>,
}

impl std::fmt::Debug for AppHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppHandle")
            .field("window", &self.window.as_deref().unwrap_or("main"))
            .finish()
    }
}

impl PartialEq for AppHandle {
    fn eq(&self, other: &Self) -> bool {
        self.window == other.window
    }
}

/// The app's state on its thread: what the API keeps between calls and the answers it waits for.
pub(crate) struct State {
    pub sender: Sender<Message>,
    pub owner: Owner,
    pub host: Option<Host>,
    pub options: AppOptions,
    pub on_error: Option<OnError>,
    next: u64,
    /// What completes each request waiting for native, by its request id.
    pending: FxHashMap<String, Pending>,
    pub windows: window::Windows,
    pub life: lifecycle::Life,
    pub shell: shell::Shell,
    pub clipboard: clipboard::Watch,
    pub system: system::System,
    pub device: device::Device,
    pub content: content::Content,
    pub open: associations::Open,
    /// Other apps' media sessions' watch (`media_sessions::Watch`), made by its first listener: an
    /// `Any`, so that an app that never listens links none of it.
    pub media_sessions: Option<Box<dyn std::any::Any>>,
    /// The app's fonts were registered with the text layouts (`layout_text`).
    pub layout_fonts: bool,
}

/// A request waiting for native: the window asked (`None`: the first) and what its answer
/// completes. Dropped unanswered, it ends the request with `Error::Closed`.
pub(crate) struct Pending {
    window: Option<Arc<str>>,
    answer: Box<dyn FnOnce(Event)>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The running app's main handle (the free functions act through it) and the error it ended with.
static ACTIVE: Mutex<Option<AppHandle>> = Mutex::new(None);
static ENDED_WITH: Mutex<Option<String>> = Mutex::new(None);

/// What the app thread installs as the app starts, before its view builds.
pub(crate) struct Install {
    pub sender: Sender<Message>,
    pub owner: Owner,
    pub options: AppOptions,
    pub on_error: Option<OnError>,
}

pub(crate) fn install(install: Install) {
    let Install {
        sender,
        owner,
        options,
        on_error,
    } = install;
    lifecycle::note_launch_directory();
    canvas::reset();
    window::reset();
    window_state::use_app_identity(
        options
            .app_identity
            .as_ref()
            .map(|identity| identity.id.as_str()),
    );
    executor::install(sender.clone());
    let main = AppHandle {
        window: None,
        sender: sender.clone(),
    };
    *ACTIVE.lock().unwrap_or_else(PoisonError::into_inner) = Some(main);
    *ENDED_WITH.lock().unwrap_or_else(PoisonError::into_inner) = None;
    let open = associations::Open::new(&options);
    let remember = options.remember_window.key("main");
    if remember.is_some() {
        // The bounds are saved as the app ends: a stop signal lets it end.
        signals::follow();
    }
    for command in options::first_commands(&options) {
        crate::app::queue(command);
    }
    let mut state = State {
        sender,
        owner,
        host: None,
        options,
        on_error,
        next: 0,
        pending: FxHashMap::default(),
        windows: window::Windows::default(),
        life: lifecycle::Life::default(),
        shell: shell::Shell::default(),
        clipboard: clipboard::Watch::default(),
        system: system::System::default(),
        device: device::Device::default(),
        content: content::Content::default(),
        open,
        media_sessions: None,
        layout_fonts: false,
    };
    state.windows.remember_main(remember);
    STATE.with(|slot| *slot.borrow_mut() = Some(state));
}

/// The window opened: its host, what other threads (a relaunch) send through.
pub(crate) fn started(host: Option<Host>) {
    with_state(|state| state.host = host);
}

/// The app ended: what waits completes (`closed` with success, the rest with `Error::Closed`),
/// windows it opened and listeners are dropped (outside the state's borrow: they may drop more).
pub(crate) fn uninstall() {
    let state = STATE.with(|slot| slot.borrow_mut().take());
    if let Some(mut state) = state {
        state.windows.save_remembered();
        let closed = state.windows.take_closed_waiters();
        for waiter in closed {
            waiter.resolve(Ok(()));
        }
        state.shell.dispose();
        drop(state);
    }
    executor::uninstall();
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    *active = None;
}

/// Whether this is the thread running the app.
pub(crate) fn on_app_thread() -> bool {
    STATE.with(|slot| slot.try_borrow().map_or(true, |state| state.is_some()))
}

/// Whether `window` is open (the first one while the app runs); taken as open while the app's
/// state is in use.
pub(crate) fn window_open(window: Option<&Arc<str>>) -> bool {
    STATE.with(|slot| {
        slot.try_borrow().map_or(true, |state| {
            state
                .as_ref()
                .is_some_and(|state| state.windows.is_open(window))
        })
    })
}

/// Runs `f` on the app's state; `None` off the app thread (or after it ended).
pub(crate) fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|slot| slot.borrow_mut().as_mut().map(f))
}

/// Runs app code as handlers run (batched); a panic goes to `on_error`, or ends the app.
pub(crate) fn guard(work: impl FnOnce()) {
    let on_error = with_state(|state| state.on_error.clone()).flatten();
    crate::app::guard_with(on_error.as_ref(), work);
}

/// Reports `message` to `on_error` as the app's own errors are, or prints it.
pub(crate) fn report(message: String) {
    match with_state(|state| state.on_error.clone()).flatten() {
        Some(on_error) => on_error(&AppError { message }),
        None => eprintln!("tarve: {message}"),
    }
}

/// The app is ending with `message` (a fatal error).
pub(crate) fn ended_with(message: &str) {
    ENDED_WITH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(|| message.to_string());
}

/// The running app's main handle; `None` while no app runs.
pub(crate) fn active() -> Option<AppHandle> {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The running app's handle for the free functions: of the window the running code is in
/// (`current_window`; device.ts `activeApp`, the app rendering or handling an event).
pub(crate) fn active_app(what: &str) -> AppHandle {
    let own = STATE.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|state| state.as_ref().map(|state| state.sender.clone()))
    });
    match own {
        Some(sender) => AppHandle {
            window: current_window(),
            sender,
        },
        None => {
            active().unwrap_or_else(|| panic!("tarve: {what} needs a running app (tarve::run)"))
        }
    }
}

/// The handle of the window the current component is in, or whose event the running handler
/// handles (the main window's outside one opened with `open_window`). On the app thread, while
/// the app runs.
pub fn use_app() -> AppHandle {
    if let Some(handle) = crate::reactive::use_context::<AppHandle>() {
        return handle;
    }
    with_state(|state| AppHandle {
        window: current_window(),
        sender: state.sender.clone(),
    })
    .expect("tarve: use_app works on the app thread, while the app runs")
}

/// A native event of the app thread (`window`: one `open_window` opened), after `on_event`
/// listeners heard it: the answers to requests complete them, the app's own families reach their
/// listeners; `None` when it is taken, else the event for the element it names.
pub(crate) fn event(event: Event, window: Option<&Arc<str>>) -> Option<Event> {
    if !on_app_thread() {
        return Some(event);
    }
    window::observe(&event, window);
    if let Some(id) = answer_id(&event) {
        let resolve = with_state(|state| state.pending.remove(id)).flatten();
        return match resolve {
            Some(resolve) => {
                (resolve.answer)(event);
                None
            }
            None => Some(event),
        };
    }
    lifecycle::observe(&event);
    shell::observe(&event, window);
    clipboard::observe(&event, window);
    system::observe(&event);
    device::observe(&event);
    content::observe(&event, window);
    associations::observe(&event);
    Some(event)
}

/// The request id an answer carries.
fn answer_id(event: &Event) -> Option<&str> {
    let id = match event {
        Event::PopupMenu(answer) => &answer.request_id,
        Event::CanvasPixels(answer) => &answer.request_id,
        Event::Captured(answer) => &answer.request_id,
        Event::MotionAdvanced(answer) => &answer.request_id,
        Event::Selection(answer) => &answer.request_id,
        Event::DragOut(answer) => &answer.request_id,
        Event::Clipboard(answer) => &answer.request_id,
        Event::FileDialog(answer) => &answer.request_id,
        Event::Share(answer) => &answer.request_id,
        Event::Screens(answer) => &answer.request_id,
        Event::Location(answer) => &answer.request_id,
        Event::Authenticate(answer) => &answer.request_id,
        Event::Vibrate(answer)
        | Event::Orientation(answer)
        | Event::SystemBars(answer)
        | Event::KeepAlive(answer)
        | Event::ShowInFolder(answer)
        | Event::MoveToTrash(answer)
        | Event::KeepAwake(answer) => &answer.request_id,
        Event::HapticFeedback(answer) => &answer.request_id,
        Event::PickMedia(answer) => &answer.request_id,
        Event::ReadContent(answer) | Event::SecureStore(answer) => &answer.request_id,
        Event::FileIcon(answer) => &answer.request_id,
        Event::StandardDirectories(answer) => &answer.request_id,
        Event::GlobalHotkey(answer) => &answer.request_id,
        Event::JumpList(answer) => &answer.request_id,
        Event::MessageBox(answer) => &answer.request_id,
        Event::TrayRect(answer) => &answer.request_id,
        Event::TaskbarState(answer) => &answer.request_id,
        Event::StartAtLogin(answer) => &answer.request_id,
        Event::WebSignIn(answer) => &answer.request_id,
        Event::Permissions(answer) => &answer.request_id,
        Event::Layout(answer) => &answer.request_id,
        Event::Inspect(answer) => &answer.request_id,
        Event::Stats(answer) => &answer.request_id,
        // A topic's state reports with the id only when it answers a read.
        Event::Power(answer) => answer.request_id.as_ref()?,
        Event::Battery(answer) => answer.request_id.as_ref()?,
        Event::Network(answer) => answer.request_id.as_ref()?,
        Event::MemoryPressure(answer) => answer.request_id.as_ref()?,
        Event::Locale(answer) => answer.request_id.as_ref()?,
        _ => return None,
    };
    Some(id)
}

impl AppHandle {
    /// The window it acts on: `None` for the app's first window.
    pub fn window_id(&self) -> Option<&str> {
        self.window.as_deref()
    }

    /// Runs `future` on the app thread's executor, under the current owner (dropped with it):
    /// awaiting a `Request` there takes no thread and no polling. App thread only.
    pub fn spawn_local(&self, future: impl std::future::Future<Output = ()> + 'static) {
        self.app_thread("spawn_local");
        executor::spawn_local(future);
    }

    /// Runs `f` on the app thread with its state: now when called there, else posted.
    pub(crate) fn run(&self, f: impl FnOnce(&mut State) + Send + 'static) {
        if on_app_thread() {
            with_state(f);
        } else {
            let _ = self.sender.send(Message::Run(Box::new(move || {
                with_state(f);
            })));
        }
    }

    /// Runs `f` with this handle on the app thread: now when called there, else posted.
    pub(crate) fn on_app(&self, f: impl FnOnce(&AppHandle) + Send + 'static) {
        if on_app_thread() {
            f(self);
        } else {
            let handle = self.clone();
            let _ = self.sender.send(Message::Run(Box::new(move || f(&handle))));
        }
    }

    /// Panics unless on the app thread: what takes app-thread closures.
    pub(crate) fn app_thread(&self, what: &str) {
        assert!(
            on_app_thread(),
            "tarve: {what} works on the app thread (from a component, a handler or `post`)"
        );
    }

    /// `command` for this window.
    pub(crate) fn wrap(&self, command: Command) -> Command {
        wrap(&self.window, command)
    }

    /// Sends `command` to this window after the turn's changes.
    pub(crate) fn send(&self, command: Command) {
        let command = self.wrap(command);
        self.run(move |_| crate::app::queue(command));
    }

    /// Sends the command `make` builds with a new request id to this window, and completes the
    /// request with what `answer` makes of native's answer.
    pub(crate) fn request<T: Send + 'static>(
        &self,
        make: impl FnOnce(String) -> Command + Send + 'static,
        answer: impl FnOnce(Event) -> Result<T, Error> + Send + 'static,
    ) -> Request<T> {
        let (request, resolver) = Request::new();
        let window = self.window.clone();
        self.run(move |state| state.ask(window, make, resolver, answer));
        request
    }
}

/// `command` for window `window` (`None`: the first one).
pub(crate) fn wrap(window: &Option<Arc<str>>, command: Command) -> Command {
    match window {
        Some(window) => Command::ToWindow {
            window: window.to_string(),
            command: Box::new(command),
        },
        None => command,
    }
}

impl State {
    pub(crate) fn request_id(&mut self) -> String {
        self.next += 1;
        format!("tarve-rs:{}", self.next)
    }

    /// Waits for the answer to the command `make` builds, sent to `window`.
    pub(crate) fn request<T: 'static>(
        &mut self,
        window: &Option<Arc<str>>,
        make: impl FnOnce(String) -> Command,
        answer: impl FnOnce(Event) -> Result<T, Error> + 'static,
    ) -> Request<T> {
        let (request, resolver) = Request::new();
        self.ask(window.clone(), make, resolver, answer);
        request
    }

    /// Sends the command `make` builds to `window`, `resolver` waiting for its answer; to a window
    /// that closed, nothing is sent and the request ends with `Error::Closed`.
    fn ask<T: 'static>(
        &mut self,
        window: Option<Arc<str>>,
        make: impl FnOnce(String) -> Command,
        resolver: Resolver<T>,
        answer: impl FnOnce(Event) -> Result<T, Error> + 'static,
    ) {
        if !self.windows.is_open(window.as_ref()) {
            return;
        }
        let id = self.request_id();
        crate::app::queue(wrap(&window, make(id.clone())));
        self.pending.insert(
            id,
            Pending {
                window,
                answer: Box::new(move |event| resolver.resolve(answer(event))),
            },
        );
    }

    /// The requests waiting for `window`'s answers, which it closed before giving.
    pub(crate) fn take_pending(&mut self, window: &Arc<str>) -> Vec<Pending> {
        let ids: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.window.as_ref() == Some(window))
            .map(|(id, _)| id.clone())
            .collect();
        ids.iter()
            .filter_map(|id| self.pending.remove(id))
            .collect()
    }

    pub(crate) fn handle(&self, window: Option<Arc<str>>) -> AppHandle {
        AppHandle {
            window,
            sender: self.sender.clone(),
        }
    }
}

/// Native answered a request with another event than its own.
pub(crate) fn unexpected<T>(what: &str) -> Result<T, Error> {
    Err(Error::Native(format!("unexpected native answer to {what}")))
}

/// Defines `AppHandle` methods and lists their names for `surface::describe`.
macro_rules! methods {
    ($table:ident; $($(#[$meta:meta])* pub fn $name:ident ($($args:tt)*) $(-> $ret:ty)? $body:block)*) => {
        impl $crate::api::AppHandle {
            $($(#[$meta])* pub fn $name($($args)*) $(-> $ret)? $body)*
        }

        /// The methods this block defines (`surface::describe`).
        #[allow(dead_code)]
        pub(crate) const $table: &[&str] = &[$(stringify!($name)),*];
    };
}
pub(crate) use methods;

/// Defines free functions and lists their names for `surface::describe`.
macro_rules! functions {
    ($table:ident; $($(#[$meta:meta])* pub fn $name:ident ($($args:tt)*) $(-> $ret:ty)? $body:block)*) => {
        $($(#[$meta])* pub fn $name($($args)*) $(-> $ret)? $body)*

        /// The functions this block defines (`surface::describe`).
        #[allow(dead_code)]
        pub(crate) const $table: &[&str] = &[$(stringify!($name)),*];
    };
}
pub(crate) use functions;

// The app functions that are no method: making and running an app.
functions! { APP_FUNCTIONS;
    /// An app of `view` with `options` (TS `createApp`): `.run()` opens its window. `use_app()`
    /// gives its handle in components.
    pub fn create_app(view: impl FnOnce() -> crate::Node + Send + 'static, options: AppOptions) -> crate::App<Box<dyn FnOnce() -> crate::Node + Send>> {
        let view: Box<dyn FnOnce() -> crate::Node + Send> = Box::new(view);
        crate::App::new(view).options(options)
    }

    /// Runs the app `view` with `options` until its window closes (TS `render`): the error it
    /// ended with, if any.
    pub fn render(view: impl FnOnce() -> crate::Node + Send + 'static, options: AppOptions) -> Result<(), crate::RunError> {
        create_app(view, options).try_run()
    }
}

/// Every `AppHandle` method, function and value of this module, as `surface::describe` lists them.
#[cfg(feature = "testing")]
pub(crate) fn describe(surface: &mut serde_json::Map<String, serde_json::Value>) {
    use serde_json::Value;
    let methods: Vec<Value> = [
        window::METHODS,
        lifecycle::METHODS,
        content::METHODS,
        shell::METHODS,
        clipboard::METHODS,
        dialogs::METHODS,
        device::METHODS,
        system::METHODS,
        files::METHODS,
        associations::METHODS,
    ]
    .concat()
    .into_iter()
    .map(Value::from)
    .collect();
    surface.insert("appHandle".into(), Value::Array(methods));
    #[allow(unused_mut, reason = "the updates feature adds its functions")]
    let mut functions = vec![
        APP_FUNCTIONS,
        associations::FUNCTIONS,
        content::FUNCTIONS,
        device::FUNCTIONS,
        canvas::FUNCTIONS,
        files::FUNCTIONS,
        image_source::FUNCTIONS,
        image_source::CACHE_FUNCTIONS,
        instance::FUNCTIONS,
        media_sessions::FUNCTIONS,
        message_window::FUNCTIONS,
        system::FUNCTIONS,
        text_layout::FUNCTIONS,
        version::FUNCTIONS,
        window_state::FUNCTIONS,
        window_dwm::FUNCTIONS,
    ];
    #[cfg(feature = "updates")]
    functions.push(updates::FUNCTIONS);
    let extend = |surface: &mut serde_json::Map<String, Value>, group: &str, names: &[&str]| {
        let entry = surface
            .entry(group)
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(list) = entry {
            list.extend(names.iter().map(|name| Value::from(*name)));
        }
    };
    extend(surface, "functions", &functions.concat());
    extend(surface, "values", &["CLIPBOARD", "SECURE_STORE"]);
}
