//! What native tells the app, as Rust values: a Rust app (`crate::host`) gets them as they are;
//! every other host gets each as the JSON it always was, byte for byte (the Go and C hosts read
//! it), written straight from its fields without a `serde_json::Value` (`json`). A host that asks
//! for records (`binaryEvents` in the start document: the JS bridge,
//! packages/core/src/bridge/events.ts) gets the frequent input and layout events (`Frequent`) as
//! binary records instead.
//!
//! A record, little-endian, told from JSON by its first byte (JSON's is `{`):
//!
//! - byte 0, the type: 1 pointerMove, 2 dragMove, 3 pointer, 4 pinch, 5 scroll, 6 size;
//! - byte 1, flags: `pointer`'s ctrlKey 1, altKey 2, shiftKey 4, metaKey 8, and 16 when wheel
//!   deltas follow instead of a button; 128 when a number is not finite (JSON has null for it);
//! - bytes 2..8, three string references (u16 each): the id; dragMove's `over`, pointer's and
//!   pinch's `phase` or scroll's `source`; the window, for any but the main one;
//! - from byte 8, the numbers (f64 each), in the type's order: pointerMove and dragMove x, y;
//!   pointer x, y, then button or deltaX, deltaY; pinch scale, x, y; scroll offset, max,
//!   offsetX, offsetY, maxX, maxY; size width, height, x, y, borderWidth, borderHeight;
//! - then each string a reference defines, in reference order: its UTF-8 length (u32), its bytes.
//!
//! A reference names a slot of the reader's string table (`SLOTS`): `NONE` is null (or the main
//! window), and `DEFINE` added says the string follows and goes into the slot. Ids repeat from
//! event to event, so a record seldom carries one.
use serde::ser::{Serialize, SerializeStruct, Serializer};
#[cfg(test)]
use serde_json::Value;
use std::sync::Arc;

mod app;
mod input;
pub(crate) mod json;
mod services;

pub use app::*;
pub use input::*;
pub(crate) use json::Envelope;
pub use services::*;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod services_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod typed_tests;

/// `json!` for an event that is JSON.
#[cfg(test)]
macro_rules! json_event {
    ($($json:tt)+) => {
        $crate::event::Event::Json(serde_json::json!($($json)+))
    };
}
#[cfg(test)]
pub(crate) use json_event;

