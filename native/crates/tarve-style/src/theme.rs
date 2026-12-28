//! Themes: colours by token (`var(--primary)`), the built-in light and dark themes, how a style's
//! tokens and CSS colours resolve for a theme, button variants and the focus outline
//! (packages/core/src/theme.ts; go/tarve/theme.go is the same port).
use crate::css::color::{ColorContext, System};
use crate::{
    Field, Gradient, GradientStop, HostKey, Rgba, Shadow, Shared, Style, StyleData, StyleKey,
    StyleValue, StyleValueKind, Text, Token,
};
use std::borrow::Cow;
use std::cell::Cell;

macro_rules! theme_colors {
    ($($variant:ident $field:ident $name:literal $css:literal),* $(,)?) => {
        /// A theme colour token's name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum ThemeColor { $($variant),* }

        impl ThemeColor {
            /// Every token, in `ThemeColors` order.
            pub const ALL: &'static [ThemeColor] = &[$(ThemeColor::$variant),*];

            /// The camelCase name (`primaryForeground`).
            pub const fn name(self) -> &'static str {
                match self { $(ThemeColor::$variant => $name),* }
            }

            /// The CSS custom property's name (`primary-foreground`).
            pub const fn css_name(self) -> &'static str {
                match self { $(ThemeColor::$variant => $css),* }
            }

            pub fn from_name(name: &str) -> Option<ThemeColor> {
                match name { $($name => Some(ThemeColor::$variant),)* _ => None }
            }

            pub fn from_css_name(name: &str) -> Option<ThemeColor> {
                match name { $($css => Some(ThemeColor::$variant),)* _ => None }
            }
        }

        /// A theme's colours, each any CSS colour (`AccentColor` takes the system's accent).
        /// `selection_inactive` unset takes `selection`'s grey.
        #[derive(Clone, Debug, PartialEq)]
        pub struct ThemeColors { $(pub $field: Cow<'static, str>),* }

        impl ThemeColors {
            /// The colour of `token` as the theme writes it (`None`: `selectionInactive` unset).
            pub fn get(&self, token: ThemeColor) -> Option<&str> {
                let value: &str = match token { $(ThemeColor::$variant => &self.$field),* };
                (!value.is_empty()).then_some(value)
            }

            /// Sets `token`'s colour.
            pub fn set(&mut self, token: ThemeColor, value: impl Into<Cow<'static, str>>) {
                match token { $(ThemeColor::$variant => self.$field = value.into()),* }
            }
        }
    };
}

theme_colors! {
    Background background "background" "background",
    Card card "card" "card",
    Foreground foreground "foreground" "foreground",
    Muted muted "muted" "muted",
    MutedForeground muted_foreground "mutedForeground" "muted-foreground",
    Border border "border" "border",
    Input input "input" "input",
    Primary primary "primary" "primary",
    PrimaryForeground primary_foreground "primaryForeground" "primary-foreground",
    PrimaryHover primary_hover "primaryHover" "primary-hover",
    PrimaryActive primary_active "primaryActive" "primary-active",
    Secondary secondary "secondary" "secondary",
    SecondaryForeground secondary_foreground "secondaryForeground" "secondary-foreground",
    SecondaryHover secondary_hover "secondaryHover" "secondary-hover",
    SecondaryActive secondary_active "secondaryActive" "secondary-active",
    Destructive destructive "destructive" "destructive",
    DestructiveForeground destructive_foreground "destructiveForeground" "destructive-foreground",
    DestructiveHover destructive_hover "destructiveHover" "destructive-hover",
    DestructiveActive destructive_active "destructiveActive" "destructive-active",
    DestructiveText destructive_text "destructiveText" "destructive-text",
    Ring ring "ring" "ring",
    RingSoft ring_soft "ringSoft" "ring-soft",
    Success success "success" "success",
    SuccessMuted success_muted "successMuted" "success-muted",
    DiffAddBackground diff_add_background "diffAddBackground" "diff-add-background",
    DiffAddEmphasisBackground diff_add_emphasis_background "diffAddEmphasisBackground" "diff-add-emphasis-background",
    DiffAddForeground diff_add_foreground "diffAddForeground" "diff-add-foreground",
    DiffAddAccent diff_add_accent "diffAddAccent" "diff-add-accent",
    DiffRemoveBackground diff_remove_background "diffRemoveBackground" "diff-remove-background",
    DiffRemoveEmphasisBackground diff_remove_emphasis_background "diffRemoveEmphasisBackground" "diff-remove-emphasis-background",
    DiffRemoveForeground diff_remove_foreground "diffRemoveForeground" "diff-remove-foreground",
    DiffRemoveAccent diff_remove_accent "diffRemoveAccent" "diff-remove-accent",
    Disabled disabled "disabled" "disabled",
    DisabledForeground disabled_foreground "disabledForeground" "disabled-foreground",
    Placeholder placeholder "placeholder" "placeholder",
    Selection selection "selection" "selection",
    SelectionInactive selection_inactive "selectionInactive" "selection-inactive",
    Scrollbar scrollbar "scrollbar" "scrollbar",
    Overlay overlay "overlay" "overlay",
    ImagePlaceholder image_placeholder "imagePlaceholder" "image-placeholder",
    SliderThumb slider_thumb "sliderThumb" "slider-thumb",
    WindowCloseHover window_close_hover "windowCloseHover" "window-close-hover",
    WindowCloseActive window_close_active "windowCloseActive" "window-close-active",
    Accent accent "accent" "accent",
    AccentForeground accent_foreground "accentForeground" "accent-foreground",
}

macro_rules! syntax_theme {
    ($($field:ident $name:literal),* $(,)?) => {
        /// Code highlighting colours.
        #[derive(Clone, Debug, PartialEq)]
        pub struct SyntaxTheme { $(pub $field: Cow<'static, str>),* }

        impl SyntaxTheme {
            /// The camelCase names, in field order.
            pub const NAMES: &'static [&'static str] = &[$($name),*];

            /// The colour named `name` (camelCase).
            pub fn get(&self, name: &str) -> Option<&str> {
                match name { $($name => Some(&self.$field),)* _ => None }
            }
        }
    };
}

syntax_theme! {
    comment "comment", keyword "keyword", string "string", string_special "stringSpecial",
    escape "escape", number "number", boolean "boolean", type_name "typeName",
    type_builtin "typeBuiltin", constructor "constructor", function "function",
    function_builtin "functionBuiltin", macro_ "macro", property "property", constant "constant",
    variable "variable", variable_special "variableSpecial", parameter "parameter",
    operator "operator", punctuation "punctuation", tag "tag", attribute "attribute",
    label "label", embedded "embedded", invalid "invalid",
}

/// A theme: its colours, code colours and the focus outline (`outline*` keys).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeDefinition {
    pub colors: ThemeColors,
    pub syntax: SyntaxTheme,
    pub focus_outline: Style,
}

/// Light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorScheme {
    Light,
    Dark,
}

/// What the system says about colours: its accent and, under a forced palette (Windows high
/// contrast), the palette's colours. A theme's `AccentColor` and CSS system colours read it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemAppearance {
    pub accent: Option<Rgba>,
    pub forced: Option<SystemColors>,
}

/// CSS system colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemColors {
    pub canvas: Rgba,
    pub canvas_text: Rgba,
    pub highlight: Rgba,
    pub highlight_text: Rgba,
    pub button_face: Rgba,
    pub button_text: Rgba,
    pub gray_text: Rgba,
    pub link_text: Rgba,
}

/// Spacing, radius and font tokens (`theme.space.md`).
pub mod tokens {
    pub const SPACE_XS: f64 = 4.0;
    pub const SPACE_SM: f64 = 8.0;
    pub const SPACE_MD: f64 = 12.0;
    pub const SPACE_LG: f64 = 16.0;
    pub const SPACE_XL: f64 = 24.0;
    pub const SPACE_XXL: f64 = 32.0;
    pub const RADIUS_SM: f64 = 6.0;
    pub const RADIUS_MD: f64 = 8.0;
    pub const RADIUS_LG: f64 = 12.0;
    pub const FONT_FAMILY: &str = "system-ui";
    pub const FONT_SIZE: f64 = 14.0;
    pub const LINE_HEIGHT: f64 = 1.5;
}

/// The accent colour where the system has none (Windows' default accent).
pub const ACCENT_FALLBACK: Rgba = Rgba::rgb(0x00, 0x78, 0xd4);

