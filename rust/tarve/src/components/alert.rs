//! `<Alert title description variant icon>` (packages/core/src/form-controls.ts): a bordered row
//! of an icon (in the alert's ink unless it has a colour) and a column of the title, the
//! description and the children. `destructive` is an `alert`, the others a `status`, named by the
//! title (or the description).
use super::checkbox::{derived, prop_text};
use super::field::shown_text;
use super::{Column, Text};
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{self, D_STYLE, El, Node};
use crate::elements::{CONTROL, ControlProps, ElementProps, tag};
use crate::props::{Children, IntoProp, Prop, create};
use crate::reactive::effect;
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;

/// What an Alert's builder holds beside its element.
#[derive(Default)]
pub struct AlertState {
    title: Option<Prop<String>>,
    description: Option<Prop<String>>,
    variant: Option<Prop<String>>,
    icon: Option<Node>,
    children: Option<Children>,
}

const VARIANTS: [&str; 3] = ["default", "destructive", "success"];

/// Each variant's border, background and ink.
fn palette(variant: usize) -> (ThemeColor, ThemeColor, ThemeColor) {
    match variant {
        1 => (ThemeColor::Destructive, ThemeColor::Card, ThemeColor::DestructiveText),
        2 => (ThemeColor::Success, ThemeColor::SuccessMuted, ThemeColor::Success),
        _ => (ThemeColor::Border, ThemeColor::Card, ThemeColor::Foreground),
    }
}

static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };
/// The colour of an Icon (an icon's `color` attribute).
static ICON_COLOR: AttrDef = AttrDef { name: "color", apply: |_, _| {} };

static LOOKS: LazyLock<[Style; 3]> = LazyLock::new(|| {
    [0, 1, 2].map(|variant| {
        let (border, background, _) = palette(variant);
        Style::new()
            .with(StyleKey::Direction, "row")
            .with(StyleKey::Align, "start")
            .with(StyleKey::Gap, 10)
            .with(StyleKey::Width, "100%")
            .with(StyleKey::Padding, 14)
            .with(StyleKey::Radius, tokens::RADIUS_MD)
            .with(StyleKey::BorderWidth, 1)
            .with(StyleKey::BorderColor, border)
            .with(StyleKey::Background, background)
    })
});

fn variant_of(name: &str) -> usize {
    VARIANTS.iter().position(|variant| *variant == name).unwrap_or(0)
}

fn look(el: &El) -> Style {
    LOOKS[el.attr(VARIANT.name).map_or(0, |value| variant_of(&value.as_text()))].clone()
}

tag!(AlertTag, "Alert", Kind { defaults: Some(look), ..Kind::block("Alert", "row") }, [OWN], state = AlertState);

pub type AlertProps = ElementProps<AlertTag>;

props! {
    impl ElementProps<AlertTag> => OWN {
        pub fn title(mut self, title: impl IntoProp<Prop<String>>) -> Self {
            self.state.title = Some(title.into_prop());
            self
        }

        pub fn description(mut self, description: impl IntoProp<Prop<String>>) -> Self {
            self.state.description = Some(description.into_prop());
            self
        }

        ["default", "destructive", "success"]
        pub fn variant(mut self, variant: impl IntoProp<Prop<String>>) -> Self {
            let variant = variant.into_prop();
            self.element().attr_marking(&VARIANT, variant.clone(), D_STYLE);
            self.state.variant = Some(variant);
            self
        }

        /// Before the text; an Icon without a colour takes the alert's ink.
        pub fn icon(mut self, icon: impl View) -> Self {
            self.state.icon = Some(icon.into_node());
            self
        }

        pub fn children<V: View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

/// `icon` in `color` when it is an Icon of no colour of its own (form-controls.ts `tintIcon`),
/// following `color`.
fn tint_icon(icon: &Node, color: Prop<&'static str>) {
    let [key] = icon.keys() else {
        return;
    };
    let key = *key;
    let plain = dom::with(|dom| dom.get(key).is_some_and(|el| el.element_kind().is_some_and(|kind| kind.name == "Icon") && el.attr("color").is_none()));
    if !plain {
        return;
    }
    let tint = move |color: &'static str| dom::with(|dom| dom.set_attr(key, &ICON_COLOR, AttrValue::from(color), D_STYLE));
    match color {
        Prop::Static(color) => tint(color),
        Prop::Dynamic(read) => {
            effect(move || tint(read()));
        }
    }
}

/// Each variant's ink.
fn ink_of(variant: usize) -> &'static str {
    match variant {
        1 => "var(--destructive-text)",
        2 => "var(--success)",
        _ => "var(--foreground)",
    }
}

#[allow(non_snake_case)]
pub fn Alert(props: AlertProps) -> Node {
    props.render(|root, state| {
        let AlertState { title, description, variant, icon, children } = state;
        let variant = Prop::given_or(variant, "default".to_string()).map(|variant| variant_of(&variant));
        let control = {
            let label = Prop::given(title.clone()).zip(Prop::given(description.clone())).map(|(title, description)| title.or(description));
            let variant = variant.clone();
            derived(variant.is_dynamic() || label.is_dynamic(), move || {
                let role = if variant.get() == 1 { "alert" } else { "status" };
                let control = match label.get() {
                    Some(label) => ControlProps::new(role).label(label),
                    None => ControlProps::new(role),
                };
                AttrValue::shared(control)
            })
        };
        root.attr(&CONTROL, control);
        if let Some(icon) = &icon {
            tint_icon(icon, variant.clone().map(ink_of));
        }
        let title_ink = variant.clone().map(|variant| ink_of(variant).to_string());
        let description_ink = variant.map(|variant| if variant == 0 { "var(--muted-foreground)" } else { ink_of(variant) }.to_string());
        let content = children.map(Children::build);
        let title = shown_text(title, move |title| {
            let ink = title_ink.clone();
            create(Text, move |p| p.weight(600).color(ink).children(move || prop_text(title)))
        });
        let description = shown_text(description, move |text| {
            let ink = description_ink.clone();
            create(Text, move |p| p.size(13).color(ink).children(move || prop_text(text)))
        });
        let body = create(Column, move |p| p.gap(3).flex(1).children(move || (title, description, content)));
        root.children((icon, body));
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn a_destructive_alert_is_an_alert_named_by_its_description() {
        let mut view = Headless::new(|| view! { <Alert description="Broken" variant="destructive" /> }, None);
        let document = view.document();
        let control = &document["root"]["children"][0]["control"];
        assert_eq!(control["role"], "alert");
        assert_eq!(control["label"], "Broken");
    }

    #[test]
    fn its_icon_takes_the_ink() {
        let mut view = Headless::new(|| view! { <Alert title="Saved" variant="success" icon={<Icon name="check" />} /> }, None);
        let document = view.document();
        let alert = &document["root"]["children"][0];
        assert_eq!(alert["control"]["role"], "status");
        assert_eq!(alert["children"][0]["style"]["foreground"], alert["style"]["borderColor"]);
    }
}