/// The typed events: those that say nothing but their `type`, then each variant's payload and the
/// `type` its JSON has.
macro_rules! events {
    (
        $($(#[$unit_meta:meta])* $unit:ident = $unit_kind:literal,)*
        ;
        $($(#[$meta:meta])* $variant:ident($payload:ty) = $kind:literal,)*
    ) => {
        /// An event of a window or of the app.
        #[derive(Clone, Debug)]
        #[non_exhaustive]
        pub enum Event {
            /// Input and layout events frequent enough to go out as records.
            Frequent(Frequent),
            $($(#[$unit_meta])* $unit,)*
            $($(#[$meta])* $variant($payload),)*
            /// Tests only: the JSON object an event is expected to be (`json_event!`).
            #[cfg(test)]
            Json(Value),
        }

        impl Event {
            /// Its `type`.
            pub fn kind(&self) -> &str {
                match self {
                    Self::Frequent(event) => event.kind(),
                    $(Self::$unit => $unit_kind,)*
                    $(Self::$variant(_) => $kind,)*
                    #[cfg(test)]
                    Self::Json(value) => value["type"].as_str().unwrap_or_default(),
                }
            }

            /// Writes its JSON object with what `envelope` adds.
            pub(crate) fn serialize_with<S: Serializer>(
                &self,
                envelope: Envelope<'_>,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                match self {
                    Self::Frequent(event) => event.serialize_json(envelope, serializer),
                    $(Self::$unit => json::Fields {
                        serializer,
                        kind: $unit_kind,
                        envelope,
                    }
                    .serialize_unit_struct($unit_kind),)*
                    $(Self::$variant(payload) => payload.serialize(json::Fields {
                        serializer,
                        kind: $kind,
                        envelope,
                    }),)*
                    #[cfg(test)]
                    Self::Json(Value::Object(fields)) => {
                        let mut object =
                            json::Object::new(serializer.serialize_map(None)?, None, envelope);
                        for (key, value) in fields {
                            object.entry(key, value)?;
                        }
                        object.end()
                    }
                    #[cfg(test)]
                    Self::Json(value) => value.serialize(serializer),
                }
            }
        }
    };
}

events! {
    /// The window closed (the main one: the app is done; `Host::join` next).
    Closed = "closed",
    /// Under `keepRunning`: no window of the app is open any more.
    LastWindowClosed = "lastWindowClosed",
    /// The user asked to close a window that intercepts it (`closeIntercept`).
    CloseRequest = "closeRequest",
    /// Nothing of the app shows: a good time to free what it holds (`Command::ReleaseMemory`).
    Background = "background",
    /// The session's end held for `sessionEndReady` ran out: the app is quit next.
    SessionEndExpired = "sessionEndExpired",
    ;
    Click(Click) = "click",
    PointerDown(PointerEvent) = "pointerDown",
    PointerUp(PointerEvent) = "pointerUp",
    PointerCancel(PointerEvent) = "pointerCancel",
    DoubleClick(PointerEvent) = "doubleClick",
    Wheel(WheelEvent) = "wheel",
    Blur(Target) = "blur",
    Focus(Target) = "focus",
    PointerLeave(Target) = "pointerLeave",
    Outside(Target) = "outside",
    LongPress(Target) = "longPress",
    DragCancel(Target) = "dragCancel",
    Key(Key) = "key",
    Hover(Hover) = "hover",
    ValueChange(ValueChange) = "valueChange",
    Change(TextValue) = "change",
    Submit(TextValue) = "submit",
    DragStart(DragStart) = "dragStart",
    Drop(DragDrop) = "drop",
    Escape(Escape) = "escape",
    Context(Context) = "context",
    MarkdownLink(MarkdownLink) = "markdownLink",
    DiffToggleFile(DiffToggleFile) = "diffToggleFile",
    DiffShowMore(DiffShowMore) = "diffShowMore",
    DiffLineClick(DiffLineClick) = "diffLineClick",
    Paste(Paste) = "paste",
    TextInput(TextEntry) = "textInput",
    FileDragEnter(FileDragEnter) = "fileDragEnter",
    FileDragLeave(Target) = "fileDragLeave",
    FileDrop(FileDrop) = "fileDrop",
    DataDragEnter(DataDragEnter) = "dataDragEnter",
    DataDragOver(DataDragOver) = "dataDragOver",
    DataDragLeave(Target) = "dataDragLeave",
    DataDrop(DataDrop) = "dataDrop",
    TypeAhead(TypeAhead) = "typeAhead",
    FocusEnter(FocusWithin) = "focusEnter",
    FocusLeave(FocusWithin) = "focusLeave",
    SelectionChange(SelectionChange) = "selectionChange",
    TextCommand(TextCommand) = "textCommand",
    Composition(Composition) = "composition",
    MotionComplete(MotionComplete) = "motionComplete",
    MotionSettled(MotionSettled) = "motionSettled",
    ImageError(ImageError) = "imageError",
    ImageLoad(ImageLoad) = "imageLoad",
    VirtualListFocus(VirtualListFocus) = "virtualListFocus",
    VirtualListLayout(VirtualListRows) = "virtualListLayout",
    VirtualListScrollToItem(VirtualListScrollToItem) = "virtualListScrollToItem",
    Highlight(Highlight) = "highlight",
    AccessibleAction(AccessibleAction) = "accessibleAction",
    Error(ErrorReport) = "error",
    Ready(Ready) = "ready",
    Frame(Frame) = "frame",
    Fullscreen(Fullscreen) = "fullscreen",
    WindowState(WindowState) = "windowState",
    Zoom(Zoom) = "zoom",
    WindowChange(WindowChange) = "windowChange",
    WindowFocus(WindowFocus) = "windowFocus",
    TransparencyEffects(TransparencyEffects) = "transparencyEffects",
    #[cfg_attr(not(target_os = "windows"), allow(dead_code, reason = "Windows sends it"))]
    Menu(MenuChoice) = "menu",
    Keyboard(Keyboard) = "keyboard",
    TextKey(TextKey) = "textKey",
    Shortcut(Shortcut) = "shortcut",
    SystemAppearance(SystemAppearance) = "systemAppearance",
    SystemMedia(SystemMediaAction) = "systemMedia",
    PopupMenu(PopupMenuAnswer) = "popupMenu",
    CanvasPixels(CanvasPixels) = "canvasPixels",
    Captured(Captured) = "captured",
    MotionAdvanced(MotionAdvanced) = "motionAdvanced",
    Selection(SelectionAnswer) = "selection",
    DragOut(DragOut) = "dragOut",
    Environment(Environment) = "environment",
    Clipboard(ClipboardAnswer) = "clipboard",
    ClipboardChange(ClipboardChange) = "clipboardChange",
    FileDialog(FileDialogAnswer) = "fileDialog",
    Share(ShareAnswer) = "share",
    Screens(ScreensAnswer) = "screens",
    ScreensChange(ScreensChange) = "screensChange",
    ThumbnailButton(Target) = "thumbnailButton",
    Location(LocationAnswer) = "location",
    Position(PositionUpdate) = "position",
    Authenticate(AuthenticateAnswer) = "authenticate",
    Speech(SpeechEvent) = "speech",
    Vibrate(RequestAnswer) = "vibrate",
    HapticFeedback(HapticAnswer) = "hapticFeedback",
    Orientation(RequestAnswer) = "orientation",
    SystemBars(RequestAnswer) = "systemBars",
    PickMedia(PickMediaAnswer) = "pickMedia",
    ReadContent(BytesAnswer) = "readContent",
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "Android sends it"))]
    SafeArea(SafeArea) = "safeArea",
    KeepAlive(RequestAnswer) = "keepAlive",
    SecureStore(BytesAnswer) = "secureStore",
    ShowInFolder(RequestAnswer) = "showInFolder",
    MoveToTrash(RequestAnswer) = "moveToTrash",
    FileIcon(FileIconAnswer) = "fileIcon",
    StandardDirectories(Box<DirectoriesAnswer>) = "standardDirectories",
    GlobalHotkey(GlobalHotkeyAnswer) = "globalHotkey",
    GlobalHotkeyPress(GlobalHotkeyPress) = "globalHotkeyPress",
    JumpList(JumpListAnswer) = "jumpList",
    MessageBox(MessageBoxAnswer) = "messageBox",
    NotificationClick(NotificationClick) = "notificationClick",
    TrayAvailability(TrayAvailability) = "trayAvailability",
    Tray(TrayInput) = "tray",
    TrayMenu(TrayMenuChoice) = "trayMenu",
    TrayRect(TrayRectAnswer) = "trayRect",
    TaskbarState(TaskbarStateAnswer) = "taskbarState",
    #[cfg_attr(not(target_os = "windows"), allow(dead_code, reason = "Windows sends it"))]
    AppBarChange(AppBarNotice) = "appBarChange",
    Power(PowerState) = "power",
    Battery(BatteryState) = "battery",
    Network(NetworkState) = "network",
    MemoryPressure(MemoryPressure) = "memoryPressure",
    Locale(Box<LocaleState>) = "locale",
    KeepAwake(RequestAnswer) = "keepAwake",
    StartAtLogin(StartAtLoginAnswer) = "startAtLogin",
    SessionEnd(SessionEnd) = "sessionEnd",
    WebSignIn(WebSignInAnswer) = "webSignIn",
    Permissions(PermissionsAnswer) = "permissions",
    Media(MediaState) = "media",
    MediaError(MediaError) = "media",
    Scene(SceneEvent) = "scene",
    Surface(SurfaceEvent) = "surface",
    PluginEvent(PluginEvent) = "pluginEvent",
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "Android sends it"))]
    Lifecycle(LifecycleChange) = "lifecycle",
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "Android sends it"))]
    Open(OpenRequest) = "open",
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "Android sends it"))]
    ShareReceived(ShareReceived) = "shareReceived",
    Layout(LayoutAnswer) = "layout",
    Inspect(Box<InspectAnswer>) = "inspect",
    Stats(Box<StatsAnswer>) = "stats",
}

