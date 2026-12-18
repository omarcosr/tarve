//! Other apps' media sessions (Windows `GlobalSystemMediaTransportControlsSessionManager`, the
//! MPRIS players on Linux's session bus, `media_sessions/mpris.rs`): what each one plays and its
//! play/pause/next/previous controls. Elsewhere there are none.
//! Reached from JavaScript through `tarve_media_sessions_request` / `tarve_media_sessions_answer`
//! and `tarve_media_sessions_watch` (bridge/entry_points/media_sessions.rs) as
//! `systemMediaSessions()`, `controlSystemMediaSession()` and `onSystemMediaSessionsChange()`.
use serde::Serialize;

#[cfg(target_os = "linux")]
mod mpris;

/// One app's media session, as `ExternalMediaSession` in packages/core/src/media-sessions.ts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExternalMediaSession {
    pub app_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// The thumbnail's bytes (PNG or JPEG as the app published it), base64.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artwork: Option<String>,
    pub playing: bool,
    /// Seconds from the start of the track.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<f64>,
    /// Seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    /// The session Windows routes media keys to (Linux names none: always false there).
    pub current: bool,
}

/// What `controlSystemMediaSession` asks of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaAction {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
}

impl MediaAction {
    /// The FFI's action code: 0 play, 1 pause, 2 toggle, 3 next, 4 previous.
    pub(crate) fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::Play,
            1 => Self::Pause,
            2 => Self::Toggle,
            3 => Self::Next,
            4 => Self::Previous,
            _ => return None,
        })
    }
}

/// The largest thumbnail read; a bigger one is left out.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const MAX_ARTWORK_BYTES: u64 = 8 * 1024 * 1024;

/// Every app's media session, the current one marked. Empty off Windows and Linux.
pub(crate) fn sessions() -> Result<Vec<ExternalMediaSession>, String> {
    #[cfg(target_os = "windows")]
    return in_apartment(windows_impl::sessions);
    #[cfg(target_os = "linux")]
    return mpris::sessions();
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    Ok(Vec::new())
}

/// The session list as JSON: while watched ([`watch`]), the list the last change left, read
/// without asking the system again; otherwise a fresh read.
pub(crate) fn sessions_json() -> Result<Vec<u8>, String> {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    if let Some(snapshot) = kept::snapshot() {
        return Ok(snapshot);
    }
    serde_json::to_vec(&sessions()?).map_err(|error| error.to_string())
}

/// Starts following every session's changes (sessions coming and going, the current one, what
/// plays, play state, timeline) on a thread of its own, keeping the list up to date; each change
/// calls `callback` (a C function taking the list's version, u64: a threadsafe callback). Already
/// watching: only the callback changes. Windows and Linux.
pub(crate) fn watch(callback: u64) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    return watcher::start(callback);
    #[cfg(target_os = "linux")]
    return mpris::start(callback);
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = callback;
        Err("media sessions can only be watched on Windows and Linux".into())
    }
}

/// Stops [`watch`]: unsubscribes, ends its thread and drops the kept list.
pub(crate) fn unwatch() {
    #[cfg(target_os = "windows")]
    watcher::stop();
    #[cfg(target_os = "linux")]
    mpris::stop();
}

/// Runs `action` on the first session of `app_id`: whether the app accepted it (false when no
/// session has that id, and always off Windows and Linux).
#[cfg(target_os = "windows")]
pub(crate) fn control(app_id: &str, action: MediaAction) -> Result<bool, String> {
    let app_id = app_id.to_owned();
    in_apartment(move || windows_impl::control(&app_id, action))
}

#[cfg(target_os = "linux")]
pub(crate) fn control(app_id: &str, action: MediaAction) -> Result<bool, String> {
    mpris::control(app_id, action)
}

/// No media sessions to control off Windows and Linux.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
pub(crate) fn control(_: &str, _: MediaAction) -> Result<bool, String> {
    Ok(false)
}

/// Listing and controlling the sessions for JavaScript, off its thread: another app that does
/// not answer (an MPRIS player holds a call for D-Bus's 25 s) holds no frame. A few threads take
/// the requests in turn; each answer waits here, by id, until taken.
pub(crate) mod requests {
    use crate::files::Pool;
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    type Answer = Result<Vec<u8>, String>;

