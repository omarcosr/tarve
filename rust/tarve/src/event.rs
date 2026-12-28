//! What native tells the app, and the handlers elements take for it. Events are native's own typed
//! values (`tarve_native::host::Event`), moved from the window's thread to the app thread through
//! the app's channel and taken apart there: a handler gets its TSX payload, moved out of the event,
//! never cloned or read from JSON. Tarve handlers do not bubble: native names the node an event is
//! for, and only that element's handler runs.
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;

pub use tarve_native::host::{
    AccessibleAction, ActionValue, Composition, DataDragEnter, DataDrop, DiffLineClick, Event,
    FileDrop, FocusWithin, Highlight, HostEvent, ImageError, ImageLoad, Keys, MotionComplete,
    MotionSettled, Paste, PointerDetails, RowHeight, SelectionChange, SelectionDirection,
    TextCommand, TextEntry, TextKey, TypeAhead,
};

/// The pointer details of a click that came from a key or assistive technology (TSX's
/// `pointerEvent({})`: `clickCount` 0, `pointerType` "").
pub const NO_POINTER: PointerDetails = PointerDetails {
    x: 0.0,
    y: 0.0,
    window_x: 0.0,
    window_y: 0.0,
    button: 0,
    click_count: 0,
    pointer_type: "",
    pressure: 0.0,
    tilt_x: 0.0,
    tilt_y: 0.0,
    twist: 0.0,
    keys: Keys {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
    },
};

/// A wheel turn over an `onWheel` element: `prevent_default` keeps it from scrolling.
pub struct Wheel {
    pub pointer: PointerDetails,
    pub delta_x: f64,
    pub delta_y: f64,
    prevented: Cell<bool>,
}

impl Wheel {
    pub fn new(pointer: PointerDetails, delta_x: f64, delta_y: f64) -> Self {
        Self {
            pointer,
            delta_x,
            delta_y,
            prevented: Cell::new(false),
        }
    }

    pub fn prevent_default(&self) {
        self.prevented.set(true);
    }

    pub fn default_prevented(&self) -> bool {
        self.prevented.get()
    }
}

/// A context menu asked for over an `onContextMenu` element: `prevent_default` keeps the
/// built-in edit menu shut.
pub struct ContextMenu {
    pub x: f64,
    pub y: f64,
    prevented: Cell<bool>,
}

impl ContextMenu {
    pub fn new(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            prevented: Cell::new(false),
        }
    }

    pub fn prevent_default(&self) {
        self.prevented.set(true);
    }

    pub fn default_prevented(&self) -> bool {
        self.prevented.get()
    }
}

/// A point in the element's box (`onPointerMove`, `onDragStart`, `onDataDragOver`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A pinch on an element with `onPinch`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinch {
    /// `start`, `change` or `end`.
    pub phase: &'static str,
    pub scale: f64,
    pub x: f64,
    pub y: f64,
}

/// An element's new size (`onSize`): its content box and its border box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SizeEvent {
    pub width: f64,
    pub height: f64,
    pub border_width: f64,
    pub border_height: f64,
}

/// Where a scroll area is (`onScrollPosition`), and what moved it (`user`, `program`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollPosition {
    pub x: f64,
    pub y: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub source: &'static str,
}

/// A dragged element moved (`onDragMove`): where, and the drop target under it.
#[derive(Clone, Debug, PartialEq)]
pub struct DragMove {
    pub x: f64,
    pub y: f64,
    pub over: Option<String>,
}

/// A drag ended (`onDragEnd`): the drop target it was let go over, where, and whether it was
/// cancelled instead.
#[derive(Clone, Debug, PartialEq)]
pub struct DragEnd {
    pub target: Option<String>,
    pub x: f64,
    pub y: f64,
    pub cancelled: bool,
}

/// A drop on a drop target (`onDrop`): the dragged element's id and where.
#[derive(Clone, Debug, PartialEq)]
pub struct DropEvent {
    pub source: String,
    pub x: f64,
    pub y: f64,
}

/// An element's handler: it takes its payload out of an `Option<P>` (or reads it in place).
pub(crate) type Handler = Rc<RefCell<dyn FnMut(&mut dyn Any)>>;

