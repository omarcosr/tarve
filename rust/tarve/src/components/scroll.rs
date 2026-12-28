//! `<Scroll>` (packages/core/src/components/scroll.ts): a box that scrolls what overflows it.
use super::layout::Container;
use crate::dom::Node;
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::event::{ON_SCROLL, ON_SCROLL_POSITION, ScrollPosition};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

pub(crate) static LOOK: LazyLock<Style> = LazyLock::new(|| {
    Style::new().with(StyleKey::MinHeight, 0).with(StyleKey::Shrink, 1).with(StyleKey::ScrollbarColor, ThemeColor::Scrollbar)
});

static SPEED: AttrDef = AttrDef {
    name: "speed",
    apply: |value, node| node.extra_mut().scroll_speed = value.as_number().unwrap_or(1.0),
};
pub(crate) static ORIENTATION: AttrDef = AttrDef {
    name: "orientation",
    apply: |value, node| node.set_scroll_orientation(value.as_text().into_owned()),
};
static FOLLOW_TAIL: AttrDef = AttrDef { name: "followTail", apply: |value, node| node.follow_tail = value.as_bool() };

tag!(ScrollTag, "Scroll", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("Scroll", "scroll") }, [SHORTHANDS, CONTAINER, OWN]);

impl Container for ScrollTag {}

/// A tag whose element is a scroll area built as Scroll's: it takes Scroll's own props (`List`).
#[doc(hidden)]
pub trait ScrollLike: crate::elements::Tag {}

impl ScrollLike for ScrollTag {}

pub type ScrollProps = ElementProps<ScrollTag>;

#[allow(non_snake_case)]
pub fn Scroll(props: ScrollProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<T> where [T: ScrollLike] => OWN {
        /// How far a wheel turn scrolls, as a factor (finite, above 0).
        pub fn speed(self, speed: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr(&SPEED, speed.into_prop());
            self
        }

        ["vertical", "horizontal", "both"]
        pub fn orientation(self, orientation: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr(&ORIENTATION, orientation.into_prop());
            self
        }

        /// Keeps the end in view while the content grows, as long as it was at the end.
        pub fn followTail(self, follow: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr(&FOLLOW_TAIL, follow.into_prop());
            self
        }

        /// It scrolled: the offset, the largest offset, and what moved it (`user`, `program`).
        pub fn onScroll(self, mut f: impl FnMut(f64, f64, &'static str) + 'static) -> Self {
            self.element().on(ON_SCROLL, move |(offset, max, source)| f(offset, max, source));
            self
        }

        /// It scrolled: where it is on both axes, and what moved it.
        pub fn onScrollPosition(self, f: impl FnMut(ScrollPosition) + 'static) -> Self {
            self.element().on(ON_SCROLL_POSITION, f);
            self
        }
    }
}
