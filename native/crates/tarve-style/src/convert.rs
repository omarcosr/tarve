//! Values from Rust literals, with TSX style objects' rules, and strings made typed for a key.
use crate::{
    Calc, Shared, Style, StyleKey, StyleValue, StyleValueKind, Text, Token, Unit,
    theme::ThemeColor, value::write_js_number,
};

impl From<f64> for StyleValue {
    fn from(value: f64) -> Self {
        StyleValue::Number(value)
    }
}

impl From<f32> for StyleValue {
    fn from(value: f32) -> Self {
        StyleValue::Number(f64::from(value))
    }
}

macro_rules! from_integer {
    ($($ty:ty),*) => {$(
        impl From<$ty> for StyleValue {
            fn from(value: $ty) -> Self {
                StyleValue::Number(value as f64)
            }
        }
    )*};
}
from_integer!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl From<bool> for StyleValue {
    fn from(value: bool) -> Self {
        StyleValue::Bool(value)
    }
}

/// A string, made typed when it is set on a key (`"50%"`, `"auto"`, `"primary"`, an enum name).
impl From<&str> for StyleValue {
    fn from(value: &str) -> Self {
        StyleValue::Str(Text::new(value))
    }
}

impl From<String> for StyleValue {
    fn from(value: String) -> Self {
        StyleValue::Str(Text::new(value))
    }
}

impl From<Text> for StyleValue {
    fn from(value: Text) -> Self {
        StyleValue::Str(value)
    }
}

impl From<Style> for StyleValue {
    fn from(value: Style) -> Self {
        StyleValue::Style(value)
    }
}

impl From<crate::Rgba> for StyleValue {
    fn from(value: crate::Rgba) -> Self {
        StyleValue::Color(value)
    }
}

impl From<Token> for StyleValue {
    fn from(value: Token) -> Self {
        StyleValue::Token(value)
    }
}

impl From<ThemeColor> for StyleValue {
    fn from(color: ThemeColor) -> Self {
        StyleValue::Token(Token { color, alpha: None })
    }
}

impl From<Calc> for StyleValue {
    fn from(value: Calc) -> Self {
        StyleValue::Calc(Shared::new(value))
    }
}

impl<T: Into<StyleValue>> From<Option<T>> for StyleValue {
    fn from(value: Option<T>) -> Self {
        value.map_or(StyleValue::Null, Into::into)
    }
}

/// How a string becomes typed: `Exact` keeps a string whose typed form would write other text
/// (the JSON path, which must give back what it read); `Loose` also takes what TSX style objects
/// and Rust literals mean (`"primary"`, `"#FFF"`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Coerce {
    #[cfg(feature = "json")]
    Exact,
    Loose,
}

impl StyleValue {
    /// The value as `key` holds it: a string becomes the key's typed value where it has one
    /// (`"50%"`, `"auto"`, an enum name, a colour, a theme token); anything else is unchanged.
    pub fn coerce(self, key: StyleKey) -> StyleValue {
        match self {
            StyleValue::Str(text) => {
                typed_string(key, &text, Coerce::Loose).unwrap_or(StyleValue::Str(text))
            }
            other => other,
        }
    }
}

/// CSS's `space-between`, `space-around` and `space-evenly` as Tarve names them.
pub fn short_edge(name: &str) -> Option<&'static str> {
    match name {
        "space-between" => Some("between"),
        "space-around" => Some("around"),
        "space-evenly" => Some("evenly"),
        _ => None,
    }
}

/// `text` typed for `key`, or `None` to keep it a string.
pub(crate) fn typed_string(key: StyleKey, text: &str, mode: Coerce) -> Option<StyleValue> {
    let value = match key.kind() {
        // An `alignContent` TSX style objects write as CSS does (intrinsic-style.ts `edge`).
        StyleValueKind::Enum if key == StyleKey::AlignContent && mode == Coerce::Loose => {
            return key
                .keyword(short_edge(text).unwrap_or(text))
                .map(StyleValue::Keyword);
        }
        StyleValueKind::Enum => return key.keyword(text).map(StyleValue::Keyword),
        StyleValueKind::Length
        | StyleValueKind::Insets
        | StyleValueKind::Paddings
        | StyleValueKind::Margins
        | StyleValueKind::Radius => length_string(text)?,
        StyleValueKind::Color | StyleValueKind::Paint => color_string(text, mode)?,
        StyleValueKind::Mixed => match key {
            StyleKey::LineHeight => {
                dimension(text).filter(|value| matches!(value, StyleValue::Length(_, Unit::Px)))?
            }
            StyleKey::TextDecorationThickness | StyleKey::TextUnderlineOffset => {
                (text == "auto").then_some(StyleValue::Auto)?
            }
            _ => return None,
        },
        _ => return None,
    };
    (mode == Coerce::Loose || writes(key, &value, text)).then_some(value)
}

