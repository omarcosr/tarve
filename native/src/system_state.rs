//! The system's state an app follows (`systemWatch`) or reads once (`systemState`): power (AC or
//! battery, suspend and resume), the battery, the network, memory pressure, the locale and the
//! monitors; and the requests that change it: start at login (`startAtLogin`) and keeping the
//! system awake (`keepAwake`). Windows and Linux read their own sources (system_state/windows.rs,
//! system_state/linux.rs); elsewhere every answer says `supported: false`. A topic no window
//! follows has no OS watch, thread or callback running.
#[cfg(target_os = "linux")]
mod linux;
mod locale;
#[cfg(test)]
mod tests;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
use unsupported as platform;
#[cfg(target_os = "windows")]
use windows as platform;
#[cfg(target_os = "windows")]
pub(crate) use windows::is_intl_change;

use crate::event::{
    BatteryState, Event, LocaleState, MemoryPressure, NetworkState, PowerState, RequestAnswer,
    StartAtLoginAnswer,
};
use crate::protocol::requests;
use crate::runtime::EventSink;
use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What a window's app can follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Topic {
    Power,
    Battery,
    Network,
    Memory,
    Locale,
    Screens,
}

impl Topic {
    fn parse(name: &str) -> Option<Topic> {
        Some(match name {
            "power" => Topic::Power,
            "battery" => Topic::Battery,
            "network" => Topic::Network,
            "memory" => Topic::Memory,
            "locale" => Topic::Locale,
            "screens" => Topic::Screens,
            _ => return None,
        })
    }
}

/// A battery reading, as the DOM Battery Status API has it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Battery {
    pub(crate) present: bool,
    /// 0–1.
    pub(crate) level: Option<f64>,
    /// On external power: charging, or full on AC.
    pub(crate) charging: bool,
    /// Seconds until full (0 when full).
    pub(crate) charging_time: Option<f64>,
    /// Seconds until empty while discharging.
    pub(crate) discharging_time: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Network {
    pub(crate) online: bool,
    pub(crate) metered: Option<bool>,
}

/// The user's languages and regional formats; patterns in Unicode (CLDR) date pattern syntax.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Locale {
    pub(crate) languages: Vec<String>,
    pub(crate) format_locale: String,
    pub(crate) region: Option<String>,
    pub(crate) short_date: String,
    pub(crate) long_date: Option<String>,
    pub(crate) short_time: String,
    pub(crate) long_time: String,
    pub(crate) hour12: bool,
    /// 1 Monday … 7 Sunday, as `Intl.Locale` week info.
    pub(crate) first_day_of_week: u8,
    pub(crate) decimal_separator: String,
    pub(crate) group_separator: String,
    pub(crate) currency: Option<String>,
    pub(crate) currency_symbol: String,
}

/// A `power` event: `on_battery` (None where unknown), and `event` for a suspend or a resume.
pub(crate) fn power_event(reading: Result<Option<bool>, String>, event: Option<&str>) -> Event {
    let (supported, on_battery, error) = match reading {
        Ok(on_battery) => (true, Some(on_battery), None),
        Err(error) => (false, None, Some(error)),
    };
    Event::Power(PowerState {
        error,
        event: event.map(str::to_string),
        on_battery,
        request_id: None,
        supported,
    })
}

/// A number JSON can hold: JSON has `null` for the others, and so does this.
fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite())
}

pub(crate) fn battery_event(reading: Result<Battery, String>) -> Event {
    Event::Battery(match reading {
        Ok(battery) => BatteryState {
            charging: Some(battery.charging),
            charging_time: Some(finite(battery.charging_time)),
            discharging_time: Some(finite(battery.discharging_time)),
            error: None,
            level: Some(finite(battery.level)),
            present: Some(battery.present),
            request_id: None,
            supported: true,
        },
        Err(error) => BatteryState {
            charging: None,
            charging_time: None,
            discharging_time: None,
            error: Some(error),
            level: None,
            present: None,
            request_id: None,
            supported: false,
        },
    })
}

