//! `<ButtonGroup orientation gap>` (packages/core/src/form-controls.ts): a row (or, `vertical`, a
//! column) of buttons with no gap by default, a `group` control of that orientation.
use super::layout::Container;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey};
use crate::surface::props;
use std::sync::LazyLock;

pub(crate) static ORIENTATION: AttrDef = AttrDef { name: "orientation", apply: |_, _| {} };

pub(crate) fn vertical(el: &El) -> bool {
    el.attr(ORIENTATION.name).is_some_and(|value| value.as_text() == "vertical")
}

static ROW: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "row").with(StyleKey::Align, "center").with(StyleKey::Gap, 0));
static COLUMN: LazyLock<Style> = LazyLock::new(|| Style::new().with(StyleKey::Direction, "column").with(StyleKey::Gap, 0));

/// A Row, or a Column when `vertical`, with no gap.
pub(crate) fn oriented_look(el: &El) -> Style {
    if vertical(el) { COLUMN.clone() } else { ROW.clone() }
}

pub(crate) fn oriented_kind(_: &Dom, el: &El) -> (&'static str, Content) {
    (if vertical(el) { "column" } else { "row" }, Content::Block)
}

tag!(
    ButtonGroupTag,
    "ButtonGroup",
    Kind { defaults: Some(oriented_look), resolve: Some(oriented_kind), ..Kind::block("ButtonGroup", "row") },
    [SHORTHANDS, CONTAINER, OWN]
);

impl Container for ButtonGroupTag {}

pub type ButtonGroupProps = ElementProps<ButtonGroupTag>;

props! {
    impl ElementProps<ButtonGroupTag> => OWN {
        ["horizontal", "vertical"]
        pub fn orientation(self, orientation: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&ORIENTATION, orientation.into_prop(), D_STYLE);
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn ButtonGroup(props: ButtonGroupProps) -> Node {
    props.render(|root, _| {
        let control = root.watched(vertical).map(|vertical| {
            let mut control = ControlProps::new("group");
            control.orientation = if vertical { "vertical" } else { "horizontal" }.into();
            AttrValue::shared(control)
        });
        root.attr(&CONTROL, control);
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_vertical_group_is_a_column_group() {
        let mut view = Headless::new(|| view! { <ButtonGroup orientation="vertical" gap={2}><Button>"A"</Button></ButtonGroup> }, None);
        let document = view.document();
        let group = &document["root"]["children"][0];
        assert_eq!(group["kind"], "column");
        assert_eq!(group["style"]["gap"], 2);
        assert_eq!(group["control"]["orientation"], "vertical");
    }
}
