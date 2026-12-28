//! CSS math (`calc()`, `min()`, `max()`, `clamp()`, `round()`, `mod()`, `rem()`, trigonometry,
//! `pow()`, `sqrt()`, `hypot()`, `log()`, `exp()`, `abs()`, `sign()`, `pi`, `e`, `infinity`) and
//! units. A length keeps what only the box or the window resolves (a percentage, viewport units)
//! as a sum native resolves; everything else computes here, as Chrome computes it.
use super::CssContext;
use crate::{Calc, CalcSum, List, js_number};

/// An infinite calculation is the largest value its context holds (CSS leaves it to the engine).
pub(crate) const LARGEST: f64 = 2_147_483_647.0;

/// A math value in its canonical unit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Quantity {
    Number(f64),
    /// Degrees.
    Angle(f64),
    /// Milliseconds.
    Time(f64),
    /// A length: px plus what the box and window resolve.
    Length(Expr),
}

/// A length expression: a sum, or the comparison functions over sums.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    Sum(CalcSum),
    Min(Vec<Expr>),
    Max(Vec<Expr>),
    Clamp(Box<[Expr; 3]>),
}

impl Expr {
    pub fn px(value: f64) -> Expr {
        Expr::Sum(CalcSum {
            px: value,
            ..CalcSum::default()
        })
    }

    pub fn percent(value: f64) -> Expr {
        Expr::Sum(CalcSum {
            percent: value,
            ..CalcSum::default()
        })
    }

    /// The px of a sum with nothing else in it.
    pub fn as_px(&self) -> Option<f64> {
        match self {
            Expr::Sum(sum) if only_px(sum) => Some(sum.px),
            _ => None,
        }
    }

    /// The sum, when it is one.
    pub fn as_sum(&self) -> Option<&CalcSum> {
        match self {
            Expr::Sum(sum) => Some(sum),
            _ => None,
        }
    }

    fn scale(&self, by: f64) -> Option<Expr> {
        match self {
            Expr::Sum(sum) => Some(Expr::Sum(scaled(sum, by))),
            Expr::Min(items) | Expr::Max(items) => {
                let items: Option<Vec<_>> = items.iter().map(|item| item.scale(by)).collect();
                let items = items?;
                // A negative factor turns a minimum into a maximum.
                Some(match (self, by < 0.0) {
                    (Expr::Min(_), false) | (Expr::Max(_), true) => Expr::Min(items),
                    _ => Expr::Max(items),
                })
            }
            Expr::Clamp(_) => (by == 1.0).then(|| self.clone()),
        }
    }

    pub fn to_calc(&self) -> Calc {
        match self {
            Expr::Sum(sum) => Calc::Sum(*sum),
            Expr::Min(items) => Calc::Min(items.iter().map(Expr::to_calc).collect::<List<_>>()),
            Expr::Max(items) => Calc::Max(items.iter().map(Expr::to_calc).collect::<List<_>>()),
            Expr::Clamp(items) => Calc::Clamp(items.iter().map(Expr::to_calc).collect::<List<_>>()),
        }
    }

    /// Rounded as the reconciler writes math (px to 0.001, percentages to 0.000001).
    pub fn rounded(&self) -> Expr {
        match self {
            Expr::Sum(sum) => Expr::Sum(CalcSum {
                px: round_to(finite(sum.px), 1000.0),
                percent: round_to(finite(sum.percent), 1e6),
                vw: round_to(finite(sum.vw), 1e6),
                vh: round_to(finite(sum.vh), 1e6),
                vmin: round_to(finite(sum.vmin), 1e6),
                vmax: round_to(finite(sum.vmax), 1e6),
            }),
            Expr::Min(items) => Expr::Min(items.iter().map(Expr::rounded).collect()),
            Expr::Max(items) => Expr::Max(items.iter().map(Expr::rounded).collect()),
            Expr::Clamp(items) => Expr::Clamp(Box::new(items.clone().map(|item| item.rounded()))),
        }
    }
}

