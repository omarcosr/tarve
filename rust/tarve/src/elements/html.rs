//! HTML's boxes and text (html-elements.ts, reconciler/intrinsics.ts): `div` a box (a `pressable`
//! once it takes clicks, a `scroll` once its overflow scrolls), `span`, `p`, `pre` and the headings
//! texts, the phrasing elements (`strong`, `code`, …) runs inside a text, each outside one an
//! anonymous text holding it.
use super::scroll_area::{self, block_style, box_finish, scroll_box};
use crate::components::Shorthands;
use crate::dom::attr::AttrDef;
use crate::dom::kind::{Content, Kind, VerticalAlign};
use crate::dom::{D_STYLE, Dom, El};
use crate::elements::{ElementProps, Tag};
use crate::event::{ON_CLICK, ON_LONG_PRESS, ON_MOUSE_ENTER, ON_MOUSE_LEAVE};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use tarve_native::host::Node as NativeNode;

/// An HTML element: it takes HTML's global attributes.
#[doc(hidden)]
pub trait Html: Tag {}

props! {
    impl ElementProps<T> where [T: Html] => HTML {
        /// HTML `dir`: its `textDirection`, under its style's.
        ["ltr", "rtl"]
        pub fn dir(self, dir: impl IntoProp<Prop<String>>) -> Self {
            self.style_key(StyleKey::TextDirection, dir.into_prop())
        }
    }
}

/// A text element (`span`, `p`, a heading, a phrasing element): it takes a font.
#[doc(hidden)]
pub trait TextElement: Tag {}

static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };
static WEIGHT: AttrDef = AttrDef { name: "weight", apply: |_, _| {} };
static COLOR: AttrDef = AttrDef { name: "color", apply: |_, _| {} };
static TITLE: AttrDef = AttrDef { name: "title", apply: |_, _| {} };

props! {
    impl ElementProps<T> where [T: TextElement] => TEXT_ELEMENT {
        /// `fontSize`: under its style's as a text, over it as a run inside one.
        pub fn size(self, size: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&SIZE, size.into_prop(), D_STYLE);
            self
        }

        /// `fontWeight`, as `size`.
        pub fn weight(self, weight: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&WEIGHT, weight.into_prop(), D_STYLE);
            self
        }

        /// `foreground`, as `size`.
        pub fn color(self, color: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&COLOR, color.into_prop(), D_STYLE);
            self
        }
    }
}

/// The font a text element's `size`, `weight` and `color` give it (text.ts, inline-text.ts).
pub(crate) fn font_props(el: &El) -> Style {
    let mut style = Style::new();
    if let Some(size) = el.attr("size").and_then(|value| value.as_number()) {
        style.set(StyleKey::FontSize, size);
    }
    if let Some(weight) = el.attr("weight").and_then(|value| value.as_number()) {
        style.set(StyleKey::FontWeight, weight);
    }
    if let Some(color) = el.attr("color") {
        style.set(StyleKey::Foreground, StyleValue::from(color.as_text().as_ref()).coerce(StyleKey::Foreground));
    }
    style
}

/// A heading: its user agent size and weight, which its `size` and `weight` replace.
fn heading(el: &El, size: f64, weight: f64) -> Style {
    Style::new().with(StyleKey::FontSize, size).with(StyleKey::FontWeight, weight).overlay(&font_props(el))
}

/// `pre`: a paragraph in a monospace font keeping its white space, under its style.
fn pre_look(el: &El) -> Style {
    font_props(el).with(StyleKey::FontFamily, "monospace").with(StyleKey::WhiteSpace, "pre")
}

/// `abbr[title]`: underlined, dotted (Chromium's user agent style).
fn abbr_look(el: &El) -> Style {
    match el.attr("title") {
        Some(title) if !title.as_text().is_empty() => {
            Style::new().with(StyleKey::TextDecoration, "underline").with(StyleKey::TextDecorationStyle, "dotted")
        }
        _ => Style::new(),
    }
}

