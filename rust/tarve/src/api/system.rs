//! The system's state (@tarve/core app/system-state.ts, viewport.ts): power, battery, network,
//! memory pressure, locale and monitors, read once or followed (native follows a topic only while
//! it has listeners), keeping the system awake, starting at sign-in, the system's look and the
//! window's viewport.
use super::listeners::{Listeners, Shared, Subscription};
use super::request::Request;
use super::{AppHandle, Error, State, functions, methods, unexpected, with_state};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{self, Command, Event, Insets};

pub use tarve_native::host::{ForcedColors, Screen as ScreenInfo, ScreenPoint};

/// Whether the system runs on battery (`None`: unknown), or why it cannot tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PowerState {
    Supported { on_battery: Option<bool> },
    Unsupported { error: String },
}

/// A power change: the state and, for a suspend or a resume, which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerChange {
    pub state: PowerState,
    /// `suspend` or `resume`.
    pub event: Option<String>,
}

/// The battery as the DOM Battery Status API has it (seconds; level 0–1).
#[derive(Clone, Debug, PartialEq)]
pub enum BatteryStatus {
    Supported {
        present: bool,
        level: Option<f64>,
        charging: bool,
        charging_time: Option<f64>,
        discharging_time: Option<f64>,
    },
    Unsupported {
        error: String,
    },
}

/// Online, and on a metered connection (`None`: unknown).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkStatus {
    Supported { online: bool, metered: Option<bool> },
    Unsupported { error: String },
}

/// The system is low on memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryPressure {
    Supported { low: bool },
    Unsupported { error: String },
}

/// The user's languages and regional formats (CLDR date patterns; first day of the week 1 Monday …
/// 7 Sunday).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locale {
    pub languages: Vec<String>,
    pub format_locale: String,
    pub region: Option<String>,
    pub short_date: String,
    pub long_date: Option<String>,
    pub short_time: String,
    pub long_time: String,
    pub hour12: bool,
    pub first_day_of_week: u8,
    pub decimal_separator: String,
    pub group_separator: String,
    pub currency: Option<String>,
    pub currency_symbol: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SystemLocale {
    Supported(Box<Locale>),
    Unsupported { error: String },
}

/// `keep_awake`'s options: the screen too, and why (Linux lists it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeepAwakeOptions {
    pub display: bool,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepAwakeResult {
    pub supported: bool,
    pub error: Option<String>,
}

/// A hold on the system staying awake: every hold counts until released.
pub struct KeepAwakeHold {
    pub result: Request<KeepAwakeResult>,
    hold: u64,
    app: AppHandle,
}

/// `start_at_login`'s options: the entry's id (default the app's), the arguments it starts with,
/// and what runs (default this executable).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartAtLoginOptions {
    pub id: Option<String>,
    pub args: Vec<String>,
    pub command: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartAtLoginResult {
    pub supported: bool,
    pub enabled: bool,
    pub error: Option<String>,
}

/// Every monitor and the pointer's screen position (physical px; `None` where unknown).
#[derive(Clone, Debug, PartialEq)]
pub struct Screens {
    pub screens: Vec<ScreenInfo>,
    pub cursor: Option<ScreenPoint>,
}

/// The system's look: light or dark, accent colour, more contrast, a forced palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemAppearance {
    pub color_scheme: host::ColorScheme,
    pub accent_color: Option<String>,
    pub high_contrast: bool,
    pub forced_colors: Option<ForcedColors>,
}

/// Portrait when taller than wide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportOrientation {
    Portrait,
    Landscape,
}

/// `Coarse` for a finger, `Fine` for a mouse (CSS `pointer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportPointer {
    Coarse,
    Fine,
}

/// What covers each edge of the window, each part on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportInsets {
    pub system_bars: Insets,
    pub display_cutout: Insets,
    pub keyboard: Insets,
}

