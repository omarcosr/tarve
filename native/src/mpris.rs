//! The app's media session on Linux (`app.systemMedia`): an MPRIS player,
//! `org.mpris.MediaPlayer2.<app>.instance<pid>` on the session bus, which desktop shells, lock
//! screens, `playerctl` and the media keys they route control. It shows the track (title, artist,
//! album, artwork, length), the play state and the position, and its Play, Pause, PlayPause,
//! Stop (as pause), Next, Previous, Seek and SetPosition come back as `systemMedia` actions,
//! as Windows' SMTC buttons do (smtc.rs).
//!
//! A thread of its own owns the connection and takes the session's updates in order; zbus's
//! executor runs the methods. Dropping the [`Player`] releases the name (its thread does, without
//! the event loop waiting): no session, no player.
use crate::protocol::SystemMediaSession;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, Value};

const PATH: &str = "/org/mpris/MediaPlayer2";

/// Where a player action goes: `("play" | "pause" | "next" | "previous" | "seek", seconds)`.
pub(crate) type Actions = Arc<dyn Fn(&str, Option<f64>) + Send + Sync>;

/// The longest bus name D-Bus takes.
const MAX_BUS_NAME: usize = 255;

/// The bus name's app part: the app's id, else its title, as letters, digits and `_`, cut so the
/// whole name fits D-Bus's 255 bytes.
pub(crate) fn bus_name(app: &str, pid: u32) -> String {
    const PREFIX: &str = "org.mpris.MediaPlayer2.";
    let instance = format!(".instance{pid}");
    let mut name: String = app
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name.insert_str(0, "tarve_");
    }
    name.truncate(MAX_BUS_NAME - PREFIX.len() - instance.len());
    format!("{PREFIX}{name}{instance}")
}

/// How far a reported position may be from where playback should be by now and still be the
/// same playback, not a seek: apps publish their timeline every few seconds, off by their timer's
/// jitter, far under this.
const SEEK_TOLERANCE: f64 = 1.0;

#[derive(Default)]
struct State {
    session: Option<SystemMediaSession>,
    /// The position the app last gave, and when.
    position: (f64, Option<Instant>),
    /// Counts the tracks shown: the current one's `mpris:trackid`.
    track: u64,
}

impl State {
    fn playing(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.playing)
    }

    fn duration(&self) -> Option<f64> {
        self.session
            .as_ref()
            .and_then(|session| session.duration)
            .filter(|duration| duration.is_finite() && *duration > 0.0)
    }

    /// Seconds into the track now: the last position, advanced while playing.
    fn now(&self) -> f64 {
        let (position, at) = self.position;
        let advanced = match at {
            Some(at) if self.playing() => position + at.elapsed().as_secs_f64(),
            _ => position,
        };
        advanced.clamp(0.0, self.duration().unwrap_or(f64::INFINITY))
    }

    fn track_id(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("/dev/tarve/track/{}", self.track))
            .expect("a track id is an object path")
    }

    fn can(&self, flag: impl Fn(&SystemMediaSession) -> bool) -> bool {
        self.session.as_ref().is_some_and(flag)
    }
}

fn micros(seconds: f64) -> i64 {
    (seconds * 1e6).round() as i64
}

