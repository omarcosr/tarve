//! Device services with the same shape on every OS (@tarve/core app/device.ts): the share sheet,
//! location, the biometric check, dictation, a background keep-alive, the secure store, and the
//! phone's vibrator, haptics, orientation lock, system bars and photo picker. Where a platform has
//! none the answer is `supported: false`, never an error.
use super::listeners::Subscription;
use super::request::{Request, Resolver};
use super::{AppHandle, Error, State, functions, methods, unexpected, with_state};
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{self, Command, Event};

pub use super::associations::SharedContent;
pub use tarve_native::host::GeoPosition;

/// What a phone service answered: `supported: false` where the platform has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceResult {
    pub supported: bool,
    pub error: Option<String>,
}

/// `performed`: false when the user's settings (or the device) left the haptic out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HapticFeedbackResult {
    pub supported: bool,
    pub performed: bool,
    pub error: Option<String>,
}

macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),* }

        impl $name {
            pub fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),* }
            }
        }
    };
}

names! {
    /// A haptic the system plays (Android's `HapticFeedbackConstants`).
    HapticFeedback {
        LongPress = "longPress", VirtualKey = "virtualKey", KeyboardTap = "keyboardTap", ClockTick = "clockTick",
        ContextClick = "contextClick", KeyboardRelease = "keyboardRelease", VirtualKeyRelease = "virtualKeyRelease",
        TextHandleMove = "textHandleMove", GestureStart = "gestureStart", GestureEnd = "gestureEnd", Confirm = "confirm",
        Reject = "reject", ToggleOn = "toggleOn", ToggleOff = "toggleOff", GestureThresholdActivate = "gestureThresholdActivate",
        GestureThresholdDeactivate = "gestureThresholdDeactivate", DragStart = "dragStart", SegmentTick = "segmentTick",
        SegmentFrequentTick = "segmentFrequentTick",
    }
}

names! {
    /// The orientations a lock keeps the screen in.
    OrientationLock {
        Any = "any", Natural = "natural", Portrait = "portrait", Landscape = "landscape", PortraitPrimary = "portrait-primary",
        PortraitSecondary = "portrait-secondary", LandscapePrimary = "landscape-primary", LandscapeSecondary = "landscape-secondary",
    }
}

names! {
    /// How hidden system bars come back: for good after a swipe, or over the app for a moment.
    SystemBarsBehavior { Default = "default", ImmersiveSticky = "immersiveSticky" }
}

names! {
    /// The system bars' icons: light (for a dark app), dark, or following the window's background.
    SystemBarIcons { Auto = "auto", Light = "light", Dark = "dark" }
}

names! {
    /// What the photo picker shows.
    PickMediaKind { Image = "image", Video = "video", ImageAndVideo = "imageAndVideo" }
}

/// `set_system_bars`: each field left `None` stays as it is (Android).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemBarsOptions {
    pub status_bar: Option<bool>,
    pub navigation_bar: Option<bool>,
    pub behavior: Option<SystemBarsBehavior>,
    pub icons: Option<SystemBarIcons>,
    /// Lays the UI out under the bars, the cutout and the keyboard (Android 11+).
    pub edge_to_edge: Option<bool>,
}

/// `pick_media`'s options: one image or video type (`image/gif`) instead of `media`; several
/// items up to `max`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickMediaOptions {
    pub media: PickMediaKind,
    pub mime_type: Option<String>,
    pub multiple: bool,
    pub max: Option<u32>,
}

impl Default for PickMediaOptions {
    fn default() -> Self {
        Self {
            media: PickMediaKind::ImageAndVideo,
            mime_type: None,
            multiple: false,
            max: None,
        }
    }
}

/// The `content://` URIs picked (none when dismissed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickMediaResult {
    pub supported: bool,
    pub uris: Vec<String>,
    pub error: Option<String>,
}

/// A content URI's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadContentResult {
    pub supported: bool,
    pub data: Option<Vec<u8>>,
    pub error: Option<String>,
}

/// `share`'s content: at least text, a URL or files (relative paths resolve against the working
/// directory).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareOptions {
    pub title: Option<String>,
    pub text: Option<String>,
    pub url: Option<String>,
    pub files: Vec<String>,
}

/// `get_current_position`'s options: GPS-grade accuracy, how long to wait (default 30 s), a
/// cached fix's age accepted (default 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PositionOptions {
    pub high_accuracy: bool,
    pub timeout_ms: Option<f64>,
    pub maximum_age_ms: Option<f64>,
}

/// A fix, or why not (`code`: `unsupported`, `denied`, `unavailable`, `timeout`).
#[derive(Clone, Debug, PartialEq)]
pub struct PositionResult {
    pub supported: bool,
    pub position: Option<GeoPosition>,
    pub code: Option<String>,
    pub error: Option<String>,
}

/// The biometric check passed, or why not (`code`: `unsupported`, `not-enrolled`, `canceled`,
/// `failed`, `lockout`, `busy`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthenticateResult {
    pub supported: bool,
    pub success: bool,
    pub code: Option<String>,
    pub error: Option<String>,
}

