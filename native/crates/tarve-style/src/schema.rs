//! The style keys of the protocol: one table, the single source of truth for both sides.
//!
//! `scripts/generate-protocol.ts` reads the `style_schema!` entries and the `&[&str]` lists below
//! and writes `packages/protocol/src/generated/style-keys.ts`; `packages/protocol` asserts at the
//! type level that its `Style` and `StateStyle` declare exactly these keys (and these enum values),
//! so a key added on one side only fails `bun run check`. A unit test of tarve_native
//! (`protocol::schema::tests`) renders the same file from this compiled table and compares, so the
//! generator's parse cannot drift from the compiler's.
//!
//! Entry syntax, one per key: `Variant "jsonName" Scope Kind` or `... Enum("a", "b")`.
//!   Scope: `State` (in `StateStyle`: also valid inside `hover`, `focus`, …), `Node` (`Style`
//!   only), `Folded` (folded by the reconciler, native never sees it), `Run` (text runs only).
//!   Kind: the JSON shape native reads (`Enum` lists the accepted strings).

/// Where a style key may appear.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StyleScope {
    State,
    Node,
    Folded,
    Run,
}

/// The JSON shape of a style key's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StyleValueKind {
    /// A finite number.
    Number,
    /// px, `"N%"`, `"auto"` or a viewport unit.
    Length,
    String,
    /// A CSS colour string.
    Color,
    /// A colour, a gradient object or a CSS gradient string.
    Paint,
    Bool,
    /// One of the entry's strings.
    Enum,
    /// A number or `{ top?, right?, bottom?, left? }`.
    Insets,
    /// `Insets` whose sides may be a percentage (of the containing block's width, as in CSS).
    Paddings,
    /// `Insets` whose sides may be `"auto"` or a percentage.
    Margins,
    /// A number or `{ topLeft?, topRight?, bottomRight?, bottomLeft? }`.
    Radius,
    /// One shadow object, a list, or CSS shadow syntax.
    Shadow,
    /// A transform object (the reconciler parses the CSS string form).
    Transform,
    /// A JSON array.
    Array,
    /// A structured object.
    Object,
    /// More than one form (a number or a string, a string or an object).
    Mixed,
    /// A nested `StateStyle` (`hover`, `focus`, …).
    State,
    /// A nested `Style`, folded by the reconciler (`dark`, `sm`, …).
    Style,
}

/// One style key: its id, JSON name, scope, value kind and, for `Enum`, the accepted strings.
#[derive(Clone, Copy, Debug)]
pub struct StyleKeyDef {
    pub key: StyleKey,
    pub name: &'static str,
    pub scope: StyleScope,
    pub kind: StyleValueKind,
    pub values: &'static [&'static str],
}

