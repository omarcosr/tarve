//! `<Glass variant tint appearance radius material shadow merge blend>` (packages/core/src/
//! components/glass.ts `Glass`): a View made of Liquid Glass, what is behind it showing through
//! blurred and bent at its rounded edge under a light veil, with a bright rim. Also glass.ts's
//! functions for an app's own glass (`glassSurface`, `glassChrome`, `glassControl`, `glassPopup`,
//! `glassInk`, `glassWash`, `hoverLens`, `over`, `resolveGlass`; `glassLens` is glass.rs's).
//! Differs from TSX: `glass_control` takes `shadow` and `press`, `glass_popup` its radius and `hover_lens` its inside as a `(veil, blur)` pair as explicit parameters, where glass.ts takes option objects and defaults.
use super::glass::{self as glass_prop, GlassAppearance, GlassVariant, Resolved, object, shadow};
use super::layout::Container;
use crate::dom::attr::{AttrDef, AttrValue};
use crate::dom::kind::Kind;
use crate::dom::{D_STYLE, El, Node};
use crate::elements::{ElementProps, tag};
use crate::props::{IntoProp, Prop};
use crate::style::{Style, StyleKey, StyleValue};
use crate::surface::props;
use tarve_style::{List, Shadow};

crate::options! {
    /// Overrides of a glass's material (`material={{ blur: 20, refraction: 4 }}`).
    #[derive(Clone, Debug, PartialEq)]
    pub struct GlassMaterialOptions {
        /// Blur radius (px) of what is behind it, 0–64.
        pub blur: Option<f64>,
        pub saturate: Option<f64>,
        /// How far (px) the backdrop bends along the rounded edge.
        pub refraction: Option<f64>,
        /// Brightness 0–1 of the rim, the edge reflections and the sheen.
        pub highlight: Option<f64>,
        /// How much the flat part enlarges the backdrop, 0–0.3.
        pub magnify: Option<f64>,
        pub merge: Option<String>,
        pub blend: Option<f64>,
    }
}

/// A glass surface's options beside its variant and appearance (glass.ts `glassSurface`'s).
#[derive(Clone, Copy, Debug, Default)]
pub struct GlassSurfaceOptions<'a> {
    /// A colour laid over the veil.
    pub tint: Option<&'a str>,
    /// 26 by default.
    pub radius: Option<f64>,
    pub material: Option<&'a GlassMaterialOptions>,
    /// The drop shadow under the rim (on by default).
    pub shadow: Option<bool>,
    /// The name of the surface it fuses with (`merge`), `blend` px apart (32 by default).
    pub merge: Option<&'a str>,
    pub blend: Option<f64>,
}

/// A glass with its variant decided (glass.ts `ResolvedGlass`).
pub type ResolvedGlass = Resolved;

/// Little blur: what makes it glass is the lens, not the frost.
fn material(variant: GlassVariant) -> [(&'static str, f64); 5] {
    let [blur, saturate, refraction, highlight, magnify] = match variant {
        GlassVariant::Regular => [8.0, 1.6, 22.0, 1.0, 0.06],
        GlassVariant::Clear => [2.0, 1.25, 28.0, 1.0, 0.1],
        GlassVariant::Tinted => [6.0, 1.5, 18.0, 0.9, 0.06],
    };
    [("blur", blur), ("saturate", saturate), ("refraction", refraction), ("highlight", highlight), ("magnify", magnify)]
}

fn veil(appearance: GlassAppearance, variant: GlassVariant) -> &'static str {
    match (appearance, variant) {
        (GlassAppearance::Light, GlassVariant::Regular) => "#ffffff59",
        (GlassAppearance::Light, GlassVariant::Clear) => "#ffffff14",
        (GlassAppearance::Light, GlassVariant::Tinted) => "#ffffff33",
        (GlassAppearance::Dark, GlassVariant::Regular) => "#1c1c1e8c",
        (GlassAppearance::Dark, GlassVariant::Clear) => "#00000014",
        (GlassAppearance::Dark, GlassVariant::Tinted) => "#1c1c1e4d",
    }
}

fn inset(y: f64, color: &str) -> Shadow {
    Shadow { inset: Some(true), ..shadow(y, 1.0, color) }
}

/// The rim, inner light and drop shadow of glass (glass.ts `glassChrome`).
pub fn glass_chrome(appearance: GlassAppearance, drop: bool) -> Style {
    let light = appearance == GlassAppearance::Light;
    let mut shadows = vec![inset(1.0, if light { "#ffffff80" } else { "#ffffff33" }), inset(-1.0, if light { "#00000014" } else { "#00000059" })];
    if drop {
        shadows.push(shadow(10.0, 30.0, if light { "#00000033" } else { "#00000080" }));
        shadows.push(shadow(2.0, 6.0, "#0000001f"));
    }
    Style::new()
        .with(StyleKey::BorderWidth, 1)
        .with(StyleKey::BorderColor, StyleValue::from(if light { "#ffffff59" } else { "#ffffff26" }).coerce(StyleKey::BorderColor))
        .with(StyleKey::BoxShadow, StyleValue::Shadows(List::from(shadows)))
}