/// Dictation's options: a BCP 47 language (the system's by default) and what it reports while
/// listening (`on_partial` turns partial results on).
#[derive(Clone, Default)]
pub struct SpeechOptions {
    pub language: Option<String>,
    pub on_partial: Option<TextHandler>,
    pub on_level: Option<Rc<dyn Fn(f64)>>,
    pub on_ready: Option<Rc<dyn Fn()>>,
    pub on_end: Option<Rc<dyn Fn()>>,
}

/// What a partial result of dictation runs.
pub type TextHandler = Rc<dyn Fn(&str)>;

/// The recognised text, or why there is none (`code`, `canceled` after `cancel`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeechResult {
    pub supported: bool,
    pub text: Option<String>,
    pub code: Option<String>,
    pub error: Option<String>,
}

/// A running dictation: `stop` ends listening and lets `result` complete with what was heard;
/// `cancel` completes it with `code: "canceled"` at once.
pub struct SpeechSession {
    pub result: Request<SpeechResult>,
    session: String,
    /// The window that listens (TypeScript's app is a window).
    window: Option<Arc<str>>,
}

/// The keep-alive notification's title (the app's name when empty) and text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeepAliveOptions {
    pub title: String,
    pub text: String,
}

/// `supported: false` where nothing is needed (desktops never suspend a running app).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepAliveResult {
    pub supported: bool,
    pub error: Option<String>,
}

/// A hold on the app running in the background: while any is held Android keeps the process
/// alive with an ongoing notification (the latest hold's title and text).
pub struct KeepAlive {
    pub result: Request<KeepAliveResult>,
    hold: u64,
    app: AppHandle,
}

/// `supported: false` where the platform has no secure storage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecureStoreResult {
    pub supported: bool,
    pub error: Option<String>,
}

/// What `seal` stored under the alias; `None` when nothing is (or on `error`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecureStoreOpenResult {
    pub supported: bool,
    pub data: Option<Vec<u8>>,
    pub error: Option<String>,
}

/// Secrets sealed with a key only this app on this device can use (Android Keystore, Windows
/// DPAPI) or kept in the user's keyring (Linux Secret Service). Aliases are 1-64 letters, digits,
/// `.`, `_` or `-`; seals and deletes of one alias take turns. App thread only.
#[derive(Clone, Debug)]
pub struct SecureStore {
    app: Option<AppHandle>,
}

/// The running app's secure store.
pub const SECURE_STORE: SecureStore = SecureStore { app: None };

#[derive(Default)]
struct Turn {
    busy: bool,
    waiting: VecDeque<Resolver<()>>,
}

type Watch = Rc<dyn Fn(&PositionResult)>;

struct Session {
    options: SpeechOptions,
    finish: Option<Resolver<SpeechResult>>,
}

#[derive(Default)]
pub(crate) struct Device {
    watches: FxHashMap<String, Watch>,
    sessions: FxHashMap<String, Session>,
    /// The keep-alive holds, each with the window it was made in (TypeScript's app is a window).
    holds: Vec<(u64, Option<Arc<str>>, KeepAliveOptions)>,
    next_hold: u64,
    asked: bool,
    turns: FxHashMap<String, Turn>,
}

fn answered(supported: bool, error: Option<String>) -> DeviceResult {
    DeviceResult { supported, error }
}

fn request_answer(what: &'static str) -> impl FnOnce(Event) -> Result<DeviceResult, Error> + Send {
    move |event| match event {
        Event::Vibrate(answer) | Event::Orientation(answer) | Event::SystemBars(answer) => {
            Ok(answered(answer.supported, answer.error))
        }
        _ => unexpected(what),
    }
}

fn position_of(
    supported: bool,
    position: Option<GeoPosition>,
    code: Option<String>,
    error: Option<String>,
) -> PositionResult {
    PositionResult {
        supported,
        position,
        code,
        error,
    }
}

fn finite_ms(value: Option<f64>, name: &str) -> Result<Option<f64>, Error> {
    match value {
        None => Ok(None),
        Some(ms) if ms.is_finite() && ms >= 0.0 => Ok(Some(ms.min(3_600_000.0))),
        Some(_) => super::invalid(format!(
            "{name} must be a finite number of milliseconds >= 0"
        )),
    }
}

const LOCATION_PERMISSIONS: [&str; 2] = ["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"];

/// Asks for the location permissions (Android): the result to give when none was granted.
async fn location_denied(window: Option<Arc<str>>) -> Option<PositionResult> {
    let asked = with_state(|state| {
        super::dialogs::permissions(
            state,
            &window,
            "request",
            LOCATION_PERMISSIONS.map(String::from).to_vec(),
        )
    })?;
    let states = asked.await.ok()?;
    if states
        .values()
        .any(|state| *state == super::dialogs::PermissionState::Granted)
    {
        return None;
    }
    Some(position_of(
        true,
        None,
        Some("denied".into()),
        Some("Location permission denied (Android: declare ACCESS_FINE_LOCATION or ACCESS_COARSE_LOCATION in the app's permissions)".into()),
    ))
}

/// Runs `task` on the app thread (now there, else posted) and completes the request with it. It
/// belongs to no component: as TypeScript's promise, it runs to its end when the one that asked
/// unmounts first.
fn on_app_thread<T: Send + 'static, F: std::future::Future<Output = Result<T, Error>> + 'static>(
    app: &AppHandle,
    task: impl FnOnce(AppHandle) -> F + Send + 'static,
) -> Request<T> {
    let (request, resolver) = Request::new();
    app.on_app(move |app| {
        let future = task(app.clone());
        crate::reactive::unowned(|| {
            super::executor::spawn_local(async move { resolver.resolve(future.await) })
        });
    });
    request
}

