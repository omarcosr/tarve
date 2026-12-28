//! System-wide hotkeys (`app.registerGlobalHotkey`): they fire whichever app has focus, and while
//! the app's windows are hidden. Windows registers each with `RegisterHotKey`
//! (global_hotkeys/windows.rs); X11 grabs its key on every screen's root window in every state of
//! the lock modifiers (`XGrabKey`, global_hotkeys/x11.rs); a Wayland session binds it through the XDG
//! desktop portal's GlobalShortcuts, whose dialog lets the user confirm or change it
//! (global_hotkeys/portal.rs). macOS and Android have none here: every request answers
//! `supported: false`.
//!
//! The hotkeys live on a thread of their own, which answers requests and reports presses straight
//! to the app's event queue: the window's loop never waits on the OS for them, and a press wakes no
//! window.
//!
//! An accelerator names its key as app hotkeys match theirs (`runtime::shortcut_key`): a letter is
//! the key the active layout types it with, else (a Latin letter on a non-Latin layout) the US key
//! at its place; punctuation and digits are the layout's own keys, the US keys on a non-Latin
//! layout. A character on a key's Shift level adds Shift.
#[cfg(target_os = "linux")]
mod portal;
#[cfg(test)]
mod tests;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

use crate::event::{Event, GlobalHotkeyAnswer, GlobalHotkeyPress};
use crate::protocol::requests::GlobalHotkey as Request;
use std::sync::Arc;
#[cfg(any(target_os = "windows", target_os = "linux"))]
use swash::text::{Codepoint as _, Script};
#[cfg(any(target_os = "windows", target_os = "linux"))]
use winit::keyboard::KeyCode;

/// Where a thread's answers and presses go: the app's event queue.
pub(crate) type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// Why a hotkey is not registered: the answer's `code`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    /// No system-wide hotkeys here: macOS, Android, a session without a display, a Wayland
    /// desktop whose portal has no GlobalShortcuts.
    Unsupported,
    /// Another app holds the keys, or this app registered the accelerator already.
    Conflict,
    /// The user turned it down in the desktop portal's dialog.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Denied,
    /// Not an accelerator, or one whose key this keyboard has not.
    Invalid,
    Failed,
}

impl Code {
    fn name(self) -> &'static str {
        match self {
            Code::Unsupported => "unsupported",
            Code::Conflict => "conflict",
            Code::Denied => "denied",
            Code::Invalid => "invalid",
            Code::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) code: Code,
    pub(crate) message: String,
}

