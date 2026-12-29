//! A window's controls and what it reports of itself (full screen, focus, zoom, its changes), and
//! the windows `open_window` opens: each an app of its own (its view, its `<Window>`) on the same
//! app thread and the same element arena, its commands routed to it by the nodes they name.
use super::listeners::{Listeners, Shared, Subscription};
use super::request::{Request, Resolver};
use super::{AppHandle, Error, methods, with_state};
use crate::app::Core;
use crate::app::backend::Backend;
use crate::compile;
use crate::components::{CloseRequest, window as window_component};
use crate::dom::{self, Key, Node};
use crate::event::ON_CLOSE_REQUEST;
use crate::reactive::{self, Owner};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{
    AppBarEdge, Command, Document, Escape, Event, NodeSet, TreeMutation, WindowOptions, WindowPopup,
};

/// `set_bounds`: the outer top-left (`x`, `y`) and the client size, in logical px (physical
/// screen px with `physical`); a field left `None` keeps its value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub physical: bool,
}

/// `show`'s options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowOptions {
    /// `false` shows the window (restoring it) without taking the foreground.
    pub activate: bool,
}

impl Default for ShowOptions {
    fn default() -> Self {
        Self { activate: true }
    }
}

/// `app_bar`'s options: the bar's thickness (logical px, default 48) and how far the window
/// reaches past the reserved strip (default 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AppBarOptions {
    pub size: Option<f64>,
    pub overlap: Option<f64>,
}

/// What the shell told the window's AppBar (`fullscreenOpen`, `fullscreenClose`, `taskbarState`,
/// `position`, `arrangeStart`, `arrangeEnd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppBarChange {
    pub change: &'static str,
}

/// A change the window went through (`minimize`, `restore`, `maximize`, `unmaximize`, `show`,
/// `hide`, `move` with its outer top-left in physical screen px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowChange {
    pub change: &'static str,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

/// Where the focus went when the window lost it: `to` the app's window that took it (`"main"` or
/// its `open_window` id) and the node there the click that took it reaches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowFocusChange {
    pub to: Option<String>,
    pub pointer_target: Option<String>,
}

/// A window `open_window` opens: its id (unique among the open windows, default `window-<n>`),
/// whether its bounds are remembered, and how it relates to the first window.
#[derive(Clone, Debug, Default)]
pub struct OpenWindowOptions {
    pub id: Option<String>,
    pub remember_window: super::RememberWindow,
    pub debug: Option<bool>,
    pub renderer: Option<tarve_native::host::RendererPreference>,
    pub msaa: Option<u32>,
    pub text_rendering: Option<super::TextRendering>,
    pub low_power: Option<bool>,
    pub keyboard_events: bool,
    pub pointer_events: bool,
    pub max_fps: Option<super::MaxFps>,
    pub close_behavior: super::CloseBehavior,
    /// Its own icon (a path or a data URL); the app's by default.
    pub icon: Option<super::IconSource>,
    /// Owned by the first window: above it, minimized and closed with it.
    pub child: bool,
    /// A modal child: no input reaches the first window until it closes.
    pub modal: bool,
    /// An OS popup at an anchor, closed when it loses the focus.
    pub popup: Option<WindowPopup>,
}

type BoolListener = dyn FnMut(bool);
type FocusListener = dyn FnMut(bool, &WindowFocusChange);
/// What runs after each change of a window's listeners.
type SyncListeners = fn(&mut WindowState, &Option<Arc<str>>);

/// What a window reports of itself, its listeners and what waits for it.
pub(crate) struct WindowState {
    fullscreen: bool,
    focused: bool,
    zoom: f64,
    handle: Option<String>,
    ready: bool,
    ready_waiters: Vec<Resolver<()>>,
    closed_waiters: Vec<Resolver<()>>,
    fullscreen_listeners: Listeners<BoolListener>,
    focus_listeners: Listeners<FocusListener>,
    zoom_listeners: Listeners<dyn FnMut(f64)>,
    change_listeners: Listeners<dyn FnMut(&WindowChange)>,
    app_bar_listeners: Listeners<dyn FnMut(&AppBarChange)>,
    pub event_listeners: Listeners<dyn FnMut(&Event)>,
    window_events: bool,
    app_bar_events: bool,
    /// Under `remember_window`: the key its bounds are kept under, and the last bounds.
    remember: Option<String>,
    pub remembered: Option<super::window_state::Saved>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            fullscreen: false,
            focused: false,
            zoom: 1.0,
            handle: None,
            ready: false,
            ready_waiters: Vec::new(),
            closed_waiters: Vec::new(),
            fullscreen_listeners: Listeners::default(),
            focus_listeners: Listeners::default(),
            zoom_listeners: Listeners::default(),
            change_listeners: Listeners::default(),
            app_bar_listeners: Listeners::default(),
            event_listeners: Listeners::default(),
            window_events: false,
            app_bar_events: false,
            remember: None,
            remembered: None,
        }
    }
}

/// A window `open_window` opened.
struct Opened {
    state: WindowState,
    root: Option<Node>,
    root_key: Key,
    owner: Owner,
    options: WindowOptions,
    close_behavior: super::CloseBehavior,
    /// Its native nodes and each one's children, as sent: what its commands are routed by.
    nodes: FxHashMap<String, Vec<String>>,
    /// Its first frame showed: native answers its held input from then on.
    ready: bool,
    /// It held an input this turn.
    held: bool,
}

#[derive(Default)]
pub(crate) struct Windows {
    pub main: WindowState,
    opened: FxHashMap<Arc<str>, Opened>,
    /// Windows whose views `open_window` builds now (`Building`).
    building: Vec<Arc<str>>,
    count: u32,
    /// `OpenWindow` commands, sent before the turn's changes.
    opening: Vec<Command>,
    /// Windows closed whose disposed nodes the next flush removes: those removes are dropped.
    closed: Vec<FxHashMap<String, Vec<String>>>,
    /// Windows a command went to this turn.
    answered: FxHashSet<Arc<str>>,
    /// Views `remount` asked for, built as the next commit starts.
    remounts: Vec<(Option<Arc<str>>, View)>,
    /// What the first window's view was built under: `remount` disposes it with the view.
    main_view: Option<Owner>,
}

