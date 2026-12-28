//! Window operations past winit's: the native handle, whole-window opacity, AppBar docking
//! (Windows) and the screens with the pointer position.
use winit::window::Window;

use crate::protocol::AppBarEdge;

/// The native window as a decimal string: HWND (Windows), XID (X11), `wl_surface*` (Wayland),
/// `NSView*` (macOS), `ANativeWindow*` (Android).
pub(crate) fn native_handle(window: &Window) -> Option<String> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    Some(match handle.as_raw() {
        RawWindowHandle::Win32(handle) => handle.hwnd.get().to_string(),
        RawWindowHandle::Xlib(handle) => handle.window.to_string(),
        RawWindowHandle::Xcb(handle) => handle.window.get().to_string(),
        RawWindowHandle::Wayland(handle) => (handle.surface.as_ptr() as usize).to_string(),
        RawWindowHandle::AppKit(handle) => (handle.ns_view.as_ptr() as usize).to_string(),
        RawWindowHandle::AndroidNdk(handle) => {
            (handle.a_native_window.as_ptr() as usize).to_string()
        }
        _ => return None,
    })
}

#[cfg(target_os = "windows")]
fn hwnd(window: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    Some(handle.hwnd.get() as windows_sys::Win32::Foundation::HWND)
}

/// The whole window at `opacity` (0–1): a layered window on Windows. 1 drops the layered style,
/// unless the window passes clicks through (`click_through`), which needs it.
#[cfg(target_os = "windows")]
pub(crate) fn set_opacity(
    window: &Window,
    opacity: f64,
    click_through: bool,
) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW,
        WS_EX_LAYERED,
    };
    if !opacity.is_finite() {
        return Err("opacity must be a number from 0 to 1".into());
    }
    let hwnd = hwnd(window).ok_or("no Win32 window handle")?;
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let layered = WS_EX_LAYERED as isize;
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if alpha == 255 && !click_through {
            if style & layered != 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !layered);
            }
            return Ok(());
        }
        if style & layered == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | layered);
        }
        if SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) == 0 {
            return Err(format!(
                "SetLayeredWindowAttributes failed: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

/// Puts the layered style (and so `opacity`) back when something rewrote the window styles.
#[cfg(target_os = "windows")]
pub(crate) fn keep_opacity(window: &Window, opacity: f64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_LAYERED,
    };
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    if unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_LAYERED as isize == 0 {
        let _ = set_opacity(window, opacity, false);
    }
}

/// The opacity property outlives style changes elsewhere.
#[cfg(not(target_os = "windows"))]
pub(crate) fn keep_opacity(_: &Window, _: f64) {}

#[cfg(target_os = "linux")]
pub(crate) fn set_opacity(window: &Window, opacity: f64, _: bool) -> Result<(), String> {
    if !opacity.is_finite() {
        return Err("opacity must be a number from 0 to 1".into());
    }
    crate::x11_state::set_opacity(window, opacity.clamp(0.0, 1.0))
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(crate) fn set_opacity(_: &Window, opacity: f64, _: bool) -> Result<(), String> {
    if (opacity - 1.0).abs() < f64::EPSILON {
        return Ok(());
    }
    Err("window opacity is not supported on this platform".into())
}

/// A window registered as an AppBar. Docked (`docked`): its edge, the reserved thickness (px), how
/// far the window reaches past that strip into the screen (`overlap` px), the stretch of the edge
/// the window covers (`span`, set by `setBounds`; `None` is the whole edge), the monitor
/// `setBounds` put it on (0: the window's own) and the window rectangle. Not docked, it reserves
/// nothing and is registered only for the shell's notifications (`listener`).
#[cfg(target_os = "windows")]
#[derive(Clone)]
struct AppBar {
    hwnd: usize,
    docked: bool,
    edge: AppBarEdge,
    thickness: i32,
    overlap: i32,
    span: Option<(i32, i32)>,
    monitor: usize,
    rect: [i32; 4],
    shell: Shell,
    /// Hears the shell's notifications while the app listens (`appBarEvents`).
    listener: Option<AppBarListener>,
}

/// What the shell told an AppBar (`ABN_*`), as an `appBarChange` event names it.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
enum AppBarChange {
    /// `ABN_FULLSCREENAPP`: a full-screen app opened, or closed.
    FullscreenOpen,
    FullscreenClose,
    /// `ABN_STATECHANGE`: the taskbar's auto-hide or always-on-top state changed.
    TaskbarState,
    /// `ABN_POSCHANGED`: the taskbar or another AppBar moved, which may move this one.
    Position,
    /// `ABN_WINDOWARRANGE`: the user is about to cascade, tile or minimize every window, or did.
    ArrangeStart,
    ArrangeEnd,
}

#[cfg(target_os = "windows")]
impl AppBarChange {
    /// The `appBarChange` event.
    fn event(self) -> crate::event::Event {
        let change = match self {
            AppBarChange::FullscreenOpen => "fullscreenOpen",
            AppBarChange::FullscreenClose => "fullscreenClose",
            AppBarChange::TaskbarState => "taskbarState",
            AppBarChange::Position => "position",
            AppBarChange::ArrangeStart => "arrangeStart",
            AppBarChange::ArrangeEnd => "arrangeEnd",
        };
        crate::event::Event::AppBarChange(crate::event::AppBarNotice { change })
    }
}

/// Takes an AppBar's `appBarChange` events, on the window's thread.
pub(crate) type AppBarListener = std::sync::Arc<dyn Fn(crate::event::Event) + Send + Sync>;

/// Sends an AppBar message to the shell: [`system_shell`] (tests pass a stand-in shell).
#[cfg(target_os = "windows")]
type Shell =
    unsafe extern "system" fn(u32, *mut windows_sys::Win32::UI::Shell::APPBARDATA) -> usize;

/// The shell answers every AppBar message it handles with nonzero; zero means no shell window
/// (`Shell_TrayWnd`) took it, so the space was not reserved.
#[cfg(target_os = "windows")]
fn shell_refused(message: &str) -> String {
    format!(
        "SHAppBarMessage({message}) got no answer from the shell (Shell_TrayWnd): the screen space was not reserved"
    )
}

#[cfg(target_os = "windows")]
mod shell_tray;
#[cfg(target_os = "windows")]
use shell_tray::{system_shell, system_shell_answer};
#[cfg(target_os = "windows")]
mod taskbar_state;
#[cfg(all(test, target_os = "windows"))]
use shell_tray::{AppBarCommand, AppBarData3264, CopyData, answer_past, send_to_tray, tray_behind};

/// Windows registered as AppBars, so they stay docked and are released when they close.
#[cfg(target_os = "windows")]
static APP_BARS: std::sync::Mutex<Vec<AppBar>> = std::sync::Mutex::new(Vec::new());
/// The AppBar notification message (ABN_*), handled by the subclass below.
#[cfg(target_os = "windows")]
const APP_BAR_MESSAGE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 0x0a5b;
#[cfg(target_os = "windows")]
const APP_BAR_SUBCLASS: usize = 0x7a1e;

#[cfg(target_os = "windows")]
fn app_bars() -> std::sync::MutexGuard<'static, Vec<AppBar>> {
    APP_BARS.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Docks the window as an AppBar on `edge`, `size` logical px thick (Windows), reserving the
/// space, with the window `overlap` logical px past it; `None` gives the space back
/// ([`undock_app_bar`]).
#[cfg(target_os = "windows")]
pub(crate) fn app_bar(
    window: &Window,
    edge: Option<AppBarEdge>,
    size: f64,
    overlap: f64,
) -> Result<(), String> {
    let hwnd = hwnd(window).ok_or("no Win32 window handle")?;
    let Some(edge) = edge else {
        return undock_app_bar(hwnd as usize);
    };
    if !size.is_finite() || size <= 0.0 {
        return Err("appBar size must be a positive number".into());
    }
    if !overlap.is_finite() || overlap < 0.0 {
        return Err("appBar overlap must be a number of 0 or more".into());
    }
    let scale = window.scale_factor();
    let thickness = (size * scale).round().max(1.0) as i32;
    let overlap = (overlap * scale).round() as i32;
    set_app_bar(hwnd, edge, thickness, overlap, system_shell)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn horizontal(edge: AppBarEdge) -> bool {
    matches!(edge, AppBarEdge::Top | AppBarEdge::Bottom)
}

/// Registers `hwnd` with `shell` (first time) and docks it on `edge`, `thickness` px thick and the
/// window `overlap` px past that. A bar the shell does not dock goes back to how it was: a new one
/// is unregistered again, so a failed call leaves nothing behind, and one registered only for the
/// shell's notifications stays so.
#[cfg(target_os = "windows")]
fn set_app_bar(
    hwnd: windows_sys::Win32::Foundation::HWND,
    edge: AppBarEdge,
    thickness: i32,
    overlap: i32,
    shell: Shell,
) -> Result<(), String> {
    let was_docked = app_bars()
        .iter()
        .find(|bar| bar.hwnd == hwnd as usize)
        .map(|bar| bar.docked);
    if was_docked.is_none() {
        if !register_app_bar(hwnd, shell) {
            return Err(shell_refused("ABM_NEW"));
        }
        keep_app_bar(hwnd, shell, None);
    }
    if let Some(bar) = app_bars().iter_mut().find(|bar| bar.hwnd == hwnd as usize) {
        // A stretch along a top edge means nothing on a side edge.
        if !bar.docked || horizontal(bar.edge) != horizontal(edge) {
            bar.span = None;
        }
        bar.docked = true;
        bar.monitor = 0;
        bar.edge = edge;
        bar.thickness = thickness;
        bar.overlap = overlap;
    }
    let docked = dock(hwnd);
    if docked.is_err() && was_docked != Some(true) {
        let _ = undock_app_bar(hwnd as usize);
    }
    docked
}

/// Registers `hwnd` with `shell` as an AppBar that reserves nothing yet (`ABM_NEW`); false when
/// the shell did not take it.
#[cfg(target_os = "windows")]
fn register_app_bar(hwnd: windows_sys::Win32::Foundation::HWND, shell: Shell) -> bool {
    use windows_sys::Win32::UI::Shell::{ABM_NEW, APPBARDATA};
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    data.uCallbackMessage = APP_BAR_MESSAGE;
    unsafe { shell(ABM_NEW, &mut data) != 0 }
}

/// Keeps `hwnd` as an AppBar of `shell`, not docked yet: [`app_bar_proc`] handles the shell's
/// notifications and registers it again with a shell that (re)starts.
#[cfg(target_os = "windows")]
fn keep_app_bar(
    hwnd: windows_sys::Win32::Foundation::HWND,
    shell: Shell,
    listener: Option<AppBarListener>,
) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    app_bars().push(AppBar {
        hwnd: hwnd as usize,
        docked: false,
        edge: AppBarEdge::Top,
        thickness: 0,
        overlap: 0,
        span: None,
        monitor: 0,
        rect: [0; 4],
        shell,
        listener,
    });
    allow_shell_message(hwnd, taskbar_created());
    allow_shell_message(hwnd, APP_BAR_MESSAGE);
    unsafe { SetWindowSubclass(hwnd, Some(app_bar_proc), APP_BAR_SUBCLASS, 0) };
}

/// `appBarEvents`: the shell's notifications to the window's AppBar go to `listener` (`None`
/// stops them). The shell tells only AppBars, so a window that is not one registers as an AppBar
/// that reserves no space, unregistered again as they stop (or the window closes).
#[cfg(target_os = "windows")]
pub(crate) fn app_bar_events(
    window: &Window,
    listener: Option<AppBarListener>,
) -> Result<(), String> {
    let hwnd = hwnd(window).ok_or("no Win32 window handle")?;
    set_app_bar_listener(hwnd, listener, system_shell)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn app_bar_events(_: &Window, listener: Option<AppBarListener>) -> Result<(), String> {
    match listener {
        None => Ok(()),
        Some(_) => Err("AppBar notifications are supported on Windows only".into()),
    }
}

#[cfg(target_os = "windows")]
fn set_app_bar_listener(
    hwnd: windows_sys::Win32::Foundation::HWND,
    listener: Option<AppBarListener>,
    shell: Shell,
) -> Result<(), String> {
    let mut bars = app_bars();
    if let Some(bar) = bars.iter_mut().find(|bar| bar.hwnd == hwnd as usize) {
        let let_go = listener.is_none() && !bar.docked;
        bar.listener = listener;
        drop(bars);
        if let_go {
            release_app_bar(hwnd as usize);
        }
        return Ok(());
    }
    drop(bars);
    let Some(listener) = listener else {
        return Ok(());
    };
    // Kept without a shell too (the app started before the taskbar, Explorer restarting), so the
    // shell's `TaskbarCreated` gets it registered.
    let registered = register_app_bar(hwnd, shell);
    keep_app_bar(hwnd, shell, Some(listener));
    if registered {
        Ok(())
    } else {
        Err("SHAppBarMessage(ABM_NEW) got no answer from the shell (Shell_TrayWnd): no AppBar notifications will come until it starts".into())
    }
}

/// Gives the space the AppBar `hwnd` reserved back (`appBar(null)`; no-op for other windows): a
/// bar the app listens to stays registered for the shell's notifications, others are released.
#[cfg(target_os = "windows")]
fn undock_app_bar(hwnd: usize) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{ABM_NEW, ABM_REMOVE, APPBARDATA};
    let Some((docked, listening, shell)) = app_bars()
        .iter()
        .find(|bar| bar.hwnd == hwnd)
        .map(|bar| (bar.docked, bar.listener.is_some(), bar.shell))
    else {
        return Ok(());
    };
    if !listening {
        release_app_bar(hwnd);
        return Ok(());
    }
    if !docked {
        return Ok(());
    }
    if let Some(bar) = app_bars().iter_mut().find(|bar| bar.hwnd == hwnd) {
        bar.docked = false;
        bar.span = None;
        bar.monitor = 0;
        bar.rect = [0; 4];
    }
    // The shell gives the space back only as it lets the bar go: register it again, reserving none.
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe { shell(ABM_REMOVE, &mut data) };
    data.uCallbackMessage = APP_BAR_MESSAGE;
    if unsafe { shell(ABM_NEW, &mut data) } == 0 {
        return Err(
            "SHAppBarMessage(ABM_NEW) got no answer from the shell (Shell_TrayWnd): no AppBar notifications will come until it restarts"
                .into(),
        );
    }
    Ok(())
}

/// Answers `taskbarState` with the taskbar's auto-hide and always-on-top state, set first where
/// `auto_hide` or `always_on_top` is given: asked of the shell's `Shell_TrayWnd` (past one the
/// app hosts) on a thread of its own, where `answered` gets the event.
#[cfg(target_os = "windows")]
pub(crate) fn taskbar_state(
    window: Option<&Window>,
    request_id: String,
    auto_hide: Option<bool>,
    always_on_top: Option<bool>,
    answered: impl FnOnce(crate::event::Event) + Send + 'static,
) {
    let hwnd = window.and_then(hwnd).map_or(0, |hwnd| hwnd as usize);
    taskbar_state::request(
        system_shell_answer,
        hwnd,
        [auto_hide, always_on_top],
        move |state| {
            let (auto_hide, always_on_top, error) = match state {
                Ok(state) => (state.auto_hide, state.always_on_top, None),
                Err(message) => (false, false, Some(message)),
            };
            answered(crate::event::Event::TaskbarState(
                crate::event::TaskbarStateAnswer {
                    always_on_top,
                    auto_hide,
                    error,
                    request_id,
                    supported: true,
                },
            ));
        },
    );
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn taskbar_state(
    _: Option<&Window>,
    request_id: String,
    _: Option<bool>,
    _: Option<bool>,
    answered: impl FnOnce(crate::event::Event) + Send + 'static,
) {
    answered(crate::event::Event::TaskbarState(
        crate::event::TaskbarStateAnswer {
            always_on_top: false,
            auto_hide: false,
            error: Some("the taskbar state is supported on Windows only".into()),
            request_id,
            supported: false,
        },
    ));
}

/// `setBounds` on a docked AppBar (`None` for other windows): the bounds (physical px, or logical
/// px scaled by the window's factor) pick the monitor, the thickness (less `overlap`) and the
/// stretch of the edge the window covers, and the bar re-docks through the shell, so the reserved
/// space follows instead of the window leaving it.
#[cfg(target_os = "windows")]
pub(crate) fn app_bar_bounds(
    window: &Window,
    [x, y, width, height]: [Option<f64>; 4],
    physical: bool,
) -> Option<Result<(), String>> {
    let hwnd = hwnd(window)?;
    if !app_bars()
        .iter()
        .any(|bar| bar.hwnd == hwnd as usize && bar.docked)
    {
        return None;
    }
    let scale = if physical { 1.0 } else { window.scale_factor() };
    let px = |value: Option<f64>| {
        value
            .filter(|value| value.is_finite())
            .map(|value| (value * scale).round() as i32)
    };
    let size = |value: Option<f64>| px(value).filter(|value| *value > 0);
    Some(move_app_bar(
        hwnd,
        [px(x), px(y), size(width), size(height)],
    ))
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn app_bar_bounds(
    _: &Window,
    _: [Option<f64>; 4],
    _: bool,
) -> Option<Result<(), String>> {
    None
}

/// Re-docks the AppBar `hwnd` for these window bounds (physical px; `None` keeps the window's).
#[cfg(target_os = "windows")]
fn move_app_bar(
    hwnd: windows_sys::Win32::Foundation::HWND,
    [x, y, width, height]: [Option<i32>; 4],
) -> Result<(), String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut current: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut current) } == 0 {
        return Err(format!(
            "GetWindowRect failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let left = x.unwrap_or(current.left);
    let top = y.unwrap_or(current.top);
    let target = RECT {
        left,
        top,
        right: left + width.unwrap_or(current.right - current.left),
        bottom: top + height.unwrap_or(current.bottom - current.top),
    };
    if let Some(bar) = app_bars().iter_mut().find(|bar| bar.hwnd == hwnd as usize) {
        let across = horizontal(bar.edge);
        let size = if across {
            target.bottom - target.top
        } else {
            target.right - target.left
        };
        bar.thickness = (size - bar.overlap).max(1);
        if across && (x.is_some() || width.is_some()) {
            bar.span = Some((target.left, target.right));
        }
        if !across && (y.is_some() || height.is_some()) {
            bar.span = Some((target.top, target.bottom));
        }
        if x.is_some() || y.is_some() {
            bar.monitor = unsafe { MonitorFromRect(&target, MONITOR_DEFAULTTONEAREST) } as usize;
        }
    }
    dock(hwnd)
}

/// Asks the shell for the bar's rectangle on its monitor, reserves it and moves the window there
/// (`overlap` px past it, over `span` of the edge).
#[cfg(target_os = "windows")]
fn dock(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(), String> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::Shell::{
        ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_QUERYPOS, ABM_SETPOS, APPBARDATA,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let Some(bar) = app_bars()
        .iter()
        .find(|bar| bar.hwnd == hwnd as usize && bar.docked)
        .cloned()
    else {
        return Ok(());
    };
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // The monitor `setBounds` chose, while it exists (a display change replaces every handle).
    if bar.monitor == 0 || unsafe { GetMonitorInfoW(bar.monitor as HMONITOR, &mut info) } == 0 {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return Err("GetMonitorInfoW failed".into());
        }
    }
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    data.uEdge = match bar.edge {
        AppBarEdge::Top => ABE_TOP,
        AppBarEdge::Bottom => ABE_BOTTOM,
        AppBarEdge::Left => ABE_LEFT,
        AppBarEdge::Right => ABE_RIGHT,
    };
    data.rc = info.rcMonitor;
    fit_app_bar(&mut data.rc, bar.edge, bar.thickness);
    if unsafe { (bar.shell)(ABM_QUERYPOS, &mut data) } == 0 {
        return Err(shell_refused("ABM_QUERYPOS"));
    }
    // The shell moved the proposed edge out of other AppBars and the taskbar: keep the thickness.
    fit_app_bar(&mut data.rc, bar.edge, bar.thickness);
    if unsafe { (bar.shell)(ABM_SETPOS, &mut data) } == 0 {
        return Err(shell_refused("ABM_SETPOS"));
    }
    let rc = bar_window(data.rc, &bar);
    if let Some(stored) = app_bars()
        .iter_mut()
        .find(|stored| stored.hwnd == hwnd as usize)
    {
        stored.rect = [rc.left, rc.top, rc.right, rc.bottom];
    }
    if unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    } == 0
    {
        return Err(format!(
            "SetWindowPos failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// The window of a bar the shell reserved `reserved` for: `overlap` px further into the screen,
/// cut to its `span` of the edge (kept inside the reserved strip's length).
#[cfg(target_os = "windows")]
fn bar_window(
    mut rc: windows_sys::Win32::Foundation::RECT,
    bar: &AppBar,
) -> windows_sys::Win32::Foundation::RECT {
    let overlap = bar.overlap.max(0);
    match bar.edge {
        AppBarEdge::Top => rc.bottom += overlap,
        AppBarEdge::Bottom => rc.top -= overlap,
        AppBarEdge::Left => rc.right += overlap,
        AppBarEdge::Right => rc.left -= overlap,
    }
    if let Some((start, end)) = bar.span {
        let (low, high) = if horizontal(bar.edge) {
            (&mut rc.left, &mut rc.right)
        } else {
            (&mut rc.top, &mut rc.bottom)
        };
        let length = (end - start).clamp(1, (*high - *low).max(1));
        let start = start.min(*high - length).max(*low);
        (*low, *high) = (start, start + length);
    }
    rc
}

/// Keeps a docked AppBar where the shell put it: the work-area change that reserving the space
/// starts moves windows around (this one too), and the shell asks bars to re-dock (ABN_POSCHANGED)
/// when the taskbar or another bar moves. The shell's notifications go to the bar's listener.
#[cfg(target_os = "windows")]
unsafe extern "system" fn app_bar_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
    _: usize,
    _: usize,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::Shell::{
        ABN_FULLSCREENAPP, ABN_POSCHANGED, ABN_STATECHANGE, ABN_WINDOWARRANGE, DefSubclassProc,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsIconic, SWP_NOMOVE, SWP_NOSIZE, WINDOWPOS, WM_WINDOWPOSCHANGING,
    };
    match message {
        APP_BAR_MESSAGE => {
            let change = match wparam as u32 {
                ABN_POSCHANGED => {
                    let _ = dock(hwnd);
                    AppBarChange::Position
                }
                ABN_STATECHANGE => AppBarChange::TaskbarState,
                ABN_FULLSCREENAPP if lparam != 0 => AppBarChange::FullscreenOpen,
                ABN_FULLSCREENAPP => AppBarChange::FullscreenClose,
                ABN_WINDOWARRANGE if lparam != 0 => AppBarChange::ArrangeStart,
                ABN_WINDOWARRANGE => AppBarChange::ArrangeEnd,
                _ => return unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
            };
            let listener = app_bars()
                .iter()
                .find(|bar| bar.hwnd == hwnd as usize)
                .and_then(|bar| bar.listener.clone());
            if let Some(listener) = listener {
                listener(change.event());
            }
            return 0;
        }
        WM_WINDOWPOSCHANGING if unsafe { IsIconic(hwnd) } == 0 => {
            let rect = app_bars()
                .iter()
                .find(|bar| bar.hwnd == hwnd as usize && bar.rect != [0; 4])
                .map(|bar| bar.rect);
            if let Some([left, top, right, bottom]) = rect {
                let position = lparam as *mut WINDOWPOS;
                unsafe {
                    if (*position).flags & SWP_NOMOVE == 0 {
                        (*position).x = left;
                        (*position).y = top;
                    }
                    if (*position).flags & SWP_NOSIZE == 0 {
                        (*position).cx = right - left;
                        (*position).cy = bottom - top;
                    }
                }
            }
        }
        // Explorer restarted: the new shell knows no AppBars, so register and dock again.
        message if message == taskbar_created() => reregister_app_bar(hwnd),
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// Lets the shell's `message` (`TaskbarCreated`, `TaskbarButtonCreated`, a thumbnail button's
/// `WM_COMMAND`) through to `hwnd` when the app runs elevated: User Interface Privilege Isolation
/// drops the messages Explorer, at a lower integrity level, sends a window of a higher one.
#[cfg(target_os = "windows")]
pub(crate) fn allow_shell_message(hwnd: windows_sys::Win32::Foundation::HWND, message: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ChangeWindowMessageFilterEx, MSGFLT_ALLOW};
    unsafe { ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, std::ptr::null_mut()) };
}

/// The message Explorer broadcasts to top-level windows when its taskbar is (re)created.
#[cfg(target_os = "windows")]
fn taskbar_created() -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
    static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MESSAGE.get_or_init(|| {
        let name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

/// Registers a docked bar with a new shell (`ABM_NEW`) and docks it again where it was.
#[cfg(target_os = "windows")]
fn reregister_app_bar(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::Shell::{ABM_NEW, APPBARDATA};
    let Some(shell) = app_bars()
        .iter()
        .find(|bar| bar.hwnd == hwnd as usize)
        .map(|bar| bar.shell)
    else {
        return;
    };
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    data.uCallbackMessage = APP_BAR_MESSAGE;
    if unsafe { shell(ABM_NEW, &mut data) } != 0 {
        let _ = dock(hwnd);
    }
}

#[cfg(target_os = "windows")]
fn fit_app_bar(rc: &mut windows_sys::Win32::Foundation::RECT, edge: AppBarEdge, thickness: i32) {
    match edge {
        AppBarEdge::Top => rc.bottom = rc.top + thickness,
        AppBarEdge::Bottom => rc.top = rc.bottom - thickness,
        AppBarEdge::Left => rc.right = rc.left + thickness,
        AppBarEdge::Right => rc.left = rc.right - thickness,
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn app_bar(_: &Window, edge: Option<AppBarEdge>, _: f64, _: f64) -> Result<(), String> {
    match edge {
        None => Ok(()),
        Some(_) => Err("appBar is supported on Windows only".into()),
    }
}

/// Gives the reserved screen space of this AppBar back (no-op for other windows).
#[cfg(target_os = "windows")]
fn release_app_bar(hwnd: usize) {
    use windows_sys::Win32::UI::Shell::{ABM_REMOVE, APPBARDATA, RemoveWindowSubclass};
    let shell = {
        let mut bars = app_bars();
        let Some(index) = bars.iter().position(|bar| bar.hwnd == hwnd) else {
            return;
        };
        bars.remove(index).shell
    };
    let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    unsafe { RemoveWindowSubclass(hwnd, Some(app_bar_proc), APP_BAR_SUBCLASS) };
    let mut data: APPBARDATA = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<APPBARDATA>() as u32;
    data.hWnd = hwnd;
    unsafe { shell(ABM_REMOVE, &mut data) };
}

#[cfg(all(test, target_os = "windows"))]
mod app_bar_tests;

/// Asks for a redraw of the window, if it is still open, from any thread. Off the main thread,
/// winit on macOS runs the request on the main thread and waits for it, which never happens
/// while the main thread waits for the caller (a renderer joining its raster thread): there it
/// goes on the main queue instead, which the window's loop runs.
pub(crate) fn request_redraw(window: &std::sync::Weak<Window>) {
    #[cfg(target_os = "macos")]
    if unsafe { libc::pthread_main_np() } == 0 {
        let window = window.clone();
        dispatch2::DispatchQueue::main().exec_async(move || request_redraw(&window));
        return;
    }
    if let Some(window) = window.upgrade() {
        window.request_redraw();
    }
}

/// Releases the window's AppBar, if it is one; call before the window goes away.
pub(crate) fn release_window(window: &Window) {
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = hwnd(window) {
        release_app_bar(hwnd as usize);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

mod screens;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub(crate) use screens::screens_maybe_changed;
pub(crate) use screens::{display_generation, screens, screens_change, work_area};