/// Window `window` closed: its keep-alive holds go, as when TypeScript's app (its window) closes,
/// and the keep-alive follows the holds left.
pub(crate) fn window_closed(state: &mut State, window: &Arc<str>) {
    let before = state.device.holds.len();
    state
        .device
        .holds
        .retain(|(_, at, _)| at.as_ref() != Some(window));
    if state.device.holds.len() != before {
        drop(send_keep_alive(state));
    }
}

/// Sends the keep-alive the holds ask for (the latest one's notification) to the first window:
/// the background service is the process's, and the window a hold was made in may be gone.
fn send_keep_alive(state: &mut State) -> Request<KeepAliveResult> {
    let shown = state
        .device
        .holds
        .last()
        .map(|(_, _, options)| options.clone());
    state.request(
        &None,
        move |request_id| {
            Command::KeepAlive(host::KeepAlive {
                request_id,
                active: shown.is_some(),
                title: shown
                    .as_ref()
                    .map(|shown| shown.title.clone())
                    .unwrap_or_default(),
                text: shown.map(|shown| shown.text).unwrap_or_default(),
            })
        },
        |event| match event {
            Event::KeepAlive(answer) => Ok(KeepAliveResult {
                supported: answer.supported,
                error: answer.error,
            }),
            _ => unexpected("keep_alive"),
        },
    )
}

/// Sends the keep-alive the holds ask for, once POST_NOTIFICATIONS was asked for.
async fn sync_keep_alive() -> Result<KeepAliveResult, Error> {
    let ask = with_state(|state| {
        let first = !state.device.holds.is_empty() && !state.device.asked;
        state.device.asked |= first;
        first.then(|| {
            super::dialogs::permissions(state, &None, "request", vec!["POST_NOTIFICATIONS".into()])
        })
    })
    .flatten();
    if let Some(ask) = ask {
        let _ = ask.await;
    }
    with_state(send_keep_alive).ok_or(Error::Closed)?.await
}

impl KeepAlive {
    /// The notification's new title and text.
    pub fn update(&self, options: KeepAliveOptions) -> Request<KeepAliveResult> {
        let hold = self.hold;
        on_app_thread(&self.app, move |_| async move {
            let held = with_state(|state| {
                let holds = &mut state.device.holds;
                let at = holds.iter().position(|(id, _, _)| *id == hold)?;
                let (_, window, _) = holds.remove(at);
                holds.push((hold, window, options));
                Some(())
            })
            .flatten();
            if held.is_none() {
                return super::invalid("keep_alive was released");
            }
            sync_keep_alive().await
        })
    }

    /// Lets the hold go; the last one ends the keep-alive.
    pub fn release(&self) -> Request<()> {
        let hold = self.hold;
        on_app_thread(&self.app, move |_| async move {
            let held = with_state(|state| {
                let before = state.device.holds.len();
                state.device.holds.retain(|(id, _, _)| *id != hold);
                state.device.holds.len() != before
            })
            .unwrap_or(false);
            if held && let Err(error) = sync_keep_alive().await {
                super::report(format!("keep_alive: {error}"));
            }
            Ok(())
        })
    }
}

impl SpeechSession {
    /// Ends listening: `result` completes with what was heard.
    pub fn stop(&self) {
        let (session, window) = (self.session.clone(), self.window.clone());
        if let Some(app) = super::active() {
            app.on_app(move |_| {
                let finished = with_state(|state| !state.device.sessions.contains_key(&session))
                    .unwrap_or(true);
                if !finished {
                    crate::app::queue(super::wrap(
                        &window,
                        Command::Speech(host::Speech {
                            action: "stop".into(),
                            session_id: session,
                            language: None,
                            partial_results: false,
                        }),
                    ));
                }
            });
        }
    }

    /// Ends listening at once: `result` completes with `code: "canceled"`.
    pub fn cancel(&self) {
        let (session, window) = (self.session.clone(), self.window.clone());
        if let Some(app) = super::active() {
            app.on_app(move |_| {
                let finish = with_state(|state| state.device.sessions.remove(&session)).flatten();
                if let Some(Session {
                    finish: Some(finish),
                    ..
                }) = finish
                {
                    crate::app::queue(super::wrap(
                        &window,
                        Command::Speech(host::Speech {
                            action: "cancel".into(),
                            session_id: session,
                            language: None,
                            partial_results: false,
                        }),
                    ));
                    finish.resolve(Ok(SpeechResult {
                        supported: true,
                        text: None,
                        code: Some("canceled".into()),
                        error: None,
                    }));
                }
            });
        }
    }
}

fn check_alias(alias: &str) -> Result<(), Error> {
    let valid = (1..=64).contains(&alias.len())
        && alias
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if valid {
        Ok(())
    } else {
        super::invalid("secure store alias must be 1-64 letters, digits, '.', '_' or '-'")
    }
}

fn sealed_path(alias: &str) -> PathBuf {
    super::window_state::tarve_file("secure-store").join(format!("{alias}.sealed"))
}

