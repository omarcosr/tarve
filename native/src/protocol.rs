pub(crate) use crate::byte_handles::Payload;
pub use crate::image_data::{EncodedImage, IconImage, Src, SystemImage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;

mod decode;
pub(crate) mod jump_list;
pub(crate) mod notifications;
pub(crate) mod requests;
pub use requests::FileDialogOptions;
mod errors;
mod motion_from;
#[cfg(test)]
mod no_json_tests;
#[cfg(feature = "scene3d-props")]
pub mod scene3d;
#[cfg(not(feature = "scene3d-props"))]
mod scene3d_sent;
pub(crate) mod schema;
mod style_table;
mod style_validation;
pub(crate) mod style_view;
mod syntax_theme;
pub(crate) mod taskbar;
pub mod text_client;
pub mod text_hints;
mod text_runs;
#[cfg(test)]
mod validate_tests;
pub mod wire;
pub use errors::{error, fatal_error, nonfatal_error, refused};
pub use motion_from::{MotionFrom, MotionTransform};
#[cfg(not(feature = "scene3d-props"))]
pub use scene3d_sent::Scene3dSent;
pub(crate) use schema::StyleKey;
use schema::{MOTION_PROPERTIES, NUMERIC_MOTION_PROPERTIES, STATE_STYLE_KEYS};
#[cfg(test)]
pub(crate) use style_table::clear_style_table;
pub(crate) use style_table::{EMPTY_OBJECT, merge_set, style_from_json, value_from_json};
use style_table::{install_style_table, root_then_clear};
#[allow(unused_imports)]
pub(crate) use style_validation::*;
pub(crate) use style_view::{StyleRead, View};
pub use syntax_theme::SyntaxTheme;
pub use tarve_style::StyleValue;
pub use text_hints::{SelectMode, SelectionDirection};
#[cfg(test)]
pub(crate) use text_runs::runs_from_json;
pub use text_runs::{TextRun, TextRuns};

pub const VERSION: u32 = 75;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RendererPreference {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

fn range_max() -> f64 {
    100.0
}
fn range_step() -> f64 {
    1.0
}
/// Fields in the order of their JSON keys: `inspect` writes a node's control as declared, its keys
/// sorted as a `json!` object had them.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Control {
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub expanded: Option<bool>,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "range_max")]
    pub max: f64,
    #[serde(default)]
    pub min: f64,
    /// A tree, grid or list whose items can be selected together (`aria-multiselectable`):
    /// Shift with the moving keys, Ctrl/Cmd+Space and Select All reach the focused item.
    #[serde(default)]
    pub multiselectable: bool,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub required: bool,
    pub role: String,
    #[serde(default)]
    pub selected: Option<bool>,
    #[serde(default)]
    pub sort_direction: String,
    #[serde(default = "range_step")]
    pub step: f64,
    #[serde(default)]
    pub value: f64,
}

/// An ARIA state that is a flag or one of a few names (`aria-checked="mixed"`,
/// `aria-current="page"`, `aria-invalid="spelling"`, `aria-haspopup="menu"`).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum AriaToken {
    Flag(bool),
    Name(String),
}

/// A node's WAI-ARIA role, states, relations and live region (`aria`), and the virtual accessible
/// nodes of a custom-drawn one: what assistive technology reads, nothing it does.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Aria {
    pub role: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub role_description: Option<String>,
    pub key_shortcuts: Option<String>,
    pub placeholder: Option<String>,
    pub checked: Option<AriaToken>,
    pub pressed: Option<AriaToken>,
    pub selected: Option<bool>,
    pub expanded: Option<bool>,
    pub current: Option<AriaToken>,
    pub busy: bool,
    pub invalid: Option<AriaToken>,
    pub required: bool,
    pub read_only: bool,
    pub disabled: bool,
    pub hidden: bool,
    pub modal: bool,
    pub multiselectable: bool,
    pub multiline: bool,
    pub orientation: Option<String>,
    pub has_popup: Option<AriaToken>,
    pub sort: Option<String>,
    pub level: Option<f64>,
    pub pos_in_set: Option<f64>,
    pub set_size: Option<f64>,
    pub row_index: Option<f64>,
    pub col_index: Option<f64>,
    pub row_count: Option<f64>,
    pub col_count: Option<f64>,
    pub row_span: Option<f64>,
    pub col_span: Option<f64>,
    pub value_now: Option<f64>,
    pub value_min: Option<f64>,
    pub value_max: Option<f64>,
    pub value_text: Option<String>,
    pub labelled_by: Vec<String>,
    pub described_by: Vec<String>,
    pub controls: Vec<String>,
    pub owns: Vec<String>,
    pub flow_to: Vec<String>,
    pub details: Vec<String>,
    pub error_message: Option<String>,
    pub active_descendant: Option<String>,
    pub live: Option<String>,
    pub atomic: Option<bool>,
    pub relevant: Option<String>,
    /// What assistive technology may ask of the node (or virtual node) that the app carries
    /// out: its `accessibleAction` event.
    pub actions: Vec<String>,
    pub nodes: Vec<AccessibleNode>,
}

/// A virtual accessible node of a custom-drawn node: one part of what it draws, in its border box.
/// Read by `decode` without serde's buffered `flatten`.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AccessibleNode {
    pub id: String,
    pub value: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub children: Vec<AccessibleNode>,
    #[serde(flatten)]
    pub aria: Aria,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VirtualListLayout {
    pub estimated_item_height: f64,
    pub item_count: usize,
    pub window_start: usize,
    pub window_end: usize,
    #[serde(default)]
    pub rendered_keys: Vec<String>,
    pub retained_key: Option<String>,
    #[serde(default = "default_virtual_list_alignment")]
    pub alignment: String,
    #[serde(default)]
    pub follow_tail: bool,
    pub scroll_request: Option<VirtualListScrollRequest>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VirtualListScrollRequest {
    pub generation: u64,
    pub offset: f64,
    /// Ease to the offset over a few hundred milliseconds instead of jumping.
    #[serde(default)]
    pub smooth: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextHighlightRange {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextHighlight {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub ranges: Vec<TextHighlightRange>,
    pub active_index: Option<usize>,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default)]
    pub whole_word: bool,
    pub color: Option<String>,
    pub active_color: Option<String>,
}

fn default_virtual_list_alignment() -> String {
    "top".into()
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImageSource {
    Encoded {
        key: String,
        data: EncodedImage,
        #[serde(default)]
        media_type: String,
    },
    Rgba {
        key: String,
        data: Payload,
        width: u32,
        height: u32,
        #[serde(default)]
        premultiplied: bool,
    },
}

impl ImageSource {
    pub fn key(&self) -> &str {
        match self {
            Self::Encoded { key, .. } | Self::Rgba { key, .. } => key,
        }
    }
}

/// What a `<canvas>` draws on its bitmap: a list (`crate::canvas` reads it) and the image
/// sources its image ops name by index.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct CanvasPayload {
    pub list: Payload,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<CanvasImageSource>,
}

/// An image a canvas draws, as an image node carries it (a path, or bytes), a `<canvas>` by
/// id, drawn from its bitmap, or pixels held by handle: an `OffscreenCanvas` as it was when drawn,
/// an `ImageBitmap` (`crate::tree::offscreen`).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum CanvasImageSource {
    Path {
        path: Src,
    },
    Image {
        image: Box<ImageSource>,
    },
    Canvas {
        canvas: String,
    },
    Bitmap {
        bitmap: crate::tree::offscreen::BitmapImage,
    },
}

/// A node's style: typed values by `StyleKey` in one shared pointer (`tarve_style::Style`).
///
/// Component trees repeat the same style on every row, button and label: the readers intern it
/// (`intern`), so equal styles keep one allocation, clones are a reference count and equal styles
/// compare by pointer first. Writes copy a shared style first and never touch the shared copy. A
/// lookup is a bit test, a popcount and an index; an absent key, the common case, the bit test.
pub type NodeStyle = tarve_style::Style;

/// Closed sets of names a node field takes: one byte each instead of a `String`. A name
/// outside the set reads as `Unknown`, and the node keeps it (`NodeExtra::unknown`) for
/// validation to report and serialization to give back.
macro_rules! name_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal),* $(,)? } default $default:ident = $default_text:literal) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant,)*
            #[default]
            $default,
            Unknown,
        }

        impl $name {
            pub fn parse(name: &str) -> Self {
                match name {
                    $($text => Self::$variant,)*
                    $default_text => Self::$default,
                    _ => Self::Unknown,
                }
            }
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)*
                    Self::$default => $default_text,
                    Self::Unknown => "",
                }
            }
        }

        impl std::ops::Deref for $name {
            type Target = str;
            fn deref(&self) -> &str {
                self.as_str()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.as_str() == other && *self != Self::Unknown
            }
        }

        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                *self == **other
            }
        }

        impl PartialEq<String> for $name {
            fn eq(&self, other: &String) -> bool {
                *self == **other
            }
        }

        impl PartialEq<$name> for &str {
            fn eq(&self, other: &$name) -> bool {
                *other == **self
            }
        }

        impl PartialEq<$name> for String {
            fn eq(&self, other: &$name) -> bool {
                *other == **self
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl From<&str> for $name {
            fn from(name: &str) -> Self {
                Self::parse(name)
            }
        }
    };
}

name_enum! {
    /// A node's `kind`.
    NodeKind {
        Window = "window",
        Titlebar = "titlebar",
        Row = "row",
        Column = "column",
        Text = "text",
        Markdown = "markdown",
        Code = "code",
        Diff = "diff",
        Button = "button",
        Image = "image",
        Scroll = "scroll",
        Input = "input",
        Textarea = "textarea",
        Pressable = "pressable",
        Svg = "svg",
        Slider = "slider",
        Splitter = "splitter",
        Video = "video",
        Surface = "surface",
        Canvas = "canvas",
        Scene = "scene",
        Group = "group",
        Camera = "camera",
        Light = "light",
        Mesh = "mesh",
        Model = "model",
        Instances = "instances",
        Buffer = "buffer",
        Texture = "texture",
        Compute = "compute",
    } default View = "view"
}

impl NodeKind {
    /// What a `<scene>` holds (any depth) instead of laid-out boxes: placed in 3D, not by layout.
    pub const fn is_scene_entity(self) -> bool {
        matches!(
            self,
            Self::Group | Self::Camera | Self::Light | Self::Mesh | Self::Model | Self::Instances
        ) || self.is_scene_gpu()
    }

    /// A scene's GPU resources and compute passes: shared by name, nothing drawn or placed.
    pub const fn is_scene_gpu(self) -> bool {
        matches!(self, Self::Buffer | Self::Texture | Self::Compute)
    }
}

name_enum! {
    /// An input's `inputType`.
    InputType {
        Password = "password",
        Email = "email",
        Number = "number",
        Search = "search",
        Tel = "tel",
        Url = "url",
    } default Text = "text"
}

name_enum! {
    /// A scroll area's `scrollOrientation`.
    ScrollOrientation {
        Horizontal = "horizontal",
        Both = "both",
    } default Vertical = "vertical"
}

/// The fields few nodes set, boxed apart from the node (`Node::extra`): code, diffs, images,
/// inputs, controls and lists hold one, a plain box or text none.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeExtra {
    pub source: String,
    pub language: String,
    pub path: String,
    pub show_line_numbers: bool,
    pub syntax_theme: SyntaxTheme,
    pub word_diff: bool,
    pub collapsed_paths: Vec<String>,
    pub max_lines: Option<usize>,
    pub old_text: Option<String>,
    pub new_text: Option<String>,
    pub highlight: Option<Box<TextHighlight>>,
    /// Inline styled ranges of a text node (`<strong>`, `<a>`, … inside a
    /// paragraph), byte offsets into `text`; `None` where the node gave none.
    pub runs: Option<TextRuns>,
    pub src: Src,
    pub image: Option<Box<ImageSource>>,
    pub fit: String,
    /// An animated image holds the frame it shows instead of playing.
    pub paused: bool,
    /// An image node emits `imageLoad` the first time it draws each source's pixels.
    pub report_load: bool,
    /// `<surface>`: pictures the UI composes (`TarveFrames`) whatever the renderer, instead of
    /// a swap chain under the UI or GL images.
    pub frames: bool,
    pub svg: String,
    pub canvas: Option<Box<CanvasPayload>>,
    pub value: Option<String>,
    pub placeholder: String,
    /// The most characters (Unicode scalar values) the user can bring an `input`/`textarea`
    /// to (HTML `maxlength`): typing past it is dropped and a paste is cut to fit. A longer
    /// `value` set by the app is kept and can only shrink.
    pub max_length: Option<usize>,
    /// The user's edits of the field the app had seen (`TextValue::edits`) when it sent
    /// `value`: a value sent before a later edit leaves what was typed since, which that edit's
    /// `change` brings to the app. None (a host older than it; a value the app sets of its own
    /// accord): `value` is shown. JSON and wire hosts name it `seenEdits`, by name on the wire
    /// (`wire::SEEN_EDITS`); a full update's go beside its tree (`Node::set_seen_edits`).
    pub seen_edits: Option<u32>,
    /// An `input`/`textarea`'s keyboard hints, `reportSelection` and `reportPaste`.
    pub text_hints: text_hints::TextHints,
    pub scroll_speed: f64,
    pub virtual_list: Option<Box<VirtualListLayout>>,
    pub control: Option<Box<Control>>,
    pub labelled_by: Vec<String>,
    pub roving_group: String,
    pub window_action: String,
    pub motion_from: Option<Box<MotionFrom>>,
    /// Asks for one `motionSettled` once none of `properties` runs a transition.
    pub motion_wait: Option<Box<MotionWait>>,
    /// Takes text, URLs, files and images dragged in from other apps (`dataDrag*` events).
    pub data_drop_target: bool,
    /// What a drop on this data drop target does: `copy` (by default), `move`, `link` or `none`
    /// (refused: the system shows no-drop and nothing is dropped).
    pub drop_effect: Option<DropEffect>,
    /// Moves and size changes between layouts animate (`transition.layout`), as Framer Motion's
    /// `layout` prop.
    pub layout: bool,
    /// A `<scene>`'s settings and its entities' (camera, light, mesh, …) properties.
    pub scene3d: Scene3dProps,
    /// Emit `typeAhead` with the text typed while a control in its subtree (or itself) has
    /// focus: the collection holding the control finds the item it names.
    pub report_type_ahead: bool,
    pub aria: Option<Box<Aria>>,
    /// An editor the app draws types into it (`text_client::TextClient`).
    pub text_client: Option<Box<text_client::TextClient>>,
    /// The `kind`, `inputType` and `scrollOrientation` names sent that are `Unknown`.
    pub unknown: [Option<Box<str>>; 3],
}

