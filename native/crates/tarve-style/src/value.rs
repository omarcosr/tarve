//! Typed style values: what a `Style` holds for each key.
use crate::{List, Shared, Style, StyleKey, Text, theme::ThemeColor};
use std::{
    fmt,
    hash::{Hash, Hasher},
};

/// An 8-bit sRGB colour with straight alpha: what native paints (`#rrggbb` / `#rrggbbaa`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba::new(0, 0, 0, 0);
    pub const BLACK: Rgba = Rgba::rgb(0, 0, 0);
    pub const WHITE: Rgba = Rgba::rgb(255, 255, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    /// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, either case.
    pub const fn from_hex(text: &str) -> Option<Rgba> {
        const fn digit(byte: u8) -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            }
        }
        let bytes = text.as_bytes();
        if !matches!(bytes.len(), 4 | 5 | 7 | 9) || bytes[0] != b'#' {
            return None;
        }
        let n = bytes.len() - 1;
        let mut channels = [0u8, 0, 0, 255];
        let mut index = 0;
        while index < n {
            let Some(value) = digit(bytes[1 + index]) else {
                return None;
            };
            match n {
                3 | 4 => channels[index] = value * 17,
                6 | 8 => {
                    let channel = index / 2;
                    channels[channel] = if index % 2 == 0 {
                        value << 4
                    } else {
                        channels[channel] | value
                    };
                }
                _ => return None,
            }
            index += 1;
        }
        Some(Rgba::new(
            channels[0],
            channels[1],
            channels[2],
            channels[3],
        ))
    }

    /// `#rrggbb`, or `#rrggbbaa` when not opaque.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// `#rrggbbaa`, always eight digits (what the reconciler writes for CSS colour functions).
    pub fn to_hex8(self) -> String {
        format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
    }
}

/// The unit of a `StyleValue::Length` (a plain number is px, or unitless for a number key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Unit {
    /// `"20px"`: a px length written as text (`lineHeight`, gradient offsets).
    Px,
    Percent,
    Vw,
    Vh,
    Vmin,
    Vmax,
    Dvw,
    Dvh,
    Svw,
    Svh,
    Lvw,
    Lvh,
    Deg,
    Rad,
    Grad,
    Turn,
}

impl Unit {
    const ALL: [Unit; 16] = [
        Unit::Px,
        Unit::Percent,
        Unit::Vw,
        Unit::Vh,
        Unit::Vmin,
        Unit::Vmax,
        Unit::Dvw,
        Unit::Dvh,
        Unit::Svw,
        Unit::Svh,
        Unit::Lvw,
        Unit::Lvh,
        Unit::Deg,
        Unit::Rad,
        Unit::Grad,
        Unit::Turn,
    ];

    pub const fn suffix(self) -> &'static str {
        match self {
            Unit::Px => "px",
            Unit::Percent => "%",
            Unit::Vw => "vw",
            Unit::Vh => "vh",
            Unit::Vmin => "vmin",
            Unit::Vmax => "vmax",
            Unit::Dvw => "dvw",
            Unit::Dvh => "dvh",
            Unit::Svw => "svw",
            Unit::Svh => "svh",
            Unit::Lvw => "lvw",
            Unit::Lvh => "lvh",
            Unit::Deg => "deg",
            Unit::Rad => "rad",
            Unit::Grad => "grad",
            Unit::Turn => "turn",
        }
    }

    pub fn from_suffix(suffix: &str) -> Option<Unit> {
        Unit::ALL.into_iter().find(|unit| unit.suffix() == suffix)
    }

    /// A viewport unit (resolved against the window).
    pub const fn is_viewport(self) -> bool {
        !matches!(
            self,
            Unit::Px | Unit::Percent | Unit::Deg | Unit::Rad | Unit::Grad | Unit::Turn
        )
    }
}

/// A theme colour token: `var(--primary)`, or `var(--primary)/50` with an opacity in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token {
    pub color: ThemeColor,
    /// Opacity 0–100 (Tailwind's `bg-primary/50`).
    pub alpha: Option<u8>,
}