static FOCUS_OUTLINE_VALUES: [StyleValue; 3] = [
    StyleValue::Number(2.0),
    StyleValue::Number(2.0),
    // `solid` in `outlineStyle`'s list.
    StyleValue::Keyword(2),
];
static FOCUS_OUTLINE_DATA: StyleData = StyleData::new(
    &[
        StyleKey::OutlineWidth,
        StyleKey::OutlineOffset,
        StyleKey::OutlineStyle,
    ],
    &FOCUS_OUTLINE_VALUES,
);
/// The built-in themes' focus outline: 2 px solid, 2 px out.
pub const DEFAULT_FOCUS_OUTLINE: Style = Style::from_static(&FOCUS_OUTLINE_DATA);

macro_rules! colors {
    ($($field:ident: $value:literal),* $(,)?) => {
        ThemeColors { $($field: Cow::Borrowed($value)),* }
    };
}

macro_rules! syntax {
    ($($field:ident: $value:literal),* $(,)?) => {
        SyntaxTheme { $($field: Cow::Borrowed($value)),* }
    };
}

/// The built-in light theme.
pub static LIGHT_THEME: ThemeDefinition = ThemeDefinition {
    focus_outline: DEFAULT_FOCUS_OUTLINE,
    syntax: syntax! {
        comment: "#6e7781", keyword: "#cf222e", string: "#0a3069", string_special: "#0550ae", escape: "#953800",
        number: "#0550ae", boolean: "#0550ae", type_name: "#8250df", type_builtin: "#8250df", constructor: "#8250df",
        function: "#8250df", function_builtin: "#6639ba", macro_: "#8250df", property: "#953800", constant: "#0550ae",
        variable: "#24292f", variable_special: "#953800", parameter: "#24292f", operator: "#cf222e", punctuation: "#57606a",
        tag: "#116329", attribute: "#0550ae", label: "#953800", embedded: "#24292f", invalid: "#cf222e",
    },
    colors: colors! {
        background: "#fafafa",
        card: "#ffffff",
        foreground: "#18181b",
        muted: "#f4f4f5",
        muted_foreground: "#71717a",
        border: "#e4e4e7",
        input: "#ffffff",
        primary: "#18181b",
        primary_foreground: "#fafafa",
        primary_hover: "#303036",
        primary_active: "#3f3f46",
        secondary: "#f4f4f5",
        secondary_foreground: "#18181b",
        secondary_hover: "#e4e4e7",
        secondary_active: "#d4d4d8",
        destructive: "#dc2626",
        destructive_foreground: "#ffffff",
        destructive_hover: "#b91c1c",
        destructive_active: "#991b1b",
        destructive_text: "#dc2626",
        ring: "#a1a1aa",
        ring_soft: "#aeaeb6",
        success: "#15803d",
        success_muted: "#f0fdf4",
        diff_add_background: "#dcfce7",
        diff_add_emphasis_background: "#bbf7d0",
        diff_add_foreground: "#14532d",
        diff_add_accent: "#15803d",
        diff_remove_background: "#fee2e2",
        diff_remove_emphasis_background: "#fecaca",
        diff_remove_foreground: "#7f1d1d",
        diff_remove_accent: "#dc2626",
        disabled: "#e4e4e7",
        disabled_foreground: "#a1a1aa",
        placeholder: "#a1a1aa",
        selection: "#dbeafe",
        selection_inactive: "#e8e8e8",
        scrollbar: "#d4d4d8",
        overlay: "#00000066",
        image_placeholder: "#f4f4f5",
        slider_thumb: "#ffffff",
        window_close_hover: "#e81123",
        window_close_active: "#c50f1f",
        accent: "AccentColor",
        accent_foreground: "AccentColorText",
    },
};

/// The built-in dark theme.
pub static DARK_THEME: ThemeDefinition = ThemeDefinition {
    focus_outline: DEFAULT_FOCUS_OUTLINE,
    syntax: syntax! {
        comment: "#8b949e", keyword: "#ff7b72", string: "#a5d6ff", string_special: "#79c0ff", escape: "#ffa657",
        number: "#79c0ff", boolean: "#79c0ff", type_name: "#d2a8ff", type_builtin: "#d2a8ff", constructor: "#d2a8ff",
        function: "#d2a8ff", function_builtin: "#bc8cff", macro_: "#d2a8ff", property: "#ffa657", constant: "#79c0ff",
        variable: "#c9d1d9", variable_special: "#ffa657", parameter: "#c9d1d9", operator: "#ff7b72", punctuation: "#8b949e",
        tag: "#7ee787", attribute: "#79c0ff", label: "#ffa657", embedded: "#c9d1d9", invalid: "#f85149",
    },
    colors: colors! {
        background: "#09090b",
        card: "#09090b",
        foreground: "#fafafa",
        muted: "#27272a",
        muted_foreground: "#a1a1aa",
        border: "#27272a",
        input: "#18181b",
        primary: "#fafafa",
        primary_foreground: "#18181b",
        primary_hover: "#e4e4e7",
        primary_active: "#d4d4d8",
        secondary: "#27272a",
        secondary_foreground: "#fafafa",
        secondary_hover: "#3f3f46",
        secondary_active: "#52525b",
        destructive: "#7f1d1d",
        destructive_foreground: "#fafafa",
        destructive_hover: "#991b1b",
        destructive_active: "#b91c1c",
        destructive_text: "#f87171",
        ring: "#d4d4d8",
        ring_soft: "#b1b1b5",
        success: "#4ade80",
        success_muted: "#052e16",
        diff_add_background: "#052e16",
        diff_add_emphasis_background: "#14532d",
        diff_add_foreground: "#a7f3d0",
        diff_add_accent: "#4ade80",
        diff_remove_background: "#450a0a",
        diff_remove_emphasis_background: "#7f1d1d",
        diff_remove_foreground: "#fecaca",
        diff_remove_accent: "#f87171",
        disabled: "#27272a",
        disabled_foreground: "#71717a",
        placeholder: "#71717a",
        selection: "#1e3a5f",
        selection_inactive: "#393939",
        scrollbar: "#52525b",
        overlay: "#00000099",
        image_placeholder: "#18181b",
        slider_thumb: "#fafafa",
        window_close_hover: "#e81123",
        window_close_active: "#c50f1f",
        accent: "AccentColor",
        accent_foreground: "AccentColorText",
    },
};

/// The built-in light theme.
pub fn light_theme() -> &'static ThemeDefinition {
    &LIGHT_THEME
}

/// The built-in dark theme.
pub fn dark_theme() -> &'static ThemeDefinition {
    &DARK_THEME
}

/// Changes to a base theme (`createTheme`).
#[derive(Clone, Debug, Default)]
pub struct ThemeOverrides {
    pub colors: Vec<(ThemeColor, Cow<'static, str>)>,
    pub syntax: Vec<(&'static str, Cow<'static, str>)>,
    pub focus_outline: Option<Style>,
}

/// `base` with `overrides` (`createTheme`): a new `selection` without its own
/// `selectionInactive` turns its own grey, not the base selection's.
pub fn create_theme(overrides: &ThemeOverrides, base: &ThemeDefinition) -> ThemeDefinition {
    let mut theme = base.clone();
    for (token, value) in &overrides.colors {
        theme.colors.set(*token, value.clone());
    }
    let sets = |token| overrides.colors.iter().any(|(set, _)| *set == token);
    if sets(ThemeColor::Selection) && !sets(ThemeColor::SelectionInactive) {
        theme.colors.selection_inactive = Cow::Borrowed("");
    }
    for (name, value) in &overrides.syntax {
        if let Some(index) = SyntaxTheme::NAMES.iter().position(|known| known == name) {
            set_syntax(&mut theme.syntax, index, value.clone());
        }
    }
    theme.focus_outline = DEFAULT_FOCUS_OUTLINE
        .merge(&base.focus_outline)
        .merge(overrides.focus_outline.as_ref().unwrap_or(&Style::EMPTY));
    theme
}

fn set_syntax(syntax: &mut SyntaxTheme, index: usize, value: Cow<'static, str>) {
    let fields: [&mut Cow<'static, str>; 25] = [
        &mut syntax.comment,
        &mut syntax.keyword,
        &mut syntax.string,
        &mut syntax.string_special,
        &mut syntax.escape,
        &mut syntax.number,
        &mut syntax.boolean,
        &mut syntax.type_name,
        &mut syntax.type_builtin,
        &mut syntax.constructor,
        &mut syntax.function,
        &mut syntax.function_builtin,
        &mut syntax.macro_,
        &mut syntax.property,
        &mut syntax.constant,
        &mut syntax.variable,
        &mut syntax.variable_special,
        &mut syntax.parameter,
        &mut syntax.operator,
        &mut syntax.punctuation,
        &mut syntax.tag,
        &mut syntax.attribute,
        &mut syntax.label,
        &mut syntax.embedded,
        &mut syntax.invalid,
    ];
    if let Some(field) = fields.into_iter().nth(index) {
        *field = value;
    }
}

/// `var(--primary)` or `var(--primary)/50`.
pub fn parse_token(text: &str) -> Option<Token> {
    let rest = text.strip_prefix("var(--")?;
    let close = rest.find(')')?;
    let color = ThemeColor::from_css_name(&rest[..close])?;
    let tail = &rest[close + 1..];
    if tail.is_empty() {
        return Some(Token { color, alpha: None });
    }
    let digits = tail.strip_prefix('/')?;
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let alpha: u16 = digits.parse().ok()?;
    (alpha <= 100 && digits.len() == alpha.to_string().len()).then_some(Token {
        color,
        alpha: Some(alpha as u8),
    })
}

/// A token's text: `var(--primary)`, `var(--primary)/50`.
pub fn token_text(token: Token) -> String {
    match token.alpha {
        Some(alpha) => format!("var(--{})/{alpha}", token.color.css_name()),
        None => format!("var(--{})", token.color.css_name()),
    }
}

/// Whether `theme` is dark (its background is): what `dark` styles, CSS system colours and the
/// colour scheme follow.
pub fn color_scheme(theme: &ThemeDefinition) -> ColorScheme {
    match luminance(&theme.colors.background) {
        Some(value) if value < 0.5 => ColorScheme::Dark,
        _ => ColorScheme::Light,
    }
}

/// Relative luminance (0–1) of a CSS colour, or `None` for a token or system colour.
pub fn luminance(color: &str) -> Option<f64> {
    let rgba = crate::css::parse_color(color.trim())?;
    let channel = |value: u8| f64::from(value) / 255.0;
    Some(0.2126 * channel(rgba.r) + 0.7152 * channel(rgba.g) + 0.0722 * channel(rgba.b))
}

/// The theme's focus outline (`outline*` keys).
pub fn focus_outline(theme: &ThemeDefinition) -> Style {
    theme.focus_outline.clone()
}

/// A button's look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ButtonVariant {
    Default,
    Secondary,
    Outline,
    Ghost,
    Destructive,
}