pub(crate) fn network_event(reading: Result<Network, String>) -> Event {
    Event::Network(match reading {
        Ok(network) => NetworkState {
            error: None,
            metered: Some(network.metered),
            online: Some(network.online),
            request_id: None,
            supported: true,
        },
        Err(error) => NetworkState {
            error: Some(error),
            metered: None,
            online: None,
            request_id: None,
            supported: false,
        },
    })
}

pub(crate) fn memory_event(reading: Result<bool, String>) -> Event {
    let (supported, low, error) = match reading {
        Ok(low) => (true, low, None),
        Err(error) => (false, false, Some(error)),
    };
    Event::MemoryPressure(MemoryPressure {
        error,
        low,
        request_id: None,
        supported,
    })
}

pub(crate) fn locale_event(reading: Result<Locale, String>) -> Event {
    Event::Locale(Box::new(match reading {
        Ok(locale) => LocaleState {
            currency: Some(locale.currency),
            currency_symbol: Some(locale.currency_symbol),
            decimal_separator: Some(locale.decimal_separator),
            error: None,
            first_day_of_week: Some(locale.first_day_of_week),
            format_locale: Some(locale.format_locale),
            group_separator: Some(locale.group_separator),
            hour12: Some(locale.hour12),
            languages: Some(locale.languages),
            long_date: Some(locale.long_date),
            long_time: Some(locale.long_time),
            region: Some(locale.region),
            request_id: None,
            short_date: Some(locale.short_date),
            short_time: Some(locale.short_time),
            supported: true,
        },
        Err(error) => LocaleState {
            currency: None,
            currency_symbol: None,
            decimal_separator: None,
            error: Some(error),
            first_day_of_week: None,
            format_locale: None,
            group_separator: None,
            hour12: None,
            languages: None,
            long_date: None,
            long_time: None,
            region: None,
            request_id: None,
            short_date: None,
            short_time: None,
            supported: false,
        },
    }))
}

/// Whether two readings of a topic are the same state.
fn same_state(last: &Event, now: &Event) -> bool {
    match (last, now) {
        (Event::Power(last), Event::Power(now)) => last == now,
        (Event::Battery(last), Event::Battery(now)) => last == now,
        (Event::Network(last), Event::Network(now)) => last == now,
        (Event::MemoryPressure(last), Event::MemoryPressure(now)) => last == now,
        (Event::Locale(last), Event::Locale(now)) => last == now,
        _ => false,
    }
}

/// `event`, a topic's state, as the answer to `request_id`.
fn answering(event: Event, request_id: String) -> Event {
    let id = Some(request_id);
    match event {
        Event::Power(mut state) => {
            state.request_id = id;
            Event::Power(state)
        }
        Event::Battery(mut state) => {
            state.request_id = id;
            Event::Battery(state)
        }
        Event::Network(mut state) => {
            state.request_id = id;
            Event::Network(state)
        }
        Event::MemoryPressure(mut state) => {
            state.request_id = id;
            Event::MemoryPressure(state)
        }
        Event::Locale(mut state) => {
            state.request_id = id;
            Event::Locale(state)
        }
        other => other,
    }
}

/// Battery from Windows' `SYSTEM_POWER_STATUS`: `ACLineStatus` (1 online), `BatteryFlag` (8
/// charging, 128 no battery, 255 unknown), `BatteryLifePercent` (255 unknown) and
/// `BatteryLifeTime` (seconds, u32::MAX unknown).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn battery_from_windows(ac_line: u8, flag: u8, percent: u8, life_time: u32) -> Battery {
    let present = flag & 128 == 0 && !(flag == 255 && percent == 255);
    let charging = ac_line == 1 || (flag != 255 && flag & 8 != 0);
    let level = (present && percent <= 100).then(|| f64::from(percent) / 100.0);
    Battery {
        present,
        level,
        charging,
        charging_time: (present && charging && level == Some(1.0)).then_some(0.0),
        discharging_time: (present && !charging && life_time != u32::MAX)
            .then(|| f64::from(life_time)),
    }
}

