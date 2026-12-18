//! Commands the runtime answers with an event carrying the same `requestId`.
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDialogFilter {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub extensions: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDialogOptions {
    pub title: Option<String>,
    pub directory: Option<String>,
    pub file_name: Option<String>,
    #[serde(default)]
    pub filters: Vec<FileDialogFilter>,
}

/// A native open or save dialog; answered by a `fileDialog` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDialog {
    pub mode: String,
    #[serde(default)]
    pub options: FileDialogOptions,
    pub request_id: String,
}

/// `app.checkPermissions` (`action: "check"`) and `app.requestPermissions` (`"request"`);
/// answered by a `permissions` event mapping each name to "granted", "prompt" or "denied".
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    pub action: String,
    pub permissions: Vec<String>,
    pub request_id: String,
}

/// `share(...)`: the system share sheet; answered by a `share` event once it is shown
/// (`supported: false` where the platform has none).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub struct Share {
    pub request_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

/// `getCurrentPosition` (`action: "get"`, one `location` event), `watchPosition` (`"watch"`,
/// `position` events whose `watchId` is `request_id`) and its stop (`"clear"`, no answer).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub struct Location {
    pub action: String,
    pub request_id: String,
    #[serde(default)]
    pub high_accuracy: bool,
    #[serde(default)]
    pub timeout_ms: Option<f64>,
    #[serde(default)]
    pub maximum_age_ms: Option<f64>,
}

/// `recognizeSpeech(...)`: `start` a dictation session, `stop` it (the result follows) or
/// `cancel` it (no result). Answered by `speech` events carrying the same `session_id`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct Speech {
    pub action: String,
    pub session_id: String,
    /// BCP 47 tag (`pt-BR`); the system language when absent.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub partial_results: bool,
}

/// `authenticate({ reason })`: a biometric (or device credential) check; answered by an
/// `authenticate` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub struct Authenticate {
    pub request_id: String,
    pub reason: String,
}

/// `keepAlive(...)`: Android keeps the process running in the background (a foreground service
/// with an ongoing notification) while `active`; answered by a `keepAlive` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct KeepAlive {
    pub request_id: String,
    pub active: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
}

/// `secureStore`: `seal` encrypts `data` (base64 or a byte handle) with a key only this app and
/// device can use, `open` decrypts what `seal` made, `delete` drops the key. Answered by a
/// `secureStore` event. `file` is where the caller keeps the sealed bytes (an absolute path): the
/// Linux keyring files its item under it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecureStore {
    pub request_id: String,
    pub action: String,
    pub alias: String,
    #[serde(default)]
    pub data: Option<crate::byte_handles::Payload>,
    #[serde(default)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub file: Option<String>,
}

/// `showInFolder(path)` and `moveToTrash(path)`: an absolute path; answered by a `showInFolder`
/// or `moveToTrash` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub struct FilePath {
    pub request_id: String,
    pub path: String,
}

/// `fileIcon(...)`: the icon of the file at `path` (absolute) or of the file type `extension`,
/// `size` px square; answered by a `fileIcon` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub struct FileIcon {
    pub request_id: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub extension: Option<String>,
    #[serde(default = "default_icon_size")]
    pub size: u32,
}

fn default_icon_size() -> u32 {
    32
}

/// `app.clipboard`: `read` one `format` (`text` when absent) of the system clipboard, or `write`
/// it in place of what the clipboard held: `text`; `html`, with `text` as its plain-text
/// alternative; `image`; `files` (paths). `sensitive` keeps the write out of clipboard history,
/// cloud sync and clipboard managers. arboard on desktops, the activity's ClipboardManager on
/// Android (text only); answered by a `clipboard` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clipboard {
    pub request_id: String,
    pub action: String,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub html: Option<String>,
    #[serde(default)]
    pub image: Option<Box<crate::protocol::ImageSource>>,
    #[serde(default)]
    pub files: Option<Vec<String>>,
    #[serde(default)]
    pub sensitive: bool,
}