/// A node's `scene3d`, read once as it arrives (`scene3d::Scene3d`). Without the `scene3d-props`
/// feature only its fingerprint is kept: a scene then only reports that it cannot show, again
/// when it changes.
#[cfg(feature = "scene3d-props")]
pub type Scene3dProps = Option<Box<scene3d::Scene3d>>;
#[cfg(not(feature = "scene3d-props"))]
pub type Scene3dProps = Scene3dSent;

/// `scene3d` as the JSON node reader takes it: into its types (`scene3d::props`) where the library
/// has them, else as sent, its fingerprint taken afterwards (`SentJson::read_into`).
#[cfg(feature = "scene3d-props")]
type Scene3dJson = Scene3dProps;
#[cfg(not(feature = "scene3d-props"))]
type Scene3dJson = Value;

#[cfg(feature = "scene3d-props")]
const NO_SCENE3D: Scene3dProps = None;
#[cfg(not(feature = "scene3d-props"))]
const NO_SCENE3D: Scene3dProps = Scene3dSent::NONE;

fn no_scene3d(props: &&Scene3dProps) -> bool {
    props.is_none()
}

/// `key` tells one wait from the next on the same node.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct MotionWait {
    pub key: u64,
    pub properties: Vec<String>,
}

static NO_EXTRA: NodeExtra = NodeExtra {
    source: String::new(),
    language: String::new(),
    path: String::new(),
    show_line_numbers: false,
    syntax_theme: SyntaxTheme::NONE,
    word_diff: true,
    collapsed_paths: Vec::new(),
    max_lines: None,
    old_text: None,
    new_text: None,
    highlight: None,
    runs: None,
    src: Src::EMPTY,
    image: None,
    fit: String::new(),
    paused: false,
    report_load: false,
    frames: false,
    svg: String::new(),
    canvas: None,
    value: None,
    placeholder: String::new(),
    max_length: None,
    seen_edits: None,
    text_hints: text_hints::TextHints::NONE,
    scroll_speed: 1.0,
    virtual_list: None,
    control: None,
    labelled_by: Vec::new(),
    roving_group: String::new(),
    window_action: String::new(),
    motion_from: None,
    motion_wait: None,
    data_drop_target: false,
    drop_effect: None,
    layout: false,
    scene3d: NO_SCENE3D,
    report_type_ahead: false,
    aria: None,
    text_client: None,
    unknown: [None, None, None],
};

impl Default for NodeExtra {
    fn default() -> Self {
        NO_EXTRA.clone()
    }
}

/// A node's `NodeExtra`, absent while every field holds its default: equal to a boxed default.
#[derive(Clone, Debug, Default)]
pub struct Extra(Option<Box<NodeExtra>>);

impl PartialEq for Extra {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (a, b) => a.as_deref().unwrap_or(&NO_EXTRA) == b.as_deref().unwrap_or(&NO_EXTRA),
        }
    }
}

/// Bits of a node's `pointerHandlers`: the element pointer events it takes.
pub mod pointer_handlers {
    /// `pointerDown`, `pointerUp` and `pointerCancel`.
    pub const PRESS: u8 = 1;
    /// `doubleClick`.
    pub const DOUBLE_CLICK: u8 = 2;
    /// `wheel`, which holds the turn's scroll until the app answers (`wheelResult`).
    pub const WHEEL: u8 = 4;
    /// `context` (`onContextMenu`), which holds the built-in edit menu until the app answers
    /// (`contextResult`).
    pub const CONTEXT_MENU: u8 = 8;
}

/// A node's handle in its tree, which keys the native maps instead of its id: given when the
/// tree takes the node, kept while it stays and never given to another node meanwhile. 0 is
/// none (a node no tree holds); the top bit marks an input's IME composition (`ime`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey(pub(crate) u32);

impl NodeKey {
    const IME: u32 = 1 << 31;
    /// The highest handle a tree gives, below the IME bit.
    pub(crate) const MAX: u32 = Self::IME - 1;

    /// The layout of this input's text with its IME composition in it.
    pub(crate) fn ime(self) -> Self {
        Self(self.0 | Self::IME)
    }

    /// The node an IME layout key is of (itself for a node's key).
    pub(crate) fn node(self) -> Self {
        Self(self.0 & !Self::IME)
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    pub id: String,
    /// Its handle in the tree holding it (none outside one): no part of what the node is.
    pub key: NodeKey,
    pub kind: NodeKind,
    pub input_type: InputType,
    pub scroll_orientation: ScrollOrientation,
    pub style: NodeStyle,
    pub children: Vec<Node>,
    pub text: String,
    pub rich: Option<Arc<crate::rich::RichContent>>,
    pub extra: Extra,
    /// `<surface>`: a native view the producer draws into (X11 child window) instead of frames.
    pub native: bool,
    pub disabled: bool,
    pub submit_on_enter: bool,
    /// An `input`/`textarea` the user can focus, select, copy and scroll but not edit
    /// (HTML `readonly`); the app can still change its `value`.
    pub read_only: bool,
    /// A scroll area that keeps its end in view while the content grows, as long as it was
    /// at the end (a chat, a log). Scrolling away stops it; scrolling back resumes it.
    pub follow_tail: bool,
    pub modal: bool,
    pub portal: bool,
    pub dismiss_on_outside: bool,
    pub close_intercept: bool,
    pub focusable: bool,
    pub drag_region: bool,
    pub draggable: bool,
    pub drop_target: bool,
    /// Takes files dragged in from the system (Explorer, Finder, a file manager).
    pub file_drop_target: bool,
    /// Emit a `size` event with the inner (padding box minus padding) size whenever it changes.
    pub report_size: bool,
    /// Emit a `longPress` event when a press on this node (or a descendant) is held still for
    /// `LONG_PRESS`; the release that ends it sends no `click`.
    pub long_press: bool,
    /// Emit `pinch` events for two-finger pinches (touch screens, trackpads) over this node.
    pub pinch: bool,
    /// Emit `pointerMove` events with the pointer's position inside this node
    /// while it is over the node or anything in it.
    pub report_pointer: bool,
    /// The element pointer events it takes for presses, double clicks and wheel turns over
    /// it or anything in it (`pointer_handlers` bits).
    pub pointer_handlers: u8,
    /// A press on it, or on anything inside it that cannot take focus, leaves keyboard focus
    /// where it is (DOM `preventDefault()` on `mousedown`), as a drag region does.
    pub keep_focus: bool,
    /// A node that is no control (a `<surface>`, a view) takes keyboard focus like one: from a
    /// press, Tab and `focus`, without click activation on Enter/Space.
    pub focus_target: bool,
    /// Emit a `key` event for every key Tarve handles while it has focus (`onKeyDown` on a text
    /// field or a focus target), after its own handling of the key.
    pub report_keys: bool,
    /// It and everything inside it take no pointer, focus or activation and are hidden from
    /// assistive technology, search and copy, with no change to how they look (HTML `inert`).
    pub inert: bool,
    /// On a disabled node: what it holds keeps its own look instead of its `disabled` style.
    pub disable_auto_dimming: bool,
    /// Emit `focusEnter`/`focusLeave` when keyboard focus comes into or leaves its subtree.
    pub report_focus_within: bool,
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            id,
            key: _,
            kind,
            input_type,
            scroll_orientation,
            style,
            children,
            text,
            rich,
            extra,
            native,
            disabled,
            submit_on_enter,
            read_only,
            follow_tail,
            modal,
            portal,
            dismiss_on_outside,
            close_intercept,
            focusable,
            drag_region,
            draggable,
            drop_target,
            file_drop_target,
            report_size,
            long_press,
            pinch,
            report_pointer,
            pointer_handlers,
            keep_focus,
            focus_target,
            report_keys,
            inert,
            disable_auto_dimming,
            report_focus_within,
        } = self;
        *id == other.id
            && *kind == other.kind
            && *pointer_handlers == other.pointer_handlers
            && *input_type == other.input_type
            && *scroll_orientation == other.scroll_orientation
            && *style == other.style
            && *text == other.text
            && *rich == other.rich
            && *extra == other.extra
            && [
                *native,
                *disabled,
                *submit_on_enter,
                *read_only,
                *follow_tail,
                *modal,
                *portal,
                *dismiss_on_outside,
                *close_intercept,
                *focusable,
                *drag_region,
                *draggable,
                *drop_target,
                *file_drop_target,
                *report_size,
                *long_press,
                *pinch,
                *report_pointer,
                *keep_focus,
                *focus_target,
                *report_keys,
                *inert,
                *disable_auto_dimming,
                *report_focus_within,
            ] == [
                other.native,
                other.disabled,
                other.submit_on_enter,
                other.read_only,
                other.follow_tail,
                other.modal,
                other.portal,
                other.dismiss_on_outside,
                other.close_intercept,
                other.focusable,
                other.drag_region,
                other.draggable,
                other.drop_target,
                other.file_drop_target,
                other.report_size,
                other.long_press,
                other.pinch,
                other.report_pointer,
                other.keep_focus,
                other.focus_target,
                other.report_keys,
                other.inert,
                other.disable_auto_dimming,
                other.report_focus_within,
            ]
            && *children == other.children
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        NodeJson::deserialize(deserializer).map(Node::from)
    }
}

impl Serialize for Node {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        NodeJsonRef::from(self).serialize(serializer)
    }
}

impl Node {
    /// A node with every field at the default its JSON would get when absent.
    pub fn blank(id: String, kind: &str, style: NodeStyle) -> Self {
        let mut node = Self {
            id,
            key: NodeKey::default(),
            kind: NodeKind::View,
            input_type: InputType::Text,
            scroll_orientation: ScrollOrientation::Vertical,
            style,
            children: Vec::new(),
            text: String::new(),
            rich: None,
            extra: Extra(None),
            native: false,
            disabled: false,
            submit_on_enter: false,
            read_only: false,
            follow_tail: false,
            modal: false,
            portal: false,
            dismiss_on_outside: false,
            close_intercept: false,
            focusable: true,
            drag_region: false,
            draggable: false,
            drop_target: false,
            file_drop_target: false,
            report_size: false,
            long_press: false,
            pinch: false,
            report_pointer: false,
            pointer_handlers: 0,
            keep_focus: false,
            focus_target: false,
            report_keys: false,
            inert: false,
            disable_auto_dimming: false,
            report_focus_within: false,
        };
        node.set_kind(kind);
        node
    }

    /// The fields few nodes set (their defaults when it sets none).
    #[inline]
    pub fn extra(&self) -> &NodeExtra {
        self.extra.0.as_deref().unwrap_or(&NO_EXTRA)
    }

    /// The fields few nodes set, for writing: boxed on first use.
    pub fn extra_mut(&mut self) -> &mut NodeExtra {
        self.extra.0.get_or_insert_with(Default::default)
    }

    /// Drops the boxed fields when every one holds its default (set explicitly).
    pub(crate) fn shrink_extra(&mut self) {
        if self.extra.0.as_deref() == Some(&NO_EXTRA) {
            self.extra.0 = None;
        }
    }

    fn set_name<T: PartialEq + Copy>(
        &mut self,
        slot: usize,
        value: T,
        unknown: T,
        name: &str,
    ) -> T {
        if value == unknown {
            self.extra_mut().unknown[slot] = Some(name.into());
        } else if let Some(extra) = &mut self.extra.0 {
            extra.unknown[slot] = None;
            self.shrink_extra();
        }
        value
    }

    /// Whether the node holds a `NodeExtra` box.
    #[cfg(test)]
    pub(crate) fn boxes_extra(&self) -> bool {
        self.extra.0.is_some()
    }

    pub fn set_kind(&mut self, name: &str) {
        self.kind = self.set_name(0, NodeKind::parse(name), NodeKind::Unknown, name);
    }

    #[cfg(feature = "scene3d-props")]
    pub(crate) fn set_scene3d(&mut self, props: scene3d::Scene3d) {
        self.extra_mut().scene3d = props.boxed();
    }

    #[cfg(not(feature = "scene3d-props"))]
    pub(crate) fn set_scene3d(&mut self, props: Scene3dSent) {
        self.extra_mut().scene3d = props;
    }

    pub fn set_input_type(&mut self, name: String) {
        self.input_type = self.set_name(1, InputType::parse(&name), InputType::Unknown, &name);
    }

    pub fn set_scroll_orientation(&mut self, name: String) {
        self.scroll_orientation = self.set_name(
            2,
            ScrollOrientation::parse(&name),
            ScrollOrientation::Unknown,
            &name,
        );
    }