/// Battery from UPower's display device: `Type` (2 a battery), `IsPresent`, `Percentage`,
/// `State` (1 charging, 2 discharging, 3 empty, 4 full, 5 pending charge, 6 pending discharge)
/// and `TimeToEmpty`/`TimeToFull` (seconds, 0 unknown).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn battery_from_upower(
    kind: u32,
    is_present: bool,
    percentage: f64,
    state: u32,
    time_to_empty: i64,
    time_to_full: i64,
) -> Battery {
    let present = kind == 2 && is_present;
    let charging = !present || !matches!(state, 2 | 3 | 6);
    let charging_time = match state {
        4 if present => Some(0.0),
        1 if present && time_to_full > 0 => Some(time_to_full as f64),
        _ => None,
    };
    Battery {
        present,
        level: present.then(|| (percentage / 100.0).clamp(0.0, 1.0)),
        charging,
        charging_time,
        discharging_time: (present && !charging && time_to_empty > 0)
            .then_some(time_to_empty as f64),
    }
}

/// Network from NetworkManager: `State` 70 is NM_STATE_CONNECTED_GLOBAL (internet access, as
/// far as its connectivity check tells); `Metered` 1 yes, 2 no, 3 guessed yes, 4 guessed no.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn network_from_nm(state: u32, metered: u32) -> Network {
    Network {
        online: state == 70,
        metered: match metered {
            1 | 3 => Some(true),
            2 | 4 => Some(false),
            _ => None,
        },
    }
}

/// Network from Windows' internet connection profile: `NetworkConnectivityLevel` 3 is
/// InternetAccess; `NetworkCostType` 1 unrestricted, 2 fixed, 3 variable (both metered).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn network_from_windows(level: Option<i32>, cost: Option<i32>) -> Network {
    let online = level == Some(3);
    Network {
        online,
        metered: match cost {
            Some(1) if online => Some(false),
            Some(2 | 3) if online => Some(true),
            _ => None,
        },
    }
}

/// Pushes a topic's state to a window's events when it differs from the last one pushed.
#[derive(Clone)]
pub(crate) struct Reporter {
    sink: EventSink,
    last: Arc<Mutex<Option<Event>>>,
}

impl Reporter {
    fn new(sink: EventSink) -> Reporter {
        Reporter {
            sink,
            last: Arc::new(Mutex::new(None)),
        }
    }

    /// Reads the state under the lock, so a read made for one change never overtakes the read
    /// of a later one, and pushes it when it changed.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "pushed under the lock: two changes' events go out in the order they were read"
    )]
    pub(crate) fn update(&self, read: impl FnOnce() -> Event) {
        let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        let event = read();
        if !last.as_ref().is_some_and(|last| same_state(last, &event)) {
            *last = Some(event.clone());
            self.sink.push(event);
        }
    }

    /// An event that is no state (a suspend, a resume): always pushed.
    pub(crate) fn push(&self, event: Event) {
        self.sink.push(event);
    }

    /// An event the app should see before the system goes on (a suspend): pushed, then waits
    /// until the app took it, at most `bound`. True when it did.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn push_and_wait_taken(&self, event: Event, bound: std::time::Duration) -> bool {
        self.sink.push_and_wait_taken(event, bound)
    }
}