pub(crate) type View = Box<dyn FnOnce() -> Node + Send>;

/// A new owner under the app's for the first window's view, the previous one's disposed (with
/// the state of the view it built).
pub(crate) fn view_owner(app: Owner) -> Owner {
    let owner = app.run(Owner::new);
    let previous = with_state(|state| state.windows.main_view.replace(owner)).flatten();
    if let Some(previous) = previous {
        previous.dispose();
    }
    owner
}

impl Windows {
    pub(crate) fn state(&mut self, window: Option<&Arc<str>>) -> Option<&mut WindowState> {
        match window {
            None => Some(&mut self.main),
            Some(id) => self.opened.get_mut(id).map(|opened| &mut opened.state),
        }
    }

    /// Whether `window` is open (or its view is being built): the first one always is while the
    /// app runs.
    pub(crate) fn is_open(&self, window: Option<&Arc<str>>) -> bool {
        window
            .is_none_or(|window| self.opened.contains_key(window) || self.building.contains(window))
    }

    pub(crate) fn remount(&mut self, window: Option<Arc<str>>, view: View) {
        self.remounts.retain(|(at, _)| *at != window);
        self.remounts.push((window, view));
    }

    /// Under `remember_window`: the key the first window's bounds are kept under.
    pub(crate) fn remember_main(&mut self, key: Option<String>) {
        self.main.remember = key;
    }

    /// The app ended: the bounds its open windows reported last are saved.
    pub(crate) fn save_remembered(&mut self) {
        let states = std::iter::once(&mut self.main)
            .chain(self.opened.values_mut().map(|opened| &mut opened.state));
        for window in states {
            if let (Some(key), Some(saved)) = (&window.remember, window.remembered.take()) {
                super::window_state::save(key, saved);
            }
        }
    }

    pub(crate) fn take_closed_waiters(&mut self) -> Vec<Resolver<()>> {
        let mut waiters = std::mem::take(&mut self.main.closed_waiters);
        for opened in self.opened.values_mut() {
            waiters.append(&mut opened.state.closed_waiters);
        }
        waiters
    }
}

/// Calls each listener (as handlers run: a panic goes to `on_error`).
fn call_each<F: ?Sized>(listeners: Vec<Shared<F>>, mut call: impl FnMut(&mut F)) {
    for listener in listeners {
        super::guard(|| call(&mut listener.borrow_mut()));
    }
}

/// What a window's own events change of its state, and the listeners they reach.
pub(crate) fn observe(event: &Event, window: Option<&Arc<str>>) {
    let listening = with_state(|state| {
        let window = state.windows.state(window)?;
        (!window.event_listeners.is_empty()).then(|| window.event_listeners.snapshot())
    })
    .flatten();
    if let Some(listeners) = listening {
        call_each(listeners, |listener| listener(event));
    }
    match event {
        Event::Ready(ready) => {
            let waiters = with_state(|state| {
                let window = state.windows.state(window)?;
                window.handle = ready.handle.clone();
                window.ready = true;
                Some(std::mem::take(&mut window.ready_waiters))
            })
            .flatten()
            .unwrap_or_default();
            for waiter in waiters {
                waiter.resolve(Ok(()));
            }
        }
        Event::Fullscreen(fullscreen) => {
            let fullscreen = fullscreen.fullscreen;
            let listeners = with_state(|state| {
                let window = state.windows.state(window)?;
                (window.fullscreen != fullscreen).then(|| {
                    window.fullscreen = fullscreen;
                    window.fullscreen_listeners.snapshot()
                })
            })
            .flatten();
            if let Some(listeners) = listeners {
                call_each(listeners, |listener| listener(fullscreen));
            }
        }
        Event::WindowFocus(focus) => {
            let change = WindowFocusChange {
                to: focus.to.clone(),
                pointer_target: focus.pointer_target.clone(),
            };
            let listeners = with_state(|state| {
                let window = state.windows.state(window)?;
                (window.focused != focus.focused).then(|| {
                    window.focused = focus.focused;
                    window.focus_listeners.snapshot()
                })
            })
            .flatten();
            if let Some(listeners) = listeners {
                call_each(listeners, |listener| listener(focus.focused, &change));
            }
        }
        Event::Zoom(zoom) => {
            let listeners = with_state(|state| {
                let window = state.windows.state(window)?;
                window.zoom = zoom.zoom;
                Some(window.zoom_listeners.snapshot())
            })
            .flatten();
            if let Some(listeners) = listeners {
                call_each(listeners, |listener| listener(zoom.zoom));
            }
        }
        Event::WindowChange(change) => {
            let change = WindowChange {
                change: change.change,
                x: change.x,
                y: change.y,
            };
            let listeners =
                with_state(|state| Some(state.windows.state(window)?.change_listeners.snapshot()))
                    .flatten();
            if let Some(listeners) = listeners {
                call_each(listeners, |listener| listener(&change));
            }
        }
        Event::AppBarChange(notice) => {
            let change = AppBarChange {
                change: notice.change,
            };
            let listeners =
                with_state(|state| Some(state.windows.state(window)?.app_bar_listeners.snapshot()))
                    .flatten();
            if let Some(listeners) = listeners {
                call_each(listeners, |listener| listener(&change));
            }
        }
        Event::WindowState(saved) => {
            #[cfg(feature = "hot")]
            if window.is_none() {
                crate::hot::window_state(saved);
            }
            with_state(|state| {
                if let Some(window) = state.windows.state(window)
                    && window.remember.is_some()
                {
                    window.remembered = Some(super::window_state::Saved::from_event(saved));
                }
            });
        }
        _ => {}
    }
}

