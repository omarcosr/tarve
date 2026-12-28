//! Each CSS property as the style keys it sets (css.ts `cssStyle`, the reconciler's
//! `canonicalizeIntrinsicStyle` and theme.ts `resolveThemeStyle` together).
use super::math::{self, Expr, Quantity, Units};
use super::paint;
use super::suggest;
use super::transform::{self, Composed, TransformParts};
use super::{CssContext, Declaration, RawDeclaration, commas, split_top_level, words};
use crate::{Corners, Field, HostKey, List, Shared, Sides, StyleKey, StyleValue, Text, Unit};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

/// What lengths a property takes.
#[derive(Clone, Copy)]
struct Spec {
    /// A percentage of the box (kept for native).
    percent: bool,
    /// Viewport units stay viewport units (the key's native form takes them).
    viewport: bool,
    auto: bool,
    negative: bool,
    /// A plain number is px.
    unitless: bool,
}

const SIZE: Spec = Spec {
    percent: true,
    viewport: true,
    auto: true,
    negative: false,
    unitless: false,
};
const OFFSET: Spec = Spec {
    negative: true,
    ..SIZE
};
const PADDING: Spec = Spec {
    auto: false,
    ..SIZE
};
const MARGIN: Spec = Spec {
    negative: true,
    ..SIZE
};
const GAP: Spec = Spec {
    percent: true,
    viewport: false,
    auto: false,
    negative: false,
    unitless: false,
};
const LINE: Spec = Spec {
    percent: false,
    viewport: false,
    auto: false,
    negative: false,
    unitless: false,
};
const RADIUS: Spec = Spec {
    percent: true,
    ..LINE
};
const SIGNED: Spec = Spec {
    negative: true,
    ..LINE
};
const INDENT: Spec = Spec {
    percent: true,
    negative: true,
    ..LINE
};

/// `transition-property`, `-duration`, `-delay` and `-timing-function` as the lists they hold.
#[derive(Clone, Debug)]
struct Transitions {
    property: Vec<String>,
    duration: Vec<String>,
    delay: Vec<String>,
    timing: Vec<String>,
}

impl Default for Transitions {
    fn default() -> Self {
        Transitions {
            property: vec!["all".into()],
            duration: vec!["0s".into()],
            delay: vec!["0s".into()],
            timing: vec!["ease".into()],
        }
    }
}

pub(crate) struct Builder {
    /// What `font-size` is of.
    parent: CssContext,
    /// With the list's own font size, for `em`.
    context: CssContext,
    out: BTreeMap<StyleKey, StyleValue>,
    host: BTreeMap<HostKey, StyleValue>,
    transform: TransformParts,
    transitions: Option<Transitions>,
    /// The list's custom properties (`--gap: 12px`), which its `var()` reads.
    variables: Vec<(String, String)>,
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

/// Properties with no Tarve form that a style sheet still writes: they apply nothing.
const IGNORED: &[&str] = &[
    "background-position",
    "background-position-x",
    "background-position-y",
    "background-repeat",
    "background-attachment",
    "background-clip",
    "background-origin",
    "border-image",
    "border-image-source",
    "border-image-slice",
    "border-image-width",
    "border-image-outset",
    "border-image-repeat",
    "list-style",
    "list-style-type",
    "list-style-position",
    "list-style-image",
    "animation-play-state",
    "animation-composition",
    "animation-timeline",
    "animation-range",
    "animation-range-start",
    "animation-range-end",
    "transition-behavior",
    "-webkit-font-smoothing",
    "-moz-osx-font-smoothing",
    "text-rendering",
    "will-change",
    "touch-action",
    "-webkit-tap-highlight-color",
    "scroll-behavior",
    "overscroll-behavior",
    "overscroll-behavior-x",
    "overscroll-behavior-y",
    "backface-visibility",
    "-webkit-backface-visibility",
    "contain",
    "isolation",
    "-webkit-box-orient",
    "-moz-appearance",
    "fill",
    "stroke",
    "object-position",
    "speak",
    "-webkit-text-size-adjust",
    "text-size-adjust",
    "font-display",
    "src",
    "unicode-range",
    "font-smooth",
    "forced-color-adjust",
    "print-color-adjust",
    "color-scheme",
    "box-decoration-break",
    "-webkit-box-decoration-break",
];

/// Properties whose keys are host keys (`crate::host`), and the `animation` shorthand, which native
/// holds as an object: kept as TSX style objects hold them, for the runtime to resolve.
const HOST_PROPERTIES: &[&str] = &[
    "content",
    "appearance",
    "-webkit-appearance",
    "writing-mode",
    "accent-color",
    "object-fit",
    "overflow-x",
    "overflow-y",
    "background-size",
    "animation",
    "animation-name",
    "animation-duration",
    "animation-delay",
    "animation-iteration-count",
    "animation-direction",
    "animation-fill-mode",
    "animation-timing-function",
];

/// The `animation` longhands the shorthand resets.
const ANIMATION_LONGHANDS: [HostKey; 7] = [
    HostKey::AnimationName,
    HostKey::AnimationDuration,
    HostKey::AnimationDelay,
    HostKey::AnimationIterationCount,
    HostKey::AnimationDirection,
    HostKey::AnimationFillMode,
    HostKey::AnimationTimingFunction,
];

const OBJECT_FITS: [&str; 5] = ["fill", "contain", "cover", "none", "scale-down"];

/// The host key of a property in `HOST_PROPERTIES` (`animation` is a schema key's).
fn host_key(name: &str) -> Option<HostKey> {
    if name == "-webkit-appearance" {
        return Some(HostKey::Appearance);
    }
    HOST_PROPERTIES
        .contains(&name)
        .then(|| HostKey::from_name(&camel(name)))
        .flatten()
}

/// An `overflow` keyword; `overlay` is `auto`, as in Chrome.
fn overflow_keyword(text: &str) -> Option<&'static str> {
    Some(match text.to_ascii_lowercase().as_str() {
        "visible" => "visible",
        "hidden" => "hidden",
        "clip" => "clip",
        "auto" | "overlay" => "auto",
        "scroll" => "scroll",
        _ => return None,
    })
}

/// The size after a `/` in a `background` shorthand: `cover`, `contain`, or one or two numbers
/// with an optional `%` (css.ts's `/\/\s*(cover|contain|[\d.]+%?(?:\s+[\d.]+%?)?)/`).
fn slash_size(value: &str) -> Option<&str> {
    let number = |text: &str| {
        let digits = text
            .bytes()
            .take_while(|byte| byte.is_ascii_digit() || *byte == b'.')
            .count();
        (digits > 0).then(|| digits + usize::from(text[digits..].starts_with('%')))
    };
    value.match_indices('/').find_map(|(at, _)| {
        let after = value[at + 1..].trim_start();
        if let Some(word) = ["cover", "contain"]
            .into_iter()
            .find(|word| after.starts_with(word))
        {
            return Some(&after[..word.len()]);
        }
        let first = number(after)?;
        let rest = &after[first..];
        let gap = rest.len() - rest.trim_start().len();
        let second = (gap > 0).then(|| number(&rest[gap..])).flatten();
        Some(&after[..second.map_or(first, |second| first + gap + second)])
    })
}

/// Properties Chrome knows that Tarve has no form for: an error naming it so.
const UNSUPPORTED: &[&str] = &[
    "mix-blend-mode",
    "background-blend-mode",
    "perspective",
    "perspective-origin",
    "transform-style",
    "transform-box",
    "vertical-align",
    "table-layout",
    "border-collapse",
    "border-spacing",
    "caption-side",
    "empty-cells",
    "quotes",
    "counter-reset",
    "counter-increment",
    "counter-set",
    "hyphens",
    "orphans",
    "widows",
    "page-break-before",
    "page-break-after",
    "page-break-inside",
    "break-before",
    "break-after",
    "break-inside",
    "image-rendering",
    "resize",
    "float",
    "clear",
    "columns",
    "column-count",
    "column-width",
    "column-rule",
    "column-span",
    "column-fill",
    "grid-template-areas",
    "grid-template",
    "grid",
    "shape-outside",
    "shape-margin",
    "text-wrap",
    "text-wrap-mode",
    "text-wrap-style",
    "white-space-collapse",
    "text-justify",
    "text-emphasis",
    "font-variant",
    "font-variant-caps",
    "font-variant-ligatures",
    "font-kerning",
    "font-stretch",
    "font-synthesis",
    "font-optical-sizing",
    "font-variation-settings",
    "unicode-bidi",
    "inline-size",
    "block-size",
    "min-inline-size",
    "max-inline-size",
    "min-block-size",
    "max-block-size",
    "scroll-snap-type",
    "scroll-snap-align",
    "scroll-margin",
    "scroll-padding",
    "scrollbar-gutter",
    "caret",
    "outline-style-auto",
    "zoom",
    "mask",
    "mask-size",
    "mask-position",
    "mask-repeat",
    "mask-mode",
    "-webkit-mask",
    "offset",
    "offset-path",
    "offset-distance",
    "container",
    "container-type",
    "container-name",
    "anchor-name",
    "position-anchor",
    "position-area",
    "inset-area",
    "field-sizing",
    "interpolate-size",
];

/// Every property this module reads, for the nearest-name hint.
const PROPERTIES: &[&str] = &[
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "top",
    "right",
    "bottom",
    "left",
    "inset",
    "inset-inline",
    "inset-block",
    "inset-inline-start",
    "inset-inline-end",
    "inset-block-start",
    "inset-block-end",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "margin-inline",
    "margin-block",
    "margin-inline-start",
    "margin-inline-end",
    "margin-block-start",
    "margin-block-end",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "padding-inline",
    "padding-block",
    "padding-inline-start",
    "padding-inline-end",
    "padding-block-start",
    "padding-block-end",
    "gap",
    "row-gap",
    "column-gap",
    "grid-gap",
    "grid-row-gap",
    "grid-column-gap",
    "flex",
    "flex-grow",
    "flex-shrink",
    "flex-basis",
    "flex-direction",
    "flex-wrap",
    "flex-flow",
    "order",
    "align-items",
    "align-content",
    "align-self",
    "justify-content",
    "justify-items",
    "justify-self",
    "place-items",
    "place-content",
    "place-self",
    "display",
    "position",
    "z-index",
    "aspect-ratio",
    "box-sizing",
    "overflow",
    "visibility",
    "opacity",
    "cursor",
    "pointer-events",
    "user-select",
    "-webkit-user-select",
    "color",
    "background",
    "background-color",
    "background-image",
    "border",
    "border-top",
    "border-right",
    "border-bottom",
    "border-left",
    "border-width",
    "border-style",
    "border-color",
    "border-top-width",
    "border-right-width",
    "border-bottom-width",
    "border-left-width",
    "border-top-style",
    "border-right-style",
    "border-bottom-style",
    "border-left-style",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-inline",
    "border-block",
    "border-inline-start",
    "border-inline-end",
    "border-block-start",
    "border-block-end",
    "border-inline-width",
    "border-block-width",
    "border-inline-color",
    "border-block-color",
    "border-inline-start-width",
    "border-inline-end-width",
    "border-block-start-width",
    "border-block-end-width",
    "border-inline-start-color",
    "border-inline-end-color",
    "border-block-start-color",
    "border-block-end-color",
    "border-radius",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-bottom-right-radius",
    "border-bottom-left-radius",
    "border-start-start-radius",
    "border-start-end-radius",
    "border-end-start-radius",
    "border-end-end-radius",
    "outline",
    "outline-width",
    "outline-style",
    "outline-color",
    "outline-offset",
    "box-shadow",
    "text-shadow",
    "filter",
    "backdrop-filter",
    "-webkit-backdrop-filter",
    "mask-image",
    "-webkit-mask-image",
    "transform",
    "translate",
    "rotate",
    "scale",
    "transform-origin",
    "transition",
    "transition-property",
    "transition-duration",
    "transition-delay",
    "transition-timing-function",
    "font",
    "font-size",
    "font-weight",
    "font-family",
    "font-style",
    "line-height",
    "letter-spacing",
    "word-spacing",
    "text-align",
    "text-transform",
    "text-indent",
    "text-overflow",
    "white-space",
    "word-break",
    "overflow-wrap",
    "word-wrap",
    "tab-size",
    "font-variant-numeric",
    "font-feature-settings",
    "line-clamp",
    "-webkit-line-clamp",
    "direction",
    "text-decoration",
    "text-decoration-line",
    "text-decoration-style",
    "text-decoration-color",
    "text-decoration-thickness",
    "text-underline-offset",
    "caret-color",
    "scrollbar-color",
    "scrollbar-width",
    "clip-path",
    "stroke-width",
    "grid-template-columns",
    "grid-template-rows",
    "grid-auto-rows",
    "grid-auto-columns",
    "grid-auto-flow",
    "grid-column",
    "grid-row",
    "grid-column-start",
    "grid-column-end",
    "grid-row-start",
    "grid-row-end",
    "grid-area",
    "position-try-fallbacks",
];

