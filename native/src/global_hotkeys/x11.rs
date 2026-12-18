//! X11: a hotkey is a passive grab of its key on the root window of every screen (`GrabKey`),
//! made once for each state of the lock modifiers (Caps Lock, Num Lock, Scroll Lock), as a grab
//! matches the modifiers exactly. A grab another client holds fails with `BadAccess`: a conflict.
//! When the keyboard mapping changes (`setxkbmap`, `xmodmap`), each held hotkey's key and
//! modifiers are found again and grabbed anew. The connection is this module's own, read on a
//! thread of its own; jobs reach the thread through a channel and wake it with an event sent to a
//! window of its own.
use super::{
    Accelerator, Code, Failure, Grabs, Job, Key, Layout, Modifiers, Named, Registry, Sink,
    char_key, press,
};
use std::{
    sync::{Arc, mpsc},
    thread::JoinHandle,
};
use winit::keyboard::KeyCode;
use winit::platform::scancode::PhysicalKeyExtScancode as _;
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, GrabMode,
    Mapping, ModMask, WindowClass,
};
use x11rb::protocol::{ErrorKind, Event};
use x11rb::rust_connection::RustConnection;
use xkeysym::{Keysym, key};

const SHIFT: u16 = 1;
const LOCK: u16 = 1 << 1;
const CONTROL: u16 = 1 << 2;
/// The eight modifier bits of an event's state (the rest are pointer buttons).
const MODIFIER_BITS: u16 = 0xff;

pub(super) struct Service {
    connection: Arc<RustConnection>,
    window: u32,
    jobs: Option<mpsc::Sender<Job>>,
    sink: Sink,
    thread: Option<JoinHandle<()>>,
}

impl Service {
    /// On X11 `display` (`DISPLAY`'s when None).
    pub(super) fn start(sink: Sink, display: Option<&str>) -> Result<Self, String> {
        let failed = |error: &dyn std::fmt::Display| format!("X11 hotkeys: {error}");
        let (connection, screen) = RustConnection::connect(display).map_err(|e| failed(&e))?;
        let roots: Vec<u32> = connection.setup().roots.iter().map(|s| s.root).collect();
        let root = roots[screen];
        let keyboard = Keyboard::read(&connection).map_err(|failure| failed(&failure.message))?;
        let window = connection.generate_id().map_err(|e| failed(&e))?;
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .map_err(|e| failed(&e))?
            .check()
            .map_err(|e| failed(&e))?;
        let connection = Arc::new(connection);
        let (jobs, received) = mpsc::channel();
        let thread = {
            let (connection, sink) = (connection.clone(), sink.clone());
            std::thread::Builder::new()
                .name("tarve-hotkeys".into())
                .spawn(move || {
                    let grabs = Grabber {
                        connection: &connection,
                        roots,
                        keyboard,
                    };
                    run(grabs, &sink, &received);
                })
                .map_err(|e| failed(&e))?
        };
        Ok(Self {
            connection,
            window,
            jobs: Some(jobs),
            sink,
            thread: Some(thread),
        })
    }

