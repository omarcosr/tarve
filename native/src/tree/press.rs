//! Element pointer events: a press, its release or its loss (`pointerDown`, `pointerUp`,
//! `pointerCancel`), a double click (`doubleClick`) and a wheel turn (`wheel`), for every node
//! under the pointer whose `pointerHandlers` ask for them, innermost first, as `pointerMove`
//! reaches them; and click counting at the system's double-click time and distance, which
//! `clickCount`, `doubleClick`, a click's details and multi-click text selection share.
use super::*;
use crate::event::Keys;
use crate::protocol::pointer_handlers;
use std::time::{Duration, Instant};

/// What the pointer is (DOM `pointerType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerKind {
    #[default]
    Mouse,
    Touch,
    Pen,
}

impl PointerKind {
    const fn name(self) -> &'static str {
        match self {
            Self::Mouse => "mouse",
            Self::Touch => "touch",
            Self::Pen => "pen",
        }
    }
}

/// What the host knows of the pointer besides where it is: its kind, how hard it presses
/// (0–1) and a pen's tilt (degrees, -90–90) and twist (degrees, 0–359).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerDevice {
    pub kind: PointerKind,
    pub pressure: f64,
    pub tilt_x: f64,
    pub tilt_y: f64,
    pub twist: f64,
}

impl PointerDevice {
    /// A mouse: DOM gives a pressed button without pressure sensing 0.5.
    pub const MOUSE: Self = Self {
        kind: PointerKind::Mouse,
        pressure: 0.5,
        tilt_x: 0.0,
        tilt_y: 0.0,
        twist: 0.0,
    };

    /// A pointer of DOM `pointerType` `name` (a script's input): a mouse unless `touch` or `pen`.
    pub fn of_type(name: Option<&str>) -> Self {
        let kind = match name {
            Some("touch") => PointerKind::Touch,
            Some("pen") => PointerKind::Pen,
            _ => PointerKind::Mouse,
        };
        Self {
            kind,
            ..Self::MOUSE
        }
    }
}

impl Default for PointerDevice {
    fn default() -> Self {
        Self::MOUSE
    }
}

/// How far apart in time (ms) and space presses still count as one run of clicks: a mouse's
/// or a pen's inside the rectangle (`width` × `height`, logical px) centred on the last press,
/// a finger's within `touch_slop` (logical px, any direction) of the last tap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoubleClick {
    pub time_ms: f64,
    pub width: f64,
    pub height: f64,
    pub touch_slop: f64,
}

/// How far a finger's second tap may land from its first: Android's double-tap slop
/// (ViewConfiguration's DOUBLE_TAP_SLOP, 100 dp), which the touch gestures follow elsewhere too.
pub const DOUBLE_TAP_SLOP: f64 = 100.0;

impl Default for DoubleClick {
    /// Windows' defaults, where the system has no setting to read.
    fn default() -> Self {
        Self {
            time_ms: 500.0,
            width: 4.0,
            height: 4.0,
            touch_slop: DOUBLE_TAP_SLOP,
        }
    }
}

/// The last press: when (on which clock), where, of which button, on which node.
#[derive(Debug)]
struct LastPress {
    time: f64,
    host_clock: bool,
    at: (f64, f64),
    button: i64,
    target: Option<String>,
}

/// How a wheel turn scrolls: a mouse wheel's notch (eased), a touchpad's pixels (`ended`: the
/// gesture lifted), or a plain delta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WheelKind {
    Notch,
    Pixels { ended: bool },
    Plain,
}

/// How long a wheel turn waits for the app's answers before it scrolls as if no handler took
/// it: Chromium's timeout for unanswered touch events on desktop pages, after which they go on
/// as not prevented.
pub const WHEEL_ANSWER_TIMEOUT: Duration = Duration::from_millis(200);

/// A wheel turn as it arrived: how it scrolls, its delta, whether it began a touchpad gesture,
/// when it came (None where the host has no clock: it waits for its answers alone) and, once
/// the queue lets it go, whether a handler took it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelTurn {
    pub kind: WheelKind,
    pub delta: (f64, f64),
    pub begins: bool,
    pub at: Option<Instant>,
    pub consumed: bool,
}