/// Adds `listener` to the list `at` picks of `window`; `sync` runs after each change of it.
fn subscribe<F: ?Sized + 'static>(
    window: &Option<Arc<str>>,
    listener: Shared<F>,
    at: fn(&mut WindowState) -> &mut Listeners<F>,
    sync: Option<SyncListeners>,
) -> Subscription {
    let added = with_state(|state| {
        let target = state.windows.state(window.as_ref())?;
        let id = at(target).add(listener);
        if let Some(sync) = sync {
            sync(target, window);
        }
        Some(id)
    })
    .flatten();
    let Some(id) = added else {
        return Subscription::none();
    };
    let window = window.clone();
    Subscription::new(move || {
        with_state(|state| {
            if let Some(target) = state.windows.state(window.as_ref())
                && at(target).remove(id)
                && let Some(sync) = sync
            {
                sync(target, &window);
            }
        });
    })
}

/// `windowChange` events while the window has listeners for them.
fn sync_window_events(state: &mut WindowState, window: &Option<Arc<str>>) {
    let wanted = !state.change_listeners.is_empty();
    if wanted != state.window_events {
        state.window_events = wanted;
        crate::app::queue(super::wrap(
            window,
            Command::WindowEvents { enabled: wanted },
        ));
    }
}

/// `appBarChange` events while the window has listeners for them.
fn sync_app_bar_events(state: &mut WindowState, window: &Option<Arc<str>>) {
    let wanted = !state.app_bar_listeners.is_empty();
    if wanted != state.app_bar_events {
        state.app_bar_events = wanted;
        crate::app::queue(super::wrap(
            window,
            Command::AppBarEvents { enabled: wanted },
        ));
    }
}

fn finite(value: f64, what: &str) -> Result<f64, Error> {
    if value.is_finite() {
        Ok(value)
    } else {
        super::invalid(format!("{what} must be a finite number"))
    }
}

fn window_action(handle: &AppHandle, action: &str) {
    handle.send(Command::Window {
        action: action.into(),
        activate: true,
    });
}

