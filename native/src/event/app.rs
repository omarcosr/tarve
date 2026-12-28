//! What a window and the app tell of themselves: their life, keys before the tree takes them,
//! errors, the system's look, and the answers to the app's requests (each carries the request's
//! `request_id`). Fields are declared in JSON key order (`json`).
use super::input::is_false;
use super::json::EventBytes;
use crate::protocol::SelectionDirection;
use serde::Serialize;

/// `error`: `fatal` when it ended the window (or the app: `closed` follows), `false` for a
/// window finish that failed and leaves the app usable; absent for an error of a command.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ErrorReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fatal: Option<bool>,
    pub message: String,
    /// The window refused a batch of its tree (`patch`, `setNodes`, `mutate`): none of it applied.
    /// A Rust app's, which sends that window's tree whole again; not in the JSON.
    #[serde(skip)]
    pub refused: bool,
}

/// `ready`: the window showed its first frame; its native handle (HWND, X11 window, ...).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ready {
    pub handle: Option<String>,
}

/// `frame`: a frame the app asked for (`frameCallbacks`) was presented; how many so far.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Frame {
    pub frames: u64,
}

/// `fullscreen`: the window went fullscreen or came back.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Fullscreen {
    pub fullscreen: bool,
}

/// `windowState`: the window's restored bounds (physical px) and state, for `reportWindowState`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct WindowState {
    pub fullscreen: bool,
    pub height: f64,
    pub maximized: bool,
    pub physical: bool,
    pub width: f64,
    pub x: f64,
    pub y: f64,
}

/// `zoom`: the content zoom changed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Zoom {
    pub zoom: f64,
}

/// `windowChange`: the window was shown, hidden, minimized, restored, maximized or moved
/// (`move`, with where to: physical px).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct WindowChange {
    pub change: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

/// `windowFocus`: the window took or lost the keyboard; a lost focus may name the window it went
/// `to` (one of the app's) and what the pointer pressed there (`pointerTarget`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowFocus {
    pub focused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer_target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl WindowFocus {
    pub fn new(focused: bool) -> Self {
        Self {
            focused,
            pointer_target: None,
            to: None,
        }
    }
}

/// `transparencyEffects`: the system turned its transparency effects on or off (a blurred window
/// is opaque without them).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TransparencyEffects {
    pub enabled: bool,
}

/// `menu`: an item of the window's menu bar was chosen.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MenuChoice {
    pub id: String,
}

/// `keyboard`: every key press and release (`keyboardEvents`), as a DOM `KeyboardEvent`, before
/// the tree takes it; `shortcut` names it as app hotkeys match it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Keyboard {
    pub alt_key: bool,
    pub code: String,
    pub ctrl_key: bool,
    pub id: Option<String>,
    pub key: String,
    pub meta_key: bool,
    /// `down` or `up`.
    pub phase: &'static str,
    pub repeat: bool,
    pub shift_key: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut_fallback: Option<String>,
}

/// `textKey`: a key going down or up in a text client that takes raw keys, with the text it types.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextKey {
    pub alt_key: bool,
    pub code: String,
    pub ctrl_key: bool,
    pub id: String,
    pub key: String,
    pub meta_key: bool,
    pub phase: &'static str,
    pub repeat: bool,
    pub shift_key: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `shortcut`: a key press as the app's hotkeys name it (`Ctrl+K`), and the US key's name
/// (`fallback`) where the layout's differs; `modal` while a modal is open; `rawKeys` while a text
/// client takes raw keys.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shortcut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub modal: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub raw_keys: bool,
    pub shortcut: String,
}

/// `systemAppearance`: the system's colour scheme (`light` or `dark`) and accent colour
/// (`#rrggbb`, none where the system has none).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemAppearance {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    pub color_scheme: &'static str,
}

/// The palette a high contrast theme forces, as CSS system colours (`#rrggbb`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForcedColors {
    pub button_face: String,
    pub button_text: String,
    pub canvas: String,
    pub canvas_text: String,
    pub gray_text: String,
    pub highlight: String,
    pub highlight_text: String,
    pub link_text: String,
}

/// The system's contrast settings: more contrast asked for, and the palette a high contrast theme
/// forces.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContrastSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forced_colors: Option<ForcedColors>,
    pub high_contrast: bool,
}

/// `systemMedia`: the system's media controls asked for `action` (`play`, `pause`, `next`,
/// `seek` at `time` seconds, ...).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SystemMediaAction {
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<f64>,
}

/// `popupMenu`: the item of a popup menu chosen (`None`: dismissed), or why it could not show.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PopupMenuAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub id: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// `canvasPixels`: a canvas's straight RGBA pixels read back, or why they could not be.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasPixels {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rgba: Option<EventBytes>,
}

/// `captured`: the window's picture written to `path`, or why it was not.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Captured {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub path: String,
    pub request_id: String,
}

/// `motionAdvanced`: the test clock moved `milliseconds` on, and what still runs.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionAdvanced {
    pub active_motions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<&'static str>,
    pub milliseconds: f64,
    pub request_id: String,
}

/// `dragOut`: how a drag out to other apps (`startDrag`) ended: the effect the target took
/// (`none` when it refused or none took it), or why it could not start.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DragOut {
    pub effect: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub request_id: String,
    pub supported: bool,
}

/// `selection`: the focused field (with `target`) and its selection as UTF-8 `anchor`/`focus`,
/// and as DOM `start`/`end`/`direction` (UTF-16 offsets) where it has one.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionAnswer {
    pub anchor: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<SelectionDirection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<usize>,
    pub focus: usize,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<usize>,
    pub target: Option<String>,
}

/// `environment`: the system's text size (`fontScale`), motion, pointer and contrast settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub font_scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forced_colors: Option<ForcedColors>,
    pub high_contrast: bool,
    /// `coarse` for a finger, `fine` for a mouse.
    pub pointer: &'static str,
    pub reduced_motion: bool,
}

/// The answer to a `clipboard` request: what a read found (no field when nothing), or why it
/// failed (`supported: false` where the platform cannot).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<super::ImagePixels>,
    pub request_id: String,
    pub supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `clipboardChange`: the system clipboard changed, or watching it stopped (`supported: false`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClipboardChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub supported: bool,
}

/// The answer to a `fileDialog` request: the paths picked (none when cancelled).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDialogAnswer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub paths: Vec<String>,
    pub request_id: String,
}

/// A screen position in physical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

/// A rectangle on the screens in physical px.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ScreenRect {
    pub height: i32,
    pub width: i32,
    pub x: i32,
    pub y: i32,
}

/// A monitor: its bounds and work area (without the taskbar and docked AppBars) in physical
/// px, its scale.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub height: u32,
    pub name: Option<String>,
    pub primary: bool,
    pub scale: f64,
    pub width: u32,
    pub work_area: ScreenRect,
    pub x: i32,
    pub y: i32,
}

/// The answer to a `screens` request: every monitor, the pointer's screen position (`None`
/// where unknown) and `window_screen`, the window's monitor (an index into `screens`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreensAnswer {
    pub cursor: Option<ScreenPoint>,
    pub request_id: String,
    pub screens: Vec<Screen>,
    pub window_screen: Option<usize>,
}

/// `screensChange`: monitors or work areas changed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScreensChange {
    pub screens: Vec<Screen>,
}