/// Bumped when the system says its locale changed (Windows `WM_SETTINGCHANGE` "intl").
static LOCALE_GENERATION: AtomicU64 = AtomicU64::new(0);

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn locale_changed() {
    LOCALE_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// What wakes the windows' event loop when a watch saw the monitors change.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// What hears why the monitors' watch could not start.
pub(crate) type ScreensFailed = Arc<dyn Fn(String) + Send + Sync>;

/// The Wayland display the windows run on (winit's `wl_display`), which the monitors' watch
/// shares with an event queue of its own.
#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct WaylandDisplay(pub(crate) std::ptr::NonNull<std::ffi::c_void>);

// SAFETY: libwayland's display is made for several threads, each with its own event queue.
unsafe impl Send for WaylandDisplay {}

/// A window's follows and holds; dropping it (the window closed) stops them.
pub(crate) struct SystemState {
    watches: Vec<(Topic, Box<dyn Any>)>,
    /// The locale's reporter and the `LOCALE_GENERATION` it last read at, while followed.
    locale: Option<(u64, Reporter)>,
    keep_awake: platform::KeepAwake,
}

impl SystemState {
    pub(crate) fn new() -> SystemState {
        SystemState {
            watches: Vec::new(),
            locale: None,
            keep_awake: Default::default(),
        }
    }

    /// Follows exactly `topics`: the new ones report their state now, the others stop. `wake`
    /// and `wayland` (the windows' Wayland display; None on X11) serve the monitors' watch.
    pub(crate) fn watch(
        &mut self,
        topics: &[String],
        events: &EventSink,
        wake: &Wake,
        wayland: Option<WaylandDisplay>,
    ) {
        let mut wanted = Vec::new();
        for name in topics {
            match Topic::parse(name) {
                Some(topic) if !wanted.contains(&topic) => wanted.push(topic),
                Some(_) => {}
                None => events.push(crate::protocol::nonfatal_error(format!(
                    "systemWatch: unknown topic {name}"
                ))),
            }
        }
        self.watches.retain(|(topic, _)| wanted.contains(topic));
        if !wanted.contains(&Topic::Locale) {
            self.locale = None;
        }
        for topic in wanted {
            if self.watches.iter().any(|(watched, _)| *watched == topic) {
                continue;
            }
            let reporter = Reporter::new(events.clone());
            let watch = match topic {
                Topic::Locale => {
                    reporter.update(|| locale_event(platform::locale()));
                    self.locale = Some((LOCALE_GENERATION.load(Ordering::Relaxed), reporter));
                    Ok(Box::new(()) as Box<dyn Any>)
                }
                Topic::Power => platform::watch_power(reporter.clone())
                    .map_err(|error| reporter.update(|| power_event(Err(error), None))),
                Topic::Battery => platform::watch_battery(reporter.clone())
                    .map_err(|error| reporter.update(|| battery_event(Err(error)))),
                Topic::Network => platform::watch_network(reporter.clone())
                    .map_err(|error| reporter.update(|| network_event(Err(error)))),
                Topic::Memory => platform::watch_memory(reporter.clone())
                    .map_err(|error| reporter.update(|| memory_event(Err(error)))),
                Topic::Screens => {
                    let events = events.clone();
                    let failed: ScreensFailed = Arc::new(move |error| {
                        events.push(crate::protocol::nonfatal_error(format!(
                            "onScreensChange: {error}"
                        )));
                    });
                    Ok(platform::watch_screens(wake.clone(), wayland, failed))
                }
            };
            // A watch that could not start reported why; it is not tried again until the app
            // stops and starts following the topic.
            self.watches
                .push((topic, watch.unwrap_or_else(|()| Box::new(()))));
        }
    }

    /// The locale again, when the system said it changed (on the windows' thread, as they idle).
    pub(crate) fn sync(&mut self) {
        if let Some((seen, reporter)) = &mut self.locale {
            let now = LOCALE_GENERATION.load(Ordering::Relaxed);
            if *seen != now {
                *seen = now;
                reporter.update(|| locale_event(platform::locale()));
            }
        }
    }

    /// One topic's state, read off the windows' thread and answered with `request_id`.
    pub(crate) fn state(&self, request: requests::SystemState, events: &EventSink) {
        let read: fn() -> Event = match request.topic.as_str() {
            "power" => || power_event(platform::power(), None),
            "battery" => || battery_event(platform::battery()),
            "network" => || network_event(platform::network()),
            "locale" => || locale_event(platform::locale()),
            other => {
                events.push(crate::protocol::nonfatal_error(format!(
                    "systemState: unknown topic {other}"
                )));
                return;
            }
        };
        let events = events.clone();
        answer_off_thread(move || events.push(answering(read(), request.request_id)));
    }

    pub(crate) fn keep_awake(&mut self, request: requests::KeepAwake, events: &EventSink) {
        let events = events.clone();
        let id = request.request_id.clone();
        self.keep_awake.set(
            &request,
            Box::new(move |result: Result<(), (bool, String)>| {
                let (supported, error) = match result {
                    Ok(()) => (true, None),
                    Err((supported, error)) => (supported, Some(error)),
                };
                events.push(Event::KeepAwake(RequestAnswer {
                    error,
                    request_id: id,
                    supported,
                }));
            }),
        );
    }
}

/// How a request's outcome reaches its answer, now or from another thread.
pub(crate) type Done<T> = Box<dyn FnOnce(T) + Send>;

/// Runs `work` on a thread of its own (a read that may wait on the system); inline when no
/// thread can start.
fn answer_off_thread(work: impl FnOnce() + Send + 'static) {
    let work = Arc::new(Mutex::new(Some(work)));
    let spare = work.clone();
    let spawned = std::thread::Builder::new()
        .name("tarve-system".into())
        .spawn(move || {
            let work = spare.lock().unwrap_or_else(|p| p.into_inner()).take();
            if let Some(work) = work {
                work();
            }
        });
    if spawned.is_err() {
        let work = work.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(work) = work {
            work();
        }
    }
}

/// `startAtLogin`: reads or sets the entry off the windows' thread; answered with whether the
/// system starts the app at sign-in.
pub(crate) fn start_at_login(request: requests::StartAtLogin, events: &EventSink) {
    let events = events.clone();
    answer_off_thread(move || {
        let (supported, enabled, error) = match platform::start_at_login(&request) {
            Ok(enabled) => (true, enabled, None),
            Err(failure) => (failure.supported, failure.enabled, Some(failure.error)),
        };
        events.push(Event::StartAtLogin(StartAtLoginAnswer {
            enabled,
            error,
            request_id: request.request_id,
            supported,
        }));
    });
}

/// Why start at login could not be read or set, and what it is now.
#[derive(Debug, PartialEq)]
pub(crate) struct LoginFailure {
    pub(crate) supported: bool,
    pub(crate) enabled: bool,
    pub(crate) error: String,
}

/// `id` as a file name, as the Linux packages name their desktop entries.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn file_slug(id: &str) -> String {
    let mut slug = String::with_capacity(id.len());
    let mut dash = false;
    for c in id.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            slug.push(c);
            dash = false;
        } else if !dash {
            slug.push('-');
            dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "app".into()
    } else {
        slug.into()
    }
}

