//! Variants folded for one window, theme and place before a style reaches the tree
//! (reconciler/variants.ts `foldVariants`): `first`/`last`/`odd`/`even` by position, `sm`…`2xl`
//! by window width (ascending, so a wider breakpoint wins), `portrait`/`landscape` by the window's
//! shape, pointer and motion by the system, `rtl`/`ltr` by the node's direction, then `dark` by
//! theme (its own variants fold the same way), then `contrastMore` and `forcedColors` /
//! `notForcedColors` by the system's contrast settings, over everything else. Logical properties
//! go to their physical sides last; viewport units become px.
use super::WRAPPER_VARIANTS;
use super::logical::{is_logical, logical_keys, write_logical};
use crate::schema::STATE_STYLE_KEYS;
use crate::theme::{ColorScheme, ThemeDefinition, color_scheme};
use crate::{
    Calc, Corners, HostKey, KeySet, List, Shared, Sides, Style, StyleKey, StyleValue, Unit,
};
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;

/// A style being folded: its schema keys by key (`Null` is one a variant unset), read and written
/// as the map they are, and its host keys, which a variant that applies sets over the base's.
#[derive(Clone, Default)]
struct Map {
    schema: BTreeMap<StyleKey, StyleValue>,
    host: BTreeMap<HostKey, StyleValue>,
}

impl Deref for Map {
    type Target = BTreeMap<StyleKey, StyleValue>;

    fn deref(&self) -> &Self::Target {
        &self.schema
    }
}

impl DerefMut for Map {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.schema
    }
}

/// Where a node sits among its parent's element children, for `first`/`last`/`odd`/`even`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub index: usize,
    pub count: usize,
}

/// The system settings variants read (viewport.ts `readEnvironment` and `readContrast`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Environment {
    pub pointer_coarse: bool,
    pub reduced_motion: bool,
    pub high_contrast: bool,
    pub forced_colors: bool,
}

/// What a fold reads: the window, the node's place and direction, the system.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VariantContext {
    pub position: Option<Position>,
    pub viewport_width: f64,
    pub viewport_height: f64,
    /// Whether the node inherits right-to-left text; its own `textDirection` wins.
    pub rtl: bool,
    pub environment: Environment,
}

/// A folded style and what it read: one that read the window folds again on resize, one that
/// read its position when its siblings change.
#[derive(Clone, Debug, PartialEq)]
pub struct Folded {
    pub style: Style,
    pub used_viewport: bool,
    pub used_position: bool,
}

#[derive(Default)]
struct Reads {
    viewport: bool,
    position: bool,
}

/// Tailwind's breakpoints: the window must be at least this wide (CSS px) for the variant to apply.
const BREAKPOINTS: [(StyleKey, f64); 5] = [
    (StyleKey::Sm, 640.0),
    (StyleKey::Md, 768.0),
    (StyleKey::Lg, 1024.0),
    (StyleKey::Xl, 1280.0),
    (StyleKey::Xl2, 1536.0),
];

/// State styles `Style.merge` combines key by key instead of replacing.
const MERGED_STATES: [StyleKey; 5] = [
    StyleKey::Hover,
    StyleKey::Focus,
    StyleKey::FocusVisible,
    StyleKey::Active,
    StyleKey::Disabled,
];

/// Keys that set physical sides a logical key also lands on.
const PHYSICAL_SIDES: [StyleKey; 10] = [
    StyleKey::Margin,
    StyleKey::Padding,
    StyleKey::BorderWidth,
    StyleKey::BorderColors,
    StyleKey::BorderColor,
    StyleKey::Radius,
    StyleKey::Top,
    StyleKey::Right,
    StyleKey::Bottom,
    StyleKey::Left,
];

fn variant_keys() -> KeySet {
    static KEYS: OnceLock<KeySet> = OnceLock::new();
    *KEYS.get_or_init(|| {
        WRAPPER_VARIANTS
            .iter()
            .map(|(_, key)| *key)
            .collect::<KeySet>()
            .union(logical_keys())
    })
}

fn state_keys() -> KeySet {
    static KEYS: OnceLock<KeySet> = OnceLock::new();
    *KEYS.get_or_init(|| STATE_STYLE_KEYS.into_iter().collect())
}

