//! Host keys: what TSX style objects hold beyond the native schema, which the runtime resolves
//! into native keys and props before native gets the style. They come from the TSX style type
//! (`IntrinsicStyle`, packages/core/src/jsx-runtime.ts) and from what the Svelte renderer's CSS
//! writes (packages/svelte/src/css.ts) and its renderer reads: `inline`, `content`, `objectFit`,
//! `overflowX`/`overflowY`, `backgroundImage`/`backgroundSize`, `appearance`, `accentColor`,
//! `trackColor`, `writingMode` and the `animation-*` longhands. Values native has no form for stay
//! strings under their schema key (`overflow: "auto"`, `position: "static"`, a CSS `animation`
//! shorthand) and resolve here too.
//!
//! A `Style` keeps host keys in its key set above the schema's indexes, so a schema key's lookup
//! never sees them (`Style::get_host`, `Style::set_host`). The functions below are the runtime's,
//! each ported from the TypeScript its doc names.
//!
//! # What the runtime calls, in order, for one node
//!
//! 1. `classes::fold_variants` first, so that a variant's host keys (`md:overflow-x-auto`) are the
//!    node's before anything reads them.
//! 2. For a style from CSS (`css::parse_style`): `css_animation` (start the returned animation with
//!    `element.animate`, its frames from `animation_frames`), then `settled` (`position: static`).
//! 3. `background_image` (put the returned layer, an image element, first among the children) and
//!    `inline_level` (with the parent's display, `textAlign` and direction).
//! 4. By element: a `div` through `div_overflow` (an axis makes it a `Scroll` with that
//!    `orientation`); an element of `SCROLLING_BLOCKS` through `block_overflow` (a `Scroll` variant:
//!    a `div` of `outer`, itself through `div_overflow`, around the element with `content`); an
//!    image's `fit` prop from `image_fit` unless it has one; a range input through `range_style`.
//!    `content_text` gives `::before`/`::after` text where the runtime builds generated content.
//! 5. `theme::resolve_theme_style`: after the steps above, which may write CSS text it resolves
//!    (`background_image`'s gradient, `range_style`'s colours).
//! 6. `Style::without_host`: native gets no host key. A schema key's value native has no form for
//!    (`overflow: "auto"` on an element step 4 does not turn into a scroll area) goes as it is, as
//!    from TSX.
//!
//! Each step gives back the style it got (the same pointer) when it has nothing to do.
use crate::css::{apply::camel, commas};
use crate::schema::eq_str;
use crate::{Rgba, STYLE_KEY_COUNT, Shared, Sides, Style, StyleKey, StyleValue};

macro_rules! host_keys {
    ($($variant:ident $name:literal,)*) => {
        /// A key of TSX style objects outside the native schema (see the module).
        #[repr(u8)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum HostKey {
            $($variant,)*
        }

        impl HostKey {
            /// Every host key, in order.
            pub const ALL: [HostKey; HOST_KEY_COUNT] = [$(HostKey::$variant,)*];
            const NAMES: [&'static str; HOST_KEY_COUNT] = [$($name,)*];
        }

        /// How many host keys there are.
        pub const HOST_KEY_COUNT: usize = [$($name,)*].len();
    };
}

host_keys! {
    Inline "inline",
    Content "content",
    ObjectFit "objectFit",
    OverflowX "overflowX",
    OverflowY "overflowY",
    BackgroundImage "backgroundImage",
    BackgroundSize "backgroundSize",
    Appearance "appearance",
    AccentColor "accentColor",
    TrackColor "trackColor",
    WritingMode "writingMode",
    AnimationName "animationName",
    AnimationDuration "animationDuration",
    AnimationDelay "animationDelay",
    AnimationIterationCount "animationIterationCount",
    AnimationDirection "animationDirection",
    AnimationFillMode "animationFillMode",
    AnimationTimingFunction "animationTimingFunction",
}

impl HostKey {
    /// The camelCase name a TSX style object writes.
    #[inline]
    pub const fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    /// The key named `name`, in const eval (`style!` checks names at compile time with it).
    pub const fn lookup(name: &str) -> Option<HostKey> {
        let mut index = 0;
        while index < HOST_KEY_COUNT {
            if eq_str(Self::NAMES[index], name) {
                return Some(Self::ALL[index]);
            }
            index += 1;
        }
        None
    }

    /// The key named `name`.
    pub fn from_name(name: &str) -> Option<HostKey> {
        Self::lookup(name)
    }

    /// The key's bit in a `KeySet`: above every schema key's.
    #[inline]
    pub(crate) const fn index(self) -> usize {
        STYLE_KEY_COUNT + self as usize
    }

    /// The key at bit `index` of a `KeySet`.
    #[inline]
    pub(crate) const fn from_index(index: usize) -> Option<HostKey> {
        if index >= STYLE_KEY_COUNT && index < STYLE_KEY_COUNT + HOST_KEY_COUNT {
            Some(Self::ALL[index - STYLE_KEY_COUNT])
        } else {
            None
        }
    }
}