impl ButtonVariant {
    pub const ALL: [ButtonVariant; 5] = [
        ButtonVariant::Default,
        ButtonVariant::Secondary,
        ButtonVariant::Outline,
        ButtonVariant::Ghost,
        ButtonVariant::Destructive,
    ];

    pub fn from_name(name: &str) -> Option<ButtonVariant> {
        Some(match name {
            "default" => ButtonVariant::Default,
            "secondary" => ButtonVariant::Secondary,
            "outline" => ButtonVariant::Outline,
            "ghost" => ButtonVariant::Ghost,
            "destructive" => ButtonVariant::Destructive,
            _ => return None,
        })
    }
}

/// A button variant's style, in theme tokens (`buttonVariants`).
pub fn button_variant(variant: ButtonVariant) -> Style {
    use ThemeColor::*;
    let state = |token: ThemeColor| Style::new().with(StyleKey::Background, token);
    let (background, foreground, hover, active): (StyleValue, ThemeColor, ThemeColor, ThemeColor) =
        match variant {
            ButtonVariant::Default => (
                Primary.into(),
                PrimaryForeground,
                PrimaryHover,
                PrimaryActive,
            ),
            ButtonVariant::Secondary => (
                Secondary.into(),
                SecondaryForeground,
                SecondaryHover,
                SecondaryActive,
            ),
            ButtonVariant::Outline => (Input.into(), Foreground, Muted, SecondaryActive),
            ButtonVariant::Ghost => (Rgba::TRANSPARENT.into(), Foreground, Muted, SecondaryActive),
            ButtonVariant::Destructive => (
                Destructive.into(),
                DestructiveForeground,
                DestructiveHover,
                DestructiveActive,
            ),
        };
    let mut style = Style::new()
        .with(StyleKey::Background, background)
        .with(StyleKey::Foreground, foreground)
        .with(StyleKey::Hover, state(hover))
        .with(StyleKey::Active, state(active));
    if variant == ButtonVariant::Outline {
        style.set(StyleKey::BorderColor, Border);
        style.set(StyleKey::BorderWidth, 1);
    }
    style
}

/// Every button variant's style.
pub fn button_variants() -> [(ButtonVariant, Style); 5] {
    ButtonVariant::ALL.map(|variant| (variant, button_variant(variant)))
}

/// `style` as `theme` paints it: tokens, system colours and CSS colours become colours, CSS
/// shadow, transform, filter and gradient text their objects, in the base style, every state
/// style and an animation's frames (`resolveThemeStyle`). A style with nothing to resolve comes
/// back as itself (the same allocation).
pub fn resolve_theme_style(style: &Style, theme: &ThemeDefinition) -> Style {
    resolve_theme_style_in(style, theme, &SystemAppearance::default())
}

/// `resolve_theme_style` under the system's accent and forced colours.
pub fn resolve_theme_style_in(
    style: &Style,
    theme: &ThemeDefinition,
    system: &SystemAppearance,
) -> Style {
    Resolver::new(theme, system).style(style, Place::Base)
}

/// A colour value (token, system colour, CSS colour) as `theme` paints it; `None` for text that
/// is no colour.
pub fn resolve_color(
    value: &str,
    theme: &ThemeDefinition,
    system: &SystemAppearance,
) -> Option<Rgba> {
    Resolver::new(theme, system).color_text(value)
}

/// What `currentcolor` reads where a style is painted: the element's colour (`own`), and in its
/// own `foreground` (CSS `color`) its parent's (`inherited`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurrentColors {
    pub own: Rgba,
    pub inherited: Rgba,
}

/// `style` (one `Style::reads_current_color` notes) with its colours that read `currentcolor`
/// resolved for `current` under the scheme (`dark`) and the system's colours: a mix or a relative
/// colour of it, or it alone under another key than `foreground`, in the base or a state style, a
/// shadow, a gradient's stop, a border side or a drop shadow. The result stays noted.
pub fn resolve_current_color(
    style: &Style,
    current: CurrentColors,
    dark: bool,
    system: &SystemAppearance,
) -> Style {
    let resolve = |text: &str, foreground: bool| {
        let current = if foreground {
            current.inherited
        } else {
            current.own
        };
        let scope = crate::css::ColorScope {
            current: Some(current),
            dark: Some(dark),
            system: Some(system),
        };
        crate::css::parse_color_in(text, &scope)
    };
    current_style(style, &resolve)
        .map_or_else(|| style.clone(), |resolved| resolved.current_of(style))
}

/// Resolves colour text naming `currentcolor`; `true` for a `foreground`'s, which reads the parent's.
type CurrentResolve<'a> = dyn Fn(&str, bool) -> Option<Rgba> + 'a;

fn names_current(text: &str) -> bool {
    text.as_bytes()
        .windows(12)
        .any(|window| window.eq_ignore_ascii_case(b"currentcolor"))
}

/// `items` with what `each` changes, `None` when it changes none.
fn changed_items<T: Clone>(items: &[T], each: impl Fn(&T) -> Option<T>) -> Option<Vec<T>> {
    let mut out: Option<Vec<T>> = None;
    for (index, item) in items.iter().enumerate() {
        if let Some(new) = each(item) {
            out.get_or_insert_with(|| items.to_vec())[index] = new;
        }
    }
    out
}

fn current_color(
    value: &StyleValue,
    foreground: bool,
    resolve: &CurrentResolve,
) -> Option<StyleValue> {
    match value {
        StyleValue::Str(text) if names_current(text) => {
            resolve(text, foreground).map(StyleValue::Color)
        }
        _ => None,
    }
}

/// `style` with its colours naming `currentcolor` resolved, `None` when it has none.
fn current_style(style: &Style, resolve: &CurrentResolve) -> Option<Style> {
    let mut entries: Option<Vec<(StyleKey, StyleValue)>> = None;
    for (index, (key, value)) in style.iter().enumerate() {
        if let Some(new) = current_value(key, value, resolve) {
            entries.get_or_insert_with(|| {
                style
                    .iter()
                    .map(|(key, value)| (key, value.clone()))
                    .collect()
            })[index]
                .1 = new;
        }
    }
    let host = || {
        style
            .host_iter()
            .map(|(key, value)| (key, value.clone()))
            .collect()
    };
    entries.map(|entries| Style::from_entries_typed(entries).with_host_entries(host()))
}

