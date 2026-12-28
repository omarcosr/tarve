//! The `glass` prop of controls (packages/core/src/components/glass.ts): a control as a small lens
//! of Liquid Glass, its veil and ink after the theme or a light or dark appearance.
//! Differs from TSX: `glass_lens` takes `selected: bool` where glass.ts `glassLens` takes `"hover" | "selected"`.
use crate::dom::attr::AttrDef;
use crate::dom::{D_STYLE, El, Element};
use crate::props::{IntoProp, IntoPropValue, Prop, StandIn};
use crate::style::{Style, StyleKey, StyleValue};
use tarve_style::{Field, List, Shadow, Text};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlassVariant {
    /// Frosted, legible over anything.
    #[default]
    Regular,
    /// Barely tinted, for controls over media.
    Clear,
    /// The tint shows through strongly.
    Tinted,
}

impl GlassVariant {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::Clear => "clear",
            Self::Tinted => "tinted",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "regular" => Some(Self::Regular),
            "clear" => Some(Self::Clear),
            "tinted" => Some(Self::Tinted),
            _ => None,
        }
    }
}

impl From<&str> for GlassVariant {
    fn from(name: &str) -> Self {
        Self::from_name(name).unwrap_or_default()
    }
}

/// `variant: "clear"`: a variant by name (an unknown one is `regular`).
impl IntoProp<Option<GlassVariant>> for &str {
    fn into_prop(self) -> Option<GlassVariant> {
        Some(GlassVariant::from(self))
    }
}

/// Light or dark glass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlassAppearance {
    Light,
    Dark,
}

impl From<&str> for GlassAppearance {
    fn from(name: &str) -> Self {
        if name == "dark" {
            Self::Dark
        } else {
            Self::Light
        }
    }
}

/// `appearance: "dark"`.
impl IntoProp<Option<GlassAppearance>> for &str {
    fn into_prop(self) -> Option<GlassAppearance> {
        Some(GlassAppearance::from(self))
    }
}

crate::options! {
    /// The options of `glass`: the variant (`regular` by default), a tint (the alpha its strength;
    /// a theme token with an alpha works too) and the appearance (by default it follows the theme).
    #[derive(Clone, Debug, PartialEq)]
    pub struct GlassOptions {
        pub variant: Option<GlassVariant>,
        pub tint: Option<String>,
        pub appearance: Option<GlassAppearance>,
    }
}

impl GlassOptions {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The `glass` prop of a control (Button, Input): off (`false`), the `regular` material
/// (`true`), a variant (`"clear"`) or options.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glass {
    pub options: Option<GlassOptions>,
}

impl Glass {
    /// The variant decided (glass.ts `resolveGlass`); `None` when off.
    pub(crate) fn resolve(&self) -> Option<Resolved> {
        self.options.as_ref().map(|options| Resolved {
            variant: options.variant.unwrap_or_default(),
            tint: options.tint.clone(),
            appearance: options.appearance,
        })
    }
}

impl IntoProp<Prop<Glass>> for Glass {
    fn into_prop(self) -> Prop<Glass> {
        Prop::Static(self)
    }
}

/// Off, while an `Option` leaves `glass` out.
impl StandIn for Glass {
    fn stand_in() -> Self {
        Self::default()
    }
}

impl IntoPropValue<Glass> for bool {
    fn into_prop_value(self) -> Glass {
        Glass {
            options: self.then(GlassOptions::default),
        }
    }
}

impl IntoPropValue<Glass> for &str {
    fn into_prop_value(self) -> Glass {
        Glass {
            options: Some(GlassOptions::new().variant(self)),
        }
    }
}

/// `glass={{ tint: "#f00a", appearance: "dark" }}`.
impl IntoPropValue<Glass> for GlassOptions {
    fn into_prop_value(self) -> Glass {
        Glass {
            options: Some(self),
        }
    }
}