struct Root {
    identity: String,
    desktop_entry: String,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {}
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        self.identity.clone()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        self.desktop_entry.clone()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

struct Controls {
    state: Arc<Mutex<State>>,
    actions: Actions,
}

impl Controls {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn seek_to(&self, seconds: f64) {
        let state = self.state();
        if !state.can(|session| session.can_seek) {
            return;
        }
        let time = seconds.clamp(0.0, state.duration().unwrap_or(f64::INFINITY));
        drop(state);
        (self.actions)("seek", Some(time));
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Controls {
    fn play(&self) {
        (self.actions)("play", None);
    }
    fn pause(&self) {
        (self.actions)("pause", None);
    }
    /// The app's actions have no stop: it pauses.
    fn stop(&self) {
        (self.actions)("pause", None);
    }
    fn play_pause(&self) {
        let action = if self.state().playing() {
            "pause"
        } else {
            "play"
        };
        (self.actions)(action, None);
    }
    fn next(&self) {
        if self.state().can(|session| session.can_next) {
            (self.actions)("next", None);
        }
    }
    fn previous(&self) {
        if self.state().can(|session| session.can_previous) {
            (self.actions)("previous", None);
        }
    }
    fn seek(&self, offset: i64) {
        let now = self.state().now();
        self.seek_to(now + offset as f64 / 1e6);
    }
    fn set_position(&self, track: OwnedObjectPath, position: i64) {
        if track != self.state().track_id() || position < 0 {
            return;
        }
        self.seek_to(position as f64 / 1e6);
    }
    fn open_uri(&self, _uri: String) -> zbus::fdo::Result<()> {
        Err(zbus::fdo::Error::NotSupported(
            "this player opens no URIs".into(),
        ))
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        let state = self.state();
        match &state.session {
            None => "Stopped",
            Some(session) if session.playing => "Playing",
            Some(_) => "Paused",
        }
        .into()
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Value<'static>> {
        let (track, session, duration) = {
            let state = self.state();
            (state.track_id(), state.session.clone(), state.duration())
        };
        let mut metadata = HashMap::from([("mpris:trackid".to_owned(), Value::from(track))]);
        let Some(session) = session else {
            return metadata;
        };
        metadata.insert("xesam:title".into(), Value::from(session.title.clone()));
        if let Some(artist) = session.artist.as_ref().filter(|artist| !artist.is_empty()) {
            metadata.insert("xesam:artist".into(), Value::from(vec![artist.clone()]));
        }
        if let Some(album) = session.album.as_ref().filter(|album| !album.is_empty()) {
            metadata.insert("xesam:album".into(), Value::from(album.clone()));
        }
        if let Some(artwork) = session
            .artwork
            .as_ref()
            .filter(|url| url.starts_with("https://") || url.starts_with("file://"))
        {
            metadata.insert("mpris:artUrl".into(), Value::from(artwork.clone()));
        }
        if let Some(duration) = duration {
            metadata.insert("mpris:length".into(), Value::from(micros(duration)));
        }
        metadata
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        micros(self.state().now())
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state().can(|session| session.can_next)
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state().can(|session| session.can_previous)
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.state().can(|session| session.can_seek)
    }
    #[zbus(property(emits_changed_signal = "const"))]
    fn can_control(&self) -> bool {
        true
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;
}

/// What an update changed, to signal it.
#[derive(Default)]
struct Changes {
    metadata: bool,
    status: bool,
    next: bool,
    previous: bool,
    seek: bool,
    /// The position jumped within the same track (a seek), in µs.
    seeked: Option<i64>,
}

fn apply(state: &mut State, session: SystemMediaSession) -> Changes {
    let mut changes = Changes::default();
    // Where the last update's playback should be by now.
    let expected = state.now();
    let old = state.session.take();
    let same_track = old.as_ref().is_some_and(|old| {
        old.title == session.title && old.artist == session.artist && old.album == session.album
    });
    if !same_track {
        state.track += 1;
    }
    changes.metadata = !same_track
        || old
            .as_ref()
            .is_some_and(|old| old.artwork != session.artwork || old.duration != session.duration);
    changes.status = old.as_ref().map(|old| old.playing) != Some(session.playing);
    changes.next = old.as_ref().map(|old| old.can_next) != Some(session.can_next);
    changes.previous = old.as_ref().map(|old| old.can_previous) != Some(session.can_previous);
    changes.seek = old.as_ref().map(|old| old.can_seek) != Some(session.can_seek);
    let position = match session.position.filter(|position| position.is_finite()) {
        Some(position) => {
            if same_track && (position - expected).abs() > SEEK_TOLERANCE {
                changes.seeked = Some(micros(position));
            }
            position
        }
        // None given: where playback has the track by now (a new one's start).
        None if same_track => expected,
        None => 0.0,
    };
    state.position = (position, Some(Instant::now()));
    state.session = Some(session);
    changes
}

/// The thread of the last player made: the next one's waits for it to leave the bus first.
static LAST: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// The app's MPRIS player while it has a session. Dropping it never waits (the event loop drops
/// it): its thread leaves the bus on its own, and the next player's thread waits for that.
pub(crate) struct Player {
    updates: Sender<SystemMediaSession>,
}

impl Player {
    /// Starts the player's thread: once the last player's thread is done, it takes `name` on the
    /// session bus and serves the session [`update`](Self::update) gives. `failed` hears why, if
    /// it cannot.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "held from taking the last thread to keeping this one, so two players made at \
                  once still take turns"
    )]
    pub(crate) fn new(
        name: String,
        identity: String,
        desktop_entry: String,
        actions: Actions,
        failed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self, String> {
        let (updates, receiver) = std::sync::mpsc::channel();
        let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        let previous = last.take();
        let spawned = std::thread::Builder::new()
            .name("tarve-mpris".into())
            .spawn(move || {
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                if let Err(error) =
                    async_io::block_on(serve(name, identity, desktop_entry, actions, receiver))
                {
                    failed(format!("MPRIS player: {error}"));
                }
            });
        let thread = spawned.map_err(|error| error.to_string())?;
        *last = Some(thread);
        Ok(Self { updates })
    }

    /// What the player shows now.
    pub(crate) fn update(&self, session: SystemMediaSession) {
        let _ = self.updates.send(session);
    }
}

async fn serve(
    name: String,
    identity: String,
    desktop_entry: String,
    actions: Actions,
    updates: Receiver<SystemMediaSession>,
) -> zbus::Result<()> {
    use std::sync::mpsc::TryRecvError;
    let state = Arc::new(Mutex::new(State::default()));
    let connection = crate::dbus::session_with(
        zbus::connection::Builder::session()?
            .serve_at(
                PATH,
                Root {
                    identity,
                    desktop_entry,
                },
            )?
            .serve_at(
                PATH,
                Controls {
                    state: state.clone(),
                    actions,
                },
            )?,
    )
    .await?;
    // What the app showed while connecting, before the player appears under its name; none when
    // it was dropped meanwhile.
    loop {
        match updates.try_recv() {
            Ok(session) => {
                apply(
                    &mut state.lock().unwrap_or_else(|p| p.into_inner()),
                    session,
                );
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => return connection.close().await,
        }
    }
    connection.request_name(name).await?;
    let controls = connection
        .object_server()
        .interface::<_, Controls>(PATH)
        .await?;
    // Blocking for the next update is the thread's whole job; zbus answers on its own executor.
    while let Ok(session) = updates.recv() {
        let changes = apply(
            &mut state.lock().unwrap_or_else(|p| p.into_inner()),
            session,
        );
        let emitter = controls.signal_emitter();
        if let Some(position) = changes.seeked {
            Controls::seeked(emitter, position).await?;
        }
        let player = controls.get().await;
        if changes.metadata {
            player.metadata_changed(emitter).await?;
        }
        if changes.status {
            player.playback_status_changed(emitter).await?;
        }
        if changes.next {
            player.can_go_next_changed(emitter).await?;
        }
        if changes.previous {
            player.can_go_previous_changed(emitter).await?;
        }
        if changes.seek {
            player.can_seek_changed(emitter).await?;
        }
        drop(player);
    }
    connection.close().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(title: &str, playing: bool, position: f64) -> SystemMediaSession {
        SystemMediaSession {
            title: title.into(),
            artist: Some("Artist".into()),
            album: None,
            artwork: Some("https://example.com/a.png".into()),
            playing,
            duration: Some(120.0),
            position: Some(position),
            can_seek: true,
            can_next: true,
            can_previous: false,
        }
    }

    #[test]
    fn bus_names_are_valid_and_per_process() {
        assert_eq!(
            bus_name("dev.tarve.Music", 42),
            "org.mpris.MediaPlayer2.dev_tarve_Music.instance42"
        );
        assert_eq!(
            bus_name("Rádio Eterna", 7),
            "org.mpris.MediaPlayer2.R_dio_Eterna.instance7"
        );
        assert_eq!(bus_name("", 1), "org.mpris.MediaPlayer2.tarve_.instance1");
        assert_eq!(
            bus_name("9lives", 1),
            "org.mpris.MediaPlayer2.tarve_9lives.instance1"
        );
        let long = bus_name(&"ação".repeat(100), u32::MAX);
        assert_eq!(long.len(), 255);
        assert!(long.ends_with(".instance4294967295"));
        assert!(zbus::names::WellKnownName::try_from(long.as_str()).is_ok());
    }

    #[test]
    fn seeked_is_signalled_for_jumps_not_for_playback() {
        let mut state = State::default();
        apply(&mut state, session("Song", true, 12.0));
        // Published 5 s later, 5 s further: playback, no seek.
        state.position.1 = Instant::now().checked_sub(std::time::Duration::from_secs(5));
        assert_eq!(apply(&mut state, session("Song", true, 17.0)).seeked, None);
        // Back to the start: a jump.
        assert_eq!(
            apply(&mut state, session("Song", true, 0.0)).seeked,
            Some(0)
        );
        // Paused: any move is a jump.
        apply(&mut state, session("Song", false, 50.0));
        assert_eq!(
            apply(&mut state, session("Song", false, 52.0)).seeked,
            Some(52_000_000)
        );
        // An update without a position (only the play state) keeps it: the next one there is
        // no jump.
        let unplaced = SystemMediaSession {
            position: None,
            ..session("Song", false, 0.0)
        };
        assert_eq!(apply(&mut state, unplaced).seeked, None);
        assert_eq!(state.now(), 52.0);
        assert_eq!(apply(&mut state, session("Song", false, 52.0)).seeked, None);
    }

    #[test]
    fn updates_signal_only_what_changed() {
        let mut state = State::default();
        let first = apply(&mut state, session("Song", true, 12.0));
        assert!(first.metadata && first.status && first.next && first.previous && first.seek);
        assert_eq!((state.track, first.seeked), (1, None));
        // The same track, paused at the same place: only the status.
        let paused = apply(&mut state, session("Song", false, 12.0));
        assert!(paused.status && !paused.metadata && !paused.next && paused.seeked.is_none());
        assert_eq!(state.now(), 12.0, "a paused track stays where it is");
        // A seek within the track.
        let sought = apply(&mut state, session("Song", false, 30.5));
        assert_eq!(sought.seeked, Some(30_500_000));
        assert!(!sought.metadata);
        // The next track: new metadata and id, no seek.
        let next = apply(&mut state, session("Other", false, 0.0));
        assert!(next.metadata && next.seeked.is_none());
        assert_eq!(state.track_id().as_str(), "/dev/tarve/track/2");
    }

    /// A session bus that never completes the handshake: the player's thread waits on it, the
    /// event loop dropping the player does not, and the bounded handshake reports the failure.
    #[test]
    #[ignore = "sets the session bus address: scripts/test-linux-session-bus.sh"]
    fn dropping_a_player_never_waits_for_the_bus() {
        crate::dbus::assert_private_bus();
        let dir = std::env::temp_dir().join(format!("tarve-hung-bus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("bus");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        // Accepts and never answers.
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().collect();
            drop(held);
        });
        // SAFETY: this test runs alone in its process (the script runs each by name).
        unsafe {
            std::env::set_var(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", socket.display()),
            )
        };
        let actions: Actions = Arc::new(|_, _| {});
        let player = Player::new(
            bus_name("dev.tarve.Hung", std::process::id()),
            "Hung".into(),
            "dev.tarve.Hung".into(),
            actions,
            |_| {},
        )
        .unwrap();
        player.update(session("Song", true, 0.0));
        let (dropped, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(player);
            dropped.send(()).unwrap();
        });
        done.recv_timeout(std::time::Duration::from_secs(5))
            .expect("dropping the player returned at once");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A real session bus (scripts/test-linux-session-bus.sh): the player appears under its name
    /// with the session's metadata and state (already the first update's when the name appears),
    /// its methods come back as the app's actions, and it leaves the bus when dropped.
    #[test]
    #[ignore = "needs a private session bus: scripts/test-linux-session-bus.sh"]
    fn the_player_is_on_the_bus_and_its_controls_reach_the_app() {
        use futures_lite::StreamExt;
        use zbus::zvariant::ObjectPath;
        crate::dbus::assert_private_bus();
        let heard = Arc::new(Mutex::new(Vec::<(String, Option<f64>)>::new()));
        let sink = heard.clone();
        let actions: Actions =
            Arc::new(move |action, time| sink.lock().unwrap().push((action.into(), time)));
        let name = bus_name("dev.tarve.Test", std::process::id());
        async_io::block_on(async {
            let client = zbus::Connection::session().await.unwrap();
            let dbus = zbus::fdo::DBusProxy::new(&client).await.unwrap();
            let mut owners = dbus
                .receive_name_owner_changed_with_args(&[(0, name.as_str())])
                .await
                .unwrap();
            let player = Player::new(
                name.clone(),
                "Tarve Test".into(),
                "dev.tarve.Test".into(),
                actions,
                |error| panic!("{error}"),
            )
            .unwrap();
            player.update(session("Song", true, 12.0));
            owners.next().await.unwrap();
            let proxy =
                |interface: &'static str| zbus::Proxy::new(&client, name.clone(), PATH, interface);
            let root = proxy("org.mpris.MediaPlayer2").await.unwrap();
            assert_eq!(
                root.get_property::<String>("Identity").await.unwrap(),
                "Tarve Test"
            );
            let controls = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&client)
                .destination(name.clone())
                .unwrap()
                .path(PATH)
                .unwrap()
                .interface("org.mpris.MediaPlayer2.Player")
                .unwrap()
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .await
                .unwrap();
            assert_eq!(
                controls
                    .get_property::<String>("PlaybackStatus")
                    .await
                    .unwrap(),
                "Playing"
            );
            let metadata: HashMap<String, zbus::zvariant::OwnedValue> =
                controls.get_property("Metadata").await.unwrap();
            assert_eq!(
                String::try_from(metadata["xesam:title"].try_clone().unwrap()).unwrap(),
                "Song"
            );
            assert_eq!(
                Vec::<String>::try_from(metadata["xesam:artist"].try_clone().unwrap()).unwrap(),
                ["Artist"]
            );
            assert_eq!(
                i64::try_from(metadata["mpris:length"].try_clone().unwrap()).unwrap(),
                120_000_000
            );
            assert_eq!(
                String::try_from(metadata["mpris:artUrl"].try_clone().unwrap()).unwrap(),
                "https://example.com/a.png"
            );
            assert!(controls.get_property::<bool>("CanGoNext").await.unwrap());
            assert!(
                !controls
                    .get_property::<bool>("CanGoPrevious")
                    .await
                    .unwrap()
            );
            assert!(controls.get_property::<i64>("Position").await.unwrap() >= 12_000_000);
            let track: OwnedObjectPath =
                OwnedObjectPath::try_from(metadata["mpris:trackid"].try_clone().unwrap()).unwrap();
            controls.call::<_, _, ()>("PlayPause", &()).await.unwrap();
            controls.call::<_, _, ()>("Next", &()).await.unwrap();
            controls.call::<_, _, ()>("Previous", &()).await.unwrap();
            controls
                .call::<_, _, ()>("SetPosition", &(&track, 30_000_000i64))
                .await
                .unwrap();
            controls
                .call::<_, _, ()>(
                    "SetPosition",
                    &(ObjectPath::try_from("/dev/tarve/track/9").unwrap(), 1i64),
                )
                .await
                .unwrap();
            controls
                .call::<_, _, ()>("Seek", &(600_000_000i64,))
                .await
                .unwrap();
            assert_eq!(
                *heard.lock().unwrap(),
                [
                    ("pause".into(), None),
                    ("next".into(), None),
                    ("seek".into(), Some(30.0)),
                    ("seek".into(), Some(120.0))
                ]
            );
            // A paused update reaches the bus as a property change.
            let properties = zbus::fdo::PropertiesProxy::builder(&client)
                .destination(name.clone())
                .unwrap()
                .path(PATH)
                .unwrap()
                .build()
                .await
                .unwrap();
            let mut changed = properties.receive_properties_changed().await.unwrap();
            player.update(session("Song", false, 40.0));
            let signal = changed.next().await.unwrap();
            assert!(
                signal
                    .args()
                    .unwrap()
                    .changed_properties()
                    .contains_key("PlaybackStatus")
            );
            assert_eq!(
                controls
                    .get_property::<String>("PlaybackStatus")
                    .await
                    .unwrap(),
                "Paused"
            );
            drop(player);
            owners.next().await.unwrap();
            assert!(
                !dbus
                    .name_has_owner(name.as_str().try_into().unwrap())
                    .await
                    .unwrap()
            );
        });
    }
}