/// A div whose overflow scrolls is a scroll area; one with a click or long press handler a
/// pressable, which HTML leaves out of the tab order unless it says `focusable`.
fn div_kind(_: &Dom, el: &El) -> (&'static str, Content) {
    if scroll_area::div_axis(el).is_some() {
        return ("scroll", Content::Block);
    }
    let presses = el.has_handler(ON_CLICK.name) || el.has_handler(ON_LONG_PRESS.name);
    if presses { ("pressable", Content::Block) } else { ("view", Content::Block) }
}

fn div_finish(_: &Dom, el: &El, node: &mut NativeNode, _: &mut Style) {
    match node.kind_name() {
        "pressable" if el.attr("focusable").is_none() => node.focusable = false,
        "scroll" => scroll_area::div_finish(el, node),
        _ => {}
    }
}

/// What a text block is while its overflow scrolls (`scroll_area`).
static P_BOX: Kind = scroll_box("p", Some(1.0), box_finish);
static PRE_BOX: Kind = scroll_box("pre", Some(1.0), box_finish);
static H1_BOX: Kind = scroll_box("h1", Some(0.67), box_finish);
static H2_BOX: Kind = scroll_box("h2", Some(0.83), box_finish);
static H3_BOX: Kind = scroll_box("h3", Some(1.0), box_finish);
static H4_BOX: Kind = scroll_box("h4", Some(1.33), box_finish);
static H5_BOX: Kind = scroll_box("h5", Some(1.67), box_finish);
static H6_BOX: Kind = scroll_box("h6", Some(2.33), box_finish);

/// A text block (`p`, `pre`, a heading): overflow makes it the scroll area around its text.
const fn text_block(name: &'static str, ua_margin: f64, defaults: fn(&El) -> Style, scrolling: &'static Kind) -> Kind {
    Kind {
        ua_margin: Some(ua_margin),
        defaults: Some(defaults),
        overflow: Some(block_style),
        scroll_box: Some(scrolling),
        ..Kind::text(name)
    }
}

const BOLDER: &[(StyleKey, &str)] = &[(StyleKey::FontWeight, "bolder")];
const ITALIC: &[(StyleKey, &str)] = &[(StyleKey::FontStyle, "italic")];
const UNDERLINE: &[(StyleKey, &str)] = &[(StyleKey::TextDecoration, "underline")];
const LINE_THROUGH: &[(StyleKey, &str)] = &[(StyleKey::TextDecoration, "line-through")];
const MONOSPACE: &[(StyleKey, &str)] = &[(StyleKey::FontFamily, "monospace")];
const SMALLER: &[(StyleKey, &str)] = &[(StyleKey::FontSize, "smaller")];

