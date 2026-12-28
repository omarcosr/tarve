//! CSS declarations to typed style entries, as Chrome computes them (packages/svelte/src/css.ts is
//! the reference for what Tarve takes from each property).
//!
//! Lengths keep what only the box or the window resolves: a percentage, viewport units and math
//! mixing them with px (`calc(100% - 2rem)` is a `Calc` of 100% − 32px), where the property takes
//! them in CSS. `em`, `rem` and the absolute units compute against the `CssContext`.
use crate::{Calc, HostKey, Rgba, Style, StyleKey, StyleValue};
use std::fmt;

pub(crate) mod apply;
pub(crate) mod color;
pub(crate) mod math;
pub(crate) mod paint;
pub(crate) mod suggest;
pub(crate) mod transform;

/// A declaration list's error: where (byte offset and length in the source) and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssError {
    pub offset: usize,
    pub len: usize,
    pub message: String,
}

impl fmt::Display for CssError {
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

impl std::error::Error for CssError {}

/// One typed style entry of a declaration list, by schema key.
#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub key: StyleKey,
    pub value: StyleValue,
}

/// What values resolve against: the viewport for `vw`/`vh` where a key cannot keep viewport units,
/// the font sizes for `em`/`rem`, the line box for `lh`, the colour scheme for `light-dark()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssContext {
    pub width: f64,
    pub height: f64,
    /// The parent's font size: what `font-size` is of, and `em` until the list sets its own.
    pub font_size: f64,
    /// The root's font size (`rem`).
    pub rem: f64,
    /// The element's line box in px (`lh`); 1.5 × the font size without one.
    pub line_height: Option<f64>,
    /// The element's size, when known: `transform-origin` lengths become fractions of it.
    pub box_size: Option<(f64, f64)>,
    /// `light-dark()` takes its dark side.
    pub dark: bool,
}

impl Default for CssContext {
    fn default() -> Self {
        Self {
            width: 1120.0,
            height: 820.0,
            font_size: 16.0,
            rem: 16.0,
            line_height: None,
            box_size: None,
            dark: false,
        }
    }
}

/// `property: value; …` as typed style entries (camelCase schema keys, in schema order),
/// shorthands expanded and later declarations applied over earlier ones, as in one CSS rule. An
/// unknown property, an invalid value or one Tarve has no form for is an error, naming the
/// nearest valid property or keyword. What declarations set in host keys (`content`,
/// `overflow-x`, …) comes with `parse_style` only.
pub fn parse_declarations(source: &str) -> Result<Vec<Declaration>, CssError> {
    parse_declarations_in(source, &CssContext::default())
}

/// `parse_declarations` against `context`.
pub fn parse_declarations_in(
    source: &str,
    context: &CssContext,
) -> Result<Vec<Declaration>, CssError> {
    let (declarations, errors) = parse_declarations_lenient_in(source, context);
    match errors.into_iter().next() {
        Some(error) => Err(error),
        None => Ok(declarations),
    }
}

/// The run-time form: a bad declaration is dropped (and reported) and the rest apply, as a browser
/// does.
pub fn parse_declarations_lenient(source: &str) -> (Vec<Declaration>, Vec<CssError>) {
    parse_declarations_lenient_in(source, &CssContext::default())
}

/// `parse_declarations_lenient` against `context`.
pub fn parse_declarations_lenient_in(
    source: &str,
    context: &CssContext,
) -> (Vec<Declaration>, Vec<CssError>) {
    let (declarations, _, errors) = parse_lenient(source, context);
    (declarations, errors)
}

/// The schema entries, the host keys' (`crate::host`, which only `parse_style` keeps) and the errors.
fn parse_lenient(
    source: &str,
    context: &CssContext,
) -> (Vec<Declaration>, Vec<(HostKey, StyleValue)>, Vec<CssError>) {
    let list = declaration_list(source);
    let mut builder = apply::Builder::new(*context, &list);
    let mut errors = Vec::new();
    for declaration in &list {
        if let Err(message) = builder.apply(&declaration.name, declaration.value) {
            errors.push(CssError {
                offset: declaration.offset,
                len: declaration.len,
                message: format!("{}: {message}", declaration.name),
            });
        }
    }
    let (declarations, host) = builder.finish();
    (declarations, host, errors)
}

