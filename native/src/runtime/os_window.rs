//! The OS side of a winit window: showing it without activating it, its DPI, where the OS
//! has the cursor relative to it, and what winit leaves out: the window's limits (largest
//! size, aspect ratio), pointer pass-through, capture protection, every workspace, its
//! owner, its icon, its state changes and the content zoom.
use winit::window::Window;

/// Shows the hidden window without activating it. Showing and activating a never-shown
/// window in one `ShowWindow(SW_SHOW)` holds the UI thread ~15 ms (DWM brings up the window
/// and its activation together); shown first, the activation that follows takes under 1 ms.
#[cfg(target_os = "windows")]
pub(super) fn show_without_activation(window: &Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if std::env::var_os("TARVE_SHOW_ACTIVATE").is_some() {
        return;
    }
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        // SAFETY: the window handle is live for the window's lifetime.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                handle.hwnd.get() as _,
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNA,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn show_without_activation(_: &Window) {}

/// `ShowWindow(SW_SHOWNA)`: shows the window where it is in the z-order, never activating it.
#[cfg(target_os = "windows")]
pub(super) fn show_inactive(window: &Window) {
    if let Some(hwnd) = activation_hwnd(window) {
        // SAFETY: the window handle is live for the window's lifetime.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNA,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn show_inactive(_: &Window) {}

/// Restores a minimized window without activating it (`SW_SHOWNOACTIVATE`); winit's
/// `set_minimized(false)` activates it (`SW_RESTORE`).
#[cfg(target_os = "windows")]
pub(super) fn restore_inactive(window: &Window) {
    if let Some(hwnd) = activation_hwnd(window) {
        restore_inactive_hwnd(hwnd);
    }
}

#[cfg(target_os = "windows")]
pub(super) fn restore_inactive_hwnd(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_SHOWNOACTIVATE, ShowWindow};
    // SAFETY: the window handle is live for the window's lifetime.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn restore_inactive(_: &Window) {}

/// `ShowWindow(SW_HIDE)`: hides a window winit takes for hidden, where its `set_visible(false)`
/// does nothing.
#[cfg(target_os = "windows")]
pub(super) fn hide_window(window: &Window) {
    if let Some(hwnd) = activation_hwnd(window) {
        // SAFETY: the window handle is live for the window's lifetime.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn hide_window(_: &Window) {}

/// Tells winit a window another program showed shows (`set_visible(true)`), as it is: whether
/// it was told. Not while that would change the window: winit shows a window that does not
/// activate (`activates` false) with `SW_SHOWNOACTIVATE`, which restores a minimized or
/// maximized one.
#[cfg(target_os = "windows")]
pub(super) fn take_in_show(window: &Window, activates: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed};
    let Some(hwnd) = activation_hwnd(window) else {
        return false;
    };
    // SAFETY: the window handle is live for the window's lifetime.
    let (minimized, maximized) = unsafe { (IsIconic(hwnd) != 0, IsZoomed(hwnd) != 0) };
    if !activates && (minimized || maximized) {
        return false;
    }
    // winit records a minimize only by its own call or the system menu; minimized otherwise,
    // the styles it writes as it shows the window would drop WS_MINIMIZE and leave the window
    // unrestorable. `set_minimized` to the state the window is in records it and changes nothing.
    window.set_minimized(minimized);
    window.set_visible(true);
    true
}

#[cfg(not(target_os = "windows"))]
pub(super) fn take_in_show(window: &Window, _: bool) -> bool {
    window.set_visible(true);
    true
}

#[cfg(target_os = "windows")]
pub(super) fn activation_hwnd(window: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as _),
        _ => None,
    }
}

/// The DPI scale the window is really at; winit's cached factor lags behind
/// while Windows moves a window between monitors.
#[cfg(target_os = "windows")]
pub(super) fn window_dpi_scale(window: &Window) -> f64 {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::Win32(handle) = handle.as_raw()
    {
        let dpi = unsafe {
            windows_sys::Win32::UI::HiDpi::GetDpiForWindow(
                handle.hwnd.get() as windows_sys::Win32::Foundation::HWND
            )
        };
        if dpi > 0 {
            return dpi as f64 / 96.0;
        }
    }
    window.scale_factor()
}

#[cfg(not(target_os = "windows"))]
pub(super) fn window_dpi_scale(window: &Window) -> f64 {
    window.scale_factor()
}

/// The cursor in physical client coordinates, read from the OS.
#[cfg(target_os = "windows")]
pub(super) fn os_cursor_in_client(window: &Window) -> Option<(f64, f64)> {
    use windows_sys::Win32::{
        Foundation::POINT, Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::GetCursorPos,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    let mut point = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut point) == 0 || ScreenToClient(handle.hwnd.get() as _, &mut point) == 0
        {
            return None;
        }
    }
    Some((point.x as f64, point.y as f64))
}

/// Whether the OS still has the cursor over this window (nothing of another window above it).
/// Windows posts a pointer leave when an app's other window activates, or capture changes, with
/// the cursor still over this one: such a leave is not one.
#[cfg(target_os = "windows")]
pub(super) fn os_cursor_over_window(window: &Window) -> bool {
    use windows_sys::Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint},
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let mut point = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut point) == 0 {
            return false;
        }
        let under = WindowFromPoint(point);
        !under.is_null() && GetAncestor(under, GA_ROOT) == handle.hwnd.get() as _
    }
}

