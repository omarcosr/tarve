//! Where the UI is laid out inside the window, and the window calls Android needs paced.
use super::*;

/// The area the UI is laid out in (logical pixels), published to the tree as its viewport:
/// the whole window, except on Android, where the status and navigation bars, the display
/// cutout and the keyboard cover the rest of the activity's surface. Edge-to-edge (API 35)
/// the content rect is the whole window and the window insets (`android::insets`) say what
/// covers it; before, the content rect excludes the bars and the keyboard (`adjustResize`).
pub(super) fn layout_viewport(window: &Window, tree: &mut crate::tree::Tree) -> LogicalSize<f32> {
    let scale = window.scale_factor();
    let physical = window.inner_size();
    // Minimized, the client area is empty or a sliver (a window without a system
    // frame reports the ~160×40 rect of its minimized caption): the content keeps the size it had. Laying it out at that size let
    // `onSize` report it and scroll areas clamp to the collapsed content, so lists
    // came back scrolled to the top.
    let (_, _, width, height) = tree.viewport;
    let minimized =
        physical.width == 0 || physical.height == 0 || window.is_minimized().unwrap_or(false);
    if minimized && width > 0.0 && height > 0.0 {
        return LogicalSize::new(width, height);
    }
    #[cfg(target_os = "android")]
    if let Some(app) = crate::android::app() {
        let rect = app.content_rect();
        let (width, height) = (physical.width as i32, physical.height as i32);
        // An empty rect (none reported yet) covers nothing.
        let covered = if rect.right > rect.left && rect.bottom > rect.top {
            [
                rect.left,
                rect.top,
                width - rect.right,
                height - rect.bottom,
            ]
        } else {
            [0; 4]
        };
        let insets = crate::android::insets::current();
        let [l, t, r, b]: [i32; 4] = std::array::from_fn(|i| covered[i].max(insets[i]).max(0));
        let (left, top) = (l.min(width), t.min(height));
        let (right, bottom) = ((width - r).max(left), (height - b).max(top));
        if right > left && bottom > top {
            let scale = scale as f32;
            let size =
                LogicalSize::new((right - left) as f32 / scale, (bottom - top) as f32 / scale);
            set_viewport(
                tree,
                (
                    left as f32 / scale,
                    top as f32 / scale,
                    size.width,
                    size.height,
                ),
            );
            return size;
        }
    }
    let size = physical.to_logical::<f32>(scale);
    set_viewport(tree, (0.0, 0.0, size.width, size.height));
    size
}

fn set_viewport(tree: &mut crate::tree::Tree, viewport: (f32, f32, f32, f32)) {
    if tree.viewport != viewport {
        tree.viewport = viewport;
        tree.dirty.layout = true;
        tree.dirty.full = true;
    }
}

/// A frame for the window: on Android at the next vsync (`android::vsync`), elsewhere now.
pub(super) fn request_frame(window: &Arc<Window>) {
    #[cfg(target_os = "android")]
    crate::android::vsync::request_redraw(window);
    #[cfg(not(target_os = "android"))]
    window.request_redraw();
}

/// The last value `set_ime_allowed` sent on Android (0 hidden, 1 shown, 2 unknown).
#[cfg(target_os = "android")]
static IME_ALLOWED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

/// `Window::set_ime_allowed`, which on Android shows or hides the soft keyboard on every
/// call (a binder call a frame from `sync_cursor`): there only when the value changes.
pub(super) fn set_ime_allowed(window: &Window, allowed: bool) {
    #[cfg(target_os = "android")]
    if IME_ALLOWED.swap(u8::from(allowed), std::sync::atomic::Ordering::Relaxed)
        == u8::from(allowed)
    {
        return;
    }
    window.set_ime_allowed(allowed);
}

impl App {
    /// While the renderer shows anchored overlays past the window (Windows' D3D11), gives the
    /// monitor's work area to the tree (root coordinates: where it places them) and to the
    /// renderer (client device pixels: what popups are cut to); otherwise neither has one and
    /// overlays stay inside the window. Called as the window shows, moves, resizes, changes
    /// scale or activates, and when the renderer no longer matches (`overlay_area_stale`).
    pub(super) fn sync_overlay_area(&mut self) {
        let GraphicsState::Ready(graphics) = &mut self.graphics else {
            return;
        };
        let Some(window) = self.window.as_deref() else {
            return;
        };
        let area = graphics
            .draws_beyond_root()
            .then(|| {
                let (position, size) = window_work_area(window)?;
                let client = window.inner_position().ok()?;
                let (x0, y0) = (
                    (position.x - client.x) as f32,
                    (position.y - client.y) as f32,
                );
                Some([x0, y0, x0 + size.width as f32, y0 + size.height as f32])
            })
            .flatten();
        graphics.set_beyond_area(area);
        let scale = window.scale_factor();
        self.tree.set_overlay_area(area.map(|[x0, y0, x1, y1]| {
            vello::kurbo::Rect::new(
                f64::from(x0) / scale,
                f64::from(y0) / scale,
                f64::from(x1) / scale,
                f64::from(y1) / scale,
            )
        }));
    }

    /// The renderer was made again or its popups failed: the work area it and the tree hold
    /// no longer match what it can show.
    pub(super) fn overlay_area_stale(&self) -> bool {
        match &self.graphics {
            GraphicsState::Ready(graphics) => {
                graphics.draws_beyond_root() != graphics.has_beyond_area()
                    || graphics.has_beyond_area() != self.tree.has_overlay_area()
            }
            _ => false,
        }
    }

    /// Android: the user can hide the soft keyboard (Back, the keyboard's own hide key) while
    /// the editor keeps focus, which `set_ime_allowed`'s cache never hears about. A press on
    /// the focused editor forgets the cached value, so the next `sync_cursor` shows it again.
    pub(super) fn reopen_ime_on_focused_press(&self) {
        #[cfg(target_os = "android")]
        if self.ime_target.is_some() && self.tree.focused == self.ime_target {
            IME_ALLOWED.store(2, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Sends the system environment (text size, motion, pointer) to the app: when the window
    /// opens (`force`) and whenever it changed since.
    pub(super) fn sync_environment(&mut self, force: bool) {
        let previous = crate::environment::Environment::current();
        let environment = crate::environment::read();
        if !force && environment == previous {
            return;
        }
        if environment.apply() {
            self.tree.text_scale_changed();
            if let Some(window) = &self.window {
                request_frame(window);
            }
        }
        self.emit(vec![environment.event()]);
    }
}