/// A key a style object may hold: the schema's or a host key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnyKey {
    Style(StyleKey),
    Host(HostKey),
}

impl AnyKey {
    /// The key named `name`, in const eval.
    pub const fn lookup(name: &str) -> Option<AnyKey> {
        match StyleKey::lookup(name) {
            Some(key) => Some(AnyKey::Style(key)),
            None => match HostKey::lookup(name) {
                Some(key) => Some(AnyKey::Host(key)),
                None => None,
            },
        }
    }

    /// The key named `name`.
    pub fn from_name(name: &str) -> Option<AnyKey> {
        StyleKey::from_name(name)
            .map(AnyKey::Style)
            .or_else(|| HostKey::from_name(name).map(AnyKey::Host))
    }

    /// The camelCase name.
    pub const fn name(self) -> &'static str {
        match self {
            AnyKey::Style(key) => key.name(),
            AnyKey::Host(key) => key.name(),
        }
    }

    /// The key's bit in a `KeySet`.
    #[inline]
    pub(crate) const fn index(self) -> usize {
        match self {
            AnyKey::Style(key) => key as usize,
            AnyKey::Host(key) => key.index(),
        }
    }
}

impl From<StyleKey> for AnyKey {
    fn from(key: StyleKey) -> Self {
        AnyKey::Style(key)
    }
}

impl From<HostKey> for AnyKey {
    fn from(key: HostKey) -> Self {
        AnyKey::Host(key)
    }
}

/// The host keys no step of the Rust runtime resolves (they come from the Svelte renderer's CSS;
/// TSX's style type has none of them), each with what Tarve's markup writes instead. `tarve`'s
/// `view!` and `style!` refuse them at compile time, rather than let `Style::without_host` drop
/// them unseen.
pub const MARKUP_REFUSALS: [(HostKey, &str); 10] = [
    (HostKey::Content, CONTENT),
    (HostKey::BackgroundImage, BACKGROUND_IMAGE),
    (HostKey::BackgroundSize, BACKGROUND_IMAGE),
    (HostKey::AnimationName, ANIMATION),
    (HostKey::AnimationDuration, ANIMATION),
    (HostKey::AnimationDelay, ANIMATION),
    (HostKey::AnimationIterationCount, ANIMATION),
    (HostKey::AnimationDirection, ANIMATION),
    (HostKey::AnimationFillMode, ANIMATION),
    (HostKey::AnimationTimingFunction, ANIMATION),
];

const CONTENT: &str = "Tarve has no generated content: write the text as a child";
const BACKGROUND_IMAGE: &str = "Tarve draws no background image: put an `<Image fit=\"cover\">` first in the box, placed over it (`position: \"absolute\"`, `top: 0`, `left: 0`, `width: \"100%\"`, `height: \"100%\"`), or a gradient in `background`";
const ANIMATION: &str = "Tarve runs no CSS animation: use the `animation` key's object (`animation: { from: { opacity: 0 }, to: { opacity: 1 }, duration: 300, iterations: \"infinite\" }`), `spin` (`animate-spin`), or `transition`";

impl HostKey {
    /// What markup writes instead of this key, when no step of the Rust runtime resolves it
    /// (`MARKUP_REFUSALS`).
    pub const fn markup_refusal(self) -> Option<&'static str> {
        let mut index = 0;
        while index < MARKUP_REFUSALS.len() {
            if MARKUP_REFUSALS[index].0 as u8 == self as u8 {
                return Some(MARKUP_REFUSALS[index].1);
            }
            index += 1;
        }
        None
    }
}

/// What markup writes instead of `value` under schema key `key`, when only a step the Rust
/// runtime does not run reads it: an `animation` as CSS text (`css_animation`).
pub fn markup_value_refusal(key: StyleKey, value: &StyleValue) -> Option<&'static str> {
    match key {
        StyleKey::Animation if value.as_str().is_some() => Some(ANIMATION),
        _ => None,
    }
}

/// The first key of `style` (or of one of its state styles) markup refuses: its camelCase name and
/// what to write instead (`HostKey::markup_refusal`, `markup_value_refusal`).
pub fn markup_refusal(style: &Style) -> Option<(&'static str, &'static str)> {
    if let Some((key, why)) = style
        .host_iter()
        .find_map(|(key, _)| key.markup_refusal().map(|why| (key, why)))
    {
        return Some((key.name(), why));
    }
    style.iter().find_map(|(key, value)| match value {
        StyleValue::Style(inner) => markup_refusal(inner),
        value => markup_value_refusal(key, value).map(|why| (key.name(), why)),
    })
}

/// The text of a keyword or string value.
fn text(value: Option<&StyleValue>, key: StyleKey) -> Option<&str> {
    let value = value?;
    value.keyword(key).or_else(|| value.as_str())
}