#[cfg(not(target_os = "windows"))]
pub(super) fn os_cursor_over_window(_: &Window) -> bool {
    false
}

/// Whether the cursor is over an overlay this window shows past itself, in a popup window of
/// its own (`d3d11::popups`).
#[cfg(target_os = "windows")]
pub(super) fn os_cursor_over_popup(window: &Window) -> bool {
    activation_hwnd(window).is_some_and(crate::d3d11::popups::cursor_over_popup_of)
}

#[cfg(not(target_os = "windows"))]
pub(super) fn os_cursor_over_popup(_: &Window) -> bool {
    false
}

#[cfg(target_os = "linux")]
pub(super) fn os_cursor_in_client(window: &Window) -> Option<(f64, f64)> {
    crate::x11_state::pointer_in_window(window)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn os_cursor_in_client(_: &Window) -> Option<(f64, f64)> {
    None
}

/// The pointer in physical screen px; `None` on Wayland, which has no such query.
#[cfg(target_os = "windows")]
pub(super) fn os_cursor_on_screen() -> Option<(i32, i32)> {
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut point = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut point) } != 0).then_some((point.x, point.y))
}

#[cfg(target_os = "linux")]
pub(super) fn os_cursor_on_screen() -> Option<(i32, i32)> {
    crate::x11_state::cursor_position()
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn os_cursor_on_screen() -> Option<(i32, i32)> {
    None
}

/// The largest client side a window can be given (logical px), as for its other sizes.
pub(crate) const MAX_WINDOW_SIDE: f64 = 32_768.0;

/// Checks a window's largest client size (logical px, against its smallest) and kept aspect ratio.
pub(crate) fn validate_window_limits(
    min: [f64; 2],
    max: [Option<f64>; 2],
    aspect_ratio: Option<f64>,
) -> Result<(), String> {
    if max.iter().zip(min).any(|(limit, least)| {
        limit.is_some_and(|limit| {
            !(limit.is_finite() && limit > 0.0 && limit < MAX_WINDOW_SIDE && limit >= least)
        })
    }) {
        return Err(
            "Invalid maximum window size: positive, under 32768 and not below the minimum".into(),
        );
    }
    if aspect_ratio.is_some_and(|ratio| !(ratio.is_finite() && (0.01..=100.0).contains(&ratio))) {
        return Err("Invalid window aspect ratio: width / height from 0.01 to 100".into());
    }
    Ok(())
}

const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 5.0;
/// The levels the zoom keys step through, as browsers have them.
const ZOOM_LEVELS: [f64; 17] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];