/// Waits for the alias's turn (seals, opens and deletes of one alias take turns).
fn turn(alias: &str) -> Request<()> {
    with_state(|state| {
        let turn = state.device.turns.entry(alias.to_string()).or_default();
        if !turn.busy {
            turn.busy = true;
            return Request::done(Ok(()));
        }
        let (request, resolver) = Request::new();
        turn.waiting.push_back(resolver);
        request
    })
    .unwrap_or_else(|| Request::done(Err(Error::Closed)))
}

/// The alias's turn, taken: dropped (its work done, failed or dropped half-way), it goes to the
/// next seal, open or delete of the alias.
struct HeldTurn(String);

impl Drop for HeldTurn {
    fn drop(&mut self) {
        let next = with_state(|state| {
            let turn = state.device.turns.get_mut(&self.0)?;
            match turn.waiting.pop_front() {
                Some(next) => Some(next),
                None => {
                    state.device.turns.remove(&self.0);
                    None
                }
            }
        })
        .flatten();
        if let Some(next) = next {
            next.resolve(Ok(()));
        }
    }
}

/// One `secureStore` request: `data` the bytes to seal or open; Linux files the keyring item
/// under the sealed file's path.
async fn store(
    action: &'static str,
    alias: &str,
    data: Option<Vec<u8>>,
) -> Result<host::BytesAnswer, Error> {
    let alias = alias.to_string();
    let file =
        cfg!(target_os = "linux").then(|| sealed_path(&alias).to_string_lossy().into_owned());
    host::install_secure_store();
    let answer = with_state(move |state| {
        state.request(
            &None,
            move |request_id| {
                Command::SecureStore(host::SecureStore {
                    request_id,
                    action: action.into(),
                    alias,
                    data: data.map(Into::into),
                    file,
                })
            },
            |event| match event {
                Event::SecureStore(answer) => Ok(answer),
                _ => unexpected("secure store"),
            },
        )
    })
    .ok_or(Error::Closed)?;
    answer.await
}

fn outcome(answer: &host::BytesAnswer) -> SecureStoreResult {
    SecureStoreResult {
        supported: answer.supported,
        error: answer.error.clone(),
    }
}

fn held(path: &std::path::Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_default()
}

/// Writes `bytes` to `path` through a temporary file, durably on Linux (the keyring keeps the
/// earlier secret until the file names the new one).
fn write_sealed(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = PathBuf::from(format!("{}.tmp", path.display()));
    let _ = std::fs::remove_file(&temporary);
    {
        let mut file = std::fs::File::create(&temporary)?;
        std::io::Write::write_all(&mut file, bytes)?;
        if cfg!(target_os = "linux") {
            file.sync_all()?;
        }
    }
    std::fs::rename(&temporary, path)
}

async fn seal(alias: String, bytes: Vec<u8>) -> Result<SecureStoreResult, Error> {
    let answer = store("seal", &alias, Some(bytes)).await?;
    let (Some(sealed), None) = (&answer.data, &answer.error) else {
        return Ok(outcome(&answer));
    };
    let sealed = sealed.to_vec();
    let path = sealed_path(&alias);
    if let Err(error) = write_sealed(&path, &sealed) {
        if cfg!(target_os = "linux") {
            // The file still names the earlier secret (or none): the new item goes.
            let before = held(&path);
            let _ = store("keep", &alias, (!before.is_empty()).then_some(before)).await;
        }
        return Err(error.into());
    }
    if !cfg!(target_os = "linux") {
        return Ok(outcome(&answer));
    }
    // The rename on disk before the earlier item goes: a power cut must not bring back a file
    // naming a removed item.
    let synced = path.parent().map_or(Ok(()), |dir| {
        std::fs::File::open(dir).and_then(|dir| dir.sync_all())
    });
    if let Err(error) = synced {
        return Ok(SecureStoreResult {
            supported: true,
            error: Some(format!(
                "the secret is sealed, but the earlier one stays in the keyring: {error}"
            )),
        });
    }
    let kept = store("keep", &alias, Some(sealed)).await?;
    Ok(match kept.error {
        Some(error) => SecureStoreResult {
            supported: true,
            error: Some(format!(
                "the secret is sealed, but the earlier one stays in the keyring: {error}"
            )),
        },
        None => outcome(&answer),
    })
}

impl SecureStore {
    fn app(&self) -> AppHandle {
        self.app
            .clone()
            .unwrap_or_else(|| super::active_app("SECURE_STORE"))
    }

    /// In the alias's turn, on the app thread.
    fn in_turn<T: Send + 'static, F: std::future::Future<Output = Result<T, Error>> + 'static>(
        &self,
        alias: &str,
        work: impl FnOnce(String) -> F + Send + 'static,
    ) -> Request<T> {
        if let Err(error) = check_alias(alias) {
            return Request::done(Err(error));
        }
        let alias = alias.to_string();
        on_app_thread(&self.app(), move |_| async move {
            turn(&alias).await?;
            let _turn = HeldTurn(alias.clone());
            work(alias).await
        })
    }

    /// Seals `data` under `alias`.
    pub fn seal(&self, alias: &str, data: impl Into<Vec<u8>>) -> Request<SecureStoreResult> {
        let data = data.into();
        self.in_turn(alias, move |alias| seal(alias, data))
    }