    fn name_of<'a>(&'a self, slot: usize, known: &'static str) -> &'a str {
        if known.is_empty() {
            self.extra().unknown[slot].as_deref().unwrap_or("")
        } else {
            known
        }
    }

    /// `kind` as sent (`Unknown` included).
    pub fn kind_name(&self) -> &str {
        self.name_of(0, self.kind.as_str())
    }

    pub fn input_type_name(&self) -> &str {
        self.name_of(1, self.input_type.as_str())
    }

    pub fn scroll_orientation_name(&self) -> &str {
        self.name_of(2, self.scroll_orientation.as_str())
    }
}

/// A node as JSON has it: what `Node` reads from.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NodeJson {
    pub id: String,
    pub kind: String,
    #[serde(default, deserialize_with = "style_table::node_style")]
    pub style: NodeStyle,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub show_line_numbers: bool,
    #[serde(default)]
    pub syntax_theme: Value,
    #[serde(default = "default_true")]
    pub word_diff: bool,
    #[serde(default)]
    pub collapsed_paths: Vec<String>,
    pub max_lines: Option<usize>,
    #[serde(default)]
    pub old_text: Option<String>,
    #[serde(default)]
    pub new_text: Option<String>,
    pub highlight: Option<Box<TextHighlight>>,
    #[serde(default)]
    pub runs: Option<TextRuns>,
    #[serde(default)]
    pub src: Src,
    pub image: Option<Box<ImageSource>>,
    #[serde(default)]
    pub fit: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub report_load: bool,
    #[serde(default)]
    pub frames: bool,
    #[serde(default)]
    pub native: bool,
    #[serde(default)]
    pub svg: String,
    #[serde(default)]
    pub canvas: Option<Box<CanvasPayload>>,
    #[serde(default)]
    pub disabled: bool,
    pub value: Option<String>,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default = "default_input_type")]
    pub input_type: String,
    #[serde(default)]
    pub submit_on_enter: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub max_length: Option<usize>,
    #[serde(default)]
    pub seen_edits: Option<u32>,
    #[serde(default)]
    pub input_mode: Option<text_hints::InputMode>,
    #[serde(default)]
    pub enter_key_hint: Option<text_hints::EnterKeyHint>,
    #[serde(default)]
    pub auto_capitalize: Option<text_hints::AutoCapitalize>,
    #[serde(default)]
    pub auto_correct: Option<bool>,
    #[serde(default)]
    pub spell_check: Option<bool>,
    #[serde(default)]
    pub report_selection: bool,
    #[serde(default)]
    pub report_paste: bool,
    #[serde(default = "default_scroll_speed")]
    pub scroll_speed: f64,
    #[serde(default = "default_scroll_orientation")]
    pub scroll_orientation: String,
    #[serde(default)]
    pub follow_tail: bool,
    pub virtual_list: Option<Box<VirtualListLayout>>,
    pub control: Option<Box<Control>>,
    #[serde(default)]
    pub modal: bool,
    #[serde(default)]
    pub portal: bool,
    #[serde(default)]
    pub dismiss_on_outside: bool,
    #[serde(default)]
    pub labelled_by: Vec<String>,
    #[serde(default)]
    pub close_intercept: bool,
    #[serde(default = "default_true")]
    pub focusable: bool,
    #[serde(default)]
    pub roving_group: String,
    #[serde(default)]
    pub drag_region: bool,
    #[serde(default)]
    pub draggable: bool,
    #[serde(default)]
    pub drop_target: bool,
    #[serde(default)]
    pub file_drop_target: bool,
    #[serde(default)]
    pub report_size: bool,
    #[serde(default)]
    pub long_press: bool,
    #[serde(default)]
    pub pinch: bool,
    #[serde(default)]
    pub report_pointer: bool,
    #[serde(default)]
    pub pointer_handlers: u8,
    #[serde(default)]
    pub window_action: String,
    #[serde(default)]
    pub motion_from: Value,
    #[serde(default)]
    pub motion_wait: Option<Box<MotionWait>>,
    #[serde(default)]
    pub data_drop_target: bool,
    #[serde(default)]
    pub drop_effect: Option<DropEffect>,
    #[serde(default)]
    pub layout: bool,
    #[serde(default)]
    #[cfg_attr(feature = "scene3d-props", serde(deserialize_with = "scene3d::props"))]
    pub scene3d: Scene3dJson,
    #[serde(default)]
    pub keep_focus: bool,
    #[serde(default)]
    pub focus_target: bool,
    #[serde(default)]
    pub report_keys: bool,
    #[serde(default)]
    pub inert: bool,
    #[serde(default)]
    pub disable_auto_dimming: bool,
    #[serde(default)]
    pub report_focus_within: bool,
    #[serde(default)]
    pub report_type_ahead: bool,
    #[serde(default)]
    pub aria: Option<Box<Aria>>,
    #[serde(default)]
    pub text_client: Option<Box<text_client::TextClient>>,
}

fn default_true() -> bool {
    true
}
fn default_input_type() -> String {
    "text".into()
}
fn default_scroll_speed() -> f64 {
    1.0
}
fn default_scroll_orientation() -> String {
    "vertical".into()
}

/// What a JSON node sent for the fields the node keeps typed, as the reader took it (`Value`).
struct SentJson {
    syntax_theme: Value,
    motion_from: Value,
    #[cfg(not(feature = "scene3d-props"))]
    scene3d: Value,
}

impl SentJson {
    fn any(&self) -> bool {
        #[cfg(not(feature = "scene3d-props"))]
        if !self.scene3d.is_null() {
            return true;
        }
        !self.syntax_theme.is_null() || !self.motion_from.is_null()
    }

    /// Reads each value sent into its type in `extra`, as its own reader reads it from the wire.
    /// Out of line and only for a node that sent one: the reader and the conversion of every other
    /// node stay as they were. Reading a `Value` cannot fail: these readers take any value.
    #[cold]
    #[inline(never)]
    fn read_into(self, extra: &mut NodeExtra) {
        if !self.syntax_theme.is_null() {
            extra.syntax_theme =
                SyntaxTheme::deserialize(self.syntax_theme).unwrap_or(SyntaxTheme::NONE);
        }
        if !self.motion_from.is_null() {
            extra.motion_from = MotionFrom::deserialize(self.motion_from).ok().map(Box::new);
        }
        #[cfg(not(feature = "scene3d-props"))]
        if !self.scene3d.is_null() {
            extra.scene3d = Scene3dSent::deserialize(self.scene3d).unwrap_or(Scene3dSent::NONE);
        }
    }
}

impl From<NodeJson> for Node {
    fn from(json: NodeJson) -> Self {
        let kind = NodeKind::parse(&json.kind);
        let input_type = InputType::parse(&json.input_type);
        let scroll_orientation = ScrollOrientation::parse(&json.scroll_orientation);
        let unknown = |known: bool, name: String| (!known).then(|| name.into_boxed_str());
        let sent = SentJson {
            syntax_theme: json.syntax_theme,
            motion_from: json.motion_from,
            #[cfg(not(feature = "scene3d-props"))]
            scene3d: json.scene3d,
        };
        let mut extra = NodeExtra {
            source: json.source,
            language: json.language,
            path: json.path,
            show_line_numbers: json.show_line_numbers,
            syntax_theme: SyntaxTheme::NONE,
            word_diff: json.word_diff,
            collapsed_paths: json.collapsed_paths,
            max_lines: json.max_lines,
            old_text: json.old_text,
            new_text: json.new_text,
            highlight: json.highlight,
            runs: json.runs,
            src: json.src,
            image: json.image,
            fit: json.fit,
            paused: json.paused,
            report_load: json.report_load,
            frames: json.frames,
            svg: json.svg,
            canvas: json.canvas,
            value: json.value,
            placeholder: json.placeholder,
            max_length: json.max_length,
            seen_edits: json.seen_edits,
            text_hints: text_hints::TextHints {
                input_mode: json.input_mode,
                enter_key_hint: json.enter_key_hint,
                auto_capitalize: json.auto_capitalize,
                auto_correct: json.auto_correct,
                spell_check: json.spell_check,
                report_selection: json.report_selection,
                report_paste: json.report_paste,
            },
            scroll_speed: json.scroll_speed,
            virtual_list: json.virtual_list,
            control: json.control,
            labelled_by: json.labelled_by,
            roving_group: json.roving_group,
            window_action: json.window_action,
            motion_from: None,
            motion_wait: json.motion_wait,
            data_drop_target: json.data_drop_target,
            drop_effect: json.drop_effect,
            layout: json.layout,
            #[cfg(feature = "scene3d-props")]
            scene3d: json.scene3d,
            #[cfg(not(feature = "scene3d-props"))]
            scene3d: Scene3dSent::NONE,
            report_type_ahead: json.report_type_ahead,
            aria: json.aria,
            text_client: json.text_client,
            unknown: [
                unknown(kind != NodeKind::Unknown, json.kind),
                unknown(input_type != InputType::Unknown, json.input_type),
                unknown(
                    scroll_orientation != ScrollOrientation::Unknown,
                    json.scroll_orientation,
                ),
            ],
        };
        if sent.any() {
            sent.read_into(&mut extra);
        }
        Self {
            id: json.id,
            key: NodeKey::default(),
            kind,
            input_type,
            scroll_orientation,
            style: json.style,
            children: json.children,
            text: json.text,
            rich: None,
            extra: Extra((extra != NO_EXTRA).then(|| Box::new(extra))),
            native: json.native,
            disabled: json.disabled,
            submit_on_enter: json.submit_on_enter,
            read_only: json.read_only,
            follow_tail: json.follow_tail,
            modal: json.modal,
            portal: json.portal,
            dismiss_on_outside: json.dismiss_on_outside,
            close_intercept: json.close_intercept,
            focusable: json.focusable,
            drag_region: json.drag_region,
            draggable: json.draggable,
            drop_target: json.drop_target,
            file_drop_target: json.file_drop_target,
            report_size: json.report_size,
            long_press: json.long_press,
            pinch: json.pinch,
            report_pointer: json.report_pointer,
            pointer_handlers: json.pointer_handlers,
            keep_focus: json.keep_focus,
            focus_target: json.focus_target,
            report_keys: json.report_keys,
            inert: json.inert,
            disable_auto_dimming: json.disable_auto_dimming,
            report_focus_within: json.report_focus_within,
        }
    }
}

/// A node as JSON has it, borrowed: what `Node` writes, children and all, without a copy.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeJsonRef<'a> {
    id: &'a str,
    kind: &'a str,
    #[serde(serialize_with = "style_table::serialize_style")]
    style: &'a NodeStyle,
    children: &'a [Node],
    text: &'a str,
    source: &'a str,
    language: &'a str,
    path: &'a str,
    show_line_numbers: bool,
    syntax_theme: &'a SyntaxTheme,
    word_diff: bool,
    collapsed_paths: &'a [String],
    max_lines: Option<usize>,
    old_text: &'a Option<String>,
    new_text: &'a Option<String>,
    highlight: &'a Option<Box<TextHighlight>>,
    runs: &'a Option<TextRuns>,
    src: &'a str,
    image: &'a Option<Box<ImageSource>>,
    fit: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    report_load: bool,
    frames: bool,
    native: bool,
    svg: &'a str,
    canvas: &'a Option<Box<CanvasPayload>>,
    disabled: bool,
    value: &'a Option<String>,
    placeholder: &'a str,
    input_type: &'a str,
    submit_on_enter: bool,
    read_only: bool,
    max_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_mode: Option<text_hints::InputMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    enter_key_hint: Option<text_hints::EnterKeyHint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_capitalize: Option<text_hints::AutoCapitalize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_correct: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spell_check: Option<bool>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    report_selection: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    report_paste: bool,
    scroll_speed: f64,
    scroll_orientation: &'a str,
    follow_tail: bool,
    virtual_list: &'a Option<Box<VirtualListLayout>>,
    control: &'a Option<Box<Control>>,
    modal: bool,
    portal: bool,
    dismiss_on_outside: bool,
    labelled_by: &'a [String],
    close_intercept: bool,
    focusable: bool,
    roving_group: &'a str,
    drag_region: bool,
    draggable: bool,
    drop_target: bool,
    file_drop_target: bool,
    report_size: bool,
    long_press: bool,
    pinch: bool,
    report_pointer: bool,
    pointer_handlers: u8,
    window_action: &'a str,
    motion_from: &'a Option<Box<MotionFrom>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    motion_wait: &'a Option<Box<MotionWait>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    data_drop_target: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    drop_effect: Option<DropEffect>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    layout: bool,
    #[serde(skip_serializing_if = "no_scene3d")]
    scene3d: &'a Scene3dProps,
    keep_focus: bool,
    focus_target: bool,
    report_keys: bool,
    inert: bool,
    disable_auto_dimming: bool,
    report_focus_within: bool,
    report_type_ahead: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    aria: &'a Option<Box<Aria>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_client: &'a Option<Box<text_client::TextClient>>,
}

