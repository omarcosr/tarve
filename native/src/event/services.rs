//! What the system services and the diagnostics answer: device services, files, hotkeys, the
//! shell (jump list, taskbar, tray, notifications, message boxes), the system's state, media,
//! scenes, surfaces, plugins, and the debug snapshots (`layout`, `inspect`, `stats`). Fields are
//! declared in JSON key order (`json`), nested objects too.
use super::input::is_false;
use super::json::EventBytes;
use crate::protocol::Control;
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The answer to a request that only says whether it ran: `share`, `vibrate`, `orientation`,
/// `systemBars`, `keepAlive`, `keepAwake`, `showInFolder`, `moveToTrash`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// The answer to `share`.
pub type ShareAnswer = RequestAnswer;

/// The answer to a request for bytes (`readContent`, `secureStore`): the bytes, or why not.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BytesAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<EventBytes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// A position as `GeolocationPosition.coords` has it, with its `timestamp` (ms); `None` where
/// the source does not know.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoPosition {
    pub accuracy: f64,
    pub altitude: Option<f64>,
    pub altitude_accuracy: Option<f64>,
    pub heading: Option<f64>,
    pub latitude: f64,
    pub longitude: f64,
    pub speed: Option<f64>,
    pub timestamp: f64,
}

/// `location`: the answer to a one-time position request, or why there is none (`code`:
/// `unsupported`, `denied`, `unavailable`, `timeout`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocationAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<GeoPosition>,
    pub request_id: String,
    pub supported: bool,
}

/// `position`: a watched position moved, or the watch failed.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<GeoPosition>,
    pub supported: bool,
    pub watch_id: String,
}

/// `authenticate`: whether the biometric check passed, or why not (`code`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticateAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub success: bool,
    pub supported: bool,
}

/// `speech`: a dictation session's `phase` (`ready`, `partial` with `text`, `level` with
/// `level` 0..1, `end`, and last `result` with `text` or `code`, and `supported`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    pub phase: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supported: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `hapticFeedback`: `performed` is false when the user's settings turned haptics off.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HapticAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub performed: bool,
    pub request_id: String,
    pub supported: bool,
}

/// `pickMedia`: the URIs picked (none when canceled).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickMediaAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
    pub uris: Vec<String>,
}

/// Four sides, logical px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Insets {
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
    pub top: f64,
}

/// `safeArea`: what the system bars, the display cutout and the keyboard cover, and all of them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SafeArea {
    pub display_cutout: Insets,
    pub keyboard: Insets,
    pub safe_area: Insets,
    pub system_bars: Insets,
}

/// `fileIcon`: a file's or file type's icon, straight RGBA `width`×`height`, or why not.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIconAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rgba: Option<EventBytes>,
    pub supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
}

/// The user's standard directories (none set: left out) and the bases of app settings
/// (`config`), data and caches.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Directories {
    pub cache: String,
    pub config: String,
    pub data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documents: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloads: Option<String>,
    pub home: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<String>,
    pub temp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub videos: Option<String>,
}

/// `standardDirectories`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoriesAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directories: Option<Directories>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// `globalHotkey`: a system-wide hotkey is held (with the keys a Wayland desktop bound it to,
/// `trigger`) or let go, or why not (`code`: `conflict`, `invalid`, `unsupported`, `failed`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalHotkeyAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub registered: bool,
    pub request_id: String,
    pub supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
}

/// `globalHotkeyPress`: a held hotkey was pressed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GlobalHotkeyPress {
    pub accelerator: String,
}

/// A jump list item the user removed: the app leaves it out from then on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RemovedJumpListItem {
    pub args: Vec<String>,
    pub title: String,
}

/// `jumpList`: the list was written; `categories_hidden` when the user turned off recently
/// opened items.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JumpListAnswer {
    #[serde(skip_serializing_if = "is_false")]
    pub categories_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<RemovedJumpListItem>,
    pub request_id: String,
    pub supported: bool,
}

/// `messageBox`: the button pressed (its index; on a dismissal the cancel button, -1 without
/// one) and the checkbox's state.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageBoxAnswer {
    pub button: i64,
    pub checked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// `notificationClick`: a notification (`id`, with its `args`) or the tray balloon was clicked.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct NotificationClick {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// `trayAvailability`: whether icon `tray` can be seen, or why not.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrayAvailability {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub supported: bool,
    pub tray: String,
}