/// The window and system the UI renders for: content size and orientation, the pointer, the
/// system text size, whether to animate, and what covers the window's edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
    pub orientation: ViewportOrientation,
    pub pointer: ViewportPointer,
    pub font_scale: f64,
    pub reduced_motion: bool,
    pub safe_area: Insets,
    pub insets: ViewportInsets,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Topic {
    Battery,
    Locale,
    Memory,
    Network,
    Power,
    Screens,
}

impl Topic {
    fn name(self) -> &'static str {
        match self {
            Self::Battery => "battery",
            Self::Locale => "locale",
            Self::Memory => "memory",
            Self::Network => "network",
            Self::Power => "power",
            Self::Screens => "screens",
        }
    }
}

/// A topic's state as its listeners take it.
#[derive(Clone)]
enum Value {
    Power(PowerState, Option<String>),
    Battery(BatteryStatus),
    Network(NetworkStatus),
    Memory(MemoryPressure),
    Locale(SystemLocale),
    Screens(Vec<ScreenInfo>),
}

type Listener = dyn FnMut(&Value);

struct Environment {
    font_scale: f64,
    reduced_motion: bool,
    pointer: ViewportPointer,
    high_contrast: bool,
    forced_colors: Option<ForcedColors>,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            font_scale: 1.0,
            reduced_motion: false,
            pointer: if cfg!(target_os = "android") {
                ViewportPointer::Coarse
            } else {
                ViewportPointer::Fine
            },
            high_contrast: false,
            forced_colors: None,
        }
    }
}

#[derive(Default)]
pub(crate) struct System {
    listeners: FxHashMap<Topic, Listeners<Listener>>,
    /// The last state of each topic native follows: a new listener gets it at once.
    last: FxHashMap<Topic, Value>,
    watched: Vec<Topic>,
    sync_queued: bool,
    /// The keep-awake holds, each with the window it was made in: native holds the system awake
    /// for a window, until it closes (TypeScript's app is a window).
    holds: Vec<(u64, Option<Arc<str>>, KeepAwakeOptions)>,
    next_hold: u64,
    environment: Environment,
    safe_area: Insets,
    insets: ViewportInsets,
    appearance: Listeners<dyn FnMut(&SystemAppearance)>,
}

fn unsupported(error: &Option<String>) -> String {
    error.clone().unwrap_or_else(|| "not supported".into())
}

fn power_of(answer: &host::PowerState) -> PowerState {
    if answer.supported {
        PowerState::Supported {
            on_battery: answer.on_battery.flatten(),
        }
    } else {
        PowerState::Unsupported {
            error: unsupported(&answer.error),
        }
    }
}

fn battery_of(answer: &host::BatteryState) -> BatteryStatus {
    if !answer.supported {
        return BatteryStatus::Unsupported {
            error: unsupported(&answer.error),
        };
    }
    BatteryStatus::Supported {
        present: answer.present.unwrap_or(false),
        level: answer.level.flatten(),
        charging: answer.charging.unwrap_or(false),
        charging_time: answer.charging_time.flatten(),
        discharging_time: answer.discharging_time.flatten(),
    }
}

fn network_of(answer: &host::NetworkState) -> NetworkStatus {
    if answer.supported {
        NetworkStatus::Supported {
            online: answer.online.unwrap_or(false),
            metered: answer.metered.flatten(),
        }
    } else {
        NetworkStatus::Unsupported {
            error: unsupported(&answer.error),
        }
    }
}

fn memory_of(answer: &host::MemoryPressure) -> MemoryPressure {
    if answer.supported {
        MemoryPressure::Supported { low: answer.low }
    } else {
        MemoryPressure::Unsupported {
            error: unsupported(&answer.error),
        }
    }
}