macro_rules! style_schema {
    ($($variant:ident $name:literal $scope:ident $kind:ident $(($($value:literal),* $(,)?))?),* $(,)?) => {
        /// A style key as a small integer: its index in `STYLE_SCHEMA`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum StyleKey {
            $($variant),*
        }

        /// Every style key, in `StyleKey` order.
        pub const STYLE_SCHEMA: &[StyleKeyDef] = &[
            $(StyleKeyDef {
                key: StyleKey::$variant,
                name: $name,
                scope: StyleScope::$scope,
                kind: StyleValueKind::$kind,
                values: &[$($($value),*)?],
            }),*
        ];

        impl StyleKey {
            /// The key a JSON name stands for, or `None` for a name outside the schema.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

style_schema! {
    // StateStyle
    Glass "glass" State Object,
    BackdropBlur "backdropBlur" State Number,
    BackdropFilter "backdropFilter" State String,
    Filter "filter" State Mixed,
    MaskImage "maskImage" State Paint,
    BackgroundLayers "backgroundLayers" State Array,
    Background "background" State Paint,
    Foreground "foreground" State Paint,
    BorderColor "borderColor" State Paint,
    BorderColors "borderColors" State Object,
    BorderStyle "borderStyle" State Enum("dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset", "none", "hidden"),
    Radius "radius" State Radius,
    Opacity "opacity" State Number,
    OutlineWidth "outlineWidth" State Number,
    OutlineColor "outlineColor" State Color,
    OutlineOffset "outlineOffset" State Number,
    OutlineRadius "outlineRadius" State Number,
    OutlineStyle "outlineStyle" State Enum("dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset", "none", "hidden"),
    PlaceholderColor "placeholderColor" State Color,
    SelectionColor "selectionColor" State Color,
    CaretColor "caretColor" State Color,
    ScrollbarColor "scrollbarColor" State Color,
    PlaceholderBackground "placeholderBackground" State Color,
    TrackBackground "trackBackground" State Paint,
    TrackThickness "trackThickness" State Mixed,
    TrackRadius "trackRadius" State Radius,
    TrackInset "trackInset" State Number,
    ThumbColor "thumbColor" State Paint,
    ThumbSize "thumbSize" State Number,
    ThumbWidth "thumbWidth" State Number,
    ThumbHeight "thumbHeight" State Number,
    ThumbRadius "thumbRadius" State Number,
    ThumbBorderWidth "thumbBorderWidth" State Number,
    ThumbBorderColor "thumbBorderColor" State Paint,
    ThumbShadow "thumbShadow" State Shadow,
    TextDecoration "textDecoration" State Enum("none", "underline", "overline", "line-through"),
    TextShadow "textShadow" State Shadow,
    BoxShadow "boxShadow" State Shadow,
    Transform "transform" State Transform,
    // Style: layout
    Width "width" Node Length,
    Height "height" Node Length,
    MinWidth "minWidth" Node Length,
    MinHeight "minHeight" Node Length,
    MaxWidth "maxWidth" Node Length,
    MaxHeight "maxHeight" Node Length,
    Flex "flex" Node Mixed,
    Grow "grow" Node Number,
    Basis "basis" Node Length,
    Shrink "shrink" Node Number,
    AspectRatio "aspectRatio" Node Number,
    BoxSizing "boxSizing" Node Enum("border-box", "content-box"),
    Position "position" Node Enum("relative", "absolute", "sticky"),
    Top "top" Node Length,
    Right "right" Node Length,
    Bottom "bottom" Node Length,
    Left "left" Node Length,
    Direction "direction" Node Enum("row", "row-reverse", "column", "column-reverse"),
    Wrap "wrap" Node Mixed,
    Gap "gap" Node Number,
    RowGap "rowGap" Node Number,
    ColumnGap "columnGap" Node Number,
    Padding "padding" Node Paddings,
    Margin "margin" Node Margins,
    Align "align" Node Enum("start", "center", "end", "stretch", "baseline", "flex-start", "flex-end"),
    Justify "justify" Node Enum("start", "center", "end", "between", "around", "evenly", "stretch", "flex-start", "flex-end"),
    AlignSelf "alignSelf" Node Enum("start", "center", "end", "stretch", "baseline", "flex-start", "flex-end"),
    AlignContent "alignContent" Node Enum("start", "center", "end", "stretch", "between", "around", "evenly", "flex-start", "flex-end"),
    JustifyItems "justifyItems" Node Enum("start", "center", "end", "stretch"),
    JustifySelf "justifySelf" Node Enum("start", "center", "end", "stretch", "flex-start", "flex-end"),
    Display "display" Node Enum("flex", "grid", "block", "none"),
    Columns "columns" Node Mixed,
    Rows "rows" Node Mixed,
    AutoRows "autoRows" Node Mixed,
    AutoColumns "autoColumns" Node Mixed,
    GridColumn "gridColumn" Node Mixed,
    GridRow "gridRow" Node Mixed,
    Cursor "cursor" Node Enum("auto", "none", "default", "pointer", "text", "vertical-text", "move", "grab", "grabbing", "not-allowed", "no-drop", "wait", "progress", "help", "crosshair", "copy", "alias", "context-menu", "cell", "zoom-in", "zoom-out", "col-resize", "row-resize", "ew-resize", "ns-resize", "nesw-resize", "nwse-resize", "all-scroll"),
    ZIndex "zIndex" Node Number,
    PositionTryFallbacks "positionTryFallbacks" Node String,
    BorderWidth "borderWidth" Node Insets,
    Overflow "overflow" Node Enum("visible", "hidden", "clip"),
    // Style: text
    FontSize "fontSize" Node Number,
    FontWeight "fontWeight" Node Number,
    FontFamily "fontFamily" Node String,
    FontStyle "fontStyle" Node Enum("normal", "italic", "oblique"),
    LetterSpacing "letterSpacing" Node Number,
    WordSpacing "wordSpacing" Node Number,
    TabSize "tabSize" Node Number,
    FontVariantNumeric "fontVariantNumeric" Node String,
    FontFeatureSettings "fontFeatureSettings" Node String,
    TextTransform "textTransform" Node Enum("none", "uppercase", "lowercase", "capitalize"),
    WhiteSpace "whiteSpace" Node Enum("normal", "nowrap", "pre", "pre-wrap", "pre-line"),
    TextOverflow "textOverflow" Node Enum("clip", "ellipsis", "ellipsis-start", "ellipsis-middle"),
    LineClamp "lineClamp" Node Number,
    TextDecorationStyle "textDecorationStyle" Node Enum("solid", "double", "dotted", "dashed", "wavy"),
    LineHeight "lineHeight" Node Mixed,
    TextAlign "textAlign" Node Enum("start", "center", "end", "justify", "left", "right", "match-parent"),
    UserSelect "userSelect" Node Enum("auto", "text", "none", "all"),
    // Style: paint and motion
    Transition "transition" Node Object,
    Spin "spin" Node Number,
    Animation "animation" Node Object,
    ScrollbarWidth "scrollbarWidth" Node Enum("auto", "thin", "none"),
    TransformMatrix "transformMatrix" Node Array,
    ClipPath "clipPath" Node String,
    StrokeWidth "strokeWidth" Node Number,
    PointerEvents "pointerEvents" Node Enum("auto", "block", "delegate", "none"),
    // Style: markdown, code and diff surfaces
    MutedForeground "mutedForeground" Node Color,
    TaskMarkerColor "taskMarkerColor" Node Color,
    TaskMarkerCheckColor "taskMarkerCheckColor" Node Color,
    MarkdownCodeBackground "markdownCodeBackground" Node Color,
    MarkdownQuoteBackground "markdownQuoteBackground" Node Color,
    MarkdownQuoteAccent "markdownQuoteAccent" Node Color,
    MarkdownTableHeaderBackground "markdownTableHeaderBackground" Node Color,
    MarkdownTableRule "markdownTableRule" Node Color,
    MarkdownCodeColor "markdownCodeColor" Node Color,
    MarkdownQuoteColor "markdownQuoteColor" Node Color,
    MarkdownLinkColor "markdownLinkColor" Node Color,
    MarkdownInlineCodeColor "markdownInlineCodeColor" Node Color,
    MarkdownMutedColor "markdownMutedColor" Node Color,
    DiffHeaderBackground "diffHeaderBackground" Node Color,
    DiffHeaderForeground "diffHeaderForeground" Node Color,
    DiffNoticeBackground "diffNoticeBackground" Node Color,
    DiffNoticeForeground "diffNoticeForeground" Node Color,
    DiffHunkBackground "diffHunkBackground" Node Color,
    DiffHunkForeground "diffHunkForeground" Node Color,
    DiffAddedBackground "diffAddedBackground" Node Color,
    DiffAddedEmphasisBackground "diffAddedEmphasisBackground" Node Color,
    DiffAddedForeground "diffAddedForeground" Node Color,
    DiffAddedAccent "diffAddedAccent" Node Color,
    DiffRemovedBackground "diffRemovedBackground" Node Color,
    DiffRemovedEmphasisBackground "diffRemovedEmphasisBackground" Node Color,
    DiffRemovedForeground "diffRemovedForeground" Node Color,
    DiffRemovedAccent "diffRemovedAccent" Node Color,
    DiffGutterColor "diffGutterColor" Node Color,
    GutterColor "gutterColor" Node Color,
    // Style: states
    Hover "hover" Node State,
    Focus "focus" Node State,
    FocusVisible "focusVisible" Node State,
    Active "active" Node State,
    Disabled "disabled" Node State,
    Group "group" Node Bool,
    GroupHover "groupHover" Node State,
    FocusWithin "focusWithin" Node State,
    // Style: folded by the reconciler
    First "first" Folded Style,
    Last "last" Folded Style,
    Odd "odd" Folded Style,
    Even "even" Folded Style,
    Sm "sm" Folded Style,
    Md "md" Folded Style,
    Lg "lg" Folded Style,
    Xl "xl" Folded Style,
    Xl2 "2xl" Folded Style,
    Portrait "portrait" Folded Style,
    Landscape "landscape" Folded Style,
    PointerCoarse "pointerCoarse" Folded Style,
    PointerFine "pointerFine" Folded Style,
    MotionReduce "motionReduce" Folded Style,
    MotionSafe "motionSafe" Folded Style,
    Dark "dark" Folded Style,
    // Text runs
    BaselineShift "baselineShift" Run Number,
    // Appended: wire ids of the keys above stay as they were.
    WindowBackdrop "windowBackdrop" Node Enum("none", "blur"),
    WordBreak "wordBreak" Node Enum("normal", "break-all", "keep-all"),
    OverflowWrap "overflowWrap" Node Enum("normal", "anywhere", "break-word"),
    TextIndent "textIndent" Node Number,
    TextDecorationColor "textDecorationColor" State Color,
    TextDecorationThickness "textDecorationThickness" State Mixed,
    TextUnderlineOffset "textUnderlineOffset" State Mixed,
    TextDirection "textDirection" Node Enum("ltr", "rtl"),
    Rtl "rtl" Folded Style,
    Ltr "ltr" Folded Style,
    MarginInlineStart "marginInlineStart" Folded Length,
    MarginInlineEnd "marginInlineEnd" Folded Length,
    MarginBlockStart "marginBlockStart" Folded Length,
    MarginBlockEnd "marginBlockEnd" Folded Length,
    PaddingInlineStart "paddingInlineStart" Folded Length,
    PaddingInlineEnd "paddingInlineEnd" Folded Length,
    PaddingBlockStart "paddingBlockStart" Folded Length,
    PaddingBlockEnd "paddingBlockEnd" Folded Length,
    InsetInlineStart "insetInlineStart" Folded Length,
    InsetInlineEnd "insetInlineEnd" Folded Length,
    InsetBlockStart "insetBlockStart" Folded Length,
    InsetBlockEnd "insetBlockEnd" Folded Length,
    BorderInlineStartWidth "borderInlineStartWidth" Folded Number,
    BorderInlineEndWidth "borderInlineEndWidth" Folded Number,
    BorderBlockStartWidth "borderBlockStartWidth" Folded Number,
    BorderBlockEndWidth "borderBlockEndWidth" Folded Number,
    BorderInlineStartColor "borderInlineStartColor" Folded Color,
    BorderInlineEndColor "borderInlineEndColor" Folded Color,
    BorderBlockStartColor "borderBlockStartColor" Folded Color,
    BorderBlockEndColor "borderBlockEndColor" Folded Color,
    BorderStartStartRadius "borderStartStartRadius" Folded Number,
    BorderStartEndRadius "borderStartEndRadius" Folded Number,
    BorderEndStartRadius "borderEndStartRadius" Folded Number,
    BorderEndEndRadius "borderEndEndRadius" Folded Number,
    Inactive "inactive" Node State,
    ContrastMore "contrastMore" Folded Style,
    ForcedColors "forcedColors" Folded Style,
    NotForcedColors "notForcedColors" Folded Style,
    Order "order" Node Number,
    Visibility "visibility" State Enum("visible", "hidden"),
    AutoFlow "autoFlow" Node Enum("row", "column", "dense", "row dense", "column dense"),
    GroupActive "groupActive" Node State,
}

/// Properties `motionFrom` and AnimatePresence enter/exit values take (numbers).
pub const NUMERIC_MOTION_PROPERTIES: &[&str] = &[
    "width", "height", "top", "right", "bottom", "left", "opacity", "radius",
];

/// Properties a `transition` may name (besides `all`).
pub const MOTION_PROPERTIES: &[&str] = &[
    "width",
    "height",
    "top",
    "right",
    "bottom",
    "left",
    "opacity",
    "radius",
    "background",
    "foreground",
    "borderColor",
    "boxShadow",
    "textShadow",
    "transform",
    "glass",
    "visibility",
];

/// `transition.*.easing` and `animation.easing` values.
pub const MOTION_EASINGS: &[&str] = &[
    "linear",
    "ease",
    "easeIn",
    "easeOut",
    "easeInOut",
    "spring",
    "step-start",
    "step-end",
];

/// The nested state styles native applies (`StyleValueKind::State` keys), in validation order.
pub const STATE_STYLE_KEYS: [StyleKey; 9] = [
    StyleKey::Hover,
    StyleKey::Active,
    StyleKey::Focus,
    StyleKey::FocusVisible,
    StyleKey::Disabled,
    StyleKey::GroupHover,
    StyleKey::GroupActive,
    StyleKey::FocusWithin,
    StyleKey::Inactive,
];

/// How many style keys there are.
pub const STYLE_KEY_COUNT: usize = STYLE_SCHEMA.len();

const _: () = assert!(
    STYLE_KEY_COUNT <= 256,
    "a StyleKey is one byte and a KeySet 256 bits"
);

/// The Bloom filter bits of every key (`key_bits`), computed at compile time: tarve_native's
/// `NodeStyle` looks a `StyleKey` up without hashing.
static STYLE_KEY_BITS: [u128; STYLE_KEY_COUNT] = {
    let mut bits = [0u128; STYLE_KEY_COUNT];
    let mut index = 0;
    while index < STYLE_KEY_COUNT {
        bits[index] = key_bits(STYLE_SCHEMA[index].name);
        index += 1;
    }
    bits
};

/// tarve_native's `protocol::style_key_bits` in const eval: two bits of a 128-bit Bloom filter from
/// the key's length and first and last eight bytes (little-endian). A test there keeps the two equal.
pub const fn key_bits(key: &str) -> u128 {
    const fn word(bytes: &[u8], at: usize, len: usize) -> u64 {
        let mut word = 0u64;
        let mut index = 0;
        while index < len {
            word |= (bytes[at + index] as u64) << (8 * index);
            index += 1;
        }
        word
    }
    let bytes = key.as_bytes();
    let n = bytes.len();
    let (head, tail) = if n >= 8 {
        (word(bytes, 0, 8), word(bytes, n - 8, 8))
    } else {
        let word = word(bytes, 0, n);
        (word, word)
    };
    let hash = (head ^ tail.rotate_left(29) ^ n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (1u128 << (hash >> 57)) | (1u128 << ((hash >> 50) & 127))
}

impl StyleKey {
    /// Every key, in schema order.
    pub fn all() -> impl ExactSizeIterator<Item = StyleKey> + Clone {
        STYLE_SCHEMA.iter().map(|def| def.key)
    }

    /// The key at `index` in `STYLE_SCHEMA` (its wire id).
    #[inline]
    pub const fn from_index(index: usize) -> Option<Self> {
        if index < STYLE_KEY_COUNT {
            Some(STYLE_SCHEMA[index].key)
        } else {
            None
        }
    }

    /// `from_name` in const eval: a macro checks a key name at compile time with it.
    pub const fn lookup(name: &str) -> Option<Self> {
        let mut index = 0;
        while index < STYLE_KEY_COUNT {
            if eq_str(STYLE_SCHEMA[index].name, name) {
                return Some(STYLE_SCHEMA[index].key);
            }
            index += 1;
        }
        None
    }

    /// The key's schema entry.
    #[inline]
    pub const fn def(self) -> &'static StyleKeyDef {
        &STYLE_SCHEMA[self as usize]
    }

    /// The key's JSON name.
    #[inline]
    pub const fn name(self) -> &'static str {
        STYLE_SCHEMA[self as usize].name
    }

    /// Where the key may appear.
    #[inline]
    pub const fn scope(self) -> StyleScope {
        STYLE_SCHEMA[self as usize].scope
    }

    /// The JSON shape of the key's value.
    #[inline]
    pub const fn kind(self) -> StyleValueKind {
        STYLE_SCHEMA[self as usize].kind
    }

    /// The key's Bloom filter bits, precomputed (`key_bits`).
    #[inline]
    pub fn bits(self) -> u128 {
        STYLE_KEY_BITS[self as usize]
    }

    /// The accepted strings of an `Enum` key (empty for any other kind).
    #[inline]
    pub const fn values(self) -> &'static [&'static str] {
        STYLE_SCHEMA[self as usize].values
    }

    /// Whether `value` is one of an `Enum` key's accepted strings.
    #[inline]
    pub fn accepts(self, value: &str) -> bool {
        self.values().contains(&value)
    }

    /// The index of `value` among an `Enum` key's accepted strings.
    #[inline]
    pub fn keyword(self, value: &str) -> Option<u8> {
        self.values()
            .iter()
            .position(|candidate| *candidate == value)
            .map(|index| index as u8)
    }

    /// Whether the key holds a nested style (`hover`, `dark`, …).
    #[inline]
    pub const fn is_nested(self) -> bool {
        matches!(self.kind(), StyleValueKind::State | StyleValueKind::Style)
    }
}

