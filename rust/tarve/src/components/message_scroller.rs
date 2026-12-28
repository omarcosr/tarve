//! `<MessageScroller height gap onScroll>` (packages/core/src/chat-controls.ts): a conversation's
//! scrolling column, full width, `height` tall (360 by default), its messages `gap` apart (12).
use crate::dom::Node;
use crate::dom::kind::Kind;
use crate::elements::{ElementProps, tag};
use crate::event::ON_SCROLL;
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;

static LOOK: LazyLock<Style> = LazyLock::new(|| {
    super::scroll::LOOK.clone().with(StyleKey::Gap, 12).with(StyleKey::Width, "100%").with(StyleKey::Height, 360).with(StyleKey::Padding, 12)
});

tag!(MessageScrollerTag, "MessageScroller", Kind { defaults: Some(|_| LOOK.clone()), ..Kind::block("MessageScroller", "scroll") }, [OWN]);

pub type MessageScrollerProps = ElementProps<MessageScrollerTag>;

#[allow(non_snake_case)]
pub fn MessageScroller(props: MessageScrollerProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<MessageScrollerTag> => OWN {
        /// How tall it is (above 0), under its style.
        pub fn height(self, height: impl IntoProp<Prop<f64>>) -> Self {
            let height = super::checkbox::checked(height.into_prop(), |height| {
                assert!(height.is_finite() && *height > 0.0, "tarve: MessageScroller height must be greater than zero");
            });
            self.style_key(StyleKey::Height, height)
        }

        /// The space between its messages (finite, not below 0), under its style.
        pub fn gap(self, gap: impl IntoProp<Prop<f64>>) -> Self {
            let gap = super::checkbox::checked(gap.into_prop(), |gap| {
                assert!(gap.is_finite() && *gap >= 0.0, "tarve: MessageScroller gap must be finite and non-negative");
            });
            self.style_key(StyleKey::Gap, gap)
        }

        /// It scrolled: the offset, the largest offset, and what moved it (`user`, `program`).
        pub fn onScroll(self, mut f: impl FnMut(f64, f64, &'static str) + 'static) -> Self {
            self.element().on(ON_SCROLL, move |(offset, max, source)| f(offset, max, source));
            self
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn height_and_gap_follow_their_props() {
        follows(200.0, 300.0, |height: Prop<f64>| view! { <MessageScroller height={height}><Text>"Line"</Text></MessageScroller> });
        follows(4.0, 8.0, |gap: Prop<f64>| view! { <MessageScroller gap={gap}><Text>"Line"</Text></MessageScroller> });
    }

    #[test]
    fn its_height_and_gap_sit_under_its_style() {
        let mut app = Headless::new(
            || view! { <Column><MessageScroller id="a" height={200} gap={4}><Text>"Line"</Text></MessageScroller><MessageScroller id="b" height={200} style={{ height: 90 }}><Text>"Line"</Text></MessageScroller></Column> },
            None,
        );
        let document = app.document();
        let a = find(&document["root"], "a").unwrap();
        assert_eq!(a["kind"], "scroll");
        assert_eq!(a["style"]["height"], 200);
        assert_eq!(a["style"]["gap"], 4);
        assert_eq!(find(&document["root"], "b").unwrap()["style"]["height"], 90);
    }

    #[test]
    #[should_panic(expected = "gap must be finite and non-negative")]
    fn a_negative_gap_is_refused() {
        let _app = Headless::new(|| view! { <MessageScroller gap={-1}>"Line"</MessageScroller> }, None);
    }
}