/// An event as a Rust app gets it (`crate::host::start`'s handler).
#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub struct HostEvent {
    pub event: Event,
    /// The window it comes from: `None` for the main one.
    pub window: Option<Arc<str>>,
    /// A release or key whose frame native holds until the app answers: with the update its
    /// handlers made, or an empty `Command::Patch` when they changed nothing.
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Frequent {
    PointerMove {
        id: String,
        x: f64,
        y: f64,
    },
    DragMove {
        id: String,
        x: f64,
        y: f64,
        over: Option<String>,
    },
    Pointer {
        phase: &'static str,
        id: Option<String>,
        x: f64,
        y: f64,
        keys: Keys,
        extra: PointerExtra,
    },
    Pinch {
        id: String,
        phase: &'static str,
        scale: f64,
        x: f64,
        y: f64,
    },
    Scroll {
        id: String,
        offset: f64,
        max: f64,
        offset_x: f64,
        offset_y: f64,
        max_x: f64,
        max_y: f64,
        source: &'static str,
    },
    Size {
        id: String,
        width: f64,
        height: f64,
        x: f64,
        y: f64,
        border_width: f64,
        border_height: f64,
    },
}

/// A pointer event's modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// What a `pointer` event carries besides the pointer: the button pressed, or the wheel's turn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerExtra {
    Button(i64),
    Wheel { delta_x: f64, delta_y: f64 },
}

