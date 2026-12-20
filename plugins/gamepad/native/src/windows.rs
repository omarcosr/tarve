//! Windows: Windows.Gaming.Input, else XInput.
//!
//! Windows.Gaming.Input lists every game controller (Xbox ones as `Gamepad`, with the W3C
//! standard layout and the trigger motors; others as `RawGameController`, with their raw
//! buttons, switches and axes), with names and USB ids, and tells when one connects or goes.
//! It has no event for input, so input is polled each frame while a controller is connected.
//! XInput serves only where Windows.Gaming.Input cannot be activated (Windows Server Core): it
//! knows four Xbox-compatible controllers, without names or ids, and no connections, so it is
//! polled every frame while watched.

use crate::pad::{
    FLAG_RUMBLE, FLAG_STANDARD, Pad, Rumble, Rumbled, STANDARD_AXES, STANDARD_BUTTONS, button,
};
use crate::{BACKEND_WINDOWS_GAMING_INPUT, BACKEND_XINPUT, Backend};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Foundation::EventHandler;
use windows::Gaming::Input::{
    GameControllerSwitchPosition, Gamepad, GamepadButtons, GamepadReading, GamepadVibration,
    RawGameController,
};
use windows_core::HSTRING;

pub fn start() -> Result<Box<dyn Backend>, String> {
    match Wgi::start() {
        Ok(backend) => Ok(Box::new(backend)),
        Err(wgi) => match XInput::start() {
            Ok(backend) => Ok(Box::new(backend)),
            Err(xinput) => Err(format!("Windows.Gaming.Input: {wgi}; XInput: {xinput}")),
        },
    }
}

type Stop = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Due {
    /// Each pad's pending stop and when it is due.
    stops: Vec<(u32, Instant, Stop)>,
    closed: bool,
}