fn current_value(
    key: StyleKey,
    value: &StyleValue,
    resolve: &CurrentResolve,
) -> Option<StyleValue> {
    let plain = |text: &Text| text.trim().eq_ignore_ascii_case("currentcolor");
    let fields = |fields: &[Field], each: &dyn Fn(&Field) -> Option<StyleValue>| {
        changed_items(fields, |field| {
            each(field).map(|value| Field {
                name: field.name.clone(),
                value,
            })
        })
        .map(|fields| StyleValue::Object(fields.into()))
    };
    // A drop shadow's colour; a plain `currentColor` there native casts itself.
    let drop_shadow = |field: &Field| match (field.name.as_str(), &field.value) {
        ("dropShadow", StyleValue::Object(inner)) => fields(inner, &|inner| match &inner.value {
            StyleValue::Str(text) if inner.name.as_str() == "color" && !plain(text) => {
                current_color(&inner.value, false, resolve)
            }
            _ => None,
        }),
        _ => None,
    };
    let gradient = |gradient: &Gradient| {
        changed_items(&gradient.stops, |stop| {
            current_color(&stop.color, false, resolve).map(|color| GradientStop {
                color,
                ..stop.clone()
            })
        })
        .map(|stops| {
            StyleValue::Gradient(Shared::new(Gradient {
                stops: stops.into(),
                ..gradient.clone()
            }))
        })
    };
    match (key, value) {
        (_, StyleValue::Style(state)) if STATE_KEYS.contains(&key) => {
            current_style(state, resolve).map(StyleValue::Style)
        }
        // Native takes the parent's colour for a plain `currentColor` foreground itself.
        (StyleKey::Foreground, StyleValue::Str(text)) if plain(text) => None,
        (StyleKey::Foreground, StyleValue::Str(_)) => current_color(value, true, resolve),
        (_, StyleValue::Str(_)) if color_key(key) => current_color(value, false, resolve),
        (_, StyleValue::Shadow(shadow)) => {
            current_color(&shadow.color, false, resolve).map(|color| {
                StyleValue::Shadow(Shared::new(Shadow {
                    color,
                    ..(**shadow).clone()
                }))
            })
        }
        (_, StyleValue::Shadows(shadows)) => changed_items(shadows, |shadow| {
            current_color(&shadow.color, false, resolve).map(|color| Shadow {
                color,
                ..shadow.clone()
            })
        })
        .map(|shadows| StyleValue::Shadows(shadows.into())),
        (_, StyleValue::Gradient(value)) => gradient(value),
        (StyleKey::BackgroundLayers, StyleValue::List(items)) => {
            changed_items(items, |item| match item {
                StyleValue::Gradient(value) => gradient(value),
                other => current_color(other, false, resolve),
            })
            .map(|items| StyleValue::List(items.into()))
        }
        (StyleKey::BorderColors, StyleValue::Object(sides)) => {
            fields(sides, &|side| current_color(&side.value, false, resolve))
        }
        (StyleKey::Filter, StyleValue::Object(steps)) => fields(steps, &|step| drop_shadow(step)),
        (StyleKey::Filter, StyleValue::List(steps)) => changed_items(steps, |step| match step {
            StyleValue::Object(fields_of) => fields(fields_of, &|field| drop_shadow(field)),
            _ => None,
        })
        .map(|steps| StyleValue::List(steps.into())),
        _ => None,
    }
}

/// Whether `value`, `key`'s in a resolved style, reads `currentcolor` where it is painted: what
/// `resolve_current_color` resolves in it.
pub(crate) fn reads_current(key: StyleKey, value: &StyleValue) -> bool {
    current_value(key, value, &|_, _| Some(Rgba::default())).is_some()
}

/// Whether a style can hold the CSS text `value` for `key`, a style key's name (theme.ts
/// `acceptsStyleValue`): one of an enum key's keywords, or text the light theme resolves as a
/// colour, paint, shadow, filter or transform within native's ranges. Text for any other key holds,
/// as for a name no key has unless it names a colour (`…Color`).
pub fn accepts_style_value(key: &str, value: &str) -> bool {
    Resolver::new(&LIGHT_THEME, &SystemAppearance::default()).holds(key, value)
}

/// Whether Tarve has a form for every property of `style` (CSS `@supports`; theme.ts
/// `acceptsStyle`): it has one, none is a host key, and each enum key holds one of its keywords.
pub fn accepts_style(style: &Style) -> bool {
    !style.is_empty()
        && !style.has_host()
        && style.iter().all(|(key, value)| {
            key.kind() != StyleValueKind::Enum
                || value.keyword(key).is_some()
                || matches!(value, StyleValue::Str(text) if key.accepts(text))
        })
}

/// Whether a style sits in the base, in a state (`hover`) or in an animation's frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Base,
    State,
    Frame,
}

/// The state styles resolved as the base one (theme.ts `STATE_KEYS`).
const STATE_KEYS: [StyleKey; 9] = [
    StyleKey::Hover,
    StyleKey::Focus,
    StyleKey::FocusVisible,
    StyleKey::Active,
    StyleKey::Disabled,
    StyleKey::FocusWithin,
    StyleKey::GroupHover,
    StyleKey::GroupActive,
    StyleKey::Inactive,
];

/// A CSS system colour as the system and the scheme give it. Under a forced palette, its colour (a
/// colour it does not name takes the nearest of its eight); else what Chrome 159 paints on Windows,
/// light and dark (light `ButtonFace`, `GrayText`, `Highlight` and the link colours are Windows').
pub(crate) fn system_color(which: System, dark: bool, system: &SystemAppearance) -> Rgba {
    let pick = |light: u32, dark_value: u32| {
        let value = if dark { dark_value } else { light };
        Rgba::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    };
    let forced = system.forced.as_ref();
    let either = |role: fn(&SystemColors) -> Rgba, light: u32, dark_value: u32| {
        forced.map_or_else(|| pick(light, dark_value), role)
    };
    match which {
        System::AccentColor => system.accent.unwrap_or(ACCENT_FALLBACK),
        System::AccentColorText => {
            let accent = system.accent.unwrap_or(ACCENT_FALLBACK);
            if luminance(&accent.to_hex()).unwrap_or(0.0) > 0.5 {
                Rgba::BLACK
            } else {
                Rgba::WHITE
            }
        }
        System::ActiveText => either(|palette| palette.link_text, 0x0066cc, 0xff0000),
        System::ButtonBorder => either(|palette| palette.button_text, 0x000000, 0xffffff),
        System::ButtonFace => either(|palette| palette.button_face, 0xf0f0f0, 0x6b6b6b),
        System::ButtonText => either(|palette| palette.button_text, 0x000000, 0xffffff),
        System::Canvas => either(|palette| palette.canvas, 0xffffff, 0x121212),
        System::CanvasText => either(|palette| palette.canvas_text, 0x000000, 0xffffff),
        System::Field => either(|palette| palette.canvas, 0xffffff, 0x3b3b3b),
        System::FieldText => either(|palette| palette.canvas_text, 0x000000, 0xffffff),
        System::GrayText => either(|palette| palette.gray_text, 0x6d6d6d, 0x808080),
        System::Highlight => either(|palette| palette.highlight, 0x0078d4, 0x1967d2),
        System::HighlightText => either(|palette| palette.highlight_text, 0xffffff, 0xffffff),
        System::InactiveCaptionText => either(|palette| palette.gray_text, 0x808080, 0x808080),
        System::LinkText => either(|palette| palette.link_text, 0x0066cc, 0x9e9eff),
        System::Mark => either(|palette| palette.highlight, 0xffff00, 0xffff00),
        System::MarkText => either(|palette| palette.highlight_text, 0x000000, 0x000000),
        System::SelectedItem => either(|palette| palette.highlight, 0x1967d2, 0x99c8ff),
        System::SelectedItemText => either(|palette| palette.highlight_text, 0xffffff, 0x3b3b3b),
        System::VisitedText => either(|palette| palette.link_text, 0x0066cc, 0xd0adf0),
    }
}

struct Resolver<'a> {
    theme: &'a ThemeDefinition,
    system: &'a SystemAppearance,
    /// A colour read since the style being resolved began reads `currentcolor` where it is
    /// painted (`Style::reads_current_color`): what the colour parser left unresolved, or
    /// `currentColor` alone under another key than `foreground` or a drop shadow's colour.
    current: Cell<bool>,
}

impl<'a> Resolver<'a> {
    fn new(theme: &'a ThemeDefinition, system: &'a SystemAppearance) -> Self {
        Resolver {
            theme,
            system,
            current: Cell::new(false),
        }
    }
}

/// Keys whose string value is a colour (theme.ts `COLOR_KEY`).
fn color_key(key: StyleKey) -> bool {
    color_name(key.name())
}