pub(crate) fn only_px(sum: &CalcSum) -> bool {
    sum.percent == 0.0 && sum.vw == 0.0 && sum.vh == 0.0 && sum.vmin == 0.0 && sum.vmax == 0.0
}

fn scaled(sum: &CalcSum, by: f64) -> CalcSum {
    CalcSum {
        px: sum.px * by,
        percent: sum.percent * by,
        vw: sum.vw * by,
        vh: sum.vh * by,
        vmin: sum.vmin * by,
        vmax: sum.vmax * by,
    }
}

fn added(a: &CalcSum, b: &CalcSum) -> CalcSum {
    CalcSum {
        px: a.px + b.px,
        percent: a.percent + b.percent,
        vw: a.vw + b.vw,
        vh: a.vh + b.vh,
        vmin: a.vmin + b.vmin,
        vmax: a.vmax + b.vmax,
    }
}

/// The terms a sum holds, by kind: comparing sums needs one kind in all.
fn kinds(sum: &CalcSum) -> u8 {
    [sum.px, sum.percent, sum.vw, sum.vh, sum.vmin, sum.vmax]
        .iter()
        .enumerate()
        .fold(0, |bits, (index, value)| {
            if *value != 0.0 {
                bits | 1 << index
            } else {
                bits
            }
        })
}

pub(crate) fn finite(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(-LARGEST, LARGEST)
    }
}

pub(crate) fn round_to(value: f64, scale: f64) -> f64 {
    let rounded = super::color::js_round(value * scale) / scale;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// How a length unit resolves: to px now, or kept for the box or window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Units<'a> {
    pub context: &'a CssContext,
    /// Viewport units stay viewport units (a key native resolves them for); else px of the context.
    pub keep_viewport: bool,
    /// What a percentage is of when it resolves now (font size), else it stays a percentage.
    pub percent_of: Option<f64>,
}

/// px per CSS absolute unit.
fn absolute(unit: &str) -> Option<f64> {
    Some(match unit {
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "in" => 96.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        _ => return None,
    })
}

/// Tarve's line box when no `line-height` says otherwise (the theme's font), for `lh` and `rlh`.
const LINE_HEIGHT: f64 = 1.5;

/// A length of `number` `unit`s.
pub(crate) fn length_of(number: f64, unit: &str, units: &Units) -> Option<CalcSum> {
    let context = units.context;
    let unit = unit.to_ascii_lowercase();
    let px = |px: f64| {
        Some(CalcSum {
            px,
            ..CalcSum::default()
        })
    };
    // `dvh`/`svh`/`lvh` (and `*vw`…): a desktop window has no collapsing toolbars: all are `vh`.
    let viewport = match unit.as_str() {
        "dvw" | "svw" | "lvw" | "vi" | "dvi" | "svi" | "lvi" => "vw",
        "dvh" | "svh" | "lvh" | "vb" | "dvb" | "svb" | "lvb" => "vh",
        "dvmin" | "svmin" | "lvmin" => "vmin",
        "dvmax" | "svmax" | "lvmax" => "vmax",
        other => other,
    };
    match viewport {
        "px" => px(number),
        "rem" => px(number * context.rem),
        "em" => px(number * context.font_size),
        // Without the font's metrics, CSS takes `ch` and `ex` as 0.5em.
        "ch" | "ex" => px(number * context.font_size / 2.0),
        "lh" => px(number
            * context
                .line_height
                .unwrap_or(context.font_size * LINE_HEIGHT)),
        "rlh" => px(number * context.rem * LINE_HEIGHT),
        "vw" | "vh" | "vmin" | "vmax" if !units.keep_viewport => {
            let (width, height) = (context.width, context.height);
            let per = match viewport {
                "vw" => width,
                "vh" => height,
                "vmin" => width.min(height),
                _ => width.max(height),
            } / 100.0;
            px(number * per)
        }
        "vw" => Some(CalcSum {
            vw: number,
            ..CalcSum::default()
        }),
        "vh" => Some(CalcSum {
            vh: number,
            ..CalcSum::default()
        }),
        "vmin" => Some(CalcSum {
            vmin: number,
            ..CalcSum::default()
        }),
        "vmax" => Some(CalcSum {
            vmax: number,
            ..CalcSum::default()
        }),
        other => absolute(other).and_then(|per| px(number * per)),
    }
}