impl<'a> From<&'a Node> for NodeJsonRef<'a> {
    fn from(node: &'a Node) -> Self {
        let extra = node.extra();
        Self {
            id: &node.id,
            kind: node.kind_name(),
            style: &node.style,
            children: &node.children,
            text: &node.text,
            source: &extra.source,
            language: &extra.language,
            path: &extra.path,
            show_line_numbers: extra.show_line_numbers,
            syntax_theme: &extra.syntax_theme,
            word_diff: extra.word_diff,
            collapsed_paths: &extra.collapsed_paths,
            max_lines: extra.max_lines,
            old_text: &extra.old_text,
            new_text: &extra.new_text,
            highlight: &extra.highlight,
            runs: &extra.runs,
            src: &extra.src,
            image: &extra.image,
            fit: &extra.fit,
            paused: extra.paused,
            report_load: extra.report_load,
            frames: extra.frames,
            native: node.native,
            svg: &extra.svg,
            canvas: &extra.canvas,
            disabled: node.disabled,
            value: &extra.value,
            placeholder: &extra.placeholder,
            input_type: node.input_type_name(),
            submit_on_enter: node.submit_on_enter,
            read_only: node.read_only,
            max_length: extra.max_length,
            input_mode: extra.text_hints.input_mode,
            enter_key_hint: extra.text_hints.enter_key_hint,
            auto_capitalize: extra.text_hints.auto_capitalize,
            auto_correct: extra.text_hints.auto_correct,
            spell_check: extra.text_hints.spell_check,
            report_selection: extra.text_hints.report_selection,
            report_paste: extra.text_hints.report_paste,
            scroll_speed: extra.scroll_speed,
            scroll_orientation: node.scroll_orientation_name(),
            follow_tail: node.follow_tail,
            virtual_list: &extra.virtual_list,
            control: &extra.control,
            modal: node.modal,
            portal: node.portal,
            dismiss_on_outside: node.dismiss_on_outside,
            labelled_by: &extra.labelled_by,
            close_intercept: node.close_intercept,
            focusable: node.focusable,
            roving_group: &extra.roving_group,
            drag_region: node.drag_region,
            draggable: node.draggable,
            drop_target: node.drop_target,
            file_drop_target: node.file_drop_target,
            report_size: node.report_size,
            long_press: node.long_press,
            pinch: node.pinch,
            report_pointer: node.report_pointer,
            pointer_handlers: node.pointer_handlers,
            window_action: &extra.window_action,
            motion_from: &extra.motion_from,
            motion_wait: &extra.motion_wait,
            data_drop_target: extra.data_drop_target,
            drop_effect: extra.drop_effect,
            layout: extra.layout,
            scene3d: &extra.scene3d,
            keep_focus: node.keep_focus,
            focus_target: node.focus_target,
            report_keys: node.report_keys,
            inert: node.inert,
            disable_auto_dimming: node.disable_auto_dimming,
            report_focus_within: node.report_focus_within,
            report_type_ahead: extra.report_type_ahead,
            aria: &extra.aria,
            text_client: &extra.text_client,
        }
    }
}

impl Node {
    pub fn number(&self, key: StyleKey, fallback: f32) -> f32 {
        self.style
            .get(key)
            .and_then(StyleValue::as_f64)
            .map(|n| n as f32)
            .filter(|n| n.is_finite())
            .unwrap_or(fallback)
    }
    /// A keyword or free string key's text (`display`, `fontFamily`); `fallback` for anything
    /// else. Not for a colour or length key, whose strings the readers type.
    pub fn string<'a>(&'a self, key: StyleKey, fallback: &'a str) -> &'a str {
        debug_assert!(keyword_key(key), "{} holds typed strings", key.name());
        self.style.at(key).as_str().unwrap_or(fallback)
    }
    /// CSS `direction: rtl` (`textDirection`). The front ends write an inherited value into
    /// every descendant, so the node's own style says.
    #[inline]
    pub fn rtl(&self) -> bool {
        self.style.at(StyleKey::TextDirection).is_str("rtl")
    }
    /// A string style key that is absent by default. `None` means "do not paint
    /// this layer at all", which is how a row opts out of a background wash.
    pub fn optional_string(&self, key: StyleKey) -> Option<&str> {
        debug_assert!(keyword_key(key), "{} holds typed strings", key.name());
        self.style
            .at(key)
            .as_str()
            .filter(|value| !value.is_empty())
    }
    pub fn is_text(&self) -> bool {
        use NodeKind::*;
        matches!(
            self.kind,
            Text | Markdown | Code | Button | Input | Textarea
        )
    }
    /// A control (a button, field, pressable, slider or splitter), whatever its state: what it
    /// holds is part of it, not controls of their own.
    pub fn is_control(&self) -> bool {
        use NodeKind::*;
        matches!(
            self.kind,
            Button | Input | Textarea | Pressable | Slider | Splitter
        )
    }
    pub fn interactive(&self) -> bool {
        !self.disabled && !self.inert && self.is_control()
    }
    /// Whether the node itself can hold keyboard focus (ancestors and modals aside).
    pub fn takes_focus(&self) -> bool {
        !self.disabled
            && !self.inert
            && (self.focus_target || (self.focusable && self.interactive()))
    }
    /// Gives the fields of this subtree that `by_id` names its `seen_edits`: a full update sends
    /// them beside its tree (`seenEditsById`), so that no copy of the tree is made to carry them.
    /// The walk ends at the last field named.
    pub(crate) fn set_seen_edits(&mut self, by_id: &HashMap<String, u32>) {
        fn set(node: &mut Node, by_id: &HashMap<String, u32>, left: &mut usize) {
            if matches!(node.kind, NodeKind::Input | NodeKind::Textarea)
                && let Some(&edits) = by_id.get(&node.id)
            {
                node.extra_mut().seen_edits = Some(edits);
                *left -= 1;
            }
            for child in &mut node.children {
                if *left == 0 {
                    return;
                }
                set(child, by_id, left);
            }
        }
        let mut left = by_id.len();
        set(self, by_id, &mut left);
    }
    pub fn text_value(&self) -> &str {
        if matches!(self.kind, NodeKind::Input | NodeKind::Textarea) {
            let extra = self.extra();
            extra
                .value
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&extra.placeholder)
        } else {
            &self.text
        }
    }
    pub fn display_text(&self) -> String {
        if self.kind == NodeKind::Input && self.input_type == InputType::Password {
            let value = self.extra().value.as_deref().unwrap_or("");
            if value.is_empty() {
                self.extra().placeholder.clone()
            } else {
                "•".repeat(value.graphemes(true).count())
            }
        } else {
            self.text_value().to_string()
        }
    }
    pub fn insets(&self, key: StyleKey) -> [f32; 4] {
        insets(self.style.at(key))
    }
}

/// Tests: sets the key named `key` to what its JSON `value` reads as.
#[cfg(test)]
pub(crate) fn set_style_json(style: &mut NodeStyle, key: &str, value: Value) {
    let key = StyleKey::from_name(key).expect("a style key");
    style.set_typed(key, value_from_json(key, &value));
}

/// Whether every string `key` holds reads as `View::as_str` (a keyword, a free string, `auto`),
/// none typed as a colour, a length or math.
pub(crate) fn keyword_key(key: StyleKey) -> bool {
    use schema::StyleValueKind::*;
    match key.kind() {
        Enum | String | Bool | Number | Object | Array | State | Style => true,
        Mixed => !matches!(key, StyleKey::LineHeight),
        _ => false,
    }
}