impl WheelTurn {
    pub fn new(kind: WheelKind, delta: (f64, f64), at: Option<Instant>) -> Self {
        Self {
            kind,
            delta,
            begins: false,
            at,
            consumed: false,
        }
    }

    /// A scripted touchpad scroll (`scroll` input): pixels, `phase` `start` beginning the
    /// gesture and `end` lifting it.
    pub fn touchpad(delta: (f64, f64), phase: Option<&str>, at: Option<Instant>) -> Self {
        let mut turn = Self::new(
            WheelKind::Pixels {
                ended: phase == Some("end"),
            },
            delta,
            at,
        );
        turn.begins = phase == Some("start");
        turn
    }
}

/// A wheel turn in the queue: one over nodes with `onWheel` waits for their answers, and any
/// turn behind it waits with it.
#[derive(Debug)]
struct HeldWheel {
    seq: u64,
    /// Answers still due: one per `wheel` event sent.
    waiting: usize,
    turn: WheelTurn,
}

/// What a double or triple click selected in a text (`multi_click`): a drag extends it by
/// whole words or paragraphs.
#[derive(Clone, Debug)]
pub(super) struct SelectUnit {
    pub(super) paragraph: bool,
    pub(super) id: String,
    pub(super) start: usize,
    pub(super) end: usize,
}

#[derive(Default)]
pub(crate) struct PressState {
    device: PointerDevice,
    keys: Keys,
    double_click: DoubleClick,
    /// When the input handled next happened, on the host's clock (`set_input_time`).
    input_time: Option<f64>,
    /// The next press's count, as a script set it (`script_click_count`).
    scripted_count: Option<u32>,
    /// The last press and the presses in a row so far.
    last: Option<LastPress>,
    count: u32,
    /// The nodes the press in progress sent `pointerDown`, and its button: a lost press
    /// sends them `pointerCancel`.
    downs: Vec<String>,
    down_button: i64,
    /// The `doubleClick` nodes under the press in progress.
    double_clicks: Vec<String>,
    wheels: VecDeque<HeldWheel>,
    wheel_seq: u64,
    pub(super) unit: Option<SelectUnit>,
    /// The press in progress is a finger's long press (`touch_long_press`).
    pub(super) long_touch: bool,
}

impl Tree {
    /// The pointer's kind, pressure and tilt for the presses that follow.
    pub fn set_pointer_device(&mut self, device: PointerDevice) {
        self.press.device = device;
    }

    /// The pointer pressing and moving now is a finger.
    pub(super) fn pointer_is_touch(&self) -> bool {
        self.press.device.kind == PointerKind::Touch
    }

    /// The modifier keys held, which the element pointer events carry.
    pub fn set_modifiers(&mut self, keys: Keys) {
        self.press.keys = keys;
    }

    /// The system's double-click time and distance (`runtime::pointer::system_double_click`).
    pub fn set_double_click(&mut self, double_click: DoubleClick) {
        self.press.double_click = double_click;
    }

    /// When the input handled next happened (ms), on the host's own clock, which a press
    /// counts by; None: on the motion clock (`advance_motion`, a test's clock).
    pub fn set_input_time(&mut self, ms: Option<f64>) {
        self.press.input_time = ms;
    }

    /// The next press is the `count`th of its run (1 starts one), as a script says: its clicks
    /// are single or double whatever came before.
    pub fn script_click_count(&mut self, count: u32) {
        self.press.scripted_count = Some(count.max(1));
    }

    /// Presses in a row up to the last one: 2 for a double click.
    pub fn click_count(&self) -> u32 {
        self.press.count
    }

    /// When the input handled now happened (ms), and whether on the host's clock (else on the
    /// motion clock): two times compare only on the same one.
    pub(super) fn input_clock(&self) -> (f64, bool) {
        match self.press.input_time {
            Some(time) => (time, true),
            None => (self.motion_time_ms, false),
        }
    }

