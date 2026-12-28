//! Shadows, gradients, filters and colours of declarations, as the reconciler resolves them for
//! native (packages/core/src/css-shadow.ts, theme.ts `resolveCssLayers`).
use super::color::{self, ColorContext, Interpolation, Mixer};
use super::{split_top_level, words};
use crate::{
    Field, Gradient, GradientCentre, GradientKind, GradientStop, List, Rgba, Shadow, Shared,
    StyleValue, Text, Unit,
};

/// The colour a paint value is: a colour, a theme token (`var(--primary)`), or text the theme or
/// native resolves (a system colour, `currentcolor` inside another colour).
pub(crate) fn color_value(text: &str, dark: bool) -> Result<StyleValue, String> {
    let trimmed = text.trim();
    if let Some(token) = crate::theme::parse_token(trimmed) {
        return Ok(StyleValue::Token(token));
    }
    if trimmed.eq_ignore_ascii_case("currentcolor") {
        return Ok(StyleValue::str("currentColor"));
    }
    // A `var()` the theme does not name stays for whoever declares it, as theme.ts keeps it.
    if trimmed
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("var("))
    {
        return Ok(StyleValue::str(trimmed));
    }
    let context = ColorContext::new(Some(dark));
    match color::css_color(trimmed, &context) {
        Some(color) => Ok(StyleValue::Color(color)),
        None if context.unresolved.get() => Ok(StyleValue::str(trimmed)),
        None => Err(format!("`{trimmed}` is not a colour")),
    }
}

/// A length in a shadow or filter: px, `rem`/`em` and the other units in px, unitless 0.
fn shadow_length(token: &str, units: &super::math::Units) -> Option<f64> {
    let (number, unit, end) = super::math::number_token(token, 0)?;
    if end != token.len() {
        return None;
    }
    if unit.is_empty() {
        return (number == 0.0).then_some(0.0);
    }
    let sum = super::math::length_of(number, unit, units)?;
    super::math::only_px(&sum).then_some(sum.px)
}

/// CSS `box-shadow` (`inset 0 1px 2px rgba(0,0,0,.2), 0 8px 24px #0003`, `none`) or, with
/// `text`, `text-shadow` (one shadow).
pub(crate) fn shadows(
    value: &str,
    text: bool,
    units: &super::math::Units,
) -> Result<Option<StyleValue>, String> {
    if value.trim().eq_ignore_ascii_case("none") {
        return Ok((!text).then(|| StyleValue::Shadows(List::new(Vec::new()))));
    }
    let layers = split_top_level(value, |c| c == ',');
    if text && layers.len() != 1 {
        return Err("textShadow supports a single shadow".into());
    }
    if layers.len() > 8 {
        return Err("box-shadow takes at most 8 shadows".into());
    }
    let mut out = Vec::with_capacity(layers.len());
    for layer in &layers {
        let mut inset = false;
        let mut color = None;
        let mut lengths = Vec::new();
        for token in words(layer) {
            if !text && !inset && token.eq_ignore_ascii_case("inset") {
                inset = true;
                continue;
            }
            if let Some(length) = shadow_length(token, units) {
                lengths.push(length);
                continue;
            }
            if color.is_some() {
                return Err(format!("unexpected `{token}` in a shadow"));
            }
            color = Some(color_value(token, units.context.dark)?);
        }
        if lengths.len() < 2 {
            return Err(format!("a shadow needs x and y offsets: `{layer}`"));
        }
        if lengths.len() > if text { 3 } else { 4 } {
            return Err(format!("too many lengths in a shadow: `{layer}`"));
        }
        let blur = lengths.get(2).copied().unwrap_or(0.0);
        if blur < 0.0 {
            return Err("a shadow's blur cannot be negative".into());
        }
        let color = color.unwrap_or(StyleValue::Color(Rgba::BLACK));
        out.push(if text {
            if blur > 200.0 {
                return Err("textShadow blur is at most 200".into());
            }
            Shadow {
                x: Some(lengths[0]),
                y: Some(lengths[1]),
                blur: (blur != 0.0).then_some(blur),
                spread: None,
                color,
                inset: None,
            }
        } else {
            Shadow {
                x: Some(lengths[0]),
                y: Some(lengths[1]),
                blur: Some(blur),
                spread: Some(lengths.get(3).copied().unwrap_or(0.0)),
                color,
                inset: inset.then_some(true),
            }
        });
    }
    Ok(Some(if text {
        StyleValue::Shadow(Shared::new(out.remove(0)))
    } else {
        StyleValue::Shadows(List::new(out))
    }))
}

/// Whether `value` is a gradient function.
pub(crate) fn is_gradient(value: &str) -> bool {
    let lower = value.trim_start().to_ascii_lowercase();
    let lower = lower.strip_prefix("repeating-").unwrap_or(&lower);
    ["linear-gradient(", "radial-gradient(", "conic-gradient("]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// A gradient offset as native takes it: a fraction, or `Npx`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Offset {
    Fraction(f64),
    Px(f64),
}