/// An `Insets` value (top, right, bottom, left): a number for every side, or `{ top, right, bottom, left }`.
pub(crate) fn insets(value: View<'_>) -> [f32; 4] {
    if let Some(n) = value.as_f64() {
        return [n as f32; 4];
    }
    if let Some(StyleValue::Sides(sides)) = value.value() {
        return [&sides.top, &sides.right, &sides.bottom, &sides.left]
            .map(|side| side.as_ref().and_then(StyleValue::as_f64).unwrap_or(0.0) as f32);
    }
    ["top", "right", "bottom", "left"].map(|side| value.get(side).as_f64().unwrap_or(0.0) as f32)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowPositionPreset {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum WindowPosition {
    Preset(WindowPositionPreset),
    /// Logical px, or physical screen px with `physical` (a remembered position:
    /// logical coordinates depend on the DPI of the monitor the window ends up on).
    Coordinates {
        x: f64,
        y: f64,
        #[serde(default)]
        physical: bool,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowOptions {
    pub title: String,
    pub width: f64,
    pub height: f64,
    pub min_width: f64,
    pub min_height: f64,
    pub background: String,
    #[serde(default = "default_true")]
    pub decorations: bool,
    #[serde(default = "default_true")]
    pub resizable: bool,
    pub position: Option<WindowPosition>,
    #[serde(default)]
    pub debug: bool,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub level: WindowLevel,
    /// Windows: no taskbar button and no Alt+Tab entry (a tool window).
    #[serde(default)]
    pub skip_taskbar: bool,
    /// How showing and clicking the window activate it (see `runtime::activation`).
    #[serde(default)]
    pub activation: WindowActivation,
    /// Windows: live on the desktop icon grid (see `desktop_widget`).
    pub desktop_widget: Option<DesktopWidget>,
    /// What shows through where the window's frame is translucent.
    #[serde(default)]
    pub backdrop: WindowBackdrop,
    /// Windows: the tint (`#rrggbbaa`) of the accent material Tarve sets itself
    /// (`blur`, and `acrylic` kept while inactive).
    #[serde(default)]
    pub backdrop_tint: Option<String>,
    /// Windows: `acrylic` stays translucent while the window is inactive (the accent
    /// acrylic), as a bar that never activates needs.
    #[serde(default)]
    pub backdrop_keep_inactive: bool,
    /// Opens maximized (a restored window state); `width`/`height`/`position` are then
    /// its restored bounds.
    #[serde(default)]
    pub maximized: bool,
    /// Report the window's restored bounds and maximized state as `windowState` events.
    #[serde(default)]
    pub report_window_state: bool,
    /// Frameless windows: the system's rounded corners and border, or none.
    #[serde(default)]
    pub chrome: WindowChrome,
    /// Whole-window opacity, 0–1.
    #[serde(default)]
    pub opacity: Option<f64>,
    /// The app theme's scheme, which `prefers-color-scheme` in SVGs reads.
    #[serde(default)]
    pub color_scheme: ColorScheme,
    /// The largest client size the user can resize the window to (logical px); absent: none.
    #[serde(default)]
    pub max_width: Option<f64>,
    #[serde(default)]
    pub max_height: Option<f64>,
    /// Client width over height, kept while the user resizes the window (Windows, X11).
    #[serde(default)]
    pub aspect_ratio: Option<f64>,
    /// Pointer input goes through the window to whatever is below it.
    #[serde(default)]
    pub click_through: bool,
    /// Screen capture and recording leave the window out (Windows).
    #[serde(default)]
    pub content_protection: bool,
    /// Shown on every workspace (X11) or virtual desktop (Windows).
    #[serde(default)]
    pub all_workspaces: bool,
    /// Content zoom: layout and text are scaled by it on top of the display scale.
    #[serde(default)]
    pub zoom: Option<f64>,
    /// Ctrl+= / Ctrl++, Ctrl+- and Ctrl+0 zoom in, out and back to 1.
    #[serde(default)]
    pub zoom_shortcuts: bool,
    /// The window that owns this one (`"main"` or an `openWindow` id): it stays above it,
    /// minimizes with it and closes with it.
    #[serde(default)]
    pub owner: Option<String>,
    /// With `owner`: no input reaches the owner until this window closes.
    #[serde(default)]
    pub modal: bool,
    /// An OS popup: placed at its anchor on screen and closed when it loses the focus.
    #[serde(default)]
    pub popup: Option<WindowPopup>,
}

/// Where a popup window opens: next to the app's tray icon, or a screen point or rectangle.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct WindowPopup {
    pub anchor: PopupAnchor,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum PopupAnchor {
    Named(PopupAnchorName),
    /// Logical px of the primary monitor, or physical screen px with `physical`.
    Rect {
        x: f64,
        y: f64,
        #[serde(default)]
        width: f64,
        #[serde(default)]
        height: f64,
        #[serde(default)]
        physical: bool,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PopupAnchorName {
    Tray,
}

/// Light or dark, as CSS `prefers-color-scheme`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

impl ColorScheme {
    pub fn dark(self) -> bool {
        self == Self::Dark
    }
}

/// What a frameless window keeps of the system frame (Windows 11 corners and border).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WindowChrome {
    #[default]
    System,
    /// The system border with the small (4 px) corner radius of menus and flyouts.
    RoundSmall,
    None,
}

/// How a window takes the foreground.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WindowActivation {
    /// Activated when shown and when clicked.
    #[default]
    Normal,
    /// Never activated (Windows `WS_EX_NOACTIVATE`): the app in use keeps the keyboard.
    Never,
    /// Like `Never`, but activatable (and activated by the click that did it) while an
    /// editable Input or TextArea has focus.
    WhileEditing,
}

/// The screen edge an AppBar docks to.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AppBarEdge {
    Top,
    Bottom,
    Left,
    Right,
}

/// What a window shows behind its translucent pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WindowBackdrop {
    /// Opaque: the window background covers everything.
    #[default]
    None,
    /// Per-pixel alpha over the desktop and the windows behind.
    Transparent,
    /// What is behind, blurred by the system compositor.
    Blur,
    /// Windows 11 Mica (the wallpaper, tinted); blur elsewhere.
    Mica,
    /// Windows 11 Acrylic; blur elsewhere.
    Acrylic,
}

impl WindowBackdrop {
    pub fn transparent(self) -> bool {
        self != Self::None
    }
    pub fn blurred(self) -> bool {
        matches!(self, Self::Blur | Self::Mica | Self::Acrylic)
    }
}

/// Size of a desktop widget in desktop icon cells.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub struct DesktopWidget {
    pub columns: u32,
    pub rows: u32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WindowLevel {
    #[default]
    Normal,
    AlwaysOnTop,
    AlwaysOnBottom,
}
#[derive(Clone, Debug, Deserialize)]
// `styles` installs the style table as the document is read: no marker for `non_exhaustive`.
#[allow(clippy::manual_non_exhaustive)]
pub struct Document {
    pub version: u32,
    /// Styles nodes share, written once: a node's `style` may be an index into it. JSON
    /// writes it before `root` (a list's rows repeat a few styles thousands of times).
    #[serde(default, rename = "styles", deserialize_with = "install_style_table")]
    #[allow(dead_code)]
    styles: (),
    #[serde(default)]
    pub renderer: RendererPreference,
    /// App fonts (CSS `@font-face`): font files (base64 or byte handles), usable by family name.
    #[serde(default)]
    pub fonts: Vec<Payload>,
    /// D3D11 multisampling: 0 (default) draws edges with a coverage fringe
    /// instead of MSAA; 2, 4 or 8 use that many samples where supported.
    #[serde(default)]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub msaa: Option<u32>,
    /// D3D11 text: "grayscale" (default, the same pixels as every renderer) or
    /// "cleartype" (DirectWrite subpixel glyphs on opaque windows).
    #[serde(default, rename = "textRendering")]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub text_rendering: Option<String>,
    /// Idle milliseconds after the last frame before the working set is
    /// trimmed (Windows, `EmptyWorkingSet`); unset or negative: never.
    #[serde(default, rename = "memoryTrimDelay")]
    pub memory_trim_delay: Option<f64>,
    /// `lowPower`: a minimized window gives its renderer back too.
    #[serde(default, rename = "lowPower")]
    pub low_power: bool,
    /// `keepRunning`: closing the main window hides it (Wayland: destroys it) and the app
    /// keeps running until `quit`; `lastWindowClosed` tells when no window is left open.
    #[serde(default, rename = "keepRunning")]
    pub keep_running: bool,
    /// Windows AppUserModelID identity for media controls and notifications.
    #[serde(default, rename = "appIdentity")]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub app_identity: Option<AppIdentity>,
    /// The app's command (TS `launchCommand`, Windows): an app without `appIdentity` takes its
    /// AppUserModelID from it (crate::smtc::default_app_id).
    #[serde(default)]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub launch: Vec<String>,
    /// How the app names itself in the User-Agent of the runtime's remote image and media requests (`AppOptions.userAgent`):
    /// `crate::net::set_user_agent`.
    #[serde(default, rename = "userAgent")]
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub user_agent: Option<String>,
    /// Window and taskbar icon: PNG, ICO, JPEG or WebP bytes (base64 or a byte handle), pixels,
    /// or the executable's own icon.
    #[serde(default, rename = "windowIcon")]
    pub window_icon: Option<IconImage>,
    /// The host takes the bytes of events (a pasted image, secureStore data) by handle
    /// (`tarve_bytes_take`) instead of as base64.
    #[serde(default, rename = "byteHandles")]
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub byte_handles: bool,
    /// Report every key press and release as a DOM-style `keyboard` event
    /// (`key`, `code`, modifiers), before Tarve's own key handling.
    #[serde(default, rename = "keyboardEvents")]
    pub keyboard_events: bool,
    /// Report every mouse button press/release and wheel turn as a DOM-style
    /// `pointer` event on the deepest node under the pointer.
    #[serde(default, rename = "pointerEvents")]
    pub pointer_events: bool,
    /// The host reads the frequent events as binary records (`crate::event`), not JSON.
    #[serde(default, rename = "binaryEvents")]
    pub binary_events: bool,
    pub window: WindowOptions,
    #[serde(deserialize_with = "root_then_clear")]
    pub root: Node,
}

impl Document {
    /// A document of this protocol `VERSION` showing `root` in a window made as `window` says,
    /// every other option at the default its JSON gets when absent.
    #[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
    pub fn new(window: WindowOptions, root: Node) -> Self {
        Self {
            version: VERSION,
            styles: (),
            renderer: RendererPreference::default(),
            fonts: Vec::new(),
            msaa: None,
            text_rendering: None,
            memory_trim_delay: None,
            low_power: false,
            keep_running: false,
            app_identity: None,
            launch: Vec::new(),
            user_agent: None,
            window_icon: None,
            byte_handles: false,
            keyboard_events: false,
            pointer_events: false,
            binary_events: false,
            window,
            root,
        }
    }
}

/// The window the TypeScript and Go hosts open for a `Window` that names nothing else: "Tarve",
/// 1120×820 logical px (780×580 at least), centred, decorated, resizable and shown; white, where
/// they take the theme's background.
impl Default for WindowOptions {
    fn default() -> Self {
        Self {
            title: "Tarve".into(),
            width: 1120.0,
            height: 820.0,
            min_width: 780.0,
            min_height: 580.0,
            background: "#ffffff".into(),
            decorations: true,
            resizable: true,
            position: Some(WindowPosition::Preset(WindowPositionPreset::Center)),
            debug: false,
            visible: true,
            level: WindowLevel::default(),
            skip_taskbar: false,
            activation: WindowActivation::default(),
            desktop_widget: None,
            backdrop: WindowBackdrop::default(),
            backdrop_tint: None,
            backdrop_keep_inactive: false,
            maximized: false,
            report_window_state: false,
            chrome: WindowChrome::default(),
            opacity: None,
            color_scheme: ColorScheme::default(),
            max_width: None,
            max_height: None,
            aspect_ratio: None,
            click_through: false,
            content_protection: false,
            all_workspaces: false,
            zoom: None,
            zoom_shortcuts: false,
            owner: None,
            modal: false,
            popup: None,
        }
    }
}

/// `{"type": "create" | "patch" | "children" | "remove", fields}` (read by `decode`).
#[derive(Clone, Debug)]
pub enum TreeMutation {
    Create { node: Box<Node> },
    Patch { node: Box<Node> },
    Children { id: String, children: Vec<String> },
    Remove { id: String },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayOptions {
    #[serde(default)]
    pub icon_data: Option<IconImage>,
    #[serde(default)]
    pub tooltip: Option<String>,
    #[serde(default)]
    pub menu: Vec<TrayMenuItem>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct AppIdentity {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
}

// Media controls exist on Windows only; elsewhere the session is parsed and ignored.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub struct SystemMediaSession {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub artwork: Option<String>,
    pub playing: bool,
    pub duration: Option<f64>,
    pub position: Option<f64>,
    #[serde(default)]
    pub can_seek: bool,
    #[serde(default)]
    pub can_next: bool,
    #[serde(default)]
    pub can_previous: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayMenuItem {
    /// Shown right-aligned in a menu (`Ctrl+S`); the app handles the key itself.
    #[serde(default)]
    #[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
    pub accelerator: Option<String>,
    /// A radio item of this group: consecutive items of one group, `checked` the chosen one.
    #[serde(default)]
    #[cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
    pub radio: Option<String>,
    /// An edit action run on the focused text field (`undo`, `redo`, `cut`, `copy`, `paste`,
    /// `delete`, `selectAll`), or `edit`: an Edit submenu of them all (`crate::menu::expand`).
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub separator: bool,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub items: Vec<TrayMenuItem>,
}

/// New values for an existing node: style keys merged into its style, and its text.
#[derive(Debug, Deserialize)]
#[serde(from = "NodeSetJson")]
pub struct NodeSet {
    /// Shared with the wire's handle table (`wire::NodeHandles`) that names the node.
    pub id: Arc<str>,
    pub style: Option<StyleSet>,
    pub text: Option<String>,
}

#[derive(Deserialize)]
struct NodeSetJson {
    id: String,
    #[serde(default)]
    style: Option<StyleSet>,
    #[serde(default)]
    text: Option<String>,
}

impl From<NodeSetJson> for NodeSet {
    fn from(set: NodeSetJson) -> Self {
        Self {
            id: set.id.into(),
            style: set.style,
            text: set.text,
        }
    }
}

/// A style key of a node set and its value (`StyleValue::Null` clears the key).
pub type StyleSetEntry = (StyleKey, StyleValue);

/// The style keys a node set gives, with their values, in order. The first two stay inline: the
/// common set (a colour, a box's `left` and `top`) allocates nothing beyond its values.
pub struct StyleSet {
    inline: [StyleSetEntry; 2],
    len: usize,
    more: Vec<StyleSetEntry>,
}

impl Default for StyleSet {
    fn default() -> Self {
        // The inline slots past `len` are never read.
        const SLOT: StyleSetEntry = (StyleKey::Glass, StyleValue::Null);
        Self {
            inline: [SLOT; 2],
            len: 0,
            more: Vec::new(),
        }
    }
}

impl StyleSet {
    /// A key given again takes the later value, as in a JSON object.
    pub fn insert(&mut self, key: StyleKey, value: StyleValue) {
        if let Some(slot) = self.inline[..self.len]
            .iter_mut()
            .chain(&mut self.more)
            .find(|(own, _)| *own == key)
        {
            slot.1 = value;
        } else if let Some(slot) = self.inline.get_mut(self.len) {
            *slot = (key, value);
            self.len += 1;
        } else {
            self.more.push((key, value));
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (StyleKey, &StyleValue)> {
        self.inline[..self.len]
            .iter()
            .chain(&self.more)
            .map(|(key, value)| (*key, value))
    }

    pub fn keys(&self) -> impl Iterator<Item = StyleKey> + '_ {
        self.iter().map(|(key, _)| key)
    }

    pub fn contains_key(&self, key: StyleKey) -> bool {
        self.keys().any(|own| own == key)
    }
}

impl IntoIterator for StyleSet {
    type Item = StyleSetEntry;
    type IntoIter = std::iter::Chain<
        std::iter::Take<std::array::IntoIter<StyleSetEntry, 2>>,
        std::vec::IntoIter<StyleSetEntry>,
    >;
    fn into_iter(self) -> Self::IntoIter {
        self.inline.into_iter().take(self.len).chain(self.more)
    }
}

impl FromIterator<StyleSetEntry> for StyleSet {
    fn from_iter<I: IntoIterator<Item = StyleSetEntry>>(entries: I) -> Self {
        let mut set = Self::default();
        for (key, value) in entries {
            set.insert(key, value);
        }
        set
    }
}

/// A Rust app's style as the keys a node set gives: each of its values, held as it is.
impl From<&NodeStyle> for StyleSet {
    fn from(style: &NodeStyle) -> Self {
        style
            .iter()
            .map(|(key, value)| (key, value.clone()))
            .collect()
    }
}

/// As the JSON map it stands for prints (keys sorted), so a set reads the same from JSON and
/// from the wire.
impl std::fmt::Debug for StyleSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut entries: Vec<_> = self
            .iter()
            .map(|(key, value)| (key.name(), value))
            .collect();
        entries.sort_by_key(|&(name, _)| name);
        f.debug_map().entries(entries).finish()
    }
}

/// What a drop does, as the system's drag and drop names it (a data drop target's `dropEffect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DropEffect {
    None,
    Copy,
    Move,
    Link,
}

/// What a drag between apps carries: text, URLs, file paths and an image.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DragData {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub image: Option<SystemImage>,
}

/// `scrollTo`'s sideways offset, CSS `scrollLeft`: from the start edge, so `0` down to
/// `-max` in a right-to-left area, or `"end"`: the far end in the area's direction.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ScrollX {
    Offset(f64),
    Edge(ScrollEdge),
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ScrollEdge {
    End,
}

/// `navigateFocus`: a direction goes to an open menu or Select as its arrow key, moves a focused
/// control only along its axis and up to its end, a group's focus to its nearest member that way,
/// opens or closes a tree item, never reaches `onKeyDown`, and otherwise moves focus to the
/// nearest node that takes it that way on screen, scrolling the area around it while it shows
/// none and resting on a scroll area that shows no control (`Tree::navigate_focus`); `Next`/`Previous` are Tab and Shift+Tab, `Activate` Enter and
/// `Cancel` Escape.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FocusNavigation {
    Up,
    Down,
    Left,
    Right,
    Next,
    Previous,
    Activate,
    Cancel,
}

/// What reads a `PackedSets` frame (`wire::decode_sets`). The bridge names it, so a host that
/// never sends wire frames (a Rust app) leaves the wire reader out of its binary.
pub type SetsReader = fn(&[u8], &mut wire::NodeHandles) -> Result<Command, String>;