fn locale_of(answer: &host::LocaleState) -> SystemLocale {
    if !answer.supported {
        return SystemLocale::Unsupported {
            error: unsupported(&answer.error),
        };
    }
    SystemLocale::Supported(Box::new(Locale {
        languages: answer.languages.clone().unwrap_or_default(),
        format_locale: answer.format_locale.clone().unwrap_or_default(),
        region: answer.region.clone().flatten(),
        short_date: answer.short_date.clone().unwrap_or_default(),
        long_date: answer.long_date.clone().flatten(),
        short_time: answer.short_time.clone().unwrap_or_default(),
        long_time: answer.long_time.clone().unwrap_or_default(),
        hour12: answer.hour12.unwrap_or(false),
        first_day_of_week: answer.first_day_of_week.unwrap_or(1),
        decimal_separator: answer.decimal_separator.clone().unwrap_or_default(),
        group_separator: answer.group_separator.clone().unwrap_or_default(),
        currency: answer.currency.clone().flatten(),
        currency_symbol: answer.currency_symbol.clone().unwrap_or_default(),
    }))
}

/// A followed topic's event as its value (answers to reads carry a request id and are theirs).
fn value_of(event: &Event) -> Option<(Topic, Value)> {
    Some(match event {
        Event::Power(answer) if answer.request_id.is_none() => (
            Topic::Power,
            Value::Power(power_of(answer), answer.event.clone()),
        ),
        Event::Battery(answer) if answer.request_id.is_none() => {
            (Topic::Battery, Value::Battery(battery_of(answer)))
        }
        Event::Network(answer) if answer.request_id.is_none() => {
            (Topic::Network, Value::Network(network_of(answer)))
        }
        Event::MemoryPressure(answer) if answer.request_id.is_none() => {
            (Topic::Memory, Value::Memory(memory_of(answer)))
        }
        Event::Locale(answer) if answer.request_id.is_none() => {
            (Topic::Locale, Value::Locale(locale_of(answer)))
        }
        Event::ScreensChange(change) => (Topic::Screens, Value::Screens(change.screens.clone())),
        _ => return None,
    })
}

/// The topics native follows: those with listeners, sent once at the end of the turn.
fn sync_watch(system: &mut System) {
    if std::mem::replace(&mut system.sync_queued, true) {
        return;
    }
    crate::post(|| {
        with_state(|state| {
            let system = &mut state.system;
            system.sync_queued = false;
            let mut now: Vec<Topic> = system
                .listeners
                .iter()
                .filter(|(_, listeners)| !listeners.is_empty())
                .map(|(topic, _)| *topic)
                .collect();
            now.sort();
            if now == system.watched {
                return;
            }
            system.last.retain(|topic, _| now.contains(topic));
            system.watched = now.clone();
            crate::app::queue(Command::SystemWatch {
                topics: now.iter().map(|topic| topic.name().to_string()).collect(),
            });
        });
    });
}

fn subscribe(topic: Topic, listener: Shared<Listener>) -> Subscription {
    host::install_system_state();
    let Some((id, last)) = with_state(|state| {
        let system = &mut state.system;
        let id = system
            .listeners
            .entry(topic)
            .or_default()
            .add(listener.clone());
        let last = system.last.get(&topic).cloned();
        sync_watch(system);
        (id, last)
    }) else {
        return Subscription::none();
    };
    if let Some(value) = last {
        let replay = listener.clone();
        crate::post(move || {
            if with_state(|state| {
                state
                    .system
                    .listeners
                    .get(&topic)
                    .is_some_and(|listeners| listeners.contains(id))
            })
            .unwrap_or(false)
            {
                super::guard(|| (replay.borrow_mut())(&value));
            }
        });
    }
    Subscription::new(move || {
        with_state(|state| {
            if state
                .system
                .listeners
                .get_mut(&topic)
                .is_some_and(|listeners| listeners.remove(id))
            {
                sync_watch(&mut state.system);
            }
        });
    })
}