/// The whole style of a glass surface: veil, material, radius and chrome (glass.ts `glassSurface`).
pub fn glass_surface(variant: GlassVariant, appearance: GlassAppearance, options: &GlassSurfaceOptions) -> Style {
    let veil = veil(appearance, variant);
    let background = match options.tint.filter(|tint| !tint.is_empty()) {
        Some(tint) => glass_prop::over(tint, veil),
        None => veil.to_string(),
    };
    let mut fields: Vec<(&'static str, StyleValue)> = material(variant).iter().map(|(name, value)| (*name, StyleValue::from(*value))).collect();
    let mut set = |name: &'static str, value: StyleValue| match fields.iter_mut().find(|(known, _)| *known == name) {
        Some(field) => field.1 = value,
        None => fields.push((name, value)),
    };
    if appearance == GlassAppearance::Dark {
        set("highlight", StyleValue::from(0.55));
    }
    let merge = options.merge.filter(|merge| !merge.is_empty());
    if let Some(merge) = merge {
        set("merge", StyleValue::from(merge));
        set("blend", StyleValue::from(options.blend.unwrap_or(32.0)));
    }
    if let Some(material) = options.material {
        let numbers = [
            ("blur", material.blur),
            ("saturate", material.saturate),
            ("refraction", material.refraction),
            ("highlight", material.highlight),
            ("magnify", material.magnify),
        ];
        for (name, value) in numbers {
            if let Some(value) = value {
                set(name, StyleValue::from(value));
            }
        }
        if let Some(merge) = &material.merge {
            set("merge", StyleValue::from(merge.as_str()));
        }
        if let Some(blend) = material.blend {
            set("blend", StyleValue::from(blend));
        }
    }
    let style = Style::new()
        .with(StyleKey::Background, background)
        .with(StyleKey::Radius, options.radius.unwrap_or(26.0))
        .with(StyleKey::Glass, object(fields));
    match merge {
        // A merged box's outline is the fused surface's: a border or shadow would trace the box.
        Some(_) => style.with(StyleKey::BorderWidth, 0).with(StyleKey::BoxShadow, StyleValue::Shadows(List::from(Vec::new()))),
        None => style.overlay(&glass_chrome(appearance, options.shadow.unwrap_or(true))),
    }
}

/// The glass a `glass` prop asks for, its variant decided (glass.ts `resolveGlass`); `None` when
/// off.
pub fn resolve_glass(glass: &glass_prop::Glass) -> Option<ResolvedGlass> {
    glass.resolve()
}

/// The surface of a glass control (glass.ts `glassControl`): veil (or tint), control material, a
/// soft `shadow` and, with `press`, the lens swelling under the pointer.
pub fn glass_control(glass: &ResolvedGlass, radius: f64, shadow: bool, press: bool) -> Style {
    glass_prop::control_with(glass, radius, shadow, press)
}

/// The glass of a popup (glass.ts `glassPopup`, `radius` 16 there by default).
pub fn glass_popup(glass: &ResolvedGlass, radius: f64) -> Style {
    glass_prop::popup(glass, radius)
}

/// The ink of text and icons on the glass (glass.ts `glassInk`).
pub fn glass_ink(glass: &ResolvedGlass) -> &'static str {
    glass_prop::ink(glass)
}

/// The glass's ink at `percent` opacity (glass.ts `glassWash`): secondary text, hover washes.
pub fn glass_wash(glass: &ResolvedGlass, percent: f64) -> String {
    glass_prop::wash(glass, percent)
}

/// `top` composited over `bottom` (hex colours; `top` itself otherwise) (glass.ts `over`).
pub fn over(top: &str, bottom: &str) -> String {
    glass_prop::over(top, bottom)
}

/// The drop of glass the pointer raises over an item of a glass control (glass.ts `hoverLens`): a
/// View to lay as the item's first child, the item marked `group`. `inside`: the veil and frost of
/// the surface it sits in (a popup).
pub fn hover_lens(glass: &ResolvedGlass, radius: f64, inside: Option<(&str, f64)>) -> Node {
    let style = glass_prop::hover_lens(glass, radius, inside);
    crate::props::create(super::View, move |p| p.style(style))
}

macro_rules! glass_attrs {
    ($($name:ident = $tsx:literal;)*) => {
        $(static $name: AttrDef = AttrDef { name: $tsx, apply: |_, _| {} };)*
    };
}

glass_attrs! {
    VARIANT = "variant";
    TINT = "tint";
    APPEARANCE = "appearance";
    RADIUS = "radius";
    MATERIAL = "material";
    SHADOW = "shadow";
    MERGE = "merge";
    BLEND = "blend";
}

