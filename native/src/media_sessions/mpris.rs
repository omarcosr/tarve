//! Other apps' media sessions on Linux: the MPRIS players of the session bus
//! (`org.mpris.MediaPlayer2.<app id>`). Each player's `Metadata` (title, artists, album,
//! length, a `file://` artwork read as bytes), `PlaybackStatus` and `Position`; Play, Pause,
//! PlayPause, Next and Previous where the player says it can (`CanPlay`, …). MPRIS names no
//! player the media keys go to: `current` is false. Following them listens to players coming and
//! going (`NameOwnerChanged`), their property changes and seeks (`Seeked`), and rebuilds the list
//! once a burst of signals goes quiet, as the Windows watcher does.
use super::{
    ArtworkForm, ExternalMediaSession, Listener, MAX_ARTWORK_BYTES, MediaAction, MediaArtwork, kept,
};
use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Instant;
use zbus::zvariant::OwnedValue;

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

/// Artwork read from `file://` URLs, by URL, for the tracks still listed.
type Artwork = HashMap<String, Option<MediaArtwork>>;

/// Every player's session; none without a session bus. Each player's answer can take D-Bus's
/// 25 s: JavaScript asks through `media_sessions::requests`, off its thread.
pub(super) fn sessions(form: ArtworkForm) -> Result<Vec<ExternalMediaSession>, String> {
    if !crate::dbus::session_bus_configured() {
        return Ok(Vec::new());
    }
    async_io::block_on(async {
        let connection = crate::dbus::session()
            .await
            .map_err(|error| format!("media sessions: {error}"))?;
        read(&connection, &mut Artwork::new(), form)
            .await
            .map_err(|error| format!("media sessions: {error}"))
    })
}

/// The players on the bus, by name.
async fn read(
    connection: &zbus::Connection,
    artwork: &mut Artwork,
    form: ArtworkForm,
) -> zbus::Result<Vec<ExternalMediaSession>> {
    let mut names: Vec<String> = zbus::fdo::DBusProxy::new(connection)
        .await?
        .list_names()
        .await?
        .into_iter()
        .map(|name| name.to_string())
        .filter(|name| name.starts_with(PREFIX))
        .collect();
    names.sort();
    let mut list = Vec::with_capacity(names.len());
    let mut shown = Vec::new();
    for name in names {
        // A player leaving between the listing and the read only drops that player.
        if let Ok((session, art)) = describe(connection, &name, artwork, form).await {
            shown.extend(art);
            list.push(session);
        }
    }
    artwork.retain(|url, _| shown.contains(url));
    Ok(list)
}

fn text(value: Option<&OwnedValue>) -> Option<String> {
    value
        .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
        .filter(|text| !text.is_empty())
}

/// A whole number of microseconds as seconds (players send `x`, some `t` or `i`).
fn seconds(value: Option<&OwnedValue>) -> Option<f64> {
    let value = value?.try_clone().ok()?;
    let micros = i64::try_from(value.try_clone().ok()?)
        .ok()
        .or_else(|| {
            u64::try_from(value.try_clone().ok()?)
                .ok()
                .map(|value| value as i64)
        })
        .or_else(|| i32::try_from(value).ok().map(i64::from))?;
    Some(micros as f64 / 1e6)
}

/// `file://` URL to a path, `%XX` decoded (a host part, `file://localhost/…`, skipped).
pub(super) fn file_path(url: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = url.strip_prefix("file://")?;
    let rest = &rest[rest.find('/')?..];
    let mut bytes = Vec::with_capacity(rest.len());
    let mut input = rest.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = (input.next()? as char).to_digit(16)?;
            let low = (input.next()? as char).to_digit(16)?;
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(byte);
        }
    }
    Some(std::ffi::OsString::from_vec(bytes).into())
}

fn read_artwork(url: &str, form: ArtworkForm) -> Option<MediaArtwork> {
    let path = file_path(url)?;
    let size = std::fs::metadata(&path).ok()?.len();
    if size == 0 || size > MAX_ARTWORK_BYTES {
        return None;
    }
    Some(form.of(std::fs::read(path).ok()?))
}

