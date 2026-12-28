//! `<Typography variant>` (packages/core/src/form-controls.ts): a text in one of the type scale's
//! looks (`h1`…`h4`, `p` by default, `lead`, `large`, `small`, `muted`, `code`, `blockquote`),
//! under its own style.
use crate::dom::attr::AttrDef;
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_style::theme::ThemeColor;
use tarve_style::{Shared, Sides};

const VARIANTS: [&str; 11] = ["h1", "h2", "h3", "h4", "p", "lead", "large", "small", "muted", "code", "blockquote"];

static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };

fn sides(sides: Sides) -> StyleValue {
    StyleValue::Sides(Shared::new(sides))
}

fn font(size: f64, weight: f64) -> Style {
    Style::new().with(StyleKey::FontSize, size).with(StyleKey::FontWeight, weight)
}

/// Each variant's style, made once.
static LOOKS: LazyLock<Vec<Style>> = LazyLock::new(|| {
    VARIANTS
        .iter()
        .map(|variant| match *variant {
            "h1" => font(32.0, 700.0).with(StyleKey::LineHeight, 1.15),
            "h2" => font(26.0, 650.0).with(StyleKey::LineHeight, 1.2),
            "h3" => font(22.0, 600.0).with(StyleKey::LineHeight, 1.25),
            "h4" => font(18.0, 600.0).with(StyleKey::LineHeight, 1.3),
            "lead" => font(18.0, 400.0).with(StyleKey::Foreground, ThemeColor::MutedForeground),
            "large" => font(16.0, 600.0),
            "small" => font(12.0, 500.0),
            "muted" => font(13.0, 400.0).with(StyleKey::Foreground, ThemeColor::MutedForeground),
            "code" => Style::new()
                .with(StyleKey::Padding, sides(Sides { left: Some(6.into()), right: Some(6.into()), top: Some(3.into()), bottom: Some(3.into()) }))
                .with(StyleKey::Radius, 4)
                .overlay(&font(12.0, 500.0))
                .with(StyleKey::FontFamily, "monospace")
                .with(StyleKey::Background, ThemeColor::Muted),
            "blockquote" => font(14.0, 400.0)
                .with(StyleKey::Foreground, ThemeColor::MutedForeground)
                .with(StyleKey::BorderWidth, sides(Sides { left: Some(3.into()), ..Sides::default() }))
                .with(StyleKey::BorderColor, ThemeColor::Border)
                .with(StyleKey::Padding, sides(Sides { left: Some(12.into()), ..Sides::default() })),
            _ => font(14.0, 400.0).with(StyleKey::LineHeight, 1.6),
        })
        .collect()
});

fn look(el: &El) -> Style {
    let variant = el.attr(VARIANT.name).and_then(|value| VARIANTS.iter().position(|variant| *variant == value.as_text())).unwrap_or(4);
    LOOKS[variant].clone()
}

tag!(TypographyTag, "Typography", Kind { defaults: Some(look), ..Kind::text("Typography") }, [OWN]);

pub type TypographyProps = ElementProps<TypographyTag>;

#[allow(non_snake_case)]
pub fn Typography(props: TypographyProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<TypographyTag> => OWN {
        ["h1", "h2", "h3", "h4", "p", "lead", "large", "small", "muted", "code", "blockquote"]
        pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&VARIANT, variant.into_prop(), D_STYLE);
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
    fn a_variant_sets_the_type_and_the_style_wins() {
        let mut view = Headless::new(|| view! { <Typography variant="h2" style={{ fontSize: 30 }}>"Heading"</Typography> }, None);
        let document = view.document();
        let style = &document["root"]["children"][0]["style"];
        assert_eq!(style["fontSize"], 30);
        assert_eq!(style["fontWeight"], 650);
    }
}
