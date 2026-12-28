//! Tailwind class strings to styles (packages/core/src/tailwind.ts and reconciler/variants.ts):
//! at compile time for literals (an unknown class is an error naming the nearest known one) and
//! at run time for dynamic strings (unknown classes ignored, results cached).
//!
//! State variants (`hover:`, `focus-visible:`, `group-hover:`) nest as native state styles;
//! wrapper variants (`dark:`, `md:`, `first:`, `rtl:`) nest under their folded keys, which
//! [`fold_variants`] applies for a window, a theme and a node's place.
use crate::{
    Corners, Field, Gradient, GradientKind, GradientStop, HostKey, List, Rgba, Shared, Sides,
    Style, StyleKey, StyleValue, Text, Token, Transform, Unit, theme::ThemeColor,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::{Mutex, RwLock};

mod logical;
mod tables;
mod variants;

use logical::{LogicalCascade, physical_writes};
use tables::*;
pub use variants::{Environment, Folded, Position, VariantContext, fold_variants, sides_over};

/// An unknown or invalid class: where (byte offset and length in the class string) and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassError {
    pub offset: usize,
    pub len: usize,
    pub message: String,
}

impl fmt::Display for ClassError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (at {}..{})",
            self.message,
            self.offset,
            self.offset + self.len
        )
    }
}

impl std::error::Error for ClassError {}

/// A class string (`"flex gap-2 hover:bg-primary md:p-4"`) as a style. An unknown class or
/// variant, or a value a utility does not take, is an error naming the nearest known class.
pub fn parse_classes(classes: &str) -> Result<Style, ClassError> {
    strict(classes).map_err(|unknown| unknown.error())
}

/// `parse_classes` without its error: `None` for a string with an unknown class, the nearest
/// known class never looked for.
pub fn parse_known(classes: &str) -> Option<Style> {
    strict(classes).ok()
}

/// Whether every class of a string is known (`parse_classes` gives a style), without building the
/// style or an error.
pub fn known(classes: &str) -> bool {
    let mut compiler = Compiler::new();
    tokens(classes).all(|(offset, token)| compiler.class(offset, token).is_ok())
}

/// Compiled run-time class strings, as tailwind.ts caches them.
static CACHE: Mutex<Option<HashMap<Box<str>, Style>>> = Mutex::new(None);

/// The run-time form: unknown classes are ignored (as Tailwind ignores them), and equal strings
/// share one cached style.
pub fn classes(classes: &str) -> Style {
    let Ok(mut cache) = CACHE.lock() else {
        return lenient(classes);
    };
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(style) = cache.get(classes) {
        return style.clone();
    }
    if cache.len() > 4096 {
        cache.clear();
    }
    let style = lenient(classes);
    cache.insert(classes.into(), style.clone());
    style
}

/// Colours an app adds to the palette (Tailwind v4's `@theme { --color-<name>: … }`).
static THEME_COLORS: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

/// Adds an app's own colours to every colour utility (`extendTailwind`): `bg-lead`,
/// `text-lead/50`, `ring-lead`. Values are CSS colours; later calls add to or replace names.
pub fn extend_tailwind<'a>(
    colors: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(), String> {
    let mut known = THEME_COLORS
        .write()
        .map_err(|_| "the colour table is poisoned".to_owned())?;
    for (name, value) in colors {
        let valid_name = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid_name || value.trim().is_empty() {
            return Err(format!("extend_tailwind: invalid colour {name}"));
        }
        known.retain(|(existing, _)| existing != name);
        known.push((name.to_owned(), value.trim().to_owned()));
    }
    drop(known);
    // The cached styles hold the old colours.
    if let Ok(mut cache) = CACHE.lock() {
        *cache = None;
    }
    Ok(())
}

/// `classes` under an explicit `style` (`styleWithClassName`): the style's keys win, in the
/// base and in each variant, as inline declarations win over `:hover` and `@media` rules.
pub fn classes_with_style(classes_text: &str, style: &Style) -> Style {
    compiled_with_style(&classes(classes_text), style)
}

/// An already compiled class style (`classes`, `parse_classes`) under an explicit `style`, with
/// `classes_with_style`'s rule: the style's keys win, in the base and in each variant, and a
/// variant keeps the keys the style leaves to it (with `display`, `shrink` and `boxSizing`, which a
/// renderer fills in beside the author's).
pub fn compiled_with_style(compiled: &Style, style: &Style) -> Style {
    if compiled.is_empty() {
        return style.clone();
    }
    if style.is_empty() {
        return compiled.clone();
    }
    let mut merged = compiled.overlay(style);
    for key in compiled.keys().iter() {
        if !is_variant_key(key) {
            continue;
        }
        let Some(StyleValue::Style(variant)) = compiled.get(key) else {
            continue;
        };
        let kept = variant_under(variant, style);
        match (style.get(key), kept) {
            (Some(StyleValue::Style(own)), kept) => {
                merged.set(
                    key,
                    StyleValue::Style(kept.unwrap_or_default().overlay(own)),
                );
            }
            (Some(_), _) => {}
            (None, Some(kept)) => merged.set(key, StyleValue::Style(kept)),
            (None, None) => {
                merged.remove(key);
            }
        }
    }
    merged
}

/// Keys a renderer may fill in beside the author's: a class's variant still sets them.
const FILLED: [StyleKey; 3] = [StyleKey::Display, StyleKey::Shrink, StyleKey::BoxSizing];

fn variant_under(variant: &Style, style: &Style) -> Option<Style> {
    let mut out: Vec<(StyleKey, StyleValue)> = Vec::new();
    for (key, value) in variant.iter() {
        if let StyleValue::Style(inner) = value
            && is_variant_key(key)
        {
            if let Some(kept) = variant_under(inner, style) {
                out.push((key, StyleValue::Style(kept)));
            }
        } else if !style.contains(key) || FILLED.contains(&key) {
            out.push((key, value.clone()));
        }
    }
    let host: Vec<_> = variant
        .host_iter()
        .filter(|(key, _)| !style.contains_host(*key))
        .map(|(key, value)| (key, value.clone()))
        .collect();
    (!out.is_empty() || !host.is_empty())
        .then(|| Style::from_entries_typed(out).with_host_entries(host))
}

fn is_variant_key(key: StyleKey) -> bool {
    STATE_VARIANTS.iter().any(|(_, state)| *state == key)
        || WRAPPER_VARIANTS.iter().any(|(_, wrapper)| *wrapper == key)
}

pub(crate) const STATE_VARIANTS: [(&str, StyleKey); 9] = [
    ("hover", StyleKey::Hover),
    ("focus", StyleKey::Focus),
    ("focus-visible", StyleKey::FocusVisible),
    ("active", StyleKey::Active),
    ("disabled", StyleKey::Disabled),
    ("group-hover", StyleKey::GroupHover),
    ("group-active", StyleKey::GroupActive),
    ("focus-within", StyleKey::FocusWithin),
    ("inactive", StyleKey::Inactive),
];

/// Variants the reconciler folds (theme, place among siblings, window size, system).
pub(crate) const WRAPPER_VARIANTS: [(&str, StyleKey); 21] = [
    ("dark", StyleKey::Dark),
    ("rtl", StyleKey::Rtl),
    ("ltr", StyleKey::Ltr),
    ("first", StyleKey::First),
    ("last", StyleKey::Last),
    ("odd", StyleKey::Odd),
    ("even", StyleKey::Even),
    ("sm", StyleKey::Sm),
    ("md", StyleKey::Md),
    ("lg", StyleKey::Lg),
    ("xl", StyleKey::Xl),
    ("2xl", StyleKey::Xl2),
    ("portrait", StyleKey::Portrait),
    ("landscape", StyleKey::Landscape),
    ("pointer-coarse", StyleKey::PointerCoarse),
    ("pointer-fine", StyleKey::PointerFine),
    ("motion-reduce", StyleKey::MotionReduce),
    ("motion-safe", StyleKey::MotionSafe),
    ("contrast-more", StyleKey::ContrastMore),
    ("forced-colors", StyleKey::ForcedColors),
    ("not-forced-colors", StyleKey::NotForcedColors),
];

/// A style being built from classes (tailwind.ts's `Out`): values, nested variant styles, and
/// what collects until the list ends (a gradient's stops, a transition, a shadow colour, the
/// filter functions classes set).
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    /// `Null` is a key a class unset (`self-auto`).
    pub values: BTreeMap<StyleKey, StyleValue>,
    pub nested: BTreeMap<StyleKey, Draft>,
    /// Host keys (`objectFit`, `overflowX`): the runtime resolves them (`crate::host`).
    pub host: BTreeMap<HostKey, StyleValue>,
    gradient: Option<PendingGradient>,
    transition: Option<PendingTransition>,
    shadow: Option<PendingShadow>,
    filter_set: Option<BTreeSet<&'static str>>,
    backdrop_set: Option<BTreeSet<&'static str>>,
}

#[derive(Clone, Debug, Default)]
struct PendingGradient {
    to: Option<&'static str>,
    angle: Option<f64>,
    shape: Option<&'static str>,
    from: Option<StyleValue>,
    via: Option<StyleValue>,
    stop: Option<StyleValue>,
    from_at: Option<f64>,
    via_at: Option<f64>,
    stop_at: Option<f64>,
}

#[derive(Clone, Debug, Default)]
struct PendingTransition {
    duration: Option<f64>,
    delay: Option<f64>,
    easing: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct PendingShadow {
    box_color: Option<StyleValue>,
    text_color: Option<StyleValue>,
}

impl Draft {
    fn get(&self, key: StyleKey) -> Option<&StyleValue> {
        self.values
            .get(&key)
            .filter(|value| !matches!(value, StyleValue::Null))
    }

    fn set(&mut self, key: StyleKey, value: StyleValue) {
        self.values.insert(key, value);
    }

    fn unset(&mut self, key: StyleKey) {
        self.values.insert(key, StyleValue::Null);
    }

    pub(crate) fn at(&mut self, path: &[StyleKey]) -> &mut Draft {
        match path.split_first() {
            None => self,
            Some((first, rest)) => self.nested.entry(*first).or_default().at(rest),
        }
    }

    /// The style: unset keys dropped where `drop_unset`, nested variants as nested styles.
    fn build(self, drop_unset: bool) -> Style {
        let mut entries: Vec<(StyleKey, StyleValue)> = self
            .values
            .into_iter()
            .filter(|(_, value)| !(drop_unset && matches!(value, StyleValue::Null)))
            .collect();
        for (key, draft) in self.nested {
            // A state goes over the wire: an unset key there says nothing; a wrapper folds, and
            // its unset key removes the base's.
            let state = STATE_VARIANTS.iter().any(|(_, state)| *state == key);
            entries.push((key, StyleValue::Style(draft.build(state))));
        }
        Style::from_entries_typed(entries).with_host_entries(self.host.into_iter().collect())
    }
}

/// `[…]` with `_` as spaces.
fn arbitrary(value: &str) -> Option<String> {
    (value.len() > 2 && value.starts_with('[') && value.ends_with(']'))
        .then(|| value[1..value.len() - 1].replace('_', " "))
}

fn parse_number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let valid = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && digits.bytes().filter(|b| *b == b'.').count() <= 1
        && !digits.ends_with('.');
    valid.then(|| text.parse().ok()).flatten()
}