/// One player's session and the artwork URL it showed.
async fn describe(
    connection: &zbus::Connection,
    name: &str,
    artwork: &mut Artwork,
    form: ArtworkForm,
) -> zbus::Result<(ExternalMediaSession, Option<String>)> {
    let properties = zbus::fdo::PropertiesProxy::builder(connection)
        .destination(name)?
        .path(PATH)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?;
    let all = properties
        .get_all(zbus::names::InterfaceName::from_static_str_unchecked(
            PLAYER,
        ))
        .await?;
    let metadata: HashMap<String, OwnedValue> = all
        .get("Metadata")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| value.try_into().ok())
        .unwrap_or_default();
    let artists = metadata
        .get("xesam:artist")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| Vec::<String>::try_from(value).ok())
        .map(|artists| artists.join(", "))
        .filter(|artists| !artists.is_empty());
    let duration = seconds(metadata.get("mpris:length")).filter(|duration| *duration > 0.0);
    let url = text(metadata.get("mpris:artUrl")).filter(|url| url.starts_with("file://"));
    let art = url.as_ref().and_then(|url| {
        artwork
            .entry(url.clone())
            .or_insert_with(|| read_artwork(url, form))
            .clone()
    });
    Ok((
        ExternalMediaSession {
            app_id: name.strip_prefix(PREFIX).unwrap_or(name).to_owned(),
            title: text(metadata.get("xesam:title")).unwrap_or_default(),
            artist: artists,
            album: text(metadata.get("xesam:album")),
            artwork: art,
            playing: text(all.get("PlaybackStatus")).as_deref() == Some("Playing"),
            position: duration
                .and_then(|_| seconds(all.get("Position")))
                .map(|position| position.max(0.0)),
            duration,
            current: false,
        },
        url,
    ))
}

/// Runs `action` on the player `app_id` names: false when there is none, it says it cannot, or
/// it refused. Off JavaScript's thread too (`media_sessions::requests`).
pub(super) fn control(app_id: &str, action: MediaAction) -> Result<bool, String> {
    let name = format!("{PREFIX}{app_id}");
    if !crate::dbus::session_bus_configured()
        || zbus::names::WellKnownName::try_from(name.as_str()).is_err()
    {
        return Ok(false);
    }
    let (can, method) = match action {
        MediaAction::Play => ("CanPlay", "Play"),
        MediaAction::Pause => ("CanPause", "Pause"),
        MediaAction::Toggle => ("CanPause", "PlayPause"),
        MediaAction::Next => ("CanGoNext", "Next"),
        MediaAction::Previous => ("CanGoPrevious", "Previous"),
    };
    async_io::block_on(async {
        let connection = crate::dbus::session()
            .await
            .map_err(|error| format!("media sessions: {error}"))?;
        let player = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&connection)
            .destination(name.as_str())
            .and_then(|builder| builder.path(PATH))
            .and_then(|builder| builder.interface(PLAYER))
            .map_err(|error| format!("media sessions: {error}"))?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await
            .map_err(|error| format!("media sessions: {error}"))?;
        // No such player, or one that says it cannot: not accepted.
        if !player.get_property::<bool>(can).await.unwrap_or(false) {
            return Ok(false);
        }
        Ok(player.call_method(method, &()).await.is_ok())
    })
}

/// The watch thread, none without a session bus (whose empty list never changes).
struct Watch(Option<(UnixStream, JoinHandle<()>)>);

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

#[expect(
    clippy::significant_drop_tightening,
    reason = "held until the watch thread reports, so a concurrent start or stop never sees a \
              half-started watch"
)]
pub(super) fn start(listener: Listener) -> Result<(), String> {
    let mut watch = WATCH.lock().unwrap_or_else(|p| p.into_inner());
    let form = listener.artwork_form();
    kept::set_listener(Some(listener));
    if watch.is_some() {
        return Ok(());
    }
    let started = (|| {
        if !crate::dbus::session_bus_configured() {
            kept::publish(Vec::new());
            return Ok(Watch(None));
        }
        let (wake, asleep) = UnixStream::pair().map_err(|error| error.to_string())?;
        let (ready, answer) = sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("tarve-media-sessions-watch".into())
            .spawn(move || async_io::block_on(follow(asleep, ready, form)))
            .map_err(|error| error.to_string())?;
        match answer.recv() {
            Ok(Ok(())) => Ok(Watch(Some((wake, thread)))),
            Ok(Err(message)) => {
                let _ = thread.join();
                Err(format!("media sessions: {message}"))
            }
            Err(_) => {
                let _ = thread.join();
                Err("media sessions: the watch thread ended".into())
            }
        }
    })();
    match started {
        Ok(started) => {
            *watch = Some(started);
            Ok(())
        }
        Err(message) => {
            kept::set_listener(None);
            Err(message)
        }
    }
}

