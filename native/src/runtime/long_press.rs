//! Input deadlines: the frame held for a click's patch, and the long-press clock that turns a
//! press held still into `Tree::fire_long_press`.
use super::*;

/// How long a press is held still before `longPress` (Android's default long-press timeout).
const LONG_PRESS: Duration = Duration::from_millis(500);

/// The system's drag distance: the larger side of its drag rectangle (SM_CXDRAG/SM_CYDRAG),
/// taken as 96-DPI px, i.e. logical px, so the default 4 stays 4 logical px at every scale.
#[cfg(windows)]
pub(super) fn system_drag_threshold() -> f64 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};
    let (x, y) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
    f64::from(x.max(y))
}

impl App {
    /// Starts the long-press clock on a press the tree may long-press (`pressed`), and stops it
    /// once the tree no longer waits for one (a release, a press that travelled).
    /// Automation presses call it too, so they time long presses like real ones.
    pub(super) fn sync_long_press(&mut self, pressed: bool) {
        if !self.tree.long_press_pending() {
            self.long_press_at = None;
        } else if pressed {
            self.long_press_at = Some(Instant::now() + LONG_PRESS);
        }
    }
    /// `Tree::pointer_move`; a press that travels stops waiting for a long press.
    pub(super) fn tree_pointer_move(&mut self, x: f64, y: f64) -> Vec<Event> {
        let mut events = self.tree.pointer_move(x, y);
        self.sync_long_press(false);
        // Over a `<scene>`: its entities' hover, or the orbit drag's turn.
        let (scene_events, moved) = self.scenes.pointer_moved(&self.tree);
        events.extend(scene_events.into_iter().map(Event::from));
        if moved {
            self.scene_input_frame();
        }
        events
    }
    /// `Tree::pointer_down`, starting the long-press clock when the press can become one.
    pub(super) fn tree_pointer_down(&mut self) -> Vec<Event> {
        let events = self.tree.pointer_down();
        self.sync_long_press(true);
        self.scenes
            .pressed(&self.tree, crate::scene3d::Button::Left);
        events
    }
    /// `Tree::pointer_up`; the release stops the long-press clock.
    pub(super) fn tree_pointer_up(&mut self) -> Vec<Event> {
        let mut events = self.tree.pointer_up();
        self.sync_long_press(false);
        let (scene_events, moved) = self
            .scenes
            .released(&self.tree, crate::scene3d::Button::Left);
        events.extend(scene_events.into_iter().map(Event::from));
        if moved {
            self.scene_input_frame();
        }
        events
    }
    /// A left-button press from the OS: held until its release reaches the window or it is lost
    /// (`end_lost_press`). It drags past the system's threshold.
    pub(super) fn begin_os_press(&mut self) {
        self.pointer_held = true;
        #[cfg(windows)]
        {
            if let Some(window) = &self.window {
                // A capture lost before this press (another button's) is not this press's.
                activation::take_capture_lost(window);
            }
            self.tree.set_drag_threshold(system_drag_threshold());
        }
    }
    /// Ends the held press when another window took the mouse capture (`activation`); true then.
    pub(super) fn end_press_if_capture_lost(&mut self) -> bool {
        let lost = self.pointer_held
            && self
                .window
                .as_deref()
                .is_some_and(activation::take_capture_lost);
        if lost {
            self.end_lost_press();
        }
        lost
    }
    /// The held press ended without its release reaching the window: `Tree::cancel_press`.
    pub(super) fn end_lost_press(&mut self) {
        self.pointer_held = false;
        let events = self.tree.cancel_press();
        self.sync_long_press(false);
        self.emit(events);
    }
    /// The next input deadline: the click/key hold (while ahead), the long-press clock, the
    /// end of a tap's pressed look, a wheel turn's wait for the app or a still finger's long
    /// press.
    pub(super) fn input_deadline(&self, now: Instant) -> Option<Instant> {
        #[cfg(any(target_os = "android", target_os = "windows"))]
        let finger = crate::touch::long_press_at();
        #[cfg(not(any(target_os = "android", target_os = "windows")))]
        let finger = None;
        self.input_hold
            .filter(|deadline| *deadline > now)
            .into_iter()
            .chain(self.long_press_at)
            .chain(self.active_linger_at)
            .chain(self.tree.wheel_deadline())
            .chain(finger)
            .min()
    }
    /// Expired input deadlines: an elapsed hold redraws; a press held long enough long-presses;
    /// a tapped node stops looking pressed; wheel turns the app did not answer in time scroll.
    pub(super) fn tick_input_deadlines(&mut self, now: Instant) {
        let expired = self.tree.expire_wheels(now);
        if let Some(events) = self.scroll_wheels(expired) {
            self.emit(events);
            self.sync_accessibility();
            self.redraw();
        }
        if self.input_hold.is_some_and(|until| until <= now) {
            self.input_hold = None;
            self.redraw();
        }
        if self.active_linger_at.is_some_and(|at| at <= now) {
            self.active_linger_at = None;
            self.tree.linger_active(None);
            self.redraw();
        }
        if self.long_press_at.is_some_and(|at| at <= now) {
            self.long_press_at = None;
            let events = self.tree.fire_long_press();
            if !events.is_empty() {
                self.emit(events);
                self.redraw();
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    /// The larger side of the drag rectangle, unscaled: the default 4 stays 4 logical px.
    #[test]
    fn the_drag_threshold_is_the_larger_side_of_the_system_drag_rectangle() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};
        let (x, y) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        assert_eq!(super::system_drag_threshold(), f64::from(x.max(y)));
    }
}