fn invalid(value: &str) -> String {
    format!("invalid value `{value}`")
}

/// A CSS-wide keyword: it leaves the key to the cascade, which a declaration list alone keeps as text.
fn wide_keyword(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    )
}

impl Builder {
    pub fn new(context: CssContext, list: &[RawDeclaration]) -> Self {
        let mut builder = Builder {
            parent: context,
            context,
            out: BTreeMap::new(),
            host: BTreeMap::new(),
            transform: TransformParts::default(),
            transitions: None,
            variables: list
                .iter()
                .filter(|declaration| declaration.name.starts_with("--"))
                .map(|declaration| {
                    (
                        declaration.name.clone(),
                        declaration.value.trim().to_owned(),
                    )
                })
                .collect(),
        };
        // `em` lengths are of the element's own font size when the list sets one.
        if let Some(own) = list
            .iter()
            .rev()
            .find(|declaration| declaration.name == "font-size")
            && let Ok(value) = builder.computed(own.value)
            && let Some(size) = builder.font_size(&value)
        {
            builder.context.font_size = size;
        }
        builder
    }

    /// The schema entries, and the host keys' in `HostKey` order.
    pub fn finish(self) -> (Vec<Declaration>, Vec<(HostKey, StyleValue)>) {
        let declarations = self
            .out
            .into_iter()
            .map(|(key, value)| Declaration { key, value })
            .collect();
        (declarations, self.host.into_iter().collect())
    }

    fn set(&mut self, key: StyleKey, value: StyleValue) {
        self.out.insert(key, value);
    }

    fn set_host(&mut self, key: HostKey, value: StyleValue) {
        self.host.insert(key, value);
    }

    fn remove_host(&mut self, key: HostKey) {
        self.host.remove(&key);
    }

    /// `overflow` with one value: the longhands go.
    fn overflow(&mut self, value: &'static str) {
        self.remove_host(HostKey::OverflowX);
        self.remove_host(HostKey::OverflowY);
        let value = StyleKey::Overflow
            .keyword(value)
            .map_or_else(|| StyleValue::str(value), StyleValue::Keyword);
        self.set(StyleKey::Overflow, value);
    }

    /// A property whose key is a host key, or the `animation` shorthand: the text TSX style
    /// objects hold (css.ts `cssStyle`), checked where CSS has a closed set of values.
    fn host_property(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        let text = value.trim();
        let lower = text.to_ascii_lowercase();
        let key = host_key(name);
        Some(match name {
            "animation" => {
                for key in ANIMATION_LONGHANDS {
                    self.remove_host(key);
                }
                self.set(StyleKey::Animation, StyleValue::str(text));
                Ok(())
            }
            "accent-color" if lower == "auto" => {
                self.set_host(HostKey::AccentColor, StyleValue::str("auto"));
                Ok(())
            }
            "accent-color" => self
                .color(text)
                .map(|color| self.set_host(HostKey::AccentColor, color)),
            "object-fit" => match OBJECT_FITS.iter().find(|fit| **fit == lower) {
                Some(fit) => {
                    self.set_host(HostKey::ObjectFit, StyleValue::str(*fit));
                    Ok(())
                }
                None => Err(format!(
                    "{}{}",
                    invalid(text),
                    suggest::hint(&lower, OBJECT_FITS.iter().copied())
                )),
            },
            "overflow-x" | "overflow-y" => match (key, overflow_keyword(text)) {
                (Some(key), Some(keyword)) => {
                    self.set_host(key, StyleValue::str(keyword));
                    Ok(())
                }
                _ => Err(invalid(text)),
            },
            "background-size" => {
                let parts = words(text);
                let size = |part: &&str| {
                    part.eq_ignore_ascii_case("auto")
                        || part.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                        || math::is_math(part)
                };
                let valid = matches!(lower.as_str(), "cover" | "contain")
                    || (matches!(parts.len(), 1 | 2) && parts.iter().all(size));
                if !valid {
                    return Some(Err(invalid(text)));
                }
                self.set_host(HostKey::BackgroundSize, StyleValue::str(text));
                Ok(())
            }
            // Only an element's first animation runs: each longhand's first value is its.
            _ if name.starts_with("animation-") => {
                self.set_host(
                    key?,
                    StyleValue::str(commas(text).first().copied().unwrap_or(text)),
                );
                Ok(())
            }
            _ => {
                let key = key?;
                self.set_host(key, StyleValue::str(text));
                Ok(())
            }
        })
    }

    fn remove(&mut self, key: StyleKey) {
        self.out.remove(&key);
    }