pub(crate) const fn eq_str(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_in_order_and_unique() {
        let mut names = std::collections::HashSet::new();
        for (index, def) in STYLE_SCHEMA.iter().enumerate() {
            assert_eq!(def.key as usize, index, "{} is out of order", def.name);
            assert!(names.insert(def.name), "{} is listed twice", def.name);
            assert_eq!(StyleKey::from_name(def.name), Some(def.key));
            assert_eq!(StyleKey::lookup(def.name), Some(def.key));
            assert_eq!(StyleKey::from_index(index), Some(def.key));
            assert_eq!(
                def.kind == StyleValueKind::Enum,
                !def.values.is_empty(),
                "{}: only Enum keys list values",
                def.name
            );
            for (position, value) in def.values.iter().enumerate() {
                assert_eq!(def.key.keyword(value), Some(position as u8));
            }
        }
        assert_eq!(StyleKey::lookup("notAStyleKey"), None);
        assert_eq!(StyleKey::from_index(STYLE_KEY_COUNT), None);
    }

    #[test]
    fn state_and_motion_lists_name_schema_keys() {
        let states: Vec<_> = StyleKey::all()
            .filter(|key| key.kind() == StyleValueKind::State)
            .collect();
        assert_eq!(states.len(), STATE_STYLE_KEYS.len());
        assert!(STATE_STYLE_KEYS.iter().all(|key| states.contains(key)));
        for property in MOTION_PROPERTIES {
            let key = StyleKey::from_name(property).expect(property);
            assert!(
                matches!(key.scope(), StyleScope::State | StyleScope::Node),
                "{property}"
            );
        }
        assert!(
            NUMERIC_MOTION_PROPERTIES
                .iter()
                .all(|property| MOTION_PROPERTIES.contains(property))
        );
    }
}