/// A state style holding logical keys, which resolve inside it as in the base style.
fn state_logical(key: StyleKey, value: &StyleValue) -> bool {
    state_keys().contains(key)
        && matches!(value, StyleValue::Style(style) if style.keys().intersects(logical_keys()))
}

fn has_variants<'a>(
    mut entries: impl Iterator<Item = (StyleKey, &'a StyleValue)>,
    keys: KeySet,
) -> bool {
    keys.intersects(variant_keys()) || entries.any(|(key, value)| state_logical(key, value))
}

/// `style` folded for `context` under `theme`. A style with no variant, logical key or viewport
/// unit comes back as it is (the same shared pointer).
pub fn fold_variants(style: &Style, theme: &ThemeDefinition, context: &VariantContext) -> Folded {
    let mut reads = Reads::default();
    let mut folded = if has_variants(style.iter(), style.keys()) {
        to_style(fold(map_of(style), theme, context, &mut reads))
    } else {
        style.clone()
    };
    if folded.iter().any(|(key, value)| viewport_at(key, value)) {
        folded = resolve_viewport_units(&folded, context, &mut reads);
    }
    Folded {
        style: folded,
        used_viewport: reads.viewport,
        used_position: reads.position,
    }
}

fn to_style(map: Map) -> Style {
    let set = |value: &StyleValue| !matches!(value, StyleValue::Null);
    Style::from_parts(
        map.schema
            .into_iter()
            .filter(|(_, value)| set(value))
            .collect(),
        map.host
            .into_iter()
            .filter(|(_, value)| set(value))
            .collect(),
    )
}

fn map_of(style: &Style) -> Map {
    Map {
        schema: style
            .iter()
            .map(|(key, value)| (key, value.clone()))
            .collect(),
        host: style
            .host_iter()
            .map(|(key, value)| (key, value.clone()))
            .collect(),
    }
}

fn is_rtl(out: &Map, context: &VariantContext) -> bool {
    match out.get(&StyleKey::TextDirection) {
        None | Some(StyleValue::Null) => context.rtl,
        Some(value) => {
            value
                .keyword(StyleKey::TextDirection)
                .or_else(|| value.as_str())
                == Some("rtl")
        }
    }
}

fn sets_sides(style: &Style) -> bool {
    style.iter().any(|(key, value)| {
        PHYSICAL_SIDES.contains(&key)
            || (state_keys().contains(key)
                && matches!(value, StyleValue::Style(inner) if sets_sides(inner)))
    })
}

/// The logical keys of `out` and of its state styles written to the physical sides `rtl` maps
/// them to; each wins over that side.
fn resolve_logical(out: &mut Map, rtl: bool) {
    let keys: Vec<StyleKey> = out.keys().copied().collect();
    for key in keys {
        let Some(value) = out.get(&key) else { continue };
        if state_logical(key, value) {
            let StyleValue::Style(inner) = value else {
                continue;
            };
            let mut inner = map_of(inner);
            resolve_logical(&mut inner, rtl);
            out.insert(key, StyleValue::Style(to_style(inner)));
            continue;
        }
        if !is_logical(key) {
            continue;
        }
        if let Some(value) = out
            .remove(&key)
            .filter(|value| !matches!(value, StyleValue::Null))
        {
            write_logical(out, key, value, rtl);
        }
    }
}

/// `under` with `over`'s keys; an unset key in `over` removes `under`'s.
fn overlay(under: Option<&Style>, over: &Style) -> Style {
    let mut map = under.map(map_of).unwrap_or_default();
    for (key, value) in over.iter() {
        match value {
            StyleValue::Null => map.remove(&key),
            value => map.insert(key, value.clone()),
        };
    }
    map.host
        .extend(over.host_iter().map(|(key, value)| (key, value.clone())));
    to_style(map)
}