    fn units(&self, viewport: bool) -> Units<'_> {
        Units {
            context: &self.context,
            keep_viewport: viewport,
            percent_of: None,
        }
    }

    /// A declared value as it computes: `var()` of the list's custom properties, else of the
    /// theme's colours kept as tokens, else by its fallback; the side of `light-dark()`; `env()`'s
    /// fallback.
    fn computed(&self, value: &str) -> Result<String> {
        let mut out = value.trim().to_owned();
        for _ in 0..8 {
            let Some(start) = find_call(&out, "var(") else {
                break;
            };
            let (name, fallback, end) = call_args(&out, start + 4).ok_or_else(|| invalid(value))?;
            let name = name.trim();
            let declared = self.variables.iter().rev().find(|(known, _)| known == name);
            let replacement = match (declared, fallback) {
                (Some((_, declared)), _) => declared.clone(),
                (None, Some(fallback)) => fallback.trim().to_owned(),
                (None, None) => {
                    let css = name.strip_prefix("--").unwrap_or(name);
                    if crate::theme::ThemeColor::from_css_name(css).is_some() {
                        // A theme token stays (marked until the loop ends); the colour readers take it.
                        format!("\u{1}{css}\u{2}")
                    } else {
                        return Err(format!(
                            "`{name}` is a custom property, which only the cascade resolves"
                        ));
                    }
                }
            };
            out.replace_range(start..end, &replacement);
        }
        let out = out.replace('\u{1}', "var(--").replace('\u{2}', ")");
        let mut out = out;
        while let Some(start) = find_call(&out, "light-dark(") {
            let open = start + "light-dark(".len();
            let close = matching(&out, open - 1).ok_or_else(|| invalid(value))?;
            let both = split_top_level(&out[open..close], |c| c == ',');
            if both.len() != 2 {
                return Err(invalid(value));
            }
            let side = both[usize::from(self.context.dark)].to_owned();
            out.replace_range(start..close + 1, &side);
        }
        while let Some(start) = find_call(&out, "env(") {
            let close = matching(&out, start + 3).ok_or_else(|| invalid(value))?;
            let args = commas(&out[start + 4..close]);
            let fallback = args[1..].join(", ");
            let fallback = if fallback.trim().is_empty() {
                "0px".to_owned()
            } else {
                fallback.trim().to_owned()
            };
            out.replace_range(start..close + 1, &fallback);
        }
        Ok(out)
    }

    /// A length as `spec` takes it.
    fn length(&self, text: &str, spec: Spec) -> Option<StyleValue> {
        let text = text.trim();
        if spec.auto && text.eq_ignore_ascii_case("auto") {
            return Some(StyleValue::Auto);
        }
        let units = self.units(spec.viewport);
        let quantity = match math::number_token(text, 0) {
            Some((number, unit, end)) if end == text.len() => {
                if !spec.negative && number < 0.0 {
                    return None;
                }
                if unit.is_empty() {
                    return (number == 0.0 || spec.unitless).then_some(StyleValue::Number(number));
                }
                let lower = unit.to_ascii_lowercase();
                if let Some(kept) = Unit::from_suffix(&lower).filter(|unit| unit.is_viewport())
                    && spec.viewport
                {
                    return Some(StyleValue::Length(number, kept));
                }
                if unit == "%" {
                    return spec
                        .percent
                        .then_some(StyleValue::Length(number, Unit::Percent));
                }
                math::quantity(number, unit, &units)?
            }
            _ if math::is_math(text) => math::math(text, &units)?,
            _ => return None,
        };
        match quantity {
            Quantity::Length(expr) => self.expr_value(expr.rounded(), spec),
            Quantity::Number(number) => {
                (number == 0.0 || spec.unitless).then_some(StyleValue::Number(math::finite(number)))
            }
            _ => None,
        }
    }

    fn expr_value(&self, expr: Expr, spec: Spec) -> Option<StyleValue> {
        let has_percent = expr_has_percent(&expr);
        if has_percent && !spec.percent {
            return None;
        }
        if let Expr::Sum(sum) = &expr {
            let kinds = [sum.px, sum.percent, sum.vw, sum.vh, sum.vmin, sum.vmax]
                .iter()
                .filter(|value| **value != 0.0)
                .count();
            if kinds <= 1 {
                let value = if sum.percent != 0.0 {
                    StyleValue::Length(sum.percent, Unit::Percent)
                } else if sum.vw != 0.0 {
                    StyleValue::Length(sum.vw, Unit::Vw)
                } else if sum.vh != 0.0 {
                    StyleValue::Length(sum.vh, Unit::Vh)
                } else if sum.vmin != 0.0 {
                    StyleValue::Length(sum.vmin, Unit::Vmin)
                } else if sum.vmax != 0.0 {
                    StyleValue::Length(sum.vmax, Unit::Vmax)
                } else {
                    StyleValue::Number(if spec.negative {
                        sum.px
                    } else {
                        sum.px.max(0.0)
                    })
                };
                return Some(value);
            }
        }
        Some(StyleValue::Calc(Shared::new(expr.to_calc())))
    }

    /// A px length (no percentage, no viewport units kept).
    fn px(&self, text: &str, spec: Spec) -> Option<f64> {
        match self.length(
            text,
            Spec {
                percent: false,
                viewport: false,
                ..spec
            },
        )? {
            StyleValue::Number(value) => Some(value),
            _ => None,
        }
    }

    /// A number, or math computing one.
    fn number(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        if let Some((number, unit, end)) = math::number_token(text, 0)
            && end == text.len()
            && unit.is_empty()
        {
            return Some(number);
        }
        if math::is_math(text)
            && let Some(Quantity::Number(value)) = math::math(text, &self.units(false))
        {
            return Some(math::round_to(math::finite(value), 1e6));
        }
        None
    }

    /// A `font-size` in px: of the parent's size for `em`, `%`, `smaller` and `larger`.
    fn font_size(&self, value: &str) -> Option<f64> {
        let inherited = self.parent.font_size;
        let keyword = match value {
            "xx-small" => Some(9.0),
            "x-small" => Some(10.0),
            "small" => Some(13.0),
            "medium" | "initial" => Some(16.0),
            "large" => Some(18.0),
            "x-large" => Some(24.0),
            "xx-large" => Some(32.0),
            "xxx-large" => Some(48.0),
            "smaller" => Some(inherited / 1.2),
            "larger" => Some(inherited * 1.2),
            _ => None,
        };
        if keyword.is_some() {
            return keyword;
        }
        let context = CssContext {
            font_size: inherited,
            ..self.context
        };
        let units = Units {
            context: &context,
            keep_viewport: false,
            percent_of: Some(inherited),
        };
        let quantity = match math::number_token(value, 0) {
            Some((number, unit, end)) if end == value.len() => {
                if number < 0.0 || unit.is_empty() && number != 0.0 {
                    return None;
                }
                math::quantity(number, unit, &units)?
            }
            _ if math::is_math(value) => math::math(value, &units)?,
            _ => return None,
        };
        match quantity {
            Quantity::Length(expr) => expr.rounded().as_px().map(|px| px.max(0.0)),
            Quantity::Number(0.0) => Some(0.0),
            _ => None,
        }
    }

    fn color(&self, text: &str) -> Result<StyleValue> {
        paint::color_value(text, self.context.dark).map_err(|error| {
            let lower = text.trim().to_ascii_lowercase();
            if lower.contains('(') {
                error
            } else {
                format!(
                    "{error}{}",
                    suggest::hint(&lower, super::color::color_names())
                )
            }
        })
    }

    /// One of `key`'s keywords.
    fn keyword(&self, key: StyleKey, value: &str) -> Result<StyleValue> {
        let lower = value.trim().to_ascii_lowercase();
        key.keyword(&lower).map(StyleValue::Keyword).ok_or_else(|| {
            format!(
                "`{}` has no Tarve form{}",
                value.trim(),
                suggest::hint(&lower, key.values().iter().copied())
            )
        })
    }

    pub fn apply(&mut self, name: &str, raw: &str) -> Result<()> {
        if name.starts_with("--") {
            return Ok(());
        }
        if IGNORED.contains(&name) {
            return Ok(());
        }
        if UNSUPPORTED.contains(&name) {
            return Err("has no Tarve equivalent".into());
        }
        let value = self.computed(raw)?;
        let value = value.as_str();
        if wide_keyword(value) {
            return self.wide(name, value);
        }
        if let Some(result) = self.host_property(name, value) {
            return result;
        }
        if name == "font-size" {
            let size = self.font_size(value).ok_or_else(|| invalid(value))?;
            self.set(StyleKey::FontSize, StyleValue::Number(size));
            return Ok(());
        }
        if let Some(result) = self.layout(name, value) {
            return result;
        }
        if let Some(result) = self.boxes(name, value) {
            return result;
        }
        if let Some(result) = self.borders(name, value) {
            return result;
        }
        if let Some(result) = self.paints(name, value) {
            return result;
        }
        if let Some(result) = self.motion(name, value) {
            return result;
        }
        if let Some(result) = self.text(name, value) {
            return result;
        }
        if let Some(result) = self.grid(name, value) {
            return result;
        }
        Err(format!(
            "unknown property{}",
            suggest::hint(
                name,
                PROPERTIES
                    .iter()
                    .chain(HOST_PROPERTIES)
                    .chain(IGNORED)
                    .chain(UNSUPPORTED)
                    .copied()
            )
        ))
    }

    /// `inherit`, `initial`, …: the key keeps the keyword as text, which the cascade resolves.
    fn wide(&mut self, name: &str, value: &str) -> Result<()> {
        let key = match name {
            "color" => Some(StyleKey::Foreground),
            "background" | "background-color" => Some(StyleKey::Background),
            "border-radius" => Some(StyleKey::Radius),
            "border-color" => Some(StyleKey::BorderColor),
            "flex-grow" => Some(StyleKey::Grow),
            "flex-shrink" => Some(StyleKey::Shrink),
            "flex-basis" => Some(StyleKey::Basis),
            "align-items" => Some(StyleKey::Align),
            "justify-content" => Some(StyleKey::Justify),
            "grid-template-columns" => Some(StyleKey::Columns),
            "grid-template-rows" => Some(StyleKey::Rows),
            "word-wrap" => Some(StyleKey::OverflowWrap),
            "animation" => Some(StyleKey::Animation),
            _ if host_key(name).is_some() => {
                if let Some(key) = host_key(name) {
                    self.set_host(key, StyleValue::str(value.to_ascii_lowercase()));
                }
                return Ok(());
            }
            "direction" => {
                match value.to_ascii_lowercase().as_str() {
                    "initial" => self.set(StyleKey::TextDirection, StyleValue::Keyword(0)),
                    _ => self.remove(StyleKey::TextDirection),
                }
                return Ok(());
            }
            _ => PROPERTIES
                .contains(&name)
                .then(|| StyleKey::from_name(&camel(name)))
                .flatten(),
        };
        if let Some(key) = key {
            self.set(key, StyleValue::str(value.to_ascii_lowercase()));
        }
        Ok(())
    }

    fn layout(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        let size_key = match name {
            "width" => Some(StyleKey::Width),
            "height" => Some(StyleKey::Height),
            "min-width" => Some(StyleKey::MinWidth),
            "min-height" => Some(StyleKey::MinHeight),
            "max-width" => Some(StyleKey::MaxWidth),
            "max-height" => Some(StyleKey::MaxHeight),
            "flex-basis" => Some(StyleKey::Basis),
            _ => None,
        };
        if let Some(key) = size_key {
            return Some(self.size(key, name, value));
        }
        let offset_key = match name {
            "top" => Some(StyleKey::Top),
            "right" => Some(StyleKey::Right),
            "bottom" => Some(StyleKey::Bottom),
            "left" => Some(StyleKey::Left),
            "inset-inline-start" => Some(StyleKey::InsetInlineStart),
            "inset-inline-end" => Some(StyleKey::InsetInlineEnd),
            "inset-block-start" => Some(StyleKey::InsetBlockStart),
            "inset-block-end" => Some(StyleKey::InsetBlockEnd),
            _ => None,
        };
        if let Some(key) = offset_key {
            return Some(match self.length(value, OFFSET) {
                Some(length) => {
                    self.set(key, length);
                    Ok(())
                }
                None => Err(invalid(value)),
            });
        }
        Some(match name {
            "inset" | "inset-inline" | "inset-block" => {
                let keys: &[StyleKey] = match name {
                    "inset" => &[
                        StyleKey::Top,
                        StyleKey::Right,
                        StyleKey::Bottom,
                        StyleKey::Left,
                    ],
                    "inset-inline" => &[StyleKey::InsetInlineStart, StyleKey::InsetInlineEnd],
                    _ => &[StyleKey::InsetBlockStart, StyleKey::InsetBlockEnd],
                };
                let parts = words(value);
                let lengths = parts
                    .iter()
                    .map(|part| self.length(part, OFFSET))
                    .collect::<Option<Vec<_>>>();
                match lengths {
                    Some(lengths) if !lengths.is_empty() && lengths.len() <= keys.len() => {
                        for (index, key) in keys.iter().enumerate() {
                            let value = &lengths[box_index(index, lengths.len(), keys.len())];
                            // `auto` leaves the side to the box (css.ts skips it).
                            if *value != StyleValue::Auto {
                                self.set(*key, value.clone());
                            }
                        }
                        Ok(())
                    }
                    _ => Err(invalid(value)),
                }
            }
            "position" => match value.to_ascii_lowercase().as_str() {
                // `fixed` is absolute to its positioned ancestor (the viewport while unscrolled).
                "fixed" => {
                    self.set(StyleKey::Position, StyleValue::Keyword(1));
                    Ok(())
                }
                // Kept: a later rule or state may set it over a positioned one; the cascade's end
                // takes it out with the offsets (`host::settled`).
                "static" => {
                    self.set(StyleKey::Position, StyleValue::str("static"));
                    Ok(())
                }
                other => self
                    .keyword(StyleKey::Position, other)
                    .map(|keyword| self.set(StyleKey::Position, keyword)),
            },
            "display" => {
                let lower = value.to_ascii_lowercase();
                // Inline-level boxes are as wide as their content: `inline` marks them for the
                // renderer, which knows whether their parent lays them out as a line or as items.
                let inline = match lower.as_str() {
                    "inline-flex" | "inline-grid" | "inline" => Some(StyleValue::Bool(true)),
                    // A box of its own on the line: `"block"` keeps it out of text runs.
                    "inline-block" => Some(StyleValue::str("block")),
                    _ => None,
                };
                match lower.as_str() {
                    "inline-flex" => self.set(StyleKey::Display, StyleValue::Keyword(0)),
                    "inline-grid" => self.set(StyleKey::Display, StyleValue::Keyword(1)),
                    // Inline-level and legacy boxes: the renderer lays them out by their parent.
                    "inline" | "inline-block" | "contents" | "flow-root" | "-webkit-box"
                    | "-webkit-inline-box" | "list-item" => self.remove(StyleKey::Display),
                    other => match self.keyword(StyleKey::Display, other) {
                        Ok(keyword) => self.set(StyleKey::Display, keyword),
                        Err(error) => return Some(Err(error)),
                    },
                }
                match inline {
                    Some(inline) => self.set_host(HostKey::Inline, inline),
                    None => self.remove_host(HostKey::Inline),
                }
                Ok(())
            }
            "z-index" => {
                if value.eq_ignore_ascii_case("auto") {
                    self.remove(StyleKey::ZIndex);
                    return Some(Ok(()));
                }
                match self.number(value) {
                    Some(number) => {
                        self.set(StyleKey::ZIndex, StyleValue::Number(number.round()));
                        Ok(())
                    }
                    None => Err(invalid(value)),
                }
            }
            "order" => self
                .number(value)
                .map(|number| self.set(StyleKey::Order, StyleValue::Number(number)))
                .ok_or_else(|| invalid(value)),
            "aspect-ratio" => {
                if value.eq_ignore_ascii_case("auto") {
                    self.remove(StyleKey::AspectRatio);
                    return Some(Ok(()));
                }
                let parts: Vec<&str> = value.splitn(2, '/').map(str::trim).collect();
                let ratio = match parts.as_slice() {
                    [one] => self.number(one),
                    [a, b] => self
                        .number(a)
                        .zip(self.number(b))
                        .filter(|(_, b)| *b > 0.0)
                        .map(|(a, b)| a / b),
                    _ => None,
                };
                ratio
                    .map(|ratio| self.set(StyleKey::AspectRatio, StyleValue::Number(ratio)))
                    .ok_or_else(|| invalid(value))
            }
            "box-sizing" => self
                .keyword(StyleKey::BoxSizing, value)
                .map(|keyword| self.set(StyleKey::BoxSizing, keyword)),
            // Scrolling (`auto`, `scroll`) makes a scroll container, which the renderer builds
            // (`host::div_overflow`); two values are the x and y longhands.
            "overflow" => {
                let parts: Option<Vec<&'static str>> =
                    words(value).into_iter().map(overflow_keyword).collect();
                match parts.as_deref() {
                    Some([one]) => {
                        self.overflow(one);
                        Ok(())
                    }
                    Some([x, y]) if x == y => {
                        self.overflow(x);
                        Ok(())
                    }
                    Some([x, y]) => {
                        self.remove(StyleKey::Overflow);
                        self.set_host(HostKey::OverflowX, StyleValue::str(*x));
                        self.set_host(HostKey::OverflowY, StyleValue::str(*y));
                        Ok(())
                    }
                    _ => Err(invalid(value)),
                }
            }
            "visibility" => match value.to_ascii_lowercase().as_str() {
                "collapse" => {
                    self.set(StyleKey::Visibility, StyleValue::Keyword(1));
                    Ok(())
                }
                other => self
                    .keyword(StyleKey::Visibility, other)
                    .map(|keyword| self.set(StyleKey::Visibility, keyword)),
            },
            "flex" => self.flex(value),
            "flex-grow" | "flex-shrink" => {
                let key = if name == "flex-grow" {
                    StyleKey::Grow
                } else {
                    StyleKey::Shrink
                };
                match self.number(value).filter(|number| *number >= 0.0) {
                    Some(number) => {
                        self.set(key, StyleValue::Number(number));
                        self.remove(StyleKey::Flex);
                        Ok(())
                    }
                    None => Err(invalid(value)),
                }
            }
            "flex-direction" => self
                .keyword(StyleKey::Direction, value)
                .map(|keyword| self.set(StyleKey::Direction, keyword)),
            "flex-wrap" => match value.to_ascii_lowercase().as_str() {
                "wrap" => {
                    self.set(StyleKey::Wrap, StyleValue::Bool(true));
                    Ok(())
                }
                "nowrap" => {
                    self.set(StyleKey::Wrap, StyleValue::Bool(false));
                    Ok(())
                }
                "wrap-reverse" => {
                    self.set(StyleKey::Wrap, StyleValue::str("reverse"));
                    Ok(())
                }
                _ => Err(invalid(value)),
            },
            "flex-flow" => {
                let parts = words(value);
                let direction = parts.iter().find(|part| {
                    matches!(**part, "row" | "row-reverse" | "column" | "column-reverse")
                });
                let wrap = parts
                    .iter()
                    .find(|part| matches!(**part, "nowrap" | "wrap" | "wrap-reverse"));
                if parts.len() != usize::from(direction.is_some()) + usize::from(wrap.is_some())
                    || parts.is_empty()
                {
                    return Some(Err(invalid(value)));
                }
                // The shorthand resets what it leaves out, which a box that never set it has.
                if direction.is_some() || self.out.contains_key(&StyleKey::Direction) {
                    let keyword = StyleKey::Direction
                        .keyword(direction.copied().unwrap_or("row"))
                        .unwrap_or(0);
                    self.set(StyleKey::Direction, StyleValue::Keyword(keyword));
                }
                if wrap.is_some() || self.out.contains_key(&StyleKey::Wrap) {
                    self.set(
                        StyleKey::Wrap,
                        match wrap.copied() {
                            Some("wrap-reverse") => StyleValue::str("reverse"),
                            Some("wrap") => StyleValue::Bool(true),
                            _ => StyleValue::Bool(false),
                        },
                    );
                }
                Ok(())
            }
            "align-items" | "align-content" | "align-self" | "justify-content"
            | "justify-items" | "justify-self" => {
                let key = match name {
                    "align-items" => StyleKey::Align,
                    "align-content" => StyleKey::AlignContent,
                    "align-self" => StyleKey::AlignSelf,
                    "justify-content" => StyleKey::Justify,
                    "justify-items" => StyleKey::JustifyItems,
                    _ => StyleKey::JustifySelf,
                };
                self.alignment(key, value)
            }
            "place-items" | "place-content" | "place-self" => {
                let (align, justify) = match name {
                    "place-items" => (StyleKey::Align, StyleKey::JustifyItems),
                    "place-content" => (StyleKey::AlignContent, StyleKey::Justify),
                    _ => (StyleKey::AlignSelf, StyleKey::JustifySelf),
                };
                let parts = words(value);
                let take = if matches!(
                    parts.first().copied(),
                    Some("first" | "last" | "safe" | "unsafe")
                ) {
                    2
                } else {
                    1
                };
                if parts.len() < take {
                    return Some(Err(invalid(value)));
                }
                let first = parts[..take].join(" ");
                let rest = parts[take..].join(" ");
                let second = if rest.is_empty() { first.clone() } else { rest };
                self.alignment(align, &first)
                    .and_then(|()| self.alignment(justify, &second))
            }
            "gap" | "grid-gap" => {
                let parts = words(value);
                let lengths = parts
                    .iter()
                    .map(|part| self.gap(part))
                    .collect::<Option<Vec<_>>>();
                match lengths.as_deref() {
                    Some([one]) => {
                        self.set(StyleKey::Gap, one.clone());
                        self.remove(StyleKey::RowGap);
                        self.remove(StyleKey::ColumnGap);
                        Ok(())
                    }
                    Some([row, column]) => {
                        if row == column {
                            self.set(StyleKey::Gap, row.clone());
                            self.remove(StyleKey::RowGap);
                            self.remove(StyleKey::ColumnGap);
                        } else {
                            self.remove(StyleKey::Gap);
                            self.set(StyleKey::RowGap, row.clone());
                            self.set(StyleKey::ColumnGap, column.clone());
                        }
                        Ok(())
                    }
                    _ => Err(invalid(value)),
                }
            }
            "row-gap" | "column-gap" | "grid-row-gap" | "grid-column-gap" => {
                let key = if name.contains("row") {
                    StyleKey::RowGap
                } else {
                    StyleKey::ColumnGap
                };
                match self.gap(value) {
                    Some(length) => {
                        self.set(key, length);
                        Ok(())
                    }
                    None => Err(invalid(value)),
                }
            }
            "position-try-fallbacks" => {
                self.set(StyleKey::PositionTryFallbacks, StyleValue::str(value));
                Ok(())
            }
            _ => return None,
        })
    }

    fn size(&mut self, key: StyleKey, name: &str, value: &str) -> Result<()> {
        let lower = value.to_ascii_lowercase();
        match lower.as_str() {
            "none" if name.starts_with("max-") => {
                self.remove(key);
                return Ok(());
            }
            "auto" if name.starts_with("min-") || name.starts_with("max-") => {
                self.remove(key);
                return Ok(());
            }
            "content" if key == StyleKey::Basis => {
                self.set(key, StyleValue::Auto);
                return Ok(());
            }
            // Intrinsic sizes: the renderer sizes the box by its content.
            "fit-content"
            | "max-content"
            | "min-content"
            | "stretch"
            | "-webkit-fill-available" => {
                return Err("intrinsic sizes have no Tarve form".into());
            }
            _ => {}
        }
        let length = self.length(value, SIZE).ok_or_else(|| invalid(value))?;
        if key == StyleKey::Basis {
            self.remove(StyleKey::Flex);
        }
        self.set(key, length);
        Ok(())
    }

    fn gap(&self, part: &str) -> Option<StyleValue> {
        if part.eq_ignore_ascii_case("normal") {
            return Some(StyleValue::Number(0.0));
        }
        self.length(part, GAP)
    }

    fn flex(&mut self, value: &str) -> Result<()> {
        let parts = words(value);
        let lower = value.to_ascii_lowercase();
        let valid = match lower.as_str() {
            "none" | "auto" | "initial" => true,
            _ => {
                !parts.is_empty()
                    && parts.len() <= 3
                    && parts.iter().enumerate().all(|(index, part)| {
                        self.number(part).is_some_and(|number| number >= 0.0)
                            || (index > 0 || parts.len() == 1) && self.length(part, SIZE).is_some()
                            || part.eq_ignore_ascii_case("content")
                    })
            }
        };
        if !valid {
            return Err(invalid(value));
        }
        for key in [StyleKey::Grow, StyleKey::Shrink, StyleKey::Basis] {
            self.remove(key);
        }
        if parts.len() == 1
            && let Some((number, "", end)) = math::number_token(value, 0)
            && end == value.len()
        {
            self.set(StyleKey::Flex, StyleValue::Number(number));
        } else {
            self.set(
                StyleKey::Flex,
                StyleValue::str(resolve_math_text(value, &self.context)),
            );
        }
        Ok(())
    }

    fn alignment(&mut self, key: StyleKey, value: &str) -> Result<()> {
        let lower = value.trim().to_ascii_lowercase();
        let lower = lower
            .strip_prefix("safe ")
            .or_else(|| lower.strip_prefix("unsafe "))
            .unwrap_or(&lower)
            .to_owned();
        let mapped = match lower.as_str() {
            "normal" | "auto" => {
                self.remove(key);
                return Ok(());
            }
            "space-between" => "between",
            "space-around" => "around",
            "space-evenly" => "evenly",
            "self-start" => "start",
            "self-end" => "end",
            "first baseline" => "baseline",
            other => other,
        };
        let keyword = self.keyword(key, mapped)?;
        self.set(key, keyword);
        Ok(())
    }

    fn sides_of(&self, key: StyleKey) -> Sides {
        match self.out.get(&key) {
            Some(StyleValue::Sides(sides)) => sides.get().clone(),
            Some(value) => Sides {
                top: Some(value.clone()),
                right: Some(value.clone()),
                bottom: Some(value.clone()),
                left: Some(value.clone()),
            },
            None => Sides::default(),
        }
    }

    fn set_side(&mut self, key: StyleKey, side: &str, value: StyleValue) {
        let mut sides = self.sides_of(key);
        *side_slot(&mut sides, side) = Some(value);
        self.set(key, StyleValue::Sides(Shared::new(sides)));
    }

    fn boxes(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        let (key, spec) = match name {
            "padding" => (StyleKey::Padding, PADDING),
            "margin" => (StyleKey::Margin, MARGIN),
            _ => {
                return self.box_parts(name, value);
            }
        };
        let parts = words(value);
        let lengths = parts
            .iter()
            .map(|part| self.length(part, spec))
            .collect::<Option<Vec<_>>>();
        Some(match lengths {
            Some(lengths) if !lengths.is_empty() && lengths.len() <= 4 => {
                if lengths.len() == 1 {
                    self.set(key, lengths[0].clone());
                } else {
                    let side =
                        |index: usize| Some(lengths[box_index(index, lengths.len(), 4)].clone());
                    let sides = Sides {
                        top: side(0),
                        right: side(1),
                        bottom: side(2),
                        left: side(3),
                    };
                    self.set(key, StyleValue::Sides(Shared::new(sides)));
                }
                Ok(())
            }
            _ => Err(invalid(value)),
        })
    }

    fn box_parts(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        let (group, rest) = name.split_once('-')?;
        let (key, spec) = match group {
            "padding" => (StyleKey::Padding, PADDING),
            "margin" => (StyleKey::Margin, MARGIN),
            _ => return None,
        };
        if SIDES.contains(&rest) {
            return Some(match self.length(value, spec) {
                Some(length) => {
                    self.set_side(key, rest, length);
                    Ok(())
                }
                None => Err(invalid(value)),
            });
        }
        let logical: &[StyleKey] = match (group, rest) {
            ("margin", "inline") => &[StyleKey::MarginInlineStart, StyleKey::MarginInlineEnd],
            ("margin", "block") => &[StyleKey::MarginBlockStart, StyleKey::MarginBlockEnd],
            ("margin", "inline-start") => &[StyleKey::MarginInlineStart],
            ("margin", "inline-end") => &[StyleKey::MarginInlineEnd],
            ("margin", "block-start") => &[StyleKey::MarginBlockStart],
            ("margin", "block-end") => &[StyleKey::MarginBlockEnd],
            ("padding", "inline") => &[StyleKey::PaddingInlineStart, StyleKey::PaddingInlineEnd],
            ("padding", "block") => &[StyleKey::PaddingBlockStart, StyleKey::PaddingBlockEnd],
            ("padding", "inline-start") => &[StyleKey::PaddingInlineStart],
            ("padding", "inline-end") => &[StyleKey::PaddingInlineEnd],
            ("padding", "block-start") => &[StyleKey::PaddingBlockStart],
            ("padding", "block-end") => &[StyleKey::PaddingBlockEnd],
            _ => return None,
        };
        let parts = words(value);
        let lengths = parts
            .iter()
            .map(|part| self.length(part, spec))
            .collect::<Option<Vec<_>>>();
        Some(match lengths {
            Some(lengths) if !lengths.is_empty() && lengths.len() <= logical.len() => {
                for (index, key) in logical.iter().enumerate() {
                    self.set(*key, lengths[index.min(lengths.len() - 1)].clone());
                }
                Ok(())
            }
            _ => Err(invalid(value)),
        })
    }

    /// A border width: px, or `thin` / `medium` / `thick` (1, 3, 5 px, as Chrome).
    fn border_width(&self, part: &str) -> Option<f64> {
        match part.to_ascii_lowercase().as_str() {
            "thin" => Some(1.0),
            "medium" => Some(3.0),
            "thick" => Some(5.0),
            _ => self.px(part, LINE),
        }
    }

    /// One side's border colour; the other sides keep the colour the box had.
    fn side_color(&mut self, side: &str, color: StyleValue) {
        let mut sides = match self.out.get(&StyleKey::BorderColors) {
            Some(StyleValue::Object(fields)) => fields.to_vec(),
            _ => match self.out.get(&StyleKey::BorderColor) {
                Some(previous) => SIDES
                    .iter()
                    .map(|side| Field {
                        name: Text::new(*side),
                        value: previous.clone(),
                    })
                    .collect(),
                None => Vec::new(),
            },
        };
        match sides.iter_mut().find(|field| field.name.as_str() == side) {
            Some(field) => field.value = color.clone(),
            None => sides.push(Field {
                name: Text::new(side),
                value: color.clone(),
            }),
        }
        self.set(StyleKey::BorderColors, StyleValue::Object(List::new(sides)));
        self.out.entry(StyleKey::BorderColor).or_insert(color);
    }

    fn border_style_value(&self, part: &str) -> Option<&'static str> {
        let lower = part.to_ascii_lowercase();
        StyleKey::BorderStyle
            .values()
            .iter()
            .copied()
            .find(|value| *value == lower)
    }

    fn borders(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        Some(match name {
            "border" | "outline" | "border-top" | "border-right" | "border-bottom"
            | "border-left" => {
                let side = name.strip_prefix("border-");
                let outline = name == "outline";
                for part in words(value) {
                    let lower = part.to_ascii_lowercase();
                    if let Some(width) = self.border_width(part) {
                        match (side, outline) {
                            (Some(side), _) => self.set_side(
                                StyleKey::BorderWidth,
                                side,
                                StyleValue::Number(width),
                            ),
                            (None, true) => {
                                self.set(StyleKey::OutlineWidth, StyleValue::Number(width))
                            }
                            (None, false) => {
                                self.set(StyleKey::BorderWidth, StyleValue::Number(width))
                            }
                        }
                    } else if lower == "none" || lower == "hidden" {
                        match (side, outline) {
                            (Some(side), _) => {
                                self.set_side(StyleKey::BorderWidth, side, StyleValue::Number(0.0))
                            }
                            (None, true) => {
                                self.set(StyleKey::OutlineWidth, StyleValue::Number(0.0))
                            }
                            (None, false) => {
                                self.set(StyleKey::BorderWidth, StyleValue::Number(0.0))
                            }
                        }
                    } else if matches!(lower.as_str(), "solid" | "dashed" | "dotted" | "double") {
                        let key = if outline {
                            StyleKey::OutlineStyle
                        } else {
                            StyleKey::BorderStyle
                        };
                        self.set(key, StyleValue::Keyword(key.keyword(&lower).unwrap_or(2)));
                    } else if matches!(
                        lower.as_str(),
                        "groove" | "ridge" | "inset" | "outset" | "auto"
                    ) {
                        // Drawn as Tarve's solid line.
                    } else {
                        let color = match self.color(part) {
                            Ok(color) => color,
                            Err(error) => return Some(Err(error)),
                        };
                        match (side, outline) {
                            (Some(side), _) => self.side_color(side, color),
                            (None, true) => self.set(StyleKey::OutlineColor, color),
                            (None, false) => {
                                self.set(StyleKey::BorderColor, color);
                                self.remove(StyleKey::BorderColors);
                            }
                        }
                    }
                }
                Ok(())
            }
            "border-width" => {
                let parts = words(value);
                let widths = parts
                    .iter()
                    .map(|part| self.border_width(part))
                    .collect::<Option<Vec<_>>>();
                match widths {
                    Some(widths) if !widths.is_empty() && widths.len() <= 4 => {
                        if widths.len() == 1 {
                            self.set(StyleKey::BorderWidth, StyleValue::Number(widths[0]));
                        } else {
                            let side = |index: usize| {
                                Some(StyleValue::Number(
                                    widths[box_index(index, widths.len(), 4)],
                                ))
                            };
                            let sides = Sides {
                                top: side(0),
                                right: side(1),
                                bottom: side(2),
                                left: side(3),
                            };
                            self.set(StyleKey::BorderWidth, StyleValue::Sides(Shared::new(sides)));
                        }
                        Ok(())
                    }
                    _ => Err(invalid(value)),
                }
            }
            "border-top-width"
            | "border-right-width"
            | "border-bottom-width"
            | "border-left-width" => {
                let side = &name["border-".len()..name.len() - "-width".len()];
                match self.border_width(value) {
                    Some(width) => {
                        self.set_side(StyleKey::BorderWidth, side, StyleValue::Number(width));
                        Ok(())
                    }
                    None => Err(invalid(value)),
                }
            }
            "border-style"
            | "border-top-style"
            | "border-right-style"
            | "border-bottom-style"
            | "border-left-style" => {
                let part = name
                    .strip_prefix("border-")
                    .and_then(|rest| rest.strip_suffix("-style"))
                    .filter(|side| SIDES.contains(side));
                let parts = words(value);
                let styles = parts
                    .iter()
                    .map(|part| self.border_style_value(part))
                    .collect::<Option<Vec<_>>>();
                let Some(styles) = styles.filter(|styles| {
                    !styles.is_empty() && styles.len() <= if part.is_some() { 1 } else { 4 }
                }) else {
                    return Some(Err(invalid(value)));
                };
                if part.is_none() && styles.len() == 1 {
                    self.set(
                        StyleKey::BorderStyle,
                        StyleValue::Keyword(StyleKey::BorderStyle.keyword(styles[0]).unwrap_or(2)),
                    );
                    return Some(Ok(()));
                }
                let each: Vec<(&str, &str)> = match part {
                    Some(side) => vec![(side, styles[0])],
                    None => SIDES
                        .iter()
                        .enumerate()
                        .map(|(index, side)| (*side, styles[box_index(index, styles.len(), 4)]))
                        .collect(),
                };
                // Tarve draws one style around the box; a side with none has no width, as in CSS.
                let drawn = each
                    .iter()
                    .find(|(_, style)| !matches!(*style, "none" | "hidden"));
                match drawn {
                    Some((_, style)) => self.set(
                        StyleKey::BorderStyle,
                        StyleValue::Keyword(StyleKey::BorderStyle.keyword(style).unwrap_or(2)),
                    ),
                    None if part.is_none() => {
                        self.set(StyleKey::BorderStyle, StyleValue::Keyword(8))
                    }
                    None => {}
                }
                for (side, style) in &each {
                    if matches!(*style, "none" | "hidden") {
                        self.set_side(StyleKey::BorderWidth, side, StyleValue::Number(0.0));
                    }
                }
                Ok(())
            }
            "border-color" => {
                let parts = words(value);
                let colors = match parts
                    .iter()
                    .map(|part| self.color(part))
                    .collect::<Result<Vec<_>>>()
                {
                    Ok(colors) if !colors.is_empty() && colors.len() <= 4 => colors,
                    Ok(_) => return Some(Err(invalid(value))),
                    Err(error) => return Some(Err(error)),
                };
                self.remove(StyleKey::BorderColors);
                self.set(StyleKey::BorderColor, colors[0].clone());
                if colors.len() > 1 {
                    for (index, side) in SIDES.iter().enumerate() {
                        self.side_color(side, colors[box_index(index, colors.len(), 4)].clone());
                    }
                }
                Ok(())
            }
            "border-top-color"
            | "border-right-color"
            | "border-bottom-color"
            | "border-left-color" => {
                let side = &name["border-".len()..name.len() - "-color".len()];
                match self.color(value) {
                    Ok(color) => {
                        self.side_color(side, color);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            "border-inline"
            | "border-block"
            | "border-inline-start"
            | "border-inline-end"
            | "border-block-start"
            | "border-block-end" => {
                let (widths, colors) = logical_border_keys(name);
                for part in words(value) {
                    let lower = part.to_ascii_lowercase();
                    if matches!(lower.as_str(), "solid" | "dashed" | "dotted" | "double") {
                        self.set(
                            StyleKey::BorderStyle,
                            StyleValue::Keyword(StyleKey::BorderStyle.keyword(&lower).unwrap_or(2)),
                        );
                        continue;
                    }
                    if matches!(
                        lower.as_str(),
                        "groove" | "ridge" | "inset" | "outset" | "auto"
                    ) {
                        continue;
                    }
                    let width = self
                        .border_width(part)
                        .or_else(|| matches!(lower.as_str(), "none" | "hidden").then_some(0.0));
                    match width {
                        Some(width) => widths
                            .iter()
                            .for_each(|key| self.set(*key, StyleValue::Number(width))),
                        None => match self.color(part) {
                            Ok(color) => {
                                colors.iter().for_each(|key| self.set(*key, color.clone()))
                            }
                            Err(error) => return Some(Err(error)),
                        },
                    }
                }
                Ok(())
            }
            "border-inline-width"
            | "border-block-width"
            | "border-inline-start-width"
            | "border-inline-end-width"
            | "border-block-start-width"
            | "border-block-end-width" => {
                let (keys, _) = logical_border_keys(name.strip_suffix("-width").unwrap_or(name));
                let parts = words(value);
                let widths = parts
                    .iter()
                    .map(|part| self.border_width(part))
                    .collect::<Option<Vec<_>>>();
                match widths {
                    Some(widths) if !widths.is_empty() && widths.len() <= keys.len() => {
                        for (index, key) in keys.iter().enumerate() {
                            self.set(
                                *key,
                                StyleValue::Number(widths[index.min(widths.len() - 1)]),
                            );
                        }
                        Ok(())
                    }
                    _ => Err(invalid(value)),
                }
            }
            "border-inline-color"
            | "border-block-color"
            | "border-inline-start-color"
            | "border-inline-end-color"
            | "border-block-start-color"
            | "border-block-end-color" => {
                let (_, keys) = logical_border_keys(name.strip_suffix("-color").unwrap_or(name));
                let parts = words(value);
                match parts
                    .iter()
                    .map(|part| self.color(part))
                    .collect::<Result<Vec<_>>>()
                {
                    Ok(colors) if !colors.is_empty() && colors.len() <= keys.len() => {
                        for (index, key) in keys.iter().enumerate() {
                            self.set(*key, colors[index.min(colors.len() - 1)].clone());
                        }
                        Ok(())
                    }
                    Ok(_) => Err(invalid(value)),
                    Err(error) => Err(error),
                }
            }
            "border-radius" => match self.corner_radii(value) {
                Some(radii) => {
                    if radii.iter().all(|radius| *radius == radii[0]) {
                        self.set(StyleKey::Radius, radii[0].clone());
                    } else {
                        let [a, b, c, d] = radii;
                        let corners = Corners {
                            top_left: Some(a),
                            top_right: Some(b),
                            bottom_right: Some(c),
                            bottom_left: Some(d),
                        };
                        self.set(StyleKey::Radius, StyleValue::Corners(Shared::new(corners)));
                    }
                    Ok(())
                }
                None => Err(invalid(value)),
            },
            "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius"
            | "border-start-start-radius"
            | "border-start-end-radius"
            | "border-end-start-radius"
            | "border-end-end-radius" => {
                let parts = words(value);
                let radii = parts
                    .iter()
                    .map(|part| self.length(part, RADIUS))
                    .collect::<Option<Vec<_>>>();
                let Some(radius) = radii
                    .filter(|radii| (1..=2).contains(&radii.len()))
                    .map(|radii| circular(&radii[0], radii.get(1).unwrap_or(&radii[0])))
                else {
                    return Some(Err(invalid(value)));
                };
                let logical = match name {
                    "border-start-start-radius" => Some(StyleKey::BorderStartStartRadius),
                    "border-start-end-radius" => Some(StyleKey::BorderStartEndRadius),
                    "border-end-start-radius" => Some(StyleKey::BorderEndStartRadius),
                    "border-end-end-radius" => Some(StyleKey::BorderEndEndRadius),
                    _ => None,
                };
                if let Some(key) = logical {
                    self.set(key, radius);
                    return Some(Ok(()));
                }
                let corner = match name {
                    "border-top-left-radius" => 0,
                    "border-top-right-radius" => 1,
                    "border-bottom-right-radius" => 2,
                    _ => 3,
                };
                let mut corners = match self.out.get(&StyleKey::Radius) {
                    Some(StyleValue::Corners(corners)) => corners.get().clone(),
                    Some(value) => Corners {
                        top_left: Some(value.clone()),
                        top_right: Some(value.clone()),
                        bottom_right: Some(value.clone()),
                        bottom_left: Some(value.clone()),
                    },
                    None => Corners::default(),
                };
                let slot = match corner {
                    0 => &mut corners.top_left,
                    1 => &mut corners.top_right,
                    2 => &mut corners.bottom_right,
                    _ => &mut corners.bottom_left,
                };
                *slot = Some(radius);
                self.set(StyleKey::Radius, StyleValue::Corners(Shared::new(corners)));
                Ok(())
            }
            "outline-width" => self
                .border_width(value)
                .map(|width| self.set(StyleKey::OutlineWidth, StyleValue::Number(width)))
                .ok_or_else(|| invalid(value)),
            "outline-offset" => self
                .px(value, SIGNED)
                .map(|offset| self.set(StyleKey::OutlineOffset, StyleValue::Number(offset)))
                .ok_or_else(|| invalid(value)),
            "outline-style" => match value.to_ascii_lowercase().as_str() {
                "auto" => {
                    self.set(StyleKey::OutlineStyle, StyleValue::Keyword(2));
                    Ok(())
                }
                other => self
                    .keyword(StyleKey::OutlineStyle, other)
                    .map(|keyword| self.set(StyleKey::OutlineStyle, keyword)),
            },
            "outline-color" => self
                .color(value)
                .map(|color| self.set(StyleKey::OutlineColor, color)),
            _ => return None,
        })
    }

    /// `border-radius: 4px 8px / 2px`: each corner's radius (the circle inside an elliptical one).
    fn corner_radii(&self, value: &str) -> Option<[StyleValue; 4]> {
        let mut halves = value.split('/');
        let across = halves.next()?;
        let down = halves.next();
        if halves.next().is_some() {
            return None;
        }
        let corners = |text: &str| -> Option<[StyleValue; 4]> {
            let parts = words(text)
                .iter()
                .map(|part| self.length(part, RADIUS))
                .collect::<Option<Vec<_>>>()?;
            if parts.is_empty() || parts.len() > 4 {
                return None;
            }
            Some(std::array::from_fn(|index| {
                parts[box_index(index, parts.len(), 4)].clone()
            }))
        };
        let horizontal = corners(across)?;
        let vertical = match down {
            Some(down) => corners(down)?,
            None => horizontal.clone(),
        };
        Some(std::array::from_fn(|index| {
            circular(&horizontal[index], &vertical[index])
        }))
    }

    fn paints(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        let dark = self.context.dark;
        Some(match name {
            "color" => self
                .color(value)
                .map(|color| self.set(StyleKey::Foreground, color)),
            "background-color" => match self.color(value) {
                Ok(color) => {
                    // Over an earlier `background: red`; one with a gradient keeps its image.
                    if let Some(StyleValue::Gradient(_)) = self.out.get(&StyleKey::Background) {
                        let mut layers = match self.out.get(&StyleKey::BackgroundLayers) {
                            Some(StyleValue::List(items)) => items.to_vec(),
                            _ => Vec::new(),
                        };
                        if let Some(gradient) = self.out.remove(&StyleKey::Background) {
                            layers.push(gradient);
                        }
                        self.set(
                            StyleKey::BackgroundLayers,
                            StyleValue::List(List::new(layers)),
                        );
                    }
                    self.set(StyleKey::Background, color);
                    Ok(())
                }
                Err(error) => Err(error),
            },
            "background" => self.background(value),
            "background-image" => {
                if value.eq_ignore_ascii_case("none") {
                    return Some(Ok(()));
                }
                let layers = commas(value);
                // The renderer draws an image under the children (`host::background_image`).
                if layers.iter().any(|layer| layer.starts_with("url(")) {
                    if let Some(Err(error)) = layers
                        .iter()
                        .find(|layer| paint::is_gradient(layer))
                        .map(|layer| paint::gradient(layer, dark))
                    {
                        return Some(Err(error));
                    }
                    self.set_host(HostKey::BackgroundImage, StyleValue::str(value));
                    return Some(Ok(()));
                }
                let gradient = layers.iter().find(|layer| paint::is_gradient(layer));
                match gradient.map(|layer| paint::gradient(layer, dark)) {
                    Some(Ok(gradient)) => {
                        if !self.out.contains_key(&StyleKey::Background) {
                            self.set(
                                StyleKey::Background,
                                StyleValue::Gradient(Shared::new(gradient)),
                            );
                        }
                        Ok(())
                    }
                    Some(Err(error)) => Err(error),
                    None => Err(invalid(value)),
                }
            }
            "box-shadow" | "text-shadow" => {
                let text = name == "text-shadow";
                let key = if text {
                    StyleKey::TextShadow
                } else {
                    StyleKey::BoxShadow
                };
                match paint::shadows(value, text, &self.units(false)) {
                    Ok(Some(shadows)) => {
                        self.set(key, shadows);
                        Ok(())
                    }
                    Ok(None) => {
                        self.remove(key);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            "filter" => match paint::filter_steps(value, dark) {
                Ok(steps) => {
                    match paint::native_filter(steps) {
                        Some(filter) => self.set(StyleKey::Filter, filter),
                        None => self.remove(StyleKey::Filter),
                    }
                    Ok(())
                }
                Err(error) => Err(error),
            },
            "backdrop-filter" | "-webkit-backdrop-filter" => {
                match paint::backdrop_glass(value, dark) {
                    Ok(Some(glass)) => {
                        self.set(StyleKey::Glass, glass);
                        Ok(())
                    }
                    Ok(None) => {
                        self.remove(StyleKey::Glass);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            "mask-image" | "-webkit-mask-image" => {
                if value.eq_ignore_ascii_case("none") {
                    self.remove(StyleKey::MaskImage);
                    return Some(Ok(()));
                }
                if !paint::is_gradient(value) {
                    return Some(Err("a mask takes a gradient".into()));
                }
                paint::gradient(value, dark).map(|gradient| {
                    self.set(
                        StyleKey::MaskImage,
                        StyleValue::Gradient(Shared::new(gradient)),
                    )
                })
            }
            "caret-color" => {
                if value.eq_ignore_ascii_case("auto") {
                    self.remove(StyleKey::CaretColor);
                    return Some(Ok(()));
                }
                self.color(value)
                    .map(|color| self.set(StyleKey::CaretColor, color))
            }
            "scrollbar-color" => {
                let parts = words(value);
                match parts.first() {
                    Some(thumb) if !thumb.eq_ignore_ascii_case("auto") => self
                        .color(thumb)
                        .map(|color| self.set(StyleKey::ScrollbarColor, color)),
                    Some(_) => Ok(()),
                    None => Err(invalid(value)),
                }
            }
            "scrollbar-width" => self
                .keyword(StyleKey::ScrollbarWidth, value)
                .map(|keyword| self.set(StyleKey::ScrollbarWidth, keyword)),
            "opacity" => {
                let amount = match math::number_token(value, 0) {
                    Some((number, "%", end)) if end == value.len() => Some(number / 100.0),
                    _ => self.number(value),
                };
                amount
                    .map(|amount| {
                        self.set(
                            StyleKey::Opacity,
                            StyleValue::Number(amount.clamp(0.0, 1.0)),
                        )
                    })
                    .ok_or_else(|| invalid(value))
            }
            "clip-path" => {
                if value.eq_ignore_ascii_case("none") {
                    self.remove(StyleKey::ClipPath);
                    return Some(Ok(()));
                }
                if !value.to_ascii_lowercase().starts_with("path(") {
                    return Some(Err("a clip path takes path()".into()));
                }
                self.set(StyleKey::ClipPath, StyleValue::str(value));
                Ok(())
            }
            "stroke-width" => self
                .px(value, LINE)
                .map(|width| self.set(StyleKey::StrokeWidth, StyleValue::Number(width)))
                .ok_or_else(|| invalid(value)),
            "cursor" => {
                // A list's images have no form: its keyword fallback is the cursor.
                let last = commas(value).last().copied().unwrap_or(value).to_owned();
                self.keyword(StyleKey::Cursor, &last)
                    .map(|keyword| self.set(StyleKey::Cursor, keyword))
            }
            "pointer-events" => {
                let lower = value.to_ascii_lowercase();
                let mapped = if lower == "none" { "none" } else { "auto" };
                self.set(
                    StyleKey::PointerEvents,
                    StyleValue::Keyword(StyleKey::PointerEvents.keyword(mapped).unwrap_or(0)),
                );
                Ok(())
            }
            "user-select" | "-webkit-user-select" => self
                .keyword(StyleKey::UserSelect, value)
                .map(|keyword| self.set(StyleKey::UserSelect, keyword)),
            _ => return None,
        })
    }

    fn background(&mut self, value: &str) -> Result<()> {
        let dark = self.context.dark;
        let lower = value.to_ascii_lowercase();
        self.remove_host(HostKey::BackgroundImage);
        if matches!(
            lower.as_str(),
            "none" | "initial" | "unset" | "revert" | "revert-layer"
        ) {
            // The colour alone, so a later `background-color` still applies.
            self.remove(StyleKey::BackgroundLayers);
            self.set(
                StyleKey::Background,
                StyleValue::Color(crate::Rgba::TRANSPARENT),
            );
            return Ok(());
        }
        let layers = commas(value);
        if layers.iter().any(|layer| layer.contains("url(")) {
            return self.background_url(value, &layers);
        }
        let values = layers
            .iter()
            .map(|layer| paint::layer_value(layer, dark))
            .collect::<Result<Vec<_>>>()?;
        let mut values = values;
        let bottom = values.pop().ok_or_else(|| invalid(value))?;
        self.set(StyleKey::Background, bottom);
        if values.is_empty() {
            self.remove(StyleKey::BackgroundLayers);
        } else {
            self.set(
                StyleKey::BackgroundLayers,
                StyleValue::List(List::new(values)),
            );
        }
        Ok(())
    }

    /// `background: url(…) center / cover, #000`: the image layers (and gradients among them), the
    /// size after a `/` and the bottom layer's colour (css.ts `cssStyle`); the renderer draws the
    /// image (`host::background_image`).
    fn background_url(&mut self, value: &str, layers: &[&str]) -> Result<()> {
        let dark = self.context.dark;
        self.remove(StyleKey::Background);
        self.remove(StyleKey::BackgroundLayers);
        let images: Vec<&str> = layers
            .iter()
            .filter_map(|layer| {
                words(layer)
                    .into_iter()
                    .find(|part| part.starts_with("url(") || paint::is_gradient(part))
            })
            .filter(|part| part.starts_with("url(") || paint::gradient(part, dark).is_ok())
            .collect();
        self.set_host(HostKey::BackgroundImage, StyleValue::str(images.join(", ")));
        if let Some(size) = slash_size(value) {
            self.set_host(HostKey::BackgroundSize, StyleValue::str(size));
        }
        let colour = layers.last().and_then(|layer| {
            words(layer)
                .into_iter()
                .find_map(|part| self.color(part).ok())
        });
        if let Some(colour) = colour {
            self.set(StyleKey::Background, colour);
        }
        Ok(())
    }

    fn motion(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        Some(match name {
            "transform" | "translate" | "rotate" | "scale" | "transform-origin" => {
                // The individual properties take math where a value goes (`rotate: calc(asin(1) * 1rad)`).
                let computed = if name == "transform" {
                    value.trim().to_owned()
                } else {
                    resolve_math_text(value.trim(), &self.context)
                };
                let value = computed.as_str();
                let mut parts = self.transform.clone();
                let text = Some(value.to_owned());
                let valid = match name {
                    "transform" => transform::valid_transform(value, &self.context),
                    "translate" => transform::translate_of(value, &self.context).is_some(),
                    "rotate" => transform::rotate_of(value).is_some(),
                    "scale" => transform::scale_of(value).is_some(),
                    _ => transform::origin_of(value, &self.context).is_some(),
                };
                if !valid {
                    return Some(Err(invalid(value)));
                }
                match name {
                    "transform" => parts.transform = text,
                    "translate" => parts.translate = text,
                    "rotate" => parts.rotate = text,
                    "scale" => parts.scale = text,
                    _ => parts.origin = text,
                }
                // A transform-origin alone moves nothing until something turns about it.
                if name == "transform-origin"
                    && parts.transform.is_none()
                    && parts.translate.is_none()
                    && parts.rotate.is_none()
                    && parts.scale.is_none()
                {
                    self.transform = parts;
                    return Some(Ok(()));
                }
                match transform::compose(&parts, &self.context) {
                    Some(Composed::Object(object)) => {
                        self.remove(StyleKey::TransformMatrix);
                        self.set(
                            StyleKey::Transform,
                            StyleValue::Transform(Shared::new(object)),
                        );
                    }
                    Some(Composed::Matrix(matrix)) => {
                        self.remove(StyleKey::Transform);
                        self.set(StyleKey::TransformMatrix, transform::matrix_value(matrix));
                    }
                    // 3D turns and the like: Tarve draws none of them, as before.
                    None => return Some(Ok(())),
                }
                self.transform = parts;
                Ok(())
            }
            "transition" => {
                let lists = transition_shorthand(value);
                self.set_transition(lists);
                Ok(())
            }
            "transition-property"
            | "transition-duration"
            | "transition-delay"
            | "transition-timing-function" => {
                let mut lists = self.transitions.clone().unwrap_or_default();
                let items: Vec<String> = commas(value).into_iter().map(str::to_owned).collect();
                match name {
                    "transition-property" => lists.property = items,
                    "transition-duration" => lists.duration = items,
                    "transition-delay" => lists.delay = items,
                    _ => lists.timing = items,
                }
                self.set_transition(lists);
                Ok(())
            }
            _ => return None,
        })
    }

    fn set_transition(&mut self, lists: Transitions) {
        match transition_of(&lists) {
            Some(transition) => self.set(StyleKey::Transition, transition),
            None => self.remove(StyleKey::Transition),
        }
        self.transitions = Some(lists);
    }

    fn text(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        let lower = value.to_ascii_lowercase();
        Some(match name {
            "font-weight" => {
                let weight = match lower.as_str() {
                    "normal" => Some(400.0),
                    "bold" | "bolder" => Some(700.0),
                    "lighter" => Some(100.0),
                    _ => self
                        .number(value)
                        .filter(|weight| (1.0..=1000.0).contains(weight)),
                };
                weight
                    .map(|weight| self.set(StyleKey::FontWeight, StyleValue::Number(weight)))
                    .ok_or_else(|| invalid(value))
            }
            "font-family" => {
                self.set(StyleKey::FontFamily, StyleValue::str(value));
                Ok(())
            }
            "font-style" => {
                let first = words(&lower).first().copied().unwrap_or("").to_owned();
                self.keyword(StyleKey::FontStyle, &first)
                    .map(|keyword| self.set(StyleKey::FontStyle, keyword))
            }
            "font" => self.font(value),
            "line-height" => self.line_height(value),
            "letter-spacing" | "word-spacing" => {
                let key = if name == "letter-spacing" {
                    StyleKey::LetterSpacing
                } else {
                    StyleKey::WordSpacing
                };
                if lower == "normal" {
                    self.remove(key);
                    return Some(Ok(()));
                }
                self.px(value, SIGNED)
                    .map(|px| self.set(key, StyleValue::Number(px)))
                    .ok_or_else(|| invalid(value))
            }
            "text-align" => self
                .keyword(StyleKey::TextAlign, value)
                .map(|keyword| self.set(StyleKey::TextAlign, keyword)),
            "text-transform" => self
                .keyword(StyleKey::TextTransform, value)
                .map(|keyword| self.set(StyleKey::TextTransform, keyword)),
            "text-indent" => self
                .length(value, INDENT)
                .map(|length| self.set(StyleKey::TextIndent, length))
                .ok_or_else(|| invalid(value)),
            "text-overflow" => self
                .keyword(StyleKey::TextOverflow, value)
                .map(|keyword| self.set(StyleKey::TextOverflow, keyword)),
            "white-space" => self
                .keyword(StyleKey::WhiteSpace, value)
                .map(|keyword| self.set(StyleKey::WhiteSpace, keyword)),
            "word-break" => self
                .keyword(StyleKey::WordBreak, value)
                .map(|keyword| self.set(StyleKey::WordBreak, keyword)),
            "overflow-wrap" | "word-wrap" => self
                .keyword(StyleKey::OverflowWrap, value)
                .map(|keyword| self.set(StyleKey::OverflowWrap, keyword)),
            "tab-size" => self
                .number(value)
                .filter(|size| *size >= 0.0)
                .map(|size| self.set(StyleKey::TabSize, StyleValue::Number(size)))
                .ok_or_else(|| invalid(value)),
            "font-variant-numeric" => {
                self.set(StyleKey::FontVariantNumeric, StyleValue::str(value));
                Ok(())
            }
            "font-feature-settings" => {
                self.set(StyleKey::FontFeatureSettings, StyleValue::str(value));
                Ok(())
            }
            "line-clamp" | "-webkit-line-clamp" => {
                if lower == "none" {
                    self.remove(StyleKey::LineClamp);
                    return Some(Ok(()));
                }
                self.number(value)
                    .filter(|lines| *lines > 0.0)
                    .map(|lines| self.set(StyleKey::LineClamp, StyleValue::Number(lines)))
                    .ok_or_else(|| invalid(value))
            }
            "direction" => self
                .keyword(StyleKey::TextDirection, value)
                .map(|keyword| self.set(StyleKey::TextDirection, keyword)),
            "text-decoration" => {
                for key in [
                    StyleKey::TextDecorationStyle,
                    StyleKey::TextDecorationColor,
                    StyleKey::TextDecorationThickness,
                ] {
                    self.remove(key);
                }
                let mut lines = Vec::new();
                for part in words(value) {
                    let part_lower = part.to_ascii_lowercase();
                    if matches!(
                        part_lower.as_str(),
                        "none" | "underline" | "overline" | "line-through"
                    ) {
                        lines.push(part_lower);
                    } else if let Some(style) = StyleKey::TextDecorationStyle.keyword(&part_lower) {
                        self.set(StyleKey::TextDecorationStyle, StyleValue::Keyword(style));
                    } else if let Some(thickness) = self.px(part, LINE) {
                        self.set(
                            StyleKey::TextDecorationThickness,
                            StyleValue::Number(thickness),
                        );
                    } else if part_lower == "auto" || part_lower == "from-font" {
                        // The default thickness.
                    } else {
                        match self.color(part) {
                            Ok(color) => self.set(StyleKey::TextDecorationColor, color),
                            Err(error) => return Some(Err(error)),
                        }
                    }
                }
                self.decoration_lines(lines);
                Ok(())
            }
            "text-decoration-line" => {
                let lines: Vec<String> = words(&lower).into_iter().map(str::to_owned).collect();
                if lines.is_empty()
                    || !lines.iter().all(|line| {
                        matches!(
                            line.as_str(),
                            "none" | "underline" | "overline" | "line-through"
                        )
                    })
                {
                    return Some(Err(invalid(value)));
                }
                self.decoration_lines(lines);
                Ok(())
            }
            "text-decoration-style" => self
                .keyword(StyleKey::TextDecorationStyle, value)
                .map(|keyword| self.set(StyleKey::TextDecorationStyle, keyword)),
            "text-decoration-color" => self
                .color(value)
                .map(|color| self.set(StyleKey::TextDecorationColor, color)),
            "text-decoration-thickness" | "text-underline-offset" => {
                let key = if name == "text-decoration-thickness" {
                    StyleKey::TextDecorationThickness
                } else {
                    StyleKey::TextUnderlineOffset
                };
                if lower == "auto" || lower == "from-font" {
                    self.set(key, StyleValue::Auto);
                    return Some(Ok(()));
                }
                let units = Units {
                    context: &self.context,
                    keep_viewport: false,
                    percent_of: Some(self.context.font_size),
                };
                let px = match math::number_token(value, 0) {
                    Some((number, unit, end))
                        if end == value.len() && (!unit.is_empty() || number == 0.0) =>
                    {
                        math::quantity(number, unit, &units)
                    }
                    _ if math::is_math(value) => math::math(value, &units),
                    _ => None,
                };
                match px {
                    Some(Quantity::Length(expr)) if expr.as_px().is_some() => {
                        self.set(
                            key,
                            StyleValue::Number(expr.rounded().as_px().unwrap_or(0.0)),
                        );
                        Ok(())
                    }
                    Some(Quantity::Number(0.0)) => {
                        self.set(key, StyleValue::Number(0.0));
                        Ok(())
                    }
                    _ => Err(invalid(value)),
                }
            }
            _ => return None,
        })
    }

    fn decoration_lines(&mut self, lines: Vec<String>) {
        let lines: Vec<String> = lines.into_iter().filter(|line| line != "none").collect();
        let text = if lines.is_empty() {
            "none".to_owned()
        } else {
            lines.join(" ")
        };
        let value = StyleKey::TextDecoration
            .keyword(&text)
            .map_or_else(|| StyleValue::str(text), StyleValue::Keyword);
        self.set(StyleKey::TextDecoration, value);
    }

    fn line_height(&mut self, value: &str) -> Result<()> {
        if value.eq_ignore_ascii_case("normal") {
            self.remove(StyleKey::LineHeight);
            return Ok(());
        }
        let units = Units {
            context: &self.context,
            keep_viewport: false,
            percent_of: Some(self.context.font_size),
        };
        let quantity = match math::number_token(value, 0) {
            Some((number, "", end)) if end == value.len() => Quantity::Number(number),
            Some((number, unit, end)) if end == value.len() => {
                math::quantity(number, unit, &units).ok_or_else(|| invalid(value))?
            }
            _ if math::is_math(value) => math::math(value, &units).ok_or_else(|| invalid(value))?,
            _ => return Err(invalid(value)),
        };
        let line = match quantity {
            Quantity::Number(number) if number >= 0.0 => {
                self.set(
                    StyleKey::LineHeight,
                    StyleValue::Number(math::finite(number)),
                );
                number * self.context.font_size
            }
            Quantity::Length(expr) => {
                let px = expr
                    .rounded()
                    .as_px()
                    .filter(|px| *px >= 0.0)
                    .ok_or_else(|| invalid(value))?;
                self.set(StyleKey::LineHeight, StyleValue::Length(px, Unit::Px));
                px
            }
            _ => return Err(invalid(value)),
        };
        self.context.line_height = Some(line);
        Ok(())
    }

    /// `font: [style] [weight] size[/line-height] family`.
    fn font(&mut self, value: &str) -> Result<()> {
        let parts = words(value);
        let mut index = 0;
        let mut style = None;
        let mut weight = None;
        while index < parts.len() {
            let lower = parts[index].to_ascii_lowercase();
            if style.is_none() && matches!(lower.as_str(), "italic" | "oblique") {
                style = Some(lower);
            } else if weight.is_none()
                && (matches!(lower.as_str(), "bold" | "bolder" | "lighter")
                    || (lower.len() == 3 && lower.parse::<u16>().is_ok()))
            {
                weight = Some(lower);
            } else if lower != "normal" {
                break;
            }
            index += 1;
        }
        let rest = parts
            .get(index..)
            .filter(|rest| rest.len() >= 2)
            .ok_or_else(|| invalid(value))?;
        let (size_text, line_text) = match rest[0].split_once('/') {
            Some((size, line)) => (size, Some(line)),
            None => (rest[0], None),
        };
        let size = self.font_size(size_text).ok_or_else(|| invalid(value))?;
        self.set(
            StyleKey::FontStyle,
            StyleValue::Keyword(
                StyleKey::FontStyle
                    .keyword(style.as_deref().unwrap_or("normal"))
                    .unwrap_or(0),
            ),
        );
        let weight = match weight.as_deref() {
            Some("bold" | "bolder") => 700.0,
            Some("lighter") => 100.0,
            Some(number) => number.parse().unwrap_or(400.0),
            None => 400.0,
        };
        self.set(StyleKey::FontWeight, StyleValue::Number(weight));
        self.set(StyleKey::FontSize, StyleValue::Number(size));
        self.context.font_size = size;
        self.remove(StyleKey::LineHeight);
        if let Some(line) = line_text {
            self.line_height(line)?;
        }
        self.set(StyleKey::FontFamily, StyleValue::str(rest[1..].join(" ")));
        Ok(())
    }

    fn grid(&mut self, name: &str, value: &str) -> Option<Result<()>> {
        Some(match name {
            "grid-template-columns"
            | "grid-template-rows"
            | "grid-auto-rows"
            | "grid-auto-columns" => {
                let key = match name {
                    "grid-template-columns" => StyleKey::Columns,
                    "grid-template-rows" => StyleKey::Rows,
                    "grid-auto-rows" => StyleKey::AutoRows,
                    _ => StyleKey::AutoColumns,
                };
                self.set(
                    key,
                    StyleValue::str(resolve_math_text(value, &self.context)),
                );
                Ok(())
            }
            "grid-auto-flow" => {
                let parts = words(&value.to_ascii_lowercase())
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let axis = parts
                    .iter()
                    .find(|part| *part == "row" || *part == "column");
                let dense = parts.iter().any(|part| part == "dense");
                if parts.is_empty()
                    || parts.len() > 2
                    || parts.len() != usize::from(axis.is_some()) + usize::from(dense)
                {
                    return Some(Err(invalid(value)));
                }
                let text = match (axis, dense) {
                    (Some(axis), true) => format!("{axis} dense"),
                    (Some(axis), false) => axis.clone(),
                    (None, _) => "dense".into(),
                };
                self.keyword(StyleKey::AutoFlow, &text)
                    .map(|keyword| self.set(StyleKey::AutoFlow, keyword))
            }
            "grid-column" | "grid-row" => {
                let key = if name == "grid-column" {
                    StyleKey::GridColumn
                } else {
                    StyleKey::GridRow
                };
                let lines: Vec<&str> = value.split('/').map(str::trim).collect();
                if lines.len() > 2 || !lines.iter().all(|line| grid_line(line)) {
                    return Some(Err("named grid lines have no Tarve form".into()));
                }
                self.set(
                    key,
                    StyleValue::str(placement(lines[0], lines.get(1).copied().unwrap_or("auto"))),
                );
                Ok(())
            }
            "grid-column-start" | "grid-column-end" | "grid-row-start" | "grid-row-end" => {
                if !grid_line(value) {
                    return Some(Err("named grid lines have no Tarve form".into()));
                }
                let key = if name.starts_with("grid-column") {
                    StyleKey::GridColumn
                } else {
                    StyleKey::GridRow
                };
                let current = match self.out.get(&key) {
                    Some(StyleValue::Str(text)) => text.as_str().to_owned(),
                    Some(StyleValue::Number(number)) => crate::js_number(*number),
                    _ => String::new(),
                };
                let mut lines = current
                    .split('/')
                    .map(|line| line.trim().to_owned())
                    .filter(|line| !line.is_empty());
                let start = lines.next().unwrap_or_else(|| "auto".into());
                let end = lines.next().unwrap_or_else(|| "auto".into());
                let text = if name.ends_with("start") {
                    placement(value, &end)
                } else {
                    placement(&start, value)
                };
                self.set(key, StyleValue::str(text));
                Ok(())
            }
            "grid-area" => {
                let lines: Vec<&str> = value.split('/').map(str::trim).collect();
                if lines.len() > 4 || !lines.iter().all(|line| grid_line(line)) {
                    return Some(Err("named grid areas have no Tarve form".into()));
                }
                let line = |index: usize| lines.get(index).copied().unwrap_or("auto");
                self.set(
                    StyleKey::GridRow,
                    StyleValue::str(placement(line(0), line(2))),
                );
                self.set(
                    StyleKey::GridColumn,
                    StyleValue::str(placement(line(1), line(3))),
                );
                Ok(())
            }
            _ => return None,
        })
    }
}

/// The index of the value of side `index` of `count` written for `total` sides (CSS's 1–4 value
/// box rule: top, right = top, bottom = top, left = right).
fn box_index(index: usize, count: usize, total: usize) -> usize {
    if total < 4 {
        return index.min(count - 1);
    }
    match (index, count) {
        (_, 1) => 0,
        (0, _) => 0,
        (1, _) => 1,
        (2, 2) => 0,
        (2, _) => 2,
        (3, 4) => 3,
        (3, _) => 1,
        _ => 0,
    }
}

fn side_slot<'a>(sides: &'a mut Sides, side: &str) -> &'a mut Option<StyleValue> {
    match side {
        "top" => &mut sides.top,
        "right" => &mut sides.right,
        "bottom" => &mut sides.bottom,
        _ => &mut sides.left,
    }
}

fn logical_border_keys(name: &str) -> (Vec<StyleKey>, Vec<StyleKey>) {
    use StyleKey::*;
    match name {
        "border-inline" => (
            vec![BorderInlineStartWidth, BorderInlineEndWidth],
            vec![BorderInlineStartColor, BorderInlineEndColor],
        ),
        "border-block" => (
            vec![BorderBlockStartWidth, BorderBlockEndWidth],
            vec![BorderBlockStartColor, BorderBlockEndColor],
        ),
        "border-inline-start" => (vec![BorderInlineStartWidth], vec![BorderInlineStartColor]),
        "border-inline-end" => (vec![BorderInlineEndWidth], vec![BorderInlineEndColor]),
        "border-block-start" => (vec![BorderBlockStartWidth], vec![BorderBlockStartColor]),
        _ => (vec![BorderBlockEndWidth], vec![BorderBlockEndColor]),
    }
}

/// Tarve rounds a corner as a circle: an elliptical one takes the smaller radius. Radii in two
/// units keep the horizontal one.
fn circular(across: &StyleValue, down: &StyleValue) -> StyleValue {
    match (across, down) {
        (StyleValue::Number(a), StyleValue::Number(b)) => StyleValue::Number(a.min(*b)),
        (StyleValue::Length(a, Unit::Percent), StyleValue::Length(b, Unit::Percent)) => {
            StyleValue::Length(a.min(*b), Unit::Percent)
        }
        _ => across.clone(),
    }
}

fn expr_has_percent(expr: &Expr) -> bool {
    match expr {
        Expr::Sum(sum) => sum.percent != 0.0,
        Expr::Min(items) | Expr::Max(items) => items.iter().any(expr_has_percent),
        Expr::Clamp(items) => items.iter().any(expr_has_percent),
    }
}

/// A grid line Tarve places by: a number, a span or `auto`.
fn grid_line(text: &str) -> bool {
    let text = text.trim();
    text == "auto"
        || text.parse::<i32>().is_ok()
        || text
            .strip_prefix("span ")
            .is_some_and(|count| count.trim().parse::<u32>().is_ok())
}

fn placement(start: &str, end: &str) -> String {
    if end == "auto" {
        start.to_owned()
    } else {
        format!("{start} / {end}")
    }
}

/// CSS property names as the style keys a transition animates.
fn transition_key(property: &str) -> Option<&'static str> {
    Some(match property {
        "all" => "all",
        "background-color" | "background" => "background",
        "color" | "fill" | "stroke" => "foreground",
        "border-color" => "borderColor",
        "border-radius" => "radius",
        "box-shadow" => "boxShadow",
        "text-shadow" => "textShadow",
        "translate" | "rotate" | "scale" | "transform" => "transform",
        "width" => "width",
        "height" => "height",
        "top" => "top",
        "right" => "right",
        "bottom" => "bottom",
        "left" => "left",
        "opacity" => "opacity",
        "visibility" => "visibility",
        "layout" => "layout",
        _ => return None,
    })
}

fn easing(timing: &str) -> Option<&str> {
    Some(match timing {
        "ease" => return None,
        "linear" => "linear",
        "ease-in" => "easeIn",
        "ease-out" => "easeOut",
        "ease-in-out" => "easeInOut",
        "step-start" => "steps(1, jump-start)",
        "step-end" => "steps(1, jump-end)",
        other if other.starts_with("linear(") => return None,
        other => other,
    })
}

fn seconds(text: &str) -> Option<f64> {
    let (number, unit, end) = math::number_token(text, 0)?;
    if end != text.len() {
        return None;
    }
    match unit {
        "s" => Some(number * 1000.0),
        "ms" => Some(number),
        _ => None,
    }
}

/// The `transition` shorthand as its longhands' lists.
fn transition_shorthand(value: &str) -> Transitions {
    let mut lists = Transitions {
        property: Vec::new(),
        duration: Vec::new(),
        delay: Vec::new(),
        timing: Vec::new(),
    };
    for layer in commas(value) {
        let mut property = "all".to_owned();
        let mut timing = "ease".to_owned();
        let mut times = Vec::new();
        for part in words(layer) {
            if seconds(part).is_some() {
                times.push(part.to_owned());
            } else if matches!(
                part,
                "ease"
                    | "linear"
                    | "ease-in"
                    | "ease-out"
                    | "ease-in-out"
                    | "step-start"
                    | "step-end"
            ) || ["cubic-bezier(", "steps(", "linear("]
                .iter()
                .any(|prefix| part.starts_with(prefix))
            {
                timing = part.to_owned();
            } else if part != "normal" && part != "allow-discrete" {
                property = part.to_owned();
            }
        }
        lists.property.push(property);
        lists
            .duration
            .push(times.first().cloned().unwrap_or_else(|| "0s".into()));
        lists
            .delay
            .push(times.get(1).cloned().unwrap_or_else(|| "0s".into()));
        lists.timing.push(timing);
    }
    lists
}

/// Tarve's per-property transitions of the lists, each shorter list repeating as CSS cycles it.
fn transition_of(lists: &Transitions) -> Option<StyleValue> {
    let mut out: Vec<Field> = Vec::new();
    for (index, property) in lists.property.iter().enumerate() {
        let at = |list: &Vec<String>| {
            list.get(index % list.len().max(1))
                .cloned()
                .unwrap_or_default()
        };
        let duration = seconds(&at(&lists.duration)).unwrap_or(0.0);
        let delay = seconds(&at(&lists.delay)).unwrap_or(0.0);
        let timing = at(&lists.timing);
        // No duration after a delay still waits the delay out (`visibility 0s 0.3s`).
        if property == "none" || duration < 0.0 || (duration == 0.0 && delay <= 0.0) {
            continue;
        }
        // Properties Tarve does not animate just change.
        let Some(key) = transition_key(property) else {
            continue;
        };
        let mut config = vec![Field {
            name: Text::new("duration"),
            value: StyleValue::Number(duration),
        }];
        if delay != 0.0 {
            config.push(Field {
                name: Text::new("delay"),
                value: StyleValue::Number(delay),
            });
        }
        if let Some(easing) = easing(&timing) {
            config.push(Field {
                name: Text::new("easing"),
                value: StyleValue::str(easing),
            });
        }
        let config = StyleValue::Object(List::new(config));
        match out.iter_mut().find(|field| field.name.as_str() == key) {
            Some(field) => field.value = config,
            None => out.push(Field {
                name: Text::new(key),
                value: config,
            }),
        }
    }
    (!out.is_empty()).then(|| StyleValue::Object(List::new(out)))
}

/// `kebab-case` → `camelCase`.
pub(crate) fn camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for char in name.chars() {
        if char == '-' {
            upper = !out.is_empty();
        } else if upper {
            out.push(char.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(char);
        }
    }
    out
}

/// The first `name` call in `text` (case-insensitive), not part of a longer name.
fn find_call(text: &str, name: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    lower.match_indices(name).map(|(at, _)| at).find(|at| {
        *at == 0
            || !lower.as_bytes()[at - 1].is_ascii_alphanumeric() && lower.as_bytes()[at - 1] != b'-'
    })
}

/// The `)` matching the `(` at `open`.
fn matching(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (offset, byte) in text[open..].bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// `var(name[, fallback])` from its arguments' start: the name, the fallback and the end.
fn call_args(text: &str, from: usize) -> Option<(&str, Option<&str>, usize)> {
    let close = matching(text, from - 1)?;
    let inner = &text[from..close];
    let mut depth = 0;
    for (offset, byte) in inner.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => {
                return Some((&inner[..offset], Some(&inner[offset + 1..]), close + 1));
            }
            _ => {}
        }
    }
    Some((inner, None, close + 1))
}

/// The math in a text value computed: each call that computes becomes its value, a length that
/// only the box resolves its `calc()` text (as Chrome serializes a computed value).
pub(crate) fn resolve_math_text(value: &str, context: &CssContext) -> String {
    let units = Units {
        context,
        keep_viewport: true,
        percent_of: None,
    };
    let mut out = String::new();
    let mut last = 0;
    let mut at = 0;
    let lower = value.to_ascii_lowercase();
    while at < value.len() {
        let boundary = at == 0
            || !lower.as_bytes()[at - 1].is_ascii_alphanumeric()
                && lower.as_bytes()[at - 1] != b'-';
        if boundary
            && math::is_math(&value[at..])
            && value[at..].find('(').is_some_and(|open| {
                value[at..at + open]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric())
            })
            && let Some((quantity, end)) = math::parse_math(value, at, &units, false)
        {
            let text = match quantity {
                Quantity::Length(expr) => math::expr_text(&expr.rounded()),
                Quantity::Number(number) => {
                    crate::js_number(math::round_to(math::finite(number), 1e6))
                }
                Quantity::Angle(degrees) => {
                    format!("{}deg", crate::js_number(math::round_to(degrees, 1e6)))
                }
                Quantity::Time(ms) => format!("{}ms", crate::js_number(math::round_to(ms, 1e6))),
            };
            out.push_str(&value[last..at]);
            out.push_str(&text);
            last = end;
            at = end;
            continue;
        }
        at += value[at..].chars().next().map_or(1, char::len_utf8);
    }
    out.push_str(&value[last..]);
    out
}