/// The system's state events, the window's environment and safe area, and the system's look.
pub(crate) fn observe(event: &Event) {
    match event {
        Event::Environment(environment) => {
            let changed = with_state(|state| {
                let current = &mut state.system.environment;
                let contrast = current.high_contrast != environment.high_contrast
                    || current.forced_colors != environment.forced_colors;
                *current = Environment {
                    font_scale: environment.font_scale,
                    reduced_motion: environment.reduced_motion,
                    pointer: if environment.pointer == "coarse" {
                        ViewportPointer::Coarse
                    } else {
                        ViewportPointer::Fine
                    },
                    high_contrast: environment.high_contrast,
                    forced_colors: environment.forced_colors.clone(),
                };
                contrast
            })
            .unwrap_or(false);
            if changed {
                appearance_changed(None);
            }
            return;
        }
        Event::SafeArea(area) => {
            with_state(|state| {
                state.system.safe_area = area.safe_area;
                state.system.insets = ViewportInsets {
                    system_bars: area.system_bars,
                    display_cutout: area.display_cutout,
                    keyboard: area.keyboard,
                };
            });
            return;
        }
        Event::SystemAppearance(appearance) => {
            appearance_changed(Some(appearance));
            return;
        }
        _ => {}
    }
    let Some((topic, value)) = value_of(event) else {
        return;
    };
    let listeners = with_state(|state| {
        let system = &mut state.system;
        let listening = system
            .listeners
            .get(&topic)
            .is_some_and(|listeners| !listeners.is_empty());
        if !listening && !system.watched.contains(&topic) {
            return None;
        }
        // Kept while native follows the topic: native reports a state only when it changes.
        system.last.insert(topic, value.clone());
        listening.then(|| system.listeners[&topic].snapshot())
    })
    .flatten();
    for listener in listeners.unwrap_or_default() {
        super::guard(|| (listener.borrow_mut())(&value));
    }
}

fn appearance_changed(appearance: Option<&host::SystemAppearance>) {
    let listeners = with_state(|state| state.system.appearance.snapshot()).unwrap_or_default();
    if listeners.is_empty() {
        return;
    }
    let mut current = system_appearance();
    if let Some(appearance) = appearance {
        current.color_scheme = if appearance.color_scheme == "dark" {
            host::ColorScheme::Dark
        } else {
            host::ColorScheme::Light
        };
        current.accent_color = appearance.accent_color.clone();
    }
    for listener in listeners {
        super::guard(|| (listener.borrow_mut())(&current));
    }
}

fn read<T: Send + 'static>(
    app: &AppHandle,
    topic: &'static str,
    pick: impl FnOnce(Event) -> Result<T, Error> + Send + 'static,
) -> Request<T> {
    host::install_system_state();
    app.request(
        move |request_id| {
            Command::SystemState(host::SystemState {
                request_id,
                topic: topic.into(),
            })
        },
        pick,
    )
}

/// The id of the sign-in entry the packages write for this app.
fn default_login_id() -> String {
    let metadata = super::window_state::metadata();
    let setup = |name: &str| {
        let kept: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
            .collect();
        let trimmed = kept.trim_start_matches(|c: char| !c.is_ascii_alphabetic());
        if trimmed.is_empty() {
            "TarveApp".to_string()
        } else {
            trimmed.to_string()
        }
    };
    if let Some(id) = &metadata.app_id {
        return id.clone();
    }
    if cfg!(windows)
        && let Some(name) = &metadata.name
    {
        return setup(name);
    }
    let command = super::associations::launch_command();
    let file = std::path::Path::new(command.last().map_or("TarveApp", String::as_str));
    if cfg!(windows) {
        return setup(
            &file
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
    }
    file.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "TarveApp".into())
}

fn login(
    app: &AppHandle,
    enabled: Option<bool>,
    options: StartAtLoginOptions,
) -> Result<Request<StartAtLoginResult>, Error> {
    host::install_start_at_login();
    let id = options.id.unwrap_or_else(default_login_id);
    if id.is_empty() || id.chars().count() > 128 || id.contains(['\\', '/', '\0']) {
        return super::invalid("start_at_login id must be 1-128 characters without slashes");
    }
    if options.command.as_ref().is_some_and(Vec::is_empty) {
        return super::invalid("start_at_login command must name what runs");
    }
    let mut command = options
        .command
        .unwrap_or_else(super::associations::launch_command);
    command.extend(options.args);
    let name = super::window_state::metadata()
        .name
        .clone()
        .unwrap_or_else(|| id.clone());
    let command = if enabled.is_some() {
        command
    } else {
        Vec::new()
    };
    Ok(app.request(
        move |request_id| {
            Command::StartAtLogin(host::StartAtLogin {
                request_id,
                id,
                name,
                command,
                enabled,
            })
        },
        |event| match event {
            Event::StartAtLogin(answer) => Ok(StartAtLoginResult {
                supported: answer.supported,
                enabled: answer.enabled,
                error: answer.error,
            }),
            _ => unexpected("start_at_login"),
        },
    ))
}

