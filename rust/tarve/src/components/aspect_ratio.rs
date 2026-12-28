//! `<AspectRatio ratio width>` (packages/core/src/form-controls.ts): a box `width` wide (320 by
//! default) whose height its `ratio` (width over height) decides, over anything its style says.
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;

static RATIO: AttrDef = AttrDef { name: "ratio", apply: |_, _| {} };
/// Its `width` (a shared `StyleValue`).
static WIDTH: AttrDef = AttrDef { name: "width", apply: |_, _| {} };

static LOOK: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Position, "relative"));

/// The width and ratio win over the element's own style, and its height goes.
fn prepare(_: &Dom, el: &El, mut style: Style) -> Style {
    let width = el.attr(WIDTH.name).and_then(|value| value.get::<StyleValue>().cloned()).unwrap_or(StyleValue::from(320));
    style.set(StyleKey::Width, width);
    style.remove(StyleKey::Height);
    style.set(StyleKey::AspectRatio, el.attr(RATIO.name).and_then(AttrValue::as_number).unwrap_or(1.0));
    style
}

tag!(
    AspectRatioTag,
    "AspectRatio",
    Kind { defaults: Some(|_| LOOK.clone()), prepare: Some(prepare), ..Kind::block("AspectRatio", "view") },
    [OWN]
);

pub type AspectRatioProps = ElementProps<AspectRatioTag>;

#[allow(non_snake_case)]
pub fn AspectRatio(props: AspectRatioProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<AspectRatioTag> => OWN {
        /// Width over height, above zero.
        pub fn ratio(self, ratio: impl IntoProp<Prop<f64>>) -> Self {
            let ratio = ratio.into_prop().map(|ratio| {
                assert!(ratio.is_finite() && ratio > 0.0, "AspectRatio ratio must be greater than zero");
                ratio
            });
            self.element().attr_marking(&RATIO, ratio, D_STYLE);
            self
        }

        /// A length (320 by default), above zero when a number.
        ["auto"]
        pub fn width(self, width: impl IntoProp<Prop<StyleValue>>) -> Self {
            let width = width.into_prop().map(|width| {
                if let Some(number) = width.as_f64() {
                    assert!(number.is_finite() && number > 0.0, "AspectRatio width must be greater than zero");
                }
                AttrValue::shared(width.coerce(StyleKey::Width))
            });
            self.element().attr_marking(&WIDTH, width, D_STYLE);
            self
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn its_width_and_ratio_win_over_its_style() {
        let mut view = Headless::new(|| view! { <AspectRatio ratio={0.5} style={{ width: 10, height: 10 }}><Text>"a"</Text></AspectRatio> }, None);
        let document = view.document();
        let style = &document["root"]["children"][0]["style"];
        assert_eq!(style["width"], 320);
        assert_eq!(style["aspectRatio"], 0.5);
        assert!(style.get("height").is_none());
    }

    #[test]
    #[should_panic(expected = "AspectRatio ratio must be greater than zero")]
    fn a_ratio_of_zero_is_refused() {
        Headless::new(|| view! { <AspectRatio ratio={0.0}><Text>"a"</Text></AspectRatio> }, None);
    }
}