/// Stops the motors when each rumble's time is up. One thread, started by the first rumble,
/// waits for the next due stop; the backend joins it when it goes, so no thread of this library
/// outlives it (the app may unload the library right after). Starting a rumble and running a stop
/// both hold the lock, so an older rumble's stop never cuts a newer one short.
#[derive(Default)]
struct Stops {
    due: Arc<(Mutex<Due>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

fn lock(due: &Mutex<Due>) -> MutexGuard<'_, Due> {
    due.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Stops {
    /// Runs `start`; when it says the motors started, `stop` runs after `duration` instead of pad
    /// `id`'s pending stop, unless a later rumble or stop of the pad comes first. When they did
    /// not start, the pending stop stays: the earlier rumble still runs.
    fn start(
        &mut self,
        id: u32,
        duration: Duration,
        start: impl FnOnce() -> bool,
        stop: impl FnOnce() + Send + 'static,
    ) -> bool {
        if self.thread.is_none() {
            let due = self.due.clone();
            match std::thread::Builder::new()
                .name("tarve-gamepad-rumble".into())
                .spawn(move || wait_for_stops(&due))
            {
                Ok(thread) => self.thread = Some(thread),
                Err(_) => return false,
            }
        }
        let (due, wake) = &*self.due;
        let mut due = lock(due);
        if !start() {
            return false;
        }
        due.stops.retain(|(pad, _, _)| *pad != id);
        due.stops
            .push((id, Instant::now() + duration, Box::new(stop)));
        wake.notify_one();
        true
    }

    /// Runs `stop` at once instead of pad `id`'s pending stop.
    fn stop(&mut self, id: u32, stop: impl FnOnce()) {
        let mut due = lock(&self.due.0);
        due.stops.retain(|(pad, _, _)| *pad != id);
        stop();
    }

    /// Ends the thread, dropping the pending stops (the backend stops every motor itself).
    fn close(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        lock(&self.due.0).closed = true;
        self.due.1.notify_one();
        let _ = thread.join();
    }
}

impl Drop for Stops {
    fn drop(&mut self) {
        self.close();
    }
}

fn wait_for_stops(due: &(Mutex<Due>, Condvar)) {
    let (due, wake) = due;
    let mut guard = lock(due);
    loop {
        if guard.closed {
            return;
        }
        let now = Instant::now();
        if let Some(index) = guard.stops.iter().position(|(_, at, _)| *at <= now) {
            let (_, _, stop) = guard.stops.swap_remove(index);
            stop();
            continue;
        }
        guard = match guard.stops.iter().map(|(_, at, _)| *at).min() {
            Some(next) => {
                wake.wait_timeout(guard, next - now)
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .0
            }
            None => wake
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        };
    }
}

fn standard_from_reading(reading: &GamepadReading, buttons: &mut [f32], axes: &mut [f32]) {
    let held = |flag: GamepadButtons| {
        if reading.Buttons.0 & flag.0 != 0 {
            1.0
        } else {
            0.0
        }
    };
    buttons[button::A] = held(GamepadButtons::A);
    buttons[button::B] = held(GamepadButtons::B);
    buttons[button::X] = held(GamepadButtons::X);
    buttons[button::Y] = held(GamepadButtons::Y);
    buttons[button::LEFT_SHOULDER] = held(GamepadButtons::LeftShoulder);
    buttons[button::RIGHT_SHOULDER] = held(GamepadButtons::RightShoulder);
    buttons[button::LEFT_TRIGGER] = reading.LeftTrigger as f32;
    buttons[button::RIGHT_TRIGGER] = reading.RightTrigger as f32;
    buttons[button::BACK] = held(GamepadButtons::View);
    buttons[button::START] = held(GamepadButtons::Menu);
    buttons[button::LEFT_STICK] = held(GamepadButtons::LeftThumbstick);
    buttons[button::RIGHT_STICK] = held(GamepadButtons::RightThumbstick);
    buttons[button::DPAD_UP] = held(GamepadButtons::DPadUp);
    buttons[button::DPAD_DOWN] = held(GamepadButtons::DPadDown);
    buttons[button::DPAD_LEFT] = held(GamepadButtons::DPadLeft);
    buttons[button::DPAD_RIGHT] = held(GamepadButtons::DPadRight);
    // Windows.Gaming.Input keeps the guide button to the system.
    buttons[button::GUIDE] = 0.0;
    // Up is positive there, negative in the standard layout.
    axes[0] = reading.LeftThumbstickX as f32;
    axes[1] = -reading.LeftThumbstickY as f32;
    axes[2] = reading.RightThumbstickX as f32;
    axes[3] = -reading.RightThumbstickY as f32;
}

struct Controller {
    key: HSTRING,
    raw: RawGameController,
    gamepad: Option<Gamepad>,
    switches: Vec<GameControllerSwitchPosition>,
    raw_buttons: Vec<bool>,
    raw_axes: Vec<f64>,
}

pub struct Wgi {
    raw_added: i64,
    raw_removed: i64,
    gamepad_added: i64,
    gamepad_removed: i64,
    changed: Arc<AtomicBool>,
    controllers: Vec<Controller>,
    stops: Stops,
}

fn on_change<T: windows_core::RuntimeType + 'static>(changed: &Arc<AtomicBool>) -> EventHandler<T> {
    let changed = changed.clone();
    EventHandler::new(move |_, _| {
        changed.store(true, Ordering::Release);
        crate::wake();
        Ok(())
    })
}

impl Wgi {
    pub fn start() -> Result<Wgi, String> {
        let changed = Arc::new(AtomicBool::new(true));
        let error = |error: windows_core::Error| error.message();
        let raw_added =
            RawGameController::RawGameControllerAdded(&on_change(&changed)).map_err(error)?;
        let mut backend = Wgi {
            raw_added,
            raw_removed: 0,
            gamepad_added: 0,
            gamepad_removed: 0,
            changed: changed.clone(),
            controllers: Vec::new(),
            stops: Stops::default(),
        };
        backend.raw_removed =
            RawGameController::RawGameControllerRemoved(&on_change(&changed)).map_err(error)?;
        backend.gamepad_added = Gamepad::GamepadAdded(&on_change(&changed)).map_err(error)?;
        backend.gamepad_removed = Gamepad::GamepadRemoved(&on_change(&changed)).map_err(error)?;
        Ok(backend)
    }

