//! `<Button variant size glass>` (packages/core/src/components/button.ts): a native `button` holding
//! its label as written, or a `pressable` laying out its children in a row when they hold elements:
//! they inherit its font and ink (`composedContent`; the disabled ink while it is disabled), and the
//! text under it is its accessible label. Its look is its size's base style and its variant's
//! colours (theme.ts `buttonVariants`), or the variant as glass, under its own style.
use super::glass::{self, Glass, GlassVariant, Resolved};
use crate::dom::attr::AttrDef;
use crate::dom::kind::{Content, Kind};
use crate::dom::{D_STYLE, Dom, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, tokens};
use crate::surface::props;
use crate::view::View;
use std::sync::LazyLock;
use tarve_native::host::Node as NativeNode;
use tarve_style::theme::{ButtonVariant, ThemeColor, button_variant};
use tarve_style::{Shared, Sides, StyleValue};

/// `buttonVariants`: each variant's colours.
pub const BUTTON_VARIANTS: [&str; 5] = ["default", "secondary", "outline", "ghost", "destructive"];
const SIZES: [(&str, f64); 3] = [("sm", 32.0), ("default", 36.0), ("lg", 40.0)];

/// `{ left, right }` padding.
fn sides(horizontal: f64) -> StyleValue {
    StyleValue::Sides(Shared::new(Sides { left: Some(horizontal.into()), right: Some(horizontal.into()), ..Sides::default() }))
}

fn variant(index: usize) -> ButtonVariant {
    ButtonVariant::from_name(BUTTON_VARIANTS[index]).unwrap_or(ButtonVariant::Default)
}

/// Every variant and size's style, made once.
static LOOKS: LazyLock<Vec<Style>> = LazyLock::new(|| {
    let mut looks = Vec::with_capacity(BUTTON_VARIANTS.len() * SIZES.len());
    for index in 0..BUTTON_VARIANTS.len() {
        for (_, height) in SIZES {
            let base = Style::new()
                .with(StyleKey::Height, height)
                .with(StyleKey::Padding, sides(14.0))
                .with(StyleKey::Radius, tokens::RADIUS_SM)
                .with(StyleKey::FontSize, 14)
                .with(StyleKey::LineHeight, tokens::LINE_HEIGHT)
                .with(StyleKey::FontWeight, 500)
                .with(StyleKey::UserSelect, "none")
                .with(StyleKey::Align, "center")
                .with(StyleKey::Justify, "center")
                .with(
                    StyleKey::Disabled,
                    Style::new().with(StyleKey::Background, ThemeColor::Disabled).with(StyleKey::Foreground, ThemeColor::DisabledForeground),
                )
                .with(StyleKey::Shrink, 0);
            looks.push(base.overlay(&button_variant(variant(index))));
        }
    }
    looks
});

static VARIANT: AttrDef = AttrDef { name: "variant", apply: |_, _| {} };
static SIZE: AttrDef = AttrDef { name: "size", apply: |_, _| {} };

fn pick(el: &El, name: &str, options: &[&str], fallback: usize) -> usize {
    el.attr(name).and_then(|value| options.iter().position(|option| *option == value.as_text())).unwrap_or(fallback)
}

fn look(el: &El) -> Style {
    let variant = pick(el, "variant", &BUTTON_VARIANTS, 0);
    let size = pick(el, "size", &SIZES.map(|(name, _)| name), 1);
    match glass::resolved(el) {
        Some(glass) => glass_look(&glass, BUTTON_VARIANTS[variant], SIZES[size].1),
        None => LOOKS[variant * SIZES.len() + size].clone(),
    }
}

/// The variant's look as glass (button.ts `glassButton`): plain glass, red-tinted for
/// `destructive`, clear for `ghost`.
fn glass_look(glass: &Resolved, variant: &str, height: f64) -> Style {
    let tint = glass.tint.clone().or_else(|| (variant == "destructive").then(|| "var(--destructive)/85".to_string()));
    let ghost = variant == "ghost" && tint.is_none();
    let resolved = Resolved { variant: if ghost { GlassVariant::Clear } else { glass.variant }, tint, appearance: glass.appearance };
    Style::new()
        .with(StyleKey::Height, height)
        .with(StyleKey::FontSize, 14)
        .with(StyleKey::LineHeight, tokens::LINE_HEIGHT)
        .with(StyleKey::FontWeight, 600)
        .with(StyleKey::UserSelect, "none")
        .with(StyleKey::Align, "center")
        .with(StyleKey::Justify, "center")
        .with(StyleKey::Shrink, 0)
        .overlay(&glass::control(&resolved, height / 2.0, !ghost))
        .with(StyleKey::Padding, sides((height * 0.45).round()))
        .with(StyleKey::Disabled, Style::new().with(StyleKey::Opacity, 0.45))
}

/// Text only: a native button with its label; anything else: a pressable holding it.
fn resolve(dom: &Dom, el: &El) -> (&'static str, Content) {
    if dom.holds_elements(&el.children) { ("pressable", Content::Block) } else { ("button", Content::Text) }
}

fn finish(_: &Dom, _: &El, node: &mut NativeNode, style: &mut Style) {
    if node.kind_name() == "pressable" {
        if !style.contains(StyleKey::Direction) {
            style.set(StyleKey::Direction, "row");
        }
        if !style.contains(StyleKey::Gap) {
            style.set(StyleKey::Gap, 8);
        }
    }
}

tag!(
    ButtonTag,
    "Button",
    Kind {
        native: "button",
        interactive: true,
        defaults: Some(look),
        resolve: Some(resolve),
        finish: Some(finish),
        composed: true,
        // `resolve` reads whether its children are elements (a composed one keeps nothing),
        // `finish` the node and resolved style.
        pure: true,
        ..Kind::text("Button")
    },
    [OWN]
);

pub type ButtonProps = ElementProps<ButtonTag>;

#[allow(non_snake_case)]
pub fn Button(props: ButtonProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<ButtonTag> => OWN {
        ["default", "secondary", "outline", "ghost", "destructive"]
        pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&VARIANT, variant.into_prop(), D_STYLE);
            self
        }

        ["sm", "default", "lg"]
        pub fn size(self, size: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&SIZE, size.into_prop(), D_STYLE);
            self
        }

        /// Liquid Glass capsule: `true`, a variant or options (`GlassOptions::new().tint(..)`).
        /// `destructive` tints it red, `ghost` is clear glass without a shadow.
        [false, true, "regular", "clear", "tinted"]
        {object: glass::GlassOptions}
        pub fn glass(self, glass: impl IntoProp<Prop<Glass>>) -> Self {
            glass::hold(self.element(), glass.into_prop());
            self
        }

        pub fn children<V: View>(self, children: impl FnOnce() -> V) -> Self {
            self.lazy_children(children)
        }
    }
}