/// `{"type": <variant>, fields}`. The derive (`remote = "Self"`: an inherent `deserialize`) reads
/// the variant `Command::from_json` names straight from the text (`decode`).
#[derive(Debug, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub enum Command {
    /// A command for another window of the app (`openWindow`'s id).
    ToWindow {
        window: String,
        #[serde(deserialize_with = "decode::nested_command")]
        command: Box<Command>,
    },
    /// Opens another window of the app, with its own document.
    OpenWindow {
        window: String,
        document: Box<Document>,
    },
    Patch {
        nodes: Vec<Node>,
    },
    /// Signal updates: new values for a few fields of existing nodes (`Tree::set_nodes`).
    SetNodes {
        nodes: Vec<NodeSet>,
    },
    /// A `setNodes` wire frame as the bridge received it, read on the window's thread
    /// (`wire::decode_command`): the sets are made and dropped by the thread that applies them,
    /// so none of the allocator's pages is shared between the app's thread and the window's
    /// (frees from another thread left a frame's worth of pages committed each time).
    #[serde(skip)]
    PackedSets {
        frame: Vec<u8>,
        read: SetsReader,
    },
    /// An event another thread raised for a Rust app's handler, which hears every event on the
    /// windows' thread (`bridge::Handler`).
    #[doc(hidden)]
    #[serde(skip)]
    Deliver(Box<crate::event::HostEvent>),
    Mutate {
        mutations: Vec<TreeMutation>,
    },
    Update {
        root: Box<Node>,
    },
    Close,
    /// Ends the app and every window, also under `keepRunning`.
    Quit,
    /// Follows the OS session's end (`watch`) or stops: `sessionEnd` events, held until
    /// `sessionEndReady` (`crate::session_end`).
    SessionEnd {
        watch: bool,
    },
    /// The app saved after a `sessionEnd` event: the session may end, and the app quits.
    SessionEndReady,
    /// Starts this program again with the same arguments, from `cwd` (the directory it was
    /// started in), on its own (`crate::relaunch`).
    Relaunch {
        cwd: std::path::PathBuf,
    },
    CancelCloseRequest,
    /// The app collected its JS garbage after a `background` event: free
    /// allocator pages go back to the OS now that the engine let go of them.
    ReleaseMemory,
    Window {
        action: String,
        /// `show` only: `false` shows the window without taking the foreground.
        #[serde(default = "default_true")]
        activate: bool,
    },
    WindowLevel {
        level: WindowLevel,
    },
    WindowTitle {
        title: String,
    },
    /// Moves and/or resizes the window (logical px, or physical screen px with `physical`).
    WindowBounds {
        x: Option<f64>,
        y: Option<f64>,
        width: Option<f64>,
        height: Option<f64>,
        #[serde(default)]
        physical: bool,
    },
    WindowOpacity {
        opacity: f64,
    },
    /// The app theme turned light or dark (`WindowOptions::color_scheme`).
    #[serde(rename_all = "camelCase")]
    WindowColorScheme {
        color_scheme: ColorScheme,
    },
    /// Another see-through backdrop for the open window (`transparent`, `blur`, `mica`,
    /// `acrylic`); an opaque window cannot become see-through, nor the reverse.
    WindowBackdrop {
        backdrop: WindowBackdrop,
        #[serde(default)]
        tint: Option<String>,
        #[serde(default, rename = "keepInactive")]
        keep_inactive: bool,
    },
    /// The client area's largest size and kept aspect ratio; each absent: none.
    #[serde(rename_all = "camelCase")]
    WindowLimits {
        #[serde(default)]
        max_width: Option<f64>,
        #[serde(default)]
        max_height: Option<f64>,
        #[serde(default)]
        aspect_ratio: Option<f64>,
    },
    /// Pointer pass-through, capture protection, every workspace and the zoom keys, all of
    /// them at once.
    #[serde(rename_all = "camelCase")]
    WindowFeatures {
        #[serde(default)]
        click_through: bool,
        #[serde(default)]
        content_protection: bool,
        #[serde(default)]
        all_workspaces: bool,
        #[serde(default)]
        zoom_shortcuts: bool,
    },
    /// The content zoom (`WindowOptions::zoom`).
    WindowZoom {
        zoom: f64,
    },
    /// The window's own icon (PNG, ICO, JPEG or WebP bytes, or pixels); `None` takes it off.
    WindowIcon {
        icon: Option<IconImage>,
    },
    /// `windowChange` events (minimize, restore, maximize, unmaximize, show, hide, move)
    /// while `enabled`.
    WindowEvents {
        enabled: bool,
    },
    /// The window manager changed the window's state where winit reports nothing
    /// (an X11 window minimized or restored).
    #[serde(skip)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    WindowStateChanged,
    /// Windows: dock the window as an AppBar on `edge` (`None` releases it).
    AppBar {
        edge: Option<AppBarEdge>,
        size: Option<f64>,
        /// Logical px the window reaches past the reserved strip, into the screen.
        overlap: Option<f64>,
    },
    /// Windows: `appBarChange` events (the shell's AppBar notifications) while `enabled`; a
    /// window that is no docked AppBar registers as one that reserves no space meanwhile.
    AppBarEvents {
        enabled: bool,
    },
    /// Windows: the taskbar's auto-hide and always-on-top state, set first where given
    /// (`None` keeps it); answered by `taskbarState`.
    #[serde(rename_all = "camelCase")]
    TaskbarState {
        request_id: String,
        #[serde(default)]
        auto_hide: Option<bool>,
        #[serde(default)]
        always_on_top: Option<bool>,
    },
    /// The monitors and the pointer position, answered by a `screens` event.
    Screens {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    /// Shows, updates or (`None`) removes the tray icon `id` (default `tray`); icons of other
    /// ids stay.
    Tray {
        #[serde(default)]
        id: Option<String>,
        tray: Option<TrayOptions>,
    },
    /// Where tray icon `id` is on the screen, answered by `trayRect`.
    TrayRect {
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(default)]
        id: Option<String>,
    },
    /// The window's native menu bar (Windows); `None` removes it.
    MenuBar {
        menu: Option<Vec<TrayMenuItem>>,
    },
    /// A context menu at `x`, `y` (logical window px; absent: at the pointer), answered by
    /// `popupMenu` once it closes with the id of the item chosen, or none.
    PopupMenu {
        #[serde(rename = "requestId")]
        request_id: String,
        menu: Vec<TrayMenuItem>,
        #[serde(default)]
        x: Option<f64>,
        #[serde(default)]
        y: Option<f64>,
    },
    /// Runs an edit action (`undo`, `redo`, `cut`, `copy`, `paste`, `delete`, `selectAll`) on
    /// the focused text field as its shortcut does; while no field has focus, on the field
    /// focus last left, with the selection it had (the menu or button that ran it took it).
    EditAction {
        action: String,
    },
    /// The app's first hotkey for `shortcut` (`registered`), or its last one gone, and again as
    /// `whileModal` changes: a key press that runs one does nothing else. `whileModal`: one of
    /// them also runs while a modal is open (then Escape no longer closes it).
    Hotkey {
        shortcut: String,
        registered: bool,
        #[serde(default, rename = "whileModal")]
        while_modal: bool,
        /// They all open the menu bar (F10, the drawn bar's Alt access keys): while a text client
        /// takes raw keys, the key is its.
        #[serde(default, rename = "menuKey")]
        menu_key: bool,
    },
    SystemMedia {
        session: Option<SystemMediaSession>,
    },
    #[serde(skip)]
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    SystemMediaEvent {
        action: String,
        time: Option<f64>,
    },
    Notify(notifications::Notify),
    /// The taskbar button's progress (crate::taskbar): `value` 0–1.
    TaskbarProgress {
        state: taskbar::ProgressState,
        #[serde(default)]
        value: Option<f64>,
    },
    /// A count on the taskbar button; `None` or 0 removes it.
    TaskbarBadge {
        #[serde(default)]
        count: Option<u32>,
        #[serde(default)]
        description: Option<String>,
    },
    /// Asks for the user's attention until the window is focused; `None` stops asking.
    RequestAttention {
        #[serde(default)]
        kind: Option<taskbar::AttentionKind>,
    },
    MessageBox(taskbar::MessageBox),
    /// The app's jump list (crate::jump_list); answered by `jumpList`.
    JumpList(jump_list::JumpList),
    /// The window's thumbnail toolbar (crate::thumb_bar); clicks raise `thumbnailButton`.
    ThumbnailButtons {
        buttons: Vec<jump_list::ThumbnailButton>,
    },
    Media {
        id: String,
        action: String,
        src: Option<String>,
        time: Option<f64>,
        volume: Option<f64>,
        muted: Option<bool>,
        #[serde(rename = "loop")]
        looped: Option<bool>,
        /// `"video"` on a load: the platform video decoder plays it (picture and sound).
        #[serde(default)]
        kind: Option<String>,
        /// `playbackRate` with the `rate` action.
        #[serde(default)]
        rate: Option<f64>,
        /// The `audioTracks` id to play with the `audioTrack` action; the `textTracks` id
        /// to show with `textTrack` (absent: none).
        #[serde(default)]
        track: Option<u32>,
    },
    /// A `<video>` engine has news (an event, a picture): poll the videos.
    #[serde(skip)]
    VideoWake,
    /// The activity's UI thread handed over insets, keyboard text or edits
    /// (`crate::android::wake_loop`): the turn's `about_to_wait` takes them.
    #[cfg(target_os = "android")]
    #[serde(skip)]
    AndroidWake,
    /// `<surface>`: `attach` shows the swap chain at `swapChain` (an `IDXGISwapChain*` of this
    /// process, in decimal or 0x hex) in the element, as `ISwapChainPanelNative::SetSwapChain`;
    /// `detach` stops showing it.
    Surface {
        id: String,
        action: String,
        #[serde(default, rename = "swapChain")]
        swap_chain: Option<String>,
    },
    /// A producer handed a `<surface>` a new swap chain: show it.
    #[serde(skip)]
    SurfaceWake,
    /// A producer asked for a `<surface>` `frame` event (`tarve_surface_request_frame`): wait
    /// until it is due.
    #[serde(skip)]
    SurfaceFrameRequest,
    /// `app.canvas(id)`: a list the `<canvas>` `id` draws on its bitmap (`Tree::set_canvas`).
    Canvas {
        id: String,
        canvas: Box<CanvasPayload>,
    },
    /// A Rust app's `app.canvas(id)`: what the `<canvas>` `id` draws on its bitmap, as values
    /// (`Tree::set_canvas_drawing`).
    #[serde(skip)]
    #[cfg(feature = "rust-host")]
    CanvasDraw {
        id: String,
        drawing: Box<crate::canvas::typed::CanvasDrawing>,
    },
    /// A Rust app's snapshot of the `<canvas>` `id` into the image it reserved
    /// (`host::canvas_reserve_image`), after what it drew so far: answered by `canvasPixels`
    /// without pixels (an error when there is no such canvas).
    #[serde(skip)]
    #[cfg(feature = "rust-host")]
    CanvasSnapshot {
        request_id: String,
        id: String,
        image: u32,
    },
    /// A Rust app lets an image go, after the drawings it sent that name it.
    #[serde(skip)]
    #[cfg(feature = "rust-host")]
    CanvasRelease {
        image: u32,
    },
    /// `getImageData`: the `<canvas>` `id`'s pixels in a rect, answered synchronously
    /// (`canvasPixels`).
    CanvasRead {
        #[serde(rename = "requestId")]
        request_id: String,
        id: String,
        x: i64,
        y: i64,
        width: u32,
        height: u32,
    },
    /// Image workers finished decodes waiting to be taken.
    #[serde(skip)]
    ImagesReady,
    /// The Markdown and code worker finished parses waiting to be taken.
    #[serde(skip)]
    RichReady,
    /// The PRIMARY selection's text for a middle press on field `id` (Linux).
    #[cfg(target_os = "linux")]
    #[serde(skip)]
    PrimaryText {
        id: String,
        text: String,
    },
    /// The GPU device the first frames were drawn without exists: windows switch to it.
    #[cfg(windows)]
    #[serde(skip)]
    GpuReady,
    /// An edit menu's popup is open: what `about_to_wait` does is due (runtime/edit_menu.rs).
    #[cfg(windows)]
    #[serde(skip)]
    EditMenuTick,
    /// Other windows moved, showed, hid or came to the front: whether each window can be seen
    /// is worked out again (`window_occlusion`).
    #[cfg(windows)]
    #[serde(skip)]
    WindowsMoved,
    #[serde(skip)]
    TrayEvent {
        event: crate::event::Event,
    },
    /// Explorer restarted: the tray icons are added again (tray.rs).
    #[cfg(windows)]
    #[serde(skip)]
    TrayRecreate,
    /// A tray menu's Edit role was chosen: it runs on the focused field (tray.rs).
    #[serde(skip)]
    TrayEdit {
        action: crate::tree::EditAction,
    },
    /// The desktop portal reported an appearance change (`system_appearance`).
    #[cfg(target_os = "linux")]
    #[serde(skip)]
    SystemAppearanceChanged,
    FrameOverlay {
        enabled: bool,
    },
    /// Animation frames per second; `None` follows the display's refresh rate.
    FrameRate {
        #[serde(rename = "maxFps")]
        max_fps: Option<f64>,
    },
    /// `requestAnimationFrame` callbacks wait: every frame emits `frame`, and frames keep
    /// coming at the display's rate while nothing changes.
    FrameCallbacks {
        enabled: bool,
    },
    Focus {
        id: String,
        /// DOM `focus({ preventScroll })`: no scroll area moves to show it.
        #[serde(default, rename = "preventScroll")]
        prevent_scroll: bool,
    },
    /// Clears keyboard focus (DOM `blur()`): only from `id` when one is given.
    Blur {
        id: Option<String>,
    },
    /// Ends the IME's composition: `commit` types what it shows where it shows, else it is
    /// dropped.
    EndComposition {
        commit: bool,
    },
    /// Keyboard focus driven without a keyboard (a gamepad, a remote).
    NavigateFocus {
        action: FocusNavigation,
    },
    /// Screen readers speak `text`: the window's live region (`assertive` interrupts).
    Announce {
        text: String,
        #[serde(default)]
        politeness: Option<String>,
    },
    /// DOM `setPointerCapture` (an id) and `releasePointerCapture` (`null`).
    CapturePointer {
        id: Option<String>,
    },
    ScrollToItem {
        id: String,
        index: usize,
        offset: Option<f64>,
        #[serde(default)]
        smooth: bool,
    },
    /// DOM `scrollTo`: a scroll area's offsets, applied after the next layout (so content
    /// added just before is in reach). A missing axis keeps its offset; offsets clamp to the end.
    /// `x` is CSS `scrollLeft` (`ScrollX`).
    ScrollTo {
        id: String,
        x: Option<ScrollX>,
        y: Option<f64>,
        #[serde(default)]
        smooth: bool,
    },
    Inspect {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    /// The focused text field and its selection (UTF-8 offsets, and UTF-16 `start`/`end`),
    /// answered synchronously. With `id`, only when that field has focus.
    Selection {
        #[serde(rename = "requestId")]
        request_id: String,
        #[serde(default)]
        id: Option<String>,
    },
    /// DOM `setSelectionRange` on text field `id` (UTF-16 offsets into its value, clamped):
    /// the field takes focus first, as only the focused field holds a selection.
    SetSelection {
        id: String,
        start: usize,
        end: usize,
        #[serde(default)]
        direction: SelectionDirection,
    },
    /// DOM `setRangeText` and `execCommand("insertText")`: `text` replaces `start..end` (UTF-16
    /// offsets) or, without them, the selection; one undoable edit that sends `change` as typing.
    ReplaceText {
        id: String,
        text: String,
        start: Option<usize>,
        end: Option<usize>,
        #[serde(default, rename = "selectMode")]
        select_mode: SelectMode,
    },
    /// Lay the window out now and answer with these nodes' boxes (a synchronous layout read).
    Layout {
        ids: Vec<String>,
        #[serde(rename = "requestId")]
        request_id: String,
        /// Each box also carries its margin, border, padding and grid tracks (devtools).
        #[serde(default)]
        detail: bool,
    },
    /// Frame phase percentiles and process memory (`app.stats()`).
    Stats {
        #[serde(rename = "requestId")]
        request_id: String,
        /// Clear the frame samples after answering.
        #[serde(default)]
        reset: bool,
    },
    Resize {
        width: f64,
        height: f64,
    },
    Capture {
        path: String,
        #[serde(rename = "requestId")]
        request_id: String,
    },
    MotionAdvance {
        milliseconds: f64,
        #[serde(rename = "requestId")]
        request_id: String,
    },
    WebSignIn(requests::WebSignIn),
    FileDialog(requests::FileDialog),
    Permissions(requests::Permissions),
    Share(requests::Share),
    Location(requests::Location),
    Speech(requests::Speech),
    ScheduleNotification(notifications::ScheduleNotification),
    Authenticate(requests::Authenticate),
    KeepAlive(requests::KeepAlive),
    SecureStore(requests::SecureStore),
    Clipboard(requests::Clipboard),
    GlobalHotkey(requests::GlobalHotkey),
    /// `clipboard.onChange`: this window's `clipboardChange` events start (`watching`) or stop.
    ClipboardWatch {
        watching: bool,
    },
    StartAtLogin(requests::StartAtLogin),
    KeepAwake(requests::KeepAwake),
    /// The system topics the window's app follows now (crate::system_state): a topic newly
    /// listed reports its state at once and on every change; one left out stops.
    SystemWatch {
        #[serde(default)]
        topics: Vec<String>,
    },
    SystemState(requests::SystemState),
    /// The monitors may have changed (a watch of crate::system_state saw it): the windows'
    /// `about_to_wait`, which follows, reads them again.
    #[cfg(target_os = "linux")]
    #[serde(skip)]
    ScreensChanged,
    ShowInFolder(requests::FilePath),
    MoveToTrash(requests::FilePath),
    FileIcon(requests::FileIcon),
    StandardDirectories {
        #[serde(rename = "requestId")]
        request_id: String,
    },
    Vibrate(requests::Vibrate),
    HapticFeedback(requests::HapticFeedback),
    Orientation(requests::Orientation),
    SystemBars(requests::SystemBars),
    PickMedia(requests::PickMedia),
    ReadContent(requests::ReadContent),
    /// The app's answer to a `wheel` event: whether its handler took the turn
    /// (`preventDefault`); the turn scrolls once every `wheel` event of it is answered and
    /// none took it.
    WheelResult {
        seq: u64,
        consumed: bool,
    },
    /// The app's answer to a `context` event with a `seq`: whether a handler called
    /// `preventDefault()`, which keeps the built-in edit menu it held shut.
    ContextResult {
        seq: u64,
        prevented: bool,
    },
    /// Drags `id`'s data out to other apps (an OS drag) while the primary button is held; its
    /// drag image is `dragImage`, else `id` as it shows. Answered by `dragOut` once it ends.
    StartDrag {
        #[serde(rename = "requestId")]
        request_id: String,
        id: String,
        #[serde(default)]
        data: DragData,
        #[serde(default, rename = "dragImage")]
        drag_image: Option<Box<ImageSource>>,
        /// The effects other apps may take (`copy`, `move`, `link`); all when empty.
        #[serde(default)]
        effects: Vec<String>,
    },
    /// A drag from another app or out of this one has news for the windows.
    #[serde(skip)]
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    DragWake,
    Input {
        action: String,
        x: Option<f64>,
        y: Option<f64>,
        delta: Option<f64>,
        #[serde(rename = "deltaX")]
        delta_x: Option<f64>,
        #[serde(rename = "deltaY")]
        delta_y: Option<f64>,
        text: Option<String>,
        /// `down`/`up`: the button (DOM `button`; 0, the primary one, when absent).
        #[serde(default)]
        button: i64,
        /// `down`: the press's place in its run of clicks, as the script means it (1 starts a
        /// run, so separate scripted clicks are single ones); absent, it counts by time and
        /// place like a real press.
        #[serde(rename = "clickCount")]
        click_count: Option<u32>,
        /// `dragOver`/`drop`: what a simulated drag from another app carries.
        #[serde(default)]
        data: Option<Box<DragData>>,
        /// `dragOver`/`drop`: the effects its source allows; all when absent.
        #[serde(default)]
        effects: Vec<String>,
        /// `move`/`down`/`up`: what the pointer is (DOM `pointerType`: `mouse` when absent,
        /// `touch` or `pen`).
        #[serde(rename = "pointerType")]
        pointer_type: Option<String>,
        /// `down` of a `touch`: the finger was held still for a long press first (on text it
        /// selects the word under it).
        #[serde(rename = "longPress", default)]
        long_press: bool,
        /// `scroll` and `pinch`: the gesture's step, `start`, `move` (when absent), `end` or
        /// `cancel` (`pinch` only).
        phase: Option<String>,
        /// `imePreedit`: the IME's caret or selection in `text`, its start and end bytes.
        #[serde(default)]
        cursor: Option<(usize, usize)>,
    },
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "macos",
        target_os = "android"
    ))]
    #[serde(skip)]
    Accessibility {
        event: accesskit_winit::Event,
    },
}

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "android"
))]
impl From<accesskit_winit::Event> for Command {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::Accessibility { event }
    }
}

