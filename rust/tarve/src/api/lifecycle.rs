//! The app's life beyond its view (@tarve/core app/quit.ts): a quit its handlers may cancel
//! (`quit`, a stop signal, `relaunch`), the session's end, the last window closing under
//! `keep_running`, starting the program again, whether the app is in front (Android), Back, and
//! the errors the app reports.
use super::listeners::{Listeners, Shared, Subscription};
use super::{Error, methods, with_state};
use crate::dom::{self, Key};
use crate::event::ON_ESCAPE;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{Command, Event};

/// What asked the app to quit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitReason {
    /// `AppHandle::quit`.
    App,
    /// Ctrl+C or SIGTERM (a second one ends the process at once).
    Signal,
    /// `AppHandle::relaunch`.
    Relaunch,
}

/// `on_quit_request`'s event: `prevent_default` keeps the app running.
#[derive(Debug)]
pub struct QuitRequest {
    pub reason: QuitReason,
    prevented: Cell<bool>,
}

impl QuitRequest {
    pub fn prevent_default(&self) {
        self.prevented.set(true);
    }

    pub fn default_prevented(&self) -> bool {
        self.prevented.get()
    }
}

/// `on_session_end`'s event: why the OS ends the session (`logoff`, `shutdown`, `close`). The
/// session waits for the handlers and for each `hold` they took until it is dropped, within the
/// system's limit; `expired` turns true once it stopped waiting.
pub struct SessionEndEvent {
    pub reason: String,
    session: Rc<Session>,
}

struct Session {
    expired: Cell<bool>,
    holds: Cell<usize>,
    handled: Cell<bool>,
    ready: Cell<bool>,
}

/// Keeps the session's end waiting (a save under way) until dropped.
pub struct SessionEndHold {
    session: Rc<Session>,
}

impl SessionEndEvent {
    pub fn expired(&self) -> bool {
        self.session.expired.get()
    }

    /// Keeps the session waiting until the hold is dropped.
    pub fn hold(&self) -> SessionEndHold {
        self.session.holds.set(self.session.holds.get() + 1);
        SessionEndHold {
            session: self.session.clone(),
        }
    }
}

impl Drop for SessionEndHold {
    fn drop(&mut self) {
        self.session.holds.set(self.session.holds.get() - 1);
        session_settled(&self.session);
    }
}

fn session_settled(session: &Session) {
    if session.handled.get() && session.holds.get() == 0 && !session.ready.replace(true) {
        crate::app::queue(Command::SessionEndReady);
    }
}

/// `relaunch`'s options: `cleanup` runs once the app closed, before the program starts again.
#[derive(Default)]
pub struct RelaunchOptions {
    pub cleanup: Option<Box<dyn FnOnce()>>,
}

/// Whether the app is in front of the user (Android's activity; always active on desktops).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppLifecycleState {
    Active,
    Inactive,
    Background,
}

/// `on_back`'s options: listeners run highest `priority` first (then the latest added); `escape`
/// also runs it for an Escape no open overlay or focused control took (desktops).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BackOptions {
    pub priority: f64,
    pub escape: bool,
}

/// What `report_error` hears with an error: `listener` for a callback the app called that failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReportErrorOptions {
    pub listener: bool,
    /// What failed.
    pub event: Option<String>,
}

type BackHandler = Shared<dyn FnMut() -> bool>;

struct Back {
    handler: BackHandler,
    options: BackOptions,
    order: u64,
}

pub(crate) struct Life {
    quit_handlers: Listeners<dyn FnMut(&QuitRequest)>,
    last_window: Listeners<dyn FnMut()>,
    session_end: Listeners<dyn FnMut(&SessionEndEvent)>,
    session: Option<Rc<Session>>,
    lifecycle: AppLifecycleState,
    lifecycle_listeners: Listeners<dyn FnMut(AppLifecycleState)>,
    back: Vec<(u64, Back)>,
    back_order: u64,
    quitting: bool,
    relaunching: bool,
}

impl Default for Life {
    fn default() -> Self {
        Self {
            quit_handlers: Listeners::default(),
            last_window: Listeners::default(),
            session_end: Listeners::default(),
            session: None,
            lifecycle: lifecycle_of(tarve_native::host::lifecycle()),
            lifecycle_listeners: Listeners::default(),
            back: Vec::new(),
            back_order: 0,
            quitting: false,
            relaunching: false,
        }
    }
}

fn lifecycle_of(state: tarve_native::host::Lifecycle) -> AppLifecycleState {
    match state {
        tarve_native::host::Lifecycle::Active => AppLifecycleState::Active,
        tarve_native::host::Lifecycle::Inactive => AppLifecycleState::Inactive,
        tarve_native::host::Lifecycle::Background => AppLifecycleState::Background,
    }
}