methods! { METHODS;
    /// Shows the window, restores it if minimized and brings it to the front.
    pub fn activate(&self) {
        window_action(self, "activate");
    }

    /// Shows the window and restores it if minimized; `activate: false` leaves the foreground
    /// where it is.
    pub fn show(&self, options: ShowOptions) {
        self.send(Command::Window { action: "show".into(), activate: options.activate });
    }

    pub fn hide(&self) {
        window_action(self, "hide");
    }

    pub fn minimize(&self) {
        window_action(self, "minimize");
    }

    /// Maximizes (`true`) or restores (`false`) the window.
    pub fn set_maximized(&self, maximized: bool) {
        window_action(self, if maximized { "maximize" } else { "unmaximize" });
    }

    /// Borderless full screen on the window's monitor, or back.
    pub fn set_fullscreen(&self, fullscreen: bool) {
        window_action(self, if fullscreen { "fullscreen" } else { "exitFullscreen" });
    }

    pub fn toggle_fullscreen(&self) {
        window_action(self, "toggleFullscreen");
    }

    /// Whether the window is full screen now, as its `fullscreen` events report it.
    pub fn is_fullscreen(&self) -> bool {
        with_state(|state| state.windows.state(self.window.as_ref()).is_some_and(|window| window.fullscreen)).unwrap_or(false)
    }

    /// Called as the window enters or leaves full screen, however it happened.
    pub fn on_fullscreen_change(&self, listener: impl FnMut(bool) + 'static) -> Subscription {
        self.app_thread("on_fullscreen_change");
        let listener: Shared<BoolListener> = Rc::new(RefCell::new(listener));
        subscribe(&self.window, listener, |window| &mut window.fullscreen_listeners, None)
    }

    /// Whether the window is the active one, as its `windowFocus` events report it.
    pub fn is_focused(&self) -> bool {
        with_state(|state| state.windows.state(self.window.as_ref()).is_some_and(|window| window.focused)).unwrap_or(false)
    }

    /// Called as the window becomes or stops being the active window; on blur, where the focus went.
    pub fn on_focus_change(&self, listener: impl FnMut(bool, &WindowFocusChange) + 'static) -> Subscription {
        self.app_thread("on_focus_change");
        let listener: Shared<FocusListener> = Rc::new(RefCell::new(listener));
        subscribe(&self.window, listener, |window| &mut window.focus_listeners, None)
    }

    /// The native window (HWND, X11 window, ...) as a decimal string; `None` until it is ready.
    pub fn native_handle(&self) -> Option<String> {
        with_state(|state| state.windows.state(self.window.as_ref()).and_then(|window| window.handle.clone())).flatten()
    }

    /// Moves and/or resizes the window after it opened.
    pub fn set_bounds(&self, bounds: Bounds) -> Result<(), Error> {
        for (value, what) in [(bounds.x, "x"), (bounds.y, "y"), (bounds.width, "width"), (bounds.height, "height")] {
            if let Some(value) = value {
                finite(value, what)?;
            }
        }
        if bounds.width.is_some_and(|width| width <= 0.0) || bounds.height.is_some_and(|height| height <= 0.0) {
            return super::invalid("set_bounds width and height must be positive");
        }
        self.send(Command::WindowBounds { x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height, physical: bounds.physical });
        Ok(())
    }

    /// The whole window's opacity, 0–1 (Windows and X11).
    pub fn set_opacity(&self, opacity: f64) -> Result<(), Error> {
        let opacity = finite(opacity, "opacity")?.clamp(0.0, 1.0);
        self.send(Command::WindowOpacity { opacity });
        Ok(())
    }

    /// Called as the window is minimized, restored, maximized, unmaximized, shown, hidden or
    /// moved; native reports them only while a listener is subscribed.
    pub fn on_window_change(&self, listener: impl FnMut(&WindowChange) + 'static) -> Subscription {
        self.app_thread("on_window_change");
        let listener: Shared<dyn FnMut(&WindowChange)> = Rc::new(RefCell::new(listener));
        subscribe(&self.window, listener, |window| &mut window.change_listeners, Some(sync_window_events))
    }

    /// The window's own icon from now on: a PNG/ICO path or a data URL (JPEG and WebP: `IconSource`).
    pub fn set_icon(&self, icon: &str) -> Result<(), Error> {
        let icon = super::IconSource::from(icon);
        let bytes = super::options::icon_bytes(icon.as_str())?;
        self.send(Command::WindowIcon { icon: Some(icon.image(bytes.into())) });
        Ok(())
    }

    /// The content zoom (0.25–5).
    pub fn set_zoom(&self, zoom: f64) -> Result<(), Error> {
        let zoom = finite(zoom, "zoom")?;
        if !(0.25..=5.0).contains(&zoom) {
            return super::invalid("zoom must be from 0.25 to 5");
        }
        self.send(Command::WindowZoom { zoom });
        Ok(())
    }

    /// The content zoom now, as `zoom` events report it.
    pub fn zoom(&self) -> f64 {
        with_state(|state| state.windows.state(self.window.as_ref()).map_or(1.0, |window| window.zoom)).unwrap_or(1.0)
    }

    /// Called as the content zoom changes.
    pub fn on_zoom_change(&self, listener: impl FnMut(f64) + 'static) -> Subscription {
        self.app_thread("on_zoom_change");
        let listener: Shared<dyn FnMut(f64)> = Rc::new(RefCell::new(listener));
        subscribe(&self.window, listener, |window| &mut window.zoom_listeners, None)
    }

    /// Windows: docks the window to a screen edge as an AppBar; `None` releases it.
    pub fn app_bar(&self, edge: Option<AppBarEdge>, options: AppBarOptions) -> Result<(), Error> {
        tarve_native::host::install_app_bar();
        if options.size.is_some_and(|size| !(size > 0.0 && size.is_finite())) {
            return super::invalid("app_bar size must be a positive number");
        }
        if options.overlap.is_some_and(|overlap| !(overlap >= 0.0 && overlap.is_finite())) {
            return super::invalid("app_bar overlap must be a number of 0 or more");
        }
        self.send(Command::AppBar { edge, size: options.size, overlap: options.overlap });
        Ok(())
    }

    /// Windows: what the shell tells AppBars; the window registers as one while listened to.
    pub fn on_app_bar_change(&self, listener: impl FnMut(&AppBarChange) + 'static) -> Subscription {
        self.app_thread("on_app_bar_change");
        tarve_native::host::install_app_bar();
        let listener: Shared<dyn FnMut(&AppBarChange)> = Rc::new(RefCell::new(listener));
        subscribe(&self.window, listener, |window| &mut window.app_bar_listeners, Some(sync_app_bar_events))
    }

    /// Sends the app to the background (Android), else minimizes the window.
    pub fn move_to_background(&self) {
        window_action(self, "minimize");
    }

    /// Hears every native event of this window, before what it is for handles it.
    pub fn on_event(&self, listener: impl FnMut(&Event) + 'static) -> Subscription {
        self.app_thread("on_event");
        let listener: Shared<dyn FnMut(&Event)> = Rc::new(RefCell::new(listener));
        subscribe(&self.window, listener, |window| &mut window.event_listeners, None)
    }

    /// Completes once the window showed its first frame.
    pub fn ready(&self) -> Request<()> {
        let (request, resolver) = Request::new();
        let window = self.window.clone();
        self.run(move |state| match state.windows.state(window.as_ref()) {
            Some(target) if target.ready => resolver.resolve(Ok(())),
            Some(target) => target.ready_waiters.push(resolver),
            None => drop(resolver),
        });
        request
    }

    /// Completes once the window closed (the first window: the app ended).
    pub fn closed(&self) -> Request<()> {
        let (request, resolver) = Request::new();
        let window = self.window.clone();
        self.run(move |state| match state.windows.state(window.as_ref()) {
            Some(target) => target.closed_waiters.push(resolver),
            None => resolver.resolve(Ok(())),
        });
        request
    }

    /// Opens another window of the app showing `view` (a `<Window>` of its own), on the app
    /// thread; its handle acts on it alone (`use_app()` in its components gives it). The tray,
    /// notifications and media session stay with the first window. App thread only.
    pub fn open_window(&self, view: impl FnOnce() -> Node + 'static, options: OpenWindowOptions) -> Result<AppHandle, Error> {
        self.app_thread("open_window");
        open_window(Box::new(view), options)
    }

    /// Shows or hides the native frame-time graph.
    pub fn set_frame_overlay(&self, enabled: bool) {
        self.send(Command::FrameOverlay { enabled });
    }

    /// Animation frames per second; motion keeps its speed.
    pub fn set_max_fps(&self, fps: super::MaxFps) -> Result<(), Error> {
        self.send(fps.command()?);
        Ok(())
    }
}

