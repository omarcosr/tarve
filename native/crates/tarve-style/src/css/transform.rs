//! `transform`, `translate`, `rotate`, `scale` and `transform-origin` as Tarve's transform object
//! (translate, rotate, skew, scale about the box's origin) or, for a list out of that order, its
//! matrix (css.ts `composeTransform`).
use super::{CssContext, words};
use crate::{StyleValue, Transform};

type Matrix = [f64; 6];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn multiply(m: &Matrix, n: &Matrix) -> Matrix {
    [
        m[0] * n[0] + m[2] * n[1],
        m[1] * n[0] + m[3] * n[1],
        m[0] * n[2] + m[2] * n[3],
        m[1] * n[2] + m[3] * n[3],
        m[0] * n[4] + m[2] * n[5] + m[4],
        m[1] * n[4] + m[3] * n[5] + m[5],
    ]
}

fn about(matrix: &Matrix, x: f64, y: f64) -> Matrix {
    multiply(
        &multiply(&[1.0, 0.0, 0.0, 1.0, x, y], matrix),
        &[1.0, 0.0, 0.0, 1.0, -x, -y],
    )
}

fn rotation(degrees: f64) -> Matrix {
    let angle = degrees.to_radians();
    [
        angle.cos(),
        angle.sin(),
        -angle.sin(),
        angle.cos(),
        0.0,
        0.0,
    ]
}

/// What a box's transform is made of, as written.
#[derive(Clone, Debug, Default)]
pub(crate) struct TransformParts {
    pub translate: Option<String>,
    pub rotate: Option<String>,
    pub scale: Option<String>,
    pub transform: Option<String>,
    pub origin: Option<String>,
}

impl TransformParts {
    fn composes(&self) -> bool {
        self.translate.is_some()
            || self.rotate.is_some()
            || self.scale.is_some()
            || self.origin.is_some()
    }
}

/// px plus a percentage of the box: a length, `50%` or `calc(50% - 12px)`.
pub(crate) fn length_percentage(text: &str, context: &CssContext) -> Option<(f64, f64)> {
    let units = super::math::Units {
        context,
        keep_viewport: false,
        percent_of: None,
    };
    if text == "0" {
        return Some((0.0, 0.0));
    }
    let quantity = match super::math::number_token(text, 0) {
        Some((number, unit, end)) if end == text.len() && !unit.is_empty() => {
            super::math::quantity(number, unit, &units)?
        }
        _ if super::math::is_math(text) => super::math::math(text, &units)?,
        _ => return None,
    };
    match quantity {
        super::math::Quantity::Length(expr) => {
            let sum = expr.rounded();
            let sum = sum.as_sum()?;
            (sum.vw == 0.0 && sum.vh == 0.0 && sum.vmin == 0.0 && sum.vmax == 0.0)
                .then_some((sum.px, sum.percent))
        }
        _ => None,
    }
}

/// An angle in degrees: a unit, or 0.
fn degrees(text: &str) -> Option<f64> {
    let text = text.trim();
    if text == "0" {
        return Some(0.0);
    }
    super::color::angle(&text.to_ascii_lowercase())
}

/// A transform function and its arguments, a nested call kept whole.
fn functions(value: &str) -> Option<Vec<(String, Vec<&str>)>> {
    let mut out = Vec::new();
    let mut rest = value.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let name = rest[..open].trim();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let mut depth = 0;
        let mut close = None;
        for (offset, byte) in rest[open..].bytes().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        let args = &rest[open + 1..close];
        let parts = super::split_top_level(args, |c| c == ',' || c.is_whitespace());
        out.push((name.to_owned(), parts));
        rest = rest[close + 1..].trim_start();
    }
    Some(out)
}

#[derive(Clone, Copy, Debug)]
struct Fields {
    x: f64,
    y: f64,
    x_percent: f64,
    y_percent: f64,
    rotate: f64,
    skew_x: f64,
    skew_y: f64,
    scale_x: f64,
    scale_y: f64,
    origin: Option<(f64, f64)>,
}

