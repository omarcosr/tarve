//! The X11 listener: a connection of its own, made and waited on by a thread of its own, that
//! selects XFixes selection notifications on CLIPBOARD for a window it made. Each one is a change:
//! a new owner (a copy, in this app or another), or the owner gone (its window or client).
use super::{Changed, Ended};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::errors::ConnectionError;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;

pub(crate) struct Listener {
    phase: Arc<Mutex<Phase>>,
    thread: Option<JoinHandle<()>>,
}

/// Where the listener's thread is. `Drop` and the thread change it under its lock, so the thread
/// starts waiting for events only if it was not told to stop, and a stop message is sent only
/// once it waits for one.
enum Phase {
    Connecting,
    /// Waiting for events on the connection, until `Drop`'s message to the window.
    Listening(Arc<RustConnection>, Window),
    Stopped,
}

fn fail(error: impl std::fmt::Display) -> String {
    format!("clipboard watch: {error}")
}

/// Starts the thread, which connects to the display (`DISPLAY`: X11, or XWayland on Wayland) and
/// listens; `ended` says why when it cannot connect, or its connection breaks.
pub(crate) fn start(changed: Changed, ended: Ended) -> Result<Listener, String> {
    let phase = Arc::new(Mutex::new(Phase::Connecting));
    let shared = phase.clone();
    let thread = std::thread::Builder::new()
        .name("tarve-clipboard-watch".into())
        .spawn(move || {
            let (connection, window) = match connect() {
                Ok((connection, window)) => (Arc::new(connection), window),
                Err(error) => return ended(error),
            };
            {
                let mut phase = shared.lock().unwrap_or_else(PoisonError::into_inner);
                if matches!(*phase, Phase::Stopped) {
                    return;
                }
                *phase = Phase::Listening(connection.clone(), window);
            }
            if let Err(error) = serve(|| connection.wait_for_event(), window, &*changed) {
                ended(fail(error));
            }
        })
        .map_err(fail)?;
    Ok(Listener {
        phase,
        thread: Some(thread),
    })
}

/// A connection whose `window` gets CLIPBOARD's selection notifications.
fn connect() -> Result<(RustConnection, Window), String> {
    let (connection, screen) = RustConnection::connect(None).map_err(fail)?;
    if connection
        .extension_information(x11rb::protocol::xfixes::X11_EXTENSION_NAME)
        .map_err(fail)?
        .is_none()
    {
        return Err(fail("the X server has no XFixes extension"));
    }
    // XFixes takes no request before the version is agreed on; selection notifications are 2.0.
    connection
        .xfixes_query_version(5, 0)
        .map_err(fail)?
        .reply()
        .map_err(fail)?;
    let root = connection
        .setup()
        .roots
        .get(screen)
        .ok_or_else(|| fail("no X11 screen"))?
        .root;
    let window = connection.generate_id().map_err(fail)?;
    connection
        .create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )
        .map_err(fail)?;
    let clipboard = connection
        .intern_atom(false, b"CLIPBOARD")
        .map_err(fail)?
        .reply()
        .map_err(fail)?
        .atom;
    connection
        .xfixes_select_selection_input(
            window,
            clipboard,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )
        .map_err(fail)?;
    connection.flush().map_err(fail)?;
    Ok((connection, window))
}

/// Calls `changed` for each selection notification `next` gives, until the stop message `Drop`
/// sends `window`; the connection's error when it breaks first.
fn serve(
    mut next: impl FnMut() -> Result<Event, ConnectionError>,
    window: Window,
    changed: &dyn Fn(),
) -> Result<(), ConnectionError> {
    loop {
        match next()? {
            Event::XfixesSelectionNotify(_) => changed(),
            Event::ClientMessage(message) if message.window == window => return Ok(()),
            _ => {}
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let phase = std::mem::replace(
            &mut *self.phase.lock().unwrap_or_else(PoisonError::into_inner),
            Phase::Stopped,
        );
        // Still connecting (which may take long): the thread ends once connected, unwaited for.
        let Phase::Listening(connection, window) = phase else {
            return;
        };
        // To the client that made the window (no event mask): this listener's thread. A message
        // that cannot be sent means a broken connection, which ends the thread.
        let stop = ClientMessageEvent::new(32, window, AtomEnum::NONE, [0u32; 5]);
        let _ = connection.send_event(false, window, EventMask::NO_EVENT, stop);
        let _ = connection.flush();
        // Dropped on its own thread when it reported its end (`Ended`): that thread is ending.
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xfixes::{SelectionEvent, SelectionNotifyEvent};

    fn notify(subtype: SelectionEvent) -> Event {
        Event::XfixesSelectionNotify(SelectionNotifyEvent {
            response_type: 0,
            subtype,
            sequence: 0,
            window: 7,
            owner: 9,
            selection: 1,
            timestamp: 0,
            selection_timestamp: 0,
        })
    }

    #[test]
    fn selection_notifications_are_changes_until_the_stop_message() {
        let mut events = vec![
            notify(SelectionEvent::SET_SELECTION_OWNER),
            Event::ClientMessage(ClientMessageEvent::new(32, 8, AtomEnum::NONE, [0u32; 5])),
            notify(SelectionEvent::SELECTION_CLIENT_CLOSE),
            Event::ClientMessage(ClientMessageEvent::new(32, 7, AtomEnum::NONE, [0u32; 5])),
            notify(SelectionEvent::SET_SELECTION_OWNER),
        ]
        .into_iter();
        let changes = std::cell::Cell::new(0);
        let served = serve(|| Ok(events.next().unwrap()), 7, &|| {
            changes.set(changes.get() + 1)
        });
        assert!(served.is_ok());
        // The message to another window is no stop; the one after the stop is never read.
        assert_eq!(changes.get(), 2);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn a_broken_connection_ends_serving_with_its_error() {
        let mut events = vec![Ok(notify(SelectionEvent::SET_SELECTION_OWNER))].into_iter();
        let changes = std::cell::Cell::new(0);
        let served = serve(
            || events.next().unwrap_or(Err(ConnectionError::UnknownError)),
            7,
            &|| changes.set(changes.get() + 1),
        );
        assert!(matches!(served, Err(ConnectionError::UnknownError)));
        assert_eq!(changes.get(), 1);
    }
}
