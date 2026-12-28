//! `<InputGroup prefix suffix disabled>` (packages/core/src/form-controls.ts): a field's border and
//! background around a prefix, the Inputs it holds (which drop their own border, background,
//! padding and focus ring: those written in it, regions and lists of it included, as TSX's
//! `groupedInput` maps its children) and a suffix. Presses on its prefix, suffix or padding reach
//! the field, and the group shows the field's focus. `disabled` disables the form controls written
//! inside.
use super::View;
use crate::dom::attr::AttrValue;
use crate::dom::kind::Kind;
use crate::dom::{self, El, ElKind, Key, Node};
use crate::elements::attrs;
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Children, Prop, create};
use crate::reactive::effect;
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What an InputGroup's builder holds beside its element.
#[derive(Default)]
pub struct InputGroupState {
    prefix: Option<Node>,
    suffix: Option<Node>,
    children: Option<Children>,
}

fn group_look(disabled: bool) -> Style {
    Style::new()
        .with(StyleKey::Direction, "row")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Gap, 8)
        .with(StyleKey::Width, "100%")
        .with(StyleKey::MinHeight, 38)
        .with(StyleKey::Padding, super::toggle::sides(10.0))
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, ThemeColor::Border)
        .with(StyleKey::Radius, tokens::RADIUS_SM)
        .with(StyleKey::Background, if disabled { ThemeColor::Disabled } else { ThemeColor::Input })
        .with(StyleKey::PointerEvents, "delegate")
        .with(StyleKey::Focus, Style::new().with(StyleKey::BorderColor, ThemeColor::Ring))
        .with(
            StyleKey::FocusVisible,
            Style::new()
                .with(StyleKey::BorderColor, ThemeColor::Ring)
                .with(StyleKey::OutlineColor, ThemeColor::Ring)
                .with(StyleKey::OutlineWidth, 2)
                .with(StyleKey::OutlineOffset, 2)
                .with(StyleKey::OutlineStyle, "solid"),
        )
}

static LOOKS: LazyLock<[Style; 2]> = LazyLock::new(|| [group_look(false), group_look(true)]);

/// What an Input inside the group takes under its own style (form-controls.ts `groupedInput`).
static GROUPED: LazyLock<[(StyleKey, StyleValue); 6]> = LazyLock::new(|| {
    let none = Style::new().with(StyleKey::OutlineWidth, 0);
    [
        (StyleKey::BorderWidth, StyleValue::from(0)),
        (StyleKey::Background, StyleValue::from("#00000000")),
        (StyleKey::Padding, super::toggle::sides(0.0)),
        (StyleKey::MinWidth, StyleValue::from(0)),
        (StyleKey::Focus, StyleValue::from(none.clone())),
        (StyleKey::FocusVisible, StyleValue::from(none)),
    ]
});

fn look(el: &El) -> Style {
    LOOKS[usize::from(el.attr("disabled").is_some_and(AttrValue::as_bool))].clone()
}

/// `key`, written in the group: an Input takes `GROUPED` under its own style; a region (a closure
/// child, a list) has the Inputs it holds take it, those it builds later too.
fn grouped(key: Key) {
    let region = dom::with(|dom| match dom.get(key)?.kind {
        ElKind::Element(kind) if kind.name == "Input" => {
            for (name, value) in GROUPED.iter() {
                dom.style_key(key, *name, value.clone());
            }
            None
        }
        // What changes its children bumps its version, which `watched` reads (as `dom::shows`).
        ElKind::Fragment(_) => {
            dom.get_mut(key)?.flags |= dom::BOUND;
            Some(())
        }
        _ => None,
    });
    if region.is_some() {
        let children = dom::watched(key, |el| el.children.clone());
        effect(move || {
            for child in children.get() {
                grouped(child);
            }
        });
    }
}

tag!(InputGroupTag, "InputGroup", Kind { defaults: Some(look), ..Kind::block("InputGroup", "row") }, [OWN], state = InputGroupState, form_control);

pub type InputGroupProps = ElementProps<InputGroupTag>;

props! {
    impl ElementProps<InputGroupTag> => OWN {
        /// Before the field (an icon, a unit).
        pub fn prefix(mut self, prefix: impl crate::view::View) -> Self {
            self.state.prefix = Some(prefix.into_node());
            self
        }

        /// After the field.
        pub fn suffix(mut self, suffix: impl crate::view::View) -> Self {
            self.state.suffix = Some(suffix.into_node());
            self
        }

        pub fn children<V: crate::view::View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn InputGroup(props: InputGroupProps) -> Node {
    props.render(|root, state| {
        let InputGroupState { prefix, suffix, children } = state;
        root.attr(&CONTROL, Prop::Static(AttrValue::shared(ControlProps::new("group"))));
        // Its `disabled` (with a Field's around it) stays on it, as on TSX's Row, and disables what
        // is written in it.
        let content = attrs::disabling(root.watched(El::is_disabled), || children.map(Children::build).unwrap_or_default());
        for &child in content.keys() {
            grouped(child);
        }
        let field = create(View, move |p| p.flex(1).children(move || content));
        root.children((prefix, field, suffix));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn its_input_drops_its_own_border_and_a_disabled_group_disables_it() {
        let mut view = Headless::new(|| view! { <InputGroup prefix={<Text>"@"</Text>} disabled><Input id="handle" /></InputGroup> }, None);
        let document = view.document();
        let group = &document["root"]["children"][0];
        assert_eq!(group["control"]["role"], "group");
        let input = &group["children"][1]["children"][0];
        assert_eq!(input["style"]["borderWidth"], 0);
        assert_eq!(input["style"]["minWidth"], 0);
        assert_eq!(input["disabled"], true);
    }

    #[test]
    fn an_input_a_region_or_list_of_it_holds_is_styled_as_one_written_in_it() {
        let (show, rows) = (signal(false), signal(vec![1]));
        let mut view = Headless::new(
            move || {
                view! {
                    <Column>
                        <InputGroup>
                            <Input id="a" />
                            {move || show.get().then(|| view! { <Input id="b" /> })}
                            <For each={move || rows.get()} key={|row: &i32| *row}>{|row: i32| view! { <Input id={format!("row{row}")} /> }}</For>
                        </InputGroup>
                        <InputGroup><Row><Input id="nested" /></Row></InputGroup>
                    </Column>
                }
            },
            None,
        );
        show.set(true);
        rows.set(vec![1, 2]);
        view.advance(std::time::Duration::ZERO);
        let style = |view: &mut Headless, id: &str| view.node(id).unwrap().style.to_json();
        let written = style(&mut view, "a");
        assert_eq!(written.get("borderWidth"), Some(&serde_json::json!(0)));
        for id in ["b", "row1", "row2"] {
            assert_eq!(style(&mut view, id), written, "{id}");
        }
        assert_eq!(style(&mut view, "nested").get("borderWidth"), Some(&serde_json::json!(1)), "an Input inside another element is its own");
    }
}