crate::elements::intrinsic! {
    /// A box.
    div: Div = Kind {
        flex_row: true,
        defaults: Some(scroll_area::div_look),
        resolve: Some(div_kind),
        overflow: Some(scroll_area::div_style),
        finish: Some(div_finish),
        // `div_kind` and `div_finish` read its handlers, attributes and own style, and the node.
        pure: true,
        ..Kind::block("div", "view")
    }, [HTML, SHORTHANDS, DIV];
    /// Text; phrasing inside a text.
    span: Span = Kind { defaults: Some(font_props), phrasing: true, ..Kind::text("span") }, [HTML, TEXT_ELEMENT];
    /// A paragraph: text with 1em vertical margins.
    p: P = text_block("p", 1.0, font_props, &P_BOX), [HTML, TEXT_ELEMENT];
    /// Preformatted text: a paragraph in a monospace font keeping its white space.
    pre: Pre = text_block("pre", 1.0, pre_look, &PRE_BOX), [HTML, TEXT_ELEMENT];
    h1: H1 = text_block("h1", 0.67, |el| heading(el, 32.0, 700.0), &H1_BOX), [HTML, TEXT_ELEMENT];
    h2: H2 = text_block("h2", 0.83, |el| heading(el, 24.0, 700.0), &H2_BOX), [HTML, TEXT_ELEMENT];
    h3: H3 = text_block("h3", 1.0, |el| heading(el, 20.0, 600.0), &H3_BOX), [HTML, TEXT_ELEMENT];
    h4: H4 = text_block("h4", 1.33, |el| heading(el, 18.0, 600.0), &H4_BOX), [HTML, TEXT_ELEMENT];
    h5: H5 = text_block("h5", 1.67, |el| heading(el, 16.0, 600.0), &H5_BOX), [HTML, TEXT_ELEMENT];
    h6: H6 = text_block("h6", 2.33, |el| heading(el, 14.0, 600.0), &H6_BOX), [HTML, TEXT_ELEMENT];
    strong: Strong = Kind::phrasing("strong", BOLDER), [HTML, TEXT_ELEMENT];
    b: B = Kind::phrasing("b", BOLDER), [HTML, TEXT_ELEMENT];
    em: Em = Kind::phrasing("em", ITALIC), [HTML, TEXT_ELEMENT];
    i: I = Kind::phrasing("i", ITALIC), [HTML, TEXT_ELEMENT];
    cite: Cite = Kind::phrasing("cite", ITALIC), [HTML, TEXT_ELEMENT];
    var: Var = Kind::phrasing("var", ITALIC), [HTML, TEXT_ELEMENT];
    dfn: Dfn = Kind::phrasing("dfn", ITALIC), [HTML, TEXT_ELEMENT];
    u: U = Kind::phrasing("u", UNDERLINE), [HTML, TEXT_ELEMENT];
    ins: Ins = Kind::phrasing("ins", UNDERLINE), [HTML, TEXT_ELEMENT];
    s: S = Kind::phrasing("s", LINE_THROUGH), [HTML, TEXT_ELEMENT];
    del: Del = Kind::phrasing("del", LINE_THROUGH), [HTML, TEXT_ELEMENT];
    code: Code = Kind::phrasing("code", MONOSPACE), [HTML, TEXT_ELEMENT];
    kbd: Kbd = Kind::phrasing("kbd", MONOSPACE), [HTML, TEXT_ELEMENT];
    samp: Samp = Kind::phrasing("samp", MONOSPACE), [HTML, TEXT_ELEMENT];
    mark: Mark = Kind::phrasing("mark", &[(StyleKey::Background, "#ffff00"), (StyleKey::Foreground, "#000000")]), [HTML, TEXT_ELEMENT];
    small: Small = Kind::phrasing("small", SMALLER), [HTML, TEXT_ELEMENT];
    sub: Sub = Kind { vertical_align: VerticalAlign::Sub, ..Kind::phrasing("sub", SMALLER) }, [HTML, TEXT_ELEMENT];
    sup: Sup = Kind { vertical_align: VerticalAlign::Super, ..Kind::phrasing("sup", SMALLER) }, [HTML, TEXT_ELEMENT];
    abbr: Abbr = Kind { defaults: Some(abbr_look), ..Kind::phrasing("abbr", &[]) }, [HTML, TEXT_ELEMENT, ABBR];
    /// A line break inside a text.
    br: Br = Kind::phrasing("br", &[]), [HTML, TEXT_ELEMENT];
}

macro_rules! text_elements {
    ($($tag:ident)*) => {$(
        impl Html for $tag {}
        impl TextElement for $tag {}
    )*};
}

text_elements!(Span P Pre H1 H2 H3 H4 H5 H6 Strong B Em I Cite Var Dfn U Ins S Del Code Kbd Samp Mark Small Sub Sup Abbr Br);

impl Html for Div {}
impl Shorthands for Div {}

props! {
    impl ElementProps<Div> => DIV {
        /// The pointer came over it (`onHover(true)`).
        pub fn onMouseEnter(self, mut f: impl FnMut() + 'static) -> Self {
            self.element().on(ON_MOUSE_ENTER, move |()| f());
            self
        }

        /// The pointer left it (`onHover(false)`).
        pub fn onMouseLeave(self, mut f: impl FnMut() + 'static) -> Self {
            self.element().on(ON_MOUSE_LEAVE, move |()| f());
            self
        }
    }
}

props! {
    impl ElementProps<Abbr> => ABBR {
        /// What it abbreviates; with one it is underlined, dotted.
        pub fn title(self, title: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&TITLE, title.into_prop(), D_STYLE);
            self
        }
    }
}