/// Whether a key named `name` holds a colour (theme.ts `COLOR_KEY`), a style key or not.
fn color_name(name: &str) -> bool {
    matches!(name, "background" | "foreground" | "color")
        || ["Color", "Background", "Foreground", "Accent", "Rule"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// Host keys whose value is a colour (theme.ts `COLOR_KEY` takes every `…Color` key).
fn host_color_key(key: HostKey) -> bool {
    matches!(key, HostKey::AccentColor | HostKey::TrackColor)
}

fn paint_key(key: StyleKey) -> bool {
    matches!(
        key,
        StyleKey::Background
            | StyleKey::Foreground
            | StyleKey::BorderColor
            | StyleKey::TrackBackground
            | StyleKey::ThumbColor
            | StyleKey::ThumbBorderColor
    )
}

impl Resolver<'_> {
    fn dark(&self) -> bool {
        color_scheme(self.theme) == ColorScheme::Dark
    }

    /// The theme's colour for `token`, alpha applied.
    fn token(&self, token: Token) -> Option<Rgba> {
        let base = match self.theme.colors.get(token.color) {
            Some(written) => self.color_text(written)?,
            // A theme without `selectionInactive` takes its selection's grey.
            None => luminance_grey(self.color_text(&self.theme.colors.selection)?),
        };
        Some(match token.alpha {
            Some(alpha) => Rgba {
                a: crate::css::color::js_round(f64::from(alpha) / 100.0 * 255.0) as u8,
                ..base
            },
            None => base,
        })
    }

    /// A colour written as text: a token, a system colour or any CSS colour.
    fn color_text(&self, text: &str) -> Option<Rgba> {
        let text = text.trim();
        if let Some(token) = parse_token(text) {
            return self.token(token);
        }
        let dark = self.dark();
        let token = |inner: &str| parse_token(inner).and_then(|token| self.token(token));
        let system = |which| system_color(which, dark, self.system);
        let mut context = ColorContext::new(Some(dark));
        context.token = Some(&token);
        context.system = Some(&system);
        let color = crate::css::color::css_color(text, &context);
        // Tokens, system colours and the scheme are given: only `currentcolor` is left.
        if color.is_none() && context.unresolved.get() {
            self.current.set(true);
        }
        color
    }

    /// A colour value resolved; `currentColor` and text that is no colour stay.
    fn color(&self, value: &StyleValue) -> StyleValue {
        match value {
            StyleValue::Token(token) => self
                .token(*token)
                .map_or_else(|| value.clone(), StyleValue::Color),
            StyleValue::Str(text) if text.eq_ignore_ascii_case("currentcolor") => {
                self.current.set(true);
                StyleValue::str("currentColor")
            }
            StyleValue::Str(text) => self
                .color_text(text)
                .map_or_else(|| value.clone(), StyleValue::Color),
            _ => value.clone(),
        }
    }

    /// `color` of a drop shadow's colour: `currentColor` alone there native casts itself.
    fn drop_shadow_color(&self, value: &StyleValue) -> StyleValue {
        match value {
            StyleValue::Str(text) if text.eq_ignore_ascii_case("currentcolor") => {
                StyleValue::str("currentColor")
            }
            _ => self.color(value),
        }
    }

    /// Whether `value` resolves for the key named `name` as `style` resolves it, within native's
    /// ranges (`accepts_style_value`).
    fn holds(&self, name: &str, value: &str) -> bool {
        use crate::css::paint;
        let Some(key) = StyleKey::from_name(name) else {
            return !color_name(name) || self.holds_color(value);
        };
        let dark = self.dark();
        let units = crate::css::math::Units {
            context: &crate::css::CssContext::default(),
            keep_viewport: false,
            percent_of: None,
        };
        let shadows = |text: bool| match paint::shadows(value, text, &units) {
            Ok(Some(StyleValue::Shadow(shadow))) => self.holds_value(&shadow.color),
            Ok(Some(StyleValue::Shadows(shadows))) => {
                shadows.iter().all(|shadow| self.holds_value(&shadow.color))
            }
            Ok(_) => true,
            Err(_) => false,
        };
        let gradient = |text: &str| {
            paint::gradient(text, dark).is_ok_and(|gradient| {
                gradient
                    .stops
                    .iter()
                    .all(|stop| self.holds_value(&stop.color))
            })
        };
        match key {
            _ if key.kind() == StyleValueKind::Enum => key.accepts(value),
            StyleKey::BoxShadow | StyleKey::ThumbShadow => shadows(false),
            StyleKey::TextShadow => shadows(true),
            // A drop shadow without a colour, or in `currentcolor`, takes the element's colour.
            StyleKey::Filter => paint::filter_steps(value, dark).is_ok_and(|steps| {
                steps.iter().all(|step| match step {
                    paint::FilterStep::DropShadow {
                        color: StyleValue::Str(text),
                        ..
                    } if text.as_str() == "currentColor" => true,
                    paint::FilterStep::DropShadow { color, .. } => self.holds_value(color),
                    _ => true,
                })
            }),
            StyleKey::BackdropFilter => paint::backdrop_glass(value, dark).is_ok(),
            StyleKey::Transform => crate::css::transform::text_object(value).is_some(),
            // Text is no list of layers; empty text is none at all.
            StyleKey::BackgroundLayers => value.is_empty(),
            // A mask that is no gradient masks nothing, and is dropped.
            StyleKey::MaskImage => !paint::is_gradient(value) || gradient(value),
            StyleKey::Background if value.contains("gradient(") => {
                crate::css::split_top_level(value, |c| c == ',')
                    .iter()
                    .all(|layer| {
                        if paint::is_gradient(layer) {
                            gradient(layer)
                        } else {
                            self.holds_color(layer)
                        }
                    })
            }
            _ if paint_key(key) && paint::is_gradient(value) => gradient(value),
            StyleKey::Foreground if value.trim().eq_ignore_ascii_case("currentcolor") => true,
            _ if color_key(key) => self.holds_color(value),
            _ => true,
        }
    }

    /// Whether a colour the CSS parsers give holds where theme.ts `cssColorIn` reads it: text
    /// (a system colour, a `var()`, a colour with `currentcolor` inside) as `holds_color` takes it.
    fn holds_value(&self, value: &StyleValue) -> bool {
        match value {
            StyleValue::Str(text) => self.holds_color(text),
            _ => true,
        }
    }

    /// Whether `text` is a colour this theme resolves, or a `var()`, which theme.ts passes through
    /// as a token the theme may know. `currentcolor`, alone or inside another colour, holds only
    /// where native inherits it (`foreground`, a drop shadow), which the callers take first.
    fn holds_color(&self, text: &str) -> bool {
        let text = text.trim();
        text.get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case("var("))
            || self.color_text(text).is_some()
    }

    fn style(&self, style: &Style, place: Place) -> Style {
        if !self.needs(style, place) {
            return style.clone();
        }
        let outer = self.current.replace(false);
        let built = self.built(style, place);
        let current = self.current.get();
        self.current.set(outer || current);
        if current {
            built.marked_current()
        } else {
            built
        }
    }

    fn built(&self, style: &Style, place: Place) -> Style {
        let mut entries: Vec<(StyleKey, StyleValue)> = Vec::with_capacity(style.len());
        let mut glass = None;
        let mut layers: Option<Vec<StyleValue>> = None;
        for (key, value) in style.iter() {
            match key {
                StyleKey::BackdropBlur | StyleKey::BackdropFilter => continue,
                StyleKey::BackgroundLayers => {
                    if let StyleValue::List(items) = value {
                        layers
                            .get_or_insert_with(Vec::new)
                            .splice(0..0, items.iter().map(|item| self.layer(item)));
                    }
                    continue;
                }
                _ => {}
            }
            if STATE_KEYS.contains(&key)
                && place == Place::Base
                && let StyleValue::Style(state) = value
            {
                entries.push((key, StyleValue::Style(self.style(state, Place::State))));
                continue;
            }
            if key == StyleKey::Animation && place == Place::Base {
                entries.push((key, self.animation(value)));
                continue;
            }
            match self.value(key, value, place) {
                Some(Resolved::One(value)) => entries.push((key, value)),
                Some(Resolved::Layers(bottom, above)) => {
                    entries.push((key, bottom));
                    layers.get_or_insert_with(Vec::new).extend(above);
                }
                None => {}
            }
        }
        if style.contains(StyleKey::BackdropBlur) || style.contains(StyleKey::BackdropFilter) {
            glass = self.glass(style);
        }
        if let Some(glass) = glass {
            match entries.iter_mut().find(|(key, _)| *key == StyleKey::Glass) {
                // The style's own glass keys win over what the backdrop filter makes.
                Some((_, own)) => *own = merge_object(&glass, own),
                None => entries.push((StyleKey::Glass, glass)),
            }
        }
        if let Some(layers) = layers {
            entries.push((StyleKey::BackgroundLayers, StyleValue::List(layers.into())));
        }
        let host = style
            .host_iter()
            .map(|(key, value)| {
                (
                    key,
                    if host_color_key(key) {
                        self.color(value)
                    } else {
                        value.clone()
                    },
                )
            })
            .collect();
        Style::from_entries_typed(entries).with_host_entries(host)
    }

    /// Whether anything in `style` changes when resolved: what `style` and `value` would write
    /// otherwise. A resolved style, or one without tokens, CSS colour text, shadow or filter text,
    /// changes nothing, and `style` gives it back without building one.
    fn needs(&self, style: &Style, place: Place) -> bool {
        style
            .iter()
            .any(|(key, value)| self.changes(key, value, place))
            || style
                .host_iter()
                .any(|(key, value)| host_color_key(key) && self.color_changes(value))
    }

    /// Whether `color` gives back something else for `value`.
    fn color_changes(&self, value: &StyleValue) -> bool {
        match value {
            StyleValue::Token(_) => true,
            // A colour reading `currentcolor` is noted on the style made for it.
            StyleValue::Str(text) if text.eq_ignore_ascii_case("currentcolor") => true,
            StyleValue::Str(text) => self.color_text(text).is_some() || self.current.get(),
            _ => false,
        }
    }

    /// `color_changes` of a drop shadow's colour (`drop_shadow_color`).
    fn drop_shadow_changes(&self, value: &StyleValue) -> bool {
        match value {
            StyleValue::Str(text) if text.eq_ignore_ascii_case("currentcolor") => {
                text.as_str() != "currentColor"
            }
            _ => self.color_changes(value),
        }
    }

    fn gradient_changes(&self, gradient: &Gradient) -> bool {
        gradient.stops.len() == 1
            || gradient
                .stops
                .iter()
                .any(|stop| stop.bare || self.color_changes(&stop.color))
    }

    fn layer_changes(&self, value: &StyleValue) -> bool {
        match value {
            StyleValue::Str(text) if crate::css::paint::is_gradient(text) => true,
            StyleValue::Gradient(gradient) => self.gradient_changes(gradient),
            other => self.color_changes(other),
        }
    }

    /// Whether `filter` changes a filter value: text always (it becomes the object), an object or
    /// list where a drop shadow's colour resolves.
    fn filter_changes(&self, value: &StyleValue) -> bool {
        let shadow = |fields: &[Field]| {
            fields.iter().any(|field| {
                field.name.as_str() == "dropShadow"
                    && matches!(&field.value, StyleValue::Object(inner) if inner.iter().any(|inner| inner.name.as_str() == "color" && self.drop_shadow_changes(&inner.value)))
            })
        };
        match value {
            StyleValue::Str(_) => true,
            StyleValue::Object(fields) => shadow(fields),
            StyleValue::List(items) => items
                .iter()
                .any(|item| matches!(item, StyleValue::Object(fields) if shadow(fields))),
            _ => false,
        }
    }

    /// Whether `animation` changes a frame of `value`.
    fn animation_changes(&self, value: &StyleValue) -> bool {
        let StyleValue::Object(fields) = value else {
            return false;
        };
        fields
            .iter()
            .any(|field| match (field.name.as_str(), &field.value) {
                ("from" | "to", StyleValue::Object(frame)) => frame.iter().any(|entry| {
                    StyleKey::from_name(&entry.name).is_some_and(|key| {
                        self.changes(key, &entry.value.clone().coerce(key), Place::Frame)
                    })
                }),
                _ => false,
            })
    }

    /// Whether `style` writes `key`'s `value` otherwise (`value`'s cases, in its order).
    fn changes(&self, key: StyleKey, value: &StyleValue, place: Place) -> bool {
        match key {
            StyleKey::BackdropBlur | StyleKey::BackdropFilter => return true,
            StyleKey::BackgroundLayers => {
                return !matches!(value, StyleValue::List(items) if !items.iter().any(|item| self.layer_changes(item)));
            }
            _ => {}
        }
        if let StyleValue::Style(state) = value
            && place == Place::Base
            && STATE_KEYS.contains(&key)
        {
            return self.needs(state, Place::State);
        }
        if key == StyleKey::Animation && place == Place::Base {
            return self.animation_changes(value);
        }
        match (key, value) {
            (
                StyleKey::Transform
                | StyleKey::TextShadow
                | StyleKey::BoxShadow
                | StyleKey::ThumbShadow,
                StyleValue::Str(_),
            ) => true,
            (_, StyleValue::Shadow(shadow)) => self.color_changes(&shadow.color),
            (_, StyleValue::Shadows(shadows)) => shadows
                .iter()
                .any(|shadow| self.color_changes(&shadow.color)),
            (StyleKey::Filter, _) => self.filter_changes(value),
            (StyleKey::BorderColors, StyleValue::Object(fields)) => {
                fields.iter().any(|field| match &field.value {
                    StyleValue::Color(_) => false,
                    value @ (StyleValue::Str(_) | StyleValue::Token(_)) => {
                        self.color_changes(value)
                    }
                    _ => true,
                })
            }
            (StyleKey::MaskImage, StyleValue::Gradient(gradient)) => {
                self.gradient_changes(gradient)
            }
            (StyleKey::MaskImage, _) => true,
            (_, StyleValue::Gradient(gradient)) => self.gradient_changes(gradient),
            (StyleKey::Background, StyleValue::Str(text)) if text.contains("gradient(") => true,
            (_, StyleValue::Str(text))
                if paint_key(key) && crate::css::paint::is_gradient(text) =>
            {
                true
            }
            (StyleKey::Foreground, StyleValue::Str(text))
                if text.trim().eq_ignore_ascii_case("currentcolor") =>
            {
                text.as_str() != "currentColor"
            }
            (_, StyleValue::Str(_) | StyleValue::Token(_)) if color_key(key) => {
                self.color_changes(value)
            }
            (_, StyleValue::Token(_)) => true,
            _ => false,
        }
    }

    fn value(&self, key: StyleKey, value: &StyleValue, place: Place) -> Option<Resolved> {
        let one = |value| Some(Resolved::One(value));
        match (key, value) {
            (StyleKey::Transform, StyleValue::Str(text)) => {
                match crate::css::transform::text_object(text) {
                    Some(object) => one(StyleValue::Transform(Shared::new(object))),
                    None => one(value.clone()),
                }
            }
            (StyleKey::TextShadow, StyleValue::Str(text)) => {
                let context = crate::css::CssContext::default();
                let units = crate::css::math::Units {
                    context: &context,
                    keep_viewport: false,
                    percent_of: None,
                };
                match crate::css::paint::shadows(text, true, &units) {
                    Ok(Some(shadow)) => one(self.shadows(&shadow)),
                    _ => None,
                }
            }
            (StyleKey::BoxShadow | StyleKey::ThumbShadow, StyleValue::Str(text)) => {
                let context = crate::css::CssContext::default();
                let units = crate::css::math::Units {
                    context: &context,
                    keep_viewport: false,
                    percent_of: None,
                };
                match crate::css::paint::shadows(text, false, &units) {
                    Ok(Some(shadows)) => one(self.shadows(&shadows)),
                    _ => one(value.clone()),
                }
            }
            (_, StyleValue::Shadow(_) | StyleValue::Shadows(_)) => one(self.shadows(value)),
            (StyleKey::Filter, _) => self.filter(value, place).map(Resolved::One),
            (StyleKey::BorderColors, StyleValue::Object(fields)) => one(StyleValue::Object(
                fields
                    .iter()
                    .filter(|field| {
                        matches!(
                            field.value,
                            StyleValue::Str(_) | StyleValue::Token(_) | StyleValue::Color(_)
                        )
                    })
                    .map(|field| Field {
                        name: field.name.clone(),
                        value: self.color(&field.value),
                    })
                    .collect(),
            )),
            (StyleKey::MaskImage, StyleValue::Str(text)) => {
                crate::css::paint::gradient(text, self.dark())
                    .ok()
                    .map(|gradient| {
                        Resolved::One(StyleValue::Gradient(Shared::new(self.gradient(&gradient))))
                    })
            }
            // A mask is a gradient's alpha: any other value masks nothing.
            (StyleKey::MaskImage, value) if !matches!(value, StyleValue::Gradient(_)) => None,
            (_, StyleValue::Gradient(gradient)) => {
                one(StyleValue::Gradient(Shared::new(self.gradient(gradient))))
            }
            (StyleKey::Background, StyleValue::Str(text)) if text.contains("gradient(") => {
                let parts = crate::css::split_top_level(text, |c| c == ',');
                if parts.len() > 1 {
                    let mut resolved: Vec<StyleValue> = parts
                        .iter()
                        .map(|part| self.layer(&StyleValue::str(*part)))
                        .collect();
                    let bottom = resolved.pop().unwrap_or(StyleValue::Null);
                    return Some(Resolved::Layers(bottom, resolved));
                }
                one(self.paint_text(text).unwrap_or_else(|| value.clone()))
            }
            (_, StyleValue::Str(text))
                if paint_key(key) && crate::css::paint::is_gradient(text) =>
            {
                one(self.paint_text(text).unwrap_or_else(|| value.clone()))
            }
            (StyleKey::Foreground, StyleValue::Str(text))
                if text.trim().eq_ignore_ascii_case("currentcolor") =>
            {
                one(StyleValue::str("currentColor"))
            }
            (_, StyleValue::Str(_) | StyleValue::Token(_)) if color_key(key) => {
                one(self.color(value))
            }
            // Not a colour key: only a token is a colour here (Canvas may name a font).
            (_, StyleValue::Token(token)) => one(self
                .token(*token)
                .map_or_else(|| value.clone(), StyleValue::Color)),
            _ => one(value.clone()),
        }
    }

    fn paint_text(&self, text: &str) -> Option<StyleValue> {
        crate::css::paint::gradient(text, self.dark())
            .ok()
            .map(|gradient| StyleValue::Gradient(Shared::new(self.gradient(&gradient))))
    }

    fn layer(&self, value: &StyleValue) -> StyleValue {
        match value {
            StyleValue::Str(text) if crate::css::paint::is_gradient(text) => {
                self.paint_text(text).unwrap_or_else(|| value.clone())
            }
            StyleValue::Gradient(gradient) => {
                StyleValue::Gradient(Shared::new(self.gradient(gradient)))
            }
            other => self.color(other),
        }
    }

    fn shadows(&self, value: &StyleValue) -> StyleValue {
        let resolve = |shadow: &Shadow| Shadow {
            color: self.color(&shadow.color),
            ..shadow.clone()
        };
        match value {
            StyleValue::Shadow(shadow) => StyleValue::Shadow(Shared::new(resolve(shadow))),
            StyleValue::Shadows(shadows) => {
                StyleValue::Shadows(shadows.iter().map(resolve).collect())
            }
            other => other.clone(),
        }
    }

    fn gradient(&self, gradient: &Gradient) -> Gradient {
        let mut stops: Vec<GradientStop> = gradient
            .stops
            .iter()
            .map(|stop| GradientStop {
                color: self.color(&stop.color),
                offset: stop.offset.clone(),
                bare: false,
            })
            .collect();
        if stops.len() == 1 {
            stops.push(GradientStop {
                color: stops[0].color.clone(),
                offset: None,
                bare: false,
            });
        }
        Gradient {
            stops: stops.into(),
            ..gradient.clone()
        }
    }

    fn filter(&self, value: &StyleValue, place: Place) -> Option<StyleValue> {
        let resolved = match value {
            StyleValue::Str(text) => match crate::css::paint::filter_steps(text, self.dark()) {
                Ok(steps) => crate::css::paint::native_filter(steps),
                Err(_) => return Some(value.clone()),
            },
            other => Some(other.clone()),
        };
        let Some(resolved) = resolved else {
            // No function left is `none`: a state keeps it, as it clears the base filter.
            return (place != Place::Base).then(|| StyleValue::List(Vec::new().into()));
        };
        let shadow = |field: &Field| -> Field {
            match (field.name.as_str(), &field.value) {
                ("dropShadow", StyleValue::Object(fields)) => Field {
                    name: field.name.clone(),
                    value: StyleValue::Object(
                        fields
                            .iter()
                            .map(|inner| {
                                if inner.name.as_str() == "color" {
                                    Field {
                                        name: inner.name.clone(),
                                        value: self.drop_shadow_color(&inner.value),
                                    }
                                } else {
                                    inner.clone()
                                }
                            })
                            .collect(),
                    ),
                },
                _ => field.clone(),
            }
        };
        Some(match resolved {
            StyleValue::Object(fields) => StyleValue::Object(fields.iter().map(shadow).collect()),
            StyleValue::List(items) => StyleValue::List(
                items
                    .iter()
                    .map(|item| match item {
                        StyleValue::Object(fields) => {
                            StyleValue::Object(fields.iter().map(shadow).collect())
                        }
                        other => other.clone(),
                    })
                    .collect(),
            ),
            other => other,
        })
    }

    /// `backdropBlur` / `backdropFilter` as a plain glass.
    fn glass(&self, style: &Style) -> Option<StyleValue> {
        let from_filter = match style.get(StyleKey::BackdropFilter) {
            Some(StyleValue::Str(text)) => crate::css::paint::backdrop_glass(text, self.dark())
                .ok()
                .flatten(),
            _ => None,
        };
        match style
            .get(StyleKey::BackdropBlur)
            .and_then(StyleValue::as_f64)
        {
            Some(blur) => {
                let base = StyleValue::object([("blur", StyleValue::Number(blur))]);
                Some(match from_filter {
                    Some(filter) => {
                        let rest: Vec<Field> = match &filter {
                            StyleValue::Object(fields) => fields
                                .iter()
                                .filter(|field| field.name.as_str() != "blur")
                                .cloned()
                                .collect(),
                            _ => Vec::new(),
                        };
                        let mut fields = vec![Field {
                            name: Text::new("blur"),
                            value: StyleValue::Number(blur),
                        }];
                        fields.extend(rest);
                        StyleValue::Object(fields.into())
                    }
                    None => base,
                })
            }
            None => from_filter,
        }
    }

    fn animation(&self, value: &StyleValue) -> StyleValue {
        let StyleValue::Object(fields) = value else {
            return value.clone();
        };
        StyleValue::Object(
            fields
                .iter()
                .map(|field| match (field.name.as_str(), &field.value) {
                    ("from" | "to", StyleValue::Object(frame)) => {
                        let style = frame_style(frame);
                        let resolved = self.style(&style, Place::Frame);
                        Field {
                            name: field.name.clone(),
                            value: style_object(&resolved, frame),
                        }
                    }
                    _ => field.clone(),
                })
                .collect(),
        )
    }
}