    /// What is sealed under `alias`.
    pub fn open(&self, alias: &str) -> Request<SecureStoreOpenResult> {
        self.in_turn(alias, |alias| async move {
            let path = sealed_path(&alias);
            if !path.exists() {
                return Ok(SecureStoreOpenResult {
                    supported: true,
                    data: None,
                    error: None,
                });
            }
            let answer = store("open", &alias, Some(std::fs::read(&path)?)).await?;
            let data = if answer.error.is_none() {
                answer.data.as_ref().map(|data| data.to_vec())
            } else {
                None
            };
            Ok(SecureStoreOpenResult {
                supported: answer.supported,
                data,
                error: answer.error,
            })
        })
    }

    /// Whether something is sealed under `alias`.
    pub fn has(&self, alias: &str) -> Result<bool, Error> {
        check_alias(alias)?;
        Ok(sealed_path(alias).exists())
    }

    /// Forgets `alias`: the sealed bytes and, on Android, the key.
    pub fn delete(&self, alias: &str) -> Request<SecureStoreResult> {
        self.in_turn(alias, |alias| async move {
            let path = sealed_path(&alias);
            let sealed = if cfg!(target_os = "linux") {
                held(&path)
            } else {
                Vec::new()
            };
            let _ = std::fs::remove_file(&path);
            Ok(outcome(
                &store("delete", &alias, (!sealed.is_empty()).then_some(sealed)).await?,
            ))
        })
    }
}