/// `tray`: a press on icon `tray` (`click`, `doubleClick`, `rightClick`), at a screen point
/// (physical px) where the system tells it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrayInput {
    pub action: &'static str,
    pub tray: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

/// `trayMenu`: the item `id` of icon `tray`'s menu was chosen.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrayMenuChoice {
    pub id: String,
    pub tray: String,
}

/// `trayRect`: icon `tray`'s screen rectangle (physical px), or why there is none.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayRectAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
    pub request_id: String,
    pub supported: bool,
    pub tray: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

/// `taskbarState`: whether the taskbar hides itself and stays on top (set first where asked).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarStateAnswer {
    pub always_on_top: bool,
    pub auto_hide: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// `appBarChange`: what the shell told a docked AppBar (`fullscreenOpen`, `fullscreenClose`,
/// `taskbarState`, `position`, `arrangeStart`, `arrangeEnd`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct AppBarNotice {
    pub change: &'static str,
}

/// `power`: whether the system runs on battery (`None`: unknown), and `event` for a suspend or a
/// resume. `on_battery` is absent (`None`) when the state could not be read.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_battery: Option<Option<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub supported: bool,
}

/// `battery`, as the DOM Battery Status API has it (each reading absent, `None`, when the state
/// could not be read; seconds; level 0–1).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charging: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charging_time: Option<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discharging_time: Option<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<Option<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub present: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub supported: bool,
}

/// `network`: online, and on a metered connection (inner `None`: unknown).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metered: Option<Option<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub online: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub supported: bool,
}

/// `memoryPressure`: the system is low on memory.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryPressure {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub low: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub supported: bool,
}

/// `locale`: the user's languages and regional formats (Unicode CLDR date patterns; first day of
/// the week 1 Monday … 7 Sunday); each reading absent (`None`) when they could not be read.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency_symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimal_separator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_day_of_week: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_locale: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_separator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hour12: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_date: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_time: Option<String>,
    pub supported: bool,
}

/// `startAtLogin`: whether the system starts the app at sign-in.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartAtLoginAnswer {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// `sessionEnd`: the OS ends the session (`reason`: `shutdown`, `logoff`, ...); it waits for
/// `sessionEndReady` within the hold.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionEnd {
    pub reason: String,
}

/// `webSignIn` (Android): the cookie the sign-in page set (`Some(None)`: none), or why it could
/// not start (`cookie` absent, `None`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSignInAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookie: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
}

/// `permissions`: each permission asked for and its state (`granted`, `denied`, ...), by name.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub results: BTreeMap<String, String>,
}

/// An audio or text track of a media element.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct MediaTrack {
    /// The stream's codec (`aac`, `ac3`, ...): Windows' file reader alone tells it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    pub enabled: bool,
    pub id: u32,
    pub label: String,
    pub language: String,
    /// A decoder here turns it into sound; told where the path can tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playable: Option<bool>,
}

/// `media`: an audio or video element's `event` (`loadedmetadata`, `play`, `timeupdate`, ...)
/// with its state; `audiotracks` and `texttracks` carry the track lists, `cuechange` the cue.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_tracks: Option<Vec<MediaTrack>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffered: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue_text: Option<String>,
    pub duration: Option<f64>,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    pub id: String,
    pub paused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_tracks: Option<Vec<MediaTrack>>,
    pub time: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_width: Option<u32>,
}

impl MediaState {
    /// An element's `event` with its state, before what the event adds.
    pub(crate) fn new(
        id: &str,
        event: &str,
        time: f64,
        duration: Option<f64>,
        paused: bool,
    ) -> Self {
        Self {
            audio_tracks: None,
            buffered: None,
            cue_text: None,
            duration,
            event: event.to_string(),
            filename: None,
            id: id.to_string(),
            paused,
            text_tracks: None,
            time,
            video_height: None,
            video_width: None,
        }
    }
}

/// `media` with `event: "error"`: why an element cannot play, as `MediaError.code` (`network`,
/// `format`, `decode`, `aborted`).
#[derive(Clone, Debug, PartialEq)]
pub struct MediaError {
    pub code: &'static str,
    pub id: String,
    pub message: String,
}

impl Serialize for MediaError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("MediaError", 4)?;
        state.serialize_field("code", self.code)?;
        state.serialize_field("event", "error")?;
        state.serialize_field("id", &self.id)?;
        state.serialize_field("message", &self.message)?;
        state.end()
    }
}