pub(crate) fn validate_zoom(zoom: f64) -> Result<(), String> {
    if zoom.is_finite() && (MIN_ZOOM..=MAX_ZOOM).contains(&zoom) {
        Ok(())
    } else {
        Err(format!("Invalid zoom {zoom}: from 0.25 to 5"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ZoomStep {
    In,
    Out,
    Reset,
}

/// The zoom a key pressed with Ctrl asks for (`zoomShortcuts`), as in browsers: `=` or `+` zooms
/// in, `-` out, `0` back to 1. `key` is the shortcut's key (the US one on a non-Latin layout).
pub(super) fn zoom_key(
    key: &winit::keyboard::Key,
    modifiers: winit::keyboard::ModifiersState,
) -> Option<ZoomStep> {
    if !modifiers.control_key() || modifiers.alt_key() || modifiers.super_key() {
        return None;
    }
    let winit::keyboard::Key::Character(text) = key else {
        return None;
    };
    match text.as_str() {
        "=" | "+" => Some(ZoomStep::In),
        "-" => Some(ZoomStep::Out),
        "0" => Some(ZoomStep::Reset),
        _ => None,
    }
}

/// The zoom one key press away from `zoom`: the next level up or down, or 1.
pub(super) fn zoom_step(zoom: f64, step: ZoomStep) -> f64 {
    match step {
        ZoomStep::Reset => 1.0,
        ZoomStep::In => ZOOM_LEVELS
            .into_iter()
            .find(|level| *level > zoom + 1e-6)
            .unwrap_or(MAX_ZOOM),
        ZoomStep::Out => ZOOM_LEVELS
            .into_iter()
            .rev()
            .find(|level| *level < zoom - 1e-6)
            .unwrap_or(MIN_ZOOM),
    }
}

/// The client size a window with `ratio` opens at: its width, and the height that keeps the ratio.
pub(super) fn fit_aspect(width: f64, height: f64, ratio: Option<f64>) -> (f64, f64) {
    match ratio {
        Some(ratio) => (width, width / ratio),
        None => (width, height),
    }
}

/// A kept aspect ratio with the client size limits it works within (logical px; no
/// maximum is infinite).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AspectLimits {
    pub(super) ratio: f64,
    pub(super) min: [f64; 2],
    pub(super) max: [f64; 2],
}

/// The window rectangle (left, top, right, bottom) a user resize by `edge` (`WM_SIZING`'s
/// `WMSZ_*`) becomes so the client area keeps `limits.ratio` within its limits (`scale`: px per
/// logical px). `frame` is how much wider and taller the window is than its client area. A side
/// edge sets the width and a top or bottom edge the height, the other side following; a corner
/// goes by the width. The edges opposite the one dragged stay.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn aspect_sizing(
    edge: u32,
    [left, top, right, bottom]: [i32; 4],
    frame: [i32; 2],
    limits: AspectLimits,
    scale: f64,
) -> [i32; 4] {
    const LEFT: u32 = 1;
    const TOP: u32 = 3;
    const TOP_LEFT: u32 = 4;
    const TOP_RIGHT: u32 = 5;
    const BOTTOM: u32 = 6;
    const BOTTOM_LEFT: u32 = 7;
    let ratio = limits.ratio;
    let client_width = f64::from((right - left - frame[0]).max(1));
    let client_height = f64::from((bottom - top - frame[1]).max(1));
    let (mut width, mut height) = if matches!(edge, TOP | BOTTOM) {
        (client_height * ratio, client_height)
    } else {
        (client_width, client_width / ratio)
    };
    let [min_width, min_height] = limits.min.map(|side| side * scale);
    let [max_width, max_height] = limits.max.map(|side| side * scale);
    if width < min_width {
        (width, height) = (min_width, min_width / ratio);
    }
    if height < min_height {
        (width, height) = (min_height * ratio, min_height);
    }
    if width > max_width {
        (width, height) = (max_width, max_width / ratio);
    }
    if height > max_height {
        (width, height) = (max_height * ratio, max_height);
    }
    let outer_width = width.round() as i32 + frame[0];
    let outer_height = height.round() as i32 + frame[1];
    let (left, right) = if matches!(edge, LEFT | TOP_LEFT | BOTTOM_LEFT) {
        (right - outer_width, right)
    } else {
        (left, left + outer_width)
    };
    let (top, bottom) = if matches!(edge, TOP | TOP_LEFT | TOP_RIGHT) {
        (bottom - outer_height, bottom)
    } else {
        (top, top + outer_height)
    };
    [left, top, right, bottom]
}

/// Where a popup of `size` opens next to `anchor` (x, y, width, height), inside `work` (the work
/// area of the anchor's monitor), all physical screen px: below the anchor, or above it where
/// there is no room below (a tray icon on a bottom taskbar), from its left edge, then moved back
/// inside the work area.
pub(super) fn popup_position(
    anchor: [f64; 4],
    (width, height): (f64, f64),
    work: [f64; 4],
) -> (f64, f64) {
    let [x, y, _, anchor_height] = anchor;
    let [work_x, work_y, work_width, work_height] = work;
    let below = y + anchor_height;
    let top = if below + height <= work_y + work_height || y - height < work_y {
        below
    } else {
        y - height
    };
    let inside =
        |at: f64, start: f64, extent: f64, length: f64| at.min(start + extent - length).max(start);
    (
        inside(x, work_x, work_width, width),
        inside(top, work_y, work_height, height),
    )
}

/// The work area X11 gives for the current workspace (`_NET_WORKAREA`: one rectangle over every
/// monitor); `None` elsewhere.
#[cfg(target_os = "linux")]
pub(super) fn desktop_work_area() -> Option<[f64; 4]> {
    crate::x11_state::work_area().map(|area| area.map(f64::from))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn desktop_work_area() -> Option<[f64; 4]> {
    None
}

/// A monitor's work area (x, y, width, height) from the screen's (`desktop`): the part of the
/// monitor inside it, else the whole monitor.
pub(super) fn monitor_work_area(monitor: [f64; 4], desktop: Option<[f64; 4]>) -> [f64; 4] {
    let Some([x, y, width, height]) = desktop else {
        return monitor;
    };
    let [left, top] = [monitor[0].max(x), monitor[1].max(y)];
    let right = (monitor[0] + monitor[2]).min(x + width);
    let bottom = (monitor[1] + monitor[3]).min(y + height);
    if right > left && bottom > top {
        [left, top, right - left, bottom - top]
    } else {
        monitor
    }
}

/// What `windowChange` events tell apart: shown, minimized, maximized and where (physical screen
/// px; `None` where the system does not say, as on Wayland).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct WindowShape {
    pub(super) visible: bool,
    pub(super) minimized: bool,
    pub(super) maximized: bool,
    pub(super) position: Option<(i32, i32)>,
}

/// The `windowChange` events from one reading of a window to the next, and the reading to keep.
/// A hidden or minimized window keeps the state and place it had: meanwhile the system reports
/// it otherwise (Windows parks a minimized window at -32000 and calls it not maximized).
pub(super) fn window_changes(
    before: WindowShape,
    mut now: WindowShape,
) -> (Vec<&'static str>, WindowShape) {
    if !now.visible {
        now.minimized = before.minimized;
    }
    if !now.visible || now.minimized {
        now.maximized = before.maximized;
        now.position = before.position;
    }
    let mut changes = Vec::new();
    if before.visible != now.visible {
        changes.push(if now.visible { "show" } else { "hide" });
    }
    if before.minimized != now.minimized {
        changes.push(if now.minimized { "minimize" } else { "restore" });
    }
    if before.maximized != now.maximized {
        changes.push(if now.maximized {
            "maximize"
        } else {
            "unmaximize"
        });
    }
    if before.position.is_some() && now.position.is_some() && before.position != now.position {
        changes.push("move");
    }
    (changes, now)
}

/// The window as `windowChange` events tell it apart now; `visible` when the app has not hidden it.
pub(super) fn window_shape(window: &Window, visible: bool) -> WindowShape {
    WindowShape {
        visible: visible && window.is_visible().unwrap_or(true),
        minimized: window.is_minimized().unwrap_or(false),
        maximized: super::window_chrome::os_maximized(window),
        position: window
            .outer_position()
            .ok()
            .map(|position| (position.x, position.y)),
    }
}

/// Input that reaches a window's content: what a modal window over it keeps away.
pub(super) fn reaches_content(event: &winit::event::WindowEvent) -> bool {
    use winit::event::WindowEvent::*;
    matches!(
        event,
        CursorMoved { .. }
            | MouseInput { .. }
            | MouseWheel { .. }
            | KeyboardInput { .. }
            | Ime(_)
            | Touch(_)
            | PinchGesture { .. }
            | PanGesture { .. }
            | DoubleTapGesture { .. }
            | RotationGesture { .. }
            | HoveredFile(_)
            | DroppedFile(_)
    )
}

/// What assistive technology asks of a window that a modal window over it keeps away: actions
/// (a screen reader's click, focus, scroll), not the tree it reads.
#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
pub(super) fn accessibility_reaches_content(event: &accesskit_winit::WindowEvent) -> bool {
    matches!(event, accesskit_winit::WindowEvent::ActionRequested(_))
}

/// One of the app's windows as owned and modal windows go: its id (`"main"` or its `openWindow`
/// id), its owner's, whether it holds its owner's input (an open modal window) and whether it is
/// closing.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ownership<'a> {
    pub(super) id: &'a str,
    pub(super) owner: Option<&'a str>,
    pub(super) blocking: bool,
    pub(super) closing: bool,
}

/// Closing windows take the windows they own with them, at any depth: which of `windows` close
/// now, and the owner each closing modal window gives its input back to (once per window).
pub(super) fn close_with_owners(windows: &[Ownership]) -> (Vec<bool>, Vec<String>) {
    let mut closing: Vec<bool> = windows.iter().map(|window| window.closing).collect();
    loop {
        let owners: Vec<&str> = windows
            .iter()
            .zip(&closing)
            .filter(|(_, closing)| **closing)
            .map(|(window, _)| window.id)
            .collect();
        let mut more = false;
        for (window, closing) in windows.iter().zip(&mut closing) {
            if !*closing && window.owner.is_some_and(|owner| owners.contains(&owner)) {
                *closing = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    let released = windows
        .iter()
        .zip(&closing)
        .filter(|(window, closing)| **closing && window.blocking)
        .filter_map(|(window, _)| window.owner.map(str::to_string))
        .collect();
    (closing, released)
}

/// What a window whose modal windows changed does: whether its input is held, and whether it
/// takes the focus back (its last modal window closed and it stays open).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ModalHold {
    pub(super) held: bool,
    pub(super) refocus: bool,
}

/// What a window keeps of the features in this file.
pub(super) struct WindowOs {
    /// Content zoom, 1 for none.
    pub(super) zoom: f64,
    /// The app listens to `windowChange` events, and the window as last reported to it.
    pub(super) changes_wanted: bool,
    pub(super) shape: Option<WindowShape>,
    /// The id of the window that owns this one (`"main"` or an `openWindow` id) and its native
    /// handle, taken as the window opened.
    pub(super) owner: Option<(String, winit::raw_window_handle::RawWindowHandle)>,
    /// Modal windows open over this one: its input is dropped until they close.
    pub(super) modal_over: usize,
    /// This modal window holds its owner's input (`modal_over`) until it closes.
    pub(super) blocking: bool,
    /// A popup's anchor (physical screen px), found as it opened.
    pub(super) popup_anchor: Option<[f64; 4]>,
    /// The popup has had the focus: losing it closes the popup.
    pub(super) popup_focused: bool,
    /// The TitleBar maximize button last handed to the window procedure (`HTMAXBUTTON`).
    #[cfg(target_os = "windows")]
    pub(super) maximize_button: Option<[i32; 4]>,
    /// The layout (`Tree::layouts`) and content scale that button was read at.
    #[cfg(target_os = "windows")]
    pub(super) maximize_button_read: Option<(u64, f64)>,
    /// X11: the window manager's state changes are watched (`watch_state`).
    #[cfg(target_os = "linux")]
    pub(super) state_watched: bool,
    /// The window's icon as decoded, sized again for each DPI the window goes to.
    #[cfg(target_os = "windows")]
    icon: Option<crate::image_data::IconPixels>,
}

impl WindowOs {
    pub(super) fn new(zoom: Option<f64>) -> Self {
        Self {
            zoom: zoom.unwrap_or(1.0),
            changes_wanted: false,
            shape: None,
            owner: None,
            modal_over: 0,
            blocking: false,
            popup_anchor: None,
            popup_focused: false,
            #[cfg(target_os = "windows")]
            maximize_button: None,
            #[cfg(target_os = "windows")]
            maximize_button_read: None,
            #[cfg(target_os = "linux")]
            state_watched: false,
            #[cfg(target_os = "windows")]
            icon: None,
        }
    }
    /// A modal window opened over this one (`opened`) or closed; `closing`: this window is
    /// closing too.
    pub(super) fn modal_changed(&mut self, opened: bool, closing: bool) -> ModalHold {
        self.modal_over = if opened {
            self.modal_over + 1
        } else {
            self.modal_over.saturating_sub(1)
        };
        let held = self.modal_over > 0;
        ModalHold {
            held,
            refocus: !opened && !held && !closing,
        }
    }
}

/// The window is a Wayland surface, which may not place itself, nor hear where it is.
#[cfg(target_os = "linux")]
pub(super) fn wayland(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    window
        .window_handle()
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn wayland(_: &Window) -> bool {
    false
}

/// Why a feature with platform code of its own does nothing here.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn unsupported_here(feature: &str) -> String {
    format!(
        "{feature} is not supported on {}: Tarve implements it for Windows and Linux",
        std::env::consts::OS
    )
}

/// Screen capture and recording leave the window out (`SetWindowDisplayAffinity`): Windows 10
/// 2004 and later drop it from captures, earlier versions show it black.
#[cfg(target_os = "windows")]
pub(super) fn set_content_protection(window: &Window, on: bool) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
    };
    let hwnd = activation_hwnd(window).ok_or("no Win32 window handle")?;
    let set = |affinity| unsafe { SetWindowDisplayAffinity(hwnd, affinity) } != 0;
    let applied = if on {
        set(WDA_EXCLUDEFROMCAPTURE) || set(WDA_MONITOR)
    } else {
        set(WDA_NONE)
    };
    if applied {
        Ok(())
    } else {
        Err(format!(
            "contentProtection: SetWindowDisplayAffinity failed: {}",
            std::io::Error::last_os_error()
        ))
    }
}

#[cfg(target_os = "linux")]
pub(super) fn set_content_protection(_: &Window, on: bool) -> Result<(), String> {
    if !on {
        return Ok(());
    }
    Err("contentProtection is not supported on Linux: neither X11 nor Wayland lets a window keep itself out of screen captures".into())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn set_content_protection(_: &Window, on: bool) -> Result<(), String> {
    if on {
        Err(unsupported_here("contentProtection"))
    } else {
        Ok(())
    }
}

/// On every virtual desktop: Windows puts a tool window (no taskbar button, no Alt+Tab entry)
/// on none of them, which shows it on all; the subclass keeps the style through winit's
/// rewrites. An owned window goes with its owner instead.
#[cfg(target_os = "windows")]
pub(super) fn set_all_workspaces(
    window: &Window,
    on: bool,
    skip_taskbar: bool,
) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };
    let hwnd = activation_hwnd(window).ok_or("no Win32 window handle")?;
    if on && !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null() {
        return Err(
            "allWorkspaces: an owned window is on its owner's virtual desktop, not on every one"
                .into(),
        );
    }
    super::with_logical_size(hwnd as u64, |state| state.tool_window.set(on));
    // winit added every window to the taskbar as it was made (`ITaskbarList::AddTab`) before its
    // patch (vendor/winit/TARVE-PATCH.md): a tool window still is, before it becomes one.
    if on
        && !skip_taskbar
        && !super::with_logical_size(hwnd as u64, |state| state.taskbar_tab.replace(true))
    {
        use winit::platform::windows::WindowExtWindows;
        window.set_skip_taskbar(false);
    }
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let next = if on {
            super::window_chrome::tool_window_style(style)
        } else {
            (style & !WS_EX_TOOLWINDOW) | if skip_taskbar { 0 } else { WS_EX_APPWINDOW }
        };
        if next != style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn set_all_workspaces(window: &Window, on: bool, _: bool) -> Result<(), String> {
    crate::x11_state::set_sticky(window, on)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn set_all_workspaces(_: &Window, on: bool, _: bool) -> Result<(), String> {
    if on {
        Err(unsupported_here("allWorkspaces"))
    } else {
        Ok(())
    }
}

/// The aspect ratio the window keeps while the user resizes it: Windows in `WM_SIZING`
/// (`aspect_sizing`), X11 through the window manager (`WM_NORMAL_HINTS`).
#[cfg(target_os = "windows")]
pub(super) fn set_aspect_limits(
    window: &Window,
    limits: Option<AspectLimits>,
) -> Result<(), String> {
    super::with_logical_size(u64::from(window.id()), |state| state.aspect.set(limits));
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn set_aspect_limits(
    window: &Window,
    limits: Option<AspectLimits>,
) -> Result<(), String> {
    crate::x11_state::set_aspect(window, limits.map(|limits| limits.ratio))
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn set_aspect_limits(_: &Window, limits: Option<AspectLimits>) -> Result<(), String> {
    match limits {
        Some(_) => Err(unsupported_here("aspectRatio")),
        None => Ok(()),
    }
}

/// Pointer input goes through the window (winit's hit test off: a layered, transparent window
/// on Windows, an empty input region on X11 and Wayland). Windows draws a layered window only
/// with its layered attributes, which `set_opacity` keeps while it passes clicks through.
#[cfg(not(target_os = "android"))]
pub(super) fn set_click_through(window: &Window, on: bool, opacity: f64) -> Result<(), String> {
    window
        .set_cursor_hittest(!on)
        .map_err(|error| format!("clickThrough: {error}"))?;
    #[cfg(target_os = "windows")]
    return crate::window_ext::set_opacity(window, opacity, on);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = opacity;
        Ok(())
    }
}

/// An Android window fills the screen and takes every touch.
#[cfg(target_os = "android")]
pub(super) fn set_click_through(_: &Window, on: bool, _: f64) -> Result<(), String> {
    match on {
        true => Err(unsupported_here("clickThrough")),
        false => Ok(()),
    }
}

/// The largest client size (`maxWidth`, `maxHeight`) is the system's to keep: everywhere but
/// Android, whose window fills the screen.
pub(super) fn check_max_size(
    max_width: Option<f64>,
    max_height: Option<f64>,
) -> Result<(), String> {
    #[cfg(target_os = "android")]
    if max_width.is_some() || max_height.is_some() {
        return Err(unsupported_here("maxWidth/maxHeight"));
    }
    let _ = (max_width, max_height);
    Ok(())
}

impl WindowOs {
    /// The window's own icon: title bar and taskbar at the window's DPI (Windows), or
    /// `_NET_WM_ICON` (X11).
    pub(super) fn set_icon(
        &mut self,
        window: &Window,
        icon: Option<crate::image_data::IconPixels>,
    ) -> Result<(), String> {
        check_icon(window)?;
        #[cfg(target_os = "windows")]
        {
            apply_icon(window, icon.as_ref())?;
            self.icon = icon;
        }
        #[cfg(target_os = "linux")]
        window.set_window_icon(
            icon.map(|crate::image_data::IconPixels::Rgba(image)| super::window_icon(image))
                .transpose()?,
        );
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let _ = icon;
        Ok(())
    }

    /// Windows: the icon sized again for the DPI the window is at now.
    #[cfg(target_os = "windows")]
    pub(super) fn resize_icon(&self, window: &Window) -> Result<(), String> {
        match &self.icon {
            Some(icon) => apply_icon(window, Some(icon)),
            None => Ok(()),
        }
    }
}

/// Windows: the title bar and taskbar icons made from `icon` at the window's DPI (`icon_sides`):
/// scaled from its pixels, or the executable's icon as Windows picks or scales it.
#[cfg(target_os = "windows")]
fn apply_icon(window: &Window, icon: Option<&crate::image_data::IconPixels>) -> Result<(), String> {
    use crate::image_data::{IconPixels, module_window_icon};
    use winit::platform::windows::WindowExtWindows;
    let (small, large) = match icon {
        Some(IconPixels::Rgba(image)) => {
            let [small, large] = icon_sides(window);
            // From the large icon, not the source: a scaling pass costs what its source does.
            let large = super::scale_icon(image, large);
            let small = super::scale_icon(&large, small);
            (
                Some(super::window_icon(small)?),
                Some(super::window_icon(large)?),
            )
        }
        Some(IconPixels::Resource) => {
            let [small, large] = icon_sides(window);
            (
                Some(module_window_icon(small)?),
                Some(module_window_icon(large)?),
            )
        }
        None => (None, None),
    };
    window.set_window_icon(small);
    window.set_taskbar_icon(large);
    Ok(())
}

/// The title bar's (`SM_CXSMICON`) and the taskbar's and Alt+Tab's (`SM_CXICON`) icon sizes at the
/// window's DPI: DWM draws the large icon unscaled for a minimized window it has no picture of.
#[cfg(target_os = "windows")]
fn icon_sides(window: &Window) -> [u32; 2] {
    use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SM_CXICON, SM_CXSMICON};
    // winit's factor, which changes as `ScaleFactorChanged` is sent: the icons are made again then.
    let dpi = (window.scale_factor() * 96.0).round() as u32;
    [SM_CXSMICON, SM_CXICON].map(|metric| unsafe { GetSystemMetricsForDpi(metric, dpi) } as u32)
}

/// Whether the window can show an icon of its own: Windows and X11 can; Wayland and macOS show
/// the app's on every window.
#[cfg(target_os = "windows")]
pub(super) fn check_icon(_: &Window) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn check_icon(window: &Window) -> Result<(), String> {
    if wayland(window) {
        return Err("icon: a window's icon cannot change on Wayland: the compositor takes it from the app's desktop entry".into());
    }
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn check_icon(_: &Window) -> Result<(), String> {
    Err(unsupported_here("A window icon"))
}

/// Makes `owner` the window's owner where that is set once the window exists: X11
/// `WM_TRANSIENT_FOR`. Windows sets it as the window is created (`with_owner_window`).
#[cfg(target_os = "linux")]
pub(super) fn set_owner(
    window: &Window,
    owner: winit::raw_window_handle::RawWindowHandle,
) -> Result<(), String> {
    use winit::raw_window_handle::RawWindowHandle;
    let owner = match owner {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Err("child windows are not kept above their owner on Wayland: winit does not expose xdg_toplevel.set_parent (a modal one still blocks its owner's input)".into()),
    };
    crate::x11_state::set_transient_for(window, owner)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(super) fn set_owner(
    _: &Window,
    _: winit::raw_window_handle::RawWindowHandle,
) -> Result<(), String> {
    Err(unsupported_here("An owned window"))
}

/// The owner's Win32 handle for `with_owner_window`.
#[cfg(target_os = "windows")]
pub(super) fn owner_hwnd(owner: winit::raw_window_handle::RawWindowHandle) -> Option<isize> {
    match owner {
        winit::raw_window_handle::RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// Windows: whether the window takes input (`EnableWindow`); a modal window's owner is disabled
/// while it is open, so clicking the owner brings the modal window forward, as for system dialogs.
#[cfg(target_os = "windows")]
pub(super) fn enable_input(window: &Window, enabled: bool) {
    if let Some(hwnd) = activation_hwnd(window) {
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, i32::from(enabled))
        };
    }
}

/// Windows: the TitleBar's maximize button (client px) the window procedure answers
/// `WM_NCHITTEST` with `HTMAXBUTTON` over, so Windows 11 shows its snap layouts there.
#[cfg(target_os = "windows")]
pub(super) fn set_maximize_button(window: &Window, button: Option<[i32; 4]>) {
    super::with_logical_size(u64::from(window.id()), |state| {
        state.maximize_button.set(button)
    });
}

/// The client mouse message and `wParam` a non-client one over the TitleBar's maximize button
/// (`HTMAXBUTTON`) reaches the window as: the button is the app's, so the moves over it and every
/// button's presses go to the app (a double click as a press: winit's windows take none). `None`
/// for any other message.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn client_mouse_message(message: u32, wparam: usize) -> Option<(u32, usize)> {
    const MK_LBUTTON: usize = 0x1;
    const MK_RBUTTON: usize = 0x2;
    const MK_MBUTTON: usize = 0x10;
    const MK_XBUTTON1: usize = 0x20;
    const MK_XBUTTON2: usize = 0x40;
    // An X button's message names the button in the high word, as the client one does.
    let x_button = wparam & !0xffff;
    let x_down = x_button
        | if x_button >> 16 == 1 {
            MK_XBUTTON1
        } else {
            MK_XBUTTON2
        };
    Some(match message {
        // WM_NCMOUSEMOVE: WM_MOUSEMOVE.
        0x00a0 => (0x0200, 0),
        // WM_NCLBUTTONDOWN, WM_NCLBUTTONDBLCLK: WM_LBUTTONDOWN; WM_NCLBUTTONUP: WM_LBUTTONUP.
        0x00a1 | 0x00a3 => (0x0201, MK_LBUTTON),
        0x00a2 => (0x0202, 0),
        // The right button: WM_RBUTTONDOWN, WM_RBUTTONUP.
        0x00a4 | 0x00a6 => (0x0204, MK_RBUTTON),
        0x00a5 => (0x0205, 0),
        // The middle button: WM_MBUTTONDOWN, WM_MBUTTONUP.
        0x00a7 | 0x00a9 => (0x0207, MK_MBUTTON),
        0x00a8 => (0x0208, 0),
        // The X buttons: WM_XBUTTONDOWN, WM_XBUTTONUP.
        0x00ab | 0x00ad => (0x020b, x_down),
        0x00ac => (0x020c, x_button),
        _ => return None,
    })
}

/// Windows: whether a text client taking raw keys has focus, which the window procedure reads as
/// F10, Alt or an Alt access key asks the native menu bar to open (`key_menu_held`).
#[cfg(target_os = "windows")]
pub(super) fn set_raw_keys(window: &Window, raw: bool) {
    super::with_logical_size(u64::from(window.id()), |state| state.raw_keys.set(raw));
}

/// Whether a `WM_SYSCOMMAND` (`command`, `lparam`) that F10, Alt or an Alt access key sends to
/// open the native menu bar (`SC_KEYMENU`) opens nothing: a text client taking raw keys
/// (`raw_keys`) has the key. Alt+Space (a space) still opens the window menu.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn key_menu_held(command: usize, lparam: isize, raw_keys: bool) -> bool {
    const SC_KEYMENU: usize = 0xf100;
    raw_keys && command & 0xfff0 == SC_KEYMENU && lparam != b' ' as isize
}

/// X11: `windowChange` hears of the window manager minimizing and restoring the window, which
/// winit reports nothing for: a thread of its own watches the window's state.
#[cfg(target_os = "linux")]
pub(super) fn watch_state(window: &Window, proxy: super::CommandProxy) -> Result<(), String> {
    crate::x11_state::watch_state(window, move || {
        proxy.send(crate::protocol::Command::WindowStateChanged)
    })
}