    /// Counts a press of `button` on `target` (the node under the pointer) now: one more of a
    /// run when it comes within the double-click time of the last press, on the same clock, of
    /// the same button, on the same node, inside the double-click rectangle centred on it (a
    /// finger's within the double-tap slop); else the first. A scripted count wins.
    fn count_press(&mut self, button: i64, target: Option<String>) {
        let (time, host_clock) = self.input_clock();
        let at = self.mouse;
        let limit = self.press.double_click;
        let touch = self.press.device.kind == PointerKind::Touch;
        let again = |last: &LastPress| {
            let (dx, dy) = (at.0 - last.at.0, at.1 - last.at.1);
            last.button == button
                && last.host_clock == host_clock
                && last.target == target
                && (0.0..=limit.time_ms).contains(&(time - last.time))
                && if touch {
                    dx.hypot(dy) < limit.touch_slop
                } else {
                    dx.abs() * 2.0 <= limit.width && dy.abs() * 2.0 <= limit.height
                }
        };
        self.press.count = match self.press.scripted_count.take() {
            Some(count) => count,
            None if self.press.last.as_ref().is_some_and(again) => self.press.count + 1,
            None => 1,
        };
        self.press.last = Some(LastPress {
            time,
            host_clock,
            at,
            button,
            target,
        });
    }

    /// The pointer in `id`'s box (as DOM `offsetX`/`offsetY`), to a tenth of a px.
    pub(super) fn pointer_in(&self, id: &str) -> (f64, f64) {
        let entry = &self.entries[id];
        let offset = self.ancestor_scroll_offset(id);
        (
            ((self.mouse.0 - (entry.rect.x0 - offset.x)) * 10.0).round() / 10.0,
            ((self.mouse.1 - (entry.rect.y0 - offset.y)) * 10.0).round() / 10.0,
        )
    }

    /// The nodes of `path` (the hover path) with handler `bit` that take input (none disabled
    /// or inert, nor held by such a node, as for a click), innermost first; the node holding
    /// pointer capture alone, while one does.
    pub(super) fn handler_targets(&self, path: &[String], bit: u8) -> Vec<String> {
        let takes = |id: &String| {
            self.entries
                .get(id)
                .is_some_and(|entry| entry.node.pointer_handlers & bit != 0)
                && !self.blocked(id)
        };
        match &self.pointer_capture {
            Some(id) if takes(id) => vec![id.clone()],
            Some(_) => Vec::new(),
            None => path.iter().rev().filter(|id| takes(id)).cloned().collect(),
        }
    }

    /// An element pointer event for `id` at the pointer, placed in `at` (`id`, or the text
    /// holding a clicked run).
    fn pointer_event(
        &self,
        kind: &str,
        id: &str,
        at: &str,
        button: i64,
        pressure: f64,
        clicks: u32,
    ) -> Value {
        let (x, y) = self.pointer_in(at);
        let device = &self.press.device;
        let keys = &self.press.keys;
        json!({
            "type": kind, "id": id, "x": x, "y": y,
            "windowX": (self.mouse.0 * 10.0).round() / 10.0,
            "windowY": (self.mouse.1 * 10.0).round() / 10.0,
            "button": button, "clickCount": clicks, "pointerType": device.kind.name(),
            "pressure": pressure, "tiltX": device.tilt_x, "tiltY": device.tilt_y, "twist": device.twist,
            "ctrlKey": keys.ctrl, "altKey": keys.alt, "shiftKey": keys.shift, "metaKey": keys.meta
        })
    }

    /// The `click` of `id` (a button, a pressable, a text's run placed in `at`) with the
    /// press's details.
    pub(super) fn click_event(&self, id: &str, at: &str) -> Event {
        Event::Json(self.pointer_event("click", id, at, 0, 0.0, self.press.count))
    }

    /// A press of `button` on `target` (the node under the pointer) begins: counted, and
    /// `pointerDown` for the nodes under the pointer that take it. The `doubleClick` nodes
    /// under a primary press are kept for its release.
    pub(super) fn report_press_down(&mut self, button: i64, target: Option<String>) -> Vec<Event> {
        self.count_press(button, target);
        self.press.downs.clear();
        self.press.double_clicks.clear();
        let index = &self.index;
        if index.press_reporters.is_empty() && index.double_clickers.is_empty() {
            return vec![];
        }
        let path = self.hover_path();
        if button == 0 && !self.index.double_clickers.is_empty() {
            self.press.double_clicks = self.handler_targets(&path, pointer_handlers::DOUBLE_CLICK);
        }
        if self.index.press_reporters.is_empty() {
            return vec![];
        }
        let downs = self.handler_targets(&path, pointer_handlers::PRESS);
        let pressure = self.press.device.pressure;
        let events = downs
            .iter()
            .map(|id| {
                Event::Json(self.pointer_event(
                    "pointerDown",
                    id,
                    id,
                    button,
                    pressure,
                    self.press.count,
                ))
            })
            .collect();
        self.press.downs = downs;
        self.press.down_button = button;
        events
    }