/// Sends the keep-awake the holds made in `window` ask for.
fn sync_awake(window: &Option<Arc<str>>) -> Request<KeepAwakeResult> {
    let name = super::window_state::metadata()
        .name
        .clone()
        .unwrap_or_default();
    with_state(|state| {
        let holds: Vec<&KeepAwakeOptions> = state
            .system
            .holds
            .iter()
            .filter(|(_, at, _)| at == window)
            .map(|(_, _, hold)| hold)
            .collect();
        let system = !holds.is_empty();
        let display = holds.iter().any(|hold| hold.display);
        let reason = holds
            .iter()
            .rev()
            .find(|hold| !hold.reason.is_empty())
            .map(|hold| hold.reason.clone())
            .unwrap_or_default();
        state.request(
            window,
            move |request_id| {
                Command::KeepAwake(host::KeepAwake {
                    request_id,
                    system,
                    display,
                    name,
                    reason,
                })
            },
            |event| match event {
                Event::KeepAwake(answer) => Ok(KeepAwakeResult {
                    supported: answer.supported,
                    error: answer.error,
                }),
                _ => unexpected("keep_awake"),
            },
        )
    })
    .unwrap_or_else(|| Request::done(Err(Error::Closed)))
}

/// Window `window` closed: native let its keep-awake go with it, and its holds go.
pub(crate) fn window_closed(state: &mut State, window: &Arc<str>) {
    state
        .system
        .holds
        .retain(|(_, at, _)| at.as_ref() != Some(window));
}

impl KeepAwakeHold {
    /// Lets the hold go.
    pub fn release(&self) -> Request<()> {
        let hold = self.hold;
        let (request, resolver) = Request::new();
        self.app.on_app(move |app| {
            let held = with_state(|state| {
                let before = state.system.holds.len();
                state.system.holds.retain(|(id, _, _)| *id != hold);
                before != state.system.holds.len()
            })
            .unwrap_or(false);
            if !held {
                resolver.resolve(Ok(()));
                return;
            }
            let answer = sync_awake(&app.window);
            super::executor::spawn_local(async move {
                if let Err(error) = answer.await
                    && error != Error::Closed
                {
                    super::report(format!("keep_awake: {error}"));
                }
                resolver.resolve(Ok(()));
            });
        });
        request
    }
}

macro_rules! topic_listener {
    ($self:ident, $topic:expr, $listener:ident, $variant:ident($($bind:ident),*) => $call:expr) => {{
        let mut $listener = $listener;
        let listener: Shared<Listener> = Rc::new(RefCell::new(move |value: &Value| {
            if let Value::$variant($($bind),*) = value {
                $call
            }
        }));
        subscribe($topic, listener)
    }};
}