/// `parse_declarations` as a `Style`, with the host keys the declarations set (`content`,
/// `overflow-x`, `object-fit`, `display: inline-block`, … : `crate::host`).
pub fn parse_style(source: &str) -> Result<Style, CssError> {
    parse_style_in(source, &CssContext::default())
}

/// `parse_style` against `context`.
pub fn parse_style_in(source: &str, context: &CssContext) -> Result<Style, CssError> {
    let (style, errors) = parse_style_lenient_in(source, context);
    match errors.into_iter().next() {
        Some(error) => Err(error),
        None => Ok(style),
    }
}

/// `parse_declarations_lenient` as a `Style`, with host keys as `parse_style`.
pub fn parse_style_lenient(source: &str) -> (Style, Vec<CssError>) {
    parse_style_lenient_in(source, &CssContext::default())
}

/// `parse_style_lenient` against `context`.
pub fn parse_style_lenient_in(source: &str, context: &CssContext) -> (Style, Vec<CssError>) {
    let (declarations, host, errors) = parse_lenient(source, context);
    let entries = declarations
        .into_iter()
        .map(|declaration| (declaration.key, declaration.value))
        .collect();
    (Style::from_parts(entries, host), errors)
}

/// A CSS colour (CSS Color 4 and 5: hex, names, `rgb()`, `hsl()`, `hwb()`, `lab()`, `lch()`,
/// `oklab()`, `oklch()`, `color()`, relative colours, `color-mix()`), as native paints it. `None`
/// for a malformed colour, and for one that reads where it is painted (a theme token, a system
/// colour, `currentcolor`, `light-dark()` alone), which the theme or `parse_color_in` resolves.
pub fn parse_color(text: &str) -> Option<Rgba> {
    color::css_color(text, &color::ColorContext::new(None))
}

/// Where a colour is painted: what `currentcolor`, the CSS system colours and `light-dark()` read.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColorScope<'a> {
    /// The element's colour; `None` leaves `currentcolor` unresolved.
    pub current: Option<Rgba>,
    /// Whether the scheme is dark. `None` where nothing gives one: as in Chrome's canvas,
    /// `light-dark()` alone is then no colour, inside another colour its light side, and system
    /// colours light.
    pub dark: Option<bool>,
    /// The system's accent and forced palette; `None` leaves system colours unresolved.
    pub system: Option<&'a crate::theme::SystemAppearance>,
}

/// `parse_color` where `scope` gives what a colour reads. A canvas reads as Chrome's does with
/// `ColorScope { current: Some(its element's colour, black without one), dark: None, system:
/// Some(&appearance) }`.
pub fn parse_color_in(text: &str, scope: &ColorScope) -> Option<Rgba> {
    let dark = scope.dark == Some(true);
    let system = scope
        .system
        .map(|appearance| move |which| crate::theme::system_color(which, dark, appearance));
    let mut context = color::ColorContext::new(scope.dark);
    context.current = scope.current;
    context.system = system
        .as_ref()
        .map(|system| system as &dyn Fn(color::System) -> Rgba);
    color::css_color(text, &context)
}

/// A math value as native's JSON writes it (`calc(100% - 32px)`, `min(50%, 300px)`), if `text`
/// is one that mixes what the box or window resolves.
pub fn parse_calc_text(text: &str) -> Option<Calc> {
    if !math::is_math(text) {
        return None;
    }
    let context = CssContext::default();
    let units = math::Units {
        context: &context,
        keep_viewport: true,
        percent_of: None,
    };
    let lower = text.to_ascii_lowercase();
    // Only the units native's JSON writes: px, %, viewport units.
    if [
        "em", "rem", "ch", "ex", "lh", "cm", "mm", "in", "pt", "pc", "q", "deg", "turn", "rad", "s",
    ]
    .iter()
    .any(|unit| has_unit(&lower, unit))
    {
        return None;
    }
    match math::math(text, &units)? {
        math::Quantity::Length(expr) => match &expr {
            math::Expr::Sum(sum) if sum_kinds(sum) <= 1 => None,
            _ => Some(expr.to_calc()),
        },
        _ => None,
    }
}