    /// Lines the controllers (and `pads`, one per controller) up with the system's list: new
    /// ones get a pad, gone ones lose theirs, and a controller recognized as a gamepad since
    /// takes the standard layout.
    fn refresh(&mut self, pads: &mut Vec<Pad>) {
        let Ok(list) = RawGameController::RawGameControllers() else {
            return;
        };
        let mut present = Vec::new();
        for raw in list {
            let Ok(key) = raw.NonRoamableId() else {
                continue;
            };
            present.push(key.clone());
            let index = match self
                .controllers
                .iter()
                .position(|controller| controller.key == key)
            {
                Some(index) => index,
                None => {
                    let name = raw
                        .DisplayName()
                        .map(|name| name.to_string_lossy())
                        .unwrap_or_default();
                    let vendor = raw.HardwareVendorId().unwrap_or(0);
                    let product = raw.HardwareProductId().unwrap_or(0);
                    let (buttons, switches, axes) = (
                        raw.ButtonCount().unwrap_or(0).max(0) as usize,
                        raw.SwitchCount().unwrap_or(0).max(0) as usize,
                        raw.AxisCount().unwrap_or(0).max(0) as usize,
                    );
                    pads.push(Pad::new(
                        name,
                        vendor,
                        product,
                        0,
                        buttons + 4 * switches,
                        axes,
                    ));
                    self.controllers.push(Controller {
                        key,
                        raw,
                        gamepad: None,
                        switches: vec![GameControllerSwitchPosition::Center; switches],
                        raw_buttons: vec![false; buttons],
                        raw_axes: vec![0.0; axes],
                    });
                    self.controllers.len() - 1
                }
            };
            let controller = &mut self.controllers[index];
            if controller.gamepad.is_none()
                && let Ok(gamepad) = Gamepad::FromGameController(&controller.raw)
            {
                controller.gamepad = Some(gamepad);
                let pad = &mut pads[index];
                pad.flags = FLAG_STANDARD | FLAG_RUMBLE;
                pad.buttons = vec![0.0; STANDARD_BUTTONS];
                pad.axes = vec![0.0; STANDARD_AXES];
            }
        }
        let mut index = 0;
        while index < self.controllers.len() {
            if present.contains(&self.controllers[index].key) {
                index += 1;
            } else {
                self.controllers.remove(index);
                pads.remove(index);
            }
        }
    }
}

impl Drop for Wgi {
    fn drop(&mut self) {
        let _ = RawGameController::RemoveRawGameControllerAdded(self.raw_added);
        let _ = RawGameController::RemoveRawGameControllerRemoved(self.raw_removed);
        let _ = Gamepad::RemoveGamepadAdded(self.gamepad_added);
        let _ = Gamepad::RemoveGamepadRemoved(self.gamepad_removed);
        self.stops.close();
        // Unwatching mid-rumble leaves no motor running.
        for gamepad in self
            .controllers
            .iter()
            .filter_map(|controller| controller.gamepad.as_ref())
        {
            let _ = gamepad.SetVibration(GamepadVibration::default());
        }
    }
}

impl Backend for Wgi {
    fn kind(&self) -> u32 {
        BACKEND_WINDOWS_GAMING_INPUT
    }