/// px, or `rem`/`em` at the 16 px root size.
fn px(raw: &str) -> Option<f64> {
    let (number, factor) =
        if let Some(number) = raw.strip_suffix("rem").or_else(|| raw.strip_suffix("em")) {
            (number, BASE_FONT)
        } else if let Some(number) = raw.strip_suffix("px") {
            (number, 1.0)
        } else {
            (raw, 1.0)
        };
    parse_number(number).map(|value| value * factor)
}

fn js_round(value: f64) -> f64 {
    crate::css::color::js_round(value)
}

/// A spacing-scale value as px, or a length (`full`, `1/2`, `auto`, `[50%]`).
fn length(value: &str, allow_auto: bool) -> Option<StyleValue> {
    if let Some(raw) = arbitrary(value) {
        if let Some(percent) = raw.strip_suffix('%').and_then(parse_number) {
            return Some(StyleValue::Length(percent, Unit::Percent));
        }
        return px(&raw).map(StyleValue::Number);
    }
    match value {
        "full" => return Some(StyleValue::Length(100.0, Unit::Percent)),
        "auto" => return allow_auto.then_some(StyleValue::Auto),
        "px" => return Some(StyleValue::Number(1.0)),
        _ => {}
    }
    if let Some((a, b)) = value.split_once('/')
        && a.bytes().all(|c| c.is_ascii_digit())
        && b.bytes().all(|c| c.is_ascii_digit())
        && !a.is_empty()
        && !b.is_empty()
    {
        let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
        return Some(StyleValue::Length(
            js_round(a / b * 1e6) / 1e4,
            Unit::Percent,
        ));
    }
    if value.starts_with('-') {
        return None;
    }
    parse_number(value).map(|number| StyleValue::Number(number * UNIT))
}

fn number(value: &str) -> Option<f64> {
    parse_number(&arbitrary(value).unwrap_or_else(|| value.to_owned()))
}

fn negate(value: StyleValue, negative: bool) -> StyleValue {
    match value {
        StyleValue::Number(number) if negative => StyleValue::Number(-number),
        other => other,
    }
}

fn palette(name: &str) -> Option<Rgba> {
    let (family, shade) = name.rsplit_once('-')?;
    let row = PALETTE.iter().find(|(known, _)| *known == family)?.1;
    let index = SHADES.iter().position(|known| *known == shade)?;
    let hex = row.split(' ').nth(index)?;
    Rgba::from_hex(&format!("#{hex}"))
}

/// A colour of free text: hex, a theme token, any CSS colour, else the text itself.
fn text_color(text: &str) -> StyleValue {
    if let Some(token) = crate::theme::parse_token(text) {
        return StyleValue::Token(token);
    }
    crate::css::parse_color(text).map_or_else(|| StyleValue::str(text), StyleValue::Color)
}

/// `value` at `opacity` percent, as Tailwind v4 writes a colour that is not hex.
fn translucent(base: &str, opacity: f64) -> StyleValue {
    if let Some(mut rgba) = Rgba::from_hex(base) {
        rgba.a = js_round(opacity.clamp(0.0, 100.0) / 100.0 * 255.0) as u8;
        return StyleValue::Color(rgba);
    }
    text_color(&format!(
        "color-mix(in oklab, {base} {}%, transparent)",
        crate::js_number(opacity.clamp(0.0, 100.0))
    ))
}

/// Palette (`red-500`, `white`, `red-500/50`), theme token (`primary`, `muted-foreground`) or
/// arbitrary colour.
fn color(value: &str) -> Option<StyleValue> {
    if let Some(raw) = arbitrary(value) {
        return Some(text_color(&raw));
    }
    let slash = value.rfind('/').filter(|at| *at > 0);
    if let Some(at) = slash
        && value[..at].ends_with(']')
    {
        let inner = arbitrary(&value[..at])?;
        let opacity = number(&value[at + 1..])?;
        return Some(translucent(&inner, opacity));
    }
    let opacity = slash.and_then(|at| number(&value[at + 1..]));
    let name = match (slash, opacity) {
        (Some(at), Some(_)) => &value[..at],
        _ => value,
    };
    let themed = THEME_COLORS.read().ok().and_then(|known| {
        known
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.clone())
    });
    let base: Option<String> = themed.or_else(|| match name {
        "white" => Some("#ffffff".into()),
        "black" => Some("#000000".into()),
        "transparent" => Some("transparent".into()),
        _ => palette(name).map(Rgba::to_hex),
    });
    if let Some(base) = base {
        return Some(match opacity {
            Some(opacity) => translucent(&base, opacity),
            None => text_color(&base),
        });
    }
    let token = ThemeColor::from_css_name(name)?;
    Some(StyleValue::Token(Token {
        color: token,
        alpha: opacity.map(|opacity| js_round(opacity.clamp(0.0, 100.0)) as u8),
    }))
}

#[derive(Clone, Copy)]
enum Sides4 {
    All,
    Some(&'static [&'static str]),
}

fn side_names(suffix: &str) -> Option<Sides4> {
    Some(match suffix {
        "" => Sides4::All,
        "x" => Sides4::Some(&["left", "right"]),
        "y" => Sides4::Some(&["top", "bottom"]),
        "t" => Sides4::Some(&["top"]),
        "r" => Sides4::Some(&["right"]),
        "b" => Sides4::Some(&["bottom"]),
        "l" => Sides4::Some(&["left"]),
        _ => return None,
    })
}

fn side_slot<'a>(sides: &'a mut Sides, side: &str) -> &'a mut Option<StyleValue> {
    match side {
        "top" => &mut sides.top,
        "right" => &mut sides.right,
        "bottom" => &mut sides.bottom,
        _ => &mut sides.left,
    }
}

fn set_insets(out: &mut Draft, key: StyleKey, sides: Sides4, value: StyleValue) {
    let Sides4::Some(names) = sides else {
        out.set(key, value);
        return;
    };
    let mut next = match out.get(key) {
        Some(StyleValue::Sides(sides)) => sides.get().clone(),
        Some(current @ (StyleValue::Number(_) | StyleValue::Auto)) => Sides {
            top: Some(current.clone()),
            right: Some(current.clone()),
            bottom: Some(current.clone()),
            left: Some(current.clone()),
        },
        _ => Sides::default(),
    };
    for side in names {
        *side_slot(&mut next, side) = Some(value.clone());
    }
    out.set(key, StyleValue::Sides(Shared::new(next)));
}

fn set_transform(out: &mut Draft, patch: impl FnOnce(&mut Transform)) {
    let mut transform = match out.get(StyleKey::Transform) {
        Some(StyleValue::Transform(transform)) => transform.get().clone(),
        _ => Transform::default(),
    };
    patch(&mut transform);
    out.set(
        StyleKey::Transform,
        StyleValue::Transform(Shared::new(transform)),
    );
}

fn set_transition(out: &mut Draft, patch: impl FnOnce(&mut PendingTransition)) {
    patch(out.transition.get_or_insert_with(Default::default));
}

fn font_size_of(out: &Draft) -> f64 {
    out.get(StyleKey::FontSize)
        .and_then(StyleValue::as_f64)
        .unwrap_or(THEME_FONT)
}

/// One step of a filter list: its function and amount.
type Step = (String, f64);

const FILTER_ORDER: [&str; 9] = [
    "blur",
    "brightness",
    "contrast",
    "grayscale",
    "hueRotate",
    "invert",
    "saturate",
    "sepia",
    "dropShadow",
];
const BACKDROP_ORDER: [&str; 8] = [
    "brightness",
    "contrast",
    "grayscale",
    "hueRotate",
    "invert",
    "opacity",
    "saturate",
    "sepia",
];

fn order_of(order: &[&str], name: &str) -> usize {
    order
        .iter()
        .position(|known| *known == name)
        .unwrap_or(usize::MAX)
}

fn steps_of(value: Option<&StyleValue>) -> Vec<Step> {
    let field_step = |field: &Field| {
        field
            .value
            .as_f64()
            .map(|amount| (field.name.to_string(), amount))
    };
    match value {
        Some(StyleValue::List(items)) => items
            .iter()
            .filter_map(|item| match item {
                StyleValue::Object(fields) => fields.first().and_then(field_step),
                _ => None,
            })
            .collect(),
        Some(StyleValue::Object(fields)) => fields.iter().filter_map(field_step).collect(),
        _ => Vec::new(),
    }
}

fn step_object((name, amount): &Step) -> StyleValue {
    StyleValue::Object(List::new(vec![Field {
        name: Text::new(name.as_str()),
        value: StyleValue::Number(*amount),
    }]))
}

/// `filter` steps in Tailwind's order: a lone blur stays `{ blur }`.
fn filter_value(mut steps: Vec<Step>) -> StyleValue {
    steps.sort_by_key(|(name, _)| order_of(&FILTER_ORDER, name));
    match steps.as_slice() {
        [] => StyleValue::Null,
        [single] if single.0 == "blur" => step_object(single),
        _ => StyleValue::List(steps.iter().map(step_object).collect()),
    }
}

fn set_filter(out: &mut Draft, key: &'static str, amount: Option<f64>) {
    let mut steps: Vec<Step> = steps_of(out.get(StyleKey::Filter))
        .into_iter()
        .filter(|(name, _)| name != key)
        .collect();
    if let Some(amount) = amount {
        steps.push((key.to_owned(), amount));
    }
    out.set(StyleKey::Filter, filter_value(steps));
    out.filter_set.get_or_insert_with(BTreeSet::new).insert(key);
}

/// A glass's `backdrop-filter` as one-function steps, its blur first.
fn backdrop_steps(glass: Option<&StyleValue>) -> Vec<Step> {
    let Some(glass) = glass else {
        return Vec::new();
    };
    let mut steps = Vec::new();
    if let Some(blur) = glass
        .field("blur")
        .and_then(StyleValue::as_f64)
        .filter(|blur| *blur != 0.0)
    {
        steps.push(("blur".to_owned(), blur));
    }
    if let Some(saturate) = glass.field("saturate").and_then(StyleValue::as_f64) {
        steps.push(("saturate".to_owned(), saturate));
    }
    steps.extend(steps_of(glass.field("filter")));
    steps
}