/// Whether an `overflow` value scrolls (intrinsics.ts `scrolls`).
pub fn scrolls(value: Option<&StyleValue>) -> bool {
    matches!(text(value, StyleKey::Overflow), Some("auto" | "scroll"))
}

/// The axes a scroll container scrolls along: a `Scroll`'s `orientation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
    Both,
}

impl ScrollAxis {
    /// The `orientation` prop's value.
    pub const fn name(self) -> &'static str {
        match self {
            ScrollAxis::Vertical => "vertical",
            ScrollAxis::Horizontal => "horizontal",
            ScrollAxis::Both => "both",
        }
    }
}

fn without_overflow(style: &Style) -> Style {
    let mut rest = style.clone();
    rest.remove(StyleKey::Overflow);
    rest.remove_host(HostKey::OverflowX);
    rest.remove_host(HostKey::OverflowY);
    rest
}

/// `overflowX` and `overflowY` that do not scroll as one `overflow`.
fn collapsed(x: Option<&str>, y: Option<&str>) -> &'static str {
    if x.unwrap_or("visible") == "visible" && y.unwrap_or("visible") == "visible" {
        "visible"
    } else {
        "hidden"
    }
}

/// What a `<div>`'s overflow makes it (intrinsics.ts `expandIntrinsic`, its `div` branch). With an
/// axis, a `Scroll` along it with the style returned: overflow keys gone, and a `display: flex` div
/// without a direction still lays a row. Without one, the div with `overflowX`/`overflowY`
/// collapsed into `overflow` (the same style when it has neither). `overflow` scrolls vertically;
/// `overflowX` adds the horizontal axis.
pub fn div_overflow(style: &Style) -> (Option<ScrollAxis>, Style) {
    let overflow = style.get(StyleKey::Overflow);
    let explicit_x = style.get_host(HostKey::OverflowX);
    let x = match explicit_x {
        Some(x) => text(Some(x), StyleKey::Overflow),
        None if scrolls(overflow) => Some("visible"),
        None => text(overflow, StyleKey::Overflow),
    };
    let y = text(
        style.get_host(HostKey::OverflowY).or(overflow),
        StyleKey::Overflow,
    );
    let (along_x, along_y) = (
        matches!(x, Some("auto" | "scroll")),
        matches!(y, Some("auto" | "scroll")),
    );
    if along_x || along_y {
        let mut rest = without_overflow(style);
        if text(rest.get(StyleKey::Display), StyleKey::Display) == Some("flex")
            && !rest.contains(StyleKey::Direction)
        {
            rest.set(StyleKey::Direction, "row");
        }
        let axis = match (along_x, along_y) {
            (true, true) => ScrollAxis::Both,
            (true, false) => ScrollAxis::Horizontal,
            _ => ScrollAxis::Vertical,
        };
        return (Some(axis), rest);
    }
    if explicit_x.is_some()
        || (style.contains_host(HostKey::OverflowY) && y != text(overflow, StyleKey::Overflow))
    {
        let mut rest = without_overflow(style);
        rest.set(StyleKey::Overflow, collapsed(x, y));
        return (None, rest);
    }
    // An `overflowY` equal to `overflow` says nothing more.
    let mut rest = style.clone();
    rest.remove_host(HostKey::OverflowY);
    (None, rest)
}

/// Block elements that compile to no `div` (intrinsics.ts `SCROLLING_BLOCKS`): a `div` around one
/// is its scroll container.
pub const SCROLLING_BLOCKS: [&str; 17] = [
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "pre",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "details",
    "table",
];

/// What overflow makes of an element of `SCROLLING_BLOCKS` (intrinsics.ts `expandIntrinsic`).
#[derive(Clone, Debug, PartialEq)]
pub enum BlockOverflow {
    /// It scrolls: a `div` of `outer` (its box, overflow keys kept, which `div_overflow` turns into
    /// the scroll container) around the element with `content` (intrinsics.ts `scrollBox`).
    Scroll { outer: Style, content: Style },
    /// It clips or shows: its own style, `overflowX`/`overflowY` collapsed into `overflow` (the same
    /// style when it has neither).
    Style(Style),
}

/// `style` of an element of `SCROLLING_BLOCKS` as its overflow makes it.
pub fn block_overflow(style: &Style) -> BlockOverflow {
    let overflow = style.get(StyleKey::Overflow);
    let (x, y) = (
        style.get_host(HostKey::OverflowX),
        style.get_host(HostKey::OverflowY),
    );
    if scrolls(overflow) || scrolls(x) || scrolls(y) {
        let (outer, content) = divide_scroll_style(style);
        return BlockOverflow::Scroll { outer, content };
    }
    if x.is_none() && y.is_none() {
        return BlockOverflow::Style(style.clone());
    }
    let (x, y) = (
        text(x.or(overflow), StyleKey::Overflow),
        text(y.or(overflow), StyleKey::Overflow),
    );
    let mut rest = without_overflow(style);
    rest.set(StyleKey::Overflow, collapsed(x, y));
    BlockOverflow::Style(rest)
}