    fn poll(&mut self, pads: &mut Vec<Pad>) -> bool {
        if self.changed.swap(false, Ordering::AcqRel) {
            self.refresh(pads);
        }
        for (controller, pad) in self.controllers.iter_mut().zip(pads.iter_mut()) {
            if let Some(gamepad) = &controller.gamepad {
                if let Ok(reading) = gamepad.GetCurrentReading() {
                    standard_from_reading(&reading, &mut pad.buttons, &mut pad.axes);
                }
                continue;
            }
            if controller
                .raw
                .GetCurrentReading(
                    &mut controller.raw_buttons,
                    &mut controller.switches,
                    &mut controller.raw_axes,
                )
                .is_err()
            {
                continue;
            }
            let count = controller.raw_buttons.len();
            for (value, pressed) in pad.buttons.iter_mut().zip(&controller.raw_buttons) {
                *value = if *pressed { 1.0 } else { 0.0 };
            }
            for (index, switch) in controller.switches.iter().enumerate() {
                let (up, down, left, right) = switch_directions(*switch);
                for (offset, held) in [up, down, left, right].into_iter().enumerate() {
                    pad.buttons[count + 4 * index + offset] = if held { 1.0 } else { 0.0 };
                }
            }
            // Raw axes run 0..1.
            for (value, raw) in pad.axes.iter_mut().zip(&controller.raw_axes) {
                *value = (*raw as f32) * 2.0 - 1.0;
            }
        }
        !pads.is_empty()
    }

    fn rumble(&mut self, pads: &[Pad], id: u32, rumble: Rumble) -> Rumbled {
        let Some(controller) = pads
            .iter()
            .position(|pad| pad.id == id)
            .and_then(|index| self.controllers.get(index))
        else {
            return Rumbled::NoPad;
        };
        let Some(gamepad) = controller.gamepad.clone() else {
            return Rumbled::Unsupported;
        };
        if rumble.is_stop() {
            self.stops.stop(id, || {
                let _ = gamepad.SetVibration(GamepadVibration::default());
            });
            return Rumbled::Played;
        }
        let vibration = GamepadVibration {
            LeftMotor: rumble.strong.into(),
            RightMotor: rumble.weak.into(),
            LeftTrigger: rumble.left_trigger.into(),
            RightTrigger: rumble.right_trigger.into(),
        };
        let stopping = gamepad.clone();
        let started = self.stops.start(
            id,
            Duration::from_millis(rumble.duration_ms.into()),
            || gamepad.SetVibration(vibration).is_ok(),
            move || {
                let _ = stopping.SetVibration(GamepadVibration::default());
            },
        );
        if started {
            Rumbled::Played
        } else {
            Rumbled::Unsupported
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    packet: u32,
    gamepad: XInputGamepad,
}

#[repr(C)]
struct XInputVibration {
    left: u16,
    right: u16,
}

type XInputGetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;
type XInputSetState = unsafe extern "system" fn(u32, *mut XInputVibration) -> u32;

/// Asking an empty slot is slow (XInput looks for a device each time): empty slots are asked
/// every this many polls.
const XINPUT_EMPTY_SLOT_POLLS: u32 = 30;

pub struct XInput {
    get_state: XInputGetState,
    set_state: XInputSetState,
    /// The pad id of each of the four slots while connected.
    slots: [Option<u32>; 4],
    polls: u32,
    stops: Stops,
}

impl XInput {
    pub fn start() -> Result<XInput, String> {
        use windows::Win32::System::LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        };
        // SAFETY: a system library by name, from System32 only; it stays loaded for the process.
        let library = unsafe {
            LoadLibraryExW(
                windows_core::w!("xinput1_4.dll"),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|error| error.message())?;
        let get_state = unsafe { GetProcAddress(library, windows_core::s!("XInputGetState")) }
            .ok_or("no XInputGetState")?;
        let set_state = unsafe { GetProcAddress(library, windows_core::s!("XInputSetState")) }
            .ok_or("no XInputSetState")?;
        Ok(XInput {
            // SAFETY: XInput's documented signatures.
            get_state: unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, XInputGetState>(
                    get_state,
                )
            },
            set_state: unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, XInputSetState>(
                    set_state,
                )
            },
            slots: [None; 4],
            polls: 0,
            stops: Stops::default(),
        })
    }
}

impl Drop for XInput {
    fn drop(&mut self) {
        self.stops.close();
        // Unwatching mid-rumble leaves no motor running.
        for slot in (0..4u32).filter(|&slot| self.slots[slot as usize].is_some()) {
            let mut stop = XInputVibration { left: 0, right: 0 };
            // SAFETY: a slot below 4 and a vibration XInput reads.
            unsafe { (self.set_state)(slot, &mut stop) };
        }
    }
}

impl Backend for XInput {
    fn kind(&self) -> u32 {
        BACKEND_XINPUT
    }