fn angle_of(number: f64, unit: &str) -> Option<f64> {
    Some(match unit {
        "deg" => number,
        "rad" => number.to_degrees(),
        "turn" => number * 360.0,
        "grad" => number * 0.9,
        _ => return None,
    })
}

/// A number token's quantity.
pub(crate) fn quantity(number: f64, unit: &str, units: &Units) -> Option<Quantity> {
    if unit.is_empty() {
        return Some(Quantity::Number(number));
    }
    if unit == "%" {
        return Some(Quantity::Length(match units.percent_of {
            Some(base) => Expr::px(number * base / 100.0),
            None => Expr::percent(number),
        }));
    }
    let lower = unit.to_ascii_lowercase();
    if let Some(degrees) = angle_of(number, &lower) {
        return Some(Quantity::Angle(degrees));
    }
    match lower.as_str() {
        "s" => return Some(Quantity::Time(number * 1000.0)),
        "ms" => return Some(Quantity::Time(number)),
        _ => {}
    }
    length_of(number, unit, units).map(|sum| Quantity::Length(Expr::Sum(sum)))
}

/// Splits a number token (`-1.5e3px`) at `at`: its value, unit and end.
pub(crate) fn number_token(source: &str, at: usize) -> Option<(f64, &str, usize)> {
    let bytes = source.as_bytes();
    let mut end = at;
    if end < bytes.len() && matches!(bytes[end], b'+' | b'-') {
        end += 1;
    }
    let digits = end;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end < bytes.len() && bytes[end] == b'.' && bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
    {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
    } else if end < bytes.len() && bytes[end] == b'.' && end > digits {
        // `1.` is the number 1 and a stray `.`: CSS takes no trailing point.
    }
    if end == digits {
        return None;
    }
    if end < bytes.len()
        && matches!(bytes[end], b'e' | b'E')
        && (bytes.get(end + 1).is_some_and(u8::is_ascii_digit)
            || (bytes.get(end + 1).is_some_and(|b| matches!(b, b'+' | b'-'))
                && bytes.get(end + 2).is_some_and(u8::is_ascii_digit)))
    {
        end += 2;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
    }
    let value: f64 = source[at..end].parse().ok()?;
    let unit_start = end;
    if end < bytes.len() && bytes[end] == b'%' {
        end += 1;
    } else {
        while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
            end += 1;
        }
    }
    Some((value, &source[unit_start..end], end))
}

/// Whether `text` starts with a math function.
pub(crate) fn is_math(text: &str) -> bool {
    math_name(text, 0).is_some()
}

const MATH_FUNCTIONS: &[&str] = &[
    "calc", "min", "max", "clamp", "round", "mod", "rem", "sin", "cos", "tan", "asin", "acos",
    "atan2", "atan", "pow", "sqrt", "hypot", "log", "exp", "abs", "sign",
];

/// The math function whose call starts at `at` (`calc(`), lowercase, and where its arguments start.
fn math_name(source: &str, at: usize) -> Option<(&'static str, usize)> {
    let rest = &source[at..];
    let open = rest.find('(')?;
    let name = &rest[..open];
    let found = MATH_FUNCTIONS
        .iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(name))?;
    Some((found, at + open + 1))
}

struct Parser<'a, 'u> {
    source: &'a str,
    at: usize,
    units: &'u Units<'u>,
}

type Step<T> = Result<T, ()>;

impl Parser<'_, '_> {
    fn space(&mut self) {
        let bytes = self.source.as_bytes();
        while self.at < bytes.len() && bytes[self.at] <= b' ' {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.source.as_bytes().get(self.at).copied()
    }

    fn expect(&mut self, byte: u8) -> Step<()> {
        self.space();
        if self.peek() != Some(byte) {
            return Err(());
        }
        self.at += 1;
        Ok(())
    }

    fn word(&mut self, word: &str) -> bool {
        let rest = &self.source[self.at..];
        if rest.len() >= word.len()
            && rest[..word.len()].eq_ignore_ascii_case(word)
            && !rest[word.len()..]
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'(')
        {
            self.at += word.len();
            return true;
        }
        false
    }

