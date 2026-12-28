//! What an element is: the rules that turn it into a native node. Each element or component
//! file declares its own `static Kind` (through `Tag::kind`); the compile reads only this.
use super::{Dom, El, Key};
use crate::style::{Style, StyleKey};
use tarve_native::host::Node as NativeNode;

/// What an element's children are to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Content {
    /// Boxes: child elements are native nodes, runs of text anonymous text nodes.
    Block,
    /// One run of text: text and phrasing children lay out inside its own text (`text`, a
    /// text-only `button`).
    Text,
    /// Nothing (an input).
    Leaf,
}

/// CSS `vertical-align` of a run: `super` and `sub` shift its baseline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VerticalAlign {
    Baseline,
    Super,
    Sub,
}

/// What a node takes of the font its parent passes down (reconciler/fonts.ts).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FontClass {
    /// Every inherited value (text).
    Inherit,
    /// Family, style and spacing only; controls keep their own size, weight and colour.
    Control,
    /// Nothing written into its own style (a box), though it passes its font on.
    None,
}

impl FontClass {
    /// The class of a native kind (fonts.ts `INHERITING_TEXT`, `TEXT_KINDS`).
    pub(crate) fn of(native: &str) -> Self {
        match native {
            "text" | "markdown" => Self::Inherit,
            "button" | "input" | "textarea" | "code" | "diff" => Self::Control,
            _ => Self::None,
        }
    }
}

type Defaults = fn(&El) -> Style;
type Resolve = fn(&Dom, &El) -> (&'static str, Content);
type Overflow = fn(&El, Style) -> Style;
pub(crate) type Holder = fn(&Dom, Key) -> Option<Key>;
type Prepare = fn(&Dom, &El, Style) -> Style;
type Finish = fn(&Dom, &El, &mut NativeNode, &mut Style);
type Arrange = fn(&mut Dom, Key);

#[doc(hidden)]
pub struct Kind {
    /// The tag or component, for messages.
    pub(crate) name: &'static str,
    /// The native kind (`view`, `text`, `button`, …), unless `resolve` decides.
    pub(crate) native: &'static str,
    pub(crate) content: Content,
    /// A control that takes focus: it gets the theme's focus ring (as a native kind that takes
    /// one) and honours `autoFocus`.
    pub(crate) interactive: bool,
    /// User-agent vertical margins in em (a `<p>`'s 1).
    pub(crate) ua_margin: Option<f64>,
    /// User-agent margins either side in px with `ua_margin` (a `<blockquote>`'s 40).
    pub(crate) ua_inline: f64,
    /// `display: flex` lays its children in a row unless `flexDirection` says otherwise (a div).
    pub(crate) flex_row: bool,
    /// As phrasing inside a text: the run style it adds (`<strong>`'s `fontWeight: bolder`).
    pub(crate) run_style: &'static [(StyleKey, &'static str)],
    /// As phrasing inside a text: raised or lowered (`<sup>`, `<sub>`), which no style key says.
    pub(crate) vertical_align: VerticalAlign,
    /// A phrasing element that, outside a text, is an anonymous text holding it as its one run,
    /// with only its id (reconciler/intrinsics.ts; `<span>` is a text of its own instead).
    pub(crate) anonymous: bool,
    /// Phrasing content (inline-text.ts `INLINE_TAG_NAMES`): a line of a block's flow, and a run
    /// inside a text when it is one.
    pub(crate) phrasing: bool,
    /// Its style under the element's own (a component's look; a Button's by its variant and size).
    pub(crate) defaults: Option<Defaults>,
    /// The native kind and content for this element, decided when it is first compiled (a div
    /// with `onClick` is a `pressable`; a button holding elements is one too).
    pub(crate) resolve: Option<Resolve>,
    /// Its own style's overflow keys as TSX's intrinsic expansion reads them, before its defaults
    /// go under it and variants fold (`tarve_style::host`: a div's `div_overflow`, a block's
    /// `block_overflow`; `elements::scroll_area`).
    pub(crate) overflow: Option<Overflow>,
    /// The kind it is while its overflow scrolls, its content an element of its own inside (a
    /// block of `tarve_style::host::SCROLLING_BLOCKS`; `elements::scroll_area`).
    pub(crate) scroll_box: Option<&'static Kind>,
    /// The element around it that becomes its scroll area instead (as kind `scroll_box`), it the
    /// content inside: a table's column.
    pub(crate) scroll_holder: Option<Holder>,
    /// The element's host keys resolved (`tarve_style::host`'s per-element steps: an image's
    /// `image_fit`), on its style with variants folded, before theme tokens resolve.
    pub(crate) prepare: Option<Prepare>,
    /// Writes what is particular to this kind into the node and its resolved style.
    pub(crate) finish: Option<Finish>,
    /// `finish` writes node fields from its style (an image's `fit` from `objectFit`): a change of
    /// its style sends its node whole.
    pub(crate) style_fields: bool,
    /// As a `pressable` holding elements (a composed Button): the text under it is its
    /// accessible label, and what it holds takes its ink (button.ts `composedContent`).
    pub(crate) composed: bool,
    /// Its accessible label is made of the text under it (a Label's): a text change below compiles
    /// it again.
    pub(crate) text_label: bool,
    /// Rearranges what it holds, or what follows it, before it compiles: on its first compile and
    /// each time what it holds changes (a region under it ran, its text changed). A list numbers
    /// its items, a table counts its columns, a caption renames its table; a fixed one pays this
    /// once.
    pub(crate) arrange: Option<Arrange>,
    /// It takes nothing of its own style and classes while this says so (an `<audio>` without
    /// controls, a hidden box whatever its props write).
    pub(crate) bare: Option<fn(&El) -> bool>,
    /// Its `resolve`, `prepare` and `finish` read only the element, the kinds of its children and
    /// its node and style (a Button's): a template keeps what it compiles to (`compile::site`), as
    /// it keeps that of a kind without them.
    pub(crate) pure: bool,
}

impl Kind {
    /// A box of native kind `native`.
    pub(crate) const fn block(name: &'static str, native: &'static str) -> Self {
        Self {
            name,
            native,
            content: Content::Block,
            interactive: false,
            ua_margin: None,
            ua_inline: 0.0,
            flex_row: false,
            run_style: &[],
            vertical_align: VerticalAlign::Baseline,
            anonymous: false,
            phrasing: false,
            defaults: None,
            resolve: None,
            overflow: None,
            scroll_box: None,
            scroll_holder: None,
            prepare: None,
            finish: None,
            style_fields: false,
            composed: false,
            text_label: false,
            arrange: None,
            bare: None,
            pure: false,
        }
    }

    /// A native text.
    pub(crate) const fn text(name: &'static str) -> Self {
        Self {
            content: Content::Text,
            ..Self::block(name, "text")
        }
    }

    /// A phrasing element (`<strong>`, `<code>`): a run with `run_style` inside a text, an
    /// anonymous text holding it outside one.
    pub(crate) const fn phrasing(
        name: &'static str,
        run_style: &'static [(StyleKey, &'static str)],
    ) -> Self {
        Self {
            run_style,
            anonymous: true,
            phrasing: true,
            ..Self::text(name)
        }
    }
}