    fn poll(&mut self, pads: &mut Vec<Pad>) -> bool {
        let empty_slots_due = self.polls.is_multiple_of(XINPUT_EMPTY_SLOT_POLLS);
        self.polls = self.polls.wrapping_add(1);
        for slot in 0..4u32 {
            let connected = self.slots[slot as usize];
            if connected.is_none() && !empty_slots_due {
                continue;
            }
            let mut state = XInputState::default();
            // SAFETY: a slot number below 4 and a state it fills.
            let found = unsafe { (self.get_state)(slot, &mut state) } == 0;
            match (connected, found) {
                (None, true) => {
                    let pad = Pad::new(
                        format!("XInput Controller {}", slot + 1),
                        0,
                        0,
                        FLAG_STANDARD | FLAG_RUMBLE,
                        STANDARD_BUTTONS,
                        STANDARD_AXES,
                    );
                    self.slots[slot as usize] = Some(pad.id);
                    pads.push(pad);
                }
                (Some(id), false) => {
                    self.slots[slot as usize] = None;
                    pads.retain(|pad| pad.id != id);
                    continue;
                }
                (None, false) => continue,
                (Some(_), true) => {}
            }
            let id = self.slots[slot as usize];
            let Some(pad) = pads.iter_mut().find(|pad| Some(pad.id) == id) else {
                continue;
            };
            let gamepad = &state.gamepad;
            let held = |flag: u16| {
                if gamepad.buttons & flag != 0 {
                    1.0
                } else {
                    0.0
                }
            };
            let buttons = &mut pad.buttons;
            buttons[button::A] = held(0x1000);
            buttons[button::B] = held(0x2000);
            buttons[button::X] = held(0x4000);
            buttons[button::Y] = held(0x8000);
            buttons[button::LEFT_SHOULDER] = held(0x0100);
            buttons[button::RIGHT_SHOULDER] = held(0x0200);
            buttons[button::LEFT_TRIGGER] = f32::from(gamepad.left_trigger) / 255.0;
            buttons[button::RIGHT_TRIGGER] = f32::from(gamepad.right_trigger) / 255.0;
            buttons[button::BACK] = held(0x0020);
            buttons[button::START] = held(0x0010);
            buttons[button::LEFT_STICK] = held(0x0040);
            buttons[button::RIGHT_STICK] = held(0x0080);
            buttons[button::DPAD_UP] = held(0x0001);
            buttons[button::DPAD_DOWN] = held(0x0002);
            buttons[button::DPAD_LEFT] = held(0x0004);
            buttons[button::DPAD_RIGHT] = held(0x0008);
            let axis = |value: i16| (f32::from(value) / 32767.0).clamp(-1.0, 1.0);
            pad.axes[0] = axis(gamepad.thumb_lx);
            pad.axes[1] = -axis(gamepad.thumb_ly);
            pad.axes[2] = axis(gamepad.thumb_rx);
            pad.axes[3] = -axis(gamepad.thumb_ry);
        }
        true
    }