/// The glass of `backdrop-filter` steps in Tailwind's order: a lone saturate is its `saturate`.
fn glass_value(steps: Vec<Step>, base: Option<&StyleValue>) -> StyleValue {
    let mut fields: Vec<Field> = match base {
        Some(StyleValue::Object(fields)) => fields
            .iter()
            .filter(|field| !matches!(field.name.as_str(), "saturate" | "filter"))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    let blur = steps
        .iter()
        .find(|(name, _)| name == "blur")
        .map_or(0.0, |(_, blur)| *blur);
    match fields
        .iter_mut()
        .find(|field| field.name.as_str() == "blur")
    {
        Some(field) => field.value = StyleValue::Number(blur),
        None => fields.push(Field {
            name: Text::new("blur"),
            value: StyleValue::Number(blur),
        }),
    }
    let mut functions: Vec<Step> = steps
        .into_iter()
        .filter(|(name, _)| name != "blur")
        .collect();
    functions.sort_by_key(|(name, _)| order_of(&BACKDROP_ORDER, name));
    match functions.as_slice() {
        [single] if single.0 == "saturate" => fields.push(Field {
            name: Text::new("saturate"),
            value: StyleValue::Number(single.1),
        }),
        [] => {}
        _ => fields.push(Field {
            name: Text::new("filter"),
            value: StyleValue::List(functions.iter().map(step_object).collect()),
        }),
    }
    StyleValue::Object(fields.into())
}

fn set_glass_blur(out: &mut Draft, blur: f64) {
    let mut fields: Vec<Field> = match out.get(StyleKey::Glass) {
        Some(StyleValue::Object(fields)) => fields.to_vec(),
        _ => vec![Field {
            name: Text::new("blur"),
            value: StyleValue::Number(0.0),
        }],
    };
    match fields
        .iter_mut()
        .find(|field| field.name.as_str() == "blur")
    {
        Some(field) => field.value = StyleValue::Number(blur),
        None => fields.push(Field {
            name: Text::new("blur"),
            value: StyleValue::Number(blur),
        }),
    }
    out.set(StyleKey::Glass, StyleValue::Object(fields.into()));
    out.backdrop_set
        .get_or_insert_with(BTreeSet::new)
        .insert("blur");
}

fn set_backdrop_filter(out: &mut Draft, key: &'static str, amount: Option<f64>) -> bool {
    let Some(amount) = amount else { return false };
    let glass = out.get(StyleKey::Glass).cloned();
    let mut steps: Vec<Step> = backdrop_steps(glass.as_ref())
        .into_iter()
        .filter(|(name, _)| name != key)
        .collect();
    steps.push((key.to_owned(), amount));
    out.set(StyleKey::Glass, glass_value(steps, glass.as_ref()));
    out.backdrop_set
        .get_or_insert_with(BTreeSet::new)
        .insert(key);
    true
}

/// A filter amount class: `-50` is 50%, `-[0.5]` and `-[50%]` as written; the bare class `fallback`.
fn filter_amount(value: &str, fallback: Option<f64>) -> Option<f64> {
    if value.is_empty() {
        return fallback;
    }
    match arbitrary(value) {
        None => value
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| value.parse::<f64>().ok().map(|n| n / 100.0))
            .flatten(),
        Some(raw) => match raw.strip_suffix('%') {
            Some(percent) => parse_number(percent)
                .filter(|n| *n >= 0.0)
                .map(|n| n / 100.0),
            None => parse_number(&raw).filter(|n| *n >= 0.0),
        },
    }
}

/// `hue-rotate-15` and `hue-rotate-[0.5turn]` in degrees.
fn filter_angle(value: &str, negative: bool) -> Option<f64> {
    let degrees = match arbitrary(value) {
        None => {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            value.parse().ok()?
        }
        Some(raw) => crate::css::color::angle(&raw).or_else(|| parse_number(&raw))?,
    };
    Some(if negative { -degrees } else { degrees })
}

fn shadows_value(text: &str, inset_only_text: bool) -> StyleValue {
    let context = crate::css::CssContext::default();
    let units = crate::css::math::Units {
        context: &context,
        keep_viewport: false,
        percent_of: None,
    };
    match crate::css::paint::shadows(text, inset_only_text, &units) {
        Ok(Some(value)) => value,
        Ok(None) => StyleValue::Null,
        Err(_) => StyleValue::str(text),
    }
}

fn pending_shadow(out: &mut Draft) -> &mut PendingShadow {
    out.shadow.get_or_insert_with(Default::default)
}

fn gradient_of(out: &mut Draft) -> &mut PendingGradient {
    out.gradient.get_or_insert_with(Default::default)
}

fn gradient_side(code: &str) -> Option<&'static str> {
    Some(match code {
        "t" => "top",
        "tr" => "top right",
        "r" => "right",
        "br" => "bottom right",
        "b" => "bottom",
        "bl" => "bottom left",
        "l" => "left",
        "tl" => "top left",
        _ => return None,
    })
}

fn gradient_stop(out: &mut Draft, which: u8, value: &str) -> bool {
    if let Some(percent) = value
        .strip_suffix('%')
        .and_then(parse_number)
        .filter(|_| !value.starts_with('-'))
    {
        let gradient = gradient_of(out);
        let slot = match which {
            0 => &mut gradient.from_at,
            1 => &mut gradient.via_at,
            _ => &mut gradient.stop_at,
        };
        *slot = Some(percent / 100.0);
        return true;
    }
    let Some(color) = color(value) else {
        return false;
    };
    let gradient = gradient_of(out);
    let slot = match which {
        0 => &mut gradient.from,
        1 => &mut gradient.via,
        _ => &mut gradient.stop,
    };
    *slot = Some(color);
    true
}

type CornerName = &'static str;

fn corners_of(head: &str) -> Option<&'static [CornerName]> {
    Some(match head {
        "t" => &["topLeft", "topRight"],
        "r" => &["topRight", "bottomRight"],
        "b" => &["bottomRight", "bottomLeft"],
        "l" => &["topLeft", "bottomLeft"],
        "s" | "e" | "ss" | "se" | "es" | "ee" => &[],
        "tl" => &["topLeft"],
        "tr" => &["topRight"],
        "br" => &["bottomRight"],
        "bl" => &["bottomLeft"],
        _ => return None,
    })
}

fn logical_corners(head: &str) -> Option<&'static [StyleKey]> {
    Some(match head {
        "s" => &[
            StyleKey::BorderStartStartRadius,
            StyleKey::BorderEndStartRadius,
        ],
        "e" => &[StyleKey::BorderStartEndRadius, StyleKey::BorderEndEndRadius],
        "ss" => &[StyleKey::BorderStartStartRadius],
        "se" => &[StyleKey::BorderStartEndRadius],
        "es" => &[StyleKey::BorderEndStartRadius],
        "ee" => &[StyleKey::BorderEndEndRadius],
        _ => return None,
    })
}

fn corner_slot<'a>(corners: &'a mut Corners, corner: &str) -> &'a mut Option<StyleValue> {
    match corner {
        "topLeft" => &mut corners.top_left,
        "topRight" => &mut corners.top_right,
        "bottomRight" => &mut corners.bottom_right,
        _ => &mut corners.bottom_left,
    }
}

fn keyword(key: StyleKey, value: &str) -> StyleValue {
    key.keyword(value)
        .map_or_else(|| StyleValue::str(value), StyleValue::Keyword)
}

