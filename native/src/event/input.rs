//! What the user does to the nodes of a window: presses, keys, focus, text, drags, and what the
//! tree tells of itself as it lays out and animates. Fields are declared in JSON key order
//! (`json`).
use super::Keys;
use super::json::EventBytes;
use crate::protocol::SelectionDirection;
use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

/// Where a pointer event of an element happened and with what (DOM `MouseEvent`/`PointerEvent`).
#[derive(Clone, Debug, PartialEq)]
pub struct PointerDetails {
    /// The pointer in the node's box (DOM `offsetX`/`offsetY`), to a tenth of a px.
    pub x: f64,
    pub y: f64,
    /// The pointer in the window, to a tenth of a px.
    pub window_x: f64,
    pub window_y: f64,
    pub button: i64,
    pub click_count: u32,
    /// `mouse`, `pen` or `touch`.
    pub pointer_type: &'static str,
    pub pressure: f64,
    pub tilt_x: f64,
    pub tilt_y: f64,
    pub twist: f64,
    pub keys: Keys,
}

/// A wheel turn an `onWheel` node is asked about (`wheel`): it holds the scroll it would make
/// until the app answers `seq` (`Command::WheelResult`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelTurn {
    pub delta_x: f64,
    pub delta_y: f64,
    pub seq: u64,
}

fn pointer_fields<S: SerializeStruct>(
    state: &mut S,
    id: &str,
    details: &PointerDetails,
    wheel: Option<&WheelTurn>,
    index: Option<u32>,
) -> Result<(), S::Error> {
    state.serialize_field("altKey", &details.keys.alt)?;
    state.serialize_field("button", &details.button)?;
    state.serialize_field("clickCount", &details.click_count)?;
    state.serialize_field("ctrlKey", &details.keys.ctrl)?;
    if let Some(wheel) = wheel {
        state.serialize_field("deltaX", &wheel.delta_x)?;
        state.serialize_field("deltaY", &wheel.delta_y)?;
    }
    state.serialize_field("id", id)?;
    if let Some(index) = index {
        state.serialize_field("index", &index)?;
    }
    state.serialize_field("metaKey", &details.keys.meta)?;
    state.serialize_field("pointerType", details.pointer_type)?;
    state.serialize_field("pressure", &details.pressure)?;
    if let Some(wheel) = wheel {
        state.serialize_field("seq", &wheel.seq)?;
    }
    state.serialize_field("shiftKey", &details.keys.shift)?;
    state.serialize_field("tiltX", &details.tilt_x)?;
    state.serialize_field("tiltY", &details.tilt_y)?;
    state.serialize_field("twist", &details.twist)?;
    state.serialize_field("windowX", &details.window_x)?;
    state.serialize_field("windowY", &details.window_y)?;
    state.serialize_field("x", &details.x)?;
    state.serialize_field("y", &details.y)
}

/// `pointerDown`, `pointerUp`, `pointerCancel` and `doubleClick` of a node that takes them.
#[derive(Clone, Debug, PartialEq)]
pub struct PointerEvent {
    pub id: String,
    pub details: PointerDetails,
}

impl Serialize for PointerEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("PointerEvent", 18)?;
        pointer_fields(&mut state, &self.id, &self.details, None, None)?;
        state.end()
    }
}

/// `wheel`: a turn over an `onWheel` node.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelEvent {
    pub id: String,
    pub details: PointerDetails,
    pub turn: WheelTurn,
}

impl Serialize for WheelEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("WheelEvent", 21)?;
        pointer_fields(&mut state, &self.id, &self.details, Some(&self.turn), None)?;
        state.end()
    }
}

/// `click`: a press and release on a control, with the press's details; from a key, assistive
/// technology or a group's arrow keys, without them.
#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    pub id: String,
    /// The instance clicked of a `<scene>` entity drawn many times.
    pub index: Option<u32>,
    pub pointer: Option<PointerDetails>,
}

impl Serialize for Click {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Click", 19)?;
        match &self.pointer {
            Some(details) => pointer_fields(&mut state, &self.id, details, None, self.index)?,
            None => {
                state.serialize_field("id", &self.id)?;
                if let Some(index) = self.index {
                    state.serialize_field("index", &index)?;
                }
            }
        }
        state.end()
    }
}

/// An event that names its node alone: `blur`, `focus`, `pointerLeave`, `outside`, `longPress`,
/// `dragCancel`, `fileDragLeave`, `dataDragLeave`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Target {
    pub id: String,
}

impl Target {
    pub fn new(id: impl Into<String>) -> Self {
        Self { id: id.into() }
    }
}

impl Click {
    /// A click from a key, assistive technology or a group's arrow keys.
    pub fn of(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            index: None,
            pointer: None,
        }
    }
}

/// `key`: a key a node takes (`onKeyDown`, a list's or grid's moving keys).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Key {
    pub id: String,
    pub key: String,
}

impl Key {
    pub fn new(id: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            key: key.into(),
        }
    }
}

/// `hover`: the pointer came over `id` (of a `<scene>` entity drawn many times, its instance
/// `index`) or left it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hover {
    pub entered: bool,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
}

/// `valueChange`: a slider or splitter moved.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ValueChange {
    pub id: String,
    pub value: f64,
}

/// `change` and `submit` of a text field, with its value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TextValue {
    /// `change`: the user's edits of the field so far, this one counted. The app sends the count
    /// of the last change it saw back with the field's value (`NodeExtra::seen_edits`). Hosts
    /// older than it skip it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edits: Option<u32>,
    pub id: String,
    pub value: String,
}