    fn rumble(&mut self, _pads: &[Pad], id: u32, rumble: Rumble) -> Rumbled {
        let Some(slot) = self.slots.iter().position(|slot| *slot == Some(id)) else {
            return Rumbled::NoPad;
        };
        let speed = |value: f32| (value * 65535.0).round() as u16;
        let set_state = self.set_state;
        // SAFETY: a slot below 4 and a vibration XInput reads.
        let set = move |left: u16, right: u16| unsafe { set_state(slot as u32, &mut XInputVibration { left, right }) } == 0;
        if rumble.is_stop() {
            let mut stopped = false;
            self.stops.stop(id, || stopped = set(0, 0));
            return if stopped {
                Rumbled::Played
            } else {
                Rumbled::NoPad
            };
        }
        let started = self.stops.start(
            id,
            Duration::from_millis(rumble.duration_ms.into()),
            || set(speed(rumble.strong), speed(rumble.weak)),
            move || {
                set(0, 0);
            },
        );
        if started {
            Rumbled::Played
        } else {
            Rumbled::NoPad
        }
    }
}

fn switch_directions(position: GameControllerSwitchPosition) -> (bool, bool, bool, bool) {
    match position {
        GameControllerSwitchPosition::Up => (true, false, false, false),
        GameControllerSwitchPosition::UpRight => (true, false, false, true),
        GameControllerSwitchPosition::Right => (false, false, false, true),
        GameControllerSwitchPosition::DownRight => (false, true, false, true),
        GameControllerSwitchPosition::Down => (false, true, false, false),
        GameControllerSwitchPosition::DownLeft => (false, true, true, false),
        GameControllerSwitchPosition::Left => (false, false, true, false),
        GameControllerSwitchPosition::UpLeft => (true, false, true, false),
        _ => (false, false, false, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_pending_stop_ends_with_its_backend_and_no_thread_outlives_it() {
        let mut stops = Stops::default();
        let held = Arc::new(());
        let in_stop = held.clone();
        assert!(stops.start(1, Duration::from_secs(600), || true, move || drop(in_stop)));
        drop(stops);
        assert_eq!(
            Arc::strong_count(&held),
            1,
            "the stop's thread is gone, and the stop with it, unrun"
        );
    }

    #[test]
    fn a_stop_runs_when_due_unless_a_later_rumble_of_its_pad_replaced_it() {
        let (stopped, stops_run) = mpsc::channel();
        let mut stops = Stops::default();
        let (first, second, other) = (stopped.clone(), stopped.clone(), stopped);
        assert!(stops.start(
            1,
            Duration::from_secs(600),
            || true,
            move || first.send("first").unwrap()
        ));
        assert!(stops.start(
            2,
            Duration::from_secs(600),
            || true,
            move || other.send("other pad").unwrap()
        ));
        assert!(stops.start(
            1,
            Duration::ZERO,
            || true,
            move || second.send("second").unwrap()
        ));
        assert_eq!(
            stops_run.recv_timeout(Duration::from_secs(10)),
            Ok("second")
        );
        assert!(!stops.start(
            1,
            Duration::ZERO,
            || false,
            || unreachable!("a rumble that did not start has no stop")
        ));
        drop(stops);
        assert_eq!(
            stops_run.recv(),
            Err(mpsc::RecvError),
            "neither the replaced stop nor the other pad's ran"
        );
    }

    #[test]
    fn a_rumble_that_fails_to_start_leaves_the_running_one_s_stop() {
        let (stopped, stops_run) = mpsc::channel();
        let mut stops = Stops::default();
        assert!(stops.start(
            1,
            Duration::from_millis(200),
            || true,
            move || stopped.send("running rumble stopped").unwrap()
        ));
        assert!(!stops.start(
            1,
            Duration::ZERO,
            || false,
            || unreachable!("a rumble that did not start has no stop")
        ));
        assert_eq!(
            stops_run.recv_timeout(Duration::from_secs(10)),
            Ok("running rumble stopped"),
            "its motors still stop on time"
        );
    }
}