impl Failure {
    pub(crate) fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// The `globalHotkey` answer to `request_id`: the hotkey is registered (with the keys a Wayland
/// desktop bound it to), or why not.
pub(crate) fn answer(request_id: &str, result: Result<Option<String>, Failure>) -> Event {
    let request_id = request_id.to_string();
    Event::GlobalHotkey(match result {
        Ok(trigger) => GlobalHotkeyAnswer {
            code: None,
            error: None,
            registered: true,
            request_id,
            supported: true,
            trigger,
        },
        Err(Failure { code, message }) => GlobalHotkeyAnswer {
            code: Some(code.name()),
            error: Some(message),
            registered: false,
            request_id,
            supported: code != Code::Unsupported,
            trigger: None,
        },
    })
}

/// The `globalHotkey` answer to an unregister: what it named holds no keys now.
pub(crate) fn released(request_id: &str) -> Event {
    Event::GlobalHotkey(GlobalHotkeyAnswer {
        code: None,
        error: None,
        registered: false,
        request_id: request_id.to_string(),
        supported: true,
        trigger: None,
    })
}

/// A held hotkey was pressed.
pub(crate) fn press(accelerator: &str) -> Event {
    Event::GlobalHotkeyPress(GlobalHotkeyPress {
        accelerator: accelerator.to_string(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Modifiers {
    pub(crate) ctrl: bool,
    pub(crate) alt: bool,
    pub(crate) shift: bool,
    pub(crate) meta: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    Escape,
    Enter,
    Space,
    Delete,
    Backspace,
    Tab,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Insert,
    /// F1–F24.
    F(u8),
}

/// The named keys of `normalizeHotkey`'s canonical form.
const NAMED: [(&str, Named); 15] = [
    ("Escape", Named::Escape),
    ("Enter", Named::Enter),
    ("Space", Named::Space),
    ("Delete", Named::Delete),
    ("Backspace", Named::Backspace),
    ("Tab", Named::Tab),
    ("Home", Named::Home),
    ("End", Named::End),
    ("PageUp", Named::PageUp),
    ("PageDown", Named::PageDown),
    ("ArrowUp", Named::ArrowUp),
    ("ArrowDown", Named::ArrowDown),
    ("ArrowLeft", Named::ArrowLeft),
    ("ArrowRight", Named::ArrowRight),
    ("Insert", Named::Insert),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Named(Named),
    /// A character, a letter in upper case as `normalizeHotkey` writes it.
    Char(char),
}

/// A hotkey as the app names it: `normalizeHotkey`'s canonical `Ctrl+Alt+Shift+Meta+Key`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Accelerator {
    pub(crate) name: String,
    pub(crate) modifiers: Modifiers,
    pub(crate) key: Key,
}

impl Accelerator {
    pub(crate) fn parse(name: &str) -> Result<Self, Failure> {
        let invalid = |why: &str| Failure::new(Code::Invalid, format!("{why}: {name:?}"));
        let mut modifiers = Modifiers::default();
        let mut key = None;
        for part in name.split('+') {
            let modifier = match part {
                "Ctrl" => &mut modifiers.ctrl,
                "Alt" => &mut modifiers.alt,
                "Shift" => &mut modifiers.shift,
                "Meta" => &mut modifiers.meta,
                _ => {
                    if key.is_some() {
                        return Err(invalid("an accelerator has one key"));
                    }
                    key = Some(Self::key(part).ok_or_else(|| invalid("no such key"))?);
                    continue;
                }
            };
            if std::mem::replace(modifier, true) {
                return Err(invalid("a modifier is named twice"));
            }
        }
        Ok(Self {
            name: name.to_string(),
            modifiers,
            key: key.ok_or_else(|| invalid("an accelerator needs a key"))?,
        })
    }

    fn key(part: &str) -> Option<Key> {
        if let Some(&(_, named)) = NAMED.iter().find(|(name, _)| *name == part) {
            return Some(Key::Named(named));
        }
        if let Some(number) = part.strip_prefix('F').and_then(|n| n.parse::<u8>().ok())
            && (1..=24).contains(&number)
            && !part.starts_with("F0")
        {
            return Some(Key::Named(Named::F(number)));
        }
        let mut chars = part.chars();
        let ch = chars.next()?;
        (chars.next().is_none() && !ch.is_whitespace() && !ch.is_control()).then_some(Key::Char(ch))
    }
}

/// A keyboard layout as an accelerator reads it.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) trait Layout {
    type Key: Copy;
    /// The key that types `ch` on the layout, without AltGr, and whether on its Shift level.
    fn typing(&self, ch: char) -> Option<(Self::Key, bool)>;
    /// The key at the place of the US layout's key `code`.
    fn at(&self, code: KeyCode) -> Option<Self::Key>;
    /// Whether the layout types Latin letters on its letter keys; None where it is not known.
    fn latin(&self) -> Option<bool>;
}

/// The key and Shift a character of an accelerator means (the module's doc).
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) fn char_key<L: Layout>(layout: &L, ch: char) -> Option<(L::Key, bool)> {
    let lower = {
        let mut lowered = ch.to_lowercase();
        match (lowered.next(), lowered.next()) {
            (Some(lower), None) if lower != ch && lower.to_uppercase().eq([ch]) => Some(lower),
            _ => None,
        }
    };
    // A letter is its key whatever its case.
    let own = || match lower {
        Some(lower) => layout
            .typing(lower)
            .or_else(|| layout.typing(ch))
            .map(|(key, _)| (key, false)),
        None => layout.typing(ch),
    };
    let us = || {
        crate::runtime::US_KEYS
            .iter()
            .find_map(|&(code, plain, shifted)| {
                let shift = if plain.is_ascii_alphabetic() {
                    plain.eq_ignore_ascii_case(&ch).then_some(false)
                } else if plain == ch {
                    Some(false)
                } else {
                    (shifted == ch).then_some(true)
                }?;
                Some((code, shift))
            })
            .and_then(|(code, shift)| Some((layout.at(code)?, shift)))
    };
    let script = ch.script();
    if script == Script::Latin {
        own().or_else(us)
    } else if script.is_real() {
        own()
    } else if layout.latin() == Some(false) {
        us().or_else(own)
    } else {
        own()
    }
}

/// What a hotkey thread is asked to do.
#[derive(Debug)]
pub(crate) enum Job {
    Register {
        request_id: String,
        accelerator: Accelerator,
        /// What the Wayland portal's dialog calls the hotkey.
        #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
        description: String,
    },
    Unregister {
        request_id: String,
        name: String,
    },
    UnregisterAll {
        request_id: String,
    },
}

impl Job {
    fn read(request: Request) -> Result<Self, (String, Failure)> {
        let Request {
            request_id,
            action,
            accelerator,
            description,
        } = request;
        let named = |accelerator: Option<String>| {
            accelerator.filter(|name| !name.is_empty()).ok_or_else(|| {
                Failure::new(Code::Invalid, format!("{action} needs an accelerator"))
            })
        };
        let job = match action.as_str() {
            "register" => named(accelerator)
                .and_then(|name| Accelerator::parse(&name))
                .map(|parsed| Job::Register {
                    request_id: request_id.clone(),
                    description: description.unwrap_or_else(|| parsed.name.clone()),
                    accelerator: parsed,
                }),
            "unregister" => named(accelerator).map(|name| Job::Unregister {
                request_id: request_id.clone(),
                name,
            }),
            "unregisterAll" => Ok(Job::UnregisterAll {
                request_id: request_id.clone(),
            }),
            other => Err(Failure::new(
                Code::Invalid,
                format!("unknown globalHotkey action {other:?}"),
            )),
        };
        job.map_err(|failure| (request_id, failure))
    }

    pub(crate) fn request_id(&self) -> &str {
        match self {
            Job::Register { request_id, .. }
            | Job::Unregister { request_id, .. }
            | Job::UnregisterAll { request_id } => request_id,
        }
    }
}

/// What a platform does for the hotkeys its thread holds.
pub(crate) trait Grabs {
    /// The keys an accelerator means on this keyboard: two accelerators meaning the same keys are
    /// one hotkey (`Ctrl+?` and `Ctrl+Shift+/` on a US layout).
    type Keys;
    /// A held hotkey's hold on its keys.
    type Grab;
    fn keys(&mut self, accelerator: &Accelerator) -> Result<Self::Keys, Failure>;
    /// Takes `keys` for the hotkey `id`, named `name`.
    fn grab(&mut self, id: u32, keys: Self::Keys, name: &str) -> Result<Self::Grab, Failure>;
    /// Whether `grab` holds `keys`.
    fn holds(grab: &Self::Grab, keys: &Self::Keys) -> bool;
    fn release(&mut self, id: u32, grab: Self::Grab);
}

pub(crate) struct Held<G> {
    pub(crate) name: String,
    pub(crate) id: u32,
    pub(crate) grab: G,
}

/// The last id `RegisterHotKey` takes from an app: those from 0xC000 are shared libraries'.
const LAST_ID: u32 = 0xBFFF;

/// The hotkeys a thread holds, by accelerator.
pub(crate) struct Registry<G> {
    held: Vec<Held<G>>,
}

impl<G> Registry<G> {
    pub(crate) fn new() -> Self {
        Self { held: Vec::new() }
    }

    /// Runs `job` with `grabs`: its answer.
    pub(crate) fn run<S: Grabs<Grab = G>>(&mut self, grabs: &mut S, job: &Job) -> Event {
        match job {
            Job::Register {
                request_id,
                accelerator,
                ..
            } => {
                let name = &accelerator.name;
                let result = self.free(name, |_| false).and_then(|()| {
                    let keys = grabs.keys(accelerator)?;
                    self.free(name, |grab| S::holds(grab, &keys))?;
                    let id = self.id()?;
                    let grab = grabs.grab(id, keys, name)?;
                    self.hold(name.clone(), id, grab);
                    Ok(None)
                });
                answer(request_id, result)
            }
            Job::Unregister { request_id, name } => {
                if let Some(held) = self.take(|held| held.name == *name) {
                    grabs.release(held.id, held.grab);
                }
                released(request_id)
            }
            Job::UnregisterAll { request_id } => {
                self.release_all(grabs);
                released(request_id)
            }
        }
    }

    /// Fails when this app holds `name` already, or another accelerator whose keys `holds` says
    /// are the same.
    pub(crate) fn free(&self, name: &str, holds: impl Fn(&G) -> bool) -> Result<(), Failure> {
        let message = match self
            .held
            .iter()
            .find(|held| held.name == name || holds(&held.grab))
        {
            None => return Ok(()),
            Some(held) if held.name == name => format!("{name} is already registered by this app"),
            Some(held) => format!("{name} is already registered by this app, as {}", held.name),
        };
        Err(Failure::new(Code::Conflict, message))
    }

    /// The lowest id no held hotkey has.
    fn id(&self) -> Result<u32, Failure> {
        (1..=LAST_ID)
            .find(|&id| self.held.iter().all(|held| held.id != id))
            .ok_or_else(|| Failure::new(Code::Failed, "this app holds every hotkey id"))
    }

    pub(crate) fn hold(&mut self, name: String, id: u32, grab: G) {
        self.held.push(Held { name, id, grab });
    }

    /// Takes the held hotkey `matches` picks.
    pub(crate) fn take(&mut self, matches: impl Fn(&Held<G>) -> bool) -> Option<Held<G>> {
        let at = self.held.iter().position(matches)?;
        Some(self.held.remove(at))
    }

    pub(crate) fn take_all(&mut self) -> Vec<Held<G>> {
        std::mem::take(&mut self.held)
    }

    pub(crate) fn release_all(&mut self, grabs: &mut impl Grabs<Grab = G>) {
        for held in self.take_all() {
            grabs.release(held.id, held.grab);
        }
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn held_mut(&mut self) -> &mut [Held<G>] {
        &mut self.held
    }

    /// The held hotkey `matches` picks.
    pub(crate) fn find(&self, matches: impl Fn(&Held<G>) -> bool) -> Option<&Held<G>> {
        self.held.iter().find(|held| matches(held))
    }
}

/// The app's system-wide hotkeys: their platform's thread, started by the first request.
pub(crate) struct GlobalHotkeys {
    sink: Sink,
    /// The app's id (`appIdentity`): the Wayland portal names the app's shortcuts by it.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    app_id: Option<String>,
    service: Option<Service>,
}

enum Service {
    #[cfg(target_os = "windows")]
    Windows(windows::Service),
    #[cfg(target_os = "linux")]
    X11(x11::Service),
    #[cfg(target_os = "linux")]
    Portal(portal::Service),
    /// Why there are no system-wide hotkeys here.
    None(String),
}

impl GlobalHotkeys {
    pub(crate) fn new(sink: Sink, app_id: Option<String>) -> Self {
        Self {
            sink,
            app_id,
            service: None,
        }
    }

    pub(crate) fn request(&mut self, request: Request) {
        let job = match Job::read(request) {
            Ok(job) => job,
            Err((request_id, failure)) => return (self.sink)(answer(&request_id, Err(failure))),
        };
        if self.service.is_none() && !matches!(job, Job::Register { .. }) {
            // Before the first register nothing is held: no thread or connection to let go.
            let result = match Service::unavailable() {
                Some(why) => answer(job.request_id(), Err(Failure::new(Code::Unsupported, why))),
                None => released(job.request_id()),
            };
            return (self.sink)(result);
        }
        let service = self
            .service
            .get_or_insert_with(|| Service::start(&self.sink, self.app_id.as_deref()));
        match service {
            #[cfg(target_os = "windows")]
            Service::Windows(service) => service.send(job),
            #[cfg(target_os = "linux")]
            Service::X11(service) => service.send(job),
            #[cfg(target_os = "linux")]
            Service::Portal(service) => service.send(job),
            Service::None(why) => (self.sink)(answer(
                job.request_id(),
                Err(Failure::new(Code::Unsupported, why.clone())),
            )),
        }
    }
}

impl Service {
    #[cfg(target_os = "windows")]
    fn start(sink: &Sink, _app_id: Option<&str>) -> Self {
        windows::Service::start(sink.clone()).map_or_else(Service::None, Service::Windows)
    }

    /// A Wayland session's keys reach X11 clients only while one has focus: there the portal
    /// binds them.
    #[cfg(target_os = "linux")]
    fn start(sink: &Sink, app_id: Option<&str>) -> Self {
        if let Some(why) = Self::unavailable() {
            return Service::None(why);
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Service::Portal(portal::Service::start(
                sink.clone(),
                app_id.map(str::to_string),
                portal::REPLY_TIMEOUT,
            ));
        }
        x11::Service::start(sink.clone(), None).map_or_else(Service::None, Service::X11)
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    fn start(_sink: &Sink, _app_id: Option<&str>) -> Self {
        Service::None(Self::unavailable().unwrap_or_default())
    }

    /// Why this platform or session has no system-wide hotkeys, as far as is known without
    /// starting them.
    fn unavailable() -> Option<String> {
        if cfg!(target_os = "windows") {
            None
        } else if cfg!(target_os = "linux") {
            (std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none())
                .then(|| "no X11 display or Wayland session to take keys from".into())
        } else if cfg!(target_os = "macos") {
            Some("global hotkeys are not supported on macOS".into())
        } else {
            Some("this platform has no system-wide hotkeys".into())
        }
    }
}
