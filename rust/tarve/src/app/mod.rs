//! The app: its view built on the app thread, the window opened through `tarve_native::host` (its
//! own thread; on macOS the main thread, `host::run_app`), and one channel between them. The app
//! thread blocks on that channel: native events (typed values, moved) and posted work wake it,
//! handlers run (batched), and one flush sends what they changed. No work runs while idle.
mod automation;
pub(crate) mod backend;
mod dispatch;
mod native;
mod post;
mod recovery;

pub use post::{Proxy, post, proxy, spawn};

use crate::compile::{self, Font, Moves};
use crate::components::{CloseRequest, window};
use crate::control::BoundaryError;
use crate::dom::{self, Node};
use crate::event::{Event, HostEvent, ON_CLOSE_REQUEST};
use crate::reactive::{self, Owner, batch, run_mounts};
use crate::view::View;
use backend::{Backend, Start};
use rustc_hash::FxHashMap;
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use tarve_native::host::{self, Command, ErrorReport, RendererPreference, WindowOptions};

/// What reaches the app thread.
#[allow(
    clippy::large_enum_variant,
    reason = "events are most messages: boxing them would allocate one per event"
)]
pub(crate) enum Message {
    /// From the window: native's event as it made it.
    Native(HostEvent),
    /// Work posted from another thread.
    Run(Box<dyn FnOnce() + Send>),
    /// A spawned task's result.
    Done(u64, Box<dyn Any + Send>),
    /// Work posted from the app thread waits.
    Wake,
}

/// A panic the app reported (`on_error`).
pub type AppError = BoundaryError;

/// What hears the panics no error boundary takes.
pub(crate) type OnError = Rc<dyn Fn(&AppError)>;

/// `OnError` as the app hands it over, before the app thread runs.
type SendOnError = Box<dyn Fn(&AppError) + Send>;