/// A relaunch asked for: what runs once the app closed. Kept past the app's state, which goes
/// before the window's thread ends.
struct Relaunch {
    cleanup: Option<Box<dyn FnOnce()>>,
    host: Option<tarve_native::host::Host>,
}

thread_local! {
    static RELAUNCH: RefCell<Option<Relaunch>> = const { RefCell::new(None) };
}

/// A stop signal came: a relaunch under way starts nothing.
fn stopped() -> bool {
    super::signals::exit_code().is_some()
}

/// The directory the program started in: a relaunch starts from it.
static LAUNCH_DIRECTORY: std::sync::OnceLock<Option<std::path::PathBuf>> =
    std::sync::OnceLock::new();

/// Notes the launch directory (on the first app's start, before it can change).
pub(crate) fn note_launch_directory() {
    LAUNCH_DIRECTORY.get_or_init(|| std::env::current_dir().ok());
}

/// The app's events of its life.
pub(crate) fn observe(event: &Event) {
    match event {
        Event::LastWindowClosed => {
            let listeners =
                with_state(|state| state.life.last_window.snapshot()).unwrap_or_default();
            for listener in listeners {
                super::guard(|| (listener.borrow_mut())());
            }
        }
        Event::SessionEnd(end) => session_end(end.reason.clone()),
        Event::SessionEndExpired => {
            with_state(|state| {
                if let Some(session) = &state.life.session {
                    session.expired.set(true);
                }
            });
        }
        Event::Lifecycle(change) => {
            let next = match change.state {
                tarve_native::host::Lifecycle::Active => AppLifecycleState::Active,
                tarve_native::host::Lifecycle::Inactive => AppLifecycleState::Inactive,
                tarve_native::host::Lifecycle::Background => AppLifecycleState::Background,
            };
            let listeners = with_state(|state| {
                (std::mem::replace(&mut state.life.lifecycle, next) != next)
                    .then(|| state.life.lifecycle_listeners.snapshot())
            })
            .flatten();
            for listener in listeners.unwrap_or_default() {
                super::guard(|| (listener.borrow_mut())(next));
            }
        }
        _ => {}
    }
}

fn session_end(reason: String) {
    let session = Rc::new(Session {
        expired: Cell::new(false),
        holds: Cell::new(0),
        handled: Cell::new(false),
        ready: Cell::new(false),
    });
    let handlers = with_state(|state| {
        state.life.session = Some(session.clone());
        state.life.session_end.snapshot()
    })
    .unwrap_or_default();
    let event = SessionEndEvent {
        reason,
        session: session.clone(),
    };
    for handler in handlers {
        super::guard(|| (handler.borrow_mut())(&event));
    }
    session.handled.set(true);
    session_settled(&session);
}

/// Runs the quit handlers for `reason`: whether the app quits (it is quitting then).
fn quit(reason: QuitReason) -> bool {
    let Some((quitting, handlers)) =
        with_state(|state| (state.life.quitting, state.life.quit_handlers.snapshot()))
    else {
        return true;
    };
    if quitting {
        return true;
    }
    let request = QuitRequest {
        reason,
        prevented: Cell::new(false),
    };
    for handler in handlers {
        let mut returned = false;
        super::guard(|| {
            (handler.borrow_mut())(&request);
            returned = true;
        });
        // A handler that cannot decide keeps the app, as a failed onCloseRequest keeps the window.
        if !returned {
            request.prevent_default();
        }
    }
    if request.default_prevented() {
        return false;
    }
    with_state(|state| state.life.quitting = true);
    crate::app::queue(Command::Quit);
    true
}

/// A stop signal (Ctrl+C, SIGTERM): the app is asked to quit, as `quit` does; a relaunch under
/// way starts nothing. From any thread.
#[cfg(not(target_os = "android"))]
pub(crate) fn stop_signal() {
    if let Some(app) = super::active() {
        app.on_app(|_| {
            quit(QuitReason::Signal);
        });
    }
}

/// The app's thread ended its loop and the window's thread its own: a relaunch asked for runs its
/// cleanup, then starts the program again unless a stop signal came or the app failed; after a
/// stop signal the process exits as it says.
pub(crate) fn after_run(failed: bool) -> Result<(), String> {
    super::instance::app_closed();
    let result = match RELAUNCH.with(|slot| slot.borrow_mut().take()) {
        Some(relaunch) => relaunch_now(relaunch, failed),
        None => Ok(()),
    };
    if let Some(code) = super::signals::exit_code() {
        std::process::exit(code);
    }
    result
}

