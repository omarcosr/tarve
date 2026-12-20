//! Touch as the pointer (an Android screen, a Windows touch screen or pen): a tap clicks, a
//! swipe scrolls and flings, a long press presses (`crate::touch`).
use super::*;
use crate::tree::{PointerDevice, PointerKind};

/// What a touch is (a finger, or a pen on Windows with its pressure, tilt and twist) and how
/// hard it presses, where the platform says.
fn touch_device(touch: &winit::event::Touch) -> PointerDevice {
    #[cfg(windows)]
    if let Some(pen) = pen_device(touch.id) {
        return pen;
    }
    PointerDevice {
        kind: PointerKind::Touch,
        pressure: touch.force.map_or(0.5, |force| force.normalized()),
        tilt_x: 0.0,
        tilt_y: 0.0,
        twist: 0.0,
    }
}

/// A Windows pen's state while its pointer message is handled (winit's touch `id` is the
/// pointer id); None for anything else.
#[cfg(windows)]
fn pen_device(id: u64) -> Option<PointerDevice> {
    use windows_sys::Win32::UI::Input::Pointer::{
        GetPointerPenInfo, GetPointerType, POINTER_PEN_INFO,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PEN_MASK_PRESSURE, PEN_MASK_ROTATION, PEN_MASK_TILT_X, PEN_MASK_TILT_Y, PT_PEN,
    };
    let id = u32::try_from(id).ok()?;
    let mut kind = 0;
    // SAFETY: an out pointer to a live local; a stale id only fails the call.
    if unsafe { GetPointerType(id, &mut kind) } == 0 || kind != PT_PEN {
        return None;
    }
    // SAFETY: plain data the call fills.
    let mut info: POINTER_PEN_INFO = unsafe { std::mem::zeroed() };
    if unsafe { GetPointerPenInfo(id, &mut info) } == 0 {
        return None;
    }
    let read = |mask, value: f64, absent: f64| {
        if info.penMask & mask != 0 {
            value
        } else {
            absent
        }
    };
    Some(PointerDevice {
        kind: PointerKind::Pen,
        pressure: read(PEN_MASK_PRESSURE, f64::from(info.pressure) / 1024.0, 0.5),
        tilt_x: read(PEN_MASK_TILT_X, f64::from(info.tiltX), 0.0),
        tilt_y: read(PEN_MASK_TILT_Y, f64::from(info.tiltY), 0.0),
        twist: read(PEN_MASK_ROTATION, f64::from(info.rotation), 0.0),
    })
}

/// How far (dp) beside a control a finger still presses it: half of Material's 48 dp target
/// around a 24 dp icon.
const TOUCH_REACH: f64 = 12.0;
/// How long a tap shows its control pressed (ViewConfiguration's pressed state duration): a
/// tap's press and release come together, and no frame would show the press between them.
const PRESSED_STATE: Duration = Duration::from_millis(64);

impl App {
    /// Notes when a finger's press reaches the tree; for its release, the `:active` node to keep
    /// showing pressed when the press was too short to see.
    fn track_touch_press(&mut self, event: &WindowEvent) -> Option<String> {
        let WindowEvent::MouseInput { state, .. } = event else {
            return None;
        };
        if *state == ElementState::Pressed {
            self.touch_pressed_at = Some(Instant::now());
            return None;
        }
        self.touch_pressed_at
            .take()
            .filter(|at| at.elapsed() < PRESSED_STATE)
            .and_then(|_| self.tree.active_id())
    }

    /// The tapped node stays `:active` until PRESSED_STATE has passed (`tick_input_deadlines`);
    /// its click went out already.
    fn linger_touch_active(&mut self, id: String) {
        self.tree.linger_active(Some(id));
        self.active_linger_at = Some(Instant::now() + PRESSED_STATE);
        self.redraw();
    }

    /// The event to handle, or None when it was a touch, handled here as the pointer.
    pub(super) fn touch_input(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) -> Option<WindowEvent> {
        // A fling moves one step a frame, just before the frame is drawn.
        if matches!(event, WindowEvent::RedrawRequested) && crate::touch::flinging() {
            if self.tree.take_fling_taken() {
                // A `scrollTo` moved what it scrolls: it stays where the program put it.
                crate::touch::stop_fling();
                self.tree.touch_scroll_ended();
            } else {
                self.tree.set_momentum(true);
                self.touch_dispatch = true;
                for step in crate::touch::fling_step() {
                    self.place_scroll_pointer(&step);
                    self.window_event(event_loop, window_id, step);
                }
                self.touch_dispatch = false;
                self.tree.set_momentum(false);
                if self.tree.take_momentum_hit_end() {
                    crate::touch::stop_fling();
                    self.tree.touch_scroll_ended();
                }
                if let Some(window) = &self.window {
                    request_frame(window);
                }
            }
        }
        if let WindowEvent::Touch(touch) = &event {
            let scale = self
                .window
                .as_ref()
                .map_or(1.0, |window| window.scale_factor())
                * self.os.zoom;
            let touch = &self.reach_touch_target(*touch, scale);
            if let Some(drag) = &mut self.touch_window_drag {
                drag.2 = false;
            }
            if matches!(
                touch.phase,
                winit::event::TouchPhase::Started | winit::event::TouchPhase::Moved
            ) {
                self.touch_device = touch_device(touch);
            }
            self.tree.set_pointer_device(self.touch_device);
            let synthesized = crate::touch::translate(touch, scale, |at| {
                self.tree.place_pointer(at.x / scale, at.y / scale);
                self.tree.drag_axes_at_pointer()
            });
            // The system took the touch (a gesture of its own, the window lost it): its press
            // is cancelled, as DOM `pointercancel`, and clicks nothing.
            if touch.phase == winit::event::TouchPhase::Cancelled && self.pointer_held {
                self.touch_window_drag = None;
                self.end_lost_press();
            }
            self.dispatch_touch(event_loop, window_id, synthesized);
            return None;
        }
        Some(event)
    }