    pub(super) fn send(&self, job: Job) {
        let request_id = job.request_id().to_string();
        let sent = self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok())
            && self.wake();
        if !sent {
            (self.sink)(super::answer(
                &request_id,
                Err(Failure::new(
                    Code::Failed,
                    "the X11 hotkey thread has ended",
                )),
            ));
        }
    }

    /// Wakes the thread: an event for its own window, which only its creator receives.
    fn wake(&self) -> bool {
        let event = ClientMessageEvent::new(32, self.window, AtomEnum::NONE, [0_u32; 5]);
        self.connection
            .send_event(false, self.window, EventMask::NO_EVENT, event)
            .is_ok()
            && self.connection.flush().is_ok()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        // Its channel gone, the thread releases its grabs and ends once woken.
        drop(self.jobs.take());
        self.wake();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(mut grabs: Grabber<'_>, sink: &Sink, jobs: &mpsc::Receiver<Job>) {
    let mut registry = Registry::new();
    let mut repeats = Repeats::default();
    while let Ok(event) = grabs.connection.wait_for_event() {
        match event {
            Event::ClientMessage(_) => loop {
                match jobs.try_recv() {
                    Ok(job) => sink(registry.run(&mut grabs, &job)),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        registry.release_all(&mut grabs);
                        return;
                    }
                }
            },
            Event::KeyPress(key) => {
                if !repeats.pressed(key.detail, key.time) {
                    continue;
                }
                let state = u16::from(key.state) & MODIFIER_BITS;
                let pressed = |held: &super::Held<Option<Grab>>| {
                    held.grab
                        .as_ref()
                        .is_some_and(|grab| grab.matches(key.detail, state))
                };
                if let Some(held) = registry.find(pressed) {
                    sink(press(&held.name));
                }
            }
            Event::KeyRelease(key) => repeats.released(key.detail, key.time),
            Event::MappingNotify(notify) if notify.request != Mapping::POINTER => {
                grabs.remap(&mut registry);
            }
            _ => {}
        }
    }
}

/// Tells a key's presses from its auto-repeats: the server repeats a held key as a release and a
/// press at the same time.
#[derive(Default)]
pub(super) struct Repeats {
    /// The key last released, and when.
    released: Option<(u8, u32)>,
}

impl Repeats {
    /// Whether a press of `keycode` at `time` is the key's own, not a repeat.
    pub(super) fn pressed(&mut self, keycode: u8, time: u32) -> bool {
        self.released != Some((keycode, time))
    }

    pub(super) fn released(&mut self, keycode: u8, time: u32) {
        self.released = Some((keycode, time));
    }
}

/// A hotkey's key and modifiers on the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Keys {
    keycode: u8,
    modifiers: u16,
}

/// A hotkey's grabs: its keys in each state of the lock modifiers.
pub(super) struct Grab {
    keys: Keys,
    /// The lock modifiers, which a press may carry in any state.
    locks: u16,
    states: Vec<u16>,
}

impl Grab {
    fn matches(&self, keycode: u8, state: u16) -> bool {
        self.keys.keycode == keycode && (state & !self.locks) == self.keys.modifiers
    }
}

/// The calls a grab makes on the server, apart for tests.
pub(super) trait KeyGrabs {
    fn grab_key(&self, keycode: u8, modifiers: u16) -> Result<(), GrabError>;
    /// Lets the grab go, once the server has: an error only on a broken connection.
    fn ungrab_key(&self, keycode: u8, modifiers: u16) -> Result<(), String>;
}

#[derive(Debug)]
pub(super) enum GrabError {
    /// `BadAccess`: another client grabbed it.
    Taken,
    Other(String),
}

/// Every combination of the lock modifiers in `locks` (none held first).
pub(super) fn lock_states(locks: &[u16]) -> Vec<u16> {
    let mut states = vec![0];
    for &lock in locks {
        for at in 0..states.len() {
            let state = states[at] | lock;
            if !states.contains(&state) {
                states.push(state);
            }
        }
    }
    states
}

/// Grabs `keycode` with `modifiers` in every state of `locks`: the states grabbed, or why not,
/// with none of them left grabbed.
pub(super) fn grab_states(
    server: &impl KeyGrabs,
    keycode: u8,
    modifiers: u16,
    locks: &[u16],
    name: &str,
) -> Result<Vec<u16>, Failure> {
    let mut states = Vec::new();
    for state in lock_states(locks) {
        if let Err(error) = server.grab_key(keycode, modifiers | state) {
            let mut failure = match error {
                GrabError::Taken => Failure::new(
                    Code::Conflict,
                    format!("{name} is already grabbed by another app"),
                ),
                GrabError::Other(message) => {
                    Failure::new(Code::Failed, format!("XGrabKey({name}) failed: {message}"))
                }
            };
            for held in states {
                if let Err(message) = server.ungrab_key(keycode, modifiers | held) {
                    failure = Failure::new(
                        Code::Failed,
                        format!("XUngrabKey({name}) failed: {message}"),
                    );
                }
            }
            return Err(failure);
        }
        states.push(state);
    }
    Ok(states)
}