/// A command line as `CommandLineToArgvW` reads it back: every part quoted.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn windows_command_line(parts: &[String]) -> String {
    let quote = |part: &str| {
        let mut quoted = String::from("\"");
        let mut backslashes = 0;
        for c in part.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    quoted.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    quoted.push('"');
                    backslashes = 0;
                    continue;
                }
                _ => {}
            }
            if c != '\\' {
                quoted.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                quoted.push(c);
            }
        }
        quoted.extend(std::iter::repeat_n('\\', backslashes * 2));
        quoted.push('"');
        quoted
    };
    parts
        .iter()
        .map(|part| quote(part))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A desktop entry's `Exec` value: each argument quoted (`"`, `` ` ``, `$` and `\` escaped, `%`
/// doubled), then the string escape that doubles every backslash of that again.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn desktop_exec(parts: &[String]) -> String {
    parts
        .iter()
        .map(|part| {
            let mut quoted = String::from("\"");
            for c in part.chars() {
                match c {
                    '"' | '`' | '$' => {
                        quoted.push_str("\\\\");
                        quoted.push(c);
                    }
                    '\\' => quoted.push_str("\\\\\\\\"),
                    '%' => quoted.push_str("%%"),
                    '\n' | '\r' => quoted.push(' '),
                    _ => quoted.push(c),
                }
            }
            quoted.push('"');
            quoted
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Keys of the installed desktop entry the autostart entry keeps: what names and shows the app.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn kept_key(key: &str) -> bool {
    let base = key.split('[').next().unwrap_or(key);
    matches!(
        base,
        "Name" | "GenericName" | "Comment" | "Icon" | "StartupWMClass"
    )
}

/// The XDG autostart entry for `name` running `command`: what the app's installed desktop entry
/// (`installed`, as the packages write it) says of its name and icon, with its own `Exec`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn autostart_entry(installed: Option<&str>, name: &str, command: &[String]) -> String {
    let mut lines = vec![
        "[Desktop Entry]".to_string(),
        "Type=Application".to_string(),
    ];
    let mut named = false;
    if let Some(installed) = installed {
        let mut in_entry = false;
        for line in installed.lines() {
            let line = line.trim_end();
            if line.starts_with('[') {
                in_entry = line == "[Desktop Entry]";
                continue;
            }
            if let Some((key, _)) = line.split_once('=')
                && in_entry
                && kept_key(key.trim())
            {
                named |= key.trim() == "Name";
                lines.push(line.to_string());
            }
        }
    }
    if !named {
        let name = name.replace(['\n', '\r'], " ");
        lines.push(format!(
            "Name={}",
            if name.is_empty() { "App" } else { &name }
        ));
    }
    lines.push(format!("Exec={}", desktop_exec(command)));
    lines.push("Terminal=false".into());
    lines.push("X-GNOME-Autostart-enabled=true".into());
    lines.push(String::new());
    lines.join("\n")
}

/// Whether an autostart entry starts the app: present, not `Hidden`, not turned off in GNOME.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn autostart_enabled(entry: &str) -> bool {
    let mut in_entry = false;
    for line in entry.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        match line
            .split_once('=')
            .map(|(key, value)| (key.trim(), value.trim()))
        {
            Some(("Hidden", "true")) | Some(("X-GNOME-Autostart-enabled", "false")) => {
                return false;
            }
            _ => {}
        }
    }
    true
}