macro_rules! app_options {
    ($($(#[$meta:meta])* $field:ident: $type:ty,)*) => {
        /// The app-wide options of the window's document.
        #[derive(Clone, Default)]
        pub struct AppOptions {
            $($(#[$meta])* pub $field: $type,)*
        }

        impl AppOptions {
            /// Its fields' names (`surface::describe`).
            #[cfg(feature = "testing")]
            pub(crate) const FIELDS: &'static [&'static str] = &[$(stringify!($field)),*];
        }
    };
}

app_options! {
    /// Closing the main window hides it; the app runs until it quits.
    keep_running: bool,
    /// A minimized window gives its renderer back.
    low_power: bool,
    /// Idle milliseconds before the working set is trimmed (Windows).
    memory_trim_delay: Option<f64>,
    /// D3D11 multisampling: 2, 4 or 8 samples.
    msaa: Option<u32>,
    /// Every key press and release as a `keyboard` event.
    keyboard_events: bool,
    /// Every mouse button and wheel turn as a `pointer` event.
    pointer_events: bool,
    /// Scripted input, captures and resizes (`tarve::send` of `Command::Input`, ...), as
    /// `--tarve-script` uses them.
    debug: bool,
    /// The renderer; `None` picks the CPU one for `headless` and `low_power`, else native's.
    renderer: Option<RendererPreference>,
    /// The window stays hidden while it still draws (a real renderer surface).
    headless: bool,
    /// Windows' GPU text: grayscale (the default) or ClearType.
    text_rendering: Option<crate::api::TextRendering>,
    /// Font files the app ships (TTF/OTF/WOFF2), each usable by its family name.
    font_faces: Vec<std::path::PathBuf>,
    /// The window and taskbar icon: a PNG/ICO path or a data URL (JPEG and WebP: `IconSource`); by
    /// default the app metadata's (`runtime_app_metadata`).
    icon: Option<crate::api::IconSource>,
    /// The Windows app identity (AppUserModelID); its `id` also names the app's folders. By default
    /// the metadata's `app_id`, under its name, with the app's icon.
    app_identity: Option<crate::api::AppIdentity>,
    /// How the app names itself in the User-Agent of the runtime's image and media requests; by
    /// default the metadata's `name/version`.
    user_agent: Option<String>,
    /// The native frame-time graph (also `TARVE_FRAME_OVERLAY=1`).
    frame_overlay: bool,
    /// Animation frames per second; `None` keeps native's rate.
    max_fps: Option<crate::api::MaxFps>,
    /// What the close button does without an `onCloseRequest`: quit, or hide the window.
    close_behavior: crate::api::CloseBehavior,
    /// Remember the window's bounds between runs (`<config dir>/<app>/window-state.json`).
    remember_window: crate::api::RememberWindow,
    /// URL schemes the app opens (`on_open_url`).
    protocols: Vec<String>,
    /// File types the app opens (`on_open_files`).
    file_types: Vec<crate::api::FileTypeAssociation>,
    /// A window that did not open shows its error in a dialog; `Some(false)` only prints it.
    fatal_dialog: Option<bool>,
    /// Development: a panic nothing catches shows in a message box over the window instead of
    /// ending the app (also `TARVE_DEV=1`).
    dev: Option<bool>,
    /// TypeScript's re-render after each handler. A Rust app never renders its view again: signals
    /// change the nodes that read them, so this is always as `Some(false)` asks.
    render_after_handlers: Option<bool>,
    /// Hears the panics no error boundary takes, and what native reports: the commands it refuses
    /// and its errors (as `App::on_error`, which wins over it).
    on_error: Option<crate::api::ErrorListener>,
}

/// Why `App::try_run` ended with an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The window did not open (or the automation flags are wrong).
    Startup(String),
    /// The app ended with an error: a fatal native error, a failed `--tarve-script`.
    Failed(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Startup(message) => write!(f, "the window did not open: {message}"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RunError {}

/// An app: its root view and options. `tarve::run(App)` is `App::new(App).run()`.
pub struct App<F> {
    view: F,
    options: AppOptions,
    on_error: Option<SendOnError>,
}

impl<F: FnOnce() -> V + Send + 'static, V: View> App<F> {
    pub fn new(view: F) -> Self {
        Self {
            view,
            options: AppOptions::default(),
            on_error: None,
        }
    }

    pub fn options(mut self, options: AppOptions) -> Self {
        self.options = options;
        self
    }

    /// Hears the panics no error boundary takes (effects, handlers, posted work), instead of the
    /// app ending with them, and what native reports: the commands it refuses and its errors
    /// (printed to stderr without it; a fatal one ends the app after it). Called on the app thread.
    pub fn on_error(mut self, on_error: impl Fn(&AppError) + Send + 'static) -> Self {
        self.on_error = Some(Box::new(on_error));
        self
    }

    /// Opens the window and runs until it closes. A window that does not open shows the error
    /// (stderr and a dialog) and ends the process with 1, as does an app that ends with an error.
    pub fn run(self) {
        let dialog = self.options.fatal_dialog != Some(false);
        if let Err(error) = self.try_run() {
            eprintln!("tarve: {error}");
            if let RunError::Startup(message) = &error
                && dialog
                && !automation::requested()
            {
                host::fatal_dialog("Tarve", message);
            }
            std::process::exit(1);
        }
    }

    /// Opens the window and runs until it closes; the error it ended with, if any. A panic on the
    /// app thread closes the window, then continues on the caller's thread.
    pub fn try_run(self) -> Result<(), RunError> {
        #[cfg(all(windows, feature = "installer"))]
        crate::installer::linked();
        #[cfg(feature = "updates")]
        crate::api::updates::boot();
        let script = automation::read().map_err(RunError::Startup)?;
        // The GPU device and fonts start loading while the view builds.
        host::prewarm(crate::api::renderer(&self.options).unwrap_or_default());
        type Outcome = std::thread::Result<Result<(), RunError>>;
        let slot: Arc<Mutex<Option<Outcome>>> = Arc::new(Mutex::new(None));
        let out = slot.clone();
        host::run_app(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                self.run_here(script)
            }));
            let code = match &outcome {
                Ok(Ok(())) => 0,
                Ok(Err(_)) => 1,
                Err(_) => 101,
            };
            *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
            code
        })
        .map_err(RunError::Startup)?;
        let outcome = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        match outcome {
            Some(Ok(result)) => result,
            Some(Err(panic)) => std::panic::resume_unwind(panic),
            None => Err(RunError::Failed(
                "the app thread ended without an outcome".into(),
            )),
        }
    }

    /// The app on its thread: the window opened, then the loop until it closes.
    fn run_here(self, script: Option<automation::Automation>) -> Result<(), RunError> {
        let (sender, receiver) = mpsc::channel();
        let on_error =
            self.on_error
                .map(|on_error| -> OnError {
                    let on_error: Box<dyn Fn(&AppError)> = on_error;
                    Rc::from(on_error)
                })
                .or_else(|| {
                    self.options.on_error.clone().map(|on_error| -> OnError {
                        Rc::new(move |error: &AppError| on_error(error))
                    })
                })
                .or_else(|| crate::api::dev_overlay(&self.options));
        let mut options = self.options;
        options.debug |= script.is_some();
        let mut core = Core::start(
            self.view,
            options,
            on_error,
            native::Native::default(),
            sender,
            None,
        )
        .map_err(RunError::Startup)?;
        if let Some(script) = script {
            match core.backend.host() {
                Some(host) => core.script = Some(script.start(host)),
                None => return Err(RunError::Startup("the window has no host to script".into())),
            }
        }
        core.run(receiver)
    }
}