/// A style value. Kept at 16 bytes: heap parts sit behind one shared pointer, which may point at
/// static data, so equal values are shared, clones are a count and macros build them in statics.
#[derive(Clone, Debug, PartialEq)]
pub enum StyleValue {
    /// JSON `null` inside a structured object.
    Null,
    Bool(bool),
    /// A number: px for a length, else the number itself (`opacity`, `fontWeight`).
    Number(f64),
    /// A dimension or percentage: `"50%"`, `"10vw"`, `"20px"` (a px length written as text).
    Length(f64, Unit),
    /// `"auto"`.
    Auto,
    /// A colour (`#rrggbb` / `#rrggbbaa`).
    Color(Rgba),
    /// A theme colour token (`var(--primary)`).
    Token(Token),
    /// One of an `Enum` key's strings, by its index in the schema's list.
    Keyword(u8),
    /// Any other string.
    Str(Text),
    /// Math native resolves against the box: `calc(100% - 2rem)`, `min(50%, 300px)`.
    Calc(Shared<Calc>),
    /// Per-side insets (`padding`, `margin`, `borderWidth`).
    Sides(Shared<Sides>),
    /// Per-corner radii.
    Corners(Shared<Corners>),
    /// One shadow object.
    Shadow(Shared<Shadow>),
    /// A shadow list.
    Shadows(List<Shadow>),
    Transform(Shared<Transform>),
    Gradient(Shared<Gradient>),
    /// A JSON array.
    List(List<StyleValue>),
    /// A structured object (`transition`, `animation`, `glass`, `borderColors`), in written order.
    Object(List<Field>),
    /// A nested style (`hover`, `focus`, `dark`, `sm`, …).
    Style(Style),
}

const _: () = assert!(std::mem::size_of::<StyleValue>() == 16);

/// One entry of a `StyleValue::Object`.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Field {
    pub name: Text,
    pub value: StyleValue,
}

/// A math expression in canonical units (lengths in px, `em`/`rem` resolved when parsed).
#[derive(Clone, Debug, PartialEq)]
pub enum Calc {
    /// A sum: `calc(100% - 32px)` is `{ px: -32, percent: 100 }`.
    Sum(CalcSum),
    Min(List<Calc>),
    Max(List<Calc>),
    /// `clamp(min, value, max)`: three items.
    Clamp(List<Calc>),
}

/// A sum of a length, a percentage of the box and viewport shares.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CalcSum {
    pub px: f64,
    pub percent: f64,
    pub vw: f64,
    pub vh: f64,
    pub vmin: f64,
    pub vmax: f64,
}

/// Per-side values; an absent side is not written.
#[derive(Clone, Debug, Default, PartialEq, Hash)]
pub struct Sides {
    pub top: Option<StyleValue>,
    pub right: Option<StyleValue>,
    pub bottom: Option<StyleValue>,
    pub left: Option<StyleValue>,
}

/// Per-corner radii; an absent corner is not written.
#[derive(Clone, Debug, Default, PartialEq, Hash)]
pub struct Corners {
    pub top_left: Option<StyleValue>,
    pub top_right: Option<StyleValue>,
    pub bottom_right: Option<StyleValue>,
    pub bottom_left: Option<StyleValue>,
}

/// A box or text shadow: offsets, blur radius and spread in px. Absent fields are not written.
#[derive(Clone, Debug, PartialEq)]
pub struct Shadow {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub blur: Option<f64>,
    pub spread: Option<f64>,
    /// A `Color`, `Token` or `Str`.
    pub color: StyleValue,
    pub inset: Option<bool>,
}

/// Tarve's paint-time transform (the protocol's `Transform` object). Absent fields are not written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transform {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub x_percent: Option<f64>,
    pub y_percent: Option<f64>,
    pub scale: Option<f64>,
    pub scale_x: Option<f64>,
    pub scale_y: Option<f64>,
    pub rotate: Option<f64>,
    pub skew_x: Option<f64>,
    pub skew_y: Option<f64>,
    pub origin_x: Option<f64>,
    pub origin_y: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GradientKind {
    Linear,
    Radial,
    Conic,
}

/// A gradient object (`{ type: "linear", angle, stops }`). Absent fields are not written.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub repeating: Option<bool>,
    /// Linear: CSS degrees.
    pub angle: Option<f64>,
    /// Linear: a side or corner (`"top left"`).
    pub to: Option<Text>,
    /// Radial: `"circle"` or `"ellipse"`.
    pub shape: Option<Text>,
    /// Radial and conic centre.
    pub at: Option<GradientCentre>,
    /// Radial: an extent keyword (`Str`), a length (`Number` / `Length`) or two (`List`).
    pub size: Option<StyleValue>,
    /// Conic: start angle in degrees.
    pub from: Option<f64>,
    pub stops: List<GradientStop>,
}