fn has_unit(text: &str, unit: &str) -> bool {
    text.match_indices(unit).any(|(at, _)| {
        text[..at].ends_with(|c: char| c.is_ascii_digit() || c == '.')
            && !text[at + unit.len()..].starts_with(|c: char| c.is_ascii_alphabetic())
    })
}

fn sum_kinds(sum: &crate::CalcSum) -> u32 {
    [sum.px, sum.percent, sum.vw, sum.vh, sum.vmin, sum.vmax]
        .iter()
        .filter(|value| **value != 0.0)
        .count() as u32
}

/// The CSS text of a math value, as Chrome serializes a computed one.
pub fn calc_text(calc: &Calc) -> String {
    math::expr_text(&math::calc_expr(calc))
}

/// One `name: value` of a declaration list, where it is in the source.
pub(crate) struct RawDeclaration<'a> {
    pub name: String,
    pub value: &'a str,
    pub offset: usize,
    pub len: usize,
}

/// The declarations of `source`: split at `;` outside parentheses, quotes and comments, the name
/// lowercased (a custom property's kept), `!important` dropped.
pub(crate) fn declaration_list(source: &str) -> Vec<RawDeclaration<'_>> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut index = 0;
    let mut push = |from: usize, to: usize| {
        let part = &source[from..to];
        let Some(colon) = part.find(':') else {
            return;
        };
        let written = strip_comments(&part[..colon]);
        let written = written.trim();
        let name = if written.starts_with("--") {
            written.to_owned()
        } else {
            written.to_ascii_lowercase()
        };
        let raw = &part[colon + 1..];
        let mut value = raw.trim();
        if let Some(bang) = value.rfind('!')
            && value[bang + 1..].trim().eq_ignore_ascii_case("important")
        {
            value = value[..bang].trim_end();
        }
        if name.is_empty() || value.is_empty() {
            return;
        }
        let leading = part.len() - part.trim_start().len();
        let trimmed_len = part.trim().len();
        out.push(RawDeclaration {
            name,
            value,
            offset: from + leading,
            len: trimmed_len,
        });
    };
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(open) = quote {
            if byte == b'\\' {
                index += 1;
            } else if byte == open {
                quote = None;
            }
        } else if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            index = source[index + 2..]
                .find("*/")
                .map_or(bytes.len(), |end| index + 2 + end + 1);
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'(' => depth += 1,
                b')' => depth -= 1,
                b';' if depth <= 0 => {
                    push(start, index);
                    start = index + 1;
                }
                _ => {}
            }
        }
        index += 1;
    }
    push(start, bytes.len());
    out
}

fn strip_comments(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("/*") {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("/*") {
        out.push_str(&rest[..open]);
        rest = rest[open + 2..]
            .find("*/")
            .map_or("", |end| &rest[open + 2 + end + 2..]);
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

/// Splits at `separator` outside parentheses and quotes; parts trimmed, empty ones dropped.
pub(crate) fn split_top_level(value: &str, separator: impl Fn(char) -> bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (index, char) in value.char_indices() {
        if let Some(open) = quote {
            if char == open {
                quote = None;
            }
            continue;
        }
        match char {
            '"' | '\'' => quote = Some(char),
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 && separator(char) => {
                let part = value[start..index].trim();
                if !part.is_empty() {
                    parts.push(part);
                }
                start = index + char.len_utf8();
            }
            _ => {}
        }
    }
    let part = value[start..].trim();
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

/// A value's space-separated parts, functions kept whole (`1px solid rgba(0, 0, 0, 0.1)`).
pub(crate) fn words(value: &str) -> Vec<&str> {
    split_top_level(value, char::is_whitespace)
}

/// A comma list's items, functions kept whole; empty items kept (as CSS lists count them).
pub(crate) fn commas(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (index, char) in value.char_indices() {
        match char {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(value[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    out.push(value[start..].trim());
    out
}

#[cfg(test)]
mod tests;