impl Offset {
    fn value(self) -> StyleValue {
        match self {
            Offset::Fraction(value) => StyleValue::Number(value),
            Offset::Px(value) => StyleValue::Length(value, Unit::Px),
        }
    }
}

/// `N%` → a fraction; `Npx` stays px; unitless 0.
fn position(token: &str) -> Result<Offset, String> {
    if token == "0" {
        return Ok(Offset::Fraction(0.0));
    }
    let error = || format!("gradient positions must be px or %: `{token}`");
    let (number, unit, end) = super::math::number_token(token, 0).ok_or_else(error)?;
    if end != token.len() {
        return Err(error());
    }
    match unit {
        "%" => Ok(Offset::Fraction(number / 100.0)),
        "px" => Ok(Offset::Px(number)),
        _ => Err(error()),
    }
}

/// A conic stop position: an angle or `N%` → a fraction of a turn; unitless 0.
fn turn(token: &str) -> Result<Offset, String> {
    if token == "0" {
        return Ok(Offset::Fraction(0.0));
    }
    if let Some(percent) = token.strip_suffix('%')
        && let Ok(value) = percent.parse::<f64>()
    {
        return Ok(Offset::Fraction(value / 100.0));
    }
    color::angle(token)
        .map(|degrees| Offset::Fraction(degrees / 360.0))
        .ok_or_else(|| format!("conic gradient positions must be angles or %: `{token}`"))
}

struct Stop {
    color: String,
    offset: Option<Offset>,
}

/// CSS <position> of a radial or conic centre.
fn centre(tokens: &[&str]) -> Result<GradientCentre, String> {
    let invalid = || format!("invalid gradient position: at {}", tokens.join(" "));
    let horizontal = |token: &str| matches!(token, "left" | "right");
    let vertical = |token: &str| matches!(token, "top" | "bottom");
    let keyword = |token: &str| matches!(token, "left" | "right" | "top" | "bottom" | "center");
    let edge = |token: &str| match token {
        "left" | "top" => 0.0,
        "center" => 0.5,
        _ => 1.0,
    };
    let coordinate = |offset: Offset| offset.value();
    let mut x: Option<StyleValue> = None;
    let mut y: Option<StyleValue> = None;
    let mut out = GradientCentre::default();
    if tokens.is_empty() || tokens.len() > 4 {
        return Err(invalid());
    }
    if tokens.len() <= 2 {
        let mut loose = Vec::new();
        for token in tokens {
            if horizontal(token) {
                if x.is_some() {
                    return Err(invalid());
                }
                x = Some(StyleValue::Number(edge(token)));
            } else if vertical(token) {
                if y.is_some() {
                    return Err(invalid());
                }
                y = Some(StyleValue::Number(edge(token)));
            } else if *token == "center" {
                loose.push(StyleValue::Number(0.5));
            } else {
                loose.push(coordinate(position(token)?));
            }
        }
        if tokens.len() == 2 && loose.len() == 2 {
            out.x = Some(loose.remove(0));
            out.y = Some(loose.remove(0));
            return Ok(out);
        }
        if tokens.len() == 2 && loose.len() == 1 && !keyword(tokens[1]) && y.is_some() {
            return Err(invalid());
        }
        let mut loose = loose.into_iter();
        out.x = Some(
            x.or_else(|| loose.next())
                .unwrap_or(StyleValue::Number(0.5)),
        );
        out.y = Some(
            y.or_else(|| loose.next())
                .unwrap_or(StyleValue::Number(0.5)),
        );
        return Ok(out);
    }
    let mut index = 0;
    while index < tokens.len() {
        let word = tokens[index];
        if !keyword(word) {
            return Err(invalid());
        }
        let offset = match tokens.get(index + 1) {
            Some(next) if !keyword(next) => Some(position(next)?),
            _ => None,
        };
        index += if offset.is_some() { 2 } else { 1 };
        if word == "center" {
            if offset.is_some() {
                return Err(invalid());
            }
            if x.is_none() {
                x = Some(StyleValue::Number(0.5));
            } else if y.is_none() {
                y = Some(StyleValue::Number(0.5));
            } else {
                return Err(invalid());
            }
            continue;
        }
        let is_x = horizontal(word);
        if (if is_x { &x } else { &y }).is_some() {
            return Err(invalid());
        }
        let from_end = matches!(word, "right" | "bottom");
        let value = match offset {
            None => StyleValue::Number(edge(word)),
            Some(Offset::Fraction(value)) => {
                StyleValue::Number(if from_end { 1.0 - value } else { value })
            }
            Some(px) => {
                if from_end {
                    if is_x {
                        out.x_edge = Some(Text::new("right"));
                    } else {
                        out.y_edge = Some(Text::new("bottom"));
                    }
                }
                px.value()
            }
        };
        if is_x {
            x = Some(value);
        } else {
            y = Some(value);
        }
    }
    out.x = Some(x.unwrap_or(StyleValue::Number(0.5)));
    out.y = Some(y.unwrap_or(StyleValue::Number(0.5)));
    Ok(out)
}