enum Resolved {
    One(StyleValue),
    /// A comma list of gradients in `background`: the bottom layer, and those above it (top first).
    Layers(StyleValue, Vec<StyleValue>),
}

/// An animation frame's object as a style (its keys are style keys; others are left out).
fn frame_style(frame: &[Field]) -> Style {
    Style::from_entries(
        frame.iter().filter_map(|field| {
            StyleKey::from_name(&field.name).map(|key| (key, field.value.clone()))
        }),
    )
}

/// A resolved frame back as the object it was, in its own order, its other fields kept.
fn style_object(style: &Style, frame: &[Field]) -> StyleValue {
    StyleValue::Object(
        frame
            .iter()
            .map(
                |field| match StyleKey::from_name(&field.name).and_then(|key| style.get(key)) {
                    Some(value) => Field {
                        name: field.name.clone(),
                        value: value.clone(),
                    },
                    None => field.clone(),
                },
            )
            .collect(),
    )
}

/// `over`'s fields over `under`'s.
fn merge_object(under: &StyleValue, over: &StyleValue) -> StyleValue {
    let (StyleValue::Object(under), StyleValue::Object(over)) = (under, over) else {
        return over.clone();
    };
    let mut fields: Vec<Field> = under.to_vec();
    for field in over.iter() {
        match fields
            .iter_mut()
            .find(|existing| existing.name == field.name)
        {
            Some(existing) => existing.value = field.value.clone(),
            None => fields.push(field.clone()),
        }
    }
    StyleValue::Object(fields.into())
}