    static ANSWERS: Mutex<BTreeMap<u32, Answer>> = Mutex::new(BTreeMap::new());
    static NEXT: AtomicU32 = AtomicU32::new(0);
    static POOL: Pool = Pool::new("tarve-media-sessions-request", 4);

    /// Runs `work` on the pool, then posts the request's id, which this returns at once (1 to
    /// i32::MAX), to `callback` (a threadsafe callback taking a u64) as a reply: queued however
    /// many calls wait, so its promise always settles.
    pub(crate) fn begin(
        work: impl FnOnce() -> Answer + Send + 'static,
        callback: u64,
    ) -> Result<u32, String> {
        let slot = crate::threadsafe::slot_of(callback)
            .ok_or("media sessions: the callback is not a threadsafe callback")?;
        let id = NEXT.fetch_add(1, Ordering::Relaxed) % i32::MAX as u32 + 1;
        POOL.run(Box::new(move || {
            let answer = work();
            ANSWERS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id, answer);
            crate::threadsafe::post_reply(slot, [u64::from(id), 0, 0, 0, 0, 0]);
        }))
        .map_err(|error| format!("media sessions: could not start a thread: {error}"))?;
        Ok(id)
    }

    /// Request `id`'s answer, taken (None while it runs, or when there is no such request).
    pub(crate) fn take(id: u32) -> Option<Answer> {
        ANSWERS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id)
    }

    /// Keeps `bytes` as request `id`'s answer again (one the caller's buffer could not hold).
    pub(crate) fn keep(id: u32, bytes: Vec<u8>) {
        ANSWERS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, Ok(bytes));
    }
}