/// A document's or update's node: the checks of its style (and `motionFrom`) beyond
/// `validate_control`'s.
fn validate_node_style(n: &Node) -> Result<(), String> {
    validate_enum(
        StyleKey::TextAlign,
        n.style.field_of(StyleKey::TextAlign),
        &n.id,
        None,
    )?;
    validate_enum(
        StyleKey::UserSelect,
        n.style.field_of(StyleKey::UserSelect),
        &n.id,
        None,
    )?;
    validate_enum(
        StyleKey::TextDirection,
        n.style.field_of(StyleKey::TextDirection),
        &n.id,
        None,
    )?;
    validate_text_decoration(n)?;
    validate_motion(n, false)?;
    validate_position_try(n)?;
    Ok(())
}

pub fn validate(root: &Node) -> Result<(), String> {
    /// `styles`: the shared styles (by address, alive while `root` is) whose style checks
    /// passed on an earlier node.
    fn walk<'a>(
        n: &'a Node,
        ids: &mut HashSet<&'a str>,
        styles: &mut HashSet<usize>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 128 {
            return Err("UI tree exceeds depth limit".into());
        }
        if n.id.is_empty() || !ids.insert(&n.id) {
            return Err(format!("Invalid or duplicate id: {}", n.id));
        }
        if ![
            "window",
            "titlebar",
            "view",
            "row",
            "column",
            "text",
            "markdown",
            "code",
            "diff",
            "button",
            "image",
            "scroll",
            "input",
            "textarea",
            "pressable",
            "svg",
            "slider",
            "splitter",
            "video",
            "surface",
            "canvas",
            "scene",
            "group",
            "camera",
            "light",
            "mesh",
            "model",
            "instances",
            "buffer",
            "texture",
            "compute",
        ]
        .contains(&n.kind.as_str())
        {
            return Err(format!("Unknown component: {}", n.kind_name()));
        }
        if depth > 0 && n.kind == "window" {
            return Err("Only the root can be a Window".into());
        }
        let address = n.style.as_ptr() as usize;
        if styles.contains(&address) {
            validate_control(n, true)?;
            validate_motion(n, true)?;
        } else {
            validate_control(n, false)?;
            validate_node_style(n)?;
            // An empty style has nothing to remember.
            if !n.style.is_empty() {
                styles.insert(address);
            }
        }
        for child in &n.children {
            walk(child, ids, styles, depth + 1)?;
        }
        Ok(())
    }
    if root.kind != "window" {
        return Err("Root must be Window".into());
    }
    walk(root, &mut HashSet::new(), &mut HashSet::new(), 0)
}

pub fn validate_mutations(mutations: &[TreeMutation]) -> Result<(), String> {
    validate_mutations_in(mutations, |error, _| error)
}

/// `validate_mutations`, `named` making each refusal of a created or patched node.
fn validate_mutations_in<N: Fn(String, &Node) -> String + Copy>(
    mutations: &[TreeMutation],
    named: N,
) -> Result<(), String> {
    /// A created node and the children it carries: the subtree is built as an update builds
    /// one (`Tree::mutate`), as deep as a document may be.
    fn validate_created<N: Fn(String, &Node) -> String + Copy>(
        node: &Node,
        depth: usize,
        named: N,
    ) -> Result<(), String> {
        if depth > 128 {
            return Err(named("UI tree exceeds depth limit".into(), node));
        }
        validate_node_properties(node).map_err(|error| named(error, node))?;
        if node.id.is_empty() {
            return Err(named("A created node needs an ID".into(), node));
        }
        if node.kind == NodeKind::Window {
            return Err(named(
                "Structural mutations cannot create a Window".into(),
                node,
            ));
        }
        if node.kind == NodeKind::Unknown {
            return Err(named(
                format!("Unknown component: {}", node.kind_name()),
                node,
            ));
        }
        for child in &node.children {
            validate_created(child, depth + 1, named)?;
        }
        Ok(())
    }
    for mutation in mutations {
        match mutation {
            TreeMutation::Create { node } => validate_created(node, 1, named)?,
            TreeMutation::Patch { node } => {
                validate_patch_node(node).map_err(|error| named(error, node))?;
            }
            TreeMutation::Children { id, children } => {
                if id.is_empty() {
                    return Err("Invalid structural children mutation".into());
                }
                let mut seen = HashSet::with_capacity(children.len());
                if children
                    .iter()
                    .any(|child| child.is_empty() || !seen.insert(child))
                {
                    return Err("Children mutation requires unique non-empty IDs".into());
                }
            }
            TreeMutation::Remove { id } => {
                if id.is_empty() {
                    return Err("Remove mutation requires a node ID".into());
                }
            }
        }
    }
    Ok(())
}

pub fn validate_patch(nodes: &[Node]) -> Result<(), String> {
    validate_patch_in(nodes, |error, _| error)
}

/// `validate_patch`, `named` making each refusal of a node.
fn validate_patch_in<N: Fn(String, &Node) -> String + Copy>(
    nodes: &[Node],
    named: N,
) -> Result<(), String> {
    let mut ids = HashSet::new();
    for node in nodes {
        validate_patch_node(node).map_err(|error| named(error, node))?;
        if !ids.insert(&node.id) {
            return Err(named(
                "A property patch must have unique IDs and no children".into(),
                node,
            ));
        }
    }
    Ok(())
}

/// One node of a property patch: its properties, an ID and no children.
fn validate_patch_node(node: &Node) -> Result<(), String> {
    validate_node_properties(node)?;
    if node.id.is_empty() || !node.children.is_empty() {
        return Err("A property patch must have unique IDs and no children".into());
    }
    Ok(())
}

/// Whether node `n` holds nothing `validate_control` and `validate_motion` check once its style
/// passed (`NodeStyle::is_checked`): no kind with checks of its own, no virtual list, no
/// `motionFrom`. Most nodes, told by plain compares.
#[inline]
fn nothing_to_check(n: &Node) -> bool {
    let extra = n.extra();
    n.style.is_checked()
        && !matches!(
            n.kind,
            NodeKind::Markdown
                | NodeKind::Code
                | NodeKind::Diff
                | NodeKind::Scroll
                | NodeKind::Input
                | NodeKind::Slider
                | NodeKind::Splitter
        )
        && extra.virtual_list.is_none()
        && extra.motion_from.is_none()
}

/// What a patched or created node's own properties must hold. A style that passed once
/// passes again: equal styles are one allocation (`NodeStyle`), marked checked on it
/// (`NodeStyle::is_checked`), so the mark goes when no node holds the style any more. The mark
/// stands for every check `validate_typed_node` makes of a style: a textAlign a patch lets
/// through leaves the style unmarked.
fn validate_node_properties(node: &Node) -> Result<(), String> {
    if nothing_to_check(node) {
        return Ok(());
    }
    let style_known = node.style.is_checked();
    validate_control(node, style_known)?;
    validate_motion(node, style_known)?;
    if !style_known {
        validate_position_try(node)?;
        validate_enum(
            StyleKey::UserSelect,
            node.style.field_of(StyleKey::UserSelect),
            &node.id,
            None,
        )?;
        validate_enum(
            StyleKey::TextDirection,
            node.style.field_of(StyleKey::TextDirection),
            &node.id,
            None,
        )?;
        validate_text_decoration(node)?;
        if validate_enum(
            StyleKey::TextAlign,
            node.style.field_of(StyleKey::TextAlign),
            &node.id,
            None,
        )
        .is_ok()
        {
            node.style.mark_checked();
        }
    }
    Ok(())
}