fn open_window(
    view: Box<dyn FnOnce() -> Node>,
    options: OpenWindowOptions,
) -> Result<AppHandle, Error> {
    let prepared = with_state(|state| {
        let id: Arc<str> = match &options.id {
            Some(id) if !id.is_empty() => Arc::from(id.as_str()),
            _ => {
                state.windows.count += 1;
                Arc::from(format!("window-{}", state.windows.count))
            }
        };
        if state.windows.is_open(Some(&id)) {
            return Err(Error::Invalid(format!("window '{id}' is already open")));
        }
        // What can fail is decided before the view is built: nothing of it is left to undo.
        let max_fps = options
            .max_fps
            .or(state.options.max_fps)
            .map(super::MaxFps::command)
            .transpose()?;
        state.windows.building.push(id.clone());
        OTHERS.set(OTHERS.get() + 1);
        Ok((
            id,
            state.owner,
            state.sender.clone(),
            state.options.clone(),
            max_fps,
        ))
    })
    .ok_or(Error::Closed)??;
    let (id, app_owner, sender, app, max_fps) = prepared;
    let building = Building(id.clone());
    // An icon that cannot be read is reported and left out, as the first window's is.
    let window_icon = super::options::app_icon(options.icon.as_ref().or(app.icon.as_ref()))
        .and_then(|icon| match icon.image() {
            Ok(image) => image,
            Err(error) => {
                eprintln!("tarve: icon {icon}: {error}");
                None
            }
        });
    let handle = AppHandle {
        window: Some(id.clone()),
        sender,
    };
    let owner = app_owner.run(Owner::new);
    let context = handle.clone();
    let root = owner.run(move || {
        reactive::provide_context(context);
        window_component::root(crate::props::create(view, |builder| builder))
    });
    let root_key = root.keys()[0];
    set_root(&id, Some(root_key));
    let (native, mut window) = dom::with(|dom| {
        let native = compile::compile_root(dom, root_key).expect("the root is an element");
        (native, window_component::options(dom, root_key))
    });
    window.debug = options.debug.unwrap_or(app.debug);
    if options.child || options.modal {
        window.owner = Some("main".into());
        window.modal = options.modal;
    }
    window.popup = options.popup.clone();
    let remember = options.remember_window.key(&id);
    if let Some(key) = &remember {
        super::window_state::apply(key, &mut window);
    }
    let mut nodes = FxHashMap::default();
    record(&mut nodes, &native);
    let mut native = native;
    unscope_node(&mut native);
    let mut document = Document::new(window.clone(), native);
    document.renderer = options
        .renderer
        .or_else(|| super::options::renderer(&app))
        .unwrap_or_default();
    document.msaa = options.msaa.or(app.msaa);
    document.text_rendering = options
        .text_rendering
        .or(app.text_rendering)
        .map(|rendering| rendering.name().to_string());
    document.low_power = options.low_power.unwrap_or(app.low_power);
    document.keyboard_events = options.keyboard_events;
    document.pointer_events = options.pointer_events;
    document.window_icon = window_icon;
    let mut first = vec![Command::OpenWindow {
        window: id.to_string(),
        document: Box::new(document),
    }];
    if let Some(max_fps) = max_fps {
        first.push(super::wrap(&Some(id.clone()), max_fps));
    }
    with_state(|state| {
        state.windows.opening.extend(first);
        let window_state = WindowState {
            remember,
            ..WindowState::default()
        };
        state.windows.opened.insert(
            id.clone(),
            Opened {
                state: window_state,
                root: Some(root),
                root_key,
                owner,
                options: window,
                close_behavior: options.close_behavior,
                nodes,
                ready: false,
                held: false,
            },
        );
    });
    drop(building);
    Ok(handle)
}

thread_local! {
    /// How many windows `open_window` opened (or builds the view of) are open.
    static OTHERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The window whose native event runs now (`Core::window_event`).
    static EVENT_WINDOW: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
    /// The root element of each window `open_window` opened.
    static ROOTS: RefCell<Vec<(Key, Arc<str>)>> = const { RefCell::new(Vec::new()) };
}

/// Whether a window `open_window` opened is open (or being built).
pub(crate) fn other_windows() -> bool {
    OTHERS.get() != 0
}

/// The window `open_window` opened whose root is element `key`.
pub(crate) fn rooted_at(key: Key) -> Option<Arc<str>> {
    ROOTS.with_borrow(|roots| {
        roots
            .iter()
            .find(|(root, _)| *root == key)
            .map(|(_, window)| window.clone())
    })
}

/// The root element of `window` (one `open_window` opened).
pub(crate) fn root_of(window: &str) -> Option<Key> {
    ROOTS.with_borrow(|roots| {
        roots
            .iter()
            .find(|(_, at)| **at == *window)
            .map(|(root, _)| *root)
    })
}

fn set_root(window: &Arc<str>, root: Option<Key>) {
    ROOTS.with_borrow_mut(|roots| {
        roots.retain(|(_, at)| at != window);
        roots.extend(root.map(|root| (root, window.clone())));
    });
}

/// The window the running code is in: a component's, the one whose view built it (its
/// `open_window` context), else the one whose event runs now (a handler's), as each TSX window is
/// an app of its own; the first with no other window open.
pub(crate) fn current_window() -> Option<Arc<str>> {
    if OTHERS.get() == 0 {
        return None;
    }
    if reactive::current_owner().is_some() {
        return reactive::use_context::<AppHandle>().and_then(|handle| handle.window);
    }
    event_window()
}

/// The window whose native event runs now (`None`: the first's, or no event).
pub(crate) fn event_window() -> Option<Arc<str>> {
    EVENT_WINDOW.with_borrow(Clone::clone)
}

/// A new app on this thread: no other window is open.
pub(crate) fn reset() {
    OTHERS.set(0);
    EVENT_WINDOW.set(None);
    ROOTS.with_borrow_mut(Vec::clear);
}

/// A window whose view is being built: open to what its components ask (`Windows::is_open`)
/// until it opens, or until the build fails.
struct Building(Arc<str>);

impl Drop for Building {
    fn drop(&mut self) {
        let failed = with_state(|state| {
            state.windows.building.retain(|id| *id != self.0);
            !state.windows.opened.contains_key(&self.0)
        });
        if failed != Some(false) {
            OTHERS.set(OTHERS.get().saturating_sub(1));
            set_root(&self.0, None);
        }
    }
}

/// A window's event runs: what names elements by id finds that window's (`current_window`).
struct InWindow(Option<Arc<str>>);