    /// Handles the mouse events a finger stands for as its own; a long press's tells the tree
    /// (`Tree::touch_long_press`), and one that pressed text plays the long-press haptic.
    fn dispatch_touch(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        synthesized: Vec<WindowEvent>,
    ) {
        self.tree.set_pointer_device(self.touch_device);
        if crate::touch::take_long_press() {
            self.tree.touch_long_press();
        }
        self.touch_dispatch = true;
        for event in synthesized {
            self.place_scroll_pointer(&event);
            let released = self.track_touch_press(&event);
            self.window_event(event_loop, window_id, event);
            if let Some(active) = released {
                self.linger_touch_active(active);
            }
        }
        self.touch_dispatch = false;
        self.tree.set_pointer_device(PointerDevice::MOUSE);
        if self.tree.take_touch_haptic() {
            #[cfg(target_os = "android")]
            crate::android::long_press_haptic();
        }
    }

    /// A finger held still for a long press presses now, though it sent no move since
    /// (`crate::touch::long_press_due`).
    pub(super) fn touch_long_press_due(&mut self, event_loop: &ActiveEventLoop, now: Instant) {
        let pressed = crate::touch::long_press_due(now);
        if pressed.is_empty() {
            return;
        }
        let Some(window_id) = self.window.as_ref().map(|window| window.id()) else {
            return;
        };
        self.dispatch_touch(event_loop, window_id, pressed);
    }

    /// A finger pressed a TitleBar: it moves the window itself, as winit's drag follows the
    /// mouse (`move_window_by_touch`). The finger's screen point and the window's position.
    pub(super) fn begin_touch_window_drag(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let (Ok(mut outer), Ok(inner)) = (window.outer_position(), window.inner_position()) else {
            return;
        };
        let scale = window.scale_factor() * self.os.zoom;
        let (x, y) = self.tree.mouse;
        let finger = winit::dpi::PhysicalPosition::new(
            f64::from(inner.x) + x * scale,
            f64::from(inner.y) + y * scale,
        );
        // As the system's move loop: a maximized window restores, the finger at the same share
        // of its width and the same depth in its TitleBar. The moves left in this touch's batch
        // are in the maximized window's pixels: the window waits for the next touch.
        let restored = window.is_maximized();
        if restored {
            let share = (finger.x - f64::from(outer.x)) / f64::from(window.outer_size().width);
            let depth = finger.y - f64::from(outer.y);
            window.set_maximized(false);
            let width = f64::from(window.outer_size().width);
            outer = winit::dpi::PhysicalPosition::new(
                (finger.x - share * width).round() as i32,
                (finger.y - depth).round() as i32,
            );
            window.set_outer_position(outer);
        }
        self.touch_window_drag = Some((outer, finger, restored));
    }

    /// The window follows the finger that pressed its TitleBar, in screen pixels: moving it
    /// does not move the finger's point.
    pub(super) fn move_window_by_touch(&self, position: winit::dpi::PhysicalPosition<f64>) {
        let (Some((origin, start, false)), Some(window)) = (self.touch_window_drag, &self.window)
        else {
            return;
        };
        let Ok(inner) = window.inner_position() else {
            return;
        };
        window.set_outer_position(winit::dpi::PhysicalPosition::new(
            origin.x + (f64::from(inner.x) + position.x - start.x).round() as i32,
            origin.y + (f64::from(inner.y) + position.y - start.y).round() as i32,
        ));
    }

    /// A finger that lands beside every control but within TOUCH_REACH of one presses that
    /// control, for the whole touch: small icons answer as 48 dp targets.
    fn reach_touch_target(
        &mut self,
        mut touch: winit::event::Touch,
        scale: f64,
    ) -> winit::event::Touch {
        static SHIFT: std::sync::Mutex<(f64, f64)> = std::sync::Mutex::new((0.0, 0.0));
        let mut shift = SHIFT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if touch.phase == winit::event::TouchPhase::Started {
            let (x, y) = (touch.location.x / scale, touch.location.y / scale);
            let target = self.tree.touch_target(x, y, TOUCH_REACH);
            *shift = ((target.0 - x) * scale, (target.1 - y) * scale);
            #[cfg(target_os = "android")]
            {
                if let (Some(window), GraphicsState::Ready(graphics)) =
                    (&self.window, &self.graphics)
                {
                    crate::android::frame_rate::touch_started(window, !graphics.is_cpu());
                }
                crate::android::perf_hint::workload_increase();
            }
        }
        let (dx, dy) = *shift;
        drop(shift);
        touch.location.x += dx;
        touch.location.y += dy;
        touch
    }

    /// A scroll from touch goes to the area under the finger's first touch, with no hover.
    fn place_scroll_pointer(&mut self, event: &WindowEvent) {
        if let WindowEvent::MouseWheel { .. } = event
            && let (Some(origin), Some(window)) =
                (crate::touch::scroll_origin(), self.window.as_ref())
        {
            let scale = window.scale_factor() * self.os.zoom;
            self.tree.place_pointer(origin.x / scale, origin.y / scale);
        }
    }
}