    fn list(&mut self) -> Step<Vec<Quantity>> {
        let mut values = vec![self.sum()?];
        loop {
            self.space();
            if self.peek() != Some(b',') {
                break;
            }
            self.at += 1;
            values.push(self.sum()?);
        }
        self.expect(b')')?;
        Ok(values)
    }

    fn call(&mut self, name: &str) -> Step<Quantity> {
        if name == "clamp" {
            let bound = |parser: &mut Self| -> Step<Option<Quantity>> {
                parser.space();
                if parser.word("none") {
                    return Ok(None);
                }
                parser.sum().map(Some)
            };
            let low = bound(self)?;
            self.expect(b',')?;
            let middle = self.sum()?;
            self.expect(b',')?;
            let high = bound(self)?;
            self.expect(b')')?;
            return clamp(low, middle, high);
        }
        self.space();
        let strategy = if name == "round" {
            let mut found = "nearest";
            for candidate in ["nearest", "up", "down", "to-zero"] {
                let start = self.at;
                if self.word(candidate) {
                    self.space();
                    if self.peek() == Some(b',') {
                        self.at += 1;
                        found = candidate;
                        break;
                    }
                    self.at = start;
                }
            }
            found
        } else {
            ""
        };
        let values = self.list()?;
        let count = |least: usize, most: usize| {
            if values.len() < least || values.len() > most {
                Err(())
            } else {
                Ok(())
            }
        };
        let number = |value: &Quantity| match value {
            Quantity::Number(value) => Ok(*value),
            _ => Err(()),
        };
        match name {
            "calc" => {
                count(1, 1)?;
                Ok(values.into_iter().next().ok_or(())?)
            }
            "min" | "max" => compare(name == "min", values),
            "round" => {
                count(1, 2)?;
                let step = match values.get(1) {
                    Some(step) => step.clone(),
                    None if matches!(values[0], Quantity::Number(_)) => Quantity::Number(1.0),
                    None => return Err(()),
                };
                same(&values[0], &step, |a, b| {
                    let ratio = a / b;
                    let down = ratio.floor() * b;
                    let up = ratio.ceil() * b;
                    match strategy {
                        "up" => up,
                        "down" => down,
                        "to-zero" => ratio.trunc() * b,
                        _ => {
                            if a - down < up - a {
                                down
                            } else {
                                up
                            }
                        }
                    }
                })
            }
            "mod" | "rem" => {
                count(2, 2)?;
                let floor = name == "mod";
                same(&values[0], &values[1], |a, b| {
                    let ratio = a / b;
                    a - b * if floor { ratio.floor() } else { ratio.trunc() }
                })
            }
            "sin" | "cos" | "tan" => {
                count(1, 1)?;
                let radians = match values[0] {
                    Quantity::Number(value) => value,
                    Quantity::Angle(degrees) => degrees.to_radians(),
                    _ => return Err(()),
                };
                Ok(Quantity::Number(match name {
                    "sin" => radians.sin(),
                    "cos" => radians.cos(),
                    _ => radians.tan(),
                }))
            }
            "asin" | "acos" | "atan" => {
                count(1, 1)?;
                let value = number(&values[0])?;
                Ok(Quantity::Angle(
                    match name {
                        "asin" => value.asin(),
                        "acos" => value.acos(),
                        _ => value.atan(),
                    }
                    .to_degrees(),
                ))
            }
            "atan2" => {
                count(2, 2)?;
                let (a, b) = plain_pair(&values[0], &values[1])?;
                Ok(Quantity::Angle(a.atan2(b).to_degrees()))
            }
            "pow" => {
                count(2, 2)?;
                Ok(Quantity::Number(
                    number(&values[0])?.powf(number(&values[1])?),
                ))
            }
            "sqrt" => {
                count(1, 1)?;
                Ok(Quantity::Number(number(&values[0])?.sqrt()))
            }
            "hypot" => {
                let first = values.first().ok_or(())?.clone();
                let mut total = 0.0;
                for value in &values {
                    let (a, _) = plain_pair(value, &first)?;
                    total += a * a;
                }
                rebuild(&first, total.sqrt())
            }
            "log" => {
                count(1, 2)?;
                let value = number(&values[0])?.ln();
                Ok(Quantity::Number(match values.get(1) {
                    Some(base) => value / number(base)?.ln(),
                    None => value,
                }))
            }
            "exp" => {
                count(1, 1)?;
                Ok(Quantity::Number(number(&values[0])?.exp()))
            }
            "abs" => {
                count(1, 1)?;
                let (a, _) = plain_pair(&values[0], &values[0])?;
                rebuild(&values[0], a.abs())
            }
            _ => {
                count(1, 1)?;
                let (a, _) = plain_pair(&values[0], &values[0])?;
                Ok(Quantity::Number(if a == 0.0 { a } else { a.signum() }))
            }
        }
    }