impl InWindow {
    fn enter(window: Arc<str>) -> Self {
        Self(EVENT_WINDOW.replace(Some(window)))
    }
}

impl Drop for InWindow {
    fn drop(&mut self) {
        EVENT_WINDOW.set(self.0.take());
    }
}

/// A node and its subtree as their window takes them: the ids its app named back to those names
/// (`dom::id::scoped`).
fn unscope_node(node: &mut tarve_native::host::Node) {
    unscope_id(&mut node.id);
    for child in &mut node.children {
        unscope_node(child);
    }
}

fn unscope_id(id: &mut String) {
    if let Some((_, named)) = dom::id::unscoped(id) {
        *id = named.to_string();
    }
}

/// `command` (a flush's, of one window `open_window` opened) as that window takes it.
fn unscope(command: &mut Command) {
    match command {
        Command::Patch { nodes } => nodes.iter_mut().for_each(unscope_node),
        Command::SetNodes { nodes } => {
            for set in nodes {
                if let Some((_, named)) = dom::id::unscoped(&set.id) {
                    set.id = Arc::from(named);
                }
            }
        }
        Command::Mutate { mutations } => {
            for mutation in mutations {
                match mutation {
                    TreeMutation::Create { node } | TreeMutation::Patch { node } => {
                        unscope_node(node)
                    }
                    TreeMutation::Children { id, children } => {
                        unscope_id(id);
                        children.iter_mut().for_each(unscope_id);
                    }
                    TreeMutation::Remove { id } => unscope_id(id),
                }
            }
        }
        Command::Update { root } => unscope_node(root),
        _ => {}
    }
}

/// Window `window`'s tree compiled again whole (`compile::flush`), as the command sending it: its
/// node table is that tree's from now.
pub(crate) fn window_replaced(window: &Arc<str>, mut native: tarve_native::host::Node) -> Command {
    let mut nodes = FxHashMap::default();
    record(&mut nodes, &native);
    with_state(|state| {
        if let Some(opened) = state.windows.opened.get_mut(window) {
            opened.nodes = nodes;
        }
    });
    unscope_node(&mut native);
    Command::ToWindow {
        window: window.to_string(),
        command: Box::new(Command::Update {
            root: Box::new(native),
        }),
    }
}

/// Records `node` and its subtree in a window's node table.
fn record(nodes: &mut FxHashMap<String, Vec<String>>, node: &tarve_native::host::Node) {
    nodes.insert(
        node.id.clone(),
        node.children.iter().map(|child| child.id.clone()).collect(),
    );
    for child in &node.children {
        record(nodes, child);
    }
}

/// Forgets node `id` and what it holds in a window's node table, but the nodes `listed` (moved).
fn forget(nodes: &mut FxHashMap<String, Vec<String>>, id: &str, listed: &FxHashSet<&str>) {
    if let Some(children) = nodes.remove(id) {
        for child in children {
            if !listed.contains(child.as_str()) {
                forget(nodes, &child, listed);
            }
        }
    }
}

/// The `OpenWindow` commands queued, and the views of opened windows `remount` replaced: sent
/// before the turn's changes, which may name their nodes.
pub(crate) fn opening(send: &mut dyn FnMut(Command)) {
    let (opening, remounts) = with_state(|state| {
        let (main, opened): (Vec<_>, Vec<_>) = std::mem::take(&mut state.windows.remounts)
            .into_iter()
            .partition(|(window, _)| window.is_none());
        state.windows.remounts = main;
        let remounts: Vec<(Arc<str>, View)> = opened
            .into_iter()
            .filter_map(|(window, view)| Some((window?, view)))
            .collect();
        (std::mem::take(&mut state.windows.opening), remounts)
    })
    .unwrap_or_default();
    for command in opening {
        send(command);
    }
    for (window, view) in remounts {
        if let Some(command) = remount_opened(&window, view) {
            send(command);
        }
    }
}

/// The first window's view `remount` replaced, for the app's core to build.
pub(crate) fn take_remount() -> Option<View> {
    with_state(|state| {
        let at = state
            .windows
            .remounts
            .iter()
            .position(|(window, _)| window.is_none())?;
        Some(state.windows.remounts.remove(at).1)
    })
    .flatten()
}

/// The first window's view was sent whole: its options go again.
pub(crate) fn remounted() {
    dom::with(|dom| dom.window_dirty = true);
}

/// Replaces an opened window's view: the old one disposed (its state with it), the new one
/// built under the window's owner and sent whole.
fn remount_opened(window: &Arc<str>, view: View) -> Option<Command> {
    let (old_root, owner, handle) = with_state(|state| {
        let handle = state.handle(Some(window.clone()));
        let opened = state.windows.opened.get_mut(window)?;
        Some((opened.root.take(), opened.owner, handle))
    })
    .flatten()?;
    drop(old_root);
    let root = owner.run(move || {
        reactive::provide_context(handle);
        window_component::root(crate::props::create(view, |builder| builder))
    });
    let root_key = root.keys()[0];
    set_root(window, Some(root_key));
    let native =
        dom::with(|dom| compile::compile_root(dom, root_key).expect("the root is an element"));
    let mut nodes = FxHashMap::default();
    record(&mut nodes, &native);
    with_state(|state| {
        if let Some(opened) = state.windows.opened.get_mut(window) {
            opened.nodes = nodes;
            opened.root = Some(root);
            opened.root_key = root_key;
        }
    });
    let mut native = native;
    unscope_node(&mut native);
    Some(Command::ToWindow {
        window: window.to_string(),
        command: Box::new(Command::Update {
            root: Box::new(native),
        }),
    })
}