methods! { METHODS;
    /// Whether the system runs on battery.
    pub fn power_state(&self) -> Request<PowerState> {
        read(self, "power", |event| match event {
            Event::Power(answer) => Ok(power_of(&answer)),
            _ => unexpected("power"),
        })
    }

    pub fn battery(&self) -> Request<BatteryStatus> {
        read(self, "battery", |event| match event {
            Event::Battery(answer) => Ok(battery_of(&answer)),
            _ => unexpected("battery"),
        })
    }

    pub fn network(&self) -> Request<NetworkStatus> {
        read(self, "network", |event| match event {
            Event::Network(answer) => Ok(network_of(&answer)),
            _ => unexpected("network"),
        })
    }

    pub fn locale(&self) -> Request<SystemLocale> {
        read(self, "locale", |event| match event {
            Event::Locale(answer) => Ok(locale_of(&answer)),
            _ => unexpected("locale"),
        })
    }

    /// Hears power changes (on battery or not, a suspend, a resume). App thread only.
    pub fn on_power_change(&self, listener: impl FnMut(&PowerChange) + 'static) -> Subscription {
        self.app_thread("on_power_change");
        topic_listener!(self, Topic::Power, listener, Power(state, event) => listener(&PowerChange { state: state.clone(), event: event.clone() }))
    }

    pub fn on_battery_change(&self, listener: impl FnMut(&BatteryStatus) + 'static) -> Subscription {
        self.app_thread("on_battery_change");
        topic_listener!(self, Topic::Battery, listener, Battery(state) => listener(state))
    }

    pub fn on_network_change(&self, listener: impl FnMut(&NetworkStatus) + 'static) -> Subscription {
        self.app_thread("on_network_change");
        topic_listener!(self, Topic::Network, listener, Network(state) => listener(state))
    }

    pub fn on_memory_pressure(&self, listener: impl FnMut(&MemoryPressure) + 'static) -> Subscription {
        self.app_thread("on_memory_pressure");
        topic_listener!(self, Topic::Memory, listener, Memory(state) => listener(state))
    }

    pub fn on_locale_change(&self, listener: impl FnMut(&SystemLocale) + 'static) -> Subscription {
        self.app_thread("on_locale_change");
        topic_listener!(self, Topic::Locale, listener, Locale(state) => listener(state))
    }

    /// Hears the monitors and work areas change (Linux follows them only while heard).
    pub fn on_screens_change(&self, listener: impl FnMut(&[ScreenInfo]) + 'static) -> Subscription {
        self.app_thread("on_screens_change");
        topic_listener!(self, Topic::Screens, listener, Screens(screens) => listener(screens))
    }

    /// Keeps the system (and with `display` the screen) awake until the hold is released or this
    /// handle's window closes.
    pub fn keep_awake(&self, options: KeepAwakeOptions) -> KeepAwakeHold {
        host::install_system_state();
        let (request, resolver) = Request::new();
        let (sender, receive) = std::sync::mpsc::channel();
        self.on_app(move |app| {
            let hold = with_state(|state| {
                state.system.next_hold += 1;
                let hold = state.system.next_hold;
                state.system.holds.push((hold, app.window.clone(), options));
                hold
            })
            .unwrap_or(0);
            let _ = sender.send(hold);
            let answer = sync_awake(&app.window);
            super::executor::spawn_local(async move { resolver.resolve(answer.await) });
        });
        // On the app thread the hold is made at once; elsewhere this waits for the app thread.
        let hold = receive.recv().unwrap_or(0);
        KeepAwakeHold { result: request, hold, app: self.clone() }
    }

    /// Whether the system starts the app at sign-in.
    pub fn start_at_login(&self, id: Option<String>) -> Result<Request<StartAtLoginResult>, Error> {
        login(self, None, StartAtLoginOptions { id, ..StartAtLoginOptions::default() })
    }

    /// Has the system start the app at sign-in, or not.
    pub fn set_start_at_login(&self, enabled: bool, options: StartAtLoginOptions) -> Result<Request<StartAtLoginResult>, Error> {
        login(self, Some(enabled), options)
    }

    /// Every monitor and where the pointer is.
    pub fn screens(&self) -> Request<Screens> {
        self.request(
            |request_id| Command::Screens { request_id },
            |event| match event {
                Event::Screens(answer) => Ok(Screens { screens: answer.screens, cursor: answer.cursor }),
                _ => unexpected("screens"),
            },
        )
    }

    /// The window's monitor.
    pub fn screen(&self) -> Request<Option<ScreenInfo>> {
        self.request(
            |request_id| Command::Screens { request_id },
            |event| match event {
                Event::Screens(answer) => Ok(answer.window_screen.and_then(|index| answer.screens.into_iter().nth(index))),
                _ => unexpected("screens"),
            },
        )
    }
}