#[cfg(test)]
impl From<Value> for Event {
    fn from(value: Value) -> Self {
        Self::Json(value)
    }
}

impl From<Frequent> for Event {
    fn from(event: Frequent) -> Self {
        Self::Frequent(event)
    }
}

/// An event with what its JSON adds to it.
struct Enveloped<'a> {
    event: &'a Event,
    envelope: Envelope<'a>,
}

impl Serialize for Enveloped<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.event.serialize_with(self.envelope, serializer)
    }
}

impl Event {
    /// Relabels a `scroll` event's `source`.
    pub fn set_scroll_source(&mut self, to: &'static str) {
        if let Self::Frequent(Frequent::Scroll { source, .. }) = self {
            *source = to;
        }
    }

    /// The JSON a host gets, with what `envelope` adds; bytes as handles for a host that takes
    /// them so (`byte_handles`), else base64.
    pub(crate) fn json_bytes(&self, envelope: Envelope<'_>, byte_handles: bool) -> Vec<u8> {
        json::with_byte_handles(byte_handles, || {
            serde_json::to_vec(&Enveloped {
                event: self,
                envelope,
            })
            .expect("an event is JSON")
        })
    }

    /// The JSON a host gets for it from the main window.
    #[cfg(test)]
    pub(crate) fn to_json(&self) -> Vec<u8> {
        self.json_bytes(Envelope::default(), false)
    }
}