/// Sends a flush's command, split by window when `open_window` opened any: each window's nodes
/// go to it, `send` told which (`None`: the first). Whether the first window got any.
pub(crate) fn route(command: Command, send: &mut dyn FnMut(Option<&Arc<str>>, Command)) -> bool {
    let only_main =
        with_state(|state| state.windows.opened.is_empty() && state.windows.closed.is_empty())
            .unwrap_or(true);
    if only_main {
        send(None, command);
        return true;
    }
    let split = with_state(|state| {
        let split = split(&mut state.windows, command);
        state.windows.closed.clear();
        split
    })
    .unwrap_or_default();
    let mut main = false;
    for (window, command) in split {
        // A window whose tree goes whole with the next flush (a node's kind changed in it) takes
        // that instead of its part of this batch.
        if going_whole(window.as_ref()) {
            continue;
        }
        match window {
            None => {
                main = true;
                send(None, command);
            }
            Some(window) => {
                with_state(|state| state.windows.answered.insert(window.clone()));
                let mut command = command;
                unscope(&mut command);
                send(
                    Some(&window),
                    Command::ToWindow {
                        window: window.to_string(),
                        command: Box::new(command),
                    },
                );
            }
        }
    }
    main
}

/// Whether `window`'s tree (`None`: the first's) goes whole with the next flush.
fn going_whole(window: Option<&Arc<str>>) -> bool {
    dom::with(|dom| match window {
        None => dom.replace_root,
        Some(window) => root_of(window).is_some_and(|root| dom.replace_windows.contains(&root)),
    })
}

/// Which window holds node `id`: `Some(None)` the first, `None` a closed one's (dropped).
fn holder(windows: &Windows, id: &str) -> Option<Option<Arc<str>>> {
    if let Some((window, _)) = windows
        .opened
        .iter()
        .find(|(_, opened)| opened.nodes.contains_key(id))
    {
        return Some(Some(window.clone()));
    }
    if windows.closed.iter().any(|nodes| nodes.contains_key(id)) {
        return None;
    }
    Some(None)
}

/// The window element `id`'s node is in as the elements stand (`Some(None)`: the first): the one
/// whose root its ancestors reach, else the one holding the node (`holder`).
fn shown_in(windows: &Windows, id: &str) -> Option<Option<Arc<str>>> {
    let top = dom::with(|dom| {
        let mut key = dom.key_of_wire(id)?;
        while let Some(parent) = dom.get(key).and_then(|el| el.parent) {
            key = parent;
        }
        Some((key, dom.root == Some(key)))
    });
    match top {
        Some((_, true)) => Some(None),
        Some((top, false)) => match windows
            .opened
            .iter()
            .find(|(_, opened)| opened.root_key == top)
        {
            Some((window, _)) => Some(Some(window.clone())),
            None => holder(windows, id),
        },
        None => holder(windows, id),
    }
}

/// The window holding native node `id` as the batches routed so far left it: `Some(None)` the
/// first, `None` one closed since (`holder`).
pub(crate) fn node_window(id: &str) -> Option<Option<Arc<str>>> {
    with_state(|state| holder(&state.windows, id)).unwrap_or(Some(None))
}

/// Whether the next batch goes to windows `open_window` opened, or to one closed since the last.
pub(crate) fn routes_windows() -> bool {
    other_windows() || with_state(|state| !state.windows.closed.is_empty()).unwrap_or(false)
}

/// Groups `items` by the window `of` names; keeps the order within each.
fn group<T>(
    items: Vec<T>,
    mut of: impl FnMut(&T) -> Option<Option<Arc<str>>>,
) -> Vec<(Option<Arc<str>>, Vec<T>)> {
    let mut groups: Vec<(Option<Arc<str>>, Vec<T>)> = Vec::new();
    for item in items {
        let Some(window) = of(&item) else {
            continue;
        };
        match groups.iter_mut().find(|(at, _)| *at == window) {
            Some((_, list)) => list.push(item),
            None => groups.push((window, vec![item])),
        }
    }
    groups
}

fn split(windows: &mut Windows, command: Command) -> Vec<(Option<Arc<str>>, Command)> {
    match command {
        // No element changes window in a batch of patches alone: that takes a list's mutation.
        Command::Patch { nodes } => group(nodes, |node| holder(windows, &node.id))
            .into_iter()
            .map(|(window, nodes)| (window, Command::Patch { nodes }))
            .collect(),
        Command::SetNodes { nodes } => group(nodes, |set: &NodeSet| holder(windows, &set.id))
            .into_iter()
            .map(|(window, nodes)| (window, Command::SetNodes { nodes }))
            .collect(),
        Command::Mutate { mutations } => {
            // What the batch makes or changes goes to the window its element is in now (one that
            // moved to another window's tree leaves it to that window's whole tree, `Dom::settle`);
            // a node it removes, whose element may be gone, to the window holding it.
            let routed = group(mutations, |mutation| match mutation {
                TreeMutation::Create { node } | TreeMutation::Patch { node } => {
                    shown_in(windows, &node.id)
                }
                TreeMutation::Children { id, .. } => shown_in(windows, id),
                TreeMutation::Remove { id } => holder(windows, id),
            });
            for (window, mutations) in &routed {
                let Some(opened) = window
                    .as_ref()
                    .and_then(|window| windows.opened.get_mut(window))
                else {
                    continue;
                };
                // A removed node goes with what it holds but what a list of the batch moves (tree.rs
                // `remove_subtrees`).
                let listed: FxHashSet<&str> = mutations
                    .iter()
                    .filter_map(|mutation| match mutation {
                        TreeMutation::Children { children, .. } => Some(children),
                        _ => None,
                    })
                    .flatten()
                    .map(String::as_str)
                    .collect();
                for mutation in mutations {
                    match mutation {
                        TreeMutation::Create { node } => record(&mut opened.nodes, node),
                        TreeMutation::Children { id, children } => {
                            opened.nodes.insert(id.clone(), children.clone());
                        }
                        TreeMutation::Remove { id } => forget(&mut opened.nodes, id, &listed),
                        TreeMutation::Patch { .. } => {}
                    }
                }
            }
            routed
                .into_iter()
                .map(|(window, mutations)| (window, Command::Mutate { mutations }))
                .collect()
        }
        // A window's tree sent whole (`window_replaced`): to it, unless it closed since.
        Command::ToWindow { window, command } => {
            match windows.opened.get_key_value(window.as_str()) {
                Some((window, _)) => vec![(Some(window.clone()), *command)],
                None => Vec::new(),
            }
        }
        command => vec![(None, command)],
    }
}