/// What a scroll container's style gives the content it lays out (intrinsics.ts `SCROLL_CONTENT`).
const SCROLL_CONTENT: &[&str] = &[
    "display",
    "direction",
    "wrap",
    "gap",
    "rowGap",
    "columnGap",
    "align",
    "alignContent",
    "justify",
    "justifyItems",
    "columns",
    "rows",
    "autoRows",
    "autoColumns",
    "autoFlow",
    "foreground",
    "fontSize",
    "fontWeight",
    "fontFamily",
    "fontStyle",
    "fontVariantNumeric",
    "fontFeatureSettings",
    "letterSpacing",
    "wordSpacing",
    "tabSize",
    "lineHeight",
    "lineClamp",
    "whiteSpace",
    "wordBreak",
    "overflowWrap",
    "textAlign",
    "textIndent",
    "textTransform",
    "textOverflow",
    "textShadow",
    "textDirection",
    "textDecoration",
    "textDecorationStyle",
    "textDecorationColor",
    "textDecorationThickness",
    "textUnderlineOffset",
    "strokeWidth",
];
/// States the box is in: the content's text takes their colour too (intrinsics.ts `STATE_STYLES`).
const STATE_STYLES: &[&str] = &[
    "hover",
    "focus",
    "focusVisible",
    "active",
    "disabled",
    "groupHover",
    "groupActive",
    "focusWithin",
    "inactive",
];
/// Styles for a theme or window that divide as the element's own (intrinsics.ts `NESTED_STYLES`, beside the states).
const NESTED_STYLES: &[&str] = &[
    "dark",
    "contrastMore",
    "forcedColors",
    "notForcedColors",
    "rtl",
    "ltr",
    "sm",
    "md",
    "lg",
    "xl",
    "2xl",
    "portrait",
    "landscape",
    "pointerCoarse",
    "pointerFine",
    "motionReduce",
    "motionSafe",
];

/// `style` divided between a scroll container's box and the content it scrolls (intrinsics.ts
/// `divideStyle`): the content takes layout and text keys, the box the rest and its padding (the
/// content's padding becomes 0), both the transition; state styles stay whole on the box.
pub fn divide_scroll_style(style: &Style) -> (Style, Style) {
    let (mut outer, mut inner) = (Style::new(), Style::new());
    for (key, value) in style.iter() {
        let name = key.name();
        let state = STATE_STYLES.contains(&name);
        match value {
            StyleValue::Style(nested) if state || NESTED_STYLES.contains(&name) => {
                let (box_part, content_part) = divide_scroll_style(nested);
                if state {
                    outer.put(key, value.clone());
                } else if !box_part.is_empty() {
                    outer.put(key, StyleValue::Style(box_part));
                }
                if !content_part.is_empty() {
                    inner.put(key, StyleValue::Style(content_part));
                }
            }
            _ if key == StyleKey::Transition => {
                outer.put(key, value.clone());
                inner.put(key, value.clone());
            }
            _ if SCROLL_CONTENT.contains(&name)
                && !(key == StyleKey::Display && text(Some(value), key) == Some("none")) =>
            {
                inner.put(key, value.clone());
            }
            _ => {
                outer.put(key, value.clone());
                if name.starts_with("padding") {
                    inner.put(key, zero_padding(value));
                }
            }
        }
    }
    for (key, value) in style.host_iter() {
        outer.put(key, value.clone());
    }
    (outer, inner)
}

/// A padding value with each side it sets at 0.
fn zero_padding(value: &StyleValue) -> StyleValue {
    let zero = |side: &Option<StyleValue>| side.as_ref().map(|_| StyleValue::Number(0.0));
    match value {
        StyleValue::Sides(sides) => StyleValue::Sides(Shared::new(Sides {
            top: zero(&sides.top),
            right: zero(&sides.right),
            bottom: zero(&sides.bottom),
            left: zero(&sides.left),
        })),
        _ => StyleValue::Number(0.0),
    }
}

/// An `<img>`'s fit from its `objectFit` (intrinsics.ts, the `img` branch), `scale-down` as
/// `contain`; a `fit` prop wins over it.
pub fn image_fit(style: &Style) -> Option<&str> {
    let fit = style.get_host(HostKey::ObjectFit)?.as_str()?;
    Some(if fit == "scale-down" { "contain" } else { fit })
}

/// The parent an inline-level box sits in, as `inline_level` reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineParent<'a> {
    /// A text container (render.ts `TEXT_CONTAINERS`: `p`, `span`, `label`, phrasing elements…),
    /// whose line already sizes each box to its content.
    pub text_container: bool,
    /// Its display: a `flex` or `grid` parent makes the box an item like any other.
    pub display: Option<&'a str>,
    /// Its `textAlign`, which places the box on the line.
    pub text_align: Option<&'a str>,
    /// Whether it lays out right to left (its own or inherited direction).
    pub rtl: bool,
}