impl Default for Fields {
    fn default() -> Self {
        Fields {
            x: 0.0,
            y: 0.0,
            x_percent: 0.0,
            y_percent: 0.0,
            rotate: 0.0,
            skew_x: 0.0,
            skew_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            origin: None,
        }
    }
}

/// Tarve's transform object of `fields`, without the fields that leave the box as it is.
fn record(mut fields: Fields) -> Transform {
    // `scale(0)` hides the box; native inverts the transform and takes no zero.
    if fields.scale_x == 0.0 {
        fields.scale_x = 1e-5;
    }
    if fields.scale_y == 0.0 {
        fields.scale_y = 1e-5;
    }
    let some = |value: f64| (value != 0.0).then_some(value);
    let mut out = Transform {
        x: some(fields.x),
        y: some(fields.y),
        x_percent: some(fields.x_percent),
        y_percent: some(fields.y_percent),
        rotate: some(fields.rotate),
        skew_x: some(fields.skew_x),
        skew_y: some(fields.skew_y),
        ..Transform::default()
    };
    if fields.scale_x == fields.scale_y {
        out.scale = (fields.scale_x != 1.0).then_some(fields.scale_x);
    } else {
        out.scale_x = Some(fields.scale_x);
        out.scale_y = Some(fields.scale_y);
    }
    if let Some((x, y)) = fields.origin {
        out.origin_x = (x != 0.5).then_some(x);
        out.origin_y = (y != 0.5).then_some(y);
    }
    out
}

/// A `transform` list in the order Tarve's object composes (translate, rotate, skew, scale), so it
/// needs no box size; `None` for another order or `matrix()`. With `scaled_moves`, a translation
/// after a scale (no rotation or skew before it) moves by the scaled length, as a style's text
/// composes (theme.ts `parseTransform`).
fn object(value: &str, context: &CssContext, scaled_moves: bool) -> Option<Fields> {
    if value.trim() == "none" {
        return Some(Fields::default());
    }
    let mut out = Fields::default();
    let mut phase = 0;
    let list = functions(value)?;
    if list.is_empty() {
        return None;
    }
    for (name, parts) in list {
        let order = if name.starts_with("translate") {
            0
        } else if name.starts_with("rotate") {
            1
        } else if name.starts_with("skew") {
            2
        } else if name.starts_with("scale") {
            3
        } else {
            return None;
        };
        let turned = out.rotate != 0.0 || out.skew_x != 0.0 || out.skew_y != 0.0;
        if order < phase && (!scaled_moves || order != 0 || turned) {
            return None;
        }
        phase = phase.max(order);
        let arg =
            |index: usize, default: &'static str| parts.get(index).copied().unwrap_or(default);
        let mut shift = |text: &str, horizontal: bool| -> Option<()> {
            let (px, percent) = length_percentage(text, context)?;
            if horizontal {
                out.x += out.scale_x * px;
                out.x_percent += out.scale_x * percent;
            } else {
                out.y += out.scale_y * px;
                out.y_percent += out.scale_y * percent;
            }
            Some(())
        };
        match name.as_str() {
            "translate" | "translate3d" => {
                shift(arg(0, "0"), true)?;
                shift(arg(1, "0"), false)?;
            }
            "translateX" => shift(arg(0, "0"), true)?,
            "translateY" => shift(arg(0, "0"), false)?,
            "rotate" | "rotateZ" => out.rotate += degrees(arg(0, "0"))?,
            "skew" => {
                out.skew_x += degrees(arg(0, "0"))?;
                out.skew_y += degrees(arg(1, "0"))?;
            }
            "skewX" => out.skew_x += degrees(arg(0, "0"))?,
            "skewY" => out.skew_y += degrees(arg(0, "0"))?,
            "scale" => {
                let x = factor(arg(0, "1"))?;
                let y = parts.get(1).map_or(Some(x), |part| factor(part))?;
                out.scale_x *= x;
                out.scale_y *= y;
            }
            "scaleX" => out.scale_x *= factor(arg(0, "1"))?,
            "scaleY" => out.scale_y *= factor(arg(0, "1"))?,
            _ => return None,
        }
    }
    (out.scale_x.is_finite() && out.scale_y.is_finite()).then_some(out)
}