impl IntoProp<Prop<Glass>> for bool {
    fn into_prop(self) -> Prop<Glass> {
        Prop::Static(<Self as IntoPropValue<Glass>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<Glass>> for &str {
    fn into_prop(self) -> Prop<Glass> {
        Prop::Static(<Self as IntoPropValue<Glass>>::into_prop_value(self))
    }
}

impl IntoProp<Prop<Glass>> for GlassOptions {
    fn into_prop(self) -> Prop<Glass> {
        Prop::Static(<Self as IntoPropValue<Glass>>::into_prop_value(self))
    }
}

static GLASS: AttrDef = AttrDef {
    name: "glass",
    apply: |_, _| {},
};
static GLASS_TINT: AttrDef = AttrDef {
    name: "glassTint",
    apply: |_, _| {},
};
static GLASS_APPEARANCE: AttrDef = AttrDef {
    name: "glassAppearance",
    apply: |_, _| {},
};

/// Holds a control's `glass` as attributes its look reads back (`resolved`, followed by `watched`);
/// a change compiles its style again. Left out (`Prop::maybe`), the attributes go.
pub(crate) fn hold(element: &Element, glass: Prop<Glass>) {
    let parts = glass.map(|Glass { options }| match options {
        Some(options) => (
            options.variant.unwrap_or_default().name(),
            options.tint.unwrap_or_default(),
            match options.appearance {
                Some(GlassAppearance::Dark) => "dark",
                Some(GlassAppearance::Light) => "light",
                None => "",
            },
        ),
        None => ("", String::new(), ""),
    });
    element.attr_marking(&GLASS, parts.clone().map(|(variant, ..)| variant), D_STYLE);
    element.attr_marking(&GLASS_TINT, parts.clone().map(|(_, tint, _)| tint), D_STYLE);
    element.attr_marking(
        &GLASS_APPEARANCE,
        parts.map(|(.., appearance)| appearance),
        D_STYLE,
    );
}

/// The `glass` `hold` gave the element, resolved (glass.ts `resolveGlass`); `None` when off.
pub(crate) fn resolved(el: &El) -> Option<Resolved> {
    let variant = GlassVariant::from_name(&el.attr("glass")?.as_text())?;
    let text = |name: &str| {
        el.attr(name)
            .map(|value| value.as_text().into_owned())
            .filter(|text| !text.is_empty())
    };
    Some(Resolved {
        variant,
        tint: text("glassTint"),
        appearance: text("glassAppearance").map(|name| GlassAppearance::from(name.as_str())),
    })
}

/// Glass with its variant decided (glass.ts `ResolvedGlass`).
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub variant: GlassVariant,
    pub tint: Option<String>,
    pub appearance: Option<GlassAppearance>,
}

/// Controls are small lenses: less frost and a deeper bend than a bar, and no drawn border.
fn control_material(variant: GlassVariant) -> [(&'static str, f64); 5] {
    let [blur, saturate, refraction, highlight, magnify] = match variant {
        GlassVariant::Regular => [10.0, 1.6, 30.0, 1.0, 0.1],
        GlassVariant::Clear => [3.0, 1.35, 34.0, 1.0, 0.14],
        GlassVariant::Tinted => [8.0, 1.5, 26.0, 0.9, 0.08],
    };
    [
        ("blur", blur),
        ("saturate", saturate),
        ("refraction", refraction),
        ("highlight", highlight),
        ("magnify", magnify),
    ]
}

fn control_veil_of(appearance: GlassAppearance, variant: GlassVariant) -> &'static str {
    match (appearance, variant) {
        (GlassAppearance::Light, GlassVariant::Regular) => "#ffffff38",
        (GlassAppearance::Light, GlassVariant::Clear) => "#ffffff0d",
        (GlassAppearance::Light, GlassVariant::Tinted) => "#ffffff24",
        (GlassAppearance::Dark, GlassVariant::Regular) => "#00000059",
        (GlassAppearance::Dark, GlassVariant::Clear) => "#0000001a",
        (GlassAppearance::Dark, GlassVariant::Tinted) => "#00000038",
    }
}

/// The theme-following veil: the theme's card colour at an alpha (percent).
fn auto_veil(variant: GlassVariant) -> u32 {
    match variant {
        GlassVariant::Regular => 22,
        GlassVariant::Clear => 5,
        GlassVariant::Tinted => 14,
    }
}

const PRESS_GLOW: &str = "radial-gradient(circle at 50% 50%, #ffffff47, #ffffff00 72%)";

/// `#rgb`/`#rrggbb`/`#rrggbbaa` as [r, g, b, a] in 0–1.
fn hex_channels(color: &str) -> Option<[f64; 4]> {
    let hex = color.trim().trim_start_matches('#');
    let full = match hex.len() {
        3 => hex
            .chars()
            .flat_map(|c| [c, c])
            .chain("ff".chars())
            .collect::<String>(),
        6 => format!("{hex}ff"),
        _ => hex.to_string(),
    };
    if full.len() != 8 || !full.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| {
        u8::from_str_radix(&full[at..at + 2], 16)
            .map(|value| f64::from(value) / 255.0)
            .ok()
    };
    Some([channel(0)?, channel(2)?, channel(4)?, channel(6)?])
}

/// `top` composited over `bottom`; `top` unchanged when either is not a hex colour.
pub(crate) fn over(top: &str, bottom: &str) -> String {
    let (Some(a), Some(b)) = (hex_channels(top), hex_channels(bottom)) else {
        return top.to_string();
    };
    let alpha = a[3] + b[3] * (1.0 - a[3]);
    if alpha <= 0.0 {
        return "#00000000".into();
    }
    let hex = |value: f64| format!("{:02x}", (value.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mix = |index: usize| (a[index] * a[3] + b[index] * b[3] * (1.0 - a[3])) / alpha;
    format!(
        "#{}{}{}{}",
        hex(mix(0)),
        hex(mix(1)),
        hex(mix(2)),
        hex(alpha)
    )
}

fn control_veil(glass: &Resolved, boost: u32) -> String {
    match glass.appearance {
        Some(appearance) => {
            let veil = control_veil_of(appearance, glass.variant);
            if boost == 0 {
                return veil.to_string();
            }
            over(
                if appearance == GlassAppearance::Dark {
                    "#ffffff0f"
                } else {
                    "#ffffff1f"
                },
                veil,
            )
        }
        None => format!(
            "var(--card)/{}",
            (auto_veil(glass.variant) + boost).min(100)
        ),
    }
}

/// The ink of text and icons on the glass.
pub(crate) fn ink(glass: &Resolved) -> &'static str {
    if glass.tint.is_some() {
        return "#ffffff";
    }
    match glass.appearance {
        Some(GlassAppearance::Dark) => "#ffffff",
        Some(GlassAppearance::Light) => "#1c1c1e",
        None => "var(--foreground)",
    }
}

/// An object value (`{ duration: 520, easing: "spring" }`).
pub(crate) fn object(fields: impl IntoIterator<Item = (&'static str, StyleValue)>) -> StyleValue {
    let fields: Vec<Field> = fields
        .into_iter()
        .map(|(name, value)| Field {
            name: Text::from(name),
            value,
        })
        .collect();
    StyleValue::Object(List::from(fields))
}

fn material(entries: &[(&'static str, f64)]) -> StyleValue {
    object(
        entries
            .iter()
            .map(|(key, value)| (*key, StyleValue::from(*value))),
    )
}

/// The material one or two steps more liquid: a control's hover and press.
fn swell(entries: &[(&'static str, f64); 5], step: f64) -> StyleValue {
    let mut swollen = *entries;
    for (key, value) in &mut swollen {
        match *key {
            "refraction" => *value += 6.0 * step,
            "magnify" => *value += 0.03 * step,
            "highlight" => *value = (*value + 0.2 * step).min(1.0),
            _ => {}
        }
    }
    material(&swollen)
}

/// The ink of the glass at `percent` opacity (glass.ts `glassWash`): secondary text, washes.
pub(crate) fn wash(glass: &Resolved, percent: f64) -> String {
    if glass.appearance.is_some() || glass.tint.is_some() {
        let base = if ink(glass) == "#ffffff" {
            "#ffffff"
        } else {
            "#1c1c1e"
        };
        return format!("{base}{:02x}", (percent * 2.55).round() as u8);
    }
    format!("var(--foreground)/{}", crate::props::number(percent))
}

/// The veil of a popup's glass (glass.ts `popupVeil`).
pub(crate) fn popup_veil(glass: &Resolved) -> &'static str {
    match glass.appearance {
        Some(GlassAppearance::Dark) => "#1c1c1e73",
        Some(GlassAppearance::Light) => "#ffffff66",
        None => "var(--card)/40",
    }
}

/// The frost of a popup's glass.
pub(crate) const POPUP_BLUR: f64 = 26.0;

pub(crate) fn shadow(y: f64, blur: f64, color: &str) -> Shadow {
    Shadow {
        x: None,
        y: Some(y),
        blur: Some(blur),
        spread: None,
        color: StyleValue::from(color).coerce(StyleKey::Foreground),
        inset: None,
    }
}

/// The glass of a popup (glass.ts `glassPopup`): frostier than a control.
pub(crate) fn popup(glass: &Resolved, radius: f64) -> Style {
    let dark = glass.appearance == Some(GlassAppearance::Dark);
    let plain = Resolved {
        tint: None,
        ..glass.clone()
    };
    Style::new()
        .with(StyleKey::Background, popup_veil(glass))
        .with(StyleKey::Radius, radius)
        .with(
            StyleKey::Glass,
            material(&[
                ("blur", POPUP_BLUR),
                ("saturate", 1.4),
                ("refraction", 18.0),
                ("highlight", if dark { 0.6 } else { 1.0 }),
                ("magnify", 0.04),
            ]),
        )
        .with(StyleKey::BorderWidth, 0)
        .with(
            StyleKey::BoxShadow,
            StyleValue::Shadows(List::from(vec![
                shadow(14.0, 40.0, if dark { "#00000073" } else { "#00000029" }),
                shadow(2.0, 6.0, "#0000001a"),
            ])),
        )
        .with(StyleKey::Foreground, ink(&plain))
}

/// The drop of glass the pointer raises over an item of a glass control (glass.ts `hoverLens`), as
/// a View's style: laid as the item's first child, the item marked `group`. `inside`: the veil and
/// frost of the surface it sits in (a popup).
pub(crate) fn hover_lens(glass: &Resolved, radius: f64, inside: Option<(&str, f64)>) -> Style {
    let veil = match glass.appearance {
        Some(GlassAppearance::Dark) => "#ffffff0f".to_string(),
        Some(GlassAppearance::Light) => "#ffffff26".to_string(),
        None => "var(--card)/15".to_string(),
    };
    let (background, blur) = match inside {
        Some((surface, blur)) => (over("#ffffff1f", surface), blur),
        None => (veil, 10.0),
    };
    let scale = |value: f64| object([("scale", StyleValue::from(value))]);
    Style::new()
        .with(StyleKey::Position, "absolute")
        .with(StyleKey::Top, 0)
        .with(StyleKey::Left, 0)
        .with(StyleKey::Right, 0)
        .with(StyleKey::Bottom, 0)
        .with(StyleKey::Radius, radius)
        .with(StyleKey::PointerEvents, "none")
        .with(StyleKey::Background, background)
        .with(
            StyleKey::Glass,
            material(&[
                ("blur", blur),
                ("saturate", 1.6),
                ("refraction", 16.0),
                ("highlight", 1.0),
                ("magnify", 0.1),
            ]),
        )
        .with(StyleKey::Opacity, 0)
        .with(StyleKey::Transform, scale(0.86).coerce(StyleKey::Transform))
        .with(
            StyleKey::GroupHover,
            Style::new()
                .with(StyleKey::Opacity, 1)
                .with(StyleKey::Transform, scale(1.0).coerce(StyleKey::Transform)),
        )
        .with(
            StyleKey::Transition,
            object([
                (
                    "opacity",
                    object([
                        ("duration", StyleValue::from(220)),
                        ("easing", StyleValue::from("easeOut")),
                    ]),
                ),
                (
                    "transform",
                    object([
                        ("duration", StyleValue::from(520)),
                        ("easing", StyleValue::from("spring")),
                    ]),
                ),
            ]),
        )
}

/// A drop of glass inside a glass control: a hover (`selected` false) or the chosen item
/// (glass.ts `glassLens`, `"hover"` or `"selected"`).
pub fn glass_lens(glass: &Resolved, selected: bool) -> Style {
    let veil = match glass.appearance {
        Some(GlassAppearance::Dark) => {
            (if selected { "#ffffff1f" } else { "#ffffff0f" }).to_string()
        }
        Some(GlassAppearance::Light) => {
            (if selected { "#ffffff4d" } else { "#ffffff26" }).to_string()
        }
        None => format!("var(--card)/{}", if selected { 30 } else { 15 }),
    };
    let refraction = if selected { 24.0 } else { 16.0 };
    let magnify = if selected { 0.16 } else { 0.1 };
    Style::new().with(StyleKey::Background, veil).with(
        StyleKey::Glass,
        material(&[
            ("blur", 10.0),
            ("saturate", 1.6),
            ("refraction", refraction),
            ("highlight", 1.0),
            ("magnify", magnify),
        ]),
    )
}

/// The surface of a glass control (glass.ts `glassControl`): veil (or tint), control material, a
/// soft shadow and the liquid press.
pub(crate) fn control(glass: &Resolved, radius: f64, shadow: bool) -> Style {
    control_with(glass, radius, shadow, true)
}

/// `control`, the press (the lens swelling under the pointer, lit when pressed) on or off.
pub(crate) fn control_with(glass: &Resolved, radius: f64, shadow: bool, press: bool) -> Style {
    let veil = control_veil(glass, 0);
    let background = match &glass.tint {
        Some(tint) => over(tint, &veil),
        None => veil,
    };
    let dark = glass.appearance == Some(GlassAppearance::Dark);
    let mut entries = control_material(if glass.tint.is_some() {
        GlassVariant::Tinted
    } else {
        glass.variant
    });
    if dark {
        entries[3].1 = 0.6;
    }
    let mut hover = Style::new();
    if glass.tint.is_none() {
        hover.set(StyleKey::Background, control_veil(glass, 12));
    }
    hover.set(StyleKey::Glass, swell(&entries, 1.0));
    if press {
        hover.set(StyleKey::Transform, "scale(1.02)");
    }
    let shadows = if shadow {
        let color = StyleValue::from(if dark { "#00000040" } else { "#00000012" })
            .coerce(StyleKey::Foreground);
        vec![Shadow {
            x: None,
            y: Some(4.0),
            blur: Some(18.0),
            spread: None,
            color,
            inset: None,
        }]
    } else {
        Vec::new()
    };
    let spring = || {
        object([
            ("duration", StyleValue::from(520)),
            ("easing", StyleValue::from("spring")),
        ])
    };
    let style = Style::new()
        .with(StyleKey::Background, background)
        .with(StyleKey::Radius, radius)
        .with(StyleKey::Glass, material(&entries))
        .with(StyleKey::BorderWidth, 0)
        .with(
            StyleKey::BoxShadow,
            StyleValue::Shadows(List::from(shadows)),
        )
        .with(StyleKey::Foreground, ink(glass))
        .with(
            StyleKey::Transition,
            object([
                ("transform", spring()),
                ("glass", spring()),
                ("background", object([("duration", StyleValue::from(240))])),
            ]),
        )
        .with(StyleKey::Hover, hover);
    if !press {
        return style;
    }
    style.with(
        StyleKey::Active,
        Style::new()
            .with(StyleKey::Glass, swell(&entries, 2.0))
            .with(StyleKey::Transform, "scale(1.07)")
            .with(
                StyleKey::BackgroundLayers,
                StyleValue::List(List::from(vec![StyleValue::from(PRESS_GLOW)])),
            ),
    )
}