/// A fixed class (tailwind.ts `STATIC`): its entries, `None` for a class that is not one.
fn fixed(out: &mut Draft, token: &str) -> Option<()> {
    use StyleKey::*;
    let mut set = |key: StyleKey, value: StyleValue| out.set(key, value);
    let kw = |key: StyleKey, value: &str| keyword(key, value);
    match token {
        "flex" | "inline-flex" => set(Display, kw(Display, "flex")),
        "grid" | "inline-grid" => set(Display, kw(Display, "grid")),
        "block" => set(Display, kw(Display, "block")),
        "hidden" => set(Display, kw(Display, "none")),
        "flex-row" => set(Direction, kw(Direction, "row")),
        "flex-row-reverse" => set(Direction, kw(Direction, "row-reverse")),
        "flex-col" => set(Direction, kw(Direction, "column")),
        "flex-col-reverse" => set(Direction, kw(Direction, "column-reverse")),
        "flex-wrap" => set(Wrap, StyleValue::Bool(true)),
        "flex-nowrap" => set(Wrap, StyleValue::Bool(false)),
        "flex-wrap-reverse" => set(Wrap, StyleValue::str("reverse")),
        "order-first" => set(Order, StyleValue::Number(-9999.0)),
        "order-last" => set(Order, StyleValue::Number(9999.0)),
        "order-none" => set(Order, StyleValue::Number(0.0)),
        "grid-flow-row" => set(AutoFlow, kw(AutoFlow, "row")),
        "grid-flow-col" => set(AutoFlow, kw(AutoFlow, "column")),
        "grid-flow-dense" => set(AutoFlow, kw(AutoFlow, "dense")),
        "grid-flow-row-dense" => set(AutoFlow, kw(AutoFlow, "row dense")),
        "grid-flow-col-dense" => set(AutoFlow, kw(AutoFlow, "column dense")),
        "visible" => set(Visibility, kw(Visibility, "visible")),
        "invisible" => set(Visibility, kw(Visibility, "hidden")),
        "flex-1" => set(Flex, StyleValue::Number(1.0)),
        "flex-auto" => set(Flex, StyleValue::str("1 1 auto")),
        "flex-initial" => set(Flex, StyleValue::str("0 1 auto")),
        "flex-none" => set(Flex, StyleValue::str("none")),
        "grow" | "flex-grow" => set(Grow, StyleValue::Number(1.0)),
        "grow-0" | "flex-grow-0" => set(Grow, StyleValue::Number(0.0)),
        "shrink" | "flex-shrink" => set(Shrink, StyleValue::Number(1.0)),
        "shrink-0" | "flex-shrink-0" => set(Shrink, StyleValue::Number(0.0)),
        "items-start" => set(Align, kw(Align, "flex-start")),
        "items-center" => set(Align, kw(Align, "center")),
        "items-end" => set(Align, kw(Align, "flex-end")),
        "items-stretch" => set(Align, kw(Align, "stretch")),
        "items-baseline" => set(Align, kw(Align, "baseline")),
        "self-auto" => set(AlignSelf, StyleValue::Null),
        "self-start" => set(AlignSelf, kw(AlignSelf, "flex-start")),
        "self-center" => set(AlignSelf, kw(AlignSelf, "center")),
        "self-end" => set(AlignSelf, kw(AlignSelf, "flex-end")),
        "self-stretch" => set(AlignSelf, kw(AlignSelf, "stretch")),
        "self-baseline" => set(AlignSelf, kw(AlignSelf, "baseline")),
        "content-start" => set(AlignContent, kw(AlignContent, "flex-start")),
        "content-center" => set(AlignContent, kw(AlignContent, "center")),
        "content-end" => set(AlignContent, kw(AlignContent, "flex-end")),
        "content-stretch" => set(AlignContent, kw(AlignContent, "stretch")),
        "content-between" => set(AlignContent, kw(AlignContent, "between")),
        "content-around" => set(AlignContent, kw(AlignContent, "around")),
        "content-evenly" => set(AlignContent, kw(AlignContent, "evenly")),
        "justify-items-start" => set(JustifyItems, kw(JustifyItems, "start")),
        "justify-items-center" => set(JustifyItems, kw(JustifyItems, "center")),
        "justify-items-end" => set(JustifyItems, kw(JustifyItems, "end")),
        "justify-items-stretch" => set(JustifyItems, kw(JustifyItems, "stretch")),
        "justify-self-auto" => set(JustifySelf, StyleValue::Null),
        "justify-self-start" => set(JustifySelf, kw(JustifySelf, "flex-start")),
        "justify-self-center" => set(JustifySelf, kw(JustifySelf, "center")),
        "justify-self-end" => set(JustifySelf, kw(JustifySelf, "flex-end")),
        "justify-self-stretch" => set(JustifySelf, kw(JustifySelf, "stretch")),
        "justify-stretch" => set(Justify, kw(Justify, "stretch")),
        "justify-start" => set(Justify, kw(Justify, "flex-start")),
        "justify-center" => set(Justify, kw(Justify, "center")),
        "justify-end" => set(Justify, kw(Justify, "flex-end")),
        "justify-between" => set(Justify, kw(Justify, "between")),
        "justify-around" => set(Justify, kw(Justify, "around")),
        "justify-evenly" => set(Justify, kw(Justify, "evenly")),
        "text-justify" => set(TextAlign, kw(TextAlign, "justify")),
        "group" => set(Group, StyleValue::Bool(true)),
        "pointer-events-none" => set(PointerEvents, kw(PointerEvents, "none")),
        "pointer-events-auto" => set(PointerEvents, kw(PointerEvents, "auto")),
        "relative" | "static" => set(Position, kw(Position, "relative")),
        "absolute" => set(Position, kw(Position, "absolute")),
        "sticky" => set(Position, kw(Position, "sticky")),
        "sr-only" => {
            set(Position, kw(Position, "absolute"));
            set(Width, StyleValue::Number(1.0));
            set(Height, StyleValue::Number(1.0));
            set(Padding, StyleValue::Number(0.0));
            set(Margin, StyleValue::Number(-1.0));
            set(Overflow, kw(Overflow, "hidden"));
            set(WhiteSpace, kw(WhiteSpace, "nowrap"));
        }
        "transition-none" => {
            set(Transition, StyleValue::Null);
        }
        "italic" => set(FontStyle, kw(FontStyle, "italic")),
        "not-italic" => set(FontStyle, kw(FontStyle, "normal")),
        "text-left" => set(TextAlign, kw(TextAlign, "left")),
        "text-start" => set(TextAlign, kw(TextAlign, "start")),
        "text-center" => set(TextAlign, kw(TextAlign, "center")),
        "text-right" => set(TextAlign, kw(TextAlign, "right")),
        "text-end" => set(TextAlign, kw(TextAlign, "end")),
        "text-ellipsis" => set(TextOverflow, kw(TextOverflow, "ellipsis")),
        "text-clip" => set(TextOverflow, kw(TextOverflow, "clip")),
        "truncate" => {
            set(Overflow, kw(Overflow, "hidden"));
            set(TextOverflow, kw(TextOverflow, "ellipsis"));
            set(WhiteSpace, kw(WhiteSpace, "nowrap"));
        }
        "uppercase" => set(TextTransform, kw(TextTransform, "uppercase")),
        "lowercase" => set(TextTransform, kw(TextTransform, "lowercase")),
        "capitalize" => set(TextTransform, kw(TextTransform, "capitalize")),
        "normal-case" => set(TextTransform, kw(TextTransform, "none")),
        "underline" => set(TextDecoration, kw(TextDecoration, "underline")),
        "overline" => set(TextDecoration, kw(TextDecoration, "overline")),
        "line-through" => set(TextDecoration, kw(TextDecoration, "line-through")),
        "no-underline" => set(TextDecoration, kw(TextDecoration, "none")),
        "decoration-solid" => set(TextDecorationStyle, kw(TextDecorationStyle, "solid")),
        "decoration-double" => set(TextDecorationStyle, kw(TextDecorationStyle, "double")),
        "decoration-dotted" => set(TextDecorationStyle, kw(TextDecorationStyle, "dotted")),
        "decoration-dashed" => set(TextDecorationStyle, kw(TextDecorationStyle, "dashed")),
        "decoration-wavy" => set(TextDecorationStyle, kw(TextDecorationStyle, "wavy")),
        "decoration-auto" => set(TextDecorationThickness, StyleValue::Auto),
        "underline-offset-auto" => set(TextUnderlineOffset, StyleValue::Auto),
        "break-normal" => {
            set(WordBreak, kw(WordBreak, "normal"));
            set(OverflowWrap, kw(OverflowWrap, "normal"));
        }
        "break-words" | "wrap-break-word" => set(OverflowWrap, kw(OverflowWrap, "break-word")),
        "break-all" => set(WordBreak, kw(WordBreak, "break-all")),
        "break-keep" => set(WordBreak, kw(WordBreak, "keep-all")),
        "wrap-normal" => set(OverflowWrap, kw(OverflowWrap, "normal")),
        "wrap-anywhere" => set(OverflowWrap, kw(OverflowWrap, "anywhere")),
        "tabular-nums" => set(FontVariantNumeric, StyleValue::str("tabular-nums")),
        "normal-nums" => set(FontVariantNumeric, StyleValue::str("normal")),
        "slashed-zero" => set(FontVariantNumeric, StyleValue::str("slashed-zero")),
        "select-none" => set(UserSelect, kw(UserSelect, "none")),
        "select-text" => set(UserSelect, kw(UserSelect, "text")),
        "select-all" => set(UserSelect, kw(UserSelect, "all")),
        "select-auto" => set(UserSelect, kw(UserSelect, "auto")),
        "aspect-square" => set(AspectRatio, StyleValue::Number(1.0)),
        "aspect-video" => set(AspectRatio, StyleValue::Number(16.0 / 9.0)),
        "col-span-full" => set(GridColumn, StyleValue::str("1 / -1")),
        "row-span-full" => set(GridRow, StyleValue::str("1 / -1")),
        "outline-none" | "outline-hidden" => set(OutlineStyle, kw(OutlineStyle, "none")),
        "outline-solid" => set(OutlineStyle, kw(OutlineStyle, "solid")),
        "outline-dashed" => set(OutlineStyle, kw(OutlineStyle, "dashed")),
        "outline-dotted" => set(OutlineStyle, kw(OutlineStyle, "dotted")),
        "line-clamp-none" => set(LineClamp, StyleValue::Null),
        "shadow-none" => set(BoxShadow, StyleValue::Shadows(List::new(Vec::new()))),
        "filter-none" => {
            set(Filter, StyleValue::Null);
            out.filter_set = None;
        }
        "backdrop-filter-none" => {
            set(Glass, StyleValue::Null);
            out.backdrop_set = None;
        }
        "place-items-start" | "place-items-center" | "place-items-end" | "place-items-stretch" => {
            let which = &token["place-items-".len()..];
            set(Align, kw(Align, which));
            set(JustifyItems, kw(JustifyItems, which));
        }
        "place-content-start"
        | "place-content-center"
        | "place-content-end"
        | "place-content-between"
        | "place-content-around"
        | "place-content-evenly"
        | "place-content-stretch" => {
            let which = &token["place-content-".len()..];
            set(AlignContent, kw(AlignContent, which));
            set(Justify, kw(Justify, which));
        }
        "place-self-auto" => {
            set(AlignSelf, StyleValue::Null);
            set(JustifySelf, StyleValue::Null);
        }
        "place-self-start" | "place-self-center" | "place-self-end" | "place-self-stretch" => {
            let which = &token["place-self-".len()..];
            set(AlignSelf, kw(AlignSelf, which));
            set(JustifySelf, kw(JustifySelf, which));
        }
        _ => {
            let (x, y) = match token {
                "origin-center" => (0.5, 0.5),
                "origin-top" => (0.5, 0.0),
                "origin-top-right" => (1.0, 0.0),
                "origin-right" => (1.0, 0.5),
                "origin-bottom-right" => (1.0, 1.0),
                "origin-bottom" => (0.5, 1.0),
                "origin-bottom-left" => (0.0, 1.0),
                "origin-left" => (0.0, 0.5),
                "origin-top-left" => (0.0, 0.0),
                _ => return None,
            };
            // `origin-*` joins the transform instead of replacing it.
            set_transform(out, |transform| {
                transform.origin_x = Some(x);
                transform.origin_y = Some(y);
            });
        }
    }
    Some(())
}

/// The fixed classes, for the nearest-name hint.
const FIXED_NAMES: &[&str] = &[
    "flex",
    "inline-flex",
    "grid",
    "inline-grid",
    "block",
    "hidden",
    "flex-row",
    "flex-row-reverse",
    "flex-col",
    "flex-col-reverse",
    "flex-wrap",
    "flex-nowrap",
    "flex-wrap-reverse",
    "order-first",
    "order-last",
    "order-none",
    "grid-flow-row",
    "grid-flow-col",
    "grid-flow-dense",
    "visible",
    "invisible",
    "flex-1",
    "flex-auto",
    "flex-initial",
    "flex-none",
    "grow",
    "shrink",
    "items-start",
    "items-center",
    "items-end",
    "items-stretch",
    "items-baseline",
    "self-auto",
    "self-start",
    "self-center",
    "self-end",
    "self-stretch",
    "content-center",
    "content-between",
    "justify-start",
    "justify-center",
    "justify-end",
    "justify-between",
    "justify-around",
    "justify-evenly",
    "group",
    "pointer-events-none",
    "relative",
    "absolute",
    "static",
    "sticky",
    "sr-only",
    "transition-none",
    "italic",
    "not-italic",
    "text-left",
    "text-center",
    "text-right",
    "truncate",
    "uppercase",
    "lowercase",
    "capitalize",
    "normal-case",
    "underline",
    "overline",
    "line-through",
    "no-underline",
    "break-words",
    "break-all",
    "tabular-nums",
    "select-none",
    "select-text",
    "aspect-square",
    "aspect-video",
    "outline-none",
    "shadow-none",
    "filter-none",
    "place-items-center",
    "place-content-center",
    "origin-center",
];