/// `Style.merge(out, variant)`: the variant's keys win; its basic state styles join `out`'s.
fn merge_styles(out: &mut Map, variant: &Style) {
    out.host
        .extend(variant.host_iter().map(|(key, value)| (key, value.clone())));
    for (key, value) in variant.iter() {
        match value {
            StyleValue::Null => {
                out.remove(&key);
            }
            StyleValue::Style(state) if MERGED_STATES.contains(&key) => {
                let under = out.get(&key).and_then(StyleValue::as_style);
                let merged = overlay(under, state);
                out.insert(key, StyleValue::Style(merged));
            }
            value => {
                out.insert(key, value.clone());
            }
        }
    }
}

/// A variant's `padding: { top: 0 }` overrides one side of the base's padding, as `first:pt-0`
/// over `p-2` does in CSS; a plain merge would drop the other three sides.
fn combine_sides(base: &Map, variant: &Style) -> Vec<(StyleKey, StyleValue)> {
    let present = |key: StyleKey| {
        base.get(&key)
            .filter(|value| !matches!(value, StyleValue::Null))
    };
    let mut out = Vec::new();
    for key in [StyleKey::Padding, StyleKey::Margin, StyleKey::BorderWidth] {
        let (Some(a), Some(StyleValue::Sides(b))) = (present(key), variant.get(key)) else {
            continue;
        };
        let expanded = match a {
            StyleValue::Sides(sides) => sides.get().clone(),
            scalar => Sides {
                top: Some(scalar.clone()),
                right: Some(scalar.clone()),
                bottom: Some(scalar.clone()),
                left: Some(scalar.clone()),
            },
        };
        let merged = Sides {
            top: b.top.clone().or(expanded.top),
            right: b.right.clone().or(expanded.right),
            bottom: b.bottom.clone().or(expanded.bottom),
            left: b.left.clone().or(expanded.left),
        };
        out.push((key, StyleValue::Sides(Shared::new(merged))));
    }
    if let (Some(a), Some(StyleValue::Corners(b))) =
        (present(StyleKey::Radius), variant.get(StyleKey::Radius))
    {
        let expanded = match a {
            StyleValue::Corners(corners) => corners.get().clone(),
            scalar => Corners {
                top_left: Some(scalar.clone()),
                top_right: Some(scalar.clone()),
                bottom_right: Some(scalar.clone()),
                bottom_left: Some(scalar.clone()),
            },
        };
        let merged = Corners {
            top_left: b.top_left.clone().or(expanded.top_left),
            top_right: b.top_right.clone().or(expanded.top_right),
            bottom_right: b.bottom_right.clone().or(expanded.bottom_right),
            bottom_left: b.bottom_left.clone().or(expanded.bottom_left),
        };
        out.push((StyleKey::Radius, StyleValue::Corners(Shared::new(merged))));
    }
    out
}

/// `over`'s `padding`, `margin` and `borderWidth` sides and `radius` corners over `base`'s, the ones
/// it leaves out kept (`combine_sides`): each such key of `base` that `over` sets per side, merged.
pub fn sides_over(base: &Style, over: &Style) -> Vec<(StyleKey, StyleValue)> {
    combine_sides(&map_of(base), over)
}

/// Merges a variant that applies; a variant comes later in the cascade, so the logical values its
/// physical sides override land first.
fn apply(out: &mut Map, variant: Option<&StyleValue>, context: &VariantContext) {
    let Some(StyleValue::Style(variant)) = variant else {
        return;
    };
    if sets_sides(variant) {
        let rtl = is_rtl(out, context);
        resolve_logical(out, rtl);
    }
    let sides = combine_sides(out, variant);
    merge_styles(out, variant);
    out.extend(sides);
}