/// `scene`: a model's `loaded` (its clips, vertices and triangles) or `error` (`message`), or
/// the scene's own `error`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SceneEvent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clips: Option<Vec<String>>,
    pub event: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertices: Option<usize>,
}

impl SceneEvent {
    pub(crate) fn error(id: &str, message: impl Into<String>) -> Self {
        Self {
            clips: None,
            event: "error",
            id: id.to_string(),
            message: Some(message.into()),
            triangles: None,
            vertices: None,
        }
    }
}

/// `surface`: a `<surface>`'s `event` (`ready`, `resize`, `frame`, `destroyed`) and its size in
/// device px. `ready` names how it presents: the native view's `handle` and `handle_type`, and
/// in `message` why it fell back to frames.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceEvent {
    pub event: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle_type: Option<&'static str>,
    pub height: u32,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub scale: f64,
    pub width: u32,
}

fn base64<S: Serializer>(bytes: &Arc<[u8]>, serializer: S) -> Result<S::Ok, S::Error> {
    use base64::Engine as _;
    serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// `pluginEvent`: bytes a native plugin sent on `channel` (`tarve_plugin_emit`). JSON has them
/// as base64 always, whatever the host takes other bytes as.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PluginEvent {
    pub channel: String,
    #[serde(serialize_with = "base64")]
    pub data: Arc<[u8]>,
}

/// Whether the app is in front of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Lifecycle {
    Active,
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "Android sends it")
    )]
    Inactive,
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "Android sends it")
    )]
    Background,
}

/// `lifecycle` (Android): the activity's state changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LifecycleChange {
    pub state: Lifecycle,
}

/// `open` (Android): URLs and files the app was opened with; `initial` when they started it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OpenRequest {
    pub files: Vec<String>,
    pub initial: bool,
    pub urls: Vec<String>,
}

/// `shareReceived` (Android): what another app shared with this one (the files copied to paths).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareReceived {
    pub files: Vec<String>,
    pub initial: bool,
    pub mime_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A rectangle, logical px.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Rect {
    pub height: f64,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// A grid item's area.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GridItem {
    pub height: f64,
    pub id: String,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// A grid's track edges (start and end of each column and row) and where its items went.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GridTracks {
    pub columns: Vec<[f64; 2]>,
    pub items: Vec<GridItem>,
    pub rows: Vec<[f64; 2]>,
}

/// What `layout` with `detail` adds to a box: its margin, border and padding, and a grid's tracks.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LayoutDetail {
    pub border: Insets,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<GridTracks>,
    pub margin: Insets,
    pub padding: Insets,
}

/// A node's laid-out box: its content box (`width`, `height`), where its border box sits in the
/// window and how large it is, and a scroll area's offsets and reach.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBox {
    pub border_height: f64,
    pub border_width: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<LayoutDetail>,
    pub height: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_max_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_max_y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_y: Option<f64>,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// `layout`: the boxes of the nodes asked for that are on screen, by id (a map: its keys are the
/// app's ids).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAnswer {
    pub boxes: BTreeMap<String, LayoutBox>,
    pub request_id: String,
}

/// An item of the drawn edit menu.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EditMenuItem {
    pub action: &'static str,
    pub enabled: bool,
    pub height: f64,
    pub highlighted: bool,
    pub label: String,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// The drawn edit menu: where it is, its target field and its items.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EditMenuSnapshot {
    pub height: f64,
    pub items: Vec<EditMenuItem>,
    pub target: String,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// An item of a level of the drawn popup menu.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PopupMenuItem {
    pub checked: bool,
    pub enabled: bool,
    pub height: f64,
    pub highlighted: bool,
    pub id: Option<String>,
    pub label: Option<String>,
    pub radio: Option<String>,
    pub separator: bool,
    pub submenu: bool,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// A level (the menu, then each submenu open) of the drawn popup menu.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PopupMenuLevel {
    pub height: f64,
    pub items: Vec<PopupMenuItem>,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// The drawn popup menu's open levels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PopupMenuSnapshot {
    pub levels: Vec<PopupMenuLevel>,
}

/// A selection handle shown (`start`, `end`, `caret`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TouchHandle {
    pub handle: &'static str,
    pub height: f64,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// An item of the touch selection toolbar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ToolbarItem {
    pub action: &'static str,
    pub height: f64,
    pub label: String,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// The touch selection toolbar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TouchToolbar {
    pub height: f64,
    pub items: Vec<ToolbarItem>,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// The touch selection: its handles shown, its toolbar, and the node selected in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TouchSelectionSnapshot {
    pub handles: Vec<TouchHandle>,
    pub target: String,
    pub toolbar: Option<TouchToolbar>,
}