/// A radial or conic centre: fractions of the box (`Number`) or `Length` px / %.
#[derive(Clone, Debug, Default, PartialEq, Hash)]
pub struct GradientCentre {
    pub x: Option<StyleValue>,
    pub y: Option<StyleValue>,
    pub x_edge: Option<Text>,
    pub y_edge: Option<Text>,
}

/// A colour stop. `bare` stops are written as their colour alone (`"red"`).
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct GradientStop {
    pub color: StyleValue,
    /// A fraction (`Number`) or `Length` px / % / an angle.
    pub offset: Option<StyleValue>,
    pub bare: bool,
}

impl StyleValue {
    /// A string value, shared.
    pub fn str(text: impl Into<String>) -> Self {
        StyleValue::Str(Text::new(text))
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            StyleValue::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            StyleValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The text of a `Str`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            StyleValue::Str(text) => Some(text.as_str()),
            _ => None,
        }
    }

    pub fn as_rgba(&self) -> Option<Rgba> {
        match self {
            StyleValue::Color(color) => Some(*color),
            StyleValue::Str(text) => Rgba::from_hex(text),
            _ => None,
        }
    }

    pub fn as_style(&self) -> Option<&Style> {
        match self {
            StyleValue::Style(style) => Some(style),
            _ => None,
        }
    }

    /// An `Enum` key's string for this value.
    pub fn keyword(&self, key: StyleKey) -> Option<&'static str> {
        match self {
            StyleValue::Keyword(index) => key.values().get(usize::from(*index)).copied(),
            _ => None,
        }
    }

    /// The keyword of `key` named `name`.
    pub fn enum_value(key: StyleKey, name: &str) -> Option<StyleValue> {
        key.keyword(name).map(StyleValue::Keyword)
    }

    pub fn percent(value: f64) -> Self {
        StyleValue::Length(value, Unit::Percent)
    }

    pub fn calc(calc: Calc) -> Self {
        StyleValue::Calc(Shared::new(calc))
    }

    pub fn object(fields: impl IntoIterator<Item = (&'static str, StyleValue)>) -> Self {
        StyleValue::Object(
            fields
                .into_iter()
                .map(|(name, value)| Field {
                    name: Text::new(name),
                    value,
                })
                .collect(),
        )
    }

    /// The field `name` of an `Object`.
    pub fn field(&self, name: &str) -> Option<&StyleValue> {
        match self {
            StyleValue::Object(fields) => fields
                .iter()
                .find(|field| field.name.as_str() == name)
                .map(|field| &field.value),
            _ => None,
        }
    }
}

fn hash_f64<H: Hasher>(value: f64, state: &mut H) {
    // 0.0 and -0.0 are equal, so they hash alike.
    (if value == 0.0 { 0.0f64 } else { value })
        .to_bits()
        .hash(state);
}

fn hash_opt<H: Hasher>(value: Option<f64>, state: &mut H) {
    match value {
        Some(value) => {
            1u8.hash(state);
            hash_f64(value, state);
        }
        None => 0u8.hash(state),
    }
}

impl Hash for StyleValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            StyleValue::Null | StyleValue::Auto => {}
            StyleValue::Bool(value) => value.hash(state),
            StyleValue::Number(value) => hash_f64(*value, state),
            StyleValue::Length(value, unit) => {
                hash_f64(*value, state);
                unit.hash(state);
            }
            StyleValue::Color(color) => color.hash(state),
            StyleValue::Token(token) => token.hash(state),
            StyleValue::Keyword(index) => index.hash(state),
            StyleValue::Str(text) => text.hash(state),
            StyleValue::Calc(calc) => calc.hash(state),
            StyleValue::Sides(sides) => sides.hash(state),
            StyleValue::Corners(corners) => corners.hash(state),
            StyleValue::Shadow(shadow) => shadow.hash(state),
            StyleValue::Shadows(shadows) => shadows.hash(state),
            StyleValue::Transform(transform) => transform.hash(state),
            StyleValue::Gradient(gradient) => gradient.hash(state),
            StyleValue::List(items) => items.hash(state),
            StyleValue::Object(fields) => fields.hash(state),
            StyleValue::Style(style) => style.hash(state),
        }
    }
}

impl Hash for Calc {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Calc::Sum(sum) => sum.hash(state),
            Calc::Min(items) | Calc::Max(items) | Calc::Clamp(items) => items.hash(state),
        }
    }
}

