//! Linux's proxy settings, from the XDG desktop portal's `org.freedesktop.portal.ProxyResolver`:
//! the desktop resolves each URL by its settings (GNOME's, KDE's through libproxy), a
//! configuration script (PAC) included. Without a session bus or a portal, connections go to the
//! host; a portal that fails to answer fails the request, as GLib's resolver does. The session
//! bus is connected with the first lookup.
use super::{Answer, Hop, Origin};
use std::sync::OnceLock;
use std::time::Duration;
use ureq::Proxy;

/// libdbus's default reply timeout, which GLib's portal resolver waits too: a portal that holds
/// the name but never answers holds a lookup no longer.
const REPLY_TIMEOUT: Duration = Duration::from_secs(25);

pub(super) fn lookup(origin: &Origin) -> Answer {
    let Some(connection) = connection() else {
        return Ok(vec![Hop::Direct]);
    };
    Ok(
        async_io::block_on(ask(connection, &origin.url))?.map_or_else(
            || vec![Hop::Direct],
            |uris| uris.iter().filter_map(|uri| hop(uri)).collect(),
        ),
    )
}

fn connection() -> Option<&'static zbus::Connection> {
    static CONNECTION: OnceLock<Option<zbus::Connection>> = OnceLock::new();
    CONNECTION
        .get_or_init(|| async_io::block_on(zbus::Connection::session()).ok())
        .as_ref()
}

/// The portal's proxies for `url`, most preferred first; none when the bus has no proxy resolver
/// portal.
async fn ask(connection: &zbus::Connection, url: &str) -> Result<Option<Vec<String>>, String> {
    let reply = async {
        let message = match connection
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.ProxyResolver"),
                "Lookup",
                &(url,),
            )
            .await
        {
            Ok(message) => message,
            Err(zbus::Error::MethodError(name, _, _)) if no_portal(name.as_str()) => {
                return Ok(None);
            }
            Err(error) => return Err(format!("the proxy resolver portal failed: {error}")),
        };
        message
            .body()
            .deserialize::<Vec<String>>()
            .map(Some)
            .map_err(|error| format!("the proxy resolver portal's answer: {error}"))
    };
    // Neither the session bus nor zbus ends a call that no one answers.
    let timeout = async {
        async_io::Timer::after(REPLY_TIMEOUT).await;
        Err("the proxy resolver portal did not answer".to_string())
    };
    futures_lite::future::or(reply, timeout).await
}

/// The bus's answer when no portal serves proxy lookups: no portal holds or can start for the
/// name, or the one there lacks the interface.
fn no_portal(error: &str) -> bool {
    matches!(
        error,
        "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.UnknownObject"
            | "org.freedesktop.DBus.Error.UnknownInterface"
            | "org.freedesktop.DBus.Error.UnknownMethod"
    )
}

/// One of the portal's answers: `direct://`, or a proxy URI as GLib writes it (`http://`,
/// `https://`, `socks://`, `socks4://`, `socks4a://`, `socks5://`, credentials percent-encoded,
/// which ureq decodes). GLib sends a SOCKS5 proxy the host's name, so `socks` and `socks5`
/// resolve there (ureq's `socks5h`).
pub(super) fn hop(uri: &str) -> Option<Hop> {
    let (scheme, rest) = uri.split_once("://")?;
    if scheme.eq_ignore_ascii_case("direct") {
        return Some(Hop::Direct);
    }
    let uri = if scheme.eq_ignore_ascii_case("socks") || scheme.eq_ignore_ascii_case("socks5") {
        format!("socks5h://{rest}")
    } else {
        uri.to_string()
    };
    Proxy::new(&uri).ok().map(Hop::Proxy)
}