    fn atom(&mut self) -> Step<Quantity> {
        self.space();
        if self.peek() == Some(b'(') {
            self.at += 1;
            let value = self.sum()?;
            self.expect(b')')?;
            return Ok(value);
        }
        if let Some((name, after)) = math_name(self.source, self.at) {
            self.at = after;
            return self.call(name);
        }
        if let Some((number, unit, end)) = number_token(self.source, self.at) {
            self.at = end;
            return quantity(number, unit, self.units).ok_or(());
        }
        let negative = self.peek() == Some(b'-');
        if negative {
            self.at += 1;
        }
        for (word, value) in [
            ("pi", std::f64::consts::PI),
            ("e", std::f64::consts::E),
            ("infinity", f64::INFINITY),
            ("nan", f64::NAN),
        ] {
            if self.word(word) {
                return Ok(Quantity::Number(if negative { -value } else { value }));
            }
        }
        Err(())
    }

    fn product(&mut self) -> Step<Quantity> {
        let mut left = self.atom()?;
        loop {
            self.space();
            let operator = self.peek();
            if !matches!(operator, Some(b'*' | b'/')) {
                return Ok(left);
            }
            self.at += 1;
            let right = self.atom()?;
            left = if operator == Some(b'*') {
                match (&left, &right) {
                    (Quantity::Number(a), other) | (other, Quantity::Number(a)) => {
                        scale(other, *a)?
                    }
                    _ => return Err(()),
                }
            } else {
                match (&left, &right) {
                    (other, Quantity::Number(b)) => scale(other, 1.0 / b)?,
                    (Quantity::Angle(a), Quantity::Angle(b))
                    | (Quantity::Time(a), Quantity::Time(b)) => Quantity::Number(a / b),
                    (Quantity::Length(a), Quantity::Length(b)) => match (a.as_sum(), b.as_sum()) {
                        (Some(a), Some(b))
                            if kinds(a) == kinds(b) && kinds(a).count_ones() <= 1 =>
                        {
                            Quantity::Number(dominant(a) / dominant(b))
                        }
                        _ => return Err(()),
                    },
                    _ => return Err(()),
                }
            };
        }
    }

    fn sum(&mut self) -> Step<Quantity> {
        let mut left = self.product()?;
        loop {
            self.space();
            let operator = self.peek();
            if !matches!(operator, Some(b'+' | b'-')) {
                return Ok(left);
            }
            self.at += 1;
            let mut right = self.product()?;
            if operator == Some(b'-') {
                right = scale(&right, -1.0)?;
            }
            left = add(&left, &right)?;
        }
    }
}

/// The value of a sum with one kind of term (or none).
fn dominant(sum: &CalcSum) -> f64 {
    [sum.px, sum.percent, sum.vw, sum.vh, sum.vmin, sum.vmax]
        .into_iter()
        .find(|value| *value != 0.0)
        .unwrap_or(0.0)
}