impl Frequent {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::PointerMove { .. } => "pointerMove",
            Self::DragMove { .. } => "dragMove",
            Self::Pointer { .. } => "pointer",
            Self::Pinch { .. } => "pinch",
            Self::Scroll { .. } => "scroll",
            Self::Size { .. } => "size",
        }
    }

    /// Its JSON object, keys in the order a `json!` object writes them (sorted).
    fn serialize_json<S: Serializer>(
        &self,
        envelope: Envelope<'_>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let map = serializer.serialize_map(None)?;
        let mut map = json::Object::new(map, Some(self.kind()), envelope);
        match self {
            Self::PointerMove { id, x, y } => {
                map.serialize_field("id", id)?;
                map.serialize_field("x", x)?;
                map.serialize_field("y", y)?;
            }
            Self::DragMove { id, x, y, over } => {
                map.serialize_field("id", id)?;
                map.serialize_field("over", over)?;
                map.serialize_field("x", x)?;
                map.serialize_field("y", y)?;
            }
            Self::Pointer {
                phase,
                id,
                x,
                y,
                keys,
                extra,
            } => {
                map.serialize_field("altKey", &keys.alt)?;
                if let PointerExtra::Button(button) = extra {
                    map.serialize_field("button", button)?;
                }
                map.serialize_field("ctrlKey", &keys.ctrl)?;
                if let PointerExtra::Wheel { delta_x, delta_y } = extra {
                    map.serialize_field("deltaX", delta_x)?;
                    map.serialize_field("deltaY", delta_y)?;
                }
                map.serialize_field("id", id)?;
                map.serialize_field("metaKey", &keys.meta)?;
                map.serialize_field("phase", phase)?;
                map.serialize_field("shiftKey", &keys.shift)?;
                map.serialize_field("x", x)?;
                map.serialize_field("y", y)?;
            }
            Self::Pinch {
                id,
                phase,
                scale,
                x,
                y,
            } => {
                map.serialize_field("id", id)?;
                map.serialize_field("phase", phase)?;
                map.serialize_field("scale", scale)?;
                map.serialize_field("x", x)?;
                map.serialize_field("y", y)?;
            }
            Self::Scroll {
                id,
                offset,
                max,
                offset_x,
                offset_y,
                max_x,
                max_y,
                source,
            } => {
                map.serialize_field("id", id)?;
                map.serialize_field("max", max)?;
                map.serialize_field("maxX", max_x)?;
                map.serialize_field("maxY", max_y)?;
                map.serialize_field("offset", offset)?;
                map.serialize_field("offsetX", offset_x)?;
                map.serialize_field("offsetY", offset_y)?;
                map.serialize_field("source", source)?;
            }
            Self::Size {
                id,
                width,
                height,
                x,
                y,
                border_width,
                border_height,
            } => {
                map.serialize_field("borderHeight", border_height)?;
                map.serialize_field("borderWidth", border_width)?;
                map.serialize_field("height", height)?;
                map.serialize_field("id", id)?;
                map.serialize_field("width", width)?;
                map.serialize_field("x", x)?;
                map.serialize_field("y", y)?;
            }
        }
        SerializeStruct::end(map)
    }
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.serialize_with(Envelope::default(), serializer)
    }
}

/// Tests read an event's fields as they read a `Value`'s: a typed event's from its JSON.
#[cfg(test)]
impl std::ops::Index<&str> for Event {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        match self {
            Self::Json(value) => &value[key],
            _ => &Box::leak(Box::new(serde_json::to_value(self).unwrap()))[key],
        }
    }
}

/// Tests print an event as its JSON.
#[cfg(test)]
impl std::fmt::Display for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.to_json()))
    }
}

#[cfg(test)]
impl PartialEq<Value> for Event {
    fn eq(&self, other: &Value) -> bool {
        serde_json::to_value(self).is_ok_and(|value| value == *other)
    }
}

/// Tests compare events by their JSON: a typed event equals the `json_event!` it was.
#[cfg(test)]
impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        serde_json::to_value(other).is_ok_and(|other| *self == other)
    }
}

/// String slots of a record reader.
pub const SLOTS: usize = 1024;
const NONE: u16 = 0x7fff;
const DEFINE: u16 = 0x8000;
const WHEEL: u8 = 16;
const NOT_FINITE: u8 = 128;

/// Writes frequent events as records, in the order a reader reads them: a record's strings are
/// the ones the records before it left in the reader's slots.
pub struct Records {
    slots: Vec<Option<Box<str>>>,
}