fn look(el: &El) -> Style {
    let text = |name: &str| el.attr(name).map(|value| value.as_text());
    let number = |name: &str| el.attr(name).and_then(AttrValue::as_number);
    let variant = text("variant").and_then(|variant| GlassVariant::from_name(&variant)).unwrap_or_default();
    let appearance = text("appearance").map_or(GlassAppearance::Light, |appearance| GlassAppearance::from(appearance.as_ref()));
    let tint = text("tint");
    let merge = text("merge");
    let options = GlassSurfaceOptions {
        tint: tint.as_deref(),
        radius: number("radius"),
        material: el.attr("material").and_then(|value| value.get::<GlassMaterialOptions>()),
        shadow: el.attr("shadow").map(AttrValue::as_bool),
        merge: merge.as_deref(),
        blend: number("blend"),
    };
    glass_surface(variant, appearance, &options)
}

tag!(GlassTag, "Glass", Kind { defaults: Some(look), ..Kind::block("Glass", "view") }, [SHORTHANDS, CONTAINER, OWN]);

impl Container for GlassTag {}

pub type GlassProps = ElementProps<GlassTag>;

#[allow(non_snake_case)]
pub fn Glass(props: GlassProps) -> Node {
    props.into_node()
}

props! {
    impl ElementProps<GlassTag> => OWN {
        /// `regular`: frosted, legible over anything. `clear`: barely tinted, over media.
        /// `tinted`: `tint` shows through strongly.
        ["clear", "regular", "tinted"]
        pub fn variant(self, variant: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&VARIANT, variant.into_prop(), D_STYLE);
            self
        }

        /// A colour over the veil, its alpha the strength.
        pub fn tint(self, tint: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&TINT, tint.into_prop(), D_STYLE);
            self
        }

        /// Light (by default) or dark rim and veil.
        ["dark", "light"]
        pub fn appearance(self, appearance: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&APPEARANCE, appearance.into_prop(), D_STYLE);
            self
        }

        /// Corner radius (26: a capsule 52 px tall).
        pub fn radius(self, radius: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&RADIUS, radius.into_prop(), D_STYLE);
            self
        }

        /// Overrides of the material.
        {object: GlassMaterialOptions}
        pub fn material(self, material: impl IntoProp<Prop<GlassMaterialOptions>>) -> Self {
            self.element().attr_marking(&MATERIAL, material.into_prop().map(AttrValue::shared), D_STYLE);
            self
        }

        /// The shadow under it (on by default).
        pub fn shadow(self, shadow: impl IntoProp<Prop<bool>>) -> Self {
            self.element().attr_marking(&SHADOW, shadow.into_prop(), D_STYLE);
            self
        }

        /// Glass boxes of one key fuse like drops of liquid where they come within `blend` px.
        pub fn merge(self, merge: impl IntoProp<Prop<String>>) -> Self {
            self.element().attr_marking(&MERGE, merge.into_prop(), D_STYLE);
            self
        }

        /// How far apart (px) two merged boxes start bridging (32), read from the key's first box.
        pub fn blend(self, blend: impl IntoProp<Prop<f64>>) -> Self {
            self.element().attr_marking(&BLEND, blend.into_prop(), D_STYLE);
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
    fn a_tinted_glass_lays_its_tint_over_the_veil() {
        let mut app = Headless::new(
            || view! { <Glass variant="tinted" tint="#3366ff40" radius={18} style={{ padding: 12 }}><Text>"inside"</Text></Glass> },
            None,
        );
        let glass = app.document()["root"]["children"][0].clone();
        assert_eq!(glass["kind"], json!("view"), "{glass}");
        assert_eq!(glass["style"]["radius"], json!(18), "{glass}");
        assert_eq!(glass["style"]["padding"], json!(12), "{glass}");
        assert_eq!(glass["style"]["glass"]["refraction"], json!(18), "{glass}");
        assert_eq!(glass["style"]["borderWidth"], json!(1), "{glass}");
    }

    #[test]
    fn merged_glass_has_no_outline_and_its_style_follows_its_props() {
        let merged = signal(String::from("bar"));
        let handle = merged;
        let mut app = Headless::new(move || view! { <Glass merge={handle} material={{ blur: 20 }} /> }, None);
        let glass = app.document()["root"]["children"][0].clone();
        assert_eq!(glass["style"]["glass"]["merge"], json!("bar"), "{glass}");
        assert_eq!(glass["style"]["glass"]["blend"], json!(32), "{glass}");
        assert_eq!(glass["style"]["glass"]["blur"], json!(20), "{glass}");
        assert_eq!(glass["style"]["borderWidth"], json!(0), "{glass}");
        merged.set(String::new());
        app.advance(std::time::Duration::ZERO);
        let glass = app.document()["root"]["children"][0].clone();
        assert_eq!(glass["style"]["borderWidth"], json!(1), "unmerged: the rim again: {glass}");
    }
}