functions! { FUNCTIONS;
    /// The system's look: light or dark, accent colour, more contrast, a forced palette.
    pub fn system_appearance() -> SystemAppearance {
        let appearance = host::system_appearance();
        let contrast = with_state(|state| (state.system.environment.high_contrast, state.system.environment.forced_colors.clone()));
        let (high_contrast, forced_colors) = contrast.unwrap_or_else(|| {
            let settings = host::contrast();
            (settings.high_contrast, settings.forced_colors)
        });
        SystemAppearance {
            color_scheme: if appearance.color_scheme == "dark" { host::ColorScheme::Dark } else { host::ColorScheme::Light },
            accent_color: appearance.accent_color,
            high_contrast,
            forced_colors,
        }
    }

    /// Hears the system's look change. App thread only, while an app runs.
    pub fn on_system_appearance_change(listener: impl FnMut(&SystemAppearance) + 'static) -> Subscription {
        let listener: Shared<dyn FnMut(&SystemAppearance)> = Rc::new(RefCell::new(listener));
        let Some(id) = with_state(|state| state.system.appearance.add(listener)) else {
            return Subscription::none();
        };
        Subscription::new(move || {
            with_state(|state| state.system.appearance.remove(id));
        })
    }

    /// The first window's viewport now: its content size, the pointer, the system text size,
    /// reduced motion and what covers its edges. App thread only.
    pub fn viewport() -> Viewport {
        let (width, height) = crate::dom::with(|dom| dom.viewport);
        let read = with_state(|state| {
            let system = &state.system;
            (system.environment.pointer, system.environment.font_scale, system.environment.reduced_motion, system.safe_area, system.insets)
        });
        let (pointer, font_scale, reduced_motion, safe_area, insets) =
            read.unwrap_or_else(|| (Environment::default().pointer, 1.0, false, Insets::default(), ViewportInsets::default()));
        Viewport {
            width,
            height,
            orientation: if height > width { ViewportOrientation::Portrait } else { ViewportOrientation::Landscape },
            pointer,
            font_scale,
            reduced_motion,
            safe_area,
            insets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Message;
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::time::Duration;
    use tarve_native::host::{self, Command, Event, HostEvent};

    fn turn(app: &mut Headless) {
        app.advance(Duration::ZERO);
    }

    #[test]
    fn keep_awake_holds_belong_to_their_window_and_go_when_it_closes() {
        let handle = Rc::new(RefCell::new(None));
        let out = handle.clone();
        let mut app = Headless::new(
            move || {
                *out.borrow_mut() = Some(super::super::use_app());
                view! { <div /> }
            },
            None,
        );
        let handle: AppHandle = handle.borrow_mut().take().unwrap();
        let main = handle.keep_awake(KeepAwakeOptions {
            display: false,
            reason: "main".into(),
        });
        let second = handle
            .open_window(
                || view! { <div /> },
                super::super::OpenWindowOptions {
                    id: Some("second".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let other = second.keep_awake(KeepAwakeOptions {
            display: true,
            reason: "second".into(),
        });
        turn(&mut app);
        app.commands();
        drop(main.release());
        turn(&mut app);
        let commands = app.commands();
        assert!(
            matches!(
                &commands[..],
                [Command::KeepAwake(host::KeepAwake {
                    system: false,
                    display: false,
                    ..
                })]
            ),
            "the first window's release counts its own holds only: {commands:?}"
        );
        let sender = with_state(|state| state.sender.clone()).unwrap();
        sender
            .send(Message::Native(HostEvent {
                event: Event::Closed,
                window: Some("second".into()),
                held: false,
            }))
            .unwrap();
        turn(&mut app);
        assert!(
            with_state(|state| state.system.holds.is_empty()).unwrap(),
            "the closed window's holds went with it"
        );
        drop(other.release());
        turn(&mut app);
        let commands = app.commands();
        assert!(commands.is_empty(), "{commands:?}");
    }
}