/// `dragStart`: a draggable node began to move, from where the press was.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DragStart {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

/// `drop`: a dragged node was let go, over `target` (a drop target) or none.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DragDrop {
    pub id: String,
    pub target: Option<String>,
    pub x: f64,
    pub y: f64,
}

/// `escape`: Escape with nothing else to close, and the focused node.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Escape {
    pub target: Option<String>,
}

/// `context`: a secondary press, the Menu key or Shift+F10 asked for a context menu. With
/// `seq`, the built-in edit menu waits for the app's answer (`Command::ContextResult`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Context {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    pub x: f64,
    pub y: f64,
}

/// `markdownLink`: a link in Markdown was clicked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarkdownLink {
    pub href: String,
    pub id: String,
}

/// `diffToggleFile`: a file header of a diff was clicked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DiffToggleFile {
    pub id: String,
    pub path: String,
}

/// `diffShowMore`: the row standing for hidden lines was clicked.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DiffShowMore {
    pub hidden: usize,
    pub id: String,
    pub path: Option<String>,
}

/// `diffLineClick`: a line of a diff was clicked.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLineClick {
    pub id: String,
    pub new_line: Option<u32>,
    pub old_line: Option<u32>,
    pub path: Option<String>,
    pub text: String,
}

/// `textInput`: text typed into a text client.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TextEntry {
    pub id: String,
    pub text: String,
}

/// `fileDragEnter`: files dragged from another app came over a file drop target.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileDragEnter {
    pub id: String,
    pub paths: Vec<String>,
}

/// `fileDrop`: files dropped from another app, on a file drop target (`id`) or elsewhere.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FileDrop {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub paths: Vec<String>,
    pub x: f64,
    pub y: f64,
}

/// `dataDragEnter`: data dragged from another app came over a data drop target.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DataDragEnter {
    /// What the source allows: `copy`, `move`, `link`.
    pub effects: Vec<&'static str>,
    pub id: String,
    /// What it carries: `text`, `urls`, `files`, `image`.
    pub types: Vec<&'static str>,
    pub x: f64,
    pub y: f64,
}

/// `dataDragOver`: the drag moved over the data drop target it is over.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DataDragOver {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

/// A dropped or pasted image's straight RGBA pixels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImagePixels {
    pub height: usize,
    pub rgba: EventBytes,
    pub width: usize,
}

/// `paste` on a field with `reportPaste`: the text pasted, or what the clipboard held instead of
/// text (files, an image).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Paste {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ImagePixels>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `dataDrop`: data from another app dropped on a data drop target, as `effect` (`copy`,
/// `move`, `link`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DataDrop {
    pub effect: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<ImagePixels>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub urls: Option<Vec<String>>,
    pub x: f64,
    pub y: f64,
}

/// `typeAhead`: text typed in a collection (`reportTypeAhead`) and the item it names.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TypeAhead {
    pub id: String,
    pub query: String,
    pub target: String,
}

/// `focusEnter` and `focusLeave` of a node that reports focus within it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusWithin {
    pub id: String,
    pub related_target: Option<String>,
    pub target: Option<String>,
}

/// `selectionChange`: the selection of a field with `reportSelection` moved (UTF-16 offsets).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SelectionChange {
    pub direction: SelectionDirection,
    pub end: usize,
    pub id: String,
    pub start: usize,
}

/// `textCommand`: an editing command for a text client (an editor the app draws).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TextCommand {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<usize>,
    pub command: &'static str,
    pub extend: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focus: Option<usize>,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// `composition`: a text client's IME composition, `text` empty once it ends; `cursor` its caret
/// or selection in it (UTF-16 offsets).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Composition {
    pub cursor: Option<[usize; 2]>,
    pub id: String,
    pub text: String,
}

/// `motionComplete`: a transition of `property` arrived.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MotionComplete {
    pub id: String,
    pub property: String,
}

/// `motionSettled`: the `motionWait` `key` of `id` has nothing left running.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MotionSettled {
    pub id: String,
    pub key: u64,
}

/// `imageError`: an image could not be read or fetched.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImageError {
    pub id: String,
    pub message: String,
    pub src: String,
}

/// `imageLoad`: an image node with `reportLoad` drew its source's pixels the first time.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImageLoad {
    pub height: u32,
    pub id: String,
    pub src: String,
    pub width: u32,
}

/// `virtualListFocus`: the row of a virtual list holding focus (`None`: none of its rows).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VirtualListFocus {
    pub id: String,
    pub key: Option<String>,
}

/// A virtual list row's measured height.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RowHeight {
    pub height: f64,
    pub key: String,
}

/// `virtualListLayout`: rows of a virtual list measured anew.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VirtualListRows {
    pub id: String,
    pub items: Vec<RowHeight>,
}

/// `virtualListScrollToItem`: `scrollToItem` on a virtual list, for the app to bring the row in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VirtualListScrollToItem {
    pub id: String,
    pub index: usize,
    pub offset: f64,
    #[serde(skip_serializing_if = "is_false")]
    pub smooth: bool,
}

/// `highlight`: how many matches a text's highlight query has now.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    pub case_sensitive: bool,
    pub id: String,
    pub match_count: usize,
    pub query: String,
    pub whole_word: bool,
}

/// What assistive technology gives with an action: a number (`setValue` of a range) or text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ActionValue {
    Number(f64),
    Text(String),
}

/// `accessibleAction`: assistive technology asked `action` of a node (by its `aria.actions`) or
/// of virtual node `node` of node `id`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibleAction {
    pub action: &'static str,
    pub id: String,
    pub node: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<ActionValue>,
}