/// Where a virtual list's scroll is anchored: the row at its top and how far into it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VirtualListAnchor {
    pub index: usize,
    pub key: String,
    pub offset: f64,
}

/// A node as `inspect` saw it: its border box from its parent's content, scroll, text, control
/// and where motion draws it (`animated_box`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeSnapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animated_box: Option<Rect>,
    pub control: Option<Control>,
    pub height: f64,
    pub id: String,
    pub kind: String,
    pub scroll: f64,
    pub scroll_max: f64,
    pub scroll_max_x: f64,
    pub scroll_max_y: f64,
    pub scroll_x: f64,
    pub scroll_y: f64,
    pub text: String,
    pub virtual_list_anchor: Option<VirtualListAnchor>,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// Where the IME's candidate window goes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeSnapshot {
    pub cursor_area: Option<Rect>,
    pub enabled: bool,
    pub target: String,
}

/// What `inspect` reads of a window: its size, frames and counters, the nodes, the drawn menus,
/// and where focus and the pointer are. The renderer's and the window's own readings (`window`)
/// come from a native window, not from the browser build.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectSnapshot {
    pub active_motions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composed_spins: Option<usize>,
    pub edit_menu: Option<EditMenuSnapshot>,
    pub focused: Option<String>,
    pub fps: usize,
    pub frames: u64,
    pub glyph_rasterizations: Option<u64>,
    pub height: f64,
    pub hovered: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ime: Option<Option<ImeSnapshot>>,
    pub layout_nodes: usize,
    pub layout_nodes_created: u64,
    pub layouts: u64,
    pub measure_calls: u64,
    pub nodes: Vec<NodeSnapshot>,
    pub painted_nodes: u64,
    pub paints: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub popup_menu: Option<Option<PopupMenuSnapshot>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renderer: Option<String>,
    pub scale: f64,
    pub shapes: u64,
    pub touch_selection: Option<TouchSelectionSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transparency_effects: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turning_spins: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_layer_error: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_layers: Option<usize>,
    pub width: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_alpha: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
}

/// `inspect` (debug windows).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectAnswer {
    pub request_id: String,
    pub snapshot: InspectSnapshot,
}

/// A sample's count and percentiles, ms (or a count, for `updates`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SampleSummary {
    pub count: usize,
    pub max: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}

/// How long each frame phase took, over the recent frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FramePhases {
    pub apply: SampleSummary,
    pub event_wait: SampleSummary,
    pub frame: SampleSummary,
    pub gpu: SampleSummary,
    pub layout: SampleSummary,
    pub paint: SampleSummary,
    pub present: SampleSummary,
    pub scene: SampleSummary,
}

/// From an input to the frame that showed the app's answer, by stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputLatency {
    pub apply: SampleSummary,
    pub early_frames: u32,
    pub frame: SampleSummary,
    pub js: SampleSummary,
    pub to_frame: SampleSummary,
    pub to_vblank: SampleSummary,
    pub total: SampleSummary,
    pub unframed: u32,
    pub updates: SampleSummary,
    pub wake: SampleSummary,
}

/// The process's memory, MB: video memory and the native heap's live bytes where read.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryReading {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_mb: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_live_mb: Option<f64>,
    pub private_mb: f64,
    pub working_set_mb: f64,
}

/// The memory at a startup stage, and when it came (ms since start).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStage {
    pub label: &'static str,
    pub ms: f64,
    pub private_mb: f64,
    pub working_set_mb: f64,
}

/// The memory by startup stage and now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MemoryReport {
    pub current: Option<MemoryReading>,
    pub stages: Vec<MemoryStage>,
}

/// What decoded and encoded images hold, MB.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageMemory {
    pub decoded_mb: f64,
    pub encoded_mb: f64,
}

/// `stats`: frame phases, input latency, memory and images; the browser build measures none of
/// them (`phases` and `memory` `None`, the others left out).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<ImageMemory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<InputLatency>,
    pub memory: Option<MemoryReport>,
    pub phases: Option<FramePhases>,
}

/// The answer to `stats`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsAnswer {
    pub request_id: String,
    pub stats: Stats,
}