/// The grey of `color`'s relative luminance, its alpha kept: text keeps its contrast on it.
fn luminance_grey(color: Rgba) -> Rgba {
    let linear = |channel: u8| {
        let channel = f64::from(channel) / 255.0;
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b);
    let encoded = if luminance <= 0.003_130_8 {
        12.92 * luminance
    } else {
        1.055 * luminance.powf(1.0 / 2.4) - 0.055
    };
    let grey = crate::css::color::js_round(encoded * 255.0) as u8;
    Rgba::new(grey, grey, grey, color.a)
}

/// A window's theme choice: a theme, the system's light or dark (`"system"`), or a pair.
#[derive(Clone, Debug)]
pub enum ThemeChoice {
    Theme(Box<ThemeDefinition>),
    System,
    Pair {
        light: Box<ThemeDefinition>,
        dark: Box<ThemeDefinition>,
    },
}

/// What the system's appearance says for choosing a theme.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemScheme {
    pub dark: bool,
    /// More contrast asked for.
    pub high_contrast: bool,
    /// A forced palette (Windows high contrast).
    pub forced: Option<SystemColors>,
}

/// The theme `choice` stands for under the system's settings (`chooseTheme`): with more
/// contrast, rings take the text colour and borders the muted text colour; under a forced palette
/// the theme's colours take the palette's, as a browser's built-in styles do.
pub fn choose_theme(choice: &ThemeChoice, system: &SystemScheme) -> ThemeDefinition {
    let chosen = match choice {
        ThemeChoice::Theme(theme) => (**theme).clone(),
        ThemeChoice::System => {
            if system.dark {
                DARK_THEME.clone()
            } else {
                LIGHT_THEME.clone()
            }
        }
        ThemeChoice::Pair { light, dark } => {
            if system.dark {
                (**dark).clone()
            } else {
                (**light).clone()
            }
        }
    };
    contrasted(chosen, system)
}