/// A utility with a value (tailwind.ts `HANDLERS`): whether it took `value`.
fn handle(out: &mut Draft, prefix: &str, value: &str, negative: bool) -> bool {
    use StyleKey::*;
    let some = |done: bool| done;
    match prefix {
        "p" | "px" | "py" | "pt" | "pr" | "pb" | "pl" | "m" | "mx" | "my" | "mt" | "mr" | "mb"
        | "ml" => {
            let key = if prefix.starts_with('p') {
                Padding
            } else {
                Margin
            };
            let Some(sides) = side_names(&prefix[1..]) else {
                return false;
            };
            // CSS auto margins (`mx-auto` centres a box); padding has no auto.
            if value == "auto" && key == Margin {
                set_insets(out, key, sides, StyleValue::Auto);
                return true;
            }
            match length(value, false) {
                Some(StyleValue::Number(n)) => {
                    set_insets(
                        out,
                        key,
                        sides,
                        StyleValue::Number(if negative { -n } else { n }),
                    );
                    true
                }
                _ => false,
            }
        }
        "ps" | "pe" => match length(value, false) {
            Some(StyleValue::Number(n)) => {
                out.set(
                    if prefix == "ps" {
                        PaddingInlineStart
                    } else {
                        PaddingInlineEnd
                    },
                    StyleValue::Number(n),
                );
                true
            }
            _ => false,
        },
        "ms" | "me" => match length(value, true) {
            Some(resolved) => {
                out.set(
                    if prefix == "ms" {
                        MarginInlineStart
                    } else {
                        MarginInlineEnd
                    },
                    negate(resolved, negative),
                );
                true
            }
            None => false,
        },
        "w" | "min-w" => {
            let key = if prefix == "w" { Width } else { MinWidth };
            if let Some(named) = container(value) {
                out.set(key, StyleValue::Number(named));
                return true;
            }
            length_into(out, key, value, prefix == "w", negative)
        }
        "h" => length_into(out, Height, value, true, negative),
        "min-h" => length_into(out, MinHeight, value, false, negative),
        "max-h" => length_into(out, MaxHeight, value, false, negative),
        "max-w" => {
            if value == "none" {
                out.unset(MaxWidth);
                return true;
            }
            match container(value)
                .map(StyleValue::Number)
                .or_else(|| length(value, false))
            {
                Some(resolved) => {
                    out.set(MaxWidth, resolved);
                    true
                }
                None => false,
            }
        }
        "start" | "end" => offset_into(
            out,
            &[if prefix == "start" {
                InsetInlineStart
            } else {
                InsetInlineEnd
            }],
            value,
            negative,
        ),
        "space-x" => length_into(out, ColumnGap, value, false, negative),
        "space-y" => length_into(out, RowGap, value, false, negative),
        "gap" => length_into(out, Gap, value, false, negative),
        "gap-x" => length_into(out, ColumnGap, value, false, negative),
        "gap-y" => length_into(out, RowGap, value, false, negative),
        "top" => offset_into(out, &[Top], value, negative),
        "right" => offset_into(out, &[Right], value, negative),
        "bottom" => offset_into(out, &[Bottom], value, negative),
        "left" => offset_into(out, &[Left], value, negative),
        "inset" => offset_into(out, &[Top, Right, Bottom, Left], value, negative),
        "inset-x" => offset_into(out, &[Left, Right], value, negative),
        "inset-y" => offset_into(out, &[Top, Bottom], value, negative),
        "object" => {
            if !OBJECT_FITS.contains(&value) {
                return false;
            }
            out.host.insert(HostKey::ObjectFit, StyleValue::str(value));
            true
        }
        "animate" => match value {
            "spin" => {
                out.set(Spin, StyleValue::Number(1000.0));
                true
            }
            "none" => {
                out.unset(Spin);
                true
            }
            _ => false,
        },
        "backdrop-blur" => {
            let blur = if value.is_empty() {
                Some(8.0)
            } else {
                blur(value).or_else(|| arbitrary(value).and_then(|raw| px(&raw)))
            };
            match blur {
                Some(blur) => {
                    set_glass_blur(out, blur);
                    true
                }
                None => false,
            }
        }
        "blur" => {
            let blur = if value.is_empty() {
                Some(8.0)
            } else {
                blur(value).or_else(|| arbitrary(value).and_then(|raw| px(&raw)))
            };
            match blur {
                Some(blur) => {
                    set_filter(out, "blur", (blur != 0.0).then_some(blur));
                    true
                }
                None => false,
            }
        }
        "grayscale" | "sepia" | "invert" => match filter_amount(value, Some(1.0)) {
            Some(amount) => {
                set_filter(out, filter_key(prefix), Some(amount));
                true
            }
            None => false,
        },
        "saturate" | "brightness" | "contrast" => match filter_amount(value, None) {
            Some(amount) => {
                set_filter(out, filter_key(prefix), Some(amount));
                true
            }
            None => false,
        },
        "hue-rotate" => match filter_angle(value, negative) {
            Some(angle) => {
                set_filter(out, "hueRotate", Some(angle));
                true
            }
            None => false,
        },
        "backdrop-saturate" | "backdrop-brightness" | "backdrop-contrast" | "backdrop-opacity" => {
            set_backdrop_filter(
                out,
                filter_key(&prefix["backdrop-".len()..]),
                filter_amount(value, None),
            )
        }
        "backdrop-grayscale" | "backdrop-sepia" | "backdrop-invert" => set_backdrop_filter(
            out,
            filter_key(&prefix["backdrop-".len()..]),
            filter_amount(value, Some(1.0)),
        ),
        "backdrop-hue-rotate" => {
            set_backdrop_filter(out, "hueRotate", filter_angle(value, negative))
        }
        "text-shadow" => {
            if let Some(named) = text_shadow(value) {
                out.set(TextShadow, shadows_value(named, true));
                return true;
            }
            match color(value) {
                Some(color) => {
                    pending_shadow(out).text_color = Some(color);
                    true
                }
                None => false,
            }
        }
        "size" => match length(value, true) {
            Some(resolved) => {
                out.set(Width, resolved.clone());
                out.set(Height, resolved);
                true
            }
            None => false,
        },
        "z" => match number(value) {
            Some(n) => {
                out.set(ZIndex, StyleValue::Number(if negative { -n } else { n }));
                true
            }
            None => false,
        },
        "order" => match number(value).filter(|n| n.fract() == 0.0) {
            Some(n) => {
                out.set(Order, StyleValue::Number(if negative { -n } else { n }));
                true
            }
            None => false,
        },
        "flex" => match arbitrary(value) {
            Some(raw) => {
                out.set(
                    Flex,
                    if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
                        StyleValue::Number(raw.parse().unwrap_or(0.0))
                    } else {
                        StyleValue::str(raw)
                    },
                );
                true
            }
            None => false,
        },
        "grow" | "shrink" => match number(value) {
            Some(n) => {
                out.set(
                    if prefix == "grow" { Grow } else { Shrink },
                    StyleValue::Number(n),
                );
                true
            }
            None => false,
        },
        "basis" => length_into(out, Basis, value, true, negative),
        "grid-cols" | "grid-rows" => {
            let key = if prefix == "grid-cols" { Columns } else { Rows };
            if let Some(raw) = arbitrary(value) {
                out.set(key, StyleValue::str(raw));
                return true;
            }
            if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
                out.set(key, StyleValue::Number(value.parse().unwrap_or(0.0)));
                return true;
            }
            false
        }
        "col-span" | "row-span" | "col-start" | "row-start" => {
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            let key = if prefix.starts_with("col") {
                GridColumn
            } else {
                GridRow
            };
            out.set(
                key,
                if prefix.ends_with("span") {
                    StyleValue::str(format!("span {value}"))
                } else {
                    StyleValue::Number(value.parse().unwrap_or(0.0))
                },
            );
            true
        }
        "text" => {
            // `text-sm/6`: font size with its own line height.
            let slash = value.find('/').filter(|at| *at > 0);
            let name = slash.map_or(value, |at| &value[..at]);
            if let Some((size, line)) = font_size(name) {
                out.set(FontSize, StyleValue::Number(size));
                out.set(
                    LineHeight,
                    StyleValue::Number(js_round(line / size * 1000.0) / 1000.0),
                );
                if let Some(at) = slash {
                    handle(out, "leading", &value[at + 1..], false);
                }
                return true;
            }
            if let Some(raw) = arbitrary(value) {
                match px(&raw) {
                    Some(size) => out.set(FontSize, StyleValue::Number(size)),
                    None => out.set(Foreground, text_color(&raw)),
                }
                return true;
            }
            match color(value) {
                Some(color) => {
                    out.set(Foreground, color);
                    true
                }
                None => false,
            }
        }
        "font" => {
            if let Some(weight) = font_weight(value) {
                out.set(FontWeight, StyleValue::Number(weight));
                return true;
            }
            if let Some(raw) = arbitrary(value) {
                if !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()) {
                    out.set(FontWeight, StyleValue::Number(raw.parse().unwrap_or(400.0)));
                } else {
                    out.set(FontFamily, StyleValue::str(raw));
                }
                return true;
            }
            match font_family(value) {
                Some(family) => {
                    out.set(FontFamily, StyleValue::str(family));
                    true
                }
                None => false,
            }
        }
        "leading" => {
            if let Some(named) = leading(value) {
                out.set(LineHeight, StyleValue::Number(named));
                return true;
            }
            let raw = arbitrary(value);
            if let Some(number) = raw
                .as_deref()
                .and_then(parse_number)
                .filter(|_| !value.contains('-'))
            {
                out.set(LineHeight, StyleValue::Number(number));
                return true;
            }
            let resolved = match &raw {
                Some(raw) => px(raw).map(StyleValue::Number),
                None => length(value, false),
            };
            match resolved {
                Some(StyleValue::Number(px)) => {
                    out.set(LineHeight, StyleValue::Length(px, Unit::Px));
                    true
                }
                _ => false,
            }
        }
        "indent" => match length(value, false) {
            Some(StyleValue::Number(n)) => {
                out.set(
                    TextIndent,
                    StyleValue::Number(if negative { -n } else { n }),
                );
                true
            }
            _ => false,
        },
        "decoration" => {
            if let Some(thickness) = px(&arbitrary(value).unwrap_or_else(|| value.to_owned())) {
                out.set(TextDecorationThickness, StyleValue::Number(thickness));
                return true;
            }
            match color(value) {
                Some(color) => {
                    out.set(TextDecorationColor, color);
                    true
                }
                None => false,
            }
        }
        "underline-offset" => match px(&arbitrary(value).unwrap_or_else(|| value.to_owned())) {
            Some(offset) => {
                out.set(
                    TextUnderlineOffset,
                    StyleValue::Number(if negative { -offset } else { offset }),
                );
                true
            }
            None => false,
        },
        "tracking" => {
            if let Some(em) = tracking(value) {
                out.set(
                    LetterSpacing,
                    StyleValue::Number(js_round(em * font_size_of(out) * 100.0) / 100.0),
                );
                return true;
            }
            let raw = arbitrary(value).unwrap_or_default();
            let resolved = match raw.strip_suffix("em").and_then(parse_number) {
                Some(ems) if !raw.ends_with("rem") => {
                    Some(js_round(ems * font_size_of(out) * 100.0) / 100.0)
                }
                _ => px(&raw),
            };
            match resolved {
                Some(spacing) => {
                    out.set(
                        LetterSpacing,
                        StyleValue::Number(if negative { -spacing } else { spacing }),
                    );
                    true
                }
                None => false,
            }
        }
        "line-clamp" => match number(value) {
            Some(n) => {
                out.set(LineClamp, StyleValue::Number(n));
                out.set(Overflow, keyword(Overflow, "hidden"));
                true
            }
            None => false,
        },
        "whitespace" => {
            if !WHITESPACE.contains(&value) {
                return false;
            }
            out.set(WhiteSpace, keyword(WhiteSpace, value));
            true
        }
        "bg" => {
            let direction = value
                .strip_prefix("gradient-to-")
                .or_else(|| value.strip_prefix("linear-to-"))
                .and_then(gradient_side);
            if let Some(side) = direction {
                gradient_of(out).to = Some(side);
                return true;
            }
            if let Some(angle) = value
                .strip_prefix("linear-")
                .filter(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
            {
                gradient_of(out).angle = angle.parse().ok();
                return true;
            }
            if value == "radial" {
                gradient_of(out).shape = Some("radial");
                return true;
            }
            if value == "conic"
                || value.strip_prefix("conic-").is_some_and(|rest| {
                    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
                })
            {
                let angle = value
                    .strip_prefix("conic-")
                    .and_then(|rest| rest.parse().ok())
                    .unwrap_or(0.0);
                let gradient = gradient_of(out);
                gradient.shape = Some("conic");
                gradient.angle = Some(angle);
                return true;
            }
            match color(value) {
                Some(color) => {
                    out.set(Background, color);
                    true
                }
                None => false,
            }
        }
        "from" => some(gradient_stop(out, 0, value)),
        "via" => some(gradient_stop(out, 1, value)),
        "to" => some(gradient_stop(out, 2, value)),
        "border" => border(out, value),
        "rounded" => rounded(out, value),
        "opacity" => match number(value) {
            Some(n) => {
                out.set(
                    Opacity,
                    StyleValue::Number(if arbitrary(value).is_some() {
                        n
                    } else {
                        n / 100.0
                    }),
                );
                true
            }
            None => false,
        },
        "shadow" | "inset-shadow" => {
            let named = if prefix == "shadow" {
                shadow(value)
            } else {
                inset_shadow(value)
            };
            if let Some(text) = named.map(str::to_owned).or_else(|| arbitrary(value)) {
                out.set(BoxShadow, shadows_value(&text, false));
                return true;
            }
            match color(value) {
                Some(color) => {
                    pending_shadow(out).box_color = Some(color);
                    true
                }
                None => false,
            }
        }
        "cursor" => {
            if !Cursor.accepts(value) {
                return false;
            }
            out.set(Cursor, keyword(Cursor, value));
            true
        }
        "overflow" | "overflow-x" | "overflow-y" => {
            if !OVERFLOWS.contains(&value) {
                return false;
            }
            match prefix {
                "overflow" => out.set(Overflow, keyword(Overflow, value)),
                "overflow-x" => {
                    out.host.insert(HostKey::OverflowX, StyleValue::str(value));
                }
                _ => {
                    out.host.insert(HostKey::OverflowY, StyleValue::str(value));
                }
            }
            true
        }
        "scale" => match number(value) {
            Some(n) => {
                let factor = (if negative { -n } else { n })
                    / if arbitrary(value).is_some() {
                        1.0
                    } else {
                        100.0
                    };
                set_transform(out, |transform| transform.scale = Some(factor));
                true
            }
            None => false,
        },
        "rotate" => {
            let raw = arbitrary(value).unwrap_or_else(|| value.to_owned());
            match parse_number(raw.strip_suffix("deg").unwrap_or(&raw)) {
                Some(n) => {
                    set_transform(out, |transform| {
                        transform.rotate = Some(if negative { -n } else { n })
                    });
                    true
                }
                None => false,
            }
        }
        "skew-x" | "skew-y" | "skew" => match number(value) {
            Some(n) => {
                let n = if negative { -n } else { n };
                set_transform(out, |transform| {
                    if prefix != "skew-y" {
                        transform.skew_x = Some(n);
                    }
                    if prefix != "skew-x" {
                        transform.skew_y = Some(n);
                    }
                });
                true
            }
            None => false,
        },
        "scale-x" | "scale-y" => match number(value) {
            Some(n) => {
                set_transform(out, |transform| {
                    if prefix == "scale-x" {
                        transform.scale_x = Some(n / 100.0);
                    } else {
                        transform.scale_y = Some(n / 100.0);
                    }
                });
                true
            }
            None => false,
        },
        "translate-x" | "translate-y" => match length(value, false) {
            Some(StyleValue::Number(n)) => {
                let n = if negative { -n } else { n };
                set_transform(out, |transform| {
                    if prefix == "translate-x" {
                        transform.x = Some(n);
                    } else {
                        transform.y = Some(n);
                    }
                });
                true
            }
            _ => false,
        },
        "transition" => {
            // Tarve transitions what it can animate (`all`), whichever properties the class names
            // (tailwind.ts takes any `transition-*`).
            set_transition(out, |pending| {
                pending.duration = Some(150.0);
                pending.easing = Some("easeInOut".into());
            });
            true
        }
        "duration" | "delay" => match number(value) {
            Some(n) => {
                set_transition(out, |pending| {
                    if prefix == "duration" {
                        pending.duration = Some(n);
                    } else {
                        pending.delay = Some(n);
                    }
                });
                true
            }
            None => false,
        },
        "ease" => {
            let easing = match arbitrary(value) {
                None => easing(value).map(str::to_owned),
                Some(raw) => {
                    let timing = raw == "step-start"
                        || raw == "step-end"
                        || ((raw.starts_with("cubic-bezier(") || raw.starts_with("steps("))
                            && raw.ends_with(')'));
                    timing.then_some(raw)
                }
            };
            match easing {
                Some(easing) => {
                    set_transition(out, |pending| pending.easing = Some(easing));
                    true
                }
                None => false,
            }
        }
        "aspect" => {
            let raw = arbitrary(value).unwrap_or_else(|| value.to_owned());
            if raw == "auto" {
                out.unset(AspectRatio);
                return true;
            }
            let ratio = match raw.split_once('/') {
                Some((a, b)) => parse_number(a.trim())
                    .zip(parse_number(b.trim()))
                    .map(|(a, b)| a / b),
                None => number(&raw),
            };
            match ratio {
                Some(ratio) => {
                    out.set(AspectRatio, StyleValue::Number(ratio));
                    true
                }
                None => false,
            }
        }
        "ring" | "outline" => {
            if value.is_empty() {
                out.set(OutlineWidth, StyleValue::Number(1.0));
                out.set(OutlineStyle, keyword(OutlineStyle, "solid"));
                return true;
            }
            if let Some(width) = px(&arbitrary(value).unwrap_or_else(|| value.to_owned())) {
                out.set(OutlineWidth, StyleValue::Number(width));
                out.set(OutlineStyle, keyword(OutlineStyle, "solid"));
                return true;
            }
            match color(value) {
                Some(color) => {
                    out.set(OutlineColor, color);
                    true
                }
                None => false,
            }
        }
        "ring-offset" | "outline-offset" => {
            match px(&arbitrary(value).unwrap_or_else(|| value.to_owned())) {
                Some(offset) => {
                    out.set(OutlineOffset, StyleValue::Number(offset));
                    true
                }
                None => false,
            }
        }
        "stroke" => match number(value) {
            Some(n) => {
                out.set(StrokeWidth, StyleValue::Number(n));
                true
            }
            None => false,
        },
        "placeholder" | "caret" | "selection" => match color(value) {
            Some(color) => {
                out.set(
                    match prefix {
                        "placeholder" => PlaceholderColor,
                        "caret" => CaretColor,
                        _ => SelectionColor,
                    },
                    color,
                );
                true
            }
            None => false,
        },
        _ => false,
    }
}