/// The colour stops of `args`; a transition hint among them (a lone position) goes to `hints`, by
/// the index of the stop after it.
fn stops_of(
    args: &[&str],
    conic: bool,
    hints: &mut Vec<(usize, Offset)>,
) -> Result<Vec<Stop>, String> {
    let mut stops = Vec::new();
    for arg in args {
        let first = arg.chars().next().unwrap_or(' ');
        if !(first.is_ascii_digit() || matches!(first, '.' | '-' | '+')) {
            let mut parts = split_top_level(arg, char::is_whitespace);
            if parts.is_empty() || parts.len() > 3 {
                return Err(format!("invalid colour stop: `{arg}`"));
            }
            let color = parts.remove(0).to_owned();
            if parts.is_empty() {
                stops.push(Stop {
                    color,
                    offset: None,
                });
                continue;
            }
            for part in parts {
                let offset = if conic { turn(part)? } else { position(part)? };
                stops.push(Stop {
                    color: color.clone(),
                    offset: Some(offset),
                });
            }
            continue;
        }
        if stops.is_empty() || hints.iter().any(|(at, _)| *at == stops.len()) {
            return Err(format!(
                "a colour hint goes between two colour stops: `{arg}`"
            ));
        }
        hints.push((stops.len(), if conic { turn(arg)? } else { position(arg)? }));
    }
    if hints.iter().any(|(at, _)| *at == stops.len()) {
        return Err("a colour hint goes between two colour stops".into());
    }
    Ok(stops)
}

/// CSS `linear-gradient(…)`, `radial-gradient(…)`, `conic-gradient(…)` and their `repeating-`
/// forms, as native's gradient object; an interpolation method or transition hints become the
/// sRGB stops that paint them.
pub(crate) fn gradient(value: &str, dark: bool) -> Result<Gradient, String> {
    let trimmed = value.trim();
    let open = trimmed.find('(').ok_or("not a gradient")?;
    if !trimmed.ends_with(')') {
        return Err(format!("unsupported gradient: `{trimmed}`"));
    }
    let name = trimmed[..open].to_ascii_lowercase();
    let (repeating, kind) = match name.strip_prefix("repeating-") {
        Some(rest) => (true, rest.to_owned()),
        None => (false, name.clone()),
    };
    let kind = match kind.as_str() {
        "linear-gradient" => GradientKind::Linear,
        "radial-gradient" => GradientKind::Radial,
        "conic-gradient" => GradientKind::Conic,
        _ => return Err(format!("unsupported gradient: `{trimmed}`")),
    };
    let body = &trimmed[open + 1..trimmed.len() - 1];
    let mut args = split_top_level(body, |c| c == ',');
    let first_text = args
        .first()
        .map(|arg| arg.to_ascii_lowercase())
        .unwrap_or_default();
    let mut first: Vec<&str> = split_top_level(&first_text, char::is_whitespace);
    let mut method = None;
    if let Some(at) = first.iter().position(|word| *word == "in") {
        let end = if first.get(at + 3) == Some(&"hue") {
            at + 4
        } else {
            at + 2
        };
        let read = (end <= first.len() && (at == 0 || end == first.len()))
            .then(|| color::interpolation(&first[at..end].join(" ")))
            .flatten();
        method = Some(read.ok_or_else(|| format!("invalid colour interpolation: `{}`", args[0]))?);
        first.drain(at..end);
        if first.is_empty() {
            args.remove(0);
        }
    }
    let mut out = Gradient {
        kind,
        repeating: repeating.then_some(true),
        angle: None,
        to: None,
        shape: None,
        at: None,
        size: None,
        from: None,
        stops: List::new(Vec::new()),
    };
    let mut hints = Vec::new();
    let header_consumed;
    match kind {
        GradientKind::Conic => {
            if matches!(first.first(), Some(&"from") | Some(&"at")) && !first.is_empty() {
                let at = first.iter().position(|word| *word == "at");
                let before = &first[..at.unwrap_or(first.len())];
                if !before.is_empty() {
                    let degrees = (before.len() == 2 && before[0] == "from")
                        .then(|| {
                            if before[1] == "0" {
                                Some(0.0)
                            } else {
                                color::angle(before[1])
                            }
                        })
                        .flatten()
                        .ok_or_else(|| {
                            format!("invalid conic-gradient angle: `{}`", first.join(" "))
                        })?;
                    if degrees != 0.0 {
                        out.from = Some(degrees);
                    }
                }
                if let Some(at) = at {
                    out.at = Some(centre(&first[at + 1..])?);
                }
                header_consumed = true;
            } else {
                header_consumed = false;
            }
        }
        GradientKind::Linear => {
            if first.len() == 1
                && let Some(degrees) = color::angle(first[0])
            {
                out.angle = Some(degrees);
                header_consumed = true;
            } else if first.first() == Some(&"to") {
                let mut sides: Vec<&str> = first[1..].to_vec();
                sides.sort_by_key(|side| matches!(*side, "left" | "right"));
                let valid = (1..=2).contains(&sides.len())
                    && sides
                        .iter()
                        .all(|side| matches!(*side, "top" | "bottom" | "left" | "right"))
                    && sides
                        .iter()
                        .map(|side| matches!(*side, "top" | "bottom"))
                        .collect::<std::collections::HashSet<_>>()
                        .len()
                        == sides.len();
                if !valid {
                    return Err(format!("invalid gradient direction: `{}`", args[0]));
                }
                out.to = Some(Text::new(sides.join(" ")));
                header_consumed = true;
            } else {
                header_consumed = false;
            }
        }
        GradientKind::Radial => {
            let extent = |word: &str| {
                matches!(
                    word,
                    "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner"
                )
            };
            let length = |word: &str| position(word).is_ok() && word != "0";
            let header = first.iter().any(|word| {
                matches!(*word, "circle" | "ellipse" | "at") || extent(word) || length(word)
            });
            if header {
                let at = first.iter().position(|word| *word == "at");
                let mut shape = None;
                let mut extent_word = None;
                let mut lengths = Vec::new();
                for word in &first[..at.unwrap_or(first.len())] {
                    if matches!(*word, "circle" | "ellipse") {
                        shape = Some(*word);
                    } else if extent(word) {
                        extent_word = Some(*word);
                    } else if length(word) {
                        lengths.push(*word);
                    } else {
                        return Err(format!("unsupported radial-gradient size: `{word}`"));
                    }
                }
                if extent_word.is_some() && !lengths.is_empty() {
                    return Err(
                        "a radial gradient takes an extent keyword or lengths, not both".into(),
                    );
                }
                if lengths.len() > 2 {
                    return Err("too many radial-gradient sizes".into());
                }
                let shape = shape.or(match lengths.len() {
                    1 => Some("circle"),
                    2 => Some("ellipse"),
                    _ => None,
                });
                if shape == Some("circle")
                    && (lengths.len() > 1 || lengths.iter().any(|l| l.ends_with('%')))
                {
                    return Err("a circle takes one px radius".into());
                }
                if shape == Some("ellipse") && lengths.len() == 1 {
                    return Err("an ellipse takes two radii".into());
                }
                let size_of = |word: &str| -> StyleValue {
                    // Sizes stay as written: px or %.
                    super::super::convert::typed_string(
                        crate::StyleKey::Width,
                        word,
                        super::super::convert::Coerce::Loose,
                    )
                    .unwrap_or_else(|| StyleValue::str(word))
                };
                out.shape = shape.map(Text::new);
                out.size = match (extent_word, lengths.as_slice()) {
                    (Some(word), _) => Some(StyleValue::str(word)),
                    (None, [one]) => Some(size_of(one)),
                    (None, [a, b]) => {
                        Some(StyleValue::List(List::new(vec![size_of(a), size_of(b)])))
                    }
                    _ => None,
                };
                if let Some(at) = at {
                    out.at = Some(centre(&first[at + 1..])?);
                }
                header_consumed = true;
            } else {
                header_consumed = false;
            }
        }
    }
    let stop_args = if header_consumed && !args.is_empty() {
        &args[1..]
    } else {
        &args[..]
    };
    let stops = stops_of(stop_args, kind == GradientKind::Conic, &mut hints)?;
    if stops.is_empty() {
        return Err("a gradient needs at least one colour stop".into());
    }
    out.stops = List::new(resolve_stops(
        stops,
        &hints,
        method,
        dark,
        repeating && kind != GradientKind::Conic,
        kind == GradientKind::Radial,
    )?);
    Ok(out)
}