/// An inline-level box (`inline: true` or `"block"`: CSS `inline-block`, `inline-flex`) as its
/// parent lays it out (render.ts `inlineLevel`): in a block it shrinks to its content and sits
/// where the line's `textAlign` puts it (`alignSelf`); in a text container or a flex or grid parent
/// it is a box like any other. The style comes back without `inline` (as itself without one).
pub fn inline_level(style: &Style, parent: Option<&InlineParent<'_>>) -> Style {
    let Some(inline) = style.get_host(HostKey::Inline) else {
        return style.clone();
    };
    let set = !matches!(inline, StyleValue::Bool(false) | StyleValue::Null)
        && inline.as_str() != Some("");
    let mut rest = style.clone();
    rest.remove_host(HostKey::Inline);
    if !set
        || rest.contains(StyleKey::AlignSelf)
        || text(rest.get(StyleKey::Position), StyleKey::Position) == Some("absolute")
    {
        return rest;
    }
    let Some(parent) = parent else { return rest };
    if parent.text_container || matches!(parent.display, Some("flex" | "grid")) {
        return rest;
    }
    let align = parent.text_align;
    // The column's start and end follow its direction; `left` and `right` stay where they are.
    let end = align == Some("end")
        || (matches!(align, Some("left" | "right")) && (align == Some("right")) != parent.rtl);
    rest.set(
        StyleKey::AlignSelf,
        if align == Some("center") {
            "center"
        } else if end {
            "end"
        } else {
            "start"
        },
    );
    rest
}

/// The text a `content` value generates: its strings (CSS escapes read) and `attr()`s joined
/// (css.ts `contentText`); `None` for `none` and `normal`. `attribute` reads the element's.
pub fn content_text(value: &str, attribute: impl Fn(&str) -> Option<String>) -> Option<String> {
    let text = value.trim();
    if text == "none" || text == "normal" {
        return None;
    }
    let mut out = String::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        if (first == '"' || first == '\'')
            && let Some(len) = quoted_len(rest, first)
        {
            out.push_str(&unescape(&rest[1..len - 1]));
            at += len;
            continue;
        }
        if let Some((name, len)) = attr_call(rest) {
            out.push_str(&attribute(name).unwrap_or_default());
            at += len;
            continue;
        }
        at += first.len_utf8();
    }
    Some(out)
}

/// The length of the quoted string `text` starts with, its quotes in; `None` when unclosed.
fn quoted_len(text: &str, quote: char) -> Option<usize> {
    let mut chars = text.char_indices().skip(1);
    while let Some((index, char)) = chars.next() {
        match char {
            '\\' => {
                chars.next()?;
            }
            _ if char == quote => return Some(index + 1),
            _ => {}
        }
    }
    None
}

/// `attr( name )` at the start of `text`: the name and the call's length.
fn attr_call(text: &str) -> Option<(&str, usize)> {
    let inner = text.strip_prefix("attr(")?;
    let start = inner.len() - inner.trim_start().len();
    let name_len = inner[start..]
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(inner.len() - start);
    if name_len == 0 {
        return None;
    }
    let after = &inner[start + name_len..];
    let close = after.len() - after.trim_start().len();
    after[close..].starts_with(')').then(|| {
        (
            &inner[start..start + name_len],
            5 + start + name_len + close + 1,
        )
    })
}

/// A CSS string's escapes read: `\26 ` is a code point, `\"` the character.
fn unescape(text: &str) -> String {
    // Hex escapes first, then the rest, as css.ts reads them.
    let mut hex = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(char) = chars.next() {
        let digits: String = if char == '\\' {
            let mut digits = String::new();
            while digits.len() < 6
                && let Some(next) = chars.peek().filter(|next| next.is_ascii_hexdigit())
            {
                digits.push(*next);
                chars.next();
            }
            digits
        } else {
            String::new()
        };
        if digits.is_empty() {
            hex.push(char);
            continue;
        }
        hex.push(
            u32::from_str_radix(&digits, 16)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or(char::REPLACEMENT_CHARACTER),
        );
        chars.next_if(|next| next.is_whitespace());
    }
    let mut out = String::with_capacity(hex.len());
    let mut chars = hex.chars();
    while let Some(char) = chars.next() {
        match (char, char == '\\') {
            (_, true) => match chars.next() {
                Some(next) => out.push(next),
                None => out.push('\\'),
            },
            (char, false) => out.push(char),
        }
    }
    out
}

/// The image a `backgroundImage: url(…)` draws under the box's children (render.ts
/// `backgroundImage`).
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundLayer {
    pub url: String,
    /// `cover` (the default), `contain`, or `fill` for a `100% 100%` size.
    pub fit: &'static str,
    /// The image's style: absolute over the whole box, under its children, with the box's radius.
    pub style: Style,
}