fn filter_key(css: &str) -> &'static str {
    match css {
        "grayscale" => "grayscale",
        "sepia" => "sepia",
        "invert" => "invert",
        "saturate" => "saturate",
        "brightness" => "brightness",
        "contrast" => "contrast",
        "opacity" => "opacity",
        _ => "hueRotate",
    }
}

fn length_into(
    out: &mut Draft,
    key: StyleKey,
    value: &str,
    allow_auto: bool,
    negative: bool,
) -> bool {
    match length(value, allow_auto) {
        Some(resolved) => {
            out.set(key, negate(resolved, negative));
            true
        }
        None => false,
    }
}

fn offset_into(out: &mut Draft, keys: &[StyleKey], value: &str, negative: bool) -> bool {
    match length(value, true) {
        Some(resolved) => {
            let resolved = negate(resolved, negative);
            for key in keys {
                out.set(*key, resolved.clone());
            }
            true
        }
        None => false,
    }
}

fn border(out: &mut Draft, value: &str) -> bool {
    use StyleKey::*;
    if value.is_empty() {
        set_insets(out, BorderWidth, Sides4::All, StyleValue::Number(1.0));
        return true;
    }
    if BORDER_STYLES.contains(&value) {
        out.set(BorderStyle, keyword(BorderStyle, value));
        return true;
    }
    let dash = value.find('-');
    let head = dash.map_or(value, |at| &value[..at]);
    let rest = dash.map_or("", |at| &value[at + 1..]);
    // `border-s`, `border-e-2`, `border-s-red-500`: the logical side's width or colour.
    if matches!(head, "s" | "e") {
        let (width_key, color_key) = if head == "s" {
            (BorderInlineStartWidth, BorderInlineStartColor)
        } else {
            (BorderInlineEndWidth, BorderInlineEndColor)
        };
        let width = if rest.is_empty() {
            Some(1.0)
        } else {
            px(&arbitrary(rest).unwrap_or_else(|| rest.to_owned()))
        };
        if let Some(width) = width {
            out.set(width_key, StyleValue::Number(width));
            return true;
        }
        return match color(rest) {
            Some(color) => {
                out.set(color_key, color);
                true
            }
            None => false,
        };
    }
    if head.len() == 1
        && let Some(sides @ Sides4::Some(_)) = side_names(head)
        && (dash.is_none() || rest.starts_with(|c: char| c.is_ascii_digit() || c == '['))
    {
        let width = if rest.is_empty() {
            Some(1.0)
        } else {
            px(&arbitrary(rest).unwrap_or_else(|| rest.to_owned()))
        };
        return match width {
            Some(width) => {
                set_insets(out, BorderWidth, sides, StyleValue::Number(width));
                true
            }
            None => false,
        };
    }
    if let Some(width) = px(&arbitrary(value).unwrap_or_else(|| value.to_owned())) {
        set_insets(out, BorderWidth, Sides4::All, StyleValue::Number(width));
        return true;
    }
    match color(value) {
        Some(color) => {
            out.set(BorderColor, color);
            true
        }
        None => false,
    }
}

