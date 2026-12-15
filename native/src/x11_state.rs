//! Extended window manager hints (EWMH) winit does not expose: skip the
//! taskbar and pager, stay on every workspace. Set on the window's
//! `_NET_WM_STATE` before it is first mapped, which is when window managers
//! read it (later changes go through client messages instead).

use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// Appends `states` (`_NET_WM_STATE_*` atom names) to an unmapped X11 window.
/// Does nothing on Wayland, where these hints do not exist.
pub(crate) fn add_window_states(window: &Window, states: &[&str]) -> Result<(), String> {
    if states.is_empty() {
        return Ok(());
    }
    let handle = window.window_handle().map_err(|error| error.to_string())?;
    let id = match handle.as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Ok(()),
    };
    let (connection, _) = RustConnection::connect(None).map_err(|error| error.to_string())?;
    let intern = |name: &str| -> Result<u32, String> {
        Ok(connection
            .intern_atom(false, name.as_bytes())
            .map_err(|error| error.to_string())?
            .reply()
            .map_err(|error| error.to_string())?
            .atom)
    };
    let property = intern("_NET_WM_STATE")?;
    let atoms = states
        .iter()
        .map(|state| intern(state))
        .collect::<Result<Vec<_>, _>>()?;
    connection
        .change_property32(PropMode::APPEND, id, property, AtomEnum::ATOM, &atoms)
        .map_err(|error| error.to_string())?
        // Wait for the server to apply it: the connection closes right after.
        .check()
        .map_err(|error| error.to_string())
}

/// The `_NET_WM_STATE` atoms for these window options.
pub(crate) fn states_for(options: &crate::protocol::WindowOptions) -> Vec<&'static str> {
    use crate::protocol::WindowLevel;
    let mut states = Vec::new();
    match options.level {
        WindowLevel::AlwaysOnBottom => states.push("_NET_WM_STATE_BELOW"),
        WindowLevel::AlwaysOnTop => states.push("_NET_WM_STATE_ABOVE"),
        WindowLevel::Normal => {}
    }
    if options.skip_taskbar {
        states.extend(["_NET_WM_STATE_SKIP_TASKBAR", "_NET_WM_STATE_SKIP_PAGER"]);
    }
    if options.desktop_widget.is_some() {
        // A widget belongs to the desktop, not to one workspace.
        states.push("_NET_WM_STATE_STICKY");
    }
    states
}

thread_local! {
    /// One connection for pointer reads while files are dragged over a window.
    static POINTER_CONNECTION: std::cell::RefCell<Option<RustConnection>> = const { std::cell::RefCell::new(None) };
}

/// The pointer in physical window coordinates (X11): read from the server, as no
/// motion events reach the window while another client drags files over it. None on
/// Wayland, which has no such query.
pub(crate) fn pointer_in_window(window: &Window) -> Option<(f64, f64)> {
    let handle = window.window_handle().ok()?;
    let id = match handle.as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return None,
    };
    POINTER_CONNECTION.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.is_none() {
            *cell = RustConnection::connect(None)
                .ok()
                .map(|(connection, _)| connection);
        }
        let reply = cell.as_ref()?.query_pointer(id).ok()?.reply();
        match reply {
            Ok(reply) if reply.same_screen => {
                Some((f64::from(reply.win_x), f64::from(reply.win_y)))
            }
            Ok(_) => None,
            Err(_) => {
                // A broken connection is made again on the next read.
                *cell = None;
                None
            }
        }
    })
}

/// The X11 window id, or `None` on Wayland.
fn x11_id(window: &Window) -> Result<Option<u32>, String> {
    let handle = window.window_handle().map_err(|error| error.to_string())?;
    Ok(match handle.as_raw() {
        RawWindowHandle::Xlib(handle) => Some(handle.window as u32),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    })
}

/// Whole-window opacity through `_NET_WM_WINDOW_OPACITY` (read by X11 compositors).
pub(crate) fn set_opacity(window: &Window, opacity: f64) -> Result<(), String> {
    let Some(id) = x11_id(window)? else {
        return Err("window opacity is not supported on Wayland".into());
    };
    let (connection, _) = RustConnection::connect(None).map_err(|error| error.to_string())?;
    let property = connection
        .intern_atom(false, b"_NET_WM_WINDOW_OPACITY")
        .map_err(|error| error.to_string())?
        .reply()
        .map_err(|error| error.to_string())?
        .atom;
    let cookie = if opacity >= 1.0 {
        connection
            .delete_property(id, property)
            .map_err(|error| error.to_string())?
    } else {
        let value = (opacity * f64::from(u32::MAX)).round() as u32;
        connection
            .change_property32(
                PropMode::REPLACE,
                id,
                property,
                AtomEnum::CARDINAL,
                &[value],
            )
            .map_err(|error| error.to_string())?
    };
    cookie.check().map_err(|error| error.to_string())
}

/// The double-click time (ms) and distance (px) the desktop's XSETTINGS manager serves
/// (`Net/DoubleClickTime`, `Net/DoubleClickDistance`); each None where it serves none, or
/// without a manager or a display.
pub(crate) fn double_click_settings() -> (Option<i32>, Option<i32>) {
    let read = || -> Option<Vec<u8>> {
        let (connection, screen) = RustConnection::connect(None).ok()?;
        let intern = |name: &str| {
            Some(
                connection
                    .intern_atom(false, name.as_bytes())
                    .ok()?
                    .reply()
                    .ok()?
                    .atom,
            )
        };
        let selection = intern(&format!("_XSETTINGS_S{screen}"))?;
        let owner = connection
            .get_selection_owner(selection)
            .ok()?
            .reply()
            .ok()?
            .owner;
        if owner == x11rb::NONE {
            return None;
        }
        let property = intern("_XSETTINGS_SETTINGS")?;
        let reply = connection
            .get_property(false, owner, property, AtomEnum::ANY, 0, u32::MAX / 4)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value)
    };
    let Some(settings) = read() else {
        return (None, None);
    };
    (
        crate::xsettings::int_setting(&settings, "Net/DoubleClickTime"),
        crate::xsettings::int_setting(&settings, "Net/DoubleClickDistance"),
    )
}

/// The pointer's position on the X11 screen; `None` on Wayland or without a display.
pub(crate) fn cursor_position() -> Option<(i32, i32)> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = x11rb::connection::Connection::setup(&connection)
        .roots
        .get(screen)?
        .root;
    let reply = connection.query_pointer(root).ok()?.reply().ok()?;
    Some((i32::from(reply.root_x), i32::from(reply.root_y)))
}