/// The changes of each opened window's `<Window>` options, as commands for it.
pub(crate) fn window_changes(send: &mut dyn FnMut(Command)) {
    let commands = with_state(|state| {
        let mut commands = Vec::new();
        for (id, opened) in &mut state.windows.opened {
            let next = dom::with(|dom| window_component::options(dom, opened.root_key));
            for command in window_component::changes(&opened.options, &next) {
                commands.push(Command::ToWindow {
                    window: id.to_string(),
                    command: Box::new(command),
                });
            }
            opened.options = WindowOptions {
                debug: opened.options.debug,
                owner: opened.options.owner.clone(),
                modal: opened.options.modal,
                popup: opened.options.popup.clone(),
                ..next
            };
        }
        commands
    })
    .unwrap_or_default();
    for command in commands {
        send(command);
    }
}

/// Answers the held input of each opened window no command went to this turn.
pub(crate) fn answer_held(send: &mut dyn FnMut(Command)) {
    let held = with_state(|state| {
        let windows = &mut state.windows;
        let answered = std::mem::take(&mut windows.answered);
        let mut held = Vec::new();
        for (id, opened) in &mut windows.opened {
            if std::mem::take(&mut opened.held) && !answered.contains(id) {
                held.push(id.clone());
            }
        }
        held
    })
    .unwrap_or_default();
    for window in held {
        send(Command::ToWindow {
            window: window.to_string(),
            command: Box::new(Command::Patch { nodes: Vec::new() }),
        });
    }
}

/// A window `open_window` opened closed: its view goes, its listeners hear nothing more and what
/// waits for its answers ends with `Error::Closed`.
fn closed(window: &Arc<str>) {
    let opened = with_state(|state| {
        let mut opened = state.windows.opened.remove(window)?;
        super::system::window_closed(state, window);
        super::device::window_closed(state, window);
        if let Some(key) = &opened.state.remember
            && let Some(saved) = opened.state.remembered.take()
        {
            super::window_state::save(key, saved);
        }
        state.windows.closed.push(std::mem::take(&mut opened.nodes));
        Some((
            opened,
            state.take_pending(window),
            state.clipboard.window_closed(window),
        ))
    })
    .flatten();
    if let Some((mut opened, pending, clipboard)) = opened {
        drop((pending, clipboard));
        crate::timers::window_closed(&Some(window.clone()));
        super::canvas::window_closed(window);
        let waiters = std::mem::take(&mut opened.state.closed_waiters);
        drop(opened.root.take());
        opened.owner.dispose();
        drop(opened);
        OTHERS.set(OTHERS.get().saturating_sub(1));
        set_root(window, None);
        for waiter in waiters {
            waiter.resolve(Ok(()));
        }
    }
}

impl<B: Backend> Core<B> {
    /// An event of a window `open_window` opened: its life, Escape and close requests by its own
    /// root; the rest as the first window's.
    pub(crate) fn window_event(&mut self, window: Arc<str>, event: Event, held: bool) {
        let _in = InWindow::enter(window.clone());
        let root = with_state(|state| {
            let opened = state.windows.opened.get_mut(&window)?;
            opened.held |= held;
            Some(opened.root_key)
        })
        .flatten();
        let Some(root) = root else {
            return;
        };
        self.hear(Some(&window), &event);
        let Some(event) = super::event(event, Some(&window)) else {
            return;
        };
        let to_window = |command: Command| Command::ToWindow {
            window: window.to_string(),
            command: Box::new(command),
        };
        match event {
            Event::Ready(_) => {
                let first = with_state(|state| {
                    state
                        .windows
                        .opened
                        .get_mut(&window)
                        .is_some_and(|opened| !std::mem::replace(&mut opened.ready, true))
                });
                if first == Some(true) {
                    self.send(to_window(Command::Patch { nodes: Vec::new() }));
                }
            }
            Event::Closed => {
                closed(&window);
                self.window_closed(&window);
            }
            Event::Frame(frame) => self.run_frames(&Some(window.clone()), frame.frames),
            Event::CloseRequest => {
                let handler = dom::with(|dom| dom.handler(root, ON_CLOSE_REQUEST.name));
                let command = match handler {
                    None => {
                        let hide = with_state(|state| {
                            state.windows.opened.get(&window).is_some_and(|opened| {
                                opened.close_behavior == super::CloseBehavior::Hide
                            })
                        });
                        if hide == Some(true) {
                            Command::Window {
                                action: "hide".into(),
                                activate: true,
                            }
                        } else {
                            Command::Close
                        }
                    }
                    Some(handler) => {
                        let mut request = None;
                        self.guard(|| {
                            request = ON_CLOSE_REQUEST.call(&handler, CloseRequest::new())
                        });
                        if request.is_some_and(|request| request.default_prevented()) {
                            Command::CancelCloseRequest
                        } else {
                            Command::Close
                        }
                    }
                };
                self.send(to_window(command));
            }
            Event::Escape(Escape { target }) => self.escape_in(root, Some(&window), target),
            Event::Error(error) => self.native_error(Some(&window), error),
            Event::SystemAppearance(appearance) => {
                dom::with(|dom| dom.set_system_dark(appearance.color_scheme == "dark"))
            }
            event => self.element_event(event),
        }
    }
}

#[cfg(test)]
pub(crate) fn opened_count() -> usize {
    with_state(|state| state.windows.opened.len()).unwrap_or(0)
}