fn relaunch_now(relaunch: Relaunch, failed: bool) -> Result<(), String> {
    if let Some(cleanup) = relaunch.cleanup
        && let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(cleanup))
    {
        eprintln!(
            "tarve: relaunch cleanup: {}",
            crate::app::AppError::from_panic(&panic).message
        );
    }
    if failed || stopped() {
        return Ok(());
    }
    super::instance::release_all();
    let Some(cwd) = LAUNCH_DIRECTORY.get().cloned().flatten() else {
        return Err("relaunch: the directory the program started in is unknown".into());
    };
    match relaunch.host {
        Some(host) => host
            .send(Command::Relaunch { cwd })
            .map_err(|error| format!("relaunch: {error}")),
        None => Err("relaunch: this app has no native host to start the program again".into()),
    }
}

/// Runs the Back listeners (those with `escape` for an Escape): whether one took it.
fn run_back(from_escape: bool) -> bool {
    let mut handlers: Vec<(f64, u64, BackHandler)> = with_state(|state| {
        state
            .life
            .back
            .iter()
            .filter(|(_, back)| !from_escape || back.options.escape)
            .map(|(_, back)| (back.options.priority, back.order, back.handler.clone()))
            .collect()
    })
    .unwrap_or_default();
    handlers.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    for (_, _, handler) in handlers {
        let mut taken = true;
        super::guard(|| taken = (handler.borrow_mut())());
        if taken {
            return true;
        }
    }
    false
}

/// Android's Back (a close request there): the topmost open overlay closes, else a Back listener
/// takes it; whether one did (the close request is then cancelled).
pub(crate) fn back(root: Key, _window: Option<&Arc<str>>) -> bool {
    if !cfg!(target_os = "android") {
        return false;
    }
    let top = dom::with(|dom| {
        let mut top = None;
        dom.walk(root, &mut |_, el| {
            if el.live()
                && let Some((_, handler)) = el
                    .handlers()
                    .iter()
                    .find(|(name, _)| *name == ON_ESCAPE.name)
            {
                top = Some(handler.clone());
            }
        });
        top
    });
    match top {
        Some(handler) => {
            super::guard(|| {
                ON_ESCAPE.call(&handler, ());
            });
            true
        }
        None => run_back(false),
    }
}

/// An Escape no field, focus target or open overlay took: the Back listeners with `escape`.
pub(crate) fn escape_unhandled(_window: Option<&Arc<str>>) {
    run_back(true);
}

fn add<F: ?Sized + 'static>(
    listener: Shared<F>,
    at: fn(&mut Life) -> &mut Listeners<F>,
    sync: Option<fn(&Life)>,
) -> Subscription {
    let Some(id) = with_state(|state| {
        let id = at(&mut state.life).add(listener);
        if let Some(sync) = sync {
            sync(&state.life);
        }
        id
    }) else {
        return Subscription::none();
    };
    Subscription::new(move || {
        with_state(|state| {
            if at(&mut state.life).remove(id)
                && let Some(sync) = sync
            {
                sync(&state.life);
            }
        });
    })
}

/// Native follows the session's end while a handler is registered.
fn sync_session(life: &Life) {
    let count = life.session_end.len();
    if count <= 1 {
        crate::app::queue(Command::SessionEnd { watch: count == 1 });
    }
}