/// `style` without its background host keys, and the image layer to put first among the box's
/// children (render.ts `backgroundImage`). A gradient layer becomes the box's `background` where it
/// has none; with an image the box is `relative` (unless positioned). The same style without them.
pub fn background_image(style: &Style) -> (Style, Option<BackgroundLayer>) {
    let (image, size) = (
        style.get_host(HostKey::BackgroundImage),
        style.get_host(HostKey::BackgroundSize),
    );
    if image.is_none() && size.is_none() {
        return (style.clone(), None);
    }
    let mut rest = style.clone();
    rest.remove_host(HostKey::BackgroundImage);
    rest.remove_host(HostKey::BackgroundSize);
    let Some(image) = image
        .and_then(StyleValue::as_str)
        .filter(|image| image.trim() != "none")
    else {
        return (rest, None);
    };
    let layers = commas(image);
    let url = layers
        .iter()
        .find_map(|layer| url_of(layer).filter(|url| !url.is_empty()));
    if let Some(gradient) = layers.iter().find(|layer| layer.contains("gradient("))
        && !rest.contains(StyleKey::Background)
    {
        rest.set(StyleKey::Background, *gradient);
    }
    let Some(url) = url else { return (rest, None) };
    let size = size.and_then(StyleValue::as_str).unwrap_or("");
    let fill = size.strip_prefix("100%").is_some_and(|tail| {
        tail.is_empty() || (tail.trim_start().len() < tail.len() && tail.trim_start() == "100%")
    });
    let fit = if size == "contain" {
        "contain"
    } else if fill {
        "fill"
    } else {
        "cover"
    };
    if matches!(
        text(rest.get(StyleKey::Position), StyleKey::Position),
        None | Some("static")
    ) {
        rest.set(StyleKey::Position, "relative");
    }
    let mut layer = Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 0)
        .with(StyleKey::Right, 0)
        .with(StyleKey::Bottom, 0)
        .with(StyleKey::Left, 0)
        .with(StyleKey::Width, "100%")
        .with(StyleKey::Height, "100%")
        .with(StyleKey::PointerEvents, "none");
    if let Some(radius) = rest.get(StyleKey::Radius) {
        layer.set(StyleKey::Radius, radius.clone());
    }
    (
        rest,
        Some(BackgroundLayer {
            url: url.to_owned(),
            fit,
            style: layer,
        }),
    )
}

/// The address of a `url(…)` layer, its quotes taken off.
fn url_of(layer: &str) -> Option<&str> {
    let inner = layer.strip_prefix("url(")?.strip_suffix(')')?.trim();
    for quote in ['"', '\''] {
        if inner.len() >= 2 && inner.starts_with(quote) && inner.ends_with(quote) {
            return Some(&inner[1..inner.len() - 1]);
        }
    }
    Some(inner)
}

/// The state styles `settled` looks at (css.ts `STATES`).
const SETTLED_STATES: [StyleKey; 7] = [
    StyleKey::Hover,
    StyleKey::Focus,
    StyleKey::FocusVisible,
    StyleKey::Active,
    StyleKey::FocusWithin,
    StyleKey::GroupHover,
    StyleKey::GroupActive,
];
/// The offsets `position: static` takes away (css.ts `OFFSETS`).
const OFFSETS: [StyleKey; 8] = [
    StyleKey::Top,
    StyleKey::Right,
    StyleKey::Bottom,
    StyleKey::Left,
    StyleKey::InsetInlineStart,
    StyleKey::InsetInlineEnd,
    StyleKey::InsetBlockStart,
    StyleKey::InsetBlockEnd,
];

fn is_static(style: &Style) -> bool {
    text(style.get(StyleKey::Position), StyleKey::Position) == Some("static")
}

/// A `position: static` style without its position and offsets (css.ts `inFlow`).
fn in_flow(style: &Style) -> Style {
    let mut out = style.clone();
    out.remove(StyleKey::Position);
    for key in OFFSETS {
        out.remove(key);
    }
    out
}

fn without_states(style: &Style) -> Style {
    let mut out = style.clone();
    for key in SETTLED_STATES {
        out.remove(key);
    }
    out
}

/// What a state takes back of a key the element's own style has, among those `in_flow` drops
/// (css.ts `TAKEN_BACK`).
fn taken_back(key: StyleKey) -> Option<StyleValue> {
    match key {
        StyleKey::Position => StyleKey::Position
            .keyword("relative")
            .map(StyleValue::Keyword),
        StyleKey::Top | StyleKey::Right | StyleKey::Bottom | StyleKey::Left => {
            Some(StyleValue::Auto)
        }
        _ => None,
    }
}