/// A handler as TSX names it, with the payload its handlers take: setters register through it and
/// the dispatcher calls through it, so the two agree on the type.
pub(crate) struct On<P> {
    pub name: &'static str,
    _payload: PhantomData<fn(P)>,
}

impl<P> Clone for On<P> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<P> Copy for On<P> {}

impl<P: 'static> On<P> {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            _payload: PhantomData,
        }
    }

    /// A handler taking the payload by value.
    pub(crate) fn handler(self, mut f: impl FnMut(P) + 'static) -> Handler {
        Rc::new(RefCell::new(move |slot: &mut dyn Any| {
            if let Some(payload) = slot.downcast_mut::<Option<P>>().and_then(Option::take) {
                f(payload);
            }
        }))
    }

    /// A handler reading the payload in place (the dispatcher reads it after: `prevent_default`).
    pub(crate) fn handler_ref(self, mut f: impl FnMut(&P) + 'static) -> Handler {
        Rc::new(RefCell::new(move |slot: &mut dyn Any| {
            if let Some(Some(payload)) = slot.downcast_mut::<Option<P>>() {
                f(payload);
            }
        }))
    }

    /// Calls `handler` with `payload`, then gives the payload back if it read it in place.
    pub(crate) fn call(self, handler: &Handler, payload: P) -> Option<P> {
        let mut slot = Some(payload);
        (handler.borrow_mut())(&mut slot);
        slot
    }
}