methods! { METHODS;
    /// Closes this window without asking its `onCloseRequest`; the first window ends the app
    /// (unless it keeps running).
    pub fn close(&self) {
        self.send(Command::Close);
    }

    /// Asks the app to quit: every `on_quit_request` handler runs, and unless one prevents it the
    /// app and all its windows close. Whether it quits. App thread only.
    pub fn quit(&self) -> bool {
        self.app_thread("quit");
        quit(QuitReason::App)
    }

    /// Hears every request to quit the app (`quit`, Ctrl+C or SIGTERM, `relaunch`).
    pub fn on_quit_request(&self, handler: impl FnMut(&QuitRequest) + 'static) -> Subscription {
        self.app_thread("on_quit_request");
        super::signals::follow();
        let handler: Shared<dyn FnMut(&QuitRequest)> = Rc::new(RefCell::new(handler));
        add(handler, |life| &mut life.quit_handlers, None)
    }

    /// Under `keep_running`: the app's last open window closed.
    pub fn on_last_window_closed(&self, listener: impl FnMut() + 'static) -> Subscription {
        self.app_thread("on_last_window_closed");
        let listener: Shared<dyn FnMut()> = Rc::new(RefCell::new(listener));
        add(listener, |life| &mut life.last_window, None)
    }

    /// Windows and Linux: the OS ends the session; it waits for the handlers (and their holds),
    /// then the app quits without asking `on_quit_request`.
    pub fn on_session_end(&self, handler: impl FnMut(&SessionEndEvent) + 'static) -> Subscription {
        self.app_thread("on_session_end");
        let handler: Shared<dyn FnMut(&SessionEndEvent)> = Rc::new(RefCell::new(handler));
        add(handler, |life| &mut life.session_end, Some(sync_session))
    }

    /// Windows and Linux: quits the app (`on_quit_request` may keep it) and, once it closed and
    /// `cleanup` ran, starts the program again with the same arguments from the directory it
    /// started in. `Ok(false)` when a handler kept the app or a stop signal quit it already.
    pub fn relaunch(&self, options: RelaunchOptions) -> Result<bool, Error> {
        self.app_thread("relaunch");
        if !cfg!(any(target_os = "windows", target_os = "linux")) {
            return Err(Error::Unsupported(format!("relaunch is not supported on {}", std::env::consts::OS)));
        }
        super::signals::follow();
        if with_state(|state| state.life.relaunching).unwrap_or(false) {
            return Ok(!stopped());
        }
        if !quit(QuitReason::Relaunch) {
            return Ok(false);
        }
        let host = with_state(|state| {
            state.life.relaunching = true;
            state.host.clone()
        })
        .flatten();
        RELAUNCH.with(|slot| *slot.borrow_mut() = Some(Relaunch { cleanup: options.cleanup, host }));
        Ok(!stopped())
    }

    /// Whether the app is in front of the user (Android; always active on desktops).
    pub fn lifecycle(&self) -> AppLifecycleState {
        with_state(|state| state.life.lifecycle).unwrap_or_else(|| lifecycle_of(tarve_native::host::lifecycle()))
    }

    /// Calls `listener` with `lifecycle()` on the app thread right after this call, then with
    /// each change.
    pub fn on_lifecycle_change(&self, listener: impl FnMut(AppLifecycleState) + 'static) -> Subscription {
        self.app_thread("on_lifecycle_change");
        let listener: Shared<dyn FnMut(AppLifecycleState)> = Rc::new(RefCell::new(listener));
        let first = Rc::downgrade(&listener);
        let subscription = add(listener, |life| &mut life.lifecycle_listeners, None);
        crate::post(move || {
            if let Some(listener) = first.upgrade() {
                let state = with_state(|state| state.life.lifecycle).unwrap_or(AppLifecycleState::Active);
                (listener.borrow_mut())(state);
            }
        });
        subscription
    }

    /// Back navigation (Android's Back): the topmost overlay closes first, then listeners run,
    /// highest priority first, until one returns true.
    pub fn on_back(&self, handler: impl FnMut() -> bool + 'static, options: BackOptions) -> Result<Subscription, Error> {
        self.app_thread("on_back");
        if !options.priority.is_finite() {
            return super::invalid("on_back priority must be a finite number");
        }
        let handler: BackHandler = Rc::new(RefCell::new(handler));
        let id = with_state(|state| {
            state.life.back_order += 1;
            let order = state.life.back_order;
            state.life.back.push((order, Back { handler, options, order }));
            order
        })
        .ok_or(Error::Closed)?;
        Ok(Subscription::new(move || {
            with_state(|state| state.life.back.retain(|(entry, _)| *entry != id));
        }))
    }

    /// The error that ended the app (a native failure); `None` while it runs well.
    pub fn error(&self) -> Option<String> {
        super::ENDED_WITH.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Reports an error the app caught but cannot handle, as its own: `on_error` hears it, or it
    /// is printed.
    pub fn report_error(&self, error: &dyn std::fmt::Display, options: ReportErrorOptions) {
        let source = if options.listener { "listener" } else { "app" };
        let message = match &options.event {
            Some(event) => format!("{source} ({event}): {error}"),
            None => format!("{source}: {error}"),
        };
        self.on_app(move |_| super::report(message));
    }

    /// A Rust app has no view to render again: signals change the nodes that read them, and what
    /// changed goes at the end of each turn of the app thread. From another thread this wakes the
    /// app thread so such a turn ends.
    pub fn update(&self) {
        self.run(|_| {});
    }

    /// What changed goes to native at the end of the app thread's turn, as `flush` asks.
    pub fn flush(&self) {
        self.run(|_| {});
    }

    /// Replaces the view of this window, its component state reset.
    pub fn remount(&self, view: impl FnOnce() -> crate::Node + Send + 'static) {
        let window = self.window.clone();
        self.run(move |state| state.windows.remount(window, Box::new(view)));
    }
}
