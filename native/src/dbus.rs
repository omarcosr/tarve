//! The session bus for requests answered off the event loop (the file manager, the keyring, the
//! icon theme setting, the media players): a connection per request.
use std::time::Duration;

/// libdbus's default reply timeout: neither the bus nor zbus ends a call no one answers, so a
/// service that holds its name but never answers holds a request no longer.
pub(crate) const REPLY_TIMEOUT: Duration = Duration::from_secs(25);

/// The session names a bus: `$DBUS_SESSION_BUS_ADDRESS`, else the systemd user bus
/// `$XDG_RUNTIME_DIR/bus` (where zbus looks too). Without one (a console or SSH login) no
/// session service exists to ask.
pub(crate) fn session_bus_configured() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|address| !address.is_empty())
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| std::path::Path::new(&dir).join("bus").exists())
}

/// Tests that own names on the session bus (a fake file manager, keyring or player) run only on
/// the private bus scripts/test-linux-session-bus.sh starts, never on the user's.
#[cfg(test)]
pub(crate) fn assert_private_bus() {
    assert!(
        std::env::var_os("TARVE_SESSION_BUS_TEST").is_some(),
        "run by scripts/test-linux-session-bus.sh, on a private session bus"
    );
}

/// A connection to the session bus whose method calls end after [`REPLY_TIMEOUT`]; a bus that
/// takes longer to complete the handshake is an error too (zbus waits for it forever).
pub(crate) async fn session() -> zbus::Result<zbus::Connection> {
    session_with(zbus::connection::Builder::session()?).await
}

/// [`session`] from `builder` (a name to own, objects to serve).
pub(crate) async fn session_with(
    builder: zbus::connection::Builder<'_>,
) -> zbus::Result<zbus::Connection> {
    let connect = builder.method_timeout(REPLY_TIMEOUT).build();
    let timeout = async {
        async_io::Timer::after(REPLY_TIMEOUT).await;
        Err(zbus::Error::Failure(format!(
            "the session bus did not answer in {} s",
            REPLY_TIMEOUT.as_secs()
        )))
    };
    futures_lite::future::or(connect, timeout).await
}