fn factor(text: &str) -> Option<f64> {
    let value: f64 = text.parse().ok()?;
    value.is_finite().then_some(value)
}

/// A `transform` list as one matrix about the box's top left; percentages are of the box.
fn steps(value: &str, context: &CssContext) -> Option<Matrix> {
    if value.trim() == "none" {
        return Some(IDENTITY);
    }
    let (width, height) = context.box_size.unwrap_or((0.0, 0.0));
    let to_px = |text: &str, axis: f64| {
        length_percentage(text, context).map_or(0.0, |(px, percent)| px + percent * axis / 100.0)
    };
    let to_rad = |text: &str| degrees(text).unwrap_or(0.0).to_radians();
    let mut matrix = IDENTITY;
    for (name, parts) in functions(value)? {
        let arg =
            |index: usize, default: &'static str| parts.get(index).copied().unwrap_or(default);
        let number = |index: usize| arg(index, "1").parse::<f64>().unwrap_or(f64::NAN);
        let step = match name.as_str() {
            "translate" | "translate3d" => [
                1.0,
                0.0,
                0.0,
                1.0,
                to_px(arg(0, "0"), width),
                to_px(arg(1, "0"), height),
            ],
            "translateX" => [1.0, 0.0, 0.0, 1.0, to_px(arg(0, "0"), width), 0.0],
            "translateY" => [1.0, 0.0, 0.0, 1.0, 0.0, to_px(arg(0, "0"), height)],
            "scale" => {
                let x = number(0);
                let y = if parts.len() > 1 { number(1) } else { x };
                [x, 0.0, 0.0, y, 0.0, 0.0]
            }
            "scaleX" => [number(0), 0.0, 0.0, 1.0, 0.0, 0.0],
            "scaleY" => [1.0, 0.0, 0.0, number(0), 0.0, 0.0],
            "rotate" | "rotateZ" => {
                let angle = to_rad(arg(0, "0"));
                [
                    angle.cos(),
                    angle.sin(),
                    -angle.sin(),
                    angle.cos(),
                    0.0,
                    0.0,
                ]
            }
            "skew" => [
                1.0,
                to_rad(arg(1, "0")).tan(),
                to_rad(arg(0, "0")).tan(),
                1.0,
                0.0,
                0.0,
            ],
            "skewX" => [1.0, 0.0, to_rad(arg(0, "0")).tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, to_rad(arg(0, "0")).tan(), 0.0, 1.0, 0.0, 0.0],
            "matrix" => {
                if parts.len() < 6 {
                    return None;
                }
                let values: Vec<f64> = parts[..6]
                    .iter()
                    .map(|part| part.parse().unwrap_or(f64::NAN))
                    .collect();
                [
                    values[0], values[1], values[2], values[3], values[4], values[5],
                ]
            }
            _ => return None,
        };
        matrix = multiply(&matrix, &step);
    }
    Some(matrix)
}

/// `translate: 10px 50%`: px and a percentage of the box on each axis.
pub(crate) fn translate_of(value: &str, context: &CssContext) -> Option<((f64, f64), (f64, f64))> {
    if value == "none" {
        return Some(((0.0, 0.0), (0.0, 0.0)));
    }
    let parts = words(value);
    let x = length_percentage(parts.first()?, context)?;
    let y = match parts.get(1) {
        Some(part) => length_percentage(part, context)?,
        None => (0.0, 0.0),
    };
    let depth_ok = parts.get(2).is_none_or(|part| {
        length_percentage(part, context).is_some_and(|(_, percent)| percent == 0.0)
    });
    (parts.len() <= 3 && depth_ok).then_some((x, y))
}