/// Declares the handlers: each one's constant, TSX name and payload; and, for test suites, the list
/// of names (`surface::describe`) and the payload `testing::Headless::fire` builds from arguments.
macro_rules! handlers {
    ($($(#[$meta:meta])* $constant:ident: $payload:ty = $name:literal;)*) => {
        $($(#[$meta])* pub(crate) const $constant: On<$payload> = On::new($name);)*

        /// Every handler's TSX name.
        #[cfg(feature = "testing")]
        pub(crate) const HANDLERS: &[&str] = &[$($name),*];

        /// Calls `handler` (the handler named `name`) with its payload built from `args`.
        #[cfg(any(test, feature = "testing"))]
        pub(crate) fn call_with_args(name: &str, handler: &Handler, args: &[serde_json::Value]) -> Result<(), String> {
            $(if name == $name {
                let payload = <$payload as args::FromArgs>::from_args(args).map_err(|error| format!("{name}: {error}"))?;
                $constant.call(handler, payload);
                return Ok(());
            })*
            Err(format!("no element handler is named {name}"))
        }
    };
}

handlers! {
    ON_CLICK: PointerDetails = "onClick";
    ON_DOUBLE_CLICK: PointerDetails = "onDoubleClick";
    ON_POINTER_DOWN: PointerDetails = "onPointerDown";
    ON_POINTER_UP: PointerDetails = "onPointerUp";
    ON_POINTER_CANCEL: PointerDetails = "onPointerCancel";
    ON_POINTER_MOVE: Point = "onPointerMove";
    ON_POINTER_LEAVE: () = "onPointerLeave";
    ON_HOVER: bool = "onHover";
    ON_MOUSE_ENTER: () = "onMouseEnter";
    ON_MOUSE_LEAVE: () = "onMouseLeave";
    ON_WHEEL: Wheel = "onWheel";
    ON_CONTEXT_MENU: ContextMenu = "onContextMenu";
    ON_LONG_PRESS: () = "onLongPress";
    ON_PINCH: Pinch = "onPinch";
    ON_OUTSIDE_CLICK: () = "onOutsideClick";
    ON_FOCUS: () = "onFocus";
    ON_BLUR: () = "onBlur";
    ON_FOCUS_ENTER: FocusWithin = "onFocusEnter";
    ON_FOCUS_LEAVE: FocusWithin = "onFocusLeave";
    ON_KEY_DOWN: String = "onKeyDown";
    ON_ESCAPE: () = "onEscape";
    ON_TYPE_AHEAD: TypeAhead = "onTypeAhead";
    ON_SIZE: SizeEvent = "onSize";
    ON_CHANGE: String = "onChange";
    ON_SUBMIT: String = "onSubmit";
    ON_VALUE_CHANGE: f64 = "onValueChange";
    ON_SELECTION_CHANGE: SelectionChange = "onSelectionChange";
    ON_PASTE: Paste = "onPaste";
    ON_PASTE_TEXT: String = "onPasteText";
    ON_TEXT_INPUT: TextEntry = "onTextInput";
    ON_COMPOSITION: Composition = "onComposition";
    ON_TEXT_COMMAND: TextCommand = "onTextCommand";
    ON_TEXT_KEY: TextKey = "onTextKey";
    /// The offset, the largest offset, and what moved it (`user`, `program`).
    ON_SCROLL: (f64, f64, &'static str) = "onScroll";
    ON_SCROLL_POSITION: ScrollPosition = "onScrollPosition";
    ON_DRAG_START: Point = "onDragStart";
    ON_DRAG_MOVE: DragMove = "onDragMove";
    ON_DRAG_END: DragEnd = "onDragEnd";
    /// The dragged element's id.
    ON_DRAG_ENTER: String = "onDragEnter";
    ON_DRAG_LEAVE: String = "onDragLeave";
    ON_DROP: DropEvent = "onDrop";
    ON_FILE_DRAG_ENTER: Vec<String> = "onFileDragEnter";
    ON_FILE_DRAG_LEAVE: () = "onFileDragLeave";
    ON_FILE_DROP: FileDrop = "onFileDrop";
    ON_DATA_DRAG_ENTER: DataDragEnter = "onDataDragEnter";
    ON_DATA_DRAG_OVER: Point = "onDataDragOver";
    ON_DATA_DRAG_LEAVE: () = "onDataDragLeave";
    ON_DATA_DROP: DataDrop = "onDataDrop";
    ON_TRANSITION_END: MotionComplete = "onTransitionEnd";
    ON_MOTION_SETTLED: MotionSettled = "onMotionSettled";
    ON_ACCESSIBLE_ACTION: AccessibleAction = "onAccessibleAction";
    ON_MARKDOWN_LINK: String = "onMarkdownLink";
    ON_DIFF_TOGGLE_FILE: String = "onDiffToggleFile";
    /// How many lines are hidden, and the file.
    ON_DIFF_SHOW_MORE: (usize, Option<String>) = "onDiffShowMore";
    ON_DIFF_LINE_CLICK: DiffLineClick = "onDiffLineClick";
    ON_HIGHLIGHT: Highlight = "onHighlight";
    ON_VIRTUAL_LIST_LAYOUT: Vec<RowHeight> = "onVirtualListLayout";
    /// The row's index, its offset, and whether to scroll smoothly.
    ON_VIRTUAL_LIST_SCROLL_TO_ITEM: (usize, f64, bool) = "onVirtualListScrollToItem";
    ON_VIRTUAL_LIST_FOCUS: Option<String> = "onVirtualListFocus";
    ON_IMAGE_ERROR: ImageError = "onError";
    ON_IMAGE_LOAD: ImageLoad = "onLoad";
    ON_CLOSE_REQUEST: crate::components::CloseRequest = "onCloseRequest";
    ON_SURFACE: tarve_native::host::SurfaceEvent = "onSurface";
    /// A `<scene>` entity was clicked: the copy hit of an `<instances>`.
    ON_SCENE_CLICK: Option<u32> = "onSceneClick";
    /// The pointer came over a `<scene>` entity (`true`) or left it, and the copy of an `<instances>`.
    ON_SCENE_HOVER: (bool, Option<u32>) = "onSceneHover";
    ON_SCENE_LOAD: crate::components::ModelLoadEvent = "onSceneLoad";
    ON_SCENE_ERROR: crate::components::ModelErrorEvent = "onSceneError";
    /// What native reports of an `<audio>`/`<video>`, for the element to keep its state.
    ON_MEDIA: crate::elements::MediaReport = "onMedia";
    ON_LOADED_METADATA: crate::elements::MediaEventInfo = "onLoadedMetadata";
    ON_PLAY: crate::elements::MediaEventInfo = "onPlay";
    ON_PAUSE: crate::elements::MediaEventInfo = "onPause";
    ON_TIME_UPDATE: crate::elements::MediaEventInfo = "onTimeUpdate";
    ON_SEEKING: crate::elements::MediaEventInfo = "onSeeking";
    ON_SEEKED: crate::elements::MediaEventInfo = "onSeeked";
    ON_ENDED: crate::elements::MediaEventInfo = "onEnded";
    ON_WAITING: crate::elements::MediaEventInfo = "onWaiting";
    ON_CAN_PLAY: crate::elements::MediaEventInfo = "onCanPlay";
    ON_PROGRESS: crate::elements::MediaEventInfo = "onProgress";
    ON_AUDIO_TRACKS_CHANGE: crate::elements::MediaEventInfo = "onAudioTracksChange";
    ON_TEXT_TRACKS_CHANGE: crate::elements::MediaEventInfo = "onTextTracksChange";
    ON_CUE_CHANGE: crate::elements::MediaEventInfo = "onCueChange";
    /// A media element's `onError`, with its message and code.
    ON_MEDIA_ERROR: crate::elements::MediaErrorInfo = "onMediaError";
}

/// Payloads built from a test's arguments (`testing::Headless::fire`), as TSX handlers take them.
#[cfg(any(test, feature = "testing"))]
mod args {
    use super::*;
    use serde_json::Value;

    pub(crate) trait FromArgs: Sized {
        fn from_args(args: &[Value]) -> Result<Self, String>;
    }

    fn arg(args: &[Value], index: usize) -> &Value {
        args.get(index).unwrap_or(&Value::Null)
    }

    fn number(value: &Value, key: &str) -> f64 {
        value[key].as_f64().unwrap_or_default()
    }

    fn flag(value: &Value, key: &str) -> bool {
        value[key].as_bool().unwrap_or_default()
    }

    fn text(value: &Value, key: &str) -> Option<String> {
        value[key].as_str().map(str::to_string)
    }

    /// One of the words a field takes, as the static string native gives.
    fn word(
        value: Option<&str>,
        words: &[&'static str],
        fallback: &'static str,
    ) -> Result<&'static str, String> {
        match value {
            None => Ok(fallback),
            Some(value) => words
                .iter()
                .find(|word| **word == value)
                .copied()
                .ok_or_else(|| format!("{value:?} is none of {words:?}")),
        }
    }

    fn unsupported<T>() -> Result<T, String> {
        Err("this payload is not built from test arguments; send the native event instead".into())
    }

    impl FromArgs for () {
        fn from_args(_: &[Value]) -> Result<Self, String> {
            Ok(())
        }
    }

    impl FromArgs for bool {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            arg(args, 0)
                .as_bool()
                .ok_or_else(|| "takes a boolean".into())
        }
    }

    impl FromArgs for f64 {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            arg(args, 0).as_f64().ok_or_else(|| "takes a number".into())
        }
    }

    impl FromArgs for String {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            arg(args, 0)
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "takes a string".into())
        }
    }

    impl FromArgs for Option<String> {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok(arg(args, 0).as_str().map(str::to_string))
        }
    }

    impl FromArgs for Vec<String> {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let list = arg(args, 0).as_array().ok_or("takes a list of strings")?;
            Ok(list
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect())
        }
    }

    impl FromArgs for PointerDetails {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            if event.is_null() {
                return Ok(NO_POINTER);
            }
            Ok(PointerDetails {
                x: number(event, "x"),
                y: number(event, "y"),
                window_x: number(event, "windowX"),
                window_y: number(event, "windowY"),
                button: event["button"].as_i64().unwrap_or_default(),
                click_count: event["clickCount"].as_u64().unwrap_or_default() as u32,
                pointer_type: word(
                    event["pointerType"].as_str(),
                    &["", "mouse", "pen", "touch"],
                    "",
                )?,
                pressure: number(event, "pressure"),
                tilt_x: number(event, "tiltX"),
                tilt_y: number(event, "tiltY"),
                twist: number(event, "twist"),
                keys: Keys {
                    ctrl: flag(event, "ctrlKey"),
                    alt: flag(event, "altKey"),
                    shift: flag(event, "shiftKey"),
                    meta: flag(event, "metaKey"),
                },
            })
        }
    }

    impl FromArgs for Wheel {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(Wheel::new(
                PointerDetails::from_args(args)?,
                number(event, "deltaX"),
                number(event, "deltaY"),
            ))
        }
    }

    impl FromArgs for ContextMenu {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(ContextMenu::new(number(event, "x"), number(event, "y")))
        }
    }

    impl FromArgs for Point {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(Point {
                x: number(event, "x"),
                y: number(event, "y"),
            })
        }
    }

    impl FromArgs for Pinch {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(Pinch {
                phase: word(
                    event["phase"].as_str(),
                    &["start", "change", "end"],
                    "change",
                )?,
                scale: number(event, "scale"),
                x: number(event, "x"),
                y: number(event, "y"),
            })
        }
    }

    impl FromArgs for SizeEvent {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            let (width, height) = (number(event, "width"), number(event, "height"));
            let border = &event["borderBox"];
            Ok(SizeEvent {
                width,
                height,
                border_width: border["width"].as_f64().unwrap_or(width),
                border_height: border["height"].as_f64().unwrap_or(height),
            })
        }
    }

    impl FromArgs for (f64, f64, &'static str) {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let source = word(
                arg(args, 2)["source"].as_str(),
                &["user", "program"],
                "user",
            )?;
            Ok((
                arg(args, 0).as_f64().unwrap_or_default(),
                arg(args, 1).as_f64().unwrap_or_default(),
                source,
            ))
        }
    }

    impl FromArgs for ScrollPosition {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(ScrollPosition {
                x: number(event, "x"),
                y: number(event, "y"),
                max_x: number(event, "maxX"),
                max_y: number(event, "maxY"),
                source: word(event["source"].as_str(), &["user", "program"], "user")?,
            })
        }
    }

    impl FromArgs for DragMove {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(DragMove {
                x: number(event, "x"),
                y: number(event, "y"),
                over: text(event, "over"),
            })
        }
    }

    impl FromArgs for DragEnd {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(DragEnd {
                target: text(event, "target"),
                x: number(event, "x"),
                y: number(event, "y"),
                cancelled: flag(event, "cancelled"),
            })
        }
    }

    impl FromArgs for DropEvent {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(DropEvent {
                source: text(event, "source").unwrap_or_default(),
                x: number(event, "x"),
                y: number(event, "y"),
            })
        }
    }

    impl FromArgs for FileDrop {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            let paths = event["paths"].as_array().map(|paths| {
                paths
                    .iter()
                    .filter_map(|path| path.as_str().map(str::to_string))
                    .collect()
            });
            Ok(FileDrop {
                id: None,
                paths: paths.unwrap_or_default(),
                x: number(event, "x"),
                y: number(event, "y"),
            })
        }
    }

    impl FromArgs for FocusWithin {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(FocusWithin {
                id: String::new(),
                related_target: text(event, "relatedTarget"),
                target: text(event, "target"),
            })
        }
    }

    impl FromArgs for TypeAhead {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(TypeAhead {
                id: String::new(),
                query: text(event, "query").unwrap_or_default(),
                target: text(event, "target").unwrap_or_default(),
            })
        }
    }

    impl FromArgs for TextEntry {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok(TextEntry {
                id: String::new(),
                text: text(arg(args, 0), "text").unwrap_or_default(),
            })
        }
    }

    impl FromArgs for Composition {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            let cursor = &event["cursor"];
            let cursor = cursor["start"]
                .as_u64()
                .zip(cursor["end"].as_u64())
                .map(|(start, end)| [start as usize, end as usize]);
            Ok(Composition {
                cursor,
                id: String::new(),
                text: text(event, "text").unwrap_or_default(),
            })
        }
    }

    impl FromArgs for MotionComplete {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok(MotionComplete {
                id: String::new(),
                property: text(arg(args, 0), "property").unwrap_or_default(),
            })
        }
    }

    impl FromArgs for MotionSettled {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok(MotionSettled {
                id: String::new(),
                key: arg(args, 0)["key"].as_u64().unwrap_or_default(),
            })
        }
    }

    impl FromArgs for (usize, Option<String>) {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok((
                arg(args, 0).as_u64().unwrap_or_default() as usize,
                arg(args, 1).as_str().map(str::to_string),
            ))
        }
    }

    impl FromArgs for (usize, f64, bool) {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok((
                arg(args, 0).as_u64().unwrap_or_default() as usize,
                arg(args, 1).as_f64().unwrap_or_default(),
                arg(args, 2).as_bool().unwrap_or_default(),
            ))
        }
    }

    impl FromArgs for crate::components::CloseRequest {
        fn from_args(_: &[Value]) -> Result<Self, String> {
            Ok(crate::components::CloseRequest::new())
        }
    }

    macro_rules! unsupported {
        ($($type:ty),*) => {$(
            impl FromArgs for $type {
                fn from_args(_: &[Value]) -> Result<Self, String> {
                    unsupported()
                }
            }
        )*};
    }

    unsupported!(
        SelectionChange,
        Paste,
        TextCommand,
        TextKey,
        DataDragEnter,
        DataDrop,
        AccessibleAction,
        DiffLineClick,
        Highlight,
        Vec<RowHeight>,
        ImageError,
        ImageLoad,
        crate::elements::MediaReport
    );

    impl FromArgs for tarve_native::host::SurfaceEvent {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(Self {
                event: word(
                    event["type"].as_str(),
                    &["ready", "resize", "frame", "destroyed"],
                    "ready",
                )?,
                handle: text(event, "handle"),
                handle_type: match event["handleType"].as_str() {
                    None => None,
                    Some(kind) => Some(word(
                        Some(kind),
                        &[
                            "ISwapChainPanelNative",
                            "TarveGL",
                            "TarveFrames",
                            "X11Window",
                        ],
                        "",
                    )?),
                },
                height: number(event, "height") as u32,
                id: String::new(),
                message: text(event, "message"),
                scale: event["scale"].as_f64().unwrap_or(1.0),
                width: number(event, "width") as u32,
            })
        }
    }

    impl FromArgs for Option<u32> {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok(arg(args, 0).as_u64().map(|index| index as u32))
        }
    }

    impl FromArgs for (bool, Option<u32>) {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok((
                arg(args, 0).as_bool().unwrap_or_default(),
                arg(args, 1).as_u64().map(|index| index as u32),
            ))
        }
    }

    impl FromArgs for crate::components::ModelLoadEvent {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            let clips = event["clips"].as_array().map(|clips| {
                clips
                    .iter()
                    .filter_map(|clip| clip.as_str().map(str::to_string))
                    .collect()
            });
            Ok(Self {
                clips: clips.unwrap_or_default(),
                vertices: event["vertices"].as_u64().unwrap_or_default() as usize,
                triangles: event["triangles"].as_u64().unwrap_or_default() as usize,
            })
        }
    }

    impl FromArgs for crate::components::ModelErrorEvent {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            Ok(Self {
                message: text(arg(args, 0), "message").unwrap_or_default(),
            })
        }
    }

    impl FromArgs for crate::elements::MediaEventInfo {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let event = arg(args, 0);
            Ok(Self {
                current_time: number(event, "currentTime"),
                duration: event["duration"].as_f64(),
                paused: event["paused"].as_bool().unwrap_or(true),
                video_width: number(event, "videoWidth") as u32,
                video_height: number(event, "videoHeight") as u32,
                buffered: number(event, "buffered"),
                filename: text(event, "filename"),
                waiting: flag(event, "waiting"),
                seeking: flag(event, "seeking"),
                cue_text: text(event, "cueText").unwrap_or_default(),
                ..Self::default()
            })
        }
    }

    impl FromArgs for crate::elements::MediaErrorInfo {
        fn from_args(args: &[Value]) -> Result<Self, String> {
            let message = arg(args, 0).as_str().unwrap_or_default().to_string();
            let error = arg(args, 1);
            let code = word(
                error["code"].as_str(),
                &["network", "format", "decode", "aborted"],
                "decode",
            )?;
            Ok(Self { code, message })
        }
    }
}