impl Hash for CalcSum {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for value in [
            self.px,
            self.percent,
            self.vw,
            self.vh,
            self.vmin,
            self.vmax,
        ] {
            hash_f64(value, state);
        }
    }
}

impl Hash for Shadow {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for value in [self.x, self.y, self.blur, self.spread] {
            hash_opt(value, state);
        }
        self.color.hash(state);
        self.inset.hash(state);
    }
}

impl Hash for Transform {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for value in self.fields() {
            hash_opt(value, state);
        }
    }
}

impl Hash for Gradient {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.repeating.hash(state);
        hash_opt(self.angle, state);
        self.to.hash(state);
        self.shape.hash(state);
        self.at.hash(state);
        self.size.hash(state);
        hash_opt(self.from, state);
        self.stops.hash(state);
    }
}

impl Transform {
    /// The JSON names of the fields, in `fields` order.
    pub const NAMES: [&'static str; 12] = [
        "x", "y", "xPercent", "yPercent", "scale", "scaleX", "scaleY", "rotate", "skewX", "skewY",
        "originX", "originY",
    ];

    /// Every field, in `NAMES` order.
    pub fn fields(&self) -> [Option<f64>; 12] {
        [
            self.x,
            self.y,
            self.x_percent,
            self.y_percent,
            self.scale,
            self.scale_x,
            self.scale_y,
            self.rotate,
            self.skew_x,
            self.skew_y,
            self.origin_x,
            self.origin_y,
        ]
    }

    /// The field named `name` (a `NAMES` entry), to write.
    pub fn field_mut(&mut self, name: &str) -> Option<&mut Option<f64>> {
        Some(match name {
            "x" => &mut self.x,
            "y" => &mut self.y,
            "xPercent" => &mut self.x_percent,
            "yPercent" => &mut self.y_percent,
            "scale" => &mut self.scale,
            "scaleX" => &mut self.scale_x,
            "scaleY" => &mut self.scale_y,
            "rotate" => &mut self.rotate,
            "skewX" => &mut self.skew_x,
            "skewY" => &mut self.skew_y,
            "originX" => &mut self.origin_x,
            "originY" => &mut self.origin_y,
            _ => return None,
        })
    }
}

/// A number as JavaScript writes it (`Number.prototype.toString`): what the reconciler sends, so
/// CSS text the parser writes matches it byte for byte.
pub fn js_number(value: f64) -> String {
    let mut out = String::new();
    write_js_number(&mut out, value);
    out
}

/// `js_number` into `out`.
pub fn write_js_number(out: &mut String, value: f64) {
    use std::fmt::Write;
    if value.is_nan() {
        out.push_str("NaN");
        return;
    }
    if value.is_infinite() {
        out.push_str(if value > 0.0 { "Infinity" } else { "-Infinity" });
        return;
    }
    if value == 0.0 {
        out.push('0');
        return;
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        let _ = write!(out, "{value:.0}");
        return;
    }
    // The shortest round-trip digits and their exponent, laid out by ECMAScript's rules.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let k = digits.len() as i32;
    let n = exponent.parse::<i32>().unwrap_or(0) + 1;
    if value < 0.0 {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n >= 1 { '+' } else { '-' });
        let _ = write!(out, "{}", (n - 1).abs());
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.suffix())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_as_javascript_does() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-12.0, "-12"),
            (0.1, "0.1"),
            (1.5, "1.5"),
            (33.333333333333336, "33.333333333333336"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (0.000001, "0.000001"),
            (123456789012.5, "123456789012.5"),
            (2147483647.0, "2147483647"),
        ] {
            assert_eq!(js_number(value), text, "{value}");
        }
    }

    #[test]
    fn hex_colours_parse_and_print() {
        assert_eq!(Rgba::from_hex("#fff"), Some(Rgba::WHITE));
        assert_eq!(Rgba::from_hex("#0000"), Some(Rgba::TRANSPARENT));
        assert_eq!(
            Rgba::from_hex("#12345678"),
            Some(Rgba::new(0x12, 0x34, 0x56, 0x78))
        );
        assert_eq!(Rgba::from_hex("#12345"), None);
        assert_eq!(Rgba::from_hex("#"), None);
        assert_eq!(Rgba::new(1, 2, 3, 255).to_hex(), "#010203");
        assert_eq!(Rgba::new(1, 2, 3, 4).to_hex(), "#01020304");
    }
}