pub(super) fn stop() {
    let watch = WATCH.lock().unwrap_or_else(|p| p.into_inner()).take();
    kept::set_listener(None);
    if let Some(Watch(Some((wake, thread)))) = watch {
        drop(wake);
        let _ = thread.join();
    }
    kept::clear();
}

/// The signals that change the list: players coming and going, their properties, their seeks.
fn rules() -> zbus::Result<[zbus::MatchRule<'static>; 3]> {
    use zbus::message::Type;
    Ok([
        zbus::MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")?
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .arg0ns("org.mpris.MediaPlayer2")?
            .build(),
        zbus::MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")?
            .member("PropertiesChanged")?
            .path(PATH)?
            .build(),
        zbus::MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(PLAYER)?
            .member("Seeked")?
            .path(PATH)?
            .build(),
    ])
}

/// The watch thread: subscribes (with the bus daemon only), tells `ready`, publishes the first
/// list, then rebuilds the list after each burst of signals until `asleep` wakes (its other end
/// dropped). The players' answers are awaited here, never by the caller of `start` or `stop`: a
/// read in progress ends when `asleep` wakes.
async fn follow(asleep: UnixStream, ready: SyncSender<Result<(), String>>, form: ArtworkForm) {
    use futures_lite::{StreamExt, future};
    let setup = async {
        let connection = crate::dbus::session().await?;
        let mut streams = Vec::new();
        for rule in rules()? {
            streams.push(zbus::MessageStream::for_match_rule(rule, &connection, None).await?);
        }
        let [owners, properties, seeks]: [zbus::MessageStream; 3] = streams
            .try_into()
            .map_err(|_| zbus::Error::Failure("three match rules".into()))?;
        let asleep = async_io::Async::new(asleep)?;
        zbus::Result::Ok((connection, owners.or(properties).or(seeks), asleep))
    };
    let (connection, mut signals, asleep) = match setup.await {
        Ok(setup) => setup,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    let mut artwork = Artwork::new();
    // A read, or None once woken to stop.
    let read_or_stop = async |artwork: &mut Artwork| {
        future::or(
            async { Some(read(&connection, artwork, form).await) },
            async {
                let _ = asleep.readable().await;
                None
            },
        )
        .await
    };
    match read_or_stop(&mut artwork).await {
        Some(Ok(list)) => kept::publish(list),
        // The bus daemon did not list the names: the next signal reads again.
        Some(Err(_)) => {}
        None => return,
    }
    // A signal (true), or the end: woken to stop, or the connection gone (false).
    async fn next(
        signals: &mut (impl futures_lite::Stream<Item = zbus::Result<zbus::Message>> + Unpin),
        asleep: &async_io::Async<UnixStream>,
    ) -> bool {
        use futures_lite::StreamExt;
        futures_lite::future::or(async { signals.next().await.is_some() }, async {
            let _ = asleep.readable().await;
            false
        })
        .await
    }
    loop {
        if !next(&mut signals, &asleep).await {
            return;
        }
        let started = Instant::now();
        loop {
            let left = kept::MAX_DELAY.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            let quiet = async {
                async_io::Timer::after(kept::QUIET.min(left)).await;
                None
            };
            match future::or(async { Some(next(&mut signals, &asleep).await) }, quiet).await {
                None => break,
                Some(false) => return,
                Some(true) => {}
            }
        }
        match read_or_stop(&mut artwork).await {
            Some(Ok(list)) => kept::publish(list),
            Some(Err(_)) => {}
            None => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Condvar};

    #[test]
    fn file_urls_decode_to_paths() {
        assert_eq!(
            file_path("file:///home/ana/M%C3%BAsica/capa%20(1).png"),
            Some(std::path::PathBuf::from("/home/ana/Música/capa (1).png"))
        );
        assert_eq!(
            file_path("file://localhost/tmp/a.jpg"),
            Some(std::path::PathBuf::from("/tmp/a.jpg"))
        );
        assert_eq!(file_path("https://example.com/a.png"), None);
        assert_eq!(file_path("file:///bad%zz"), None);
    }

    static CHANGES: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());

    extern "C" fn changed(_: u64) -> u64 {
        *CHANGES.0.lock().unwrap() += 1;
        CHANGES.1.notify_all();
        0
    }

    /// The kept list's session of `app_id` once a change makes `wanted` true of it (None: not
    /// listed); fails after 10 s of changes that do not.
    fn when(
        app_id: &str,
        wanted: impl Fn(Option<&serde_json::Value>) -> bool,
    ) -> Option<serde_json::Value> {
        let (lock, wake) = &CHANGES;
        let find = || {
            let list: Vec<serde_json::Value> = serde_json::from_slice(&kept::snapshot()?).ok()?;
            Some(list.into_iter().find(|session| session["appId"] == app_id))
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let mut seen = lock.lock().unwrap();
        loop {
            if let Some(found) = find()
                && wanted(found.as_ref())
            {
                return found;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no change made it so: {:?}", find());
            seen = wake.wait_timeout(seen, left).unwrap().0;
        }
    }

    /// A real session bus (scripts/test-linux-session-bus.sh) with Tarve's own MPRIS player
    /// (crate::mpris) as the other app: it is listed with its track and artwork, controlled
    /// where it can be, and followed as it changes and leaves.
    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-session-bus.sh"]
    fn players_on_the_bus_are_listed_controlled_and_followed() {
        crate::dbus::assert_private_bus();
        let art = std::env::temp_dir().join(format!("tarve-mpris-art-{}.png", std::process::id()));
        std::fs::write(&art, b"\x89PNG fake").unwrap();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = heard.clone();
        let name = crate::mpris::bus_name("dev.tarve.Other", std::process::id());
        let app_id = name.strip_prefix(PREFIX).unwrap().to_owned();
        let player = crate::mpris::Player::new(
            name,
            "Other".into(),
            String::new(),
            Arc::new(move |action, _| sink.lock().unwrap().push(action.into())),
            |error| panic!("{error}"),
        )
        .unwrap();
        let session = |playing: bool| crate::protocol::SystemMediaSession {
            title: "Song".into(),
            artist: Some("Artist".into()),
            album: Some("Album".into()),
            artwork: Some(crate::files::file_uri(&art)),
            playing,
            duration: Some(200.0),
            position: Some(10.0),
            can_seek: true,
            can_next: true,
            can_previous: false,
        };
        start(Listener::Ffi(
            changed as extern "C" fn(u64) -> u64 as usize as u64,
        ))
        .expect("watching players");
        player.update(session(true));
        let listed = when(&app_id, |found| {
            found.is_some_and(|session| session["playing"] == true)
        })
        .expect("listed");
        assert_eq!(listed["title"], "Song");
        assert_eq!(listed["artist"], "Artist");
        assert_eq!(listed["album"], "Album");
        assert_eq!(listed["playing"], true);
        assert_eq!(listed["duration"], 200.0);
        assert!(listed["position"].as_f64().unwrap() >= 10.0);
        assert_eq!(listed["current"], false);
        assert_eq!(
            listed["artwork"],
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"\x89PNG fake")
        );
        assert_eq!(control(&app_id, MediaAction::Next), Ok(true));
        assert_eq!(control(&app_id, MediaAction::Toggle), Ok(true));
        assert_eq!(
            control(&app_id, MediaAction::Previous),
            Ok(false),
            "it cannot go back"
        );
        assert_eq!(
            control("dev_tarve_NoSuchPlayer", MediaAction::Play),
            Ok(false)
        );
        assert_eq!(control("not a name", MediaAction::Play), Ok(false));
        assert_eq!(*heard.lock().unwrap(), ["next", "pause"]);
        player.update(session(false));
        when(&app_id, |found| {
            found.is_some_and(|session| session["playing"] == false)
        });
        drop(player);
        when(&app_id, |found| found.is_none());
        assert!(*CHANGES.0.lock().unwrap() >= 3);
        stop();
        assert!(kept::snapshot().is_none());
        std::fs::remove_file(art).unwrap();
    }
}