    /// `button` released: `pointerUp` for the nodes under the pointer that take it.
    pub(super) fn report_press_up(&mut self, button: i64) -> Vec<Event> {
        self.press.downs.clear();
        if self.index.press_reporters.is_empty() {
            return vec![];
        }
        let path = self.hover_path();
        self.handler_targets(&path, pointer_handlers::PRESS)
            .iter()
            .map(|id| {
                Event::Json(self.pointer_event("pointerUp", id, id, button, 0.0, self.press.count))
            })
            .collect()
    }

    /// The press ended without its release (`cancel_press`): `pointerCancel` for the nodes
    /// it sent `pointerDown`.
    pub(super) fn report_press_cancel(&mut self) -> Vec<Event> {
        self.press.double_clicks.clear();
        self.press.unit = None;
        let downs = std::mem::take(&mut self.press.downs);
        let button = self.press.down_button;
        downs
            .iter()
            .filter(|id| self.entries.contains_key(id.as_str()))
            .map(|id| {
                Event::Json(self.pointer_event(
                    "pointerCancel",
                    id,
                    id,
                    button,
                    0.0,
                    self.press.count,
                ))
            })
            .collect()
    }

    /// A primary release that ended a second press in a row and `clicked` (no drop, no long
    /// press): `doubleClick` for the nodes the press took that are still under the pointer and
    /// still take input (DOM `dblclick`).
    pub(super) fn report_double_click(&mut self, clicked: bool) -> Vec<Event> {
        let targets = std::mem::take(&mut self.press.double_clicks);
        if !clicked || targets.is_empty() || self.press.count != 2 {
            return vec![];
        }
        let path = self.hover_path();
        targets
            .iter()
            .filter(|id| path.contains(id) && !self.blocked(id))
            .map(|id| Event::Json(self.pointer_event("doubleClick", id, id, 0, 0.0, 2)))
            .collect()
    }

    /// A button other than the primary one pressed or released over the window.
    pub fn pointer_button(&mut self, button: i64, pressed: bool) -> Vec<Event> {
        let menu_took = if pressed {
            self.popup_menu_press(button) || self.edit_menu_press(button)
        } else {
            self.popup_menu_release(button) || self.edit_menu_release(button)
        };
        if menu_took {
            return vec![];
        }
        self.pointer_dismisses_touch_select();
        if pressed {
            let target = self.hit_root(false);
            self.report_press_down(button, target)
        } else {
            self.report_press_up(button)
        }
    }

    /// A wheel turn arrived: `wheel` events for the `onWheel` nodes under the pointer when
    /// `ask` (a finger's scroll is no wheel, as in the DOM), and the turns that may scroll now,
    /// in arrival order. A turn over such nodes waits for their answers (`answer_wheel`) or
    /// for WHEEL_ANSWER_TIMEOUT (`expire_wheels`); a turn behind a waiting one waits too, so
    /// turns, and the gestures they begin and end, apply in the order they came.
    pub fn wheel_turn(&mut self, turn: WheelTurn, ask: bool) -> (Vec<Event>, Vec<WheelTurn>) {
        // An open drawn menu holds the page still, as a system menu does; a popup menu taller
        // than the window scrolls instead.
        if self.popup_menu_wheel(turn.delta.1) || self.edit_menu_open() {
            return (vec![], vec![]);
        }
        let targets = if ask && !self.index.wheel_reporters.is_empty() {
            let path = self.hover_path();
            self.handler_targets(&path, pointer_handlers::WHEEL)
        } else {
            Vec::new()
        };
        if targets.is_empty() {
            if self.press.wheels.is_empty() {
                return (vec![], vec![turn]);
            }
            self.press.wheels.push_back(HeldWheel {
                seq: 0,
                waiting: 0,
                turn,
            });
            return (vec![], vec![]);
        }
        self.press.wheel_seq += 1;
        let seq = self.press.wheel_seq;
        let events = targets
            .iter()
            .map(|id| {
                let mut event = self.pointer_event("wheel", id, id, 0, 0.0, 0);
                let fields = event.as_object_mut().expect("an event is an object");
                fields.insert("deltaX".into(), turn.delta.0.into());
                fields.insert("deltaY".into(), turn.delta.1.into());
                fields.insert("seq".into(), seq.into());
                Event::Json(event)
            })
            .collect();
        self.press.wheels.push_back(HeldWheel {
            seq,
            waiting: targets.len(),
            turn,
        });
        (events, vec![])
    }

