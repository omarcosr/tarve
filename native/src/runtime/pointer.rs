//! Pointer input the tree does not see as is: DOM-style `pointer` events, and two-finger
//! pinches from a trackpad (macOS) or a touch screen (`crate::touch`).
use super::*;
#[cfg(any(windows, target_os = "linux"))]
use crate::tree::DOUBLE_TAP_SLOP;
use crate::tree::DoubleClick;

/// The modifier keys pointer events carry.
pub(super) fn keys(modifiers: ModifiersState) -> Keys {
    Keys {
        ctrl: modifiers.control_key(),
        alt: modifiers.alt_key(),
        shift: modifiers.shift_key(),
        meta: modifiers.super_key(),
    }
}

/// A mouse button as DOM `button` numbers it.
pub(super) fn button_code(button: MouseButton) -> i64 {
    match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
        MouseButton::Back => 3,
        MouseButton::Forward => 4,
        MouseButton::Other(other) => 5 + i64::from(other),
    }
}

/// The system's double-click time and rectangle. Its size is taken as 96-DPI px, i.e. logical
/// px, as the drag threshold is (`system_drag_threshold`). Windows has no double-tap distance
/// of its own to read: a finger's is Android's.
#[cfg(windows)]
pub(super) fn system_double_click(_scale: f64) -> DoubleClick {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXDOUBLECLK, SM_CYDOUBLECLK,
    };
    let (time, width, height) = unsafe {
        (
            GetDoubleClickTime(),
            GetSystemMetrics(SM_CXDOUBLECLK),
            GetSystemMetrics(SM_CYDOUBLECLK),
        )
    };
    DoubleClick {
        time_ms: f64::from(time),
        width: f64::from(width),
        height: f64::from(height),
        touch_slop: DOUBLE_TAP_SLOP,
    }
}

/// GTK's double-click time and distance as the desktop's XSETTINGS manager serves them to X11
/// and XWayland clients (Net/DoubleClickTime, Net/DoubleClickDistance), else GTK's defaults.
/// Read once, off the event loop: presses before the answer count by the defaults.
#[cfg(target_os = "linux")]
pub(super) fn system_double_click(_scale: f64) -> DoubleClick {
    static SETTINGS: std::sync::OnceLock<DoubleClick> = std::sync::OnceLock::new();
    static READ: std::sync::Once = std::sync::Once::new();
    READ.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("tarve-xsettings".into())
            .spawn(|| {
                let (time, distance) = crate::x11_state::double_click_settings();
                let _ = SETTINGS.set(gtk_double_click(time, distance));
            });
    });
    SETTINGS
        .get()
        .copied()
        .unwrap_or_else(|| gtk_double_click(None, None))
}

/// GTK's settings (its defaults: 400 ms, 5 px): a press within `distance` px of the last
/// each way counts, a rectangle twice as wide and tall.
#[cfg(target_os = "linux")]
fn gtk_double_click(time: Option<i32>, distance: Option<i32>) -> DoubleClick {
    let distance = f64::from(distance.unwrap_or(5));
    DoubleClick {
        time_ms: f64::from(time.unwrap_or(400)),
        width: distance * 2.0,
        height: distance * 2.0,
        touch_slop: DOUBLE_TAP_SLOP,
    }
}

/// Android's double-tap timeout and slop (ViewConfiguration), the slop in logical px at
/// `scale`; a mouse's presses count by them too, as GestureDetector counts every pointer's.
/// Read once.
#[cfg(target_os = "android")]
pub(super) fn system_double_click(scale: f64) -> DoubleClick {
    static SETTINGS: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
    let Some((time, slop)) = *SETTINGS.get_or_init(crate::android::double_tap) else {
        return DoubleClick::default();
    };
    let slop = f64::from(slop) / scale;
    DoubleClick {
        time_ms: f64::from(time),
        width: slop * 2.0,
        height: slop * 2.0,
        touch_slop: slop,
    }
}

/// No double-click setting is read here yet (macOS): the defaults.
#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
pub(super) fn system_double_click(_scale: f64) -> DoubleClick {
    DoubleClick::default()
}

impl App {
    /// The turns the wheel queue let go, scrolled in order (`scroll_wheel`); None when none
    /// scrolled anything before the next frame.
    pub(super) fn scroll_wheels(&mut self, turns: Vec<WheelTurn>) -> Option<Vec<Event>> {
        let mut scrolled: Option<Vec<Event>> = None;
        for turn in turns {
            if let Some(events) = self.scroll_wheel(turn) {
                scrolled.get_or_insert_default().extend(events);
            }
        }
        scrolled
    }

    /// A wheel turn the queue let go (`Tree::wheel_turn`): over an orbiting `<scene>` it moves
    /// the camera and scrolls nothing; notches gather until the next frame (`flush_wheel`);
    /// pixels and plain deltas scroll now, after the notches gathered before them, giving
    /// their events. None when nothing more is to be done before the frame.
    fn scroll_wheel(&mut self, turn: WheelTurn) -> Option<Vec<Event>> {
        if !turn.consumed && self.scenes.wheel(&self.tree, turn.delta.1) {
            if turn.begins {
                self.tree.begin_wheel_gesture();
            }
            self.scene_input_frame();
            return None;
        }
        if turn.kind == WheelKind::Notch && !turn.consumed {
            // Applied once before the next frame or other input (`flush_wheel`).
            let (x, y) = self.pending_wheel.unwrap_or_default();
            self.pending_wheel = Some((x + turn.delta.0, y + turn.delta.1));
            // As `redraw`: a frame held for the app's answer waits (`about_to_wait`
            // applies the notches meanwhile, and the hold's end draws them).
            if !frame_held(self.input_hold, Instant::now())
                && let Some(window) = &self.window
            {
                request_frame(window);
            }
            return None;
        }
        self.flush_wheel();
        Some(self.tree.scroll_turn(turn))
    }
    /// A DOM-style `pointer` event at the pointer, on the deepest node under it.
    pub(super) fn dom_pointer_event(&self, phase: &'static str, extra: PointerExtra) -> Event {
        Frequent::Pointer {
            phase,
            // A node holding pointer capture gets the presses too, as in the DOM.
            id: self
                .tree
                .pointer_capture()
                .map(str::to_string)
                .or_else(|| self.tree.hover_path().last().cloned()),
            x: self.tree.mouse.0,
            y: self.tree.mouse.1,
            keys: keys(self.modifiers),
            extra,
        }
        .into()
    }
    /// A pinch step as `pinch` events for the pinchable node under the pointer.
    pub(super) fn pinch(&mut self, phase: winit::event::TouchPhase, delta: f64) -> Vec<Event> {
        let phase = match phase {
            winit::event::TouchPhase::Started => "start",
            winit::event::TouchPhase::Moved => "move",
            winit::event::TouchPhase::Ended => "end",
            winit::event::TouchPhase::Cancelled => "cancel",
        };
        self.tree.pinch(phase, delta)
    }
}