/// `entry` with `keys` set in its `[Desktop Entry]` group: each one's line replaced, or added
/// after the group's last line; every other line kept as it is.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn with_keys(entry: &str, keys: &[(&str, &str)]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut set = vec![false; keys.len()];
    let mut in_entry = false;
    // Where the group's keys end: after its last line that is not blank.
    let mut group_end = None;
    for line in entry.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_entry = trimmed == "[Desktop Entry]";
        } else if in_entry
            && let Some((key, _)) = line.split_once('=')
            && let Some(at) = keys.iter().position(|(name, _)| *name == key.trim())
        {
            set[at] = true;
            lines.push(format!("{}={}", keys[at].0, keys[at].1));
            group_end = Some(lines.len());
            continue;
        }
        lines.push(line.to_string());
        if in_entry && !trimmed.is_empty() {
            group_end = Some(lines.len());
        }
    }
    let missing = keys
        .iter()
        .zip(&set)
        .filter(|(_, set)| !**set)
        .map(|((key, value), _)| format!("{key}={value}"));
    match group_end {
        Some(at) => {
            let tail = lines.split_off(at);
            lines.extend(missing);
            lines.extend(tail);
        }
        None => {
            let body = std::mem::take(&mut lines);
            lines.push("[Desktop Entry]".into());
            lines.extend(missing);
            lines.extend(body);
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// A file beside `path` for one write to rename over it, its own among every process's writes:
/// processes of one app (Android's app and background job) write the same files at once.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    allow(dead_code)
)]
pub(crate) fn temporary_beside(path: &std::path::Path) -> std::path::PathBuf {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let write = WRITES.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.{}.{write}.tmp", std::process::id()))
}