/// Runs `work` on a thread of its own in the multithreaded apartment: the caller's thread (the
/// JS runtime's) keeps whatever COM state it has, and the WinRT operations awaited here never
/// need a message pump.
#[cfg(target_os = "windows")]
fn in_apartment<T: Send + 'static>(
    work: impl FnOnce() -> windows::core::Result<T> + Send + 'static,
) -> Result<T, String> {
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
    std::thread::Builder::new()
        .name("tarve-media-sessions".into())
        .spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            let result = work().map_err(|error| error.message());
            if initialized {
                unsafe { RoUninitialize() };
            }
            result
        })
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_| "media sessions: the WinRT thread panicked".to_string())?
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{ExternalMediaSession, MAX_ARTWORK_BYTES, MediaAction};
    use base64::Engine;
    use windows::Foundation::TimeSpan;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
    use windows::core::Result;

    pub(super) fn manager() -> Result<Manager> {
        Manager::RequestAsync()?.join()
    }

    pub(super) fn current_app(manager: &Manager) -> Option<String> {
        manager
            .GetCurrentSession()
            .ok()
            .and_then(|session| session.SourceAppUserModelId().ok())
            .map(|id| id.to_string())
    }

    pub(super) fn sessions() -> Result<Vec<ExternalMediaSession>> {
        let manager = manager()?;
        let current = current_app(&manager);
        let mut list = Vec::new();
        for session in manager.GetSessions()? {
            // One app closing between the listing and the read only drops that app.
            if let Ok(session) = describe(&session, current.as_deref(), &properties(&session)) {
                list.push(session);
            }
        }
        Ok(list)
    }

    /// What a session plays: the costly part of a read (an async call and the thumbnail), which
    /// the watcher keeps until the session reports new media properties.
    #[derive(Clone, Default)]
    pub(super) struct Properties {
        title: String,
        artist: Option<String>,
        album: Option<String>,
        artwork: Option<String>,
    }

    pub(super) fn properties(session: &Session) -> Properties {
        let Some(properties) = session
            .TryGetMediaPropertiesAsync()
            .and_then(|operation| operation.join())
            .ok()
        else {
            return Properties::default();
        };
        let text = |value: Option<String>| value.filter(|value| !value.is_empty());
        Properties {
            title: properties
                .Title()
                .map(|t| t.to_string())
                .unwrap_or_default(),
            artist: text(properties.Artist().ok().map(|t| t.to_string())),
            album: text(properties.AlbumTitle().ok().map(|t| t.to_string())),
            artwork: properties
                .Thumbnail()
                .ok()
                .and_then(|thumbnail| read_artwork(&thumbnail).ok())
                .filter(|bytes| !bytes.is_empty())
                .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
        }
    }

    pub(super) fn describe(
        session: &Session,
        current: Option<&str>,
        properties: &Properties,
    ) -> Result<ExternalMediaSession> {
        let app_id = session.SourceAppUserModelId()?.to_string();
        let Properties {
            title,
            artist,
            album,
            artwork,
        } = properties.clone();
        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .is_ok_and(|status| status == Status::Playing);
        let (position, duration) = match session.GetTimelineProperties() {
            Ok(timeline) => {
                let start = timeline.StartTime().map(seconds).unwrap_or(0.0);
                let end = timeline.EndTime().map(seconds).ok();
                let duration = end.map(|end| end - start).filter(|d| *d > 0.0);
                let position = timeline
                    .Position()
                    .map(|p| (seconds(p) - start).max(0.0))
                    .ok()
                    .filter(|_| duration.is_some());
                (position, duration)
            }
            Err(_) => (None, None),
        };
        Ok(ExternalMediaSession {
            current: current == Some(app_id.as_str()),
            app_id,
            title,
            artist,
            album,
            artwork,
            playing,
            position,
            duration,
        })
    }

    fn seconds(span: TimeSpan) -> f64 {
        span.Duration as f64 / 10_000_000.0
    }

    fn read_artwork(reference: &IRandomAccessStreamReference) -> Result<Vec<u8>> {
        let stream = reference.OpenReadAsync()?.join()?;
        let size = stream.Size()?;
        if size == 0 || size > MAX_ARTWORK_BYTES {
            return Ok(Vec::new());
        }
        let reader = DataReader::CreateDataReader(&stream)?;
        let loaded = reader.LoadAsync(size as u32)?.join()?;
        let mut bytes = vec![0u8; loaded as usize];
        reader.ReadBytes(&mut bytes)?;
        Ok(bytes)
    }

    pub(super) fn control(app_id: &str, action: MediaAction) -> Result<bool> {
        let manager = manager()?;
        for session in manager.GetSessions()? {
            if session.SourceAppUserModelId()? != app_id {
                continue;
            }
            let operation = match action {
                MediaAction::Play => session.TryPlayAsync()?,
                MediaAction::Pause => session.TryPauseAsync()?,
                MediaAction::Toggle => session.TryTogglePlayPauseAsync()?,
                MediaAction::Next => session.TrySkipNextAsync()?,
                MediaAction::Previous => session.TrySkipPreviousAsync()?,
            };
            return operation.join();
        }
        Ok(false)
    }
}