fn rounded(out: &mut Draft, value: &str) -> bool {
    let dash = value.find('-');
    let head = dash.map_or(value, |at| &value[..at]);
    let corners = corners_of(head);
    let size = if corners.is_some() {
        dash.map_or("", |at| &value[at + 1..])
    } else {
        value
    };
    let Some(resolved) = radius(size).or_else(|| arbitrary(size).and_then(|raw| px(&raw))) else {
        return false;
    };
    if let Some(logical) = logical_corners(head) {
        for key in logical {
            out.set(*key, StyleValue::Number(resolved));
        }
        return true;
    }
    let Some(corners) = corners else {
        out.set(StyleKey::Radius, StyleValue::Number(resolved));
        return true;
    };
    let zero = StyleValue::Number(0.0);
    let mut next = match out.get(StyleKey::Radius) {
        Some(current @ StyleValue::Number(_)) => Corners {
            top_left: Some(current.clone()),
            top_right: Some(current.clone()),
            bottom_right: Some(current.clone()),
            bottom_left: Some(current.clone()),
        },
        Some(StyleValue::Corners(current)) => Corners {
            top_left: current.top_left.clone().or_else(|| Some(zero.clone())),
            top_right: current.top_right.clone().or_else(|| Some(zero.clone())),
            bottom_right: current.bottom_right.clone().or_else(|| Some(zero.clone())),
            bottom_left: current.bottom_left.clone().or_else(|| Some(zero.clone())),
        },
        _ => Corners {
            top_left: Some(zero.clone()),
            top_right: Some(zero.clone()),
            bottom_right: Some(zero.clone()),
            bottom_left: Some(zero),
        },
    };
    for corner in corners {
        *corner_slot(&mut next, corner) = Some(StyleValue::Number(resolved));
    }
    let all = [
        &next.top_left,
        &next.top_right,
        &next.bottom_right,
        &next.bottom_left,
    ];
    if all.iter().all(|value| *value == all[0]) {
        out.set(
            StyleKey::Radius,
            next.top_left.clone().unwrap_or(StyleValue::Number(0.0)),
        );
    } else {
        out.set(StyleKey::Radius, StyleValue::Corners(Shared::new(next)));
    }
    true
}

/// The utilities with values, longest first (`PREFIXES`).
const PREFIXES: &[&str] = &[
    "backdrop-hue-rotate",
    "backdrop-brightness",
    "backdrop-grayscale",
    "backdrop-saturate",
    "backdrop-contrast",
    "underline-offset",
    "backdrop-opacity",
    "backdrop-invert",
    "backdrop-sepia",
    "outline-offset",
    "backdrop-blur",
    "inset-shadow",
    "text-shadow",
    "translate-x",
    "translate-y",
    "line-clamp",
    "ring-offset",
    "hue-rotate",
    "whitespace",
    "brightness",
    "overflow-x",
    "overflow-y",
    "placeholder",
    "grid-cols",
    "grid-rows",
    "col-start",
    "row-start",
    "grayscale",
    "selection",
    "decoration",
    "saturate",
    "contrast",
    "col-span",
    "row-span",
    "overflow",
    "tracking",
    "duration",
    "space-x",
    "space-y",
    "animate",
    "inset-x",
    "inset-y",
    "leading",
    "rounded",
    "opacity",
    "scale-x",
    "scale-y",
    "outline",
    "min-w",
    "min-h",
    "max-h",
    "max-w",
    "object",
    "indent",
    "border",
    "shadow",
    "cursor",
    "skew-x",
    "skew-y",
    "invert",
    "bottom",
    "stroke",
    "sepia",
    "start",
    "gap-x",
    "gap-y",
    "right",
    "order",
    "basis",
    "scale",
    "rotate",
    "delay",
    "caret",
    "inset",
    "shrink",
    "aspect",
    "grow",
    "blur",
    "size",
    "text",
    "font",
    "flex",
    "left",
    "skew",
    "ease",
    "ring",
    "from",
    "end",
    "gap",
    "top",
    "via",
    "px",
    "py",
    "pt",
    "pr",
    "pb",
    "pl",
    "mx",
    "my",
    "mt",
    "mr",
    "mb",
    "ml",
    "ps",
    "pe",
    "ms",
    "me",
    "bg",
    "to",
    "z",
    "p",
    "m",
    "w",
    "h",
    "transition",
];

/// Applies one utility (no variants): whether it is a known class that took its value.
pub(crate) fn apply_utility(out: &mut Draft, utility: &str) -> bool {
    let negative = utility.starts_with('-');
    let token = if negative { &utility[1..] } else { utility };
    if !negative && fixed(out, token).is_some() {
        return true;
    }
    for &prefix in PREFIXES {
        if token == prefix {
            return handle(out, prefix, "", negative);
        }
        if let Some(value) = token
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('-'))
        {
            return handle(out, prefix, value, negative);
        }
    }
    false
}

/// Splits on `:` outside brackets.
fn split_variants(token: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (index, char) in token.char_indices() {
        match char {
            '[' => depth += 1,
            ']' => depth -= 1,
            ':' if depth == 0 => {
                parts.push(&token[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&token[start..]);
    parts
}

struct Scope {
    cascade: LogicalCascade,
    holder: Vec<StyleKey>,
    state: Option<StyleKey>,
    direction: Option<StyleKey>,
}

fn class_hint(utility: &str) -> String {
    let token = utility.trim_start_matches('-');
    let suggestion = PREFIXES
        .iter()
        .find(|prefix| token.starts_with(&format!("{prefix}-")))
        .map(|_| None)
        .unwrap_or_else(|| {
            crate::css::suggest::nearest(token, FIXED_NAMES.iter().copied())
                .map(str::to_owned)
                .or_else(|| {
                    let (head, tail) = token.split_once('-')?;
                    crate::css::suggest::nearest(head, PREFIXES.iter().copied())
                        .map(|prefix| format!("{prefix}-{tail}"))
                })
        });
    suggestion.map_or_else(String::new, |name| format!(" (did you mean `{name}`?)"))
}

/// A class with no Tarve form: where it is in the class string, and the variant that has none
/// (else its utility is unknown).
struct Unknown<'a> {
    offset: usize,
    token: &'a str,
    utility: &'a str,
    variant: Option<&'a str>,
}

impl Unknown<'_> {
    /// The error, naming the nearest known variant or class.
    fn error(&self) -> ClassError {
        let message = match self.variant {
            Some(variant) => {
                let names = STATE_VARIANTS
                    .iter()
                    .chain(WRAPPER_VARIANTS.iter())
                    .map(|(name, _)| *name);
                let hint = crate::css::suggest::nearest(variant, names)
                    .map_or_else(String::new, |name| format!(" (did you mean `{name}`?)"));
                format!(
                    "`{}`: the variant `{variant}` has no Tarve form{hint}",
                    self.token
                )
            }
            None => format!(
                "unknown class `{}`{}",
                self.utility,
                class_hint(self.utility)
            ),
        };
        ClassError {
            offset: self.offset,
            len: self.token.len(),
            message,
        }
    }
}

/// The classes of a string, with their byte offsets.
fn tokens(classes: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    classes
        .split(|c: char| c.is_whitespace())
        .filter_map(move |token| {
            let offset = at;
            at += token.len() + 1;
            (!token.is_empty()).then_some((offset, token))
        })
}

/// The style of a string whose every class is known, or the first class that is not.
fn strict(classes: &str) -> Result<Style, Unknown<'_>> {
    let mut compiler = Compiler::new();
    for (offset, token) in tokens(classes) {
        compiler.class(offset, token)?;
    }
    Ok(compiler.finish())
}

/// The style of a string with its unknown classes ignored.
fn lenient(classes: &str) -> Style {
    let mut compiler = Compiler::new();
    for (offset, token) in tokens(classes) {
        let _ = compiler.class(offset, token);
    }
    compiler.finish()
}

/// A class string compiled one class at a time.
struct Compiler {
    out: Draft,
    wrappers: Vec<Vec<StyleKey>>,
    scopes: Vec<(Vec<StyleKey>, Scope)>,
}

impl Compiler {
    fn new() -> Self {
        Compiler {
            out: Draft::default(),
            wrappers: vec![Vec::new()],
            scopes: Vec::new(),
        }
    }

    /// Adds one class (`md:hover:p-4`); `Err` for one with no Tarve form.
    fn class<'a>(&mut self, offset: usize, token: &'a str) -> Result<(), Unknown<'a>> {
        let mut parts = split_variants(token);
        let utility = parts.pop().unwrap_or_default();
        // Wrapper variants nest in order; a state variant goes last, inside them.
        let mut path: Vec<StyleKey> = Vec::new();
        let mut state = None;
        let mut direction = None;
        let mut unsupported = None;
        for variant in parts {
            if let Some((_, key)) = WRAPPER_VARIANTS.iter().find(|(name, _)| *name == variant) {
                path.push(*key);
                if !self.wrappers.contains(&path) {
                    self.wrappers.push(path.clone());
                }
                if matches!(key, StyleKey::Rtl | StyleKey::Ltr) {
                    direction = Some(*key);
                }
            } else if let Some((_, key)) = STATE_VARIANTS.iter().find(|(name, _)| *name == variant)
            {
                state = Some(*key);
            } else {
                unsupported = Some(variant);
            }
        }
        if let Some(variant) = unsupported {
            return Err(Unknown {
                offset,
                token,
                utility,
                variant: Some(variant),
            });
        }
        let holder = path.clone();
        let mut target = path;
        if let Some(state) = state {
            target.push(state);
        }
        // A physical side after a logical one wins where they meet.
        if let Some((_, scope)) = self.scopes.iter_mut().find(|(at, _)| *at == target)
            && scope.cascade.size() > 0
        {
            scope.cascade.override_with(&physical_writes(utility));
        }
        let draft = self.out.at(&target);
        if !apply_utility(draft, utility) {
            return Err(Unknown {
                offset,
                token,
                utility,
                variant: None,
            });
        }
        if draft.values.keys().any(|key| logical::is_logical(*key)) {
            let index = match self.scopes.iter().position(|(at, _)| *at == target) {
                Some(index) => index,
                None => {
                    self.scopes.push((
                        target.clone(),
                        Scope {
                            cascade: LogicalCascade::default(),
                            holder,
                            state,
                            direction,
                        },
                    ));
                    self.scopes.len() - 1
                }
            };
            self.scopes[index].1.cascade.take(self.out.at(&target));
        }
        Ok(())
    }

    fn finish(mut self) -> Style {
        for (target, scope) in self.scopes {
            let mut cascade = scope.cascade;
            cascade.place(
                &mut self.out,
                &target,
                &scope.holder,
                scope.state,
                scope.direction,
            );
        }
        for path in &self.wrappers {
            finish_gradients(self.out.at(path));
        }
        finish_filters(&mut self.out, &(Vec::new(), Vec::new()), &BTreeMap::new());
        // `grid` without `grid-cols-*` is one implicit column in CSS; Tarve's own default is two.
        if self.out.get(StyleKey::Display) == Some(&keyword(StyleKey::Display, "grid"))
            && self.out.get(StyleKey::Columns).is_none()
        {
            self.out.set(StyleKey::Columns, StyleValue::str("none"));
        }
        self.out.build(true)
    }
}