fn scale(value: &Quantity, by: f64) -> Step<Quantity> {
    Ok(match value {
        Quantity::Number(value) => Quantity::Number(value * by),
        Quantity::Angle(value) => Quantity::Angle(value * by),
        Quantity::Time(value) => Quantity::Time(value * by),
        Quantity::Length(expr) => Quantity::Length(expr.scale(by).ok_or(())?),
    })
}

fn add(a: &Quantity, b: &Quantity) -> Step<Quantity> {
    Ok(match (a, b) {
        (Quantity::Number(a), Quantity::Number(b)) => Quantity::Number(a + b),
        (Quantity::Angle(a), Quantity::Angle(b)) => Quantity::Angle(a + b),
        (Quantity::Time(a), Quantity::Time(b)) => Quantity::Time(a + b),
        (Quantity::Length(Expr::Sum(a)), Quantity::Length(Expr::Sum(b))) => {
            Quantity::Length(Expr::Sum(added(a, b)))
        }
        _ => return Err(()),
    })
}

/// Two values of one unit as numbers (a length: a sum of one kind of term, the same in both).
fn plain_pair(a: &Quantity, b: &Quantity) -> Step<(f64, f64)> {
    match (a, b) {
        (Quantity::Number(a), Quantity::Number(b))
        | (Quantity::Angle(a), Quantity::Angle(b))
        | (Quantity::Time(a), Quantity::Time(b)) => Ok((*a, *b)),
        (Quantity::Length(Expr::Sum(a)), Quantity::Length(Expr::Sum(b))) => {
            let (ka, kb) = (kinds(a), kinds(b));
            if ka.count_ones() > 1 || kb.count_ones() > 1 || (ka != 0 && kb != 0 && ka != kb) {
                return Err(());
            }
            Ok((dominant(a), dominant(b)))
        }
        _ => Err(()),
    }
}

/// `value` with its number replaced, its unit kept.
fn rebuild(like: &Quantity, value: f64) -> Step<Quantity> {
    Ok(match like {
        Quantity::Number(_) => Quantity::Number(value),
        Quantity::Angle(_) => Quantity::Angle(value),
        Quantity::Time(_) => Quantity::Time(value),
        Quantity::Length(Expr::Sum(sum)) => {
            let mut out = CalcSum::default();
            let slot = match kinds(sum).trailing_zeros() {
                1 => &mut out.percent,
                2 => &mut out.vw,
                3 => &mut out.vh,
                4 => &mut out.vmin,
                5 => &mut out.vmax,
                _ => &mut out.px,
            };
            *slot = value;
            Quantity::Length(Expr::Sum(out))
        }
        Quantity::Length(_) => return Err(()),
    })
}

fn same(a: &Quantity, b: &Quantity, op: impl Fn(f64, f64) -> f64) -> Step<Quantity> {
    let (x, y) = plain_pair(a, b)?;
    let like = if matches!(a, Quantity::Length(Expr::Sum(sum)) if kinds(sum) == 0) {
        b
    } else {
        a
    };
    rebuild(like, op(x, y))
}

/// `min()` / `max()`: computed when its values share one unit, else kept for the box.
fn compare(min: bool, values: Vec<Quantity>) -> Step<Quantity> {
    let pick = |a: f64, b: f64| if min { a.min(b) } else { a.max(b) };
    if values
        .iter()
        .all(|value| matches!(value, Quantity::Length(_)))
    {
        let exprs: Vec<Expr> = values
            .into_iter()
            .map(|value| match value {
                Quantity::Length(expr) => expr,
                _ => unreachable!("checked above"),
            })
            .collect();
        let sums: Option<Vec<&CalcSum>> = exprs.iter().map(Expr::as_sum).collect();
        if let Some(sums) = sums {
            let kind = sums.iter().fold(0, |bits, sum| bits | kinds(sum));
            if kind.count_ones() <= 1 {
                let value = sums
                    .iter()
                    .map(|sum| dominant(sum))
                    .reduce(pick)
                    .ok_or(())?;
                let first = Quantity::Length(Expr::Sum(
                    **sums.iter().find(|sum| kinds(sum) != 0).unwrap_or(&sums[0]),
                ));
                return rebuild(&first, value);
            }
        }
        return Ok(Quantity::Length(if min {
            Expr::Min(exprs)
        } else {
            Expr::Max(exprs)
        }));
    }
    let first = values.first().ok_or(())?.clone();
    let mut out: Option<f64> = None;
    for value in &values {
        let (a, _) = plain_pair(value, &first)?;
        out = Some(out.map_or(a, |current| pick(current, a)));
    }
    rebuild(&first, out.ok_or(())?)
}