fn fold(style: Map, theme: &ThemeDefinition, context: &VariantContext, reads: &mut Reads) -> Map {
    let keys: KeySet = style.keys().copied().collect();
    if !has_variants(style.iter().map(|(key, value)| (*key, value)), keys) {
        return style;
    }
    let mut out = style;
    let mut take = |key: StyleKey| out.remove(&key);
    let (first, last, odd, even) = (
        take(StyleKey::First),
        take(StyleKey::Last),
        take(StyleKey::Odd),
        take(StyleKey::Even),
    );
    let responsive = BREAKPOINTS.map(|(key, min)| (take(key), min));
    let (portrait, landscape) = (take(StyleKey::Portrait), take(StyleKey::Landscape));
    let (pointer_coarse, pointer_fine) =
        (take(StyleKey::PointerCoarse), take(StyleKey::PointerFine));
    let (motion_reduce, motion_safe) = (take(StyleKey::MotionReduce), take(StyleKey::MotionSafe));
    let dark = take(StyleKey::Dark);
    let (rtl, ltr) = (take(StyleKey::Rtl), take(StyleKey::Ltr));
    let contrast_more = take(StyleKey::ContrastMore);
    let (forced, not_forced) = (
        take(StyleKey::ForcedColors),
        take(StyleKey::NotForcedColors),
    );
    let environment = context.environment;
    if first.is_some() || last.is_some() || odd.is_some() || even.is_some() {
        reads.position = true;
    }
    if let Some(position) = context.position {
        let nth = position.index + 1;
        if nth == 1 {
            apply(&mut out, first.as_ref(), context);
        }
        if nth == position.count {
            apply(&mut out, last.as_ref(), context);
        }
        apply(
            &mut out,
            if nth % 2 == 1 {
                odd.as_ref()
            } else {
                even.as_ref()
            },
            context,
        );
    }
    if responsive.iter().any(|(variant, _)| variant.is_some()) {
        reads.viewport = true;
    }
    for (variant, min) in &responsive {
        if context.viewport_width >= *min {
            apply(&mut out, variant.as_ref(), context);
        }
    }
    if portrait.is_some() || landscape.is_some() {
        reads.viewport = true;
        let tall = context.viewport_height > context.viewport_width;
        apply(
            &mut out,
            if tall {
                portrait.as_ref()
            } else {
                landscape.as_ref()
            },
            context,
        );
    }
    if pointer_coarse.is_some()
        || pointer_fine.is_some()
        || motion_reduce.is_some()
        || motion_safe.is_some()
    {
        reads.viewport = true;
        apply(
            &mut out,
            if environment.pointer_coarse {
                pointer_coarse.as_ref()
            } else {
                pointer_fine.as_ref()
            },
            context,
        );
        apply(
            &mut out,
            if environment.reduced_motion {
                motion_reduce.as_ref()
            } else {
                motion_safe.as_ref()
            },
            context,
        );
    }
    let right_to_left = is_rtl(&out, context);
    apply(
        &mut out,
        if right_to_left {
            rtl.as_ref()
        } else {
            ltr.as_ref()
        },
        context,
    );
    // A wrapper variant's own `rtl`/`ltr` (`md:rtl:…`, or a class's one-way logical value).
    let (nested_rtl, nested_ltr) = (out.remove(&StyleKey::Rtl), out.remove(&StyleKey::Ltr));
    apply(
        &mut out,
        if right_to_left {
            nested_rtl.as_ref()
        } else {
            nested_ltr.as_ref()
        },
        context,
    );
    if let Some(StyleValue::Style(dark)) = &dark
        && color_scheme(theme) == ColorScheme::Dark
    {
        merge_styles(&mut out, dark);
        out = fold(out, theme, context, reads);
    }
    if contrast_more.is_some() || forced.is_some() || not_forced.is_some() {
        reads.viewport = true;
        if environment.high_contrast {
            apply(&mut out, contrast_more.as_ref(), context);
        }
        apply(
            &mut out,
            if environment.forced_colors {
                forced.as_ref()
            } else {
                not_forced.as_ref()
            },
            context,
        );
    }
    resolve_logical(&mut out, right_to_left);
    out
}

fn viewport_base(unit: Unit, context: &VariantContext) -> Option<f64> {
    let (width, height) = (context.viewport_width, context.viewport_height);
    Some(match unit {
        Unit::Vw | Unit::Dvw | Unit::Svw | Unit::Lvw => width,
        Unit::Vh | Unit::Dvh | Unit::Svh | Unit::Lvh => height,
        Unit::Vmin => width.min(height),
        Unit::Vmax => width.max(height),
        _ => return None,
    })
}