struct Grabber<'c> {
    connection: &'c RustConnection,
    /// The root window of each screen.
    roots: Vec<u32>,
    keyboard: Keyboard,
}

impl Grabber<'_> {
    fn grab_on(&self, root: u32, keycode: u8, modifiers: u16) -> Result<(), GrabError> {
        let checked = self
            .connection
            .grab_key(
                false,
                root,
                ModMask::from(modifiers),
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .map_err(|error| GrabError::Other(error.to_string()))?
            .check();
        match checked {
            Ok(()) => Ok(()),
            Err(ReplyError::X11Error(error)) if error.error_kind == ErrorKind::Access => {
                Err(GrabError::Taken)
            }
            Err(error) => Err(GrabError::Other(error.to_string())),
        }
    }

    fn ungrab_on(&self, root: u32, keycode: u8, modifiers: u16) -> Result<(), String> {
        self.connection
            .ungrab_key(keycode, root, ModMask::from(modifiers))
            .map_err(|error| error.to_string())?
            .check()
            .map_err(|error| error.to_string())
    }

    /// The keyboard mapping changed: each held hotkey's keys are found again. A hotkey whose keys
    /// and lock modifiers are the same keeps its grabs, so none of its presses goes by ungrabbed;
    /// the others let theirs go and grab anew, in the order the hotkeys were registered. One whose key this keyboard has not, or whose keys another client or
    /// hotkey holds now, holds none until a later change gives it some.
    fn remap(&mut self, registry: &mut Registry<Option<Grab>>) {
        match Keyboard::read(self.connection) {
            Ok(keyboard) => self.keyboard = keyboard,
            Err(_) => return,
        }
        let locks = self.keyboard.locks().iter().fold(0, |all, lock| all | lock);
        let mut keys = Vec::new();
        for held in registry.held_mut() {
            keys.push(
                Accelerator::parse(&held.name)
                    .and_then(|accelerator| self.keys(&accelerator))
                    .ok(),
            );
        }
        for (held, keys) in registry.held_mut().iter_mut().zip(&keys) {
            let kept = held
                .grab
                .as_ref()
                .is_some_and(|grab| Some(grab.keys) == *keys && grab.locks == locks);
            if !kept && let Some(grab) = held.grab.take() {
                self.release(held.id, Some(grab));
            }
        }
        for (at, keys) in keys.into_iter().enumerate() {
            let held = &registry.held_mut()[at];
            let Some(keys) = keys.filter(|_| held.grab.is_none()) else {
                continue;
            };
            if registry
                .held_mut()
                .iter()
                .any(|other| Self::holds(&other.grab, &keys))
            {
                continue;
            }
            let held = &mut registry.held_mut()[at];
            held.grab = self.grab(held.id, keys, &held.name).ok().flatten();
        }
    }
}