pub fn validate_file_dialog(mode: &str, options: &FileDialogOptions) -> Result<(), String> {
    if !matches!(mode, "openFile" | "openFiles" | "openFolder" | "saveFile") {
        return Err(format!("Unsupported file dialog mode: {mode}"));
    }
    if options
        .title
        .as_ref()
        .is_some_and(|value| value.len() > 4096)
        || options
            .file_name
            .as_ref()
            .is_some_and(|value| value.len() > 4096)
        || options
            .directory
            .as_ref()
            .is_some_and(|value| value.len() > 32_768)
    {
        return Err("File dialog text exceeds length limit".into());
    }
    if options.filters.len() > 64 {
        return Err("File dialog filter limit exceeded".into());
    }
    for filter in &options.filters {
        if filter.name.is_empty()
            || filter.name.len() > 256
            || filter.extensions.is_empty()
            || filter.extensions.len() > 64
        {
            return Err("File dialog filters require a name and 1-64 extensions".into());
        }
        if filter.extensions.iter().any(|extension| {
            let extension = extension.trim().trim_start_matches('.');
            extension.is_empty()
                || extension.len() > 32
                || extension.contains(['/', '\\', '*', '?'])
        }) {
            return Err("Invalid file dialog extension".into());
        }
    }
    Ok(())
}

/// A slider's track and thumb keys: lengths are finite and >= 0, paints a colour string
/// or a gradient object, `trackThickness` a length or `"fill"`.
fn validate_slider_style(id: &str, style: &NodeStyle) -> Result<(), String> {
    let length = |value: View<'_>| value.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0);
    for key in [
        StyleKey::TrackInset,
        StyleKey::ThumbSize,
        StyleKey::ThumbWidth,
        StyleKey::ThumbHeight,
        StyleKey::ThumbRadius,
        StyleKey::ThumbBorderWidth,
    ] {
        if let Some(value) = style.field_of(key)
            && !value.is_null()
            && !length(value)
        {
            return Err(format!("{} on {id} must be a number >= 0", key.name()));
        }
    }
    if let Some(value) = style.field_of(StyleKey::TrackThickness)
        && !value.is_null()
        && !length(value)
        && value.as_str() != Some("fill")
    {
        return Err(format!(
            "trackThickness on {id} must be a number >= 0 or \"fill\""
        ));
    }
    if let Some(value) = style.field_of(StyleKey::TrackRadius)
        && !value.is_null()
        && !length(value)
        && !value.entries().is_some_and(|mut corners| {
            corners.all(|(corner, radius)| {
                matches!(
                    corner,
                    "topLeft" | "topRight" | "bottomRight" | "bottomLeft"
                ) && length(radius)
            })
        })
    {
        return Err(format!(
            "trackRadius on {id} must be a number >= 0 or {{ topLeft?, topRight?, bottomRight?, bottomLeft? }}"
        ));
    }
    for key in [
        StyleKey::TrackBackground,
        StyleKey::ThumbColor,
        StyleKey::ThumbBorderColor,
    ] {
        if let Some(value) = style.field_of(key)
            && !value.is_null()
            && !value.is_string()
            && !value
                .field("stops")
                .is_some_and(|stops| stops.as_array().is_some_and(|stops| stops.len() > 0))
        {
            return Err(format!(
                "{} on {id} must be a colour or a gradient with stops",
                key.name()
            ));
        }
    }
    Ok(())
}

/// `validate` for a Rust app's typed tree: it refuses what JSON refuses, with JSON's message, as
/// cheaply as the types allow (`validate_typed_node`), naming the node where JSON's message does
/// not (`named`).
pub fn validate_structure(root: &Node) -> Result<(), String> {
    fn walk<'a>(n: &'a Node, ids: &mut HashSet<&'a str>, depth: usize) -> Result<(), String> {
        if depth > 128 {
            return Err(named("UI tree exceeds depth limit".into(), n));
        }
        if n.id.is_empty() || !ids.insert(&n.id) {
            return Err(format!("Invalid or duplicate id: {}", n.id));
        }
        if depth > 0 && n.kind == NodeKind::Window {
            return Err(named("Only the root can be a Window".into(), n));
        }
        validate_typed_node(n).map_err(|error| named(error, n))?;
        for child in &n.children {
            walk(child, ids, depth + 1)?;
        }
        Ok(())
    }
    if root.kind != NodeKind::Window {
        return Err(named("Root must be Window".into(), root));
    }
    walk(root, &mut HashSet::new(), 0)
}

/// A Rust app's refusal of node `n`: JSON's message, with ` on <id>` where it does not name the
/// node (a node without an id is not named). Made only when a node is refused.
#[cold]
fn named(error: String, n: &Node) -> String {
    let on = format!(" on {}", n.id);
    if n.id.is_empty() || error.contains(&on) {
        error
    } else {
        error + &on
    }
}

/// What `validate` refuses of one node, for a Rust app's typed node: a kind no component has (its
/// name kept, `Node::set_kind`), its own fields as plain checks (`validate_control`, `motionFrom`),
/// and its style once per style allocation (`NodeStyle::is_checked`).
fn validate_typed_node(n: &Node) -> Result<(), String> {
    if n.kind == NodeKind::Unknown {
        return Err(format!("Unknown component: {}", n.kind_name()));
    }
    if nothing_to_check(n) {
        return Ok(());
    }
    let style_known = n.style.is_checked();
    validate_control(n, style_known)?;
    if style_known {
        return validate_motion(n, true);
    }
    validate_node_style(n)?;
    n.style.mark_checked();
    Ok(())
}

/// `validate_patch` for a Rust app's typed nodes, a kind no component has refused as well, the
/// node named (`named`).
pub fn validate_patch_structure(nodes: &[Node]) -> Result<(), String> {
    if let Some(node) = nodes.iter().find(|node| node.kind == NodeKind::Unknown) {
        return Err(named(
            format!("Unknown component: {}", node.kind_name()),
            node,
        ));
    }
    validate_patch_in(nodes, named)
}

/// `validate_mutations` for a Rust app's typed mutations, a patched node of a kind no component
/// has refused as well (a created one is, by `validate_mutations`), the node named (`named`).
pub fn validate_mutations_structure(mutations: &[TreeMutation]) -> Result<(), String> {
    for mutation in mutations {
        if let TreeMutation::Patch { node } = mutation
            && node.kind == NodeKind::Unknown
        {
            return Err(named(
                format!("Unknown component: {}", node.kind_name()),
                node,
            ));
        }
    }
    validate_mutations_in(mutations, named)
}

fn validate_leaf(node: &Node) -> Result<(), String> {
    if matches!(node.kind.as_str(), "markdown" | "code" | "diff") && !node.children.is_empty() {
        return Err(format!("{} must be a leaf node", node.kind));
    }
    Ok(())
}

fn validate_virtual_list(node: &Node) -> Result<(), String> {
    if let Some(virtual_list) = &node.extra().virtual_list {
        if node.kind != "scroll"
            || !virtual_list.estimated_item_height.is_finite()
            || virtual_list.estimated_item_height <= 0.0
            || virtual_list.window_start > virtual_list.window_end
            || virtual_list.window_end > virtual_list.item_count
            || virtual_list.rendered_keys.len()
                != virtual_list.window_end - virtual_list.window_start
            || virtual_list.rendered_keys.iter().any(String::is_empty)
            || virtual_list
                .retained_key
                .as_ref()
                .is_some_and(|key| key.is_empty() || virtual_list.rendered_keys.contains(key))
            || !matches!(virtual_list.alignment.as_str(), "top" | "bottom")
            || virtual_list
                .scroll_request
                .as_ref()
                .is_some_and(|request| request.generation == 0 || !request.offset.is_finite())
        {
            return Err("Invalid virtual list layout metadata".into());
        }
        let mut seen = HashSet::with_capacity(virtual_list.rendered_keys.len());
        if virtual_list
            .rendered_keys
            .iter()
            .any(|key| !seen.insert(key))
        {
            return Err("Virtual list rendered keys must be unique".into());
        }
    }
    Ok(())
}

fn validate_range(node: &Node) -> Result<(), String> {
    if matches!(node.kind.as_str(), "slider" | "splitter") {
        let control = node
            .extra()
            .control
            .as_ref()
            .ok_or("Range control requires range properties")?;
        if ![control.value, control.min, control.max, control.step]
            .iter()
            .all(|n| n.is_finite())
            || control.max <= control.min
            || control.step <= 0.0
        {
            return Err("Range control requires finite values, max > min and step > 0".into());
        }
    }
    Ok(())
}

/// What a node of its kind must hold; the style's checks are skipped where the style is known
/// to pass them (`style_known`).
fn validate_control(node: &Node, style_known: bool) -> Result<(), String> {
    validate_leaf(node)?;
    if node.kind == "diff" {
        // `old_text`/`new_text` default to empty strings so the protocol can
        // carry them unconditionally, so their presence cannot be the test.
        // What matters is that the caller supplied exactly one coherent input:
        // a patch, a text pair, or nothing at all — and nothing at all is the
        // legitimate "no changes" state, not an error.
        let has_patch = !node.extra().source.is_empty();
        let has_pair = node
            .extra()
            .new_text
            .as_deref()
            .is_some_and(|text| !text.is_empty())
            || node
                .extra()
                .old_text
                .as_deref()
                .is_some_and(|text| !text.is_empty());
        if has_patch && has_pair {
            return Err("Diff accepts a patch or oldText/newText, not both".into());
        }
    }
    if node.kind == "scroll"
        && (!node.extra().scroll_speed.is_finite() || node.extra().scroll_speed <= 0.0)
    {
        return Err("Scroll speed must be finite and greater than zero".into());
    }
    if node.kind == "scroll" && node.scroll_orientation == ScrollOrientation::Unknown {
        return Err(format!(
            "Unsupported scroll orientation: {}",
            node.scroll_orientation_name()
        ));
    }
    validate_virtual_list(node)?;
    if node.kind == "input" && node.input_type == InputType::Unknown {
        return Err(format!(
            "Unsupported input type: {}",
            node.input_type_name()
        ));
    }
    if !style_known {
        validate_control_style(node)?;
    }
    validate_range(node)
}

/// The checks of `validate_control` that read the style (and its state styles) alone.
fn validate_control_style(node: &Node) -> Result<(), String> {
    // On the stack: a style seen the first time is checked here, often in a first mount.
    let mut styles = [&node.style; 1 + STATE_STYLE_KEYS.len()];
    let mut count = 1;
    for state in STATE_STYLE_KEYS {
        if let Some(style) = node.style.get(state).and_then(StyleValue::as_style) {
            styles[count] = style;
            count += 1;
        }
    }
    let styles = &styles[..count];
    for transform in styles
        .iter()
        .filter_map(|style| style.field_of(StyleKey::Transform))
    {
        let valid = transform.entries().is_some_and(|mut transform| {
            transform.all(|(key, value)| {
                let number = value.as_f64().filter(|value| value.is_finite());
                match key {
                    "x" | "y" | "xPercent" | "yPercent" | "rotate" | "skewX" | "skewY" => {
                        number.is_some()
                    }
                    "scale" | "scaleX" | "scaleY" => number.is_some_and(|value| value != 0.0),
                    "originX" | "originY" => number.is_some(),
                    _ => false,
                }
            })
        });
        if !valid {
            return Err(format!(
                "Invalid transform on {}: expected {{ x?, y?, xPercent?, yPercent?, scale?, scaleX?, scaleY?, rotate?, skewX?, skewY?, originX?, originY? }} with non-zero scales",
                node.id
            ));
        }
    }
    for shadow in styles
        .iter()
        .filter_map(|style| style.field_of(StyleKey::BoxShadow))
    {
        if !valid_box_shadow(shadow) {
            return Err(format!(
                "Invalid boxShadow on {}: expected {{ x?, y?, blur?, spread?, color, inset? }} or a list of up to {MAX_BOX_SHADOWS} (blur must be >= 0)",
                node.id
            ));
        }
    }
    for shadow in styles
        .iter()
        .filter_map(|style| style.field_of(StyleKey::ThumbShadow))
    {
        if !valid_box_shadow(shadow) {
            return Err(format!(
                "Invalid thumbShadow on {}: expected {{ x?, y?, blur?, spread?, color, inset? }} or a list of up to {MAX_BOX_SHADOWS} (blur must be >= 0)",
                node.id
            ));
        }
    }
    for style in styles {
        validate_slider_style(&node.id, style)?;
    }
    for shadow in styles
        .iter()
        .filter_map(|style| style.field_of(StyleKey::TextShadow))
    {
        let valid = shadow.is_object()
            && shadow.field("color").is_some_and(View::is_string)
            && ["x", "y"].iter().all(|key| {
                shadow
                    .field(key)
                    .is_none_or(|value| value.as_f64().is_some_and(f64::is_finite))
            })
            && shadow.field("blur").is_none_or(|value| {
                value
                    .as_f64()
                    .is_some_and(|blur| blur.is_finite() && (0.0..=200.0).contains(&blur))
            })
            && shadow.entries().is_some_and(|mut keys| {
                keys.all(|(key, _)| matches!(key, "x" | "y" | "blur" | "color"))
            });
        if !valid {
            return Err(format!(
                "Invalid textShadow on {}: expected {{ x?, y?, blur?, color }} (blur 0..=200)",
                node.id
            ));
        }
    }
    Ok(())
}