fn finish_gradient(out: &mut Draft) {
    let Some(pending) = out.gradient.take() else {
        return;
    };
    if pending.from.is_none() && pending.via.is_none() && pending.stop.is_none() {
        return;
    }
    let transparent = || StyleValue::Color(Rgba::TRANSPARENT);
    let mut stops = vec![GradientStop {
        color: pending.from.unwrap_or_else(transparent),
        offset: Some(StyleValue::Number(pending.from_at.unwrap_or(0.0))),
        bare: false,
    }];
    if let Some(via) = pending.via {
        stops.push(GradientStop {
            color: via,
            offset: Some(StyleValue::Number(pending.via_at.unwrap_or(0.5))),
            bare: false,
        });
    }
    // Tailwind 4's implicit end stop is transparent (`--tw-gradient-to: #0000`).
    stops.push(GradientStop {
        color: pending.stop.unwrap_or_else(transparent),
        offset: Some(StyleValue::Number(pending.stop_at.unwrap_or(1.0))),
        bare: false,
    });
    let mut gradient = Gradient {
        kind: GradientKind::Linear,
        repeating: None,
        angle: None,
        to: None,
        shape: None,
        at: None,
        size: None,
        from: None,
        stops: stops.into(),
    };
    match pending.shape {
        Some("radial") => gradient.kind = GradientKind::Radial,
        Some(_) => {
            gradient.kind = GradientKind::Conic;
            gradient.from = Some(pending.angle.unwrap_or(0.0));
        }
        None => match pending.angle {
            Some(angle) => gradient.angle = Some(angle),
            None => gradient.to = Some(Text::new(pending.to.unwrap_or("bottom"))),
        },
    }
    out.set(
        StyleKey::Background,
        StyleValue::Gradient(Shared::new(gradient)),
    );
}

fn finish_transition(out: &mut Draft) {
    let Some(pending) = out.transition.take() else {
        return;
    };
    let Some(duration) = pending.duration.filter(|duration| *duration > 0.0) else {
        return;
    };
    let mut fields = vec![Field {
        name: Text::new("duration"),
        value: StyleValue::Number(duration),
    }];
    if let Some(delay) = pending.delay {
        fields.push(Field {
            name: Text::new("delay"),
            value: StyleValue::Number(delay),
        });
    }
    if let Some(easing) = pending.easing {
        fields.push(Field {
            name: Text::new("easing"),
            value: StyleValue::str(easing),
        });
    }
    out.set(
        StyleKey::Transition,
        StyleValue::Object(List::new(vec![Field {
            name: Text::new("all"),
            value: StyleValue::Object(fields.into()),
        }])),
    );
}

/// `shadow-red-500` recolours the shadow layers.
fn finish_shadow(out: &mut Draft) {
    let Some(pending) = out.shadow.take() else {
        return;
    };
    let recolour = |value: &StyleValue, color: &StyleValue| -> StyleValue {
        let paint = |shadow: &crate::Shadow| crate::Shadow {
            color: color.clone(),
            ..shadow.clone()
        };
        match value {
            StyleValue::Shadows(list) => StyleValue::Shadows(list.iter().map(paint).collect()),
            StyleValue::Shadow(shadow) => StyleValue::Shadow(Shared::new(paint(shadow))),
            other => other.clone(),
        }
    };
    if let (Some(color), Some(value)) = (&pending.box_color, out.get(StyleKey::BoxShadow).cloned())
        && !matches!(&value, StyleValue::Shadows(list) if list.is_empty())
    {
        out.set(StyleKey::BoxShadow, recolour(&value, color));
    }
    if let (Some(color), Some(value)) =
        (&pending.text_color, out.get(StyleKey::TextShadow).cloned())
    {
        out.set(StyleKey::TextShadow, recolour(&value, color));
    }
}

fn finish_gradients(out: &mut Draft) {
    finish_gradient(out);
    finish_transition(out);
    finish_shadow(out);
    for (_, state) in STATE_VARIANTS {
        if let Some(draft) = out.nested.get_mut(&state) {
            finish_gradient(draft);
            finish_transition(draft);
            finish_shadow(draft);
        }
    }
}

/// What a class set on one style for its filters.
#[derive(Clone, Default)]
struct FilterTouch {
    filter_set: Option<BTreeSet<&'static str>>,
    filter: Option<StyleValue>,
    has_filter: bool,
    backdrop_set: Option<BTreeSet<&'static str>>,
    glass: Option<StyleValue>,
    has_glass: bool,
}

fn filter_touch(style: &Draft) -> Option<FilterTouch> {
    let touch = FilterTouch {
        filter_set: style.filter_set.clone(),
        filter: style.values.get(&StyleKey::Filter).cloned(),
        has_filter: style.values.contains_key(&StyleKey::Filter),
        backdrop_set: style.backdrop_set.clone(),
        glass: style.values.get(&StyleKey::Glass).cloned(),
        has_glass: style.values.contains_key(&StyleKey::Glass),
    };
    (touch.has_filter
        || touch.filter_set.is_some()
        || touch.has_glass
        || touch.backdrop_set.is_some())
    .then_some(touch)
}

/// `outer`'s filter classes under `style`'s, as both apply at once: `style`'s own win per function.
fn underlay(style: &mut Draft, outer: &FilterTouch) {
    let own = filter_touch(style);
    let own_filter = own
        .as_ref()
        .is_some_and(|own| own.has_filter || own.filter_set.is_some());
    if !own_filter {
        if outer.has_filter {
            style.values.insert(
                StyleKey::Filter,
                outer.filter.clone().unwrap_or(StyleValue::Null),
            );
        }
        if let Some(set) = &outer.filter_set {
            style.filter_set = Some(set.clone());
        }
    } else if let (Some(own_set), Some(outer_set)) = (
        own.as_ref().and_then(|own| own.filter_set.clone()),
        &outer.filter_set,
    ) {
        let mine = steps_of(style.values.get(&StyleKey::Filter));
        let mut steps: Vec<Step> = steps_of(outer.filter.as_ref())
            .into_iter()
            .filter(|(name, _)| !own_set.contains(name.as_str()))
            .collect();
        steps.extend(mine);
        style.values.insert(
            StyleKey::Filter,
            StyleValue::List(steps.iter().map(step_object).collect()),
        );
        style.filter_set = Some(outer_set.union(&own_set).copied().collect());
    }
    let own_glass = own
        .as_ref()
        .is_some_and(|own| own.has_glass || own.backdrop_set.is_some());
    if !own_glass {
        if outer.has_glass {
            style.values.insert(
                StyleKey::Glass,
                outer.glass.clone().unwrap_or(StyleValue::Null),
            );
        }
        if let Some(set) = &outer.backdrop_set {
            style.backdrop_set = Some(set.clone());
        }
    } else if let (Some(own_set), Some(outer_set)) = (
        own.as_ref().and_then(|own| own.backdrop_set.clone()),
        &outer.backdrop_set,
    ) {
        let glass = style.values.get(&StyleKey::Glass).cloned();
        let mine = backdrop_steps(glass.as_ref());
        let mut steps: Vec<Step> = backdrop_steps(outer.glass.as_ref())
            .into_iter()
            .filter(|(name, _)| !own_set.contains(name.as_str()))
            .collect();
        steps.extend(mine);
        style
            .values
            .insert(StyleKey::Glass, glass_value(steps, glass.as_ref()));
        style.backdrop_set = Some(outer_set.union(&own_set).copied().collect());
    }
}

type FilterLists = (Vec<Step>, Vec<Step>);

/// Variants add their filter functions to those the element has (tailwind.ts `finishFilters`).
fn finish_filters(
    out: &mut Draft,
    inherited: &FilterLists,
    outer: &BTreeMap<StyleKey, FilterTouch>,
) {
    fn combine(style: &mut Draft, base: &FilterLists) -> FilterLists {
        let own_filter = style.filter_set.take();
        let own_backdrop = style.backdrop_set.take();
        let has_filter = style.values.contains_key(&StyleKey::Filter);
        let has_glass = style.values.contains_key(&StyleKey::Glass);
        let filter: Vec<Step> = match &own_filter {
            Some(own) => {
                let mut steps: Vec<Step> = base
                    .0
                    .iter()
                    .filter(|(name, _)| !own.contains(name.as_str()))
                    .cloned()
                    .collect();
                steps.extend(steps_of(style.values.get(&StyleKey::Filter)));
                steps
            }
            None if has_filter => steps_of(style.values.get(&StyleKey::Filter)),
            None => base.0.clone(),
        };
        let glass = style.values.get(&StyleKey::Glass).cloned();
        let backdrop: Vec<Step> = match &own_backdrop {
            Some(own) => {
                let mut steps: Vec<Step> = base
                    .1
                    .iter()
                    .filter(|(name, _)| !own.contains(name.as_str()))
                    .cloned()
                    .collect();
                steps.extend(backdrop_steps(glass.as_ref()));
                steps
            }
            None if has_glass => backdrop_steps(glass.as_ref()),
            None => base.1.clone(),
        };
        // A style its classes leave with no function says so, whatever it inherits.
        if own_filter.is_some() || has_filter {
            if filter.is_empty() {
                style
                    .values
                    .insert(StyleKey::Filter, StyleValue::List(List::new(Vec::new())));
            } else if own_filter.is_some() {
                style
                    .values
                    .insert(StyleKey::Filter, filter_value(filter.clone()));
            }
        }
        if own_backdrop.is_some() || has_glass {
            if backdrop.is_empty() {
                style
                    .values
                    .insert(StyleKey::Glass, StyleValue::Object(List::new(Vec::new())));
            } else if own_backdrop.is_some() {
                style.values.insert(
                    StyleKey::Glass,
                    glass_value(backdrop.clone(), glass.as_ref()),
                );
            }
        }
        (filter, backdrop)
    }
    let mut touches = outer.clone();
    for (_, state) in STATE_VARIANTS {
        if let Some(touch) = out.nested.get(&state).and_then(filter_touch) {
            touches.insert(state, touch);
        }
    }
    let sets_functions = filter_touch(out).is_some();
    for (_, state) in STATE_VARIANTS {
        if let Some(from) = outer.get(&state)
            && sets_functions
        {
            underlay(out.nested.entry(state).or_default(), from);
        }
    }
    let effective = combine(out, inherited);
    for (_, state) in STATE_VARIANTS {
        if let Some(draft) = out.nested.get_mut(&state) {
            combine(draft, &effective);
        }
    }
    let mut seen = BTreeSet::new();
    for (_, wrapper) in WRAPPER_VARIANTS {
        if seen.insert(wrapper)
            && let Some(draft) = out.nested.get_mut(&wrapper)
        {
            finish_filters(draft, &effective, &touches);
        }
    }
}

#[cfg(test)]
mod tests;