    /// A wheel turn of the browser build: a plain delta, queued as `wheel_turn` with no clock
    /// (it waits for its answers alone); the events of the turns it let scroll.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn scripted_wheel(&mut self, delta_x: f64, delta_y: f64) -> Vec<Event> {
        self.scripted_turn(WheelTurn::new(WheelKind::Plain, (delta_x, delta_y), None))
    }

    /// A scripted turn of any kind (a touchpad's pixels: `scroll` input), queued as `wheel_turn`
    /// with no clock; the events of the turns it let scroll.
    #[cfg(any(test, target_arch = "wasm32"))]
    pub fn scripted_turn(&mut self, turn: WheelTurn) -> Vec<Event> {
        let (mut events, ready) = self.wheel_turn(turn, true);
        for turn in ready {
            events.extend(self.scroll_turn(turn));
        }
        events
    }

    /// The app answered one `wheel` event of turn `seq` (a turn already let go by the timeout
    /// ignores it): the turns that may scroll now, in arrival order.
    pub fn answer_wheel(&mut self, seq: u64, consumed: bool) -> Vec<WheelTurn> {
        if let Some(wheel) = self
            .press
            .wheels
            .iter_mut()
            .find(|wheel| wheel.seq == seq && wheel.waiting > 0)
        {
            wheel.turn.consumed |= consumed;
            wheel.waiting -= 1;
        }
        self.release_wheels()
    }

    /// When the first turn still waiting for answers stops waiting (`expire_wheels`).
    pub fn wheel_deadline(&self) -> Option<Instant> {
        self.press
            .wheels
            .front()
            .and_then(|wheel| wheel.turn.at)
            .map(|at| at + WHEEL_ANSWER_TIMEOUT)
    }

    /// Turns that waited WHEEL_ANSWER_TIMEOUT stop waiting, as if every handler left them (one
    /// that answered consumed stays consumed): the turns that may scroll now, in order.
    pub fn expire_wheels(&mut self, now: Instant) -> Vec<WheelTurn> {
        for wheel in &mut self.press.wheels {
            if wheel
                .turn
                .at
                .is_some_and(|at| at + WHEEL_ANSWER_TIMEOUT <= now)
            {
                wheel.waiting = 0;
            }
        }
        self.release_wheels()
    }

    fn release_wheels(&mut self) -> Vec<WheelTurn> {
        let mut ready = Vec::new();
        while let Some(wheel) = self.press.wheels.front()
            && wheel.waiting == 0
        {
            ready.extend(self.press.wheels.pop_front().map(|wheel| wheel.turn));
        }
        ready
    }

    /// Scrolls a turn the queue let go: it begins its gesture first; one a handler took scrolls
    /// nothing, though lifting the touchpad still ends its gesture. Notches scroll as
    /// `wheel_notches` (a window gathers them per frame instead).
    pub fn scroll_turn(&mut self, turn: WheelTurn) -> Vec<Event> {
        if turn.begins {
            self.begin_wheel_gesture();
        }
        let (dx, dy) = turn.delta;
        match turn.kind {
            WheelKind::Pixels { ended } if turn.consumed => {
                if ended {
                    self.end_wheel_gesture();
                }
                vec![]
            }
            _ if turn.consumed => vec![],
            WheelKind::Pixels { ended } => self.wheel_pixels(dx, dy, ended, turn.at),
            WheelKind::Plain => self.wheel_2d(dx, dy),
            WheelKind::Notch => self.wheel_notches(dx, dy),
        }
    }
}