/// `rotate: 45deg` (`z 45deg`, `0 0 1 45deg`) in degrees; `None` about another axis.
pub(crate) fn rotate_of(value: &str) -> Option<f64> {
    if value == "none" {
        return Some(0.0);
    }
    let parts = words(value);
    let at = parts.iter().position(|part| {
        *part == "0" || super::color::angle(&part.to_ascii_lowercase()).is_some()
    })?;
    let turn = degrees(parts[at])?;
    let axis: Vec<&str> = parts
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != at)
        .map(|(_, part)| *part)
        .collect();
    if axis.is_empty() || axis == ["z"] {
        return Some(turn);
    }
    let numbers: Option<Vec<f64>> = axis.iter().map(|part| part.parse::<f64>().ok()).collect();
    let numbers = numbers?;
    if numbers.len() != 3 || numbers[0] != 0.0 || numbers[1] != 0.0 || numbers[2] == 0.0 {
        return None;
    }
    Some(numbers[2].signum() * turn)
}

/// `scale: 1.5` or `2 50%`: the x and y factors.
pub(crate) fn scale_of(value: &str) -> Option<(f64, f64)> {
    if value == "none" {
        return Some((1.0, 1.0));
    }
    let factors: Option<Vec<f64>> = words(value)
        .into_iter()
        .map(|part| match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f64>().ok().map(|value| value / 100.0),
            None => part.parse::<f64>().ok(),
        })
        .collect();
    let factors = factors?;
    if factors.is_empty() || factors.len() > 3 {
        return None;
    }
    Some((factors[0], factors.get(1).copied().unwrap_or(factors[0])))
}

/// `transform-origin: right 10px`: on each axis a fraction of the box and px.
pub(crate) fn origin_of(value: &str, context: &CssContext) -> Option<((f64, f64), (f64, f64))> {
    let parts = words(value);
    if parts.len() > 3 {
        return None;
    }
    if let Some(depth) = parts.get(2)
        && length_percentage(depth, context).is_none_or(|(_, percent)| percent != 0.0)
    {
        return None;
    }
    let keyword = |text: &str| -> Option<(char, f64)> {
        Some(match text {
            "left" => ('x', 0.0),
            "right" => ('x', 1.0),
            "top" => ('y', 0.0),
            "bottom" => ('y', 1.0),
            "center" => (' ', 0.5),
            _ => return None,
        })
    };
    let mut first = parts.first().copied().unwrap_or("center");
    let mut second = parts.get(1).copied().unwrap_or("center");
    if keyword(first).is_some_and(|(axis, _)| axis == 'y')
        || keyword(second).is_some_and(|(axis, _)| axis == 'x')
    {
        std::mem::swap(&mut first, &mut second);
    }
    let axis = |text: &str, which: char| -> Option<(f64, f64)> {
        if let Some((axis, at)) = keyword(text) {
            return (axis == ' ' || axis == which).then_some((at, 0.0));
        }
        let (px, percent) = length_percentage(text, context)?;
        Some((percent / 100.0, px))
    };
    Some((axis(first, 'x')?, axis(second, 'y')?))
}

/// The box's transform from its parts as CSS composes them, about its origin: `translate`,
/// `rotate`, `scale`, then `transform`. `Ok(Some(object))` while they commute in Tarve's order,
/// `Ok(None)` for the matrix (in `matrix`), `Err` when nothing valid composes.
pub(crate) enum Composed {
    Object(Transform),
    Matrix(Vec<f64>),
}