impl KeyGrabs for Grabber<'_> {
    fn grab_key(&self, keycode: u8, modifiers: u16) -> Result<(), GrabError> {
        for (at, &root) in self.roots.iter().enumerate() {
            if let Err(error) = self.grab_on(root, keycode, modifiers) {
                for &grabbed in &self.roots[..at] {
                    self.ungrab_on(grabbed, keycode, modifiers)
                        .map_err(GrabError::Other)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn ungrab_key(&self, keycode: u8, modifiers: u16) -> Result<(), String> {
        self.roots
            .iter()
            .try_for_each(|&root| self.ungrab_on(root, keycode, modifiers))
    }
}

impl Grabs for Grabber<'_> {
    type Keys = Keys;
    /// None while the keyboard has no key for the hotkey, after a mapping change.
    type Grab = Option<Grab>;

    fn keys(&mut self, accelerator: &Accelerator) -> Result<Keys, Failure> {
        let (keycode, shift) = self.keyboard.key(accelerator)?;
        let modifiers = self
            .keyboard
            .mask(accelerator.modifiers, shift, &accelerator.name)?;
        Ok(Keys { keycode, modifiers })
    }

    fn grab(&mut self, _id: u32, keys: Keys, name: &str) -> Result<Option<Grab>, Failure> {
        let locks = self.keyboard.locks();
        let states = grab_states(self, keys.keycode, keys.modifiers, &locks, name)?;
        Ok(Some(Grab {
            keys,
            locks: locks.iter().fold(0, |all, lock| all | lock),
            states,
        }))
    }

    fn holds(grab: &Option<Grab>, keys: &Keys) -> bool {
        grab.as_ref().is_some_and(|grab| grab.keys == *keys)
    }

    fn release(&mut self, _id: u32, grab: Option<Grab>) {
        let Some(grab) = grab else { return };
        for state in grab.states {
            // Fails only on a broken connection, whose grabs are gone with it.
            let _ = self.ungrab_key(grab.keys.keycode, grab.keys.modifiers | state);
        }
    }
}

/// The keysym of a named key.
pub(super) fn named_keysym(named: Named) -> u32 {
    match named {
        Named::Escape => key::Escape,
        Named::Enter => key::Return,
        Named::Space => key::space,
        Named::Delete => key::Delete,
        Named::Backspace => key::BackSpace,
        Named::Tab => key::Tab,
        Named::Home => key::Home,
        Named::End => key::End,
        Named::PageUp => key::Prior,
        Named::PageDown => key::Next,
        Named::ArrowUp => key::Up,
        Named::ArrowDown => key::Down,
        Named::ArrowLeft => key::Left,
        Named::ArrowRight => key::Right,
        Named::Insert => key::Insert,
        Named::F(number) => key::F1 + u32::from(number) - 1,
    }
}

/// The server's keyboard mapping: each keycode's keysyms (group 1 and its Shift level first, then
/// group 2's), and the keycodes of each modifier.
pub(super) struct Keyboard {
    min_keycode: u8,
    per_keycode: usize,
    keysyms: Vec<u32>,
    /// Shift, Lock, Control, Mod1–Mod5.
    modifiers: Vec<Vec<u8>>,
}

impl Keyboard {
    pub(super) fn new(
        min_keycode: u8,
        per_keycode: usize,
        keysyms: Vec<u32>,
        modifiers: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            min_keycode,
            per_keycode,
            keysyms,
            modifiers,
        }
    }

    pub(super) fn read(connection: &RustConnection) -> Result<Self, Failure> {
        let failed = |error: &dyn std::fmt::Display| {
            Failure::new(
                Code::Failed,
                format!("cannot read the X11 keyboard mapping: {error}"),
            )
        };
        let setup = connection.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let mapping = connection
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|e| failed(&e))?
            .reply()
            .map_err(|e| failed(&e))?;
        let modifiers = connection
            .get_modifier_mapping()
            .map_err(|e| failed(&e))?
            .reply()
            .map_err(|e| failed(&e))?;
        let per_modifier = usize::from(modifiers.keycodes_per_modifier()).max(1);
        Ok(Self::new(
            min,
            usize::from(mapping.keysyms_per_keycode),
            mapping.keysyms,
            modifiers
                .keycodes
                .chunks(per_modifier)
                .map(<[u8]>::to_vec)
                .collect(),
        ))
    }

    fn keysyms(&self, keycode: u8) -> &[u32] {
        let Some(index) = keycode.checked_sub(self.min_keycode) else {
            return &[];
        };
        let at = usize::from(index) * self.per_keycode;
        self.keysyms.get(at..at + self.per_keycode).unwrap_or(&[])
    }

    fn keycodes(&self) -> impl Iterator<Item = u8> + '_ {
        let count = self.keysyms.len() / self.per_keycode.max(1);
        (0..count).filter_map(|index| u8::try_from(usize::from(self.min_keycode) + index).ok())
    }

    /// The first key with `keysym` in group 1, else in any group.
    pub(super) fn keycode_of(&self, keysym: u32) -> Option<u8> {
        let on = |columns: std::ops::Range<usize>| {
            self.keycodes().find(|&keycode| {
                let keysyms = self.keysyms(keycode);
                keysyms[columns.start.min(keysyms.len())..columns.end.min(keysyms.len())]
                    .contains(&keysym)
            })
        };
        on(0..2).or_else(|| on(0..self.per_keycode))
    }

    /// The mask of the modifier a key typing one of `keysyms` sets.
    fn modifier(&self, keysyms: &[u32]) -> Option<u16> {
        self.modifiers
            .iter()
            .position(|keycodes| {
                keycodes.iter().any(|&keycode| {
                    keycode != 0 && self.keysyms(keycode).iter().any(|s| keysyms.contains(s))
                })
            })
            .map(|index| 1 << index)
    }

    /// The modifier mask of an accelerator's modifiers, with Shift when its character asks.
    pub(super) fn mask(
        &self,
        modifiers: Modifiers,
        shift: bool,
        name: &str,
    ) -> Result<u16, Failure> {
        let missing = |modifier: &str| {
            Failure::new(
                Code::Invalid,
                format!("{name}: no X11 modifier holds {modifier}"),
            )
        };
        let mut mask = 0;
        if modifiers.shift || shift {
            mask |= SHIFT;
        }
        if modifiers.ctrl {
            mask |= CONTROL;
        }
        if modifiers.alt {
            mask |= self
                .modifier(&[key::Alt_L, key::Alt_R])
                .ok_or_else(|| missing("Alt"))?;
        }
        if modifiers.meta {
            mask |= self
                .modifier(&[key::Super_L, key::Super_R])
                .ok_or_else(|| missing("Super"))?;
        }
        Ok(mask)
    }

    /// The lock modifiers: Caps Lock, and those Num Lock and Scroll Lock set.
    pub(super) fn locks(&self) -> Vec<u16> {
        let mut locks = vec![LOCK];
        locks.extend(self.modifier(&[key::Num_Lock]));
        locks.extend(self.modifier(&[key::Scroll_Lock]));
        locks
    }

    /// The keycode of an accelerator's key, and whether its character adds Shift.
    pub(super) fn key(&self, accelerator: &Accelerator) -> Result<(u8, bool), Failure> {
        let found = match accelerator.key {
            Key::Named(named) => self.keycode_of(named_keysym(named)).map(|key| (key, false)),
            Key::Char(ch) => char_key(self, ch),
        };
        found.ok_or_else(|| {
            Failure::new(
                Code::Invalid,
                format!("no key of this keyboard types {}", accelerator.name),
            )
        })
    }
}

impl Layout for Keyboard {
    type Key = u8;

    fn typing(&self, ch: char) -> Option<(u8, bool)> {
        [0, 2].into_iter().find_map(|group| {
            self.keycodes().find_map(|keycode| {
                let keysyms = self.keysyms(keycode);
                (group..group + 2).find_map(|column| {
                    let typed = Keysym::new(*keysyms.get(column)?).key_char()?;
                    (typed == ch).then_some((keycode, column % 2 == 1))
                })
            })
        })
    }

    fn at(&self, code: KeyCode) -> Option<u8> {
        let keycode = u8::try_from(code.to_scancode()? + 8).ok()?;
        (!self.keysyms(keycode).is_empty()).then_some(keycode)
    }

    fn latin(&self) -> Option<bool> {
        let mut letters = crate::runtime::US_KEYS[..26]
            .iter()
            .filter_map(|&(code, ..)| {
                let first = *self.keysyms(self.at(code)?).first()?;
                (first != 0).then(|| Keysym::new(first).key_char())
            })
            .peekable();
        letters.peek()?;
        Some(letters.any(|typed| typed.is_some_and(|ch| ch.is_ascii_alphabetic())))
    }
}