/// The keys of `full` that `style` has otherwise, and those it has that `full` takes back (css.ts
/// `difference`); `None` when none.
fn difference(full: &Style, style: &Style) -> Option<Style> {
    let mut out = Style::new();
    for (key, value) in full.iter() {
        if style.get(key) != Some(value) {
            out.put(key, value.clone());
        }
    }
    for (key, value) in full.host_iter() {
        if style.get_host(key) != Some(value) {
            out.put(key, value.clone());
        }
    }
    for (key, value) in style.iter() {
        if !full.contains(key)
            && let Some(back) = taken_back(key).filter(|back| back != value)
        {
            out.put(key, back);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// `style` once its cascade ended (css.ts `settled`): `position: static` takes the offsets away,
/// in the state styles that change either too. A style that is not static and has no static
/// state comes back as itself.
pub fn settled(style: &Style) -> Style {
    let still = is_static(style);
    let mut out = if still { in_flow(style) } else { style.clone() };
    for key in SETTLED_STATES {
        let Some(StyleValue::Style(state)) = style.get(key) else {
            continue;
        };
        if !still && !is_static(state) {
            continue;
        }
        let full = without_states(style).overlay(state);
        let placed = if is_static(&full) {
            in_flow(&full)
        } else {
            full
        };
        match difference(&placed, &without_states(&out)) {
            Some(only) => out.set(key, only),
            None => {
                out.remove(key);
            }
        }
    }
    out.current_of(style)
}

/// A CSS animation's timing, as Web Animations takes it (css.ts `parseAnimation`).
#[derive(Clone, Debug, PartialEq)]
pub struct CssAnimation {
    /// The `@keyframes` it runs.
    pub name: String,
    /// In ms.
    pub duration: f64,
    /// In ms.
    pub delay: f64,
    /// `f64::INFINITY` for `infinite`.
    pub iterations: f64,
    pub direction: String,
    pub fill: String,
    pub easing: String,
}

/// A CSS time in ms (`1s`, `250ms`).
fn time(text: &str) -> Option<f64> {
    let (number, scale) = match text.strip_suffix("ms") {
        Some(number) => (number, 1.0),
        None => (text.strip_suffix('s')?, 1000.0),
    };
    plain_number(number.strip_prefix('-').unwrap_or(number))?;
    number.parse::<f64>().ok().map(|value| value * scale)
}

/// `\d*\.?\d+`: digits with at most one point, a digit last.
fn plain_number(text: &str) -> Option<f64> {
    let (whole, fraction) = text.split_once('.').unwrap_or(("", text));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    (digits(whole) && !fraction.is_empty() && digits(fraction))
        .then(|| text.parse().ok())
        .flatten()
}

fn easing(part: &str) -> bool {
    matches!(
        part,
        "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end"
    ) || ["cubic-bezier(", "steps(", "linear("]
        .iter()
        .any(|start| part.starts_with(start) && part.ends_with(')'))
}

/// The parts of an animation (`[\w-]+\([^)]*\)|\S+`): words, and functions with their arguments.
fn animation_parts(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let word = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(rest.len());
        let call = (word > 0 && rest[word..].starts_with('('))
            .then(|| rest[word..].find(')').map(|close| word + close + 1))
            .flatten();
        let len = call.unwrap_or_else(|| rest.find(char::is_whitespace).unwrap_or(rest.len()));
        parts.push(&rest[..len]);
        rest = rest[len..].trim_start();
    }
    parts
}

/// The CSS animation `style` runs and the style without its animation keys (css.ts
/// `applyCssAnimation`): the `animation` shorthand when it is CSS text (an object is Tarve's own
/// animation, which stays), and the `animation-*` longhands over it. `None` without a name or with
/// `none`. The same style when it has none of these keys.
pub fn css_animation(style: &Style) -> (Style, Option<CssAnimation>) {
    const LONGHANDS: [HostKey; 7] = [
        HostKey::AnimationName,
        HostKey::AnimationDuration,
        HostKey::AnimationDelay,
        HostKey::AnimationIterationCount,
        HostKey::AnimationDirection,
        HostKey::AnimationFillMode,
        HostKey::AnimationTimingFunction,
    ];
    let shorthand = style.get(StyleKey::Animation).and_then(StyleValue::as_str);
    if shorthand.is_none() && !LONGHANDS.iter().any(|key| style.contains_host(*key)) {
        return (style.clone(), None);
    }
    let first = shorthand.map_or("", |text| commas(text).first().copied().unwrap_or(""));
    let mut name = style
        .get_host(HostKey::AnimationName)
        .and_then(StyleValue::as_str)
        .unwrap_or("")
        .to_owned();
    let mut times = Vec::new();
    let (mut iterations, mut direction, mut fill, mut timing) = (1.0, "normal", "none", "ease");
    for part in animation_parts(first) {
        if let Some(ms) = time(part) {
            times.push(ms);
        } else if part == "infinite" {
            iterations = f64::INFINITY;
        } else if let Some(count) = plain_number(part) {
            iterations = count;
        } else if matches!(
            part,
            "normal" | "reverse" | "alternate" | "alternate-reverse"
        ) {
            direction = part;
        } else if matches!(part, "none" | "forwards" | "backwards" | "both") {
            fill = part;
        } else if easing(part) {
            timing = part;
        } else if !matches!(part, "running" | "paused" | "none") {
            name = part.to_owned();
        }
    }
    let read = |key: HostKey| -> Option<String> {
        match style.get_host(key)? {
            StyleValue::Str(text) => Some(text.to_string()),
            StyleValue::Number(number) => Some(crate::js_number(*number)),
            _ => None,
        }
    };
    if let Some(count) = read(HostKey::AnimationIterationCount).filter(|count| !count.is_empty()) {
        iterations = if count == "infinite" {
            f64::INFINITY
        } else {
            count.trim().parse().unwrap_or(f64::NAN)
        };
    }
    let text_or = |key: HostKey, fallback: &str| {
        read(key)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| fallback.to_owned())
    };
    let mut rest = style.clone();
    if shorthand.is_some() {
        rest.remove(StyleKey::Animation);
    }
    for key in LONGHANDS {
        rest.remove_host(key);
    }
    if name.is_empty() || name == "none" {
        return (rest, None);
    }
    let timed = |key: HostKey| read(key).as_deref().and_then(time);
    let animation = CssAnimation {
        name,
        duration: timed(HostKey::AnimationDuration)
            .or_else(|| times.first().copied())
            .unwrap_or(0.0),
        delay: timed(HostKey::AnimationDelay)
            .or_else(|| times.get(1).copied())
            .unwrap_or(0.0),
        iterations,
        direction: text_or(HostKey::AnimationDirection, direction),
        fill: text_or(HostKey::AnimationFillMode, fill),
        easing: text_or(HostKey::AnimationTimingFunction, timing),
    };
    (rest, Some(animation))
}

/// One `@keyframes` frame: its offset (0 to 1) and declarations.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub offset: f64,
    /// Property and value: kebab-case as a rule writes them, camelCase in `animation_frames`.
    pub declarations: Vec<(String, String)>,
}