/// Whether `value` writes `text` back (`written`), without building the text for a colour.
fn writes(key: StyleKey, value: &StyleValue, text: &str) -> bool {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    match value {
        StyleValue::Color(color) => {
            let channels = [color.r, color.g, color.b, color.a];
            let channels = if color.a == 255 {
                &channels[..3]
            } else {
                &channels[..]
            };
            let bytes = text.as_bytes();
            bytes.len() == 1 + 2 * channels.len()
                && bytes[0] == b'#'
                && channels.iter().enumerate().all(|(index, channel)| {
                    bytes[1 + 2 * index] == DIGITS[usize::from(channel >> 4)]
                        && bytes[2 + 2 * index] == DIGITS[usize::from(channel & 15)]
                })
        }
        _ => written(key, value).as_deref() == Some(text),
    }
}

/// `auto`, a dimension or math, as a length key holds it.
fn length_string(text: &str) -> Option<StyleValue> {
    if text == "auto" {
        return Some(StyleValue::Auto);
    }
    if let Some(value) = dimension(text) {
        return Some(value);
    }
    crate::css::parse_calc_text(text).map(StyleValue::from)
}

/// `12.5%`, `10vw`, `20px`.
fn dimension(text: &str) -> Option<StyleValue> {
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .filter(|at| *at > 0)?;
    let (number, suffix) = text.split_at(split);
    let unit = Unit::from_suffix(suffix)?;
    let value: f64 = number.parse().ok()?;
    value.is_finite().then_some(StyleValue::Length(value, unit))
}

/// A hex colour or a theme token; `Loose` also takes a bare theme colour name and short hex.
fn color_string(text: &str, mode: Coerce) -> Option<StyleValue> {
    if text.starts_with('#') {
        return crate::Rgba::from_hex(text).map(StyleValue::Color);
    }
    if let Some(token) = crate::theme::parse_token(text) {
        return Some(StyleValue::Token(token));
    }
    if mode == Coerce::Loose {
        // A theme colour's name wins over the deprecated CSS system colour of the same name
        // (`background`, `scrollbar`).
        return ThemeColor::from_name(text).map(StyleValue::from);
    }
    None
}

impl StyleValue {
    /// The text a string value is written as under `key` (the string its JSON holds), `None` for a
    /// value that is no string.
    pub fn text(&self, key: StyleKey) -> Option<String> {
        written(key, self)
    }
}

/// The JSON text a typed string value writes (`None` for a value that is no string).
pub(crate) fn written(key: StyleKey, value: &StyleValue) -> Option<String> {
    let mut out = String::new();
    match value {
        StyleValue::Keyword(_) => return value.keyword(key).map(str::to_owned),
        StyleValue::Auto => out.push_str("auto"),
        StyleValue::Length(number, unit) => {
            write_js_number(&mut out, *number);
            out.push_str(unit.suffix());
        }
        StyleValue::Color(color) => out = color.to_hex(),
        StyleValue::Token(token) => out = crate::theme::token_text(*token),
        StyleValue::Calc(calc) => out = crate::css::calc_text(calc),
        StyleValue::Str(text) => out.push_str(text),
        _ => return None,
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_take_the_key_typed_form() {
        assert_eq!(
            StyleValue::from("50%").coerce(StyleKey::Width),
            StyleValue::Length(50.0, Unit::Percent)
        );
        assert_eq!(
            StyleValue::from("auto").coerce(StyleKey::Margin),
            StyleValue::Auto
        );
        assert_eq!(
            StyleValue::from("center").coerce(StyleKey::Align),
            StyleValue::Keyword(1)
        );
        assert_eq!(
            StyleValue::from("primary").coerce(StyleKey::Background),
            StyleValue::from(ThemeColor::Primary)
        );
        assert_eq!(
            StyleValue::from("#FFF").coerce(StyleKey::Foreground),
            StyleValue::Color(crate::Rgba::WHITE)
        );
        assert_eq!(
            StyleValue::from("Inter").coerce(StyleKey::FontFamily),
            StyleValue::from("Inter")
        );
    }

    #[cfg(feature = "json")]
    #[test]
    fn exact_strings_take_the_typed_form_that_writes_them_back() {
        assert_eq!(
            typed_string(StyleKey::Foreground, "#FFF", Coerce::Exact),
            None,
            "exact keeps text it would not write back"
        );
        assert_eq!(
            typed_string(StyleKey::LineHeight, "20px", Coerce::Exact),
            Some(StyleValue::Length(20.0, Unit::Px))
        );
    }
}
