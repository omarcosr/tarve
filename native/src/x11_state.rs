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
    if options.modal && options.owner.is_some() {
        states.push("_NET_WM_STATE_MODAL");
    }
    states
}

fn atom(connection: &RustConnection, name: &str) -> Result<u32, String> {
    Ok(connection
        .intern_atom(false, name.as_bytes())
        .map_err(|error| error.to_string())?
        .reply()
        .map_err(|error| error.to_string())?
        .atom)
}

/// On every workspace (`allWorkspaces`): `_NET_WM_STATE_STICKY` and `_NET_WM_DESKTOP`
/// 0xFFFFFFFF, written on a window the window manager does not manage yet (withdrawn: never
/// mapped) and asked of the window manager (EWMH client messages) once it does, minimized
/// (iconic, so unmapped) too.
pub(crate) fn set_sticky(window: &Window, on: bool) -> Result<(), String> {
    let Some(id) = x11_id(window)? else {
        return if on {
            Err("allWorkspaces is not supported on Wayland: the compositor decides which workspaces show a window".into())
        } else {
            Ok(())
        };
    };
    let (connection, screen) = RustConnection::connect(None).map_err(|error| error.to_string())?;
    let root = x11rb::connection::Connection::setup(&connection).roots[screen].root;
    set_sticky_on(&connection, root, id, on)
}

/// `set_sticky` for window `id` of the screen whose root window is `root`.
pub(crate) fn set_sticky_on(
    connection: &RustConnection,
    root: u32,
    id: u32,
    on: bool,
) -> Result<(), String> {
    use x11rb::protocol::xproto::{ClientMessageEvent, EventMask};
    let state = atom(connection, "_NET_WM_STATE")?;
    let sticky = atom(connection, "_NET_WM_STATE_STICKY")?;
    let desktop = atom(connection, "_NET_WM_DESKTOP")?;
    let wm_state = atom(connection, "WM_STATE")?;
    let error = |error: x11rb::errors::ConnectionError| error.to_string();
    let reply_error = |error: x11rb::errors::ReplyError| error.to_string();
    // ICCCM `WM_STATE`, which the window manager sets as it manages the window: absent or 0
    // (WithdrawnState) until then, 3 (IconicState) while it is minimized and unmapped.
    let withdrawn = connection
        .get_property(false, id, wm_state, wm_state, 0, 1)
        .map_err(error)?
        .reply()
        .map_err(reply_error)?
        .value32()
        .and_then(|mut values| values.next())
        .is_none_or(|value| value == 0);
    if withdrawn {
        let states: Vec<u32> = connection
            .get_property(false, id, state, AtomEnum::ATOM, 0, 1024)
            .map_err(error)?
            .reply()
            .map_err(reply_error)?
            .value32()
            .map(|values| values.filter(|value| *value != sticky).collect())
            .unwrap_or_default();
        let states = if on {
            [states, vec![sticky]].concat()
        } else {
            states
        };
        connection
            .change_property32(PropMode::REPLACE, id, state, AtomEnum::ATOM, &states)
            .map_err(error)?;
        if on {
            connection
                .change_property32(
                    PropMode::REPLACE,
                    id,
                    desktop,
                    AtomEnum::CARDINAL,
                    &[u32::MAX],
                )
                .map_err(error)?;
        } else {
            connection.delete_property(id, desktop).map_err(error)?;
        }
    } else {
        // The current workspace for a window leaving every one.
        let current = if on {
            u32::MAX
        } else {
            connection
                .get_property(
                    false,
                    root,
                    atom(connection, "_NET_CURRENT_DESKTOP")?,
                    AtomEnum::CARDINAL,
                    0,
                    1,
                )
                .map_err(error)?
                .reply()
                .ok()
                .and_then(|reply| reply.value32().and_then(|mut values| values.next()))
                .unwrap_or(0)
        };
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        // `_NET_WM_STATE`: 1 adds, 0 removes; source 1 is an application.
        let message = ClientMessageEvent::new(32, id, state, [u32::from(on), sticky, 0, 1, 0]);
        connection
            .send_event(false, root, mask, message)
            .map_err(error)?;
        let message = ClientMessageEvent::new(32, id, desktop, [current, 1, 0, 0, 0]);
        connection
            .send_event(false, root, mask, message)
            .map_err(error)?;
    }
    // Wait for the server to take them: `set_sticky`'s connection closes right after.
    connection.sync().map_err(|error| error.to_string())
}