pub(crate) fn compose(parts: &TransformParts, context: &CssContext) -> Option<Composed> {
    let ((x, x_percent), (y, y_percent)) = match &parts.translate {
        Some(text) => translate_of(text, context)?,
        None => ((0.0, 0.0), (0.0, 0.0)),
    };
    let rotate = match &parts.rotate {
        Some(text) => rotate_of(text)?,
        None => 0.0,
    };
    let (scale_x, scale_y) = match &parts.scale {
        Some(text) => scale_of(text)?,
        None => (1.0, 1.0),
    };
    let origin = parts
        .origin
        .as_ref()
        .and_then(|text| origin_of(text, context));
    let own = match &parts.transform {
        Some(text) => object(text, context, false),
        None => Some(Fields::default()),
    };
    if !parts.composes() {
        // A transform alone: the object, else the matrix about the box's centre.
        let text = parts.transform.as_deref().unwrap_or("none");
        if let Some(fields) = own {
            return Some(Composed::Object(record(fields)));
        }
        let matrix = steps(text, context)?;
        if !matrix.iter().all(|value| value.is_finite()) {
            return None;
        }
        let (width, height) = context.box_size.unwrap_or((0.0, 0.0));
        return Some(Composed::Matrix(
            about(&matrix, width / 2.0, height / 2.0).to_vec(),
        ));
    }
    let mut fields = None;
    if let Some(own) = own {
        let moves = own.x != 0.0 || own.y != 0.0 || own.x_percent != 0.0 || own.y_percent != 0.0;
        let still = !moves
            && own.rotate == 0.0
            && own.skew_x == 0.0
            && own.skew_y == 0.0
            && own.scale_x == 1.0
            && own.scale_y == 1.0;
        if still {
            fields = Some(Fields {
                x,
                y,
                x_percent,
                y_percent,
                rotate,
                scale_x,
                scale_y,
                ..Fields::default()
            });
        } else if rotate == 0.0 && scale_x == 1.0 && scale_y == 1.0 {
            fields = Some(Fields {
                x: x + own.x,
                y: y + own.y,
                x_percent: x_percent + own.x_percent,
                y_percent: y_percent + own.y_percent,
                origin: None,
                ..own
            });
        } else if !moves && scale_x == scale_y {
            // An even scale commutes with the rest.
            fields = Some(Fields {
                x,
                y,
                x_percent,
                y_percent,
                rotate: rotate + own.rotate,
                scale_x: scale_x * own.scale_x,
                scale_y: scale_y * own.scale_y,
                origin: None,
                ..own
            });
        }
    }
    let box_size = context
        .box_size
        .filter(|(width, height)| *width != 0.0 && *height != 0.0);
    // A length in the origin is a fraction of the box only once its size is known; else it
    // turns about its centre.
    let at = origin.and_then(|((fx, px), (fy, py))| {
        if px == 0.0 && py == 0.0 {
            Some((fx, fy))
        } else {
            box_size.map(|(width, height)| (fx + px / width, fy + py / height))
        }
    });
    if let Some(mut fields) = fields {
        fields.origin = at;
        return Some(Composed::Object(record(fields)));
    }
    let (width, height) = context.box_size.unwrap_or((0.0, 0.0));
    let steps = match &parts.transform {
        Some(text) => steps(text, context)?,
        None => IDENTITY,
    };
    let mut matrix = multiply(
        &[
            1.0,
            0.0,
            0.0,
            1.0,
            x + x_percent * width / 100.0,
            y + y_percent * height / 100.0,
        ],
        &rotation(rotate),
    );
    matrix = multiply(
        &multiply(&matrix, &[scale_x, 0.0, 0.0, scale_y, 0.0, 0.0]),
        &steps,
    );
    matrix = match origin {
        Some(((fx, px), (fy, py))) => about(&matrix, fx * width + px, fy * height + py),
        None => about(&matrix, width / 2.0, height / 2.0),
    };
    matrix
        .iter()
        .all(|value| value.is_finite())
        .then(|| Composed::Matrix(matrix.to_vec()))
}

/// Whether `text` is a transform list this module reads.
pub(crate) fn valid_transform(text: &str, context: &CssContext) -> bool {
    object(text, context, false).is_some()
        || steps(text, context).is_some_and(|m| m.iter().all(|v| v.is_finite()))
}

/// A style's `transform` text as Tarve's object (theme.ts `parseTransform`): `None` for what only
/// a matrix holds.
pub(crate) fn text_object(text: &str) -> Option<Transform> {
    object(text, &CssContext::default(), true).map(record)
}

pub(crate) fn matrix_value(values: Vec<f64>) -> StyleValue {
    StyleValue::List(values.into_iter().map(StyleValue::Number).collect())
}