/// Runs app code batched; a panic goes to `on_error`, or goes on unwinding.
pub(crate) fn guard_with(on_error: Option<&OnError>, work: impl FnOnce()) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| batch(work)));
    if let Err(error) = result {
        match on_error {
            Some(on_error) => on_error(&AppError::from_panic(&error)),
            None => std::panic::resume_unwind(error),
        }
    }
}

/// A refusal's message with the kind of each element it names by an id the app did not give.
#[cold]
pub(crate) fn named(error: &str) -> String {
    dom::with(|dom| dom.name_elements(error))
}

/// Runs the app `view` in a window until it closes (see `App::run`).
pub fn run<F: FnOnce() -> V + Send + 'static, V: View>(view: F) {
    App::new(view).run();
}

thread_local! {
    /// Commands the app sent (`send`), after the next flush.
    static OUTBOX: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
    /// What hears the native events of a window (`on_event`).
    static LISTENERS: RefCell<Listeners> = RefCell::new(Listeners::default());
}

type Listener = Rc<RefCell<dyn FnMut(&Event)>>;

#[derive(Default)]
struct Listeners {
    next: u64,
    /// Each listener with the window it hears (`None`: the first).
    all: FxHashMap<u64, (Option<Arc<str>>, Listener)>,
}

/// Sends `command` after the app's changes of this turn (so the nodes it names exist) to the
/// window the running code is in: a component's, or the one whose event its handler handles, as
/// each TSX window is an app of its own. Focus a node by its `id`, read its layout
/// (`Command::Layout`), capture it, scripted input (with `AppOptions::debug`). App thread only.
/// As `command` may be any, an app that calls this links every operating-system service; the
/// methods of `AppHandle` link only their own.
pub fn send(command: Command) {
    tarve_native::host::install_services();
    send_own(command);
}

/// `send` for tarve's own commands, which fill the slot of the service they ask for, if any.
pub(crate) fn send_own(command: Command) {
    let command = match crate::api::current_window() {
        Some(window) if !matches!(command, Command::ToWindow { .. }) => Command::ToWindow {
            window: window.to_string(),
            command: Box::new(command),
        },
        _ => command,
    };
    queue(command);
}

/// `send` of a command whose window is already chosen (`api::wrap`).
pub(crate) fn queue(command: Command) {
    OUTBOX.with(|outbox| outbox.borrow_mut().push(command));
}

/// Hears every native event of the window the current component is in (the first window's
/// outside `open_window`), before the element it is for handles it (app events such as `keyboard`
/// or `systemAppearance`, and the answers to what the app asked with `send`), as long as the
/// current owner lives.
pub fn on_event(listener: impl FnMut(&Event) + 'static) {
    let window = crate::api::current_window();
    let id = LISTENERS.with(|listeners| {
        let mut listeners = listeners.borrow_mut();
        let id = listeners.next;
        listeners.next += 1;
        listeners
            .all
            .insert(id, (window, Rc::new(RefCell::new(listener))));
        id
    });
    reactive::on_cleanup(move || {
        let removed = LISTENERS.with(|listeners| listeners.borrow_mut().all.remove(&id));
        drop(removed);
    });
}

