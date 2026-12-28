//! `<Item title description leading trailing disabled selected onClick>`
//! (packages/core/src/form-controls.ts): a list row: leading, the title over a muted description,
//! trailing. With `onClick` it is a pressable (a `button`, or an `option` once `selected` is given)
//! that shows the muted fill under the pointer; `selected` gives it that fill.
use super::checkbox::prop_text;
use super::{Column, Row, Text};
use std::rc::Rc;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{IntoProp, Prop, create};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

/// What an Item's builder holds beside its element.
#[derive(Default)]
pub struct ItemState {
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    leading: Option<Node>,
    trailing: Option<Node>,
    selected: Option<Prop<bool>>,
}

static SELECTED: AttrDef = AttrDef { name: "selected", apply: |_, _| {} };

/// Plain and selected, as a View and as a Pressable.
static LOOKS: LazyLock<[Style; 4]> = LazyLock::new(|| {
    let padding = Sides { left: Some(10.into()), right: Some(10.into()), top: Some(8.into()), bottom: Some(8.into()) };
    let base = |selected: bool| {
        Style::new()
            .with(StyleKey::Width, "100%")
            .with(StyleKey::MinHeight, 44)
            .with(StyleKey::Padding, StyleValue::Sides(Shared::new(padding.clone())))
            .with(StyleKey::Background, if selected { StyleValue::from(ThemeColor::Muted) } else { StyleValue::from("#00000000") })
    };
    let pressable = |selected: bool| {
        super::pressable::LOOK.clone().overlay(&base(selected)).with(StyleKey::Hover, Style::new().with(StyleKey::Background, ThemeColor::Muted))
    };
    [base(false), base(true), pressable(false), pressable(true)]
});

fn look(el: &El) -> Style {
    let selected = el.attr(SELECTED.name).is_some_and(AttrValue::as_bool);
    LOOKS[usize::from(super::label::clickable(el)) * 2 + usize::from(selected)].clone()
}

tag!(
    ItemTag,
    "Item",
    Kind {
        interactive: true,
        defaults: Some(look),
        resolve: Some(super::label::resolve),
        finish: Some(super::label::finish),
        ..Kind::block("Item", "view")
    },
    [OWN],
    state = ItemState
);

pub type ItemProps = ElementProps<ItemTag>;

props! {
    impl ElementProps<ItemTag> => OWN {
        /// What it holds is its own: children go nowhere, as in TSX.
        pub fn children<V: View>(self, _children: impl FnOnce() -> V) -> Self {
            self
        }

        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        pub fn leading(mut self, leading: impl View) -> Self {
            self.state.leading = Some(leading.into_node());
            self
        }

        pub fn trailing(mut self, trailing: impl View) -> Self {
            self.state.trailing = Some(trailing.into_node());
            self
        }

        /// Shown chosen; with `onClick`, an option.
        pub fn selected(mut self, selected: impl IntoProp<Prop<bool>>) -> Self {
            let selected = selected.into_prop();
            self.element().attr_marking(&SELECTED, selected.clone(), D_STYLE);
            self.state.selected = Some(selected);
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Item(props: ItemProps) -> Node {
    props.render(|root, state| {
        let ItemState { title, description, leading, trailing, selected } = state;
        let title = Prop::given_or(title, String::new());
        let clickable = dom::with(|dom| dom.get(root.key()).is_some_and(super::label::clickable));
        let disabled = root.watched(El::is_disabled);
        if clickable {
            let label = title.clone();
            let control = match (selected, label) {
                (None, label) => label.map(|label| AttrValue::shared(ControlProps::new("button").label(label))),
                (Some(Prop::Static(selected)), label) => {
                    label.map(move |label| AttrValue::shared(ControlProps::new("option").label(label).selected(selected)))
                }
                // Left out while absent: a button again.
                (Some(Prop::Dynamic(selected)), label) => Prop::Dynamic(Rc::new(move || {
                    let control = match crate::props::present(&*selected) {
                        Some(selected) => ControlProps::new("option").label(label.get()).selected(selected),
                        None => ControlProps::new("button").label(label.get()),
                    };
                    AttrValue::shared(control)
                })),
            };
            root.attr(&CONTROL, control);
        }
        let color = disabled.map(|disabled| if disabled { "var(--disabled-foreground)" } else { "var(--foreground)" }.to_string());
        let description = super::field::shown_text(description, |text| {
            create(Text, move |p| p.size(12).color("var(--muted-foreground)").children(move || prop_text(text)))
        });
        let text = create(Column, move |p| {
            p.gap(2).flex(1).children(move || (create(Text, move |p| p.weight(500).color(color).children(move || prop_text(title))), description))
        });
        let wide = Style::new().with(StyleKey::Width, "100%");
        root.children(create(Row, move |p| p.gap(10).style(wide).children(move || (leading, text, trailing))));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn with_on_click_and_selected_it_is_an_option() {
        let mut view = Headless::new(|| view! { <Item title="Row" selected onClick={move |_| {}} /> }, None);
        let document = view.document();
        let item = &document["root"]["children"][0];
        assert_eq!(item["kind"], "pressable");
        assert_eq!(item["control"]["role"], "option");
        assert_eq!(item["control"]["selected"], true);
    }

    #[test]
    fn without_on_click_it_is_a_view_and_no_control() {
        let mut view = Headless::new(|| view! { <Item title="Static" disabled /> }, None);
        let document = view.document();
        let item = &document["root"]["children"][0];
        assert_eq!(item["kind"], "view");
        assert!(item["control"].is_null());
        assert_eq!(item["disabled"], false);
    }
}