/// The stops native paints: colours resolved, one stop doubled; an interpolation method or hints
/// expanded into the sRGB stops that paint them.
fn resolve_stops(
    mut stops: Vec<Stop>,
    hints: &[(usize, Offset)],
    method: Option<Interpolation>,
    dark: bool,
    repeats: bool,
    radial: bool,
) -> Result<Vec<GradientStop>, String> {
    if method.is_none() && hints.is_empty() {
        let mut out = stops
            .iter()
            .map(|stop| {
                Ok(GradientStop {
                    color: color_value(&stop.color, dark)?,
                    offset: stop.offset.map(Offset::value),
                    bare: false,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        if out.len() == 1 {
            out.push(GradientStop {
                color: out[0].color.clone(),
                offset: None,
                bare: false,
            });
        }
        return Ok(out);
    }
    let context = ColorContext::new(Some(dark));
    let mut colors = stops
        .iter()
        .map(|stop| {
            color::stop_color(&stop.color, &context)
                .ok_or_else(|| format!("`{}` is not a colour", stop.color))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if stops.len() == 1 {
        stops.push(Stop {
            color: stops[0].color.clone(),
            offset: None,
        });
        colors.push(colors[0]);
    }
    interpolated(&stops, &colors, hints, method, repeats, radial, dark)
}

/// No channel strays further than one 8-bit level from the exact colour.
const TOLERANCE: f64 = 1.0 / 255.0;
/// The GPU ramp holds 512 samples: a span is never split below this share of its segment.
const SHORTEST: f64 = 1.0 / 512.0;
const MOST_SPANS: usize = 32;

type Rgbaf = [f64; 4];

fn strays(exact: &Rgbaf, a: &Rgbaf, b: &Rgbaf, share: f64) -> bool {
    if (a[3] * (1.0 - share) + b[3] * share - exact[3]).abs() > TOLERANCE {
        return true;
    }
    (0..3).any(|index| {
        (a[index] * a[3] * (1.0 - share) + b[index] * b[3] * share - exact[index] * exact[3]).abs()
            > TOLERANCE
    })
}

#[allow(clippy::too_many_arguments)]
fn split(
    curve: &dyn Fn(f64) -> Rgbaf,
    t0: f64,
    c0: &Rgbaf,
    t1: f64,
    c1: &Rgbaf,
    middle: &Rgbaf,
    shortest: f64,
    out: &mut Vec<(f64, Rgbaf)>,
) {
    let width = t1 - t0;
    if width / 2.0 < shortest {
        return;
    }
    let quarter = curve(t0 + width / 4.0);
    let three = curve(t0 + width * 3.0 / 4.0);
    if !strays(middle, c0, c1, 0.5)
        && !strays(&quarter, c0, c1, 0.25)
        && !strays(&three, c0, c1, 0.75)
    {
        return;
    }
    split(
        curve,
        t0,
        c0,
        t0 + width / 2.0,
        middle,
        &quarter,
        shortest,
        out,
    );
    out.push((t0 + width / 2.0, *middle));
    split(
        curve,
        t0 + width / 2.0,
        middle,
        t1,
        c1,
        &three,
        shortest,
        out,
    );
}

fn mixer_of(a: &color::Color, b: &color::Color, method: Option<Interpolation>) -> Mixer {
    Mixer::new(
        a,
        b,
        method.unwrap_or(Interpolation {
            space: color::Space::Srgb,
            hue: color::Hue::Shorter,
        }),
    )
}

fn even_spans(curve: &dyn Fn(f64) -> Rgbaf) -> Vec<Rgbaf> {
    let mut points: Vec<Rgbaf> = [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().map(curve).collect();
    let mut spans = 1;
    loop {
        let fits = (0..spans).all(|span| {
            let (c0, c1) = (&points[4 * span], &points[4 * span + 4]);
            !strays(&points[4 * span + 1], c0, c1, 0.25)
                && !strays(&points[4 * span + 2], c0, c1, 0.5)
                && !strays(&points[4 * span + 3], c0, c1, 0.75)
        });
        if fits {
            return points.into_iter().step_by(4).collect();
        }
        if spans * 2 >= MOST_SPANS {
            return points.into_iter().step_by(2).collect();
        }
        let previous = points;
        points = (0..=8 * spans)
            .map(|index| {
                if index % 2 == 0 {
                    previous[index / 2]
                } else {
                    curve(index as f64 / (8 * spans) as f64)
                }
            })
            .collect();
        spans *= 2;
    }
}

fn hex_value(rgba: &Rgbaf) -> StyleValue {
    StyleValue::Color(color::rgba8(*rgba))
}

/// `rgba` as a stop colour: `written` itself when that is the same colour.
fn stop_value(rgba: &Rgbaf, written: &StyleValue) -> StyleValue {
    let exact = color::rgba8(*rgba);
    match written {
        StyleValue::Color(color) if *color == exact => written.clone(),
        _ => StyleValue::Color(exact),
    }
}

fn interpolated(
    stops: &[Stop],
    colors: &[color::Color],
    hints: &[(usize, Offset)],
    method: Option<Interpolation>,
    repeats: bool,
    radial: bool,
    dark: bool,
) -> Result<Vec<GradientStop>, String> {
    let written: Vec<StyleValue> = stops
        .iter()
        .map(|stop| color_value(&stop.color, dark))
        .collect::<Result<_, _>>()?;
    let hint_of = |index: usize| {
        hints
            .iter()
            .find(|(at, _)| *at == index)
            .map(|(_, offset)| *offset)
    };
    let given: Vec<Offset> = stops
        .iter()
        .filter_map(|stop| stop.offset)
        .chain(hints.iter().map(|(_, offset)| *offset))
        .collect();
    let px = given.iter().any(|offset| matches!(offset, Offset::Px(_)));
    let mixed = px
        && (stops.last().is_some_and(|stop| stop.offset.is_none())
            || given
                .iter()
                .any(|offset| matches!(offset, Offset::Fraction(value) if *value != 0.0)));
    let mixers: Vec<Mixer> = (1..stops.len())
        .map(|index| mixer_of(&colors[index - 1], &colors[index], method))
        .collect();
    if mixed {
        if !hints.is_empty() {
            return Err("colour hints need the gradient's positions in one unit, px or %".into());
        }
        let mut ends: Vec<Vec<Rgbaf>> = mixers
            .iter()
            .map(|mixer| even_spans(&|share| color::rgba_of(&mixer.at(share))))
            .collect();
        let mut start = 0;
        for end in 1..stops.len() {
            if stops[end].offset.is_none() && end < stops.len() - 1 {
                continue;
            }
            let spans = ends[start..end]
                .iter()
                .map(|colours| colours.len() - 1)
                .max()
                .unwrap_or(1);
            for index in start..end {
                if ends[index].len() - 1 < spans {
                    ends[index] = (0..=spans)
                        .map(|step| color::rgba_of(&mixers[index].at(step as f64 / spans as f64)))
                        .collect();
                }
            }
            start = end;
        }
        let mut out = Vec::new();
        for (index, stop) in stops.iter().enumerate() {
            let before = index.checked_sub(1).map(|at| &ends[at]);
            let after = ends.get(index);
            if let Some(before) = before {
                for rgba in &before[1..before.len() - 1] {
                    out.push(GradientStop {
                        color: hex_value(rgba),
                        offset: None,
                        bare: false,
                    });
                }
            }
            let mut sides: Vec<StyleValue> = Vec::new();
            if let Some(before) = before {
                sides.push(stop_value(&before[before.len() - 1], &written[index]));
            }
            if let Some(after) = after {
                sides.push(stop_value(&after[0], &written[index]));
            }
            let keep = if sides.len() == 2 && (sides[0] == sides[1] || stop.offset.is_none()) {
                1
            } else {
                sides.len()
            };
            for color in sides.into_iter().take(keep) {
                out.push(GradientStop {
                    color,
                    offset: stop.offset.map(Offset::value),
                    bare: false,
                });
            }
        }
        return Ok(out);
    }
    // Positions fixed up as CSS does: ends at 0 and 1, none going back, the rest spread evenly.
    let value = |offset: Offset| match offset {
        Offset::Fraction(value) | Offset::Px(value) => value,
    };
    let mut at: Vec<Option<f64>> = stops.iter().map(|stop| stop.offset.map(value)).collect();
    let mut hint_at: Vec<Option<f64>> = (0..stops.len())
        .map(|index| hint_of(index).map(value))
        .collect();
    let last = at.len() - 1;
    at[0].get_or_insert(0.0);
    at[last].get_or_insert(1.0);
    let mut largest = f64::NEG_INFINITY;
    for index in 0..at.len() {
        if let Some(hint) = hint_at[index] {
            largest = largest.max(hint);
            hint_at[index] = Some(largest);
        }
        if let Some(position) = at[index] {
            largest = largest.max(position);
            at[index] = Some(largest);
        }
    }
    let mut index = 1;
    while index < at.len() {
        if at[index].is_some() {
            index += 1;
            continue;
        }
        let mut end = index;
        while at[end].is_none() {
            end += 1;
        }
        let start = at[index - 1].unwrap_or(0.0);
        let step = (at[end].unwrap_or(1.0) - start) / (end - index + 1) as f64;
        for (offset, slot) in at[index..end].iter_mut().enumerate() {
            *slot = Some(start + step * (offset + 1) as f64);
        }
        index = end;
    }
    let at: Vec<f64> = at.into_iter().map(|value| value.unwrap_or(0.0)).collect();
    let offset = |value: f64| {
        Some(if px {
            StyleValue::Length(value, Unit::Px)
        } else {
            StyleValue::Number(value)
        })
    };
    let fades = colors.iter().any(|color| color.alpha != colors[0].alpha);
    let finest = if repeats {
        if radial || fades { 2.0 } else { 1.0 }
    } else {
        1.0
    };
    let mut out = vec![GradientStop {
        color: written[0].clone(),
        offset: offset(at[0]),
        bare: false,
    }];
    for index in 1..stops.len() {
        let (start, end, hint) = (at[index - 1], at[index], hint_at[index]);
        let mut color = written[index].clone();
        if end > start && (hint.is_some() || method.is_some()) {
            let share = hint.map_or(0.5, |hint| (hint - start) / (end - start));
            let mixer = &mixers[index - 1];
            let exponent = 0.5f64.ln() / share.ln();
            let curve = |t: f64| color::rgba_of(&mixer.at(t.powf(exponent)));
            let first_rgba = color::rgba_of(&mixer.at(0.0));
            let last_rgba = color::rgba_of(&mixer.at(1.0));
            let shortest = if px {
                SHORTEST.max(finest / (end - start))
            } else {
                SHORTEST
            };
            let mut points = Vec::new();
            if share > 0.0 && share < 1.0 {
                split(
                    &curve,
                    0.0,
                    &first_rgba,
                    1.0,
                    &last_rgba,
                    &curve(0.5),
                    shortest,
                    &mut points,
                );
            }
            let previous = out
                .last()
                .map(|stop| stop.color.clone())
                .unwrap_or(StyleValue::Null);
            let first = stop_value(&first_rgba, &previous);
            color = stop_value(&last_rgba, &color);
            if index == 1 {
                if let Some(stop) = out.last_mut() {
                    stop.color = first.clone();
                }
            } else if first != previous {
                out.push(GradientStop {
                    color: first.clone(),
                    offset: offset(start),
                    bare: false,
                });
            }
            if share <= 0.0 {
                out.push(GradientStop {
                    color: color.clone(),
                    offset: offset(start),
                    bare: false,
                });
            } else if share >= 1.0 {
                out.push(GradientStop {
                    color: first,
                    offset: offset(end),
                    bare: false,
                });
            } else {
                for (t, rgba) in points {
                    out.push(GradientStop {
                        color: hex_value(&rgba),
                        offset: offset(start + t * (end - start)),
                        bare: false,
                    });
                }
            }
        }
        out.push(GradientStop {
            color,
            offset: offset(end),
            bare: false,
        });
    }
    Ok(out)
}

/// A `background` value with layers: the colour or gradient of each (top first).
pub(crate) fn layer_value(layer: &str, dark: bool) -> Result<StyleValue, String> {
    if is_gradient(layer) {
        return gradient(layer, dark).map(|gradient| StyleValue::Gradient(Shared::new(gradient)));
    }
    color_value(layer, dark)
}

/// One filter function.
pub(crate) enum FilterStep {
    Blur(f64),
    DropShadow {
        x: f64,
        y: f64,
        blur: f64,
        color: StyleValue,
    },
    Color(&'static str, f64),
}

impl FilterStep {
    fn kind(&self) -> &'static str {
        match self {
            FilterStep::Blur(_) => "blur",
            FilterStep::DropShadow { .. } => "dropShadow",
            FilterStep::Color(name, _) => name,
        }
    }

    pub fn field(&self) -> Field {
        let value = match self {
            FilterStep::Blur(blur) => StyleValue::Number(*blur),
            FilterStep::DropShadow { x, y, blur, color } => StyleValue::object([
                ("x", StyleValue::Number(*x)),
                ("y", StyleValue::Number(*y)),
                ("blur", StyleValue::Number(*blur)),
                ("color", color.clone()),
            ]),
            FilterStep::Color(_, amount) => StyleValue::Number(*amount),
        };
        Field {
            name: Text::new(self.kind()),
            value,
        }
    }
}

const COLOR_FILTERS: &[(&str, &str)] = &[
    ("grayscale", "grayscale"),
    ("sepia", "sepia"),
    ("saturate", "saturate"),
    ("hue-rotate", "hueRotate"),
    ("invert", "invert"),
    ("brightness", "brightness"),
    ("contrast", "contrast"),
    ("opacity", "opacity"),
];

/// px, or rem/em at the 16 px root size (as the reconciler reads filter lengths).
fn filter_px(value: &str) -> Option<f64> {
    let (number, unit, end) = super::math::number_token(value.trim(), 0)?;
    if end != value.trim().len() {
        return None;
    }
    match unit {
        "" if number == 0.0 => Some(0.0),
        "px" => Some(number),
        "rem" | "em" => Some(number * 16.0),
        _ => None,
    }
}

/// Top-level `name(args)` calls of a function list.
fn calls(value: &str) -> Result<Vec<(String, &str)>, String> {
    let input = value.trim();
    let mut out = Vec::new();
    let mut at = 0;
    while at < input.len() {
        let rest = &input[at..];
        let skipped = rest.len() - rest.trim_start().len();
        at += skipped;
        if at >= input.len() {
            break;
        }
        let open = input[at..]
            .find('(')
            .map(|offset| at + offset)
            .ok_or_else(|| format!("invalid filter: `{value}`"))?;
        let name = input[at..open].trim().to_ascii_lowercase();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
            return Err(format!("invalid filter: `{value}`"));
        }
        let mut depth = 0;
        let mut end = open;
        for (offset, byte) in input[open..].bytes().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            return Err(format!("invalid filter: `{value}`"));
        }
        out.push((name, input[open + 1..end].trim()));
        at = end + 1;
    }
    Ok(out)
}

/// CSS `filter` functions in order.
pub(crate) fn filter_steps(value: &str, dark: bool) -> Result<Vec<FilterStep>, String> {
    if value.trim() == "none" {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (name, args) in calls(value)? {
        if name == "blur" {
            let blur = if args.is_empty() {
                0.0
            } else {
                filter_px(args).ok_or_else(|| format!("blur() needs a px length, got `{args}`"))?
            };
            out.push(FilterStep::Blur(blur));
        } else if name == "drop-shadow" {
            let mut lengths = Vec::new();
            let mut color = StyleValue::str("currentColor");
            for token in split_top_level(args, |c| c.is_whitespace() || c == ',') {
                if let Some(px) = filter_px(token) {
                    lengths.push(px);
                } else if token.eq_ignore_ascii_case("currentcolor") {
                    color = StyleValue::str("currentColor");
                } else {
                    color = color_value(token, dark)?;
                }
            }
            if lengths.len() < 2 {
                return Err(format!(
                    "drop-shadow() needs an x and a y offset, got `{args}`"
                ));
            }
            out.push(FilterStep::DropShadow {
                x: lengths[0],
                y: lengths[1],
                blur: lengths.get(2).copied().unwrap_or(0.0),
                color,
            });
        } else if let Some((_, key)) = COLOR_FILTERS.iter().find(|(css, _)| *css == name) {
            out.push(FilterStep::Color(key, filter_amount(&name, args)?));
        } else {
            return Err(format!(
                "filter supports blur(), drop-shadow() and the colour functions only, got {name}()"
            ));
        }
    }
    Ok(out)
}

fn filter_amount(name: &str, args: &str) -> Result<f64, String> {
    let arg = args.trim();
    if name == "hue-rotate" {
        if arg.is_empty() {
            return Ok(0.0);
        }
        if arg == "0" {
            return Ok(0.0);
        }
        return color::angle(&arg.to_ascii_lowercase())
            .ok_or_else(|| format!("hue-rotate() needs an angle, got `{args}`"));
    }
    if arg.is_empty() {
        return Ok(1.0);
    }
    let error =
        || format!("{name}() needs a number or percentage that is not negative, got `{args}`");
    let unsigned = arg.strip_prefix('+').unwrap_or(arg);
    let (number, unit, end) = super::math::number_token(unsigned, 0).ok_or_else(error)?;
    if end != unsigned.len() || number < 0.0 || unsigned.starts_with('-') {
        return Err(error());
    }
    match unit {
        "" => Ok(number),
        "%" => Ok(number / 100.0),
        _ => Err(error()),
    }
}

/// Native's form of a filter list: `{ blur?, dropShadow? }` where that object says the same, else
/// the list; `None` when no function is left (a zero blur does nothing).
pub(crate) fn native_filter(steps: Vec<FilterStep>) -> Option<StyleValue> {
    let steps: Vec<FilterStep> = steps
        .into_iter()
        .filter(|step| !matches!(step, FilterStep::Blur(blur) if *blur == 0.0))
        .collect();
    let kinds: Vec<&str> = steps.iter().map(FilterStep::kind).collect();
    match kinds.as_slice() {
        [] => None,
        ["blur"] | ["dropShadow"] | ["dropShadow", "blur"] => Some(StyleValue::Object(
            steps.iter().map(FilterStep::field).collect(),
        )),
        _ => Some(StyleValue::List(
            steps
                .iter()
                .map(|step| StyleValue::Object(List::new(vec![step.field()])))
                .collect(),
        )),
    }
}

/// `backdrop-filter` as a plain glass: its leading blurs one blur (their variances added), the
/// rest after it in order; a lone `saturate()` the glass's own `saturate`.
pub(crate) fn backdrop_glass(value: &str, dark: bool) -> Result<Option<StyleValue>, String> {
    let steps = filter_steps(value, dark)?;
    if steps
        .iter()
        .any(|step| matches!(step, FilterStep::DropShadow { .. }))
    {
        return Err(
            "backdrop-filter supports blur() and the colour functions only, got drop-shadow()"
                .into(),
        );
    }
    let lead = steps
        .iter()
        .take_while(|step| matches!(step, FilterStep::Blur(_)))
        .count();
    let variance: f64 = steps[..lead]
        .iter()
        .map(|step| match step {
            FilterStep::Blur(blur) => blur * blur,
            _ => 0.0,
        })
        .sum();
    let rest: Vec<&FilterStep> = steps[lead..]
        .iter()
        .filter(|step| !matches!(step, FilterStep::Blur(blur) if *blur == 0.0))
        .collect();
    let blur = (lead > 0).then(|| variance.sqrt());
    if blur.is_none() && rest.is_empty() {
        return Ok(None);
    }
    let mut fields = vec![Field {
        name: Text::new("blur"),
        value: StyleValue::Number(blur.unwrap_or(0.0)),
    }];
    match rest.as_slice() {
        [FilterStep::Color("saturate", amount)] => fields.push(Field {
            name: Text::new("saturate"),
            value: StyleValue::Number(*amount),
        }),
        [] => {}
        _ => fields.push(Field {
            name: Text::new("filter"),
            value: StyleValue::List(
                rest.iter()
                    .map(|step| StyleValue::Object(List::new(vec![step.field()])))
                    .collect(),
            ),
        }),
    }
    Ok(Some(StyleValue::Object(List::new(fields))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::CssContext;

    #[test]
    fn shadows_read_as_the_reconciler_reads_them() {
        let context = CssContext::default();
        let units = super::super::math::Units {
            context: &context,
            keep_viewport: false,
            percent_of: None,
        };
        let Ok(Some(StyleValue::Shadows(list))) =
            shadows("red 0 0 4px, inset #000 1px 1px", false, &units)
        else {
            panic!()
        };
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].blur, Some(4.0));
        assert_eq!(list[1].inset, Some(true));
        assert!(shadows("1px", false, &units).is_err());
    }

    #[test]
    fn gradients_parse() {
        let gradient = gradient("linear-gradient(90deg, red 0%, blue 100%)", false).unwrap();
        assert_eq!(gradient.angle, Some(90.0));
        assert_eq!(gradient.stops.len(), 2);
        assert_eq!(gradient.stops[1].offset, Some(StyleValue::Number(1.0)));
        let radial = super::gradient(
            "radial-gradient(circle at top, red, transparent 60%)",
            false,
        )
        .unwrap();
        assert_eq!(radial.shape.as_deref(), Some("circle"));
        let mixed = super::gradient("linear-gradient(in oklch, red, blue)", false).unwrap();
        assert!(mixed.stops.len() > 2);
    }
}