/// [`watch`]: one thread in the multithreaded apartment keeps the session manager, subscribes to
/// its events and each session's, and rebuilds the list when they fire (a burst of events gives
/// one rebuild). Media properties and artwork are read again only for the session that reported
/// new ones, so a timeline or play-state change costs a few synchronous getters.
#[cfg(target_os = "windows")]
mod watcher {
    use super::kept::{self, MAX_DELAY, QUIET};
    use super::windows_impl::{self, Properties};
    use std::{
        collections::HashMap,
        sync::{
            Mutex,
            mpsc::{self, Receiver, RecvTimeoutError, Sender},
        },
        thread::JoinHandle,
        time::Instant,
    };
    use windows::Foundation::TypedEventHandler;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
    };

    enum Event {
        Sessions,
        Properties(String),
        Changed,
        Stop,
    }

    struct Watch {
        events: Sender<Event>,
        thread: JoinHandle<()>,
    }

    static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

    #[expect(
        clippy::significant_drop_tightening,
        reason = "held until the watch thread reports, so a concurrent start or stop never sees \
                  a half-started watch"
    )]
    pub(super) fn start(callback: u64) -> Result<(), String> {
        let mut watch = WATCH.lock().unwrap_or_else(|p| p.into_inner());
        kept::set_callback(callback);
        if watch.is_some() {
            return Ok(());
        }
        let (events, receiver) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let sender = events.clone();
        let thread = std::thread::Builder::new()
            .name("tarve-media-sessions-watch".into())
            .spawn(move || run(sender, receiver, ready))
            .map_err(|error| error.to_string())?;
        match started.recv() {
            Ok(Ok(())) => {
                *watch = Some(Watch { events, thread });
                Ok(())
            }
            Ok(Err(message)) => {
                let _ = thread.join();
                kept::set_callback(0);
                Err(format!("media sessions: {message}"))
            }
            Err(_) => {
                let _ = thread.join();
                kept::set_callback(0);
                Err("media sessions: the watch thread ended".into())
            }
        }
    }

    pub(super) fn stop() {
        let watch = WATCH.lock().unwrap_or_else(|p| p.into_inner()).take();
        kept::set_callback(0);
        if let Some(watch) = watch {
            let _ = watch.events.send(Event::Stop);
            let _ = watch.thread.join();
        }
        kept::clear();
    }

    struct Watched {
        session: Session,
        app_id: String,
        tokens: [i64; 3],
    }

    struct State {
        manager: Manager,
        manager_tokens: [i64; 2],
        sessions: Vec<Watched>,
        properties: HashMap<String, Properties>,
        events: Sender<Event>,
    }

    fn run(
        events: Sender<Event>,
        receiver: Receiver<Event>,
        ready: mpsc::SyncSender<Result<(), String>>,
    ) {
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        match State::new(events) {
            Err(error) => {
                let _ = ready.send(Err(error.message()));
            }
            Ok(mut state) => {
                state.publish();
                let _ = ready.send(Ok(()));
                state.serve(&receiver);
                state.unsubscribe();
            }
        }
        if initialized {
            unsafe { RoUninitialize() };
        }
    }

    impl State {
        fn new(events: Sender<Event>) -> windows::core::Result<Self> {
            let manager = windows_impl::manager()?;
            let sender = events.clone();
            let sessions_token =
                manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = sender.send(Event::Sessions);
                    Ok(())
                }))?;
            let sender = events.clone();
            let current_token =
                manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = sender.send(Event::Changed);
                    Ok(())
                }))?;
            let mut state = Self {
                manager,
                manager_tokens: [sessions_token, current_token],
                sessions: Vec::new(),
                properties: HashMap::new(),
                events,
            };
            state.resubscribe();
            Ok(state)
        }

        /// Waits for events, then rebuilds the list once a burst of them went quiet.
        fn serve(&mut self, receiver: &Receiver<Event>) {
            while let Ok(first) = receiver.recv() {
                let (mut stop, mut sessions) = (false, false);
                let mut take = |event: Event, state: &mut Self| match event {
                    Event::Stop => stop = true,
                    Event::Sessions => sessions = true,
                    Event::Properties(app_id) => {
                        state.properties.remove(&app_id);
                    }
                    Event::Changed => {}
                };
                take(first, self);
                let started = Instant::now();
                while started.elapsed() < MAX_DELAY {
                    match receiver.recv_timeout(QUIET) {
                        Ok(event) => take(event, self),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            stop = true;
                            break;
                        }
                    }
                }
                if stop {
                    return;
                }
                if sessions {
                    self.resubscribe();
                }
                self.publish();
            }
        }

        /// Follows the sessions there are now, each one's media properties, play state and timeline.
        fn resubscribe(&mut self) {
            self.unsubscribe_sessions();
            let Ok(list) = self.manager.GetSessions() else {
                return;
            };
            for session in list {
                let Ok(app_id) = session.SourceAppUserModelId().map(|id| id.to_string()) else {
                    continue;
                };
                let sender = self.events.clone();
                let id = app_id.clone();
                let properties =
                    session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                        let _ = sender.send(Event::Properties(id.clone()));
                        Ok(())
                    }));
                let sender = self.events.clone();
                let playback = session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = sender.send(Event::Changed);
                    Ok(())
                }));
                let sender = self.events.clone();
                let timeline =
                    session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                        let _ = sender.send(Event::Changed);
                        Ok(())
                    }));
                let tokens = [
                    properties.unwrap_or(0),
                    playback.unwrap_or(0),
                    timeline.unwrap_or(0),
                ];
                self.sessions.push(Watched {
                    session,
                    app_id,
                    tokens,
                });
            }
            let present: Vec<&str> = self
                .sessions
                .iter()
                .map(|watched| watched.app_id.as_str())
                .collect();
            self.properties
                .retain(|app_id, _| present.contains(&app_id.as_str()));
        }

        fn unsubscribe_sessions(&mut self) {
            for watched in self.sessions.drain(..) {
                let [properties, playback, timeline] = watched.tokens;
                if properties != 0 {
                    let _ = watched.session.RemoveMediaPropertiesChanged(properties);
                }
                if playback != 0 {
                    let _ = watched.session.RemovePlaybackInfoChanged(playback);
                }
                if timeline != 0 {
                    let _ = watched.session.RemoveTimelinePropertiesChanged(timeline);
                }
            }
        }

        fn unsubscribe(&mut self) {
            self.unsubscribe_sessions();
            let _ = self.manager.RemoveSessionsChanged(self.manager_tokens[0]);
            let _ = self
                .manager
                .RemoveCurrentSessionChanged(self.manager_tokens[1]);
        }

        /// Rebuilds the list; when it differs from the kept one, keeps it and calls the callback.
        fn publish(&mut self) {
            let current = windows_impl::current_app(&self.manager);
            let mut list = Vec::with_capacity(self.sessions.len());
            for watched in &self.sessions {
                let properties = self
                    .properties
                    .entry(watched.app_id.clone())
                    .or_insert_with(|| windows_impl::properties(&watched.session));
                if let Ok(session) =
                    windows_impl::describe(&watched.session, current.as_deref(), properties)
                {
                    list.push(session);
                }
            }
            kept::publish(&list);
        }
    }
}