/// Removes the temporaries `temporary_beside` made in `directory` for files named `prefix…` whose
/// process no longer runs (`running`): it ended between its write and its rename. A running
/// writer's stays.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn remove_left_temporaries(
    directory: &std::path::Path,
    prefix: &str,
    running: impl Fn(u32) -> bool,
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let writer = name
            .to_str()
            .and_then(|name| name.strip_prefix('.')?.strip_suffix(".tmp"))
            .filter(|rest| rest.starts_with(prefix))
            .and_then(|rest| {
                let mut parts = rest.rsplitn(3, '.');
                parts.next()?.parse::<u64>().ok()?;
                parts.next()?.parse::<u32>().ok()
            });
        if writer.is_some_and(|pid| !running(pid)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The process `pid` runs: /proc has it (Linux, Android; there an app sees its own processes).
#[cfg_attr(
    not(any(target_os = "android", all(test, target_os = "linux"))),
    allow(dead_code)
)]
pub(crate) fn process_runs(pid: u32) -> bool {
    std::path::Path::new("/proc").join(pid.to_string()).exists()
}

/// Writes `path` whole or not at all: a file of this write's own beside it, flushed to disk,
/// renamed over it. A link at `path` stays one: the file it leads to is written so.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn write_atomically(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = if path.is_symlink() {
        std::fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let temporary = temporary_beside(&path);
    let written = std::fs::File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(contents.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temporary, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}

/// Where XDG start at login looks: the user's autostart directory, the system's (the config
/// directories', `/etc/xdg` by default), and the data directories' `applications`. Relative paths
/// in the variables are ignored, as the XDG Base Directory specification says.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) struct XdgDirs {
    pub(crate) autostart: std::path::PathBuf,
    pub(crate) system_autostart: Vec<std::path::PathBuf>,
    pub(crate) applications: Vec<std::path::PathBuf>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn xdg_dirs(env: &dyn Fn(&str) -> Option<String>) -> Result<XdgDirs, String> {
    use std::path::PathBuf;
    let absolute = |value: &str| {
        let path = PathBuf::from(value);
        path.is_absolute().then_some(path)
    };
    let home = env("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from);
    let config = env("XDG_CONFIG_HOME")
        .and_then(|value| absolute(&value))
        .or_else(|| home.as_ref().map(|home| home.join(".config")))
        .ok_or("neither XDG_CONFIG_HOME nor HOME is set")?;
    let data_home = env("XDG_DATA_HOME")
        .and_then(|value| absolute(&value))
        .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
    // A list unset or empty is its default; its relative entries are left out.
    let list = |name: &str, default: &str| -> Vec<PathBuf> {
        match env(name).filter(|value| !value.is_empty()) {
            Some(value) => value.split(':').filter_map(absolute).collect(),
            None => default.split(':').map(PathBuf::from).collect(),
        }
    };
    Ok(XdgDirs {
        autostart: config.join("autostart"),
        system_autostart: list("XDG_CONFIG_DIRS", "/etc/xdg")
            .into_iter()
            .map(|dir| dir.join("autostart"))
            .collect(),
        applications: data_home
            .into_iter()
            .chain(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"))
            .map(|dir| dir.join("applications"))
            .collect(),
    })
}

/// Start at login as an XDG autostart entry (`<id>.desktop` in the user's autostart directory),
/// which overrides a system-wide one of the same name: read (the user's where there is one, else
/// the system's), turned on (the user's entry with its `Exec` and on, else a new one keeping what
/// the app's installed entry says of its name and icon) or off (the user's entry hidden while a
/// system-wide one would start the app, else removed).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn xdg_start_at_login(
    dirs: &XdgDirs,
    request: &requests::StartAtLogin,
) -> Result<bool, LoginFailure> {
    let file = format!("{}.desktop", file_slug(&request.id));
    let path = dirs.autostart.join(&file);
    let user = || std::fs::read_to_string(&path).ok();
    let system = || {
        dirs.system_autostart
            .iter()
            .find_map(|dir| std::fs::read_to_string(dir.join(&file)).ok())
    };
    let enabled = || {
        user()
            .or_else(system)
            .is_some_and(|entry| autostart_enabled(&entry))
    };
    let failure = |error: String| LoginFailure {
        supported: true,
        enabled: enabled(),
        error,
    };
    let write = |entry: String| {
        std::fs::create_dir_all(&dirs.autostart)
            .and_then(|()| write_atomically(&path, &entry))
            .map_err(|error| failure(format!("{}: {error}", path.display())))
    };
    match request.enabled {
        None => {}
        Some(true) => {
            if request.command.is_empty() {
                return Err(failure("startAtLogin needs a command".into()));
            }
            let exec = desktop_exec(&request.command);
            let on = [
                ("Exec", exec.as_str()),
                ("Hidden", "false"),
                ("X-GNOME-Autostart-enabled", "true"),
            ];
            write(match user() {
                Some(entry) => with_keys(&entry, &on),
                None => {
                    let installed = dirs
                        .applications
                        .iter()
                        .find_map(|dir| std::fs::read_to_string(dir.join(&file)).ok());
                    autostart_entry(installed.as_deref(), &request.name, &request.command)
                }
            })?;
        }
        Some(false) => match system() {
            Some(system) => write(with_keys(&user().unwrap_or(system), &[("Hidden", "true")]))?,
            None => match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(failure(format!("{}: {error}", path.display()))),
            },
        },
    }
    Ok(enabled())
}