fn calc_has_viewport(calc: &Calc) -> bool {
    match calc {
        Calc::Sum(sum) => sum.vw != 0.0 || sum.vh != 0.0 || sum.vmin != 0.0 || sum.vmax != 0.0,
        Calc::Min(items) | Calc::Max(items) | Calc::Clamp(items) => {
            items.iter().any(calc_has_viewport)
        }
    }
}

fn has_viewport(value: &StyleValue) -> bool {
    match value {
        StyleValue::Length(_, unit) => unit.is_viewport(),
        StyleValue::Calc(calc) => calc_has_viewport(calc),
        _ => false,
    }
}

const SIDED: [StyleKey; 3] = [StyleKey::Padding, StyleKey::Margin, StyleKey::BorderWidth];

fn viewport_at(key: StyleKey, value: &StyleValue) -> bool {
    match value {
        StyleValue::Sides(sides) if SIDED.contains(&key) => {
            [&sides.top, &sides.right, &sides.bottom, &sides.left]
                .into_iter()
                .flatten()
                .any(has_viewport)
        }
        value => has_viewport(value),
    }
}

fn calc_resolved(calc: &Calc, context: &VariantContext) -> Calc {
    let width = context.viewport_width;
    let height = context.viewport_height;
    let items = |items: &List<Calc>| {
        items
            .iter()
            .map(|item| calc_resolved(item, context))
            .collect()
    };
    match calc {
        Calc::Sum(sum) => {
            let mut resolved = *sum;
            resolved.px += (sum.vw * width
                + sum.vh * height
                + sum.vmin * width.min(height)
                + sum.vmax * width.max(height))
                / 100.0;
            resolved.vw = 0.0;
            resolved.vh = 0.0;
            resolved.vmin = 0.0;
            resolved.vmax = 0.0;
            Calc::Sum(resolved)
        }
        Calc::Min(list) => Calc::Min(items(list)),
        Calc::Max(list) => Calc::Max(items(list)),
        Calc::Clamp(list) => Calc::Clamp(items(list)),
    }
}

/// A math expression's px, when nothing in it depends on the box.
fn calc_px(calc: &Calc) -> Option<f64> {
    let all = |items: &List<Calc>| items.iter().map(calc_px).collect::<Option<Vec<f64>>>();
    match calc {
        Calc::Sum(sum) => (sum.percent == 0.0).then_some(sum.px),
        Calc::Min(items) => all(items)?.into_iter().reduce(f64::min),
        Calc::Max(items) => all(items)?.into_iter().reduce(f64::max),
        Calc::Clamp(items) => match all(items)?.as_slice() {
            [min, value, max] => Some(min.max(value.min(*max))),
            _ => None,
        },
    }
}

fn viewport_value(
    value: &StyleValue,
    context: &VariantContext,
    reads: &mut Reads,
) -> Option<StyleValue> {
    match value {
        StyleValue::Length(number, unit) => {
            let base = viewport_base(*unit, context)?;
            reads.viewport = true;
            Some(StyleValue::Number(number * base / 100.0))
        }
        StyleValue::Calc(calc) if calc_has_viewport(calc) => {
            reads.viewport = true;
            let resolved = calc_resolved(calc, context);
            Some(calc_px(&resolved).map_or_else(|| StyleValue::calc(resolved), StyleValue::Number))
        }
        _ => None,
    }
}

/// Viewport units become px for the window the tree renders for.
fn resolve_viewport_units(style: &Style, context: &VariantContext, reads: &mut Reads) -> Style {
    let mut out = style.clone();
    for (key, value) in style.iter() {
        let next = match value {
            StyleValue::Sides(sides) if SIDED.contains(&key) => {
                let mut resolved = sides.get().clone();
                let mut changed = false;
                for side in [
                    &mut resolved.top,
                    &mut resolved.right,
                    &mut resolved.bottom,
                    &mut resolved.left,
                ] {
                    if let Some(next) = side
                        .as_ref()
                        .and_then(|value| viewport_value(value, context, reads))
                    {
                        *side = Some(next);
                        changed = true;
                    }
                }
                changed.then(|| StyleValue::Sides(Shared::new(resolved)))
            }
            value => viewport_value(value, context, reads),
        };
        if let Some(next) = next {
            out.set(key, next);
        }
    }
    out
}
