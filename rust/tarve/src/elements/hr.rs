//! `<hr orientation>` (reconciler/intrinsics.ts: a `Separator`): a hairline in the border colour,
//! the width of its parent (`vertical`: its height).
use super::Html;
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

static ORIENTATION: AttrDef = AttrDef { name: "orientation", apply: |_, _| {} };

fn line(vertical: bool) -> Style {
    let (width, height): (StyleValue, StyleValue) = if vertical { (1.into(), "100%".into()) } else { ("100%".into(), 1.into()) };
    Style::new().with(StyleKey::Width, width).with(StyleKey::Height, height).with(StyleKey::Shrink, 0).with(StyleKey::Background, ThemeColor::Border)
}

static HORIZONTAL: LazyLock<Style> = LazyLock::new(|| line(false));
static VERTICAL: LazyLock<Style> = LazyLock::new(|| line(true));

fn look(el: &El) -> Style {
    if el.attr(ORIENTATION.name).is_some_and(|value| value.as_text() == "vertical") { VERTICAL.clone() } else { HORIZONTAL.clone() }
}

tag!(Hr, "hr", Kind { defaults: Some(look), ..Kind::block("hr", "view") }, [HTML, HR]);

impl Html for Hr {}

/// A thematic break: a horizontal rule (`vertical`, a vertical one).
pub fn hr(props: ElementProps<Hr>) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<Hr> => HR {
        ["horizontal", "vertical"]
        pub fn orientation(self, orientation: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&ORIENTATION, orientation.into_prop(), D_STYLE);
            self
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;
    use serde_json::json;

    #[test]
    fn a_rule_spans_its_parent_unless_its_style_says_otherwise() {
        let mut app = Headless::new(|| view! { <div><hr id="h" /><hr id="v" orientation="vertical" /><hr id="red" style={{ height: 3 }} /></div> }, None);
        let h = app.node("h").unwrap();
        assert_eq!((h.style.to_json().get("width"), h.style.to_json().get("height")), (Some(&json!("100%")), Some(&json!(1))));
        assert_eq!(h.style.to_json().get("background"), Some(&json!("#e4e4e7")));
        let v = app.node("v").unwrap();
        assert_eq!((v.style.to_json().get("width"), v.style.to_json().get("height")), (Some(&json!(1)), Some(&json!("100%"))));
        assert_eq!(app.node("red").unwrap().style.to_json().get("height"), Some(&json!(3)));
    }
    #[test]
    fn its_orientation_follows_a_signal() {
        crate::elements::html_global::follows(
            String::from("horizontal"),
            String::from("vertical"),
            |orientation| view! { <hr orientation={move || orientation.get()} /> },
            || view! { <hr orientation="vertical" /> },
        );
    }
}