/// `/proc/meminfo`'s `MemTotal` and `MemAvailable`, in kB.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            rest.split_whitespace().next()?.parse::<u64>().ok()
        })
    };
    Some((field("MemTotal")?, field("MemAvailable")?))
}

/// Memory is low under 5 % available and stays low until more than 10 % is.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn memory_low(was_low: bool, total: u64, available: u64) -> bool {
    if was_low {
        available.saturating_mul(10) <= total
    } else {
        available.saturating_mul(20) < total
    }
}

/// The share of the last 10 s some task stalled on memory (`/proc/pressure/memory`'s `some
/// avg10`), in percent.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn psi_some_avg10(text: &str) -> Option<f64> {
    let line = text.lines().find(|line| line.starts_with("some "))?;
    line.split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))?
        .parse()
        .ok()
}

/// Neither Windows nor Linux: every answer says the platform has none.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
mod unsupported {
    use super::{Battery, Done, Locale, LoginFailure, Network, Reporter, Wake};
    use std::any::Any;

    fn reason() -> String {
        format!("not supported on {}", std::env::consts::OS)
    }

    pub(super) fn power() -> Result<Option<bool>, String> {
        Err(reason())
    }
    pub(super) fn battery() -> Result<Battery, String> {
        Err(reason())
    }
    pub(super) fn network() -> Result<Network, String> {
        Err(reason())
    }
    pub(super) fn locale() -> Result<Locale, String> {
        Err(reason())
    }
    pub(super) fn watch_power(_: Reporter) -> Result<Box<dyn Any>, String> {
        Err(reason())
    }
    pub(super) fn watch_battery(_: Reporter) -> Result<Box<dyn Any>, String> {
        Err(reason())
    }
    pub(super) fn watch_network(_: Reporter) -> Result<Box<dyn Any>, String> {
        Err(reason())
    }
    pub(super) fn watch_memory(_: Reporter) -> Result<Box<dyn Any>, String> {
        Err(reason())
    }
    pub(super) fn watch_screens(
        _: Wake,
        _: Option<super::WaylandDisplay>,
        failed: super::ScreensFailed,
    ) -> Box<dyn Any> {
        failed(reason());
        Box::new(())
    }
    pub(super) fn start_at_login(
        _: &crate::protocol::requests::StartAtLogin,
    ) -> Result<bool, LoginFailure> {
        Err(LoginFailure {
            supported: false,
            enabled: false,
            error: reason(),
        })
    }

    #[derive(Default)]
    pub(super) struct KeepAwake;

    impl KeepAwake {
        pub(super) fn set(
            &mut self,
            _: &crate::protocol::requests::KeepAwake,
            done: Done<Result<(), (bool, String)>>,
        ) {
            done(Err((false, reason())));
        }
    }
}