impl Default for Records {
    fn default() -> Self {
        Self {
            slots: vec![None; SLOTS],
        }
    }
}

impl Records {
    pub fn write(&mut self, event: &Frequent, window: Option<&str>) -> Vec<u8> {
        let mut numbers = [0.0; 6];
        let (tag, mut flags, id, second, count) = match event {
            Frequent::PointerMove { id, x, y } => {
                numbers[..2].copy_from_slice(&[*x, *y]);
                (1, 0, Some(id.as_str()), None, 2)
            }
            Frequent::DragMove { id, x, y, over } => {
                numbers[..2].copy_from_slice(&[*x, *y]);
                (2, 0, Some(id.as_str()), over.as_deref(), 2)
            }
            Frequent::Pointer {
                phase,
                id,
                x,
                y,
                keys,
                extra,
            } => {
                let keys = u8::from(keys.ctrl)
                    | u8::from(keys.alt) << 1
                    | u8::from(keys.shift) << 2
                    | u8::from(keys.meta) << 3;
                match *extra {
                    PointerExtra::Button(button) => {
                        numbers[..3].copy_from_slice(&[*x, *y, button as f64]);
                        (3, keys, id.as_deref(), Some(*phase), 3)
                    }
                    PointerExtra::Wheel { delta_x, delta_y } => {
                        numbers[..4].copy_from_slice(&[*x, *y, delta_x, delta_y]);
                        (3, keys | WHEEL, id.as_deref(), Some(*phase), 4)
                    }
                }
            }
            Frequent::Pinch {
                id,
                phase,
                scale,
                x,
                y,
            } => {
                numbers[..3].copy_from_slice(&[*scale, *x, *y]);
                (4, 0, Some(id.as_str()), Some(*phase), 3)
            }
            Frequent::Scroll {
                id,
                offset,
                max,
                offset_x,
                offset_y,
                max_x,
                max_y,
                source,
            } => {
                numbers = [*offset, *max, *offset_x, *offset_y, *max_x, *max_y];
                (5, 0, Some(id.as_str()), Some(*source), 6)
            }
            Frequent::Size {
                id,
                width,
                height,
                x,
                y,
                border_width,
                border_height,
            } => {
                numbers = [*width, *height, *x, *y, *border_width, *border_height];
                (6, 0, Some(id.as_str()), None, 6)
            }
        };
        let numbers = &numbers[..count];
        if numbers.iter().any(|number| !number.is_finite()) {
            flags |= NOT_FINITE;
        }
        let strings = [id, second, window];
        let references = strings.map(|text| self.reference(text));
        let defined: usize = strings
            .iter()
            .zip(references)
            .filter(|(_, reference)| reference & DEFINE != 0)
            .map(|(text, _)| 4 + text.map_or(0, str::len))
            .sum();
        let mut record = Vec::with_capacity(8 + 8 * count + defined);
        record.extend_from_slice(&[tag, flags]);
        for reference in references {
            record.extend_from_slice(&reference.to_le_bytes());
        }
        for number in numbers {
            record.extend_from_slice(&number.to_le_bytes());
        }
        for (text, reference) in strings.into_iter().zip(references) {
            if reference & DEFINE != 0
                && let Some(text) = text
            {
                record.extend_from_slice(&(text.len() as u32).to_le_bytes());
                record.extend_from_slice(text.as_bytes());
            }
        }
        record
    }

    /// The slot holding `text`, with `DEFINE` when the record has to carry it.
    fn reference(&mut self, text: Option<&str>) -> u16 {
        let Some(text) = text else {
            return NONE;
        };
        // FNV-1a.
        let hash = text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        });
        let slot = hash as usize % SLOTS;
        if self.slots[slot].as_deref() == Some(text) {
            return slot as u16;
        }
        self.slots[slot] = Some(text.into());
        slot as u16 | DEFINE
    }
}