/// The app thread's state.
pub(crate) struct Core<B: Backend> {
    pub backend: B,
    owner: Owner,
    /// The window and everything in it.
    root: Option<Node>,
    root_key: dom::Key,
    on_error: Option<OnError>,
    pub closed: bool,
    ready: bool,
    /// The window's options as native holds them.
    pub(crate) window: WindowOptions,
    /// Drags under way, by their source.
    drags: FxHashMap<String, dispatch::Drag>,
    script: Option<automation::Script>,
    /// The error the app ends with.
    failure: Option<String>,
    /// What batches native refused left to send.
    recovery: recovery::Recovery,
}

impl<B: Backend> Core<B> {
    /// Builds the view, compiles it and opens the window with it. `viewport` is the size the
    /// breakpoints see until the window reports its own (its `<Window>`'s size when `None`).
    pub(crate) fn start<F: FnOnce() -> V + 'static, V: View>(
        view: F,
        options: AppOptions,
        on_error: Option<OnError>,
        mut backend: B,
        events: Sender<Message>,
        viewport: Option<(f64, f64)>,
    ) -> Result<Self, String> {
        post::install(events.clone());
        #[cfg(feature = "hot")]
        crate::hot::start();
        crate::timers::reset(!B::WINDOW);
        crate::refs::set_answering(B::WINDOW);
        dom::with(|dom| dom.reset(B::system_dark));
        crate::compile::site::drop_gone();
        let owner = Owner::root();
        if let Some(on_error) = on_error.clone() {
            owner.on_error(move |error| {
                on_error(&AppError::from_panic(error));
                true
            });
        }
        crate::api::install(crate::api::Install {
            sender: events.clone(),
            owner,
            options: options.clone(),
            on_error: on_error.clone(),
        });
        let root = crate::api::view_owner(owner)
            .run(|| window::app_root(crate::props::create(view, |builder| builder)));
        let root_key = root.keys()[0];
        let (native, mut window) = dom::with(|dom| {
            dom.root = Some(root_key);
            dom.viewport = viewport.unwrap_or_else(|| window::size(dom, root_key));
            let mut moves = Moves::default();
            let native =
                compile::compile_tree(dom, root_key, &Rc::new(Font::default()), None, &mut moves)
                    .expect("the root is an element");
            let window = window::options(dom, root_key);
            dom.compiled = 0;
            dom.window_dirty = false;
            (native, window)
        });
        window.debug = options.debug;
        crate::api::window_options(&options, &mut window);
        if let Err(error) = backend.start(Start {
            window: window.clone(),
            root: native,
            options,
            events,
        }) {
            crate::api::uninstall();
            drop(root);
            owner.dispose();
            post::uninstall();
            return Err(error);
        }
        crate::api::started(backend.host());
        let mut core = Self {
            backend,
            owner,
            root: Some(root),
            root_key,
            on_error,
            closed: false,
            ready: false,
            window,
            drags: FxHashMap::default(),
            script: None,
            failure: None,
            recovery: recovery::Recovery::default(),
        };
        core.commit(false);
        Ok(core)
    }

    /// Blocks on the channel until the window closes: each wake handles every message waiting,
    /// then sends one command for all of it. The error the app ended with, if any.
    pub(crate) fn run(mut self, receiver: Receiver<Message>) -> Result<(), RunError> {
        while !self.closed {
            // Until a message comes, or the next timer is due.
            let first = match crate::timers::wait() {
                None => receiver.recv().map(Some).map_err(|_| ()),
                Some(wait) => match receiver.recv_timeout(wait) {
                    Ok(message) => Ok(Some(message)),
                    Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
                    Err(mpsc::RecvTimeoutError::Disconnected) => Err(()),
                },
            };
            let Ok(first) = first else {
                break;
            };
            let turn = crate::api::stats_start();
            let mut held = first.is_some_and(|first| self.handle(first));
            while let Ok(next) = receiver.try_recv() {
                held |= self.handle(next);
            }
            self.run_timers();
            let commit = crate::api::stats_start();
            self.commit(held);
            crate::api::stats_turn(turn, commit);
        }
        self.shutdown()
    }

    /// Runs the timers due now, each under the owner it was set under.
    pub(crate) fn run_timers(&mut self) {
        for (owner, work) in crate::timers::take_due() {
            self.run_under(owner.map(|owner| owner.id), work);
        }
    }

    /// A frame `window` was asked for showed: the frame callbacks waiting for it run.
    pub(crate) fn run_frames(&mut self, window: &crate::timers::Window, frames: u64) {
        crate::api::canvas_frame_start();
        for (owner, callback) in crate::timers::take_frames(window) {
            self.run_under(owner.map(|owner| owner.id), move || callback(frames));
        }
        crate::api::canvas_frame_end();
    }

    /// Handles one message; returns whether native holds its frame for the answer.
    pub(crate) fn handle(&mut self, message: Message) -> bool {
        match message {
            Message::Native(HostEvent {
                event,
                held,
                window: None,
            }) => {
                self.event(event);
                held
            }
            Message::Native(HostEvent {
                event,
                held,
                window: Some(window),
            }) => {
                self.window_event(window, event, held);
                false
            }
            Message::Run(work) => {
                let owner = self.owner;
                self.guard(|| owner.run(work));
                false
            }
            Message::Done(id, result) => {
                if let Some((owner, then)) = post::take_continuation(id) {
                    self.run_under(owner, move || then(result));
                }
                false
            }
            Message::Wake => {
                for (owner, work) in post::take_posted() {
                    self.run_under(owner, work);
                }
                false
            }
        }
    }

    /// The first window's view `AppHandle::remount` replaced: the old one disposed with its state,
    /// the new one sent whole.
    fn remount(&mut self, view: crate::api::View) {
        drop(self.root.take());
        let root = crate::api::view_owner(self.owner)
            .run(|| window::app_root(crate::props::create(view, |builder| builder)));
        let root_key = root.keys()[0];
        let native = dom::with(|dom| {
            dom.root = Some(root_key);
            compile::compile_root(dom, root_key).expect("the root is an element")
        });
        self.root = Some(root);
        self.root_key = root_key;
        crate::api::remounted();
        self.send_tree(
            None,
            Command::Update {
                root: Box::new(native),
            },
        );
    }

    fn run_under(&mut self, owner: Option<reactive::Id>, work: impl FnOnce()) {
        let owner = match owner {
            Some(id) => Owner { id },
            None => self.owner,
        };
        if owner.is_alive() {
            self.guard(|| owner.run(work));
        }
    }

    /// `on_event`'s listeners of `window` hear `event`.
    pub(crate) fn hear(&self, window: Option<&Arc<str>>, event: &Event) {
        let listening = LISTENERS.with(|listeners| {
            let listeners = listeners.borrow();
            (!listeners.all.is_empty()).then(|| {
                listeners
                    .all
                    .values()
                    .filter(|(at, _)| at.as_ref() == window)
                    .map(|(_, listener)| listener.clone())
                    .collect::<Vec<_>>()
            })
        });
        for listener in listening.into_iter().flatten() {
            self.guard(|| (listener.borrow_mut())(event));
        }
    }

    /// Runs app code batched; a panic goes to `on_error`, or ends the app.
    pub(crate) fn guard(&self, work: impl FnOnce()) {
        guard_with(self.on_error.as_ref(), work);
    }

    /// Sends `command`; one native refuses is reported (`report`).
    pub(crate) fn send(&mut self, command: Command) {
        if let Err(error) = self.backend.send(command) {
            self.report(format!("native refused a command: {}", named(&error)));
        }
    }

    /// Sends a command a flush made of `window`'s tree (`None`: the first's), a batch or the whole
    /// tree. A batch native refuses is reported and has the window's tree sent whole; a whole tree
    /// it refuses is reported once and sent again when the tree changes (`Recovery`).
    pub(crate) fn send_tree(&mut self, window: Option<&Arc<str>>, command: Command) {
        let whole = matches!(&command, Command::Update { .. })
            || matches!(&command, Command::ToWindow { command, .. } if matches!(**command, Command::Update { .. }));
        if !whole && !self.recovery.idle() && self.recovery.broken(window) {
            // Native holds an older tree than the one this batch changes.
            self.resend(window);
            return;
        }
        let result = self.backend.send(command);
        if result.is_ok() && self.recovery.idle() {
            return;
        }
        let place = || window.map_or_else(String::new, |window| format!(" of window {window}"));
        match result {
            Ok(()) if whole => self.recovery.sent_whole(window),
            Ok(()) => self.recovery.sent_batch(window),
            Err(error) if whole => {
                if self.recovery.refused_whole(window, &error) {
                    self.report(format!(
                        "native refused the whole tree{}: {} (sent again once it changes)",
                        place(),
                        named(&error)
                    ));
                }
            }
            Err(error) => {
                self.report(format!(
                    "native refused a command{}: {} (the window's tree is sent whole)",
                    place(),
                    named(&error)
                ));
                self.resend(window);
            }
        }
    }

    /// An error native reported for `window` (`None`: the first), taken as TypeScript takes it: a
    /// fatal one of the first window (or any not marked non-fatal before it is ready) ends the app;
    /// another is reported, and a refused batch has the window's tree sent whole on the next flush
    /// (unless a whole tree sent since replaced it).
    pub(crate) fn native_error(&mut self, window: Option<&Arc<str>>, error: ErrorReport) {
        let ErrorReport {
            fatal,
            message,
            refused,
        } = error;
        let message = match window {
            None => format!("native: {message}"),
            Some(window) => format!("native ({window}): {message}"),
        };
        if window.is_none() && (fatal == Some(true) || (!self.ready && fatal != Some(false))) {
            if let Some(on_error) = &self.on_error {
                on_error(&AppError {
                    message: message.clone(),
                });
            }
            self.fail(message);
            return;
        }
        if refused && self.recovery.superseded(window) {
            return;
        }
        self.report(message);
        if refused {
            self.resend(window);
        }
    }

    /// `window` closed: nothing refused of it waits.
    pub(crate) fn window_closed(&mut self, window: &Arc<str>) {
        self.recovery.closed(window);
    }

    /// The error the app ends with, if it does.
    #[cfg(test)]
    pub(crate) fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// `window`'s tree (`None`: the first's) goes whole on the next flush, before any batch of it.
    fn resend(&mut self, window: Option<&Arc<str>>) {
        self.recovery.going_whole(window);
        match window {
            None => dom::with(|dom| dom.replace_root = true),
            Some(window) => {
                if let Some(root) = crate::api::root_of(window) {
                    dom::with(|dom| {
                        if !dom.replace_windows.contains(&root) {
                            dom.replace_windows.push(root);
                        }
                    });
                }
            }
        }
        self.recovery.marked = true;
    }

    /// `message` to `on_error`, or to stderr.
    fn report(&self, message: String) {
        match &self.on_error {
            Some(on_error) => on_error(&AppError { message }),
            None => eprintln!("tarve: {message}"),
        }
    }

    /// Ends the app with `message`: the window closes (also under `keep_running`).
    fn fail(&mut self, message: String) {
        if self.failure.is_some() {
            return;
        }
        crate::api::ended_with(&message);
        self.failure = Some(message);
        if let Err(error) = self.backend.send(Command::Quit) {
            // Nothing reaches the window: there is no close to wait for.
            self.failure = self
                .failure
                .take()
                .map(|message| format!("{message}; quitting failed too: {error}"));
            self.closed = true;
        }
    }

    /// A native event: the app's own, the one place JSON events are read, or an element's.
    pub(crate) fn event(&mut self, event: Event) {
        self.hear(None, &event);
        let Some(event) = crate::api::event(event, None) else {
            return;
        };
        match event {
            Event::Ready(_) => {
                if !self.ready {
                    self.ready = true;
                    // Tells native the app answers every held input.
                    self.send(Command::Patch { nodes: Vec::new() });
                    if let Some(script) = &self.script {
                        script.ready();
                    }
                }
            }
            Event::Closed => self.closed = true,
            Event::CloseRequest => self.close_request(),
            Event::Error(error) => self.native_error(None, error),
            Event::SystemAppearance(appearance) => {
                dom::with(|dom| dom.set_system_dark(appearance.color_scheme == "dark"));
            }
            Event::Captured(captured) => {
                if let Some(script) = &self.script {
                    script.captured(captured);
                }
            }
            Event::Inspect(answer) => {
                if let Some(script) = &self.script {
                    script.inspected(answer);
                }
            }
            Event::Frame(frame) => self.run_frames(&None, frame.frames),
            event => self.element_event(event),
        }
    }

    fn close_request(&mut self) {
        let handler = dom::with(|dom| dom.handler(self.root_key, ON_CLOSE_REQUEST.name));
        if crate::api::back(self.root_key, None) {
            self.send(Command::CancelCloseRequest);
            return;
        }
        let Some(handler) = handler else {
            self.send(crate::api::close_command());
            return;
        };
        let mut request = None;
        self.guard(|| request = ON_CLOSE_REQUEST.call(&handler, CloseRequest::new()));
        if request.is_some_and(|request| request.default_prevented()) {
            self.send(Command::CancelCloseRequest);
        } else {
            self.send(Command::Close);
        }
    }

    /// Sends what changed (and runs the mounts of what that put on screen, which may change
    /// more), the window's options that changed and what the app sent; answers a held input that
    /// changed no node with an empty patch.
    pub(crate) fn commit(&mut self, held: bool) {
        crate::api::canvas_turn_end();
        let mut answered = false;
        if let Some(view) = crate::api::take_remount() {
            self.remount(view);
        }
        crate::api::opening(&mut |command| self.send(command));
        loop {
            let flushed = dom::with(|dom| {
                compile::flush(dom)
                    .map(|command| (command, dom.replace_root || !dom.replace_windows.is_empty()))
            });
            if let Some((command, pending)) = flushed {
                let whole = matches!(command, Command::Update { .. });
                let window_whole = matches!(&command, Command::ToWindow { command, .. } if matches!(**command, Command::Update { .. }));
                answered |= crate::api::route(command, &mut |window, command| {
                    self.send_tree(window, command)
                });
                let refused = std::mem::take(&mut self.recovery.marked);
                if whole {
                    crate::api::remounted();
                }
                // A window's tree went whole (an id or a kind its node could not change in a
                // batch), or goes whole (a kind changed in it beside other windows, or native
                // refused a batch): what else changed goes in the next flush.
                if whole || window_whole || pending || refused {
                    continue;
                }
            }
            let mounted =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| batch(run_mounts)));
            match mounted {
                Ok(true) => continue,
                Ok(false) => break,
                Err(error) => match &self.on_error {
                    Some(on_error) => on_error(&AppError::from_panic(&error)),
                    None => std::panic::resume_unwind(error),
                },
            }
        }
        crate::compile::site::drop_gone();
        crate::compile::font::purge();
        if dom::with(|dom| std::mem::take(&mut dom.window_dirty)) {
            let next = dom::with(|dom| window::options(dom, self.root_key));
            for command in window::changes(&self.window, &next) {
                self.send(command);
            }
            self.window = WindowOptions {
                debug: self.window.debug,
                ..next
            };
            crate::api::window_changes(&mut |command| self.send(command));
        }
        for command in OUTBOX.with(|outbox| std::mem::take(&mut *outbox.borrow_mut())) {
            self.send(command);
        }
        for (window, enabled) in crate::timers::frames_change() {
            self.send(crate::api::wrap(
                &window,
                Command::FrameCallbacks { enabled },
            ));
        }
        if held && !answered {
            self.send(Command::Patch { nodes: Vec::new() });
        }
        crate::api::answer_held(&mut |command| self.send(command));
    }

    /// Disposes the app (its tree, its owner, its channel) and waits for the window's thread.
    /// The error the app ended with, if any.
    pub(crate) fn shutdown(mut self) -> Result<(), RunError> {
        self.dispose();
        if let Err(error) = self.backend.finish() {
            self.failure
                .get_or_insert(format!("the window's thread ended with an error: {error}"));
        }
        if let Err(error) = crate::api::after_run(self.failure.is_some()) {
            self.failure.get_or_insert(error);
        }
        let failure = self
            .failure
            .take()
            .or_else(|| self.script.as_ref().and_then(automation::Script::failure));
        match failure {
            Some(message) => Err(RunError::Failed(message)),
            None => Ok(()),
        }
    }

    fn dispose(&mut self) {
        crate::api::uninstall();
        drop(self.root.take());
        self.owner.dispose();
        crate::timers::reset(false);
        crate::refs::set_answering(false);
        post::uninstall();
        OUTBOX.with(|outbox| outbox.borrow_mut().clear());
        let listeners = LISTENERS.with(|listeners| std::mem::take(&mut listeners.borrow_mut().all));
        drop(listeners);
        dom::with(|dom| {
            dom.root = None;
            dom.dirty.clear();
            dom.forget_gone();
        });
        crate::compile::font::release_all();
    }
}

impl<B: Backend> Drop for Core<B> {
    fn drop(&mut self) {
        if self.root.is_some() {
            self.dispose();
        }
    }
}