/// The work area of the current workspace (`_NET_WORKAREA`; x, y, width, height in screen px):
/// the screen less the panels and docks. `None` without an X server or a window manager that
/// says.
pub(crate) fn work_area() -> Option<[i32; 4]> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = x11rb::connection::Connection::setup(&connection)
        .roots
        .get(screen)?
        .root;
    let cardinals = |name: &str| -> Option<Vec<u32>> {
        let property = atom(&connection, name).ok()?;
        let reply = connection
            .get_property(false, root, property, AtomEnum::CARDINAL, 0, 1024)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect())
    };
    let current = cardinals("_NET_CURRENT_DESKTOP")
        .and_then(|values| values.first().copied())
        .unwrap_or(0) as usize;
    let areas = cardinals("_NET_WORKAREA")?;
    let area = areas.get(current * 4..current * 4 + 4)?;
    Some([
        area[0] as i32,
        area[1] as i32,
        area[2] as i32,
        area[3] as i32,
    ])
}

/// The aspect ratio (width / height) the window manager keeps while the user resizes the window
/// (`WM_NORMAL_HINTS` minimum and maximum aspect); `None` takes it off. winit reads the hints
/// back before it changes them, so they stay.
pub(crate) fn set_aspect(window: &Window, ratio: Option<f64>) -> Result<(), String> {
    use x11rb::properties::{AspectRatio, WmSizeHints};
    let Some(id) = x11_id(window)? else {
        return match ratio {
            Some(_) => Err("aspectRatio is not supported on Wayland: the compositor sizes the window and no protocol asks it for a ratio".into()),
            None => Ok(()),
        };
    };
    let (connection, _) = RustConnection::connect(None).map_err(|error| error.to_string())?;
    let mut hints = WmSizeHints::get_normal_hints(&connection, id)
        .map_err(|error| error.to_string())?
        .reply()
        .map_err(|error| error.to_string())?
        .unwrap_or_default();
    hints.aspect = ratio.map(|ratio| {
        let ratio = AspectRatio::new((ratio * 10_000.0).round() as i32, 10_000);
        (ratio, ratio)
    });
    hints
        .set_normal_hints(&connection, id)
        .map_err(|error| error.to_string())?
        .check()
        .map_err(|error| error.to_string())
}

/// The window is owned by `owner` (`WM_TRANSIENT_FOR`): window managers keep it above its owner
/// and minimize it with it.
pub(crate) fn set_transient_for(window: &Window, owner: u32) -> Result<(), String> {
    let Some(id) = x11_id(window)? else {
        return Err("an owned window is not supported on Wayland".into());
    };
    let (connection, _) = RustConnection::connect(None).map_err(|error| error.to_string())?;
    connection
        .change_property32(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_TRANSIENT_FOR,
            AtomEnum::WINDOW,
            &[owner],
        )
        .map_err(|error| error.to_string())?
        .check()
        .map_err(|error| error.to_string())
}

/// Calls `changed` from a thread of its own whenever the window manager changes the window's
/// `_NET_WM_STATE` or `WM_STATE` (minimized, restored, maximized), until the window is destroyed
/// or `changed` returns false. X11 sends a client every window's events it asked for, on its own
/// connection.
pub(crate) fn watch_state(
    window: &Window,
    changed: impl Fn() -> bool + Send + 'static,
) -> Result<(), String> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask};
    let Some(id) = x11_id(window)? else {
        return Err("not reported on Wayland".into());
    };
    let (connection, _) = RustConnection::connect(None).map_err(|error| error.to_string())?;
    let net_wm_state = atom(&connection, "_NET_WM_STATE")?;
    let wm_state = atom(&connection, "WM_STATE")?;
    connection
        .change_window_attributes(
            id,
            &ChangeWindowAttributesAux::new()
                .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
        )
        .map_err(|error| error.to_string())?
        .check()
        .map_err(|error| error.to_string())?;
    std::thread::Builder::new()
        .name("tarve-x11-window-state".into())
        .spawn(move || {
            while let Ok(event) = connection.wait_for_event() {
                match event {
                    Event::PropertyNotify(event)
                        if event.atom == net_wm_state || event.atom == wm_state =>
                    {
                        if !changed() {
                            break;
                        }
                    }
                    Event::DestroyNotify(_) => break,
                    _ => {}
                }
            }
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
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