fn clamp(low: Option<Quantity>, middle: Quantity, high: Option<Quantity>) -> Step<Quantity> {
    let mut items = vec![&middle];
    items.extend(low.as_ref());
    items.extend(high.as_ref());
    let lengths = items.iter().all(|item| matches!(item, Quantity::Length(_)));
    let one_unit = items.iter().try_fold(0u8, |bits, item| match item {
        Quantity::Length(Expr::Sum(sum)) if kinds(sum).count_ones() <= 1 => Some(bits | kinds(sum)),
        Quantity::Length(_) => None,
        _ => Some(bits),
    });
    if !lengths || one_unit.is_some_and(|bits| bits.count_ones() <= 1) {
        let (value, _) = plain_pair(&middle, &middle)?;
        let low_value = match &low {
            Some(low) => plain_pair(low, &middle)?.0,
            None => f64::NEG_INFINITY,
        };
        let high_value = match &high {
            Some(high) => plain_pair(high, &middle)?.0,
            None => f64::INFINITY,
        };
        let like = items
            .iter()
            .find(|item| !matches!(item, Quantity::Length(Expr::Sum(sum)) if kinds(sum) == 0))
            .copied()
            .unwrap_or(&middle);
        return rebuild(like, low_value.max(value.min(high_value)));
    }
    let expr = |value: Option<Quantity>| match value {
        Some(Quantity::Length(expr)) => Ok(Some(expr)),
        None => Ok(None),
        _ => Err(()),
    };
    let (low, middle, high) = (expr(low)?, expr(Some(middle))?.ok_or(())?, expr(high)?);
    Ok(Quantity::Length(match (low, high) {
        (Some(low), Some(high)) => Expr::Clamp(Box::new([low, middle, high])),
        (Some(low), None) => Expr::Max(vec![low, middle]),
        (None, Some(high)) => Expr::Min(vec![middle, high]),
        (None, None) => middle,
    }))
}

/// The math call starting at `from` (`calc(…)`), or with `whole` the expression filling `source`:
/// its value and where it ends; `None` for math that does not compute (a percentage with an angle,
/// an unknown unit, a malformed call).
pub(crate) fn parse_math(
    source: &str,
    from: usize,
    units: &Units,
    whole: bool,
) -> Option<(Quantity, usize)> {
    let mut parser = Parser {
        source,
        at: from,
        units,
    };
    let value = if whole { parser.sum() } else { parser.atom() }.ok()?;
    if whole {
        parser.space();
        if parser.at != source.len() {
            return None;
        }
    }
    Some((value, parser.at))
}

/// A math expression filling `text`.
pub(crate) fn math(text: &str, units: &Units) -> Option<Quantity> {
    parse_math(text, 0, units, true).map(|(value, _)| value)
}

/// The CSS text of a length expression, as Chrome serializes a computed one.
pub(crate) fn expr_text(expr: &Expr) -> String {
    let mut out = String::new();
    write_expr(&mut out, expr, true);
    out
}

fn write_expr(out: &mut String, expr: &Expr, top: bool) {
    match expr {
        Expr::Sum(sum) => write_sum(out, sum, top),
        Expr::Min(items) | Expr::Max(items) => {
            out.push_str(if matches!(expr, Expr::Min(_)) {
                "min("
            } else {
                "max("
            });
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_expr(out, item, false);
            }
            out.push(')');
        }
        Expr::Clamp(items) => {
            out.push_str("clamp(");
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_expr(out, item, false);
            }
            out.push(')');
        }
    }
}

