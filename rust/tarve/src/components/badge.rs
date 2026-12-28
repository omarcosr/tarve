//! `<Badge variant>` (packages/core/src/controls.ts): a small rounded label in its variant's colours;
//! what it holds is the text, in its style's `foreground` or the variant's.
use super::Text;
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{Children, IntoProp, Prop, create};
use crate::style::{Style, StyleKey, StyleValue, tokens};
use crate::surface::props;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

const VARIANTS: [&str; 4] = ["default", "secondary", "outline", "destructive"];

/// Each variant's background and ink.
const COLOURS: [(ThemeColor, ThemeColor); 4] = [
    (ThemeColor::Primary, ThemeColor::PrimaryForeground),
    (ThemeColor::Secondary, ThemeColor::SecondaryForeground),
    (ThemeColor::Card, ThemeColor::Foreground),
    (ThemeColor::Destructive, ThemeColor::DestructiveForeground),
];

/// What a Badge's builder holds beside its element.
#[derive(Default)]
pub struct BadgeState {
    variant: Option<Prop<String>>,
    children: Option<Children>,
}

static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };

/// Each variant's look, made once.
static LOOKS: LazyLock<[Style; 4]> = LazyLock::new(|| {
    std::array::from_fn(|index| {
        let padding = Sides { left: Some(8.into()), right: Some(8.into()), top: Some(3.into()), bottom: Some(3.into()) };
        let (background, ink) = COLOURS[index];
        let look = Style::new()
            .with(StyleKey::Padding, tarve_style::StyleValue::Sides(Shared::new(padding)))
            .with(StyleKey::Radius, tokens::RADIUS_SM)
            .with(StyleKey::Shrink, 0)
            .with(StyleKey::Background, background)
            .with(StyleKey::Foreground, ink);
        if VARIANTS[index] == "outline" { look.with(StyleKey::BorderWidth, 1).with(StyleKey::BorderColor, ThemeColor::Border) } else { look }
    })
});

fn index(variant: &str) -> usize {
    VARIANTS.iter().position(|known| *known == variant).unwrap_or(0)
}

fn look(el: &El) -> Style {
    LOOKS[el.attr(VARIANT.name).map_or(0, |value| index(&value.as_text()))].clone()
}

tag!(BadgeTag, "Badge", Kind { defaults: Some(look), ..Kind::block("Badge", "view") }, [OWN], state = BadgeState);

pub type BadgeProps = ElementProps<BadgeTag>;

props! {
    impl ElementProps<BadgeTag> => OWN {
        ["default", "secondary", "outline", "destructive"]
        pub fn variant(mut self, variant: impl IntoProp<Prop<String>>) -> Self {
            let variant = variant.into_prop();
            self.element().attr_marking(&VARIANT, variant.clone(), D_STYLE);
            self.state.variant = Some(variant);
            self
        }

        pub fn children<V: crate::view::View>(mut self, children: impl FnOnce() -> V + 'static) -> Self {
            self.state.children = Some(Children::new(children));
            self
        }
    }
}

#[allow(non_snake_case)]
pub fn Badge(props: BadgeProps) -> Node {
    props.render(|root, state| {
        let BadgeState { variant, children } = state;
        let variant = Prop::given_or(variant, String::new());
        // Its style's `foreground`, else its variant's.
        let ink = root.watched(|el| el.own_style().get(StyleKey::Foreground).cloned()).zip(variant).map(|(own, variant)| {
            own.unwrap_or_else(|| StyleValue::from(format!("var(--{})", COLOURS[index(&variant)].1.css_name())))
        });
        let text = create(Text, move |p| p.size(12).weight(500).style_key(StyleKey::Foreground, ink).children(move || children.map(Children::build)));
        root.children(text);
        root.into_node()
    })
}

#[cfg(test)]
mod tests {
    use super::super::checkbox::tests::{find, follows, styled};
    use crate::prelude::*;
    use crate::testing::Headless;

    #[test]
    fn variant_follows_its_prop() {
        for (a, b) in [("default", "destructive"), ("destructive", "outline"), ("outline", "secondary")] {
            follows(a.to_string(), b.to_string(), |variant: Prop<String>| view! { <Badge variant={variant}>"new"</Badge> });
        }
        follows(String::from("#123456"), String::from("#654321"), |ink: Prop<String>| view! { <Badge style={styled(crate::style::StyleKey::Foreground, ink)}>"new"</Badge> });
    }

    #[test]
    fn its_text_takes_the_variant_ink_or_its_own() {
        let mut app = Headless::new(
            || {
                view! {
                    <Column>
                        <Badge id="plain">"new"</Badge>
                        <Badge id="red" variant="destructive">"!"</Badge>
                        <Badge id="own" variant="outline" style={{ foreground: "#123456" }}>"mine"</Badge>
                    </Column>
                }
            },
            None,
        );
        let document = app.document();
        let ink = |id: &str| find(&document["root"], id).unwrap()["children"][0]["style"]["foreground"].clone();
        assert_ne!(ink("plain"), ink("red"));
        assert_eq!(find(&document["root"], "own").unwrap()["style"]["borderWidth"], 1);
        assert_eq!(ink("own"), find(&document["root"], "own").unwrap()["style"]["foreground"]);
        assert_eq!(find(&document["root"], "red").unwrap()["children"][0]["text"], "!");
    }
}