fn contrasted(mut theme: ThemeDefinition, system: &SystemScheme) -> ThemeDefinition {
    use ThemeColor::*;
    if let Some(forced) = system.forced {
        let hex = |color: Rgba| Cow::Owned(color.to_hex());
        let groups: [(&[ThemeColor], Rgba); 7] = [
            (
                &[Background, Card, Muted, ImagePlaceholder, Disabled],
                forced.canvas,
            ),
            (
                &[
                    Input,
                    Secondary,
                    SecondaryHover,
                    SecondaryActive,
                    SliderThumb,
                ],
                forced.button_face,
            ),
            (
                &[
                    Foreground,
                    MutedForeground,
                    DestructiveText,
                    Border,
                    Scrollbar,
                ],
                forced.canvas_text,
            ),
            (&[SecondaryForeground], forced.button_text),
            (
                &[
                    Ring,
                    RingSoft,
                    Selection,
                    SelectionInactive,
                    Primary,
                    PrimaryHover,
                    PrimaryActive,
                    Destructive,
                    DestructiveHover,
                    DestructiveActive,
                    Accent,
                ],
                forced.highlight,
            ),
            (
                &[PrimaryForeground, DestructiveForeground, AccentForeground],
                forced.highlight_text,
            ),
            (&[DisabledForeground, Placeholder], forced.gray_text),
        ];
        for (tokens, color) in groups {
            for token in tokens {
                theme.colors.set(*token, hex(color));
            }
        }
    } else if system.high_contrast {
        let foreground = theme.colors.foreground.clone();
        theme.colors.ring = foreground.clone();
        theme.colors.ring_soft = foreground;
        theme.colors.border = theme.colors.muted_foreground.clone();
    }
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_parse_and_print() {
        for text in [
            "var(--primary)",
            "var(--primary-foreground)/50",
            "var(--ring)/0",
        ] {
            let token = parse_token(text).expect(text);
            assert_eq!(token_text(token), text);
        }
        for text in [
            "var(--nope)",
            "var(--primary)/",
            "var(--primary)/101",
            "var(--primary)/050",
        ] {
            assert_eq!(parse_token(text), None, "{text}");
        }
    }

    #[test]
    fn built_in_themes_have_their_schemes() {
        assert_eq!(color_scheme(light_theme()), ColorScheme::Light);
        assert_eq!(color_scheme(dark_theme()), ColorScheme::Dark);
    }

    #[test]
    fn a_token_the_theme_lacks_is_no_colour() {
        let system = SystemAppearance::default();
        assert_eq!(resolve_color("var(--nope)", light_theme(), &system), None);
        assert_eq!(
            resolve_color(
                "color-mix(in srgb, var(--nope), red)",
                light_theme(),
                &system
            ),
            None
        );
        assert_eq!(
            resolve_color("var(--primary)", light_theme(), &system),
            Rgba::from_hex("#18181b")
        );
    }

    #[test]
    fn a_style_with_nothing_to_resolve_comes_back_as_itself() {
        let theme = light_theme();
        let plain = crate::style! { padding: 8, width: "50%", fontFamily: "Inter", gridColumn: "1 / 3", background: "#ff0000", hover: { opacity: 0.5 } };
        assert!(Style::ptr_eq(&resolve_theme_style(&plain, theme), &plain));
        let themed = crate::css::parse_style(
            "background: var(--primary); color: red; box-shadow: 0 1px 2px var(--ring); filter: drop-shadow(0 0 2px red); \
             background-image: linear-gradient(red, var(--primary)); accent-color: var(--primary)",
        )
        .expect("valid");
        let themed = themed.with(
            StyleKey::Hover,
            crate::style! { foreground: "primary", transform: "scale(1.1)" },
        );
        let resolved = resolve_theme_style(&themed, theme);
        assert!(!Style::ptr_eq(&resolved, &themed));
        assert_eq!(
            resolved.get_host(HostKey::AccentColor),
            resolved.get(StyleKey::Background)
        );
        assert!(Style::ptr_eq(
            &resolve_theme_style(&resolved, theme),
            &resolved
        ));
    }

    #[test]
    fn colours_reading_current_color_stay_for_the_painter_and_resolve_there() {
        let theme = light_theme();
        let system = SystemAppearance::default();
        let plain = resolve_theme_style(
            &crate::css::parse_style("color: currentcolor; background: #fff; filter: drop-shadow(0 1px 2px currentcolor)").expect("valid"),
            theme,
        );
        assert!(
            !plain.reads_current_color(),
            "native follows a plain currentColor foreground and drop shadow"
        );
        let current = CurrentColors {
            own: Rgba::rgb(255, 0, 0),
            inherited: Rgba::rgb(0, 0, 255),
        };
        let written = crate::css::parse_style(
            "color: color-mix(in srgb, currentcolor, white); background: linear-gradient(currentcolor, red); \
             border-color: currentcolor; box-shadow: 0 1px 2px rgb(from currentcolor r g b / 50%); \
             filter: drop-shadow(0 1px 2px color-mix(in srgb, currentcolor, black))",
        )
        .expect("valid")
        .with(StyleKey::Hover, crate::style! { outlineColor: "color-mix(in srgb, currentcolor 25%, white)" });
        let style = resolve_theme_style(&written, theme);
        assert!(style.reads_current_color() && !written.reads_current_color());
        assert_eq!(resolve_theme_style(&style, theme), style);
        assert!(
            style.without_host().reads_current_color()
                && crate::host::settled(&style).reads_current_color()
        );
        let hover_only = resolve_theme_style(
            &crate::style! { padding: 4, hover: { borderColor: "currentColor" } },
            theme,
        );
        assert!(
            hover_only.reads_current_color(),
            "a state style's colour notes the style"
        );
        let resolved = resolve_current_color(&style, current, false, &system);
        assert!(
            resolved.reads_current_color(),
            "it resolves again when the colours change"
        );
        let colour = |text: &str| {
            Some(StyleValue::Color(
                crate::css::parse_color(text).expect(text),
            ))
        };
        assert_eq!(
            resolved.get(StyleKey::Foreground).cloned(),
            colour("#8080ff"),
            "the parent's colour"
        );
        assert_eq!(resolved.get(StyleKey::BorderColor).cloned(), colour("red"));
        let Some(StyleValue::Gradient(gradient)) = resolved.get(StyleKey::Background) else {
            panic!("a gradient")
        };
        assert_eq!(Some(gradient.stops[0].color.clone()), colour("red"));
        let shadow = match resolved.get(StyleKey::BoxShadow) {
            Some(StyleValue::Shadow(shadow)) => shadow.color.clone(),
            Some(StyleValue::Shadows(shadows)) => shadows[0].color.clone(),
            other => panic!("a shadow, not {other:?}"),
        };
        assert_eq!(Some(shadow), colour("#ff000080"));
        let hover = resolved
            .get(StyleKey::Hover)
            .and_then(StyleValue::as_style)
            .expect("a hover style");
        assert_eq!(
            hover.get(StyleKey::OutlineColor).cloned(),
            colour("color-mix(in srgb, red 25%, white)")
        );
        assert!(
            format!("{:?}", resolved.get(StyleKey::Filter)).contains("Color"),
            "{:?}",
            resolved.get(StyleKey::Filter)
        );
    }

    #[test]
    fn a_filtered_style_stays_noted_while_a_value_it_keeps_reads_current_color() {
        let theme = light_theme();
        let written =
            crate::style! { background: "color-mix(in srgb, currentcolor 50%, red)", padding: 4 }
                .with(StyleKey::Width, StyleValue::Null);
        let style = resolve_theme_style(&written, theme);
        assert!(style.reads_current_color());
        let set = style.filter(|_, value| !matches!(value, StyleValue::Null));
        assert!(
            set.reads_current_color(),
            "the mix it keeps reads currentcolor"
        );
        assert_eq!(set.len(), 2);
        assert!(
            !style
                .filter(|key, _| key != StyleKey::Background)
                .reads_current_color(),
            "nothing it keeps reads it"
        );
        let state = resolve_theme_style(
            &crate::style! { padding: 4, hover: { outlineColor: "color-mix(in srgb, currentcolor 25%, white)" } },
            theme,
        );
        assert!(
            state
                .filter(|key, _| key == StyleKey::Hover)
                .reads_current_color(),
            "a state style's colour"
        );
        assert!(
            !state
                .filter(|key, _| key == StyleKey::Padding)
                .reads_current_color()
        );
    }
}