/// `registerGlobalHotkey` (`action: "register"`), `unregisterGlobalHotkey` (`"unregister"`) and
/// `unregisterAllGlobalHotkeys` (`"unregisterAll"`): system-wide hotkeys (src/global_hotkeys.rs),
/// named by their canonical `accelerator`. `description` says what one does, for the Wayland
/// portal's dialog. Answered by a `globalHotkey` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalHotkey {
    pub request_id: String,
    pub action: String,
    #[serde(default)]
    pub accelerator: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// `startAtLogin()` (no `enabled`) and `setStartAtLogin(enabled)`: the entry that has the system
/// start the app at sign-in (crate::system_state); answered by a `startAtLogin` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub struct StartAtLogin {
    pub request_id: String,
    /// Names the entry: the Windows Run value, the Linux autostart file.
    pub id: String,
    /// The autostart entry's display name; Windows lists Run values by `id`.
    #[serde(default)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub name: String,
    /// What the system runs: the executable, then its arguments.
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// `keepAwake(...)`: the system kept awake (`system`), the screen on too (`display`), or neither
/// (released); answered by a `keepAwake` event.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
pub struct KeepAwake {
    pub request_id: String,
    #[serde(default)]
    pub system: bool,
    #[serde(default)]
    pub display: bool,
    /// Who holds it and why, where the system lists the holds (Linux inhibitors).
    #[serde(default)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub name: String,
    #[serde(default)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub reason: String,
}

/// One topic's state now (`power`, `battery`, `network`, `locale`), answered by that topic's
/// event carrying `request_id`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemState {
    pub request_id: String,
    pub topic: String,
}

/// `vibrate(pattern)`: the vibrator plays `pattern` (milliseconds, vibrating and pausing in
/// turn, starting with a vibration; empty stops it); answered by a `vibrate` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vibrate {
    pub request_id: String,
    #[serde(default)]
    pub pattern: Vec<f64>,
}

/// `hapticFeedback(feedback)`: a system haptic (Android `HapticFeedbackConstants`) as the user's
/// settings allow; answered by a `hapticFeedback` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HapticFeedback {
    pub request_id: String,
    pub feedback: String,
}

/// `lockOrientation(lock)` / `unlockOrientation()` (`lock` absent); answered by an
/// `orientation` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Orientation {
    pub request_id: String,
    #[serde(default)]
    pub lock: Option<String>,
}

/// `setSystemBars(...)`: what changes of the status and navigation bars (absent: unchanged);
/// answered by a `systemBars` event.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemBars {
    pub request_id: String,
    #[serde(default)]
    pub status_bar: Option<bool>,
    #[serde(default)]
    pub navigation_bar: Option<bool>,
    /// `"default"` or `"immersiveSticky"`.
    #[serde(default)]
    pub behavior: Option<String>,
    /// `"auto"`, `"light"` or `"dark"`.
    #[serde(default)]
    pub icons: Option<String>,
    #[serde(default)]
    pub edge_to_edge: Option<bool>,
}

/// `pickMedia(...)`: the system photo picker; answered by a `pickMedia` event with the
/// `content://` URIs picked (none when canceled).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickMedia {
    pub request_id: String,
    /// `"image"`, `"video"` or `"imageAndVideo"`.
    #[serde(default = "image_and_video")]
    pub media: String,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub max: Option<u32>,
}

fn image_and_video() -> String {
    "imageAndVideo".into()
}

/// `readContent(uri)`: a `content://` URI's bytes; answered by a `readContent` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadContent {
    pub request_id: String,
    pub uri: String,
}

/// Android: a sign-in page in the system WebView; answered by a `webSignIn` event.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSignIn {
    pub url: String,
    pub cookie_url: String,
    pub cookies: Vec<String>,
    pub request_id: String,
}