/// A sum: its terms in a fixed order (percentage first, as Chrome sorts them), one alone bare;
/// several in `calc()` at the top level, bare inside a comparison function.
fn write_sum(out: &mut String, sum: &CalcSum, top: bool) {
    let terms: Vec<(f64, &str)> = [
        (sum.percent, "%"),
        (sum.px, "px"),
        (sum.vw, "vw"),
        (sum.vh, "vh"),
        (sum.vmin, "vmin"),
        (sum.vmax, "vmax"),
    ]
    .into_iter()
    .filter(|(value, _)| *value != 0.0)
    .collect();
    if terms.is_empty() {
        out.push_str("0px");
        return;
    }
    let wrap = terms.len() > 1 && top;
    if wrap {
        out.push_str("calc(");
    }
    for (index, (value, unit)) in terms.iter().enumerate() {
        if index == 0 {
            out.push_str(&js_number(*value));
        } else {
            out.push_str(if *value < 0.0 { " - " } else { " + " });
            out.push_str(&js_number(value.abs()));
        }
        out.push_str(unit);
    }
    if wrap {
        out.push(')');
    }
}

/// A `Calc` back to the evaluator's expression.
pub(crate) fn calc_expr(calc: &Calc) -> Expr {
    match calc {
        Calc::Sum(sum) => Expr::Sum(*sum),
        Calc::Min(items) => Expr::Min(items.iter().map(calc_expr).collect()),
        Calc::Max(items) => Expr::Max(items.iter().map(calc_expr).collect()),
        Calc::Clamp(items) => {
            let mut parts = items.iter().map(calc_expr);
            match (parts.next(), parts.next(), parts.next()) {
                (Some(a), Some(b), Some(c)) => Expr::Clamp(Box::new([a, b, c])),
                _ => Expr::Sum(CalcSum::default()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(text: &str) -> Option<Quantity> {
        let context = CssContext::default();
        math(
            text,
            &Units {
                context: &context,
                keep_viewport: true,
                percent_of: None,
            },
        )
    }

    fn px(text: &str) -> f64 {
        match eval(text) {
            Some(Quantity::Length(expr)) => expr.as_px().unwrap_or(f64::NAN),
            Some(Quantity::Number(value)) => value,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn math_computes_as_chrome() {
        assert!((px("calc(sin(30deg) * 100px + cos(60deg) * 10px)") - 55.0).abs() < 1e-9);
        assert_eq!(px("hypot(3px, 4px)"), 5.0);
        assert_eq!(px("round(2.5px, 1px)"), 3.0);
        assert_eq!(px("round(down, -2.5px, 1px)"), -3.0);
        assert_eq!(px("round(to-zero, -7px, 5px)"), -5.0);
        assert_eq!(px("mod(-7px, 3px)"), 2.0);
        assert_eq!(px("rem(-7px, 3px)"), -1.0);
        assert_eq!(px("calc(abs(-4px) * sign(-3))"), -4.0);
        assert_eq!(px("min(10px, 2rem)"), 10.0);
        assert_eq!(px("clamp(1px, 5px, 3px)"), 3.0);
    }

    #[test]
    fn lengths_keep_what_the_box_resolves() {
        let Some(Quantity::Length(expr)) = eval("calc(100% - 2rem)") else {
            panic!()
        };
        assert_eq!(expr_text(&expr), "calc(100% - 32px)");
        let Some(Quantity::Length(expr)) = eval("min(100% - 2rem, 600px)") else {
            panic!()
        };
        assert_eq!(expr_text(&expr), "min(100% - 32px, 600px)");
        let Some(Quantity::Length(expr)) = eval("clamp(200px, 50%, 50rem)") else {
            panic!()
        };
        assert_eq!(expr_text(&expr), "clamp(200px, 50%, 800px)");
        let Some(Quantity::Length(expr)) = eval("max(50%, 10vw)") else {
            panic!()
        };
        assert_eq!(expr_text(&expr), "max(50%, 10vw)");
        assert_eq!(eval("calc(1px + 1deg)"), None);
    }
}
