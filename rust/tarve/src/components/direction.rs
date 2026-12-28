//! `<Direction dir orientation gap>` (packages/core/src/form-controls.ts): a row (or a column) with
//! HTML `dir`: `rtl` mirrors everything inside as a browser does, while logical and focus order
//! stay. Without `dir` it keeps the direction it inherits.
use super::button_group::{ORIENTATION, oriented_kind, oriented_look};
use super::layout::Container;
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;

static DIR: AttrDef = AttrDef { name: "dir", apply: |_, _| {} };

/// `dir` wins over the style's own `textDirection`.
fn prepare(_: &Dom, el: &El, mut style: Style) -> Style {
    if let Some(dir) = el.attr(DIR.name).map(|dir| dir.as_text().into_owned()).filter(|dir| !dir.is_empty()) {
        style.set(StyleKey::TextDirection, dir);
    }
    style
}

tag!(
    DirectionTag,
    "Direction",
    Kind { defaults: Some(oriented_look), resolve: Some(oriented_kind), prepare: Some(prepare), ..Kind::block("Direction", "row") },
    [SHORTHANDS, CONTAINER, OWN]
);

impl Container for DirectionTag {}

pub type DirectionProps = ElementProps<DirectionTag>;

#[allow(non_snake_case)]
pub fn Direction(props: DirectionProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<DirectionTag> => OWN {
        ["ltr", "rtl"]
        pub fn dir(self, dir: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&DIR, dir.into_prop(), D_STYLE);
            self
        }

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

    #[test]
    fn rtl_reaches_what_it_holds() {
        let mut view = Headless::new(|| view! { <Direction dir="rtl" orientation="vertical"><Text>"a"</Text></Direction> }, None);
        let document = view.document();
        let direction = &document["root"]["children"][0];
        assert_eq!(direction["kind"], "column");
        assert_eq!(direction["style"]["textDirection"], "rtl");
        assert_eq!(direction["children"][0]["style"]["textDirection"], "rtl");
    }
}