/// The list a watch keeps up to date (Windows and Linux) and the callback told of its changes.
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod kept {
    use super::ExternalMediaSession;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static SNAPSHOT: Mutex<Option<Vec<u8>>> = Mutex::new(None);
    static CALLBACK: AtomicU64 = AtomicU64::new(0);
    static VERSION: AtomicU64 = AtomicU64::new(0);
    /// Events closer than this are one change.
    pub(super) const QUIET: Duration = Duration::from_millis(40);
    /// A steady stream of events still publishes this often.
    pub(super) const MAX_DELAY: Duration = Duration::from_millis(250);

    pub(super) fn snapshot() -> Option<Vec<u8>> {
        SNAPSHOT.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub(super) fn set_callback(callback: u64) {
        CALLBACK.store(callback, Ordering::Release);
    }

    pub(super) fn clear() {
        *SNAPSHOT.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Keeps `list`; when it differs from the kept one, calls the callback with its version.
    pub(super) fn publish(list: &[ExternalMediaSession]) {
        let Ok(json) = serde_json::to_vec(list) else {
            return;
        };
        {
            let mut snapshot = SNAPSHOT.lock().unwrap_or_else(|p| p.into_inner());
            if snapshot.as_ref() == Some(&json) {
                return;
            }
            *snapshot = Some(json);
        }
        let version = VERSION.fetch_add(1, Ordering::AcqRel) + 1;
        let callback = CALLBACK.load(Ordering::Acquire);
        if callback != 0 {
            // SAFETY: the caller of `watch` handed a C function taking a u64 (a threadsafe
            // callback, which stays safe to call after it was closed).
            let call: extern "C" fn(u64) -> u64 = unsafe { std::mem::transmute(callback as usize) };
            call(version);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn watching_keeps_a_list_and_stops_cleanly() {
        static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        extern "C" fn changed(_: u64) -> u64 {
            CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            0
        }
        watch(changed as extern "C" fn(u64) -> u64 as usize as u64)
            .expect("watching media sessions");
        // The first list is published before `watch` returns.
        assert!(CALLS.load(std::sync::atomic::Ordering::Relaxed) >= 1);
        let kept = sessions_json().unwrap();
        assert!(
            serde_json::from_slice::<serde_json::Value>(&kept)
                .unwrap()
                .is_array()
        );
        // Watching again only swaps the callback.
        watch(changed as extern "C" fn(u64) -> u64 as usize as u64).unwrap();
        unwatch();
        assert!(kept::snapshot().is_none());
        unwatch();
    }

    #[test]
    fn listing_sessions_succeeds_and_serializes() {
        let sessions = sessions().expect("listing media sessions");
        let json = serde_json::to_value(&sessions).unwrap();
        assert!(json.is_array());
        assert!(sessions.iter().filter(|session| session.current).count() <= 1);
        for session in &sessions {
            assert!(!session.app_id.is_empty());
        }
    }

    #[test]
    fn an_unknown_app_is_not_controlled() {
        assert_eq!(
            control("Tarve.NoSuchApp.MediaSessionTest", MediaAction::Toggle),
            Ok(false)
        );
    }

    /// A request answers its id at once and its work later, off the caller's thread: a session
    /// that does not answer holds no caller. Its end reaches JavaScript even when the
    /// threadsafe queue is full, and requests share a few threads.
    #[test]
    fn requests_answer_off_the_callers_thread() {
        use crate::threadsafe::{self, ARGS, RECORD_HEADER};
        let _turn = threadsafe::test_turn();
        let callback = threadsafe::create(7101, 0, u32::MAX, 0).unwrap();
        let slot = threadsafe::slot_of(callback).unwrap();
        // The queue full of other calls JavaScript has not taken yet.
        while threadsafe::post(slot, [0; ARGS], &[]) {}
        threadsafe::take_dropped();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Arc::new(std::sync::Mutex::new(held));
        let (ran, threads) = std::sync::mpsc::channel();
        let ids: Vec<u32> = (0..12)
            .map(|_| {
                let (held, ran) = (held.clone(), ran.clone());
                requests::begin(
                    move || {
                        ran.send(std::thread::current().id()).unwrap();
                        held.lock().unwrap().recv().unwrap();
                        Ok(b"[]".to_vec())
                    },
                    callback,
                )
                .unwrap()
            })
            .collect();
        assert!(ids.iter().all(|id| *id >= 1));
        assert!(requests::take(ids[0]).is_none(), "still running");
        for _ in &ids {
            release.send(()).unwrap();
        }
        let threads: std::collections::HashSet<_> = ids
            .iter()
            .map(|_| {
                threads
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .expect("every request runs")
            })
            .collect();
        assert!(threads.len() <= 4, "{} threads", threads.len());
        // Every id is posted, after the calls already queued.
        let mut posted = Vec::new();
        let mut out = vec![0u8; 1024 * 1024];
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while posted.len() < ids.len() {
            assert!(std::time::Instant::now() < deadline, "posted {posted:?}");
            let written = threadsafe::poll(&mut out).unwrap();
            let mut at = 0;
            while at < written {
                let id = u32::from_le_bytes(out[at..at + 4].try_into().unwrap());
                let copied = u32::from_le_bytes(out[at + 4..at + 8].try_into().unwrap());
                let first = u64::from_le_bytes(out[at + 8..at + 16].try_into().unwrap());
                if id == 7101 && first != 0 {
                    posted.push(first as u32);
                }
                at += RECORD_HEADER + (copied & !0x8000_0000) as usize;
            }
            if written == 0 {
                std::thread::yield_now();
            }
        }
        assert!(threadsafe::close(callback));
        posted.sort_unstable();
        let mut expected = ids.clone();
        expected.sort_unstable();
        assert_eq!(posted, expected);
        for id in ids {
            assert_eq!(requests::take(id), Some(Ok(b"[]".to_vec())));
            assert_eq!(requests::take(id), None, "taken once");
        }
    }

    #[test]
    fn action_codes_are_fixed() {
        assert_eq!(MediaAction::from_code(0), Some(MediaAction::Play));
        assert_eq!(MediaAction::from_code(4), Some(MediaAction::Previous));
        assert_eq!(MediaAction::from_code(5), None);
    }

    #[test]
    fn fields_serialize_in_camel_case_without_absent_ones() {
        let session = ExternalMediaSession {
            app_id: "Spotify.exe".into(),
            title: "Song".into(),
            artist: None,
            album: None,
            artwork: None,
            playing: true,
            position: Some(1.5),
            duration: Some(3.0),
            current: true,
        };
        assert_eq!(
            serde_json::to_value(&session).unwrap(),
            serde_json::json!({ "appId": "Spotify.exe", "title": "Song", "playing": true, "position": 1.5, "duration": 3.0, "current": true })
        );
    }
}