/// A watched position or a dictation's phase.
pub(crate) fn observe(event: &Event) {
    match event {
        Event::Position(update) => {
            let callback = with_state(|state| {
                let callback = state.device.watches.get(&update.watch_id).cloned();
                // A watch that cannot start ends there.
                if update.position.is_none()
                    && matches!(update.code.as_deref(), Some("unsupported" | "denied"))
                {
                    state.device.watches.remove(&update.watch_id);
                }
                callback
            })
            .flatten();
            if let Some(callback) = callback {
                let result = position_of(
                    update.supported,
                    update.position.clone(),
                    update.code.clone(),
                    update.error.clone(),
                );
                super::guard(|| callback(&result));
            }
        }
        Event::Speech(speech) => {
            let options = with_state(|state| {
                state
                    .device
                    .sessions
                    .get(&speech.session_id)
                    .map(|session| session.options.clone())
            })
            .flatten();
            let Some(options) = options else {
                return;
            };
            match speech.phase.as_str() {
                "ready" => {
                    if let Some(on_ready) = options.on_ready {
                        super::guard(|| on_ready());
                    }
                }
                "partial" => {
                    if let (Some(on_partial), Some(text)) = (
                        options.on_partial,
                        speech.text.as_deref().filter(|text| !text.is_empty()),
                    ) {
                        super::guard(|| on_partial(text));
                    }
                }
                "level" => {
                    if let (Some(on_level), Some(level)) = (options.on_level, speech.level) {
                        super::guard(|| on_level(level));
                    }
                }
                "end" => {
                    if let Some(on_end) = options.on_end {
                        super::guard(|| on_end());
                    }
                }
                "result" => {
                    let finish = with_state(|state| {
                        state
                            .device
                            .sessions
                            .remove(&speech.session_id)
                            .and_then(|session| session.finish)
                    })
                    .flatten();
                    if let Some(finish) = finish {
                        finish.resolve(Ok(SpeechResult {
                            supported: speech.supported.unwrap_or(true),
                            text: speech.text.clone().filter(|text| !text.is_empty()),
                            code: speech.code.clone(),
                            error: speech.error.clone(),
                        }));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// A random id of a watch or a session.
fn unique_id(prefix: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    format!("{prefix}-{:016x}", hasher.finish())
}

methods! { METHODS;
    /// Opens the system's share sheet; completes once it is shown.
    pub fn share(&self, options: ShareOptions) -> Result<Request<DeviceResult>, Error> {
        host::install_share();
        if options.text.is_none() && options.url.is_none() && options.files.is_empty() {
            return super::invalid("share needs text, a url or files");
        }
        if options.files.iter().any(String::is_empty) {
            return super::invalid("share files must be paths");
        }
        let cwd = std::env::current_dir().unwrap_or_default();
        let files = options.files.iter().map(|file| if std::path::Path::new(file).is_absolute() { file.clone() } else { cwd.join(file).to_string_lossy().into_owned() }).collect();
        Ok(self.request(
            move |request_id| Command::Share(host::Share { request_id, title: options.title, text: options.text, url: options.url, files }),
            |event| match event {
                Event::Share(answer) => Ok(answered(answer.supported, answer.error)),
                _ => unexpected("share"),
            },
        ))
    }

    /// One position fix (Android asks for the location permission first).
    pub fn get_current_position(&self, options: PositionOptions) -> Result<Request<PositionResult>, Error> {
        host::install_location();
        let timeout_ms = finite_ms(options.timeout_ms, "timeout_ms")?.unwrap_or(30_000.0);
        let maximum_age_ms = finite_ms(options.maximum_age_ms, "maximum_age_ms")?.unwrap_or(0.0);
        Ok(on_app_thread(self, move |app| async move {
            if let Some(denied) = location_denied(app.window.clone()).await {
                return Ok(denied);
            }
            let answer = with_state(|state| {
                state.request(
                    &app.window,
                    move |request_id| {
                        Command::Location(host::Location { action: "get".into(), request_id, high_accuracy: options.high_accuracy, timeout_ms: Some(timeout_ms), maximum_age_ms: Some(maximum_age_ms) })
                    },
                    |event| match event {
                        Event::Location(answer) => Ok(position_of(answer.supported, answer.position, answer.code, answer.error)),
                        _ => unexpected("location"),
                    },
                )
            })
            .ok_or(Error::Closed)?;
            answer.await
        }))
    }

    /// Calls `callback` with each position change until the subscription is removed. App thread
    /// only.
    pub fn watch_position(&self, callback: impl Fn(&PositionResult) + 'static, high_accuracy: bool) -> Subscription {
        self.app_thread("watch_position");
        host::install_location();
        let id = unique_id("watch");
        let callback: Watch = Rc::new(callback);
        with_state(|state| state.device.watches.insert(id.clone(), callback.clone()));
        let window = self.window.clone();
        let watch = id.clone();
        super::executor::spawn_local(async move {
            let denied = location_denied(window.clone()).await;
            let watching = with_state(|state| state.device.watches.contains_key(&watch)).unwrap_or(false);
            if !watching {
                return;
            }
            if let Some(denied) = denied {
                with_state(|state| state.device.watches.remove(&watch));
                super::guard(|| callback(&denied));
                return;
            }
            crate::app::queue(super::wrap(&window, Command::Location(host::Location { action: "watch".into(), request_id: watch, high_accuracy, timeout_ms: None, maximum_age_ms: None })));
        });
        let window = self.window.clone();
        Subscription::new(move || {
            if with_state(|state| state.device.watches.remove(&id)).flatten().is_some() {
                crate::app::queue(super::wrap(&window, Command::Location(host::Location { action: "clear".into(), request_id: id, high_accuracy: false, timeout_ms: None, maximum_age_ms: None })));
            }
        })
    }

    /// The biometric check (Windows Hello, Android's prompt) with `reason` as its message.
    pub fn authenticate(&self, reason: &str) -> Result<Request<AuthenticateResult>, Error> {
        host::install_authenticate();
        if reason.trim().is_empty() {
            return super::invalid("authenticate needs a reason");
        }
        let reason = reason.to_string();
        Ok(self.request(
            move |request_id| Command::Authenticate(host::Authenticate { request_id, reason }),
            |event| match event {
                Event::Authenticate(answer) => Ok(AuthenticateResult { supported: answer.supported, success: answer.success, code: answer.code, error: answer.error }),
                _ => unexpected("authenticate"),
            },
        ))
    }

    /// Dictation (Android asks for the microphone first). App thread only.
    pub fn recognize_speech(&self, options: SpeechOptions) -> Result<SpeechSession, Error> {
        self.app_thread("recognize_speech");
        host::install_device();
        if options.language.as_ref().is_some_and(|language| language.trim().is_empty()) {
            return super::invalid("recognize_speech language must be a BCP 47 tag");
        }
        let session = unique_id("speech");
        let (result, finish) = Request::new();
        let language = options.language.clone();
        let partial_results = options.on_partial.is_some();
        with_state(|state| state.device.sessions.insert(session.clone(), Session { options, finish: Some(finish) }));
        let window = self.window.clone();
        let id = session.clone();
        super::executor::spawn_local(async move {
            let asked = with_state(|state| super::dialogs::permissions(state, &window, "request", vec!["RECORD_AUDIO".into()]));
            let granted = match asked {
                Some(asked) => asked.await.map(|states| states.values().any(|state| *state == super::dialogs::PermissionState::Granted)),
                None => Err(Error::Closed),
            };
            let finish = |result: SpeechResult| {
                if let Some(Session { finish: Some(finish), .. }) = with_state(|state| state.device.sessions.remove(&id)).flatten() {
                    finish.resolve(Ok(result));
                }
            };
            match granted {
                _ if with_state(|state| !state.device.sessions.contains_key(&id)).unwrap_or(true) => {}
                Ok(true) => crate::app::queue(super::wrap(&window, Command::Speech(host::Speech { action: "start".into(), session_id: id.clone(), language, partial_results }))),
                Ok(false) => finish(SpeechResult {
                    supported: true,
                    text: None,
                    code: Some("denied".into()),
                    error: Some("Microphone permission denied (Android: declare RECORD_AUDIO in the app's permissions)".into()),
                }),
                Err(error) => finish(SpeechResult { supported: true, text: None, code: Some("unavailable".into()), error: Some(error.to_string()) }),
            }
        });
        Ok(SpeechSession { result, session, window: self.window.clone() })
    }

    /// Holds the app running in the background (Android); `release` lets it go.
    pub fn keep_alive(&self, options: KeepAliveOptions) -> KeepAlive {
        host::install_device();
        let (request, resolver) = Request::new();
        let (sender, receive) = std::sync::mpsc::channel();
        self.on_app(move |app| {
            let hold = with_state(|state| {
                state.device.next_hold += 1;
                let hold = state.device.next_hold;
                state.device.holds.push((hold, app.window.clone(), options));
                hold
            })
            .unwrap_or(0);
            let _ = sender.send(hold);
            crate::reactive::unowned(|| super::executor::spawn_local(async move { resolver.resolve(sync_keep_alive().await) }));
        });
        // On the app thread the hold is made at once; elsewhere this waits for the app thread.
        let hold = receive.recv().unwrap_or(0);
        KeepAlive { result: request, hold, app: self.clone() }
    }

    /// The app's secure store.
    pub fn secure_store(&self) -> SecureStore {
        SecureStore { app: Some(self.clone()) }
    }

    /// Vibrates `pattern` (ms on, off, on, ...).
    pub fn vibrate(&self, pattern: &[f64]) -> Result<Request<DeviceResult>, Error> {
        host::install_device();
        if pattern.iter().any(|ms| !ms.is_finite() || *ms < 0.0) {
            return super::invalid("vibrate pattern must be milliseconds >= 0");
        }
        let pattern = pattern.to_vec();
        Ok(self.request(move |request_id| Command::Vibrate(host::Vibrate { request_id, pattern }), request_answer("vibrate")))
    }

    pub fn haptic_feedback(&self, feedback: HapticFeedback) -> Request<HapticFeedbackResult> {
        host::install_device();
        self.request(
            move |request_id| Command::HapticFeedback(host::HapticFeedback { request_id, feedback: feedback.name().into() }),
            |event| match event {
                Event::HapticFeedback(answer) => Ok(HapticFeedbackResult { supported: answer.supported, performed: answer.performed, error: answer.error }),
                _ => unexpected("haptic_feedback"),
            },
        )
    }

    pub fn lock_orientation(&self, lock: OrientationLock) -> Request<DeviceResult> {
        host::install_device();
        self.request(move |request_id| Command::Orientation(host::Orientation { request_id, lock: Some(lock.name().into()) }), request_answer("lock_orientation"))
    }

    pub fn unlock_orientation(&self) -> Request<DeviceResult> {
        host::install_device();
        self.request(|request_id| Command::Orientation(host::Orientation { request_id, lock: None }), request_answer("unlock_orientation"))
    }

    pub fn set_system_bars(&self, options: SystemBarsOptions) -> Request<DeviceResult> {
        host::install_device();
        self.request(
            move |request_id| {
                Command::SystemBars(host::SystemBars {
                    request_id,
                    status_bar: options.status_bar,
                    navigation_bar: options.navigation_bar,
                    behavior: options.behavior.map(|behavior| behavior.name().into()),
                    icons: options.icons.map(|icons| icons.name().into()),
                    edge_to_edge: options.edge_to_edge,
                })
            },
            request_answer("set_system_bars"),
        )
    }

    /// The system's photo picker.
    pub fn pick_media(&self, options: PickMediaOptions) -> Result<Request<PickMediaResult>, Error> {
        host::install_device();
        let valid_mime = |mime: &str| {
            mime.split_once('/').is_some_and(|(kind, sub)| {
                matches!(kind, "image" | "video") && !sub.is_empty() && sub.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '+' | '*' | '-'))
            })
        };
        if options.mime_type.as_deref().is_some_and(|mime| !valid_mime(mime)) {
            return super::invalid("pick_media mime_type must be an image/… or video/… type");
        }
        if options.max == Some(0) {
            return super::invalid("pick_media max must be a whole number >= 1");
        }
        Ok(self.request(
            move |request_id| {
                Command::PickMedia(host::PickMedia { request_id, media: options.media.name().into(), mime_type: options.mime_type, multiple: options.multiple, max: options.max })
            },
            |event| match event {
                Event::PickMedia(answer) => Ok(PickMediaResult { supported: answer.supported, uris: answer.uris, error: answer.error }),
                _ => unexpected("pick_media"),
            },
        ))
    }

    /// A `content://` URI's bytes (Android).
    pub fn read_content(&self, uri: &str) -> Result<Request<ReadContentResult>, Error> {
        host::install_device();
        if !uri.starts_with("content://") {
            return super::invalid("read_content needs a content:// URI");
        }
        let uri = uri.to_string();
        Ok(self.request(
            move |request_id| Command::ReadContent(host::ReadContent { request_id, uri }),
            |event| match event {
                Event::ReadContent(answer) => {
                    let data = if answer.error.is_none() { answer.data.as_ref().map(|data| data.to_vec()) } else { None };
                    Ok(ReadContentResult { supported: answer.supported, data, error: answer.error })
                }
                _ => unexpected("read_content"),
            },
        ))
    }
}

functions! { FUNCTIONS;
    /// `AppHandle::authenticate` of the running app.
    pub fn authenticate(reason: &str) -> Result<Request<AuthenticateResult>, Error> {
        super::active_app("authenticate").authenticate(reason)
    }

    pub fn get_current_position(options: PositionOptions) -> Result<Request<PositionResult>, Error> {
        super::active_app("get_current_position").get_current_position(options)
    }

    pub fn haptic_feedback(feedback: HapticFeedback) -> Request<HapticFeedbackResult> {
        super::active_app("haptic_feedback").haptic_feedback(feedback)
    }

    pub fn keep_alive(options: KeepAliveOptions) -> KeepAlive {
        super::active_app("keep_alive").keep_alive(options)
    }

    pub fn lock_orientation(lock: OrientationLock) -> Request<DeviceResult> {
        super::active_app("lock_orientation").lock_orientation(lock)
    }

    pub fn move_to_background() {
        super::active_app("move_to_background").move_to_background();
    }

    pub fn on_share_received(listener: impl FnMut(&SharedContent, bool) + 'static) -> Subscription {
        super::active_app("on_share_received").on_share_received(listener)
    }

    pub fn pick_media(options: PickMediaOptions) -> Result<Request<PickMediaResult>, Error> {
        super::active_app("pick_media").pick_media(options)
    }

    pub fn read_content(uri: &str) -> Result<Request<ReadContentResult>, Error> {
        super::active_app("read_content").read_content(uri)
    }

    pub fn recognize_speech(options: SpeechOptions) -> Result<SpeechSession, Error> {
        super::active_app("recognize_speech").recognize_speech(options)
    }

    pub fn set_system_bars(options: SystemBarsOptions) -> Request<DeviceResult> {
        super::active_app("set_system_bars").set_system_bars(options)
    }

    pub fn share(options: ShareOptions) -> Result<Request<DeviceResult>, Error> {
        super::active_app("share").share(options)
    }

    pub fn unlock_orientation() -> Request<DeviceResult> {
        super::active_app("unlock_orientation").unlock_orientation()
    }

    pub fn vibrate(pattern: &[f64]) -> Result<Request<DeviceResult>, Error> {
        super::active_app("vibrate").vibrate(pattern)
    }

    pub fn watch_position(callback: impl Fn(&PositionResult) + 'static, high_accuracy: bool) -> Subscription {
        super::active_app("watch_position").watch_position(callback, high_accuracy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Message;
    use crate::prelude::*;
    use crate::testing::Headless;
    use std::cell::RefCell;
    use std::time::Duration;
    use tarve_native::host::{self, BytesAnswer, Command, Event, HostEvent};

    fn turn(app: &mut Headless) {
        app.advance(Duration::ZERO);
    }

    fn store_requests(commands: &[Command]) -> Vec<String> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SecureStore(request) => Some(request.request_id.clone()),
                _ => None,
            })
            .collect()
    }

    fn refused(request_id: &str) -> Message {
        let answer = BytesAnswer {
            data: None,
            error: Some("refused".into()),
            request_id: request_id.into(),
            supported: true,
        };
        Message::Native(HostEvent {
            event: Event::SecureStore(answer),
            window: None,
            held: false,
        })
    }

    #[test]
    fn an_alias_goes_on_when_the_component_that_sealed_unmounted_before_native_answered() {
        let shown = Rc::new(RefCell::new(None));
        let out = shown.clone();
        let handle = Rc::new(RefCell::new(None));
        let main = handle.clone();
        let mut app = Headless::new(
            move || {
                let show = signal(true);
                *out.borrow_mut() = Some(show);
                *main.borrow_mut() = Some(super::super::use_app());
                view! {
                    <div>
                        {move || show.get().then(|| {
                            let _sealing = super::super::use_app().secure_store().seal("tarve-test-turn", b"first".to_vec());
                            view! { <span>"child"</span> }
                        })}
                    </div>
                }
            },
            None,
        );
        turn(&mut app);
        let first = store_requests(&app.commands());
        assert_eq!(first.len(), 1, "the child's seal asked native");
        shown.borrow().unwrap().set(false);
        turn(&mut app);
        let sender = with_state(|state| state.sender.clone()).unwrap();
        sender.send(refused(&first[0])).unwrap();
        turn(&mut app);
        let handle: AppHandle = handle.borrow_mut().take().unwrap();
        let later = handle
            .secure_store()
            .seal("tarve-test-turn", b"later".to_vec());
        turn(&mut app);
        let next = store_requests(&app.commands());
        assert_eq!(
            next.len(),
            1,
            "the alias's turn stayed with the unmounted component"
        );
        sender.send(refused(&next[0])).unwrap();
        turn(&mut app);
        assert!(later.is_done());
        assert!(with_state(|state| state.device.turns.is_empty()).unwrap());
    }

    #[test]
    fn keep_alive_holds_go_with_their_window_and_end_the_keep_alive() {
        let handle = Rc::new(RefCell::new(None));
        let out = handle.clone();
        let mut app = Headless::new(
            move || {
                *out.borrow_mut() = Some(super::super::use_app());
                view! { <div /> }
            },
            None,
        );
        let handle = handle.borrow_mut().take().unwrap();
        let second = handle
            .open_window(
                || view! { <div /> },
                super::super::OpenWindowOptions {
                    id: Some("second".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let _held = second.keep_alive(KeepAliveOptions {
            title: "Sync".into(),
            text: String::new(),
        });
        turn(&mut app);
        app.commands();
        let sender = with_state(|state| state.sender.clone()).unwrap();
        sender
            .send(Message::Native(HostEvent {
                event: Event::Closed,
                window: Some("second".into()),
                held: false,
            }))
            .unwrap();
        turn(&mut app);
        assert!(with_state(|state| state.device.holds.is_empty()).unwrap());
        let commands = app.commands();
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::KeepAlive(host::KeepAlive { active: false, .. })
            )),
            "{commands:?}"
        );
    }
}