/// The frames `element.animate` takes for `frames` (css.ts `applyCssAnimation`): names camelCase;
/// a missing 0% or 100% frame is implicit and takes the element's own value of each property the
/// frames animate (`declared`, by kebab-case name; none, no implicit frame); in offset order.
pub fn animation_frames(
    frames: &[Keyframe],
    declared: impl Fn(&str) -> Option<String>,
) -> Vec<Keyframe> {
    // An object's key: a later value replaces an earlier one in its place.
    fn assign(object: &mut Vec<(String, String)>, name: String, value: String) {
        match object.iter_mut().find(|(existing, _)| *existing == name) {
            Some(entry) => entry.1 = value,
            None => object.push((name, value)),
        }
    }
    let mut out: Vec<Keyframe> = frames
        .iter()
        .map(|frame| {
            let mut declarations = Vec::new();
            for (name, value) in &frame.declarations {
                assign(&mut declarations, camel(name), value.clone());
            }
            Keyframe {
                offset: frame.offset,
                declarations,
            }
        })
        .collect();
    for offset in [0.0, 1.0] {
        if frames
            .iter()
            .any(|frame| frame.offset.total_cmp(&offset).is_eq())
        {
            continue;
        }
        let mut implicit: Vec<(String, String)> = Vec::new();
        for (name, _) in frames.iter().flat_map(|frame| &frame.declarations) {
            if let Some(own) = declared(name) {
                assign(&mut implicit, camel(name), own);
            }
        }
        if !implicit.is_empty() {
            out.push(Keyframe {
                offset,
                declarations: implicit,
            });
        }
    }
    out.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    out
}

/// A range input's style as its slider paints it (html-elements.ts `rangeStyle`): `accentColor`
/// is the fill and the thumb's ring, `appearance: none` drops the native track and fill (the
/// element's own background shows), `trackColor` is the track (`borderColor`). With whether its
/// `writingMode` lays it vertically (an `orient="vertical"` prop does too).
pub fn range_style(style: &Style) -> (Style, bool) {
    let vertical = style
        .get_host(HostKey::WritingMode)
        .and_then(StyleValue::as_str)
        .is_some_and(|mode| mode.starts_with("vertical") || mode.starts_with("sideways"));
    let mut out = style.clone();
    let appearance = out.remove_host(HostKey::Appearance);
    let accent = out.remove_host(HostKey::AccentColor);
    let track = out.remove_host(HostKey::TrackColor);
    out.remove_host(HostKey::WritingMode);
    if let Some(accent) = accent.filter(|accent| accent.as_str() != Some("auto")) {
        out.set(StyleKey::Foreground, accent);
    }
    if appearance.as_ref().and_then(StyleValue::as_str) == Some("none") {
        out.set(StyleKey::Foreground, Rgba::TRANSPARENT);
        out.set(
            StyleKey::BorderColor,
            track.unwrap_or(StyleValue::Color(Rgba::TRANSPARENT)),
        );
    } else if let Some(track) = track {
        out.set(StyleKey::BorderColor, track);
    }
    (out, vertical)
}

#[cfg(test)]
mod tests;
