//! CSS colours to 8-bit sRGB (CSS Color 4 and 5): hex, names, `rgb()`/`hsl()` in both syntaxes,
//! `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`, relative colours, `color-mix()` and
//! `light-dark()`, clipped into sRGB as Chrome paints them (packages/core/src/css-color.ts,
//! css-shadow.ts).
use super::math::number_token;
use super::split_top_level;
use crate::Rgba;
use std::borrow::Cow;
use std::cell::Cell;

type Triple = [f64; 3];

/// A colour in its own space; NaN is a missing component (`none`, the hue of a grey).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Color {
    pub space: Space,
    pub at: Triple,
    pub alpha: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    Srgb,
    SrgbLinear,
    DisplayP3,
    A98Rgb,
    ProphotoRgb,
    Rec2020,
    XyzD65,
    XyzD50,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

impl Space {
    /// `color()`'s spaces by name.
    fn rgb_like(name: &str) -> Option<Space> {
        Some(match name {
            "srgb" => Space::Srgb,
            "srgb-linear" => Space::SrgbLinear,
            "display-p3" => Space::DisplayP3,
            "a98-rgb" => Space::A98Rgb,
            "prophoto-rgb" => Space::ProphotoRgb,
            "rec2020" => Space::Rec2020,
            "xyz" | "xyz-d65" => Space::XyzD65,
            "xyz-d50" => Space::XyzD50,
            _ => return None,
        })
    }

    /// The spaces colours interpolate in, by name.
    fn mix(name: &str) -> Option<Space> {
        Space::rgb_like(name).or(match name {
            "lab" => Some(Space::Lab),
            "lch" => Some(Space::Lch),
            "oklab" => Some(Space::Oklab),
            "oklch" => Some(Space::Oklch),
            "hsl" => Some(Space::Hsl),
            "hwb" => Some(Space::Hwb),
            _ => None,
        })
    }

    /// The index of a polar space's hue.
    fn hue(self) -> Option<usize> {
        match self {
            Space::Lch | Space::Oklch => Some(2),
            Space::Hsl | Space::Hwb => Some(0),
            _ => None,
        }
    }
}

/// Every CSS named colour.
const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff),
    ("antiquewhite", 0xfaebd7),
    ("aqua", 0x00ffff),
    ("aquamarine", 0x7fffd4),
    ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc),
    ("bisque", 0xffe4c4),
    ("black", 0x000000),
    ("blanchedalmond", 0xffebcd),
    ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2),
    ("brown", 0xa52a2a),
    ("burlywood", 0xdeb887),
    ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e),
    ("coral", 0xff7f50),
    ("cornflowerblue", 0x6495ed),
    ("cornsilk", 0xfff8dc),
    ("crimson", 0xdc143c),
    ("cyan", 0x00ffff),
    ("darkblue", 0x00008b),
    ("darkcyan", 0x008b8b),
    ("darkgoldenrod", 0xb8860b),
    ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xa9a9a9),
    ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b),
    ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00),
    ("darkorchid", 0x9932cc),
    ("darkred", 0x8b0000),
    ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b),
    ("darkslategray", 0x2f4f4f),
    ("darkslategrey", 0x2f4f4f),
    ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493),
    ("deepskyblue", 0x00bfff),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff),
    ("firebrick", 0xb22222),
    ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22),
    ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc),
    ("ghostwhite", 0xf8f8ff),
    ("gold", 0xffd700),
    ("goldenrod", 0xdaa520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xadff2f),
    ("grey", 0x808080),
    ("honeydew", 0xf0fff0),
    ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c),
    ("indigo", 0x4b0082),
    ("ivory", 0xfffff0),
    ("khaki", 0xf0e68c),
    ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5),
    ("lawngreen", 0x7cfc00),
    ("lemonchiffon", 0xfffacd),
    ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff),
    ("lightgoldenrodyellow", 0xfafad2),
    ("lightgray", 0xd3d3d3),
    ("lightgreen", 0x90ee90),
    ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1),
    ("lightsalmon", 0xffa07a),
    ("lightseagreen", 0x20b2aa),
    ("lightskyblue", 0x87cefa),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de),
    ("lightyellow", 0xffffe0),
    ("lime", 0x00ff00),
    ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6),
    ("magenta", 0xff00ff),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa),
    ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3),
    ("mediumpurple", 0x9370db),
    ("mediumseagreen", 0x3cb371),
    ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a),
    ("mediumturquoise", 0x48d1cc),
    ("mediumvioletred", 0xc71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa),
    ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5),
    ("navajowhite", 0xffdead),
    ("navy", 0x000080),
    ("oldlace", 0xfdf5e6),
    ("olive", 0x808000),
    ("olivedrab", 0x6b8e23),
    ("orange", 0xffa500),
    ("orangered", 0xff4500),
    ("orchid", 0xda70d6),
    ("palegoldenrod", 0xeee8aa),
    ("palegreen", 0x98fb98),
    ("paleturquoise", 0xafeeee),
    ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5),
    ("peachpuff", 0xffdab9),
    ("peru", 0xcd853f),
    ("pink", 0xffc0cb),
    ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xff0000),
    ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1),
    ("saddlebrown", 0x8b4513),
    ("salmon", 0xfa8072),
    ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee),
    ("sienna", 0xa0522d),
    ("silver", 0xc0c0c0),
    ("skyblue", 0x87ceeb),
    ("slateblue", 0x6a5acd),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xfffafa),
    ("springgreen", 0x00ff7f),
    ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c),
    ("teal", 0x008080),
    ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347),
    ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee),
    ("wheat", 0xf5deb3),
    ("white", 0xffffff),
    ("whitesmoke", 0xf5f5f5),
    ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

/// A CSS system colour as the theme resolves it. A deprecated name is the colour CSS Color 4 maps
/// it to, but `InactiveCaptionText`, which Chrome paints apart from `GrayText`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    AccentColor,
    AccentColorText,
    ActiveText,
    ButtonBorder,
    ButtonFace,
    ButtonText,
    Canvas,
    CanvasText,
    Field,
    FieldText,
    GrayText,
    Highlight,
    HighlightText,
    InactiveCaptionText,
    LinkText,
    Mark,
    MarkText,
    SelectedItem,
    SelectedItemText,
    VisitedText,
}

/// Every CSS system colour name, lowercase and sorted, and the colour it stands for.
const SYSTEM_COLORS: &[(&str, System)] = &[
    ("accentcolor", System::AccentColor),
    ("accentcolortext", System::AccentColorText),
    ("activeborder", System::ButtonBorder),
    ("activecaption", System::Canvas),
    ("activetext", System::ActiveText),
    ("appworkspace", System::Canvas),
    ("background", System::Canvas),
    ("buttonborder", System::ButtonBorder),
    ("buttonface", System::ButtonFace),
    ("buttonhighlight", System::ButtonFace),
    ("buttonshadow", System::ButtonFace),
    ("buttontext", System::ButtonText),
    ("canvas", System::Canvas),
    ("canvastext", System::CanvasText),
    ("captiontext", System::CanvasText),
    ("field", System::Field),
    ("fieldtext", System::FieldText),
    ("graytext", System::GrayText),
    ("highlight", System::Highlight),
    ("highlighttext", System::HighlightText),
    ("inactiveborder", System::ButtonBorder),
    ("inactivecaption", System::Canvas),
    ("inactivecaptiontext", System::InactiveCaptionText),
    ("infobackground", System::Canvas),
    ("infotext", System::CanvasText),
    ("linktext", System::LinkText),
    ("mark", System::Mark),
    ("marktext", System::MarkText),
    ("menu", System::Canvas),
    ("menutext", System::CanvasText),
    ("scrollbar", System::Canvas),
    ("selecteditem", System::SelectedItem),
    ("selecteditemtext", System::SelectedItemText),
    ("threeddarkshadow", System::ButtonBorder),
    ("threedface", System::ButtonFace),
    ("threedhighlight", System::ButtonBorder),
    ("threedlightshadow", System::ButtonBorder),
    ("threedshadow", System::ButtonBorder),
    ("visitedtext", System::VisitedText),
    ("window", System::Canvas),
    ("windowframe", System::ButtonBorder),
    ("windowtext", System::CanvasText),
];

/// The system colour a lowercase `name` names.
pub(crate) fn system_color(name: &str) -> Option<System> {
    let index = SYSTEM_COLORS
        .binary_search_by(|(known, _)| (*known).cmp(name))
        .ok()?;
    Some(SYSTEM_COLORS[index].1)
}

/// The names nearest a misspelt colour come from.
pub(crate) fn color_names() -> impl Iterator<Item = &'static str> {
    NAMED
        .iter()
        .map(|(name, _)| *name)
        .chain(["transparent", "currentcolor"])
}

/// A named colour.
pub(crate) fn named(name: &str) -> Option<Rgba> {
    if name == "transparent" {
        return Some(Rgba::TRANSPARENT);
    }
    let index = NAMED
        .binary_search_by(|(known, _)| (*known).cmp(name))
        .ok()?;
    let value = NAMED[index].1;
    Some(Rgba::rgb(
        (value >> 16) as u8,
        (value >> 8) as u8,
        value as u8,
    ))
}

/// The colour of a theme token (`var(--primary)`).
pub(crate) type Resolve<'a> = &'a dyn Fn(&str) -> Option<Rgba>;

/// What a colour reads besides its own text. A colour that reads what the context does not give
/// (`currentcolor` without `current`, a system colour without `system`, `light-dark()` alone
/// without a scheme) is valid but no colour here, and sets `unresolved`.
pub(crate) struct ColorContext<'a> {
    /// Whether the scheme is dark: the side of `light-dark()`. `None` where nothing gives a scheme,
    /// as in Chrome's canvas: `light-dark()` alone is no colour there, inside another the light side.
    pub dark: Option<bool>,
    /// The element's colour, which `currentcolor` reads.
    pub current: Option<Rgba>,
    pub system: Option<&'a dyn Fn(System) -> Rgba>,
    /// Theme tokens (`var(--primary)`).
    pub token: Option<Resolve<'a>>,
    pub unresolved: Cell<bool>,
}

impl<'a> ColorContext<'a> {
    pub fn new(dark: Option<bool>) -> ColorContext<'a> {
        ColorContext {
            dark,
            current: None,
            system: None,
            token: None,
            unresolved: Cell::new(false),
        }
    }

    /// `given`, or black (any colour checks the rest of the text), noting that the context lacks it.
    fn or_unresolved(&self, given: Option<Rgba>) -> Rgba {
        given.unwrap_or_else(|| {
            self.unresolved.set(true);
            Rgba::BLACK
        })
    }
}

/// JavaScript's `Math.round`: halves go up.
pub(crate) fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

fn byte(value: f64) -> u8 {
    js_round(value.clamp(0.0, 255.0)) as u8
}

/// A CSS colour as 8-bit sRGB: the reconciler's `cssColor`. `None` for a malformed colour, and for
/// a valid one that reads what `context` does not give (then `context.unresolved` is set).
pub(crate) fn css_color(text: &str, context: &ColorContext) -> Option<Rgba> {
    context.unresolved.set(false);
    let trimmed = text.trim();
    if trimmed
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("var("))
    {
        return context.token.and_then(|token| token(trimmed));
    }
    let color = read(&tokens(trimmed)?, context, true)?;
    (!context.unresolved.get()).then_some(color)
}

/// `text` (trimmed) as CSS tokenizes a colour: lowercase, its comments gone, and the parentheses
/// left open at its end closed, as CSS closes them at the end of input. `None` for a `)` that
/// closes nothing.
fn tokens(text: &str) -> Option<Cow<'_, str>> {
    let bytes = text.as_bytes();
    let (mut depth, mut upper) = (0usize, false);
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            b'A'..=b'Z' => upper = true,
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                return closed(uncommented(text)).map(Cow::Owned);
            }
            _ => {}
        }
    }
    if depth == 0 && !upper {
        return Some(Cow::Borrowed(text));
    }
    closed(text.to_ascii_lowercase()).map(Cow::Owned)
}

/// `input` with the parentheses left open at its end closed; `None` for a `)` that closes nothing.
fn closed(mut input: String) -> Option<String> {
    let mut depth = 0usize;
    for byte in input.bytes() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    input.extend(std::iter::repeat_n(')', depth));
    Some(input)
}

/// `text` with each comment a space, trimmed and lowercase.
fn uncommented(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        out.push(' ');
        rest = rest[start + 2..]
            .find("*/")
            .map_or("", |end| &rest[start + end + 4..]);
    }
    out.push_str(rest);
    out.trim().to_ascii_lowercase()
}

/// A colour written in 8-bit sRGB (hex, a name, a keyword, a token, `rgb()`/`hsl()` without
/// `from`): `Some(None)` where it is one of these but malformed or unknown; `None` for a colour
/// function's text.
fn plain(input: &str, context: &ColorContext) -> Option<Option<Rgba>> {
    if input.starts_with('#') {
        return Some(match input.len() {
            4 | 5 | 7 | 9 => Rgba::from_hex(input),
            _ => None,
        });
    }
    if let Some(color) = named(input) {
        return Some(Some(color));
    }
    let Some(open) = input.find('(') else {
        return Some(keyword(input, context));
    };
    let hsl = match &input[..open] {
        "rgb" | "rgba" => false,
        "hsl" | "hsla" => true,
        "var" => return Some(context.token.and_then(|token| token(input))),
        _ => return None,
    };
    let Some(body) = input[open + 1..].strip_suffix(')') else {
        return Some(None);
    };
    let body = body.trim();
    if body
        .strip_prefix("from")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace()))
    {
        return None;
    }
    Some(rgb_or_hsl(hsl, body))
}

/// `currentcolor` or a system colour, as `context` gives it.
fn keyword(input: &str, context: &ColorContext) -> Option<Rgba> {
    if input == "currentcolor" {
        return Some(context.or_unresolved(context.current));
    }
    let system = system_color(input)?;
    Some(context.or_unresolved(context.system.map(|resolve| resolve(system))))
}

/// `input` (as `tokens` gives it) as 8-bit sRGB; `top` where it is the whole value.
fn read(input: &str, context: &ColorContext, top: bool) -> Option<Rgba> {
    match plain(input, context) {
        Some(color) => color,
        None => function_color(input, context, top).map(|color| to_rgba(&color)),
    }
}

/// `input` (as `tokens` gives it) as a colour in its own space, unclipped.
fn color_of(input: &str, context: &ColorContext, top: bool) -> Option<Color> {
    match plain(input, context) {
        Some(color) => color.map(srgb_color),
        None => function_color(input, context, top),
    }
}

/// `rgb()`/`hsl()` without `from`, in either syntax, as 8 bits.
fn rgb_or_hsl(hsl: bool, body: &str) -> Option<Rgba> {
    let mut parts = [""; 4];
    let (count, legacy) = components(body, &mut parts)?;
    let mut values = [(0.0, Kind::None); 4];
    for (value, part) in values.iter_mut().zip(&parts[..count]) {
        *value = typed(part, None)?;
        if legacy && value.1 == Kind::None {
            return None;
        }
    }
    let alpha = match values[3] {
        _ if count < 4 => 1.0,
        (value, Kind::Number) => value.clamp(0.0, 1.0),
        (value, Kind::Percent) => (value / 100.0).clamp(0.0, 1.0),
        (_, Kind::None) => 0.0,
        (_, Kind::Angle) => return None,
    };
    let [r, g, b] = if hsl {
        let hue = match values[0] {
            (value, Kind::Number | Kind::Angle) => value,
            (_, Kind::None) => 0.0,
            (_, Kind::Percent) => return None,
        };
        // Legacy syntax takes only percentages for saturation and lightness.
        let fraction = |(value, kind): (f64, Kind)| match kind {
            Kind::Percent => Some((value / 100.0).clamp(0.0, 1.0)),
            Kind::Number if !legacy => Some((value / 100.0).clamp(0.0, 1.0)),
            Kind::None => Some(0.0),
            _ => None,
        };
        hsl_to_rgb(hue, fraction(values[1])?, fraction(values[2])?).map(|value| value * 255.0)
    } else {
        // Legacy syntax takes three numbers or three percentages.
        if legacy && (values[1].1 != values[0].1 || values[2].1 != values[0].1) {
            return None;
        }
        let mut rgb = [0.0; 3];
        for (out, (value, kind)) in rgb.iter_mut().zip(values) {
            *out = match kind {
                Kind::Number => value,
                Kind::Percent => value / 100.0 * 255.0,
                Kind::None => 0.0,
                Kind::Angle => return None,
            };
        }
        rgb
    };
    Some(Rgba::new(byte(r), byte(g), byte(b), byte(alpha * 255.0)))
}

/// A colour function's components, whitespace-separated with a `/` before the alpha or (legacy
/// syntax) comma-separated: how many, and whether in legacy syntax.
fn components<'a>(body: &'a str, parts: &mut [&'a str; 4]) -> Option<(usize, bool)> {
    let (mut count, mut commas, mut slash) = (0, 0, false);
    let mut rest = body.trim_start();
    while let Some(&first) = rest.as_bytes().first() {
        match first {
            b',' => {
                commas += 1;
                if commas != count || slash {
                    return None;
                }
            }
            b'/' => {
                if slash || commas > 0 || count != 3 {
                    return None;
                }
                slash = true;
            }
            _ => {
                let end = word_end(rest);
                *parts.get_mut(count)? = &rest[..end];
                count += 1;
                rest = rest[end..].trim_start();
                continue;
            }
        }
        rest = rest[1..].trim_start();
    }
    let legacy = commas > 0;
    let valid = if legacy {
        commas + 1 == count && count >= 3
    } else {
        count == if slash { 4 } else { 3 }
    };
    valid.then_some((count, legacy))
}

/// Where the word at the start of `text` ends: at whitespace, `,` or `/` outside parentheses.
fn word_end(text: &str) -> usize {
    let mut depth = 0usize;
    text.bytes()
        .position(|byte| {
            match byte {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0 && (byte.is_ascii_whitespace() || byte == b',' || byte == b'/')
        })
        .unwrap_or(text.len())
}

/// `45deg`, `0.5turn`, `1rad`, `100grad` in degrees.
pub(crate) fn angle(token: &str) -> Option<f64> {
    let split = token.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, unit) = token.split_at(split);
    let value: f64 = number.parse().ok()?;
    let degrees = value * degrees(unit)?;
    degrees.is_finite().then_some(degrees)
}

/// The degrees in one `unit` of angle.
fn degrees(unit: &str) -> Option<f64> {
    Some(match unit {
        "deg" => 1.0,
        "rad" => 180.0 / std::f64::consts::PI,
        "turn" => 360.0,
        "grad" => 0.9,
        _ => return None,
    })
}

/// Hue in degrees, saturation and lightness in 0..1 → sRGB in 0..1.
pub(crate) fn hsl_to_rgb(h: f64, s: f64, l: f64) -> Triple {
    let hue = ((h % 360.0) + 360.0) % 360.0;
    let a = s * l.min(1.0 - l);
    let f = |n: f64| {
        let k = (n + hue / 30.0) % 12.0;
        l - a * (-1f64).max((k - 3.0).min((9.0 - k).min(1.0)))
    };
    [f(0.0), f(8.0), f(4.0)]
}

fn rgb_to_hsl([r, g, b]: Triple) -> Triple {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let range = max - min;
    let l = (max + min) / 2.0;
    if range == 0.0 {
        return [0.0, 0.0, l];
    }
    let h = if max == r {
        (g - b) / range
    } else if max == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    [
        (h * 60.0 + 360.0) % 360.0,
        range / (1.0 - (2.0 * l - 1.0).abs()),
        l,
    ]
}

fn hwb_to_rgb([h, w, b]: Triple) -> Triple {
    if w + b >= 1.0 {
        let grey = w / (w + b);
        return [grey; 3];
    }
    hsl_to_rgb(h, 1.0, 0.5).map(|value| value * (1.0 - w - b) + w)
}

fn rgb_to_hwb(rgb: Triple) -> Triple {
    [
        rgb_to_hsl(rgb)[0],
        rgb[0].min(rgb[1]).min(rgb[2]),
        1.0 - rgb[0].max(rgb[1]).max(rgb[2]),
    ]
}

fn encode(c: f64) -> f64 {
    if c.abs() <= 0.003_130_8 {
        12.92 * c
    } else {
        c.signum() * (1.055 * c.abs().powf(1.0 / 2.4) - 0.055)
    }
}

fn decode(c: f64) -> f64 {
    if c.abs() <= 0.04045 {
        c / 12.92
    } else {
        c.signum() * ((c.abs() + 0.055) / 1.055).powf(2.4)
    }
}

fn oklab_to_linear([l, a, b]: Triple) -> Triple {
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_,
    ]
}

fn linear_to_oklab([r, g, b]: Triple) -> Triple {
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

fn polar([l, a, b]: Triple) -> Triple {
    [l, a.hypot(b), (b.atan2(a).to_degrees() + 360.0) % 360.0]
}

fn cartesian([l, c, h]: Triple) -> Triple {
    let radians = h.to_radians();
    [l, c * radians.cos(), c * radians.sin()]
}

type Matrix = [f64; 9];

fn multiply(m: &Matrix, [x, y, z]: Triple) -> Triple {
    [
        m[0] * x + m[1] * y + m[2] * z,
        m[3] * x + m[4] * y + m[5] * z,
        m[6] * x + m[7] * y + m[8] * z,
    ]
}

fn product(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|index| {
        let row = index - index % 3;
        let column = index % 3;
        a[row] * b[column] + a[row + 1] * b[column + 3] + a[row + 2] * b[column + 6]
    })
}

fn inverse(m: &Matrix) -> Matrix {
    let [a, b, c, d, e, f, g, h, i] = *m;
    let cofactors = [e * i - f * h, f * g - d * i, d * h - e * g];
    let determinant = a * cofactors[0] + b * cofactors[1] + c * cofactors[2];
    [
        cofactors[0],
        c * h - b * i,
        b * f - c * e,
        cofactors[1],
        a * i - c * g,
        c * d - a * f,
        cofactors[2],
        b * g - a * h,
        a * e - b * d,
    ]
    .map(|value| value / determinant)
}

// CSS Color 4's matrices from linear light to CIE XYZ (D65 white; D50 for ProPhoto), and its
// Bradford D50 → D65.
const SRGB_XYZ: Matrix = [
    506752.0 / 1228815.0,
    87881.0 / 245763.0,
    12673.0 / 70218.0,
    87098.0 / 409605.0,
    175762.0 / 245763.0,
    12673.0 / 175545.0,
    7918.0 / 409605.0,
    87881.0 / 737289.0,
    1001167.0 / 1053270.0,
];
const P3_XYZ: Matrix = [
    608311.0 / 1250200.0,
    189793.0 / 714400.0,
    198249.0 / 1000160.0,
    35783.0 / 156275.0,
    247089.0 / 357200.0,
    198249.0 / 2500400.0,
    0.0,
    32229.0 / 714400.0,
    5220557.0 / 5000800.0,
];
const A98_XYZ: Matrix = [
    573536.0 / 994567.0,
    263643.0 / 1420810.0,
    187206.0 / 994567.0,
    591459.0 / 1989134.0,
    6239551.0 / 9945670.0,
    374412.0 / 4972835.0,
    53769.0 / 1989134.0,
    351524.0 / 4972835.0,
    4929758.0 / 4972835.0,
];
const PROPHOTO_XYZ: Matrix = [
    0.797_766_644_900_642_3,
    0.135_181_297_400_533_08,
    0.031_347_734_128_392_2,
    0.288_074_828_819_401_3,
    0.711_835_234_241_873,
    0.000_089_936_938_725_64,
    0.0,
    0.0,
    0.825_104_602_510_460_2,
];
const REC2020_XYZ: Matrix = [
    63426534.0 / 99577255.0,
    20160776.0 / 139408157.0,
    47086771.0 / 278816314.0,
    26158966.0 / 99577255.0,
    472592308.0 / 697040785.0,
    8267143.0 / 139408157.0,
    0.0,
    19567812.0 / 697040785.0,
    295819943.0 / 278816314.0,
];
const D50_D65: Matrix = [
    0.955_473_421_488_075,
    -0.023_098_454_948_764_71,
    0.063_259_243_200_570_72,
    -0.028_369_709_333_863_7,
    1.009_995_398_081_304_1,
    0.021_041_441_191_917_323,
    0.012_314_014_864_481_998,
    -0.020_507_649_298_898_964,
    1.330_365_926_242_124,
];
const IDENTITY: Matrix = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

struct Matrices {
    d50_srgb: Matrix,
    srgb_d50: Matrix,
    /// Each RGB space's primaries into linear sRGB, and back.
    into: [(Matrix, Matrix); 6],
}

fn matrices() -> &'static Matrices {
    static MATRICES: std::sync::OnceLock<Matrices> = std::sync::OnceLock::new();
    MATRICES.get_or_init(|| {
        let xyz_srgb = inverse(&SRGB_XYZ);
        let d50_srgb = product(&xyz_srgb, &D50_D65);
        let pair = |to_xyz: &Matrix, d50: bool| {
            let into = product(if d50 { &d50_srgb } else { &xyz_srgb }, to_xyz);
            (into, inverse(&into))
        };
        Matrices {
            d50_srgb,
            srgb_d50: inverse(&d50_srgb),
            into: [
                pair(&P3_XYZ, false),
                pair(&A98_XYZ, false),
                pair(&PROPHOTO_XYZ, true),
                pair(&REC2020_XYZ, false),
                pair(&IDENTITY, false),
                pair(&IDENTITY, true),
            ],
        }
    })
}

const D50: Triple = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];
const KAPPA: f64 = 24389.0 / 27.0;
const EPSILON: f64 = 216.0 / 24389.0;

fn lab_to_xyz([l, a, b]: Triple) -> Triple {
    let f1 = (l + 16.0) / 116.0;
    let f0 = a / 500.0 + f1;
    let f2 = f1 - b / 200.0;
    [
        (if f0.powi(3) > EPSILON {
            f0.powi(3)
        } else {
            (116.0 * f0 - 16.0) / KAPPA
        }) * D50[0],
        (if l > KAPPA * EPSILON {
            f1.powi(3)
        } else {
            l / KAPPA
        }) * D50[1],
        (if f2.powi(3) > EPSILON {
            f2.powi(3)
        } else {
            (116.0 * f2 - 16.0) / KAPPA
        }) * D50[2],
    ]
}

fn xyz_to_lab(xyz: Triple) -> Triple {
    let f = |index: usize| {
        let ratio = xyz[index] / D50[index];
        if ratio > EPSILON {
            ratio.cbrt()
        } else {
            (KAPPA * ratio + 16.0) / 116.0
        }
    };
    let (f0, f1, f2) = (f(0), f(1), f(2));
    [116.0 * f1 - 16.0, 500.0 * (f0 - f1), 200.0 * (f1 - f2)]
}

fn signed(c: f64, exponent: f64) -> f64 {
    c.signum() * c.abs().powf(exponent)
}

fn rgb_channel_to_linear(space: Space, c: f64) -> f64 {
    match space {
        Space::DisplayP3 => decode(c),
        Space::A98Rgb => signed(c, 563.0 / 256.0),
        Space::ProphotoRgb => {
            if c.abs() <= 16.0 / 512.0 {
                c / 16.0
            } else {
                signed(c, 1.8)
            }
        }
        Space::Rec2020 => signed(c, 2.4),
        _ => c,
    }
}

fn rgb_channel_from_linear(space: Space, c: f64) -> f64 {
    match space {
        Space::DisplayP3 => encode(c),
        Space::A98Rgb => signed(c, 256.0 / 563.0),
        Space::ProphotoRgb => {
            if c.abs() >= 1.0 / 512.0 {
                signed(c, 1.0 / 1.8)
            } else {
                16.0 * c
            }
        }
        Space::Rec2020 => signed(c, 1.0 / 2.4),
        _ => c,
    }
}

fn rgb_index(space: Space) -> Option<usize> {
    Some(match space {
        Space::DisplayP3 => 0,
        Space::A98Rgb => 1,
        Space::ProphotoRgb => 2,
        Space::Rec2020 => 3,
        Space::XyzD65 => 4,
        Space::XyzD50 => 5,
        _ => return None,
    })
}

/// `at` in `space` → linear sRGB.
fn to_linear(space: Space, at: Triple) -> Triple {
    match space {
        Space::Srgb => at.map(decode),
        Space::SrgbLinear => at,
        Space::Lab => multiply(&matrices().d50_srgb, lab_to_xyz(at)),
        Space::Lch => to_linear(Space::Lab, cartesian(at)),
        Space::Oklab => oklab_to_linear(at),
        Space::Oklch => oklab_to_linear(cartesian(at)),
        Space::Hsl => hsl_to_rgb(at[0], at[1], at[2]).map(decode),
        Space::Hwb => hwb_to_rgb(at).map(decode),
        _ => {
            let index = rgb_index(space).unwrap_or(4);
            multiply(
                &matrices().into[index].0,
                at.map(|c| rgb_channel_to_linear(space, c)),
            )
        }
    }
}

/// Linear sRGB → `space`.
fn from_linear(space: Space, linear: Triple) -> Triple {
    match space {
        Space::Srgb => linear.map(encode),
        Space::SrgbLinear => linear,
        Space::Lab => xyz_to_lab(multiply(&matrices().srgb_d50, linear)),
        Space::Lch => polar(from_linear(Space::Lab, linear)),
        Space::Oklab => linear_to_oklab(linear),
        Space::Oklch => polar(linear_to_oklab(linear)),
        Space::Hsl => rgb_to_hsl(linear.map(encode)),
        Space::Hwb => rgb_to_hwb(linear.map(encode)),
        _ => {
            let index = rgb_index(space).unwrap_or(4);
            multiply(&matrices().into[index].1, linear).map(|c| rgb_channel_from_linear(space, c))
        }
    }
}

/// Below this chroma (or saturation) a hue says nothing: it is missing.
const GREY: f64 = 1e-4;

fn is_grey(space: Space, at: &Triple) -> bool {
    match space {
        Space::Hwb => at[1] + at[2] >= 1.0 - GREY,
        Space::Lch | Space::Oklch | Space::Hsl => at[1].is_nan() || at[1] <= GREY,
        _ => false,
    }
}

fn linear_of(color: &Color) -> Triple {
    to_linear(
        color.space,
        color
            .at
            .map(|value| if value.is_nan() { 0.0 } else { value }),
    )
}

/// `color` in `space`, the hue of a grey missing.
fn convert(color: &Color, space: Space) -> Triple {
    let mut at = if color.space == space {
        color.at
    } else {
        from_linear(space, linear_of(color))
    };
    if let Some(hue) = space.hue()
        && is_grey(space, &at)
    {
        at[hue] = f64::NAN;
    }
    at
}

fn clip(rgb: Triple) -> Triple {
    rgb.map(|value| value.clamp(0.0, 1.0))
}

/// Straight sRGB and alpha, each 0..1, clipped into sRGB as Chrome paints a colour outside it
/// (CSS Color 4 asks for gamut mapping, which Chrome does not do).
pub(crate) fn rgba_of(color: &Color) -> [f64; 4] {
    let [r, g, b] = clip(linear_of(color)).map(encode);
    [r, g, b, color.alpha]
}

/// 0..1 channels → 8 bits, as `rgbaHex` rounds them.
pub(crate) fn rgba8(channels: [f64; 4]) -> Rgba {
    let [r, g, b, a] = channels.map(|value| js_round(value * 255.0).clamp(0.0, 255.0) as u8);
    Rgba::new(r, g, b, a)
}

pub(crate) fn to_rgba(color: &Color) -> Rgba {
    rgba8(rgba_of(color))
}

/// How a channel is written: what 100% stands for and what a plain number is multiplied by, both
/// in its space's units, and the range it is clamped to. A hue has no percentage, and takes an angle.
#[derive(Clone, Copy)]
struct Channel {
    percent: Option<f64>,
    scale: f64,
    min: f64,
    max: f64,
}

const fn channel_spec(percent: Option<f64>, scale: f64, min: f64, max: f64) -> Channel {
    Channel {
        percent,
        scale,
        min,
        max,
    }
}

const HUE: Channel = channel_spec(None, 1.0, f64::NEG_INFINITY, f64::INFINITY);
const UNIT: Channel = channel_spec(Some(1.0), 1.0, f64::NEG_INFINITY, f64::INFINITY);
const ALPHA: Channel = channel_spec(Some(1.0), 1.0, 0.0, 1.0);
const AMOUNT: Channel = channel_spec(Some(100.0), 1.0, f64::NEG_INFINITY, f64::INFINITY);
const BYTE: Channel = channel_spec(Some(1.0), 1.0 / 255.0, 0.0, 1.0);
const HUNDREDTH: Channel = channel_spec(Some(1.0), 0.01, 0.0, 1.0);
const LIGHTNESS: Channel = channel_spec(Some(100.0), 1.0, 0.0, 100.0);
const OK_LIGHTNESS: Channel = channel_spec(Some(1.0), 1.0, 0.0, 1.0);

struct Syntax {
    space: Space,
    names: [&'static str; 3],
    channels: [Channel; 3],
}

fn syntax(name: &str) -> Option<Syntax> {
    let (space, names, channels) = match name {
        "rgb" | "rgba" => (Space::Srgb, ["r", "g", "b"], [BYTE, BYTE, BYTE]),
        "hsl" | "hsla" => (Space::Hsl, ["h", "s", "l"], [HUE, HUNDREDTH, HUNDREDTH]),
        "hwb" => (Space::Hwb, ["h", "w", "b"], [HUE, HUNDREDTH, HUNDREDTH]),
        "lab" => (
            Space::Lab,
            ["l", "a", "b"],
            [
                LIGHTNESS,
                channel_spec(Some(125.0), 1.0, f64::NEG_INFINITY, f64::INFINITY),
                channel_spec(Some(125.0), 1.0, f64::NEG_INFINITY, f64::INFINITY),
            ],
        ),
        "lch" => (
            Space::Lch,
            ["l", "c", "h"],
            [
                LIGHTNESS,
                channel_spec(Some(150.0), 1.0, 0.0, f64::INFINITY),
                HUE,
            ],
        ),
        "oklab" => (
            Space::Oklab,
            ["l", "a", "b"],
            [
                OK_LIGHTNESS,
                channel_spec(Some(0.4), 1.0, f64::NEG_INFINITY, f64::INFINITY),
                channel_spec(Some(0.4), 1.0, f64::NEG_INFINITY, f64::INFINITY),
            ],
        ),
        "oklch" => (
            Space::Oklch,
            ["l", "c", "h"],
            [
                OK_LIGHTNESS,
                channel_spec(Some(0.4), 1.0, 0.0, f64::INFINITY),
                HUE,
            ],
        ),
        _ => return None,
    };
    Some(Syntax {
        space,
        names,
        channels,
    })
}

/// What a component is: a number, a percentage, an angle (in degrees) or `none`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Number,
    Percent,
    Angle,
    None,
}

/// A number token's value and kind: a percentage, an angle in degrees, or a plain number.
fn kind_of(value: f64, unit: &str) -> Option<(f64, Kind)> {
    match unit {
        "" => Some((value, Kind::Number)),
        "%" => Some((value, Kind::Percent)),
        _ => Some((value * degrees(unit)?, Kind::Angle)),
    }
}

/// `calc()` of numbers, percentages, angles (in degrees) and `keywords` (numbers), typed as CSS
/// types it: `+` and `-` join two of a kind and need whitespace around them, `*` takes a number on
/// one side and `/` a number on its right.
fn calc(text: &str, keywords: Option<&[(&str, f64)]>) -> Option<(f64, Kind)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Token {
        Value(f64, Kind),
        Op(u8),
    }
    let bytes = text.as_bytes();
    let spaced = |index: Option<usize>| {
        index
            .and_then(|index| bytes.get(index))
            .is_some_and(u8::is_ascii_whitespace)
    };
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte.is_ascii_whitespace() {
            at += 1;
        } else if text[at..].starts_with("calc(") {
            tokens.push(Token::Op(b'('));
            at += 5;
        } else if let Some((value, unit, end)) = number_token(text, at) {
            let (value, kind) = kind_of(value, unit)?;
            tokens.push(Token::Value(value, kind));
            at = end;
        } else if matches!(byte, b'+' | b'-') {
            if !spaced(at.checked_sub(1)) || !spaced(Some(at + 1)) {
                return None;
            }
            tokens.push(Token::Op(byte));
            at += 1;
        } else if matches!(byte, b'*' | b'/' | b'(' | b')') {
            tokens.push(Token::Op(byte));
            at += 1;
        } else if byte.is_ascii_alphabetic() {
            let start = at;
            while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
                at += 1;
            }
            let word = &text[start..at];
            let value = keywords?.iter().find(|(name, _)| *name == word)?.1;
            tokens.push(Token::Value(value, Kind::Number));
        } else {
            return None;
        }
    }
    struct Parser {
        tokens: Vec<Token>,
        at: usize,
    }
    impl Parser {
        fn next(&mut self) -> Option<Token> {
            let token = self.tokens.get(self.at).copied();
            self.at += 1;
            token
        }
        fn peek(&self) -> Option<Token> {
            self.tokens.get(self.at).copied()
        }
        fn primary(&mut self) -> Option<(f64, Kind)> {
            match self.next()? {
                Token::Value(value, kind) => Some((value, kind)),
                Token::Op(b'(') => {
                    let value = self.sum()?;
                    (self.next()? == Token::Op(b')')).then_some(value)
                }
                Token::Op(_) => None,
            }
        }
        fn product(&mut self) -> Option<(f64, Kind)> {
            let mut left = self.primary()?;
            while let Some(Token::Op(op @ (b'*' | b'/'))) = self.peek() {
                self.at += 1;
                let right = self.primary()?;
                left = match (op, left.1, right.1) {
                    (b'*', Kind::Number, kind) | (b'*', kind, Kind::Number) => {
                        (left.0 * right.0, kind)
                    }
                    (b'/', kind, Kind::Number) => (left.0 / right.0, kind),
                    _ => return None,
                };
            }
            Some(left)
        }
        fn sum(&mut self) -> Option<(f64, Kind)> {
            let mut left = self.product()?;
            while let Some(Token::Op(op @ (b'+' | b'-'))) = self.peek() {
                self.at += 1;
                let right = self.product()?;
                if right.1 != left.1 {
                    return None;
                }
                left.0 = if op == b'+' {
                    left.0 + right.0
                } else {
                    left.0 - right.0
                };
            }
            Some(left)
        }
    }
    let mut parser = Parser { tokens, at: 0 };
    let (value, kind) = parser.sum()?;
    (parser.at == parser.tokens.len() && value.is_finite()).then_some((value, kind))
}

/// One component: a number, a percentage, an angle, `none` (NaN), a keyword or `calc()`.
fn typed(token: &str, keywords: Option<&[(&str, f64)]>) -> Option<(f64, Kind)> {
    if token == "none" {
        return Some((f64::NAN, Kind::None));
    }
    if let Some((_, value)) =
        keywords.and_then(|words| words.iter().find(|(name, _)| *name == token))
    {
        return Some((*value, Kind::Number));
    }
    if token.starts_with("calc(") {
        return calc(token, keywords);
    }
    let (value, unit, end) = number_token(token, 0)?;
    if end != token.len() || !value.is_finite() {
        return None;
    }
    kind_of(value, unit)
}

/// One channel as `spec` writes it; `none` is NaN.
fn channel(token: &str, spec: Channel, keywords: Option<&[(&str, f64)]>) -> Option<f64> {
    let (value, kind) = typed(token, keywords)?;
    let clamp = |value: f64| value.max(spec.min).min(spec.max);
    match kind {
        Kind::None => Some(f64::NAN),
        Kind::Percent => spec.percent.map(|percent| clamp(value / 100.0 * percent)),
        Kind::Angle => spec.percent.is_none().then(|| clamp(value * spec.scale)),
        Kind::Number => Some(clamp(value * spec.scale)),
    }
}

/// Words outside parentheses, a `/` one of its own.
fn channel_words(body: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start: Option<usize> = None;
    for (index, char) in body
        .char_indices()
        .chain(std::iter::once((body.len(), ' ')))
    {
        match char {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth != 0 || !(char.is_whitespace() || char == '/') {
            start.get_or_insert(index);
            continue;
        }
        if let Some(from) = start.take() {
            parts.push(&body[from..index]);
        }
        if char == '/' {
            parts.push("/");
        }
    }
    parts
}

/// `c1 c2 c3 [/ alpha]` in `syntax`; with an `origin`, its channels by name are keywords and its
/// alpha the default.
fn channels(syntax: &Syntax, parts: &[&str], origin: Option<&Color>) -> Option<Color> {
    if parts.len() != 3 && (parts.len() != 5 || parts[3] != "/") {
        return None;
    }
    let keywords: Option<Vec<(&str, f64)>> = origin.map(|origin| {
        let at = convert(origin, syntax.space);
        let mut words = vec![("alpha", origin.alpha)];
        for (index, value) in at.iter().take(3).enumerate() {
            let value = if value.is_nan() { 0.0 } else { *value };
            words.push((syntax.names[index], value / syntax.channels[index].scale));
        }
        words
    });
    let keywords = keywords.as_deref();
    let mut at = [0.0; 3];
    for index in 0..3 {
        at[index] = channel(parts[index], syntax.channels[index], keywords)?;
    }
    let alpha = if parts.len() == 5 {
        channel(parts[4], ALPHA, keywords)?
    } else {
        keywords.map_or(1.0, |words| words[0].1)
    };
    Some(Color {
        space: syntax.space,
        at,
        alpha: if alpha.is_nan() { 0.0 } else { alpha },
    })
}

/// A `<color-interpolation-method>`: the space, and for a polar one how its hue turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Interpolation {
    pub space: Space,
    pub hue: Hue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hue {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

/// `in <space> [<how> hue]`.
pub(crate) fn interpolation(text: &str) -> Option<Interpolation> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.first() != Some(&"in") || !(words.len() == 2 || words.len() == 4) {
        return None;
    }
    let space = Space::mix(words[1])?;
    if words.len() == 2 {
        return Some(Interpolation {
            space,
            hue: Hue::Shorter,
        });
    }
    if words[3] != "hue" || space.hue().is_none() {
        return None;
    }
    let hue = match words[2] {
        "shorter" => Hue::Shorter,
        "longer" => Hue::Longer,
        "increasing" => Hue::Increasing,
        "decreasing" => Hue::Decreasing,
        _ => return None,
    };
    Some(Interpolation { space, hue })
}

/// The colours from `a` to `b` by `method`, premultiplied, the hue turning its own way.
pub(crate) struct Mixer {
    space: Space,
    hue: Option<usize>,
    from: Triple,
    to: Triple,
    turn: f64,
    a_alpha: f64,
    b_alpha: f64,
}

impl Mixer {
    pub fn new(a: &Color, b: &Color, method: Interpolation) -> Mixer {
        let hue = method.space.hue();
        let mut from = convert(a, method.space);
        let mut to = convert(b, method.space);
        for index in 0..3 {
            if from[index].is_nan() {
                from[index] = to[index];
            } else if to[index].is_nan() {
                to[index] = from[index];
            }
        }
        let mut turn = 0.0;
        if let Some(hue) = hue {
            from[hue] = ((from[hue] % 360.0) + 360.0) % 360.0;
            turn = ((to[hue] % 360.0) + 360.0) % 360.0 - from[hue];
            match method.hue {
                Hue::Longer => {
                    if turn > 0.0 && turn < 180.0 {
                        turn -= 360.0;
                    } else if turn > -180.0 && turn <= 0.0 {
                        turn += 360.0;
                    }
                }
                Hue::Increasing => {
                    if turn < 0.0 {
                        turn += 360.0;
                    }
                }
                Hue::Decreasing => {
                    if turn > 0.0 {
                        turn -= 360.0;
                    }
                }
                Hue::Shorter => {
                    if turn > 180.0 {
                        turn -= 360.0;
                    } else if turn < -180.0 {
                        turn += 360.0;
                    }
                }
            }
        }
        Mixer {
            space: method.space,
            hue,
            from,
            to,
            turn,
            a_alpha: a.alpha,
            b_alpha: b.alpha,
        }
    }

    /// The colour at `share` of the way to `b`.
    pub fn at(&self, share: f64) -> Color {
        let alpha = self.a_alpha * (1.0 - share) + self.b_alpha * share;
        let at = std::array::from_fn(|index| {
            if Some(index) == self.hue {
                self.from[index] + self.turn * share
            } else if alpha == 0.0 {
                0.0
            } else {
                (self.from[index] * self.a_alpha * (1.0 - share)
                    + self.to[index] * self.b_alpha * share)
                    / alpha
            }
        });
        Color {
            space: self.space,
            at,
            alpha,
        }
    }
}

/// `color-mix([in <space> [<how> hue],] <colour> [N%], <colour> [N%])`, given its arguments; Oklab
/// without a method. Chrome mixes two colours only (CSS Color 5: one or more).
fn color_mix(args: &[&str], nested: &dyn Fn(&str) -> Option<Color>) -> Option<Color> {
    let (method, colors) = match *args {
        [method, a, b] => (interpolation(method)?, [a, b]),
        [a, b] => (
            Interpolation {
                space: Space::Oklab,
                hue: Hue::Shorter,
            },
            [a, b],
        ),
        _ => return None,
    };
    let mut amounts = [None, None];
    let mut sides = Vec::with_capacity(2);
    for (index, arg) in colors.iter().enumerate() {
        let mut words = split_top_level(arg, |c| c.is_whitespace());
        let at = words.iter().position(|word| {
            word.ends_with('%')
                && word
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-'))
        });
        if let Some(at) = at {
            let amount = channel(words.remove(at), AMOUNT, None)?;
            if !(0.0..=100.0).contains(&amount) {
                return None;
            }
            amounts[index] = Some(amount);
        }
        if words.len() != 1 {
            return None;
        }
        sides.push(nested(words[0])?);
    }
    let first = amounts[0].unwrap_or_else(|| amounts[1].map_or(50.0, |second| 100.0 - second));
    let second = amounts[1].unwrap_or(100.0 - first);
    let total = first + second;
    // Percentages summing to zero mix half and half, fully transparent.
    let (share, alpha) = if total == 0.0 {
        (0.5, 0.0)
    } else {
        (second / total, (total / 100.0).min(1.0))
    };
    let mut mixed = Mixer::new(&sides[0], &sides[1], method).at(share);
    mixed.alpha *= alpha;
    Some(mixed)
}

fn srgb_color(rgba: Rgba) -> Color {
    let channel = |value: u8| f64::from(value) / 255.0;
    Color {
        space: Space::Srgb,
        at: [channel(rgba.r), channel(rgba.g), channel(rgba.b)],
        alpha: channel(rgba.a),
    }
}

/// `input` read with one of the colour functions past `rgb()`/`hsl()` without `from`, unclipped;
/// `top` where it is the whole value.
fn function_color(input: &str, context: &ColorContext, top: bool) -> Option<Color> {
    let open = input.find('(')?;
    let name = &input[..open];
    let body = input.strip_suffix(')')?.get(open + 1..)?;
    let nested = |value: &str| color_of(value, context, false);
    match name {
        "color-mix" => color_mix(&split_top_level(body, |c| c == ','), &nested),
        "light-dark" => {
            let both = split_top_level(body, |c| c == ',');
            if both.len() != 2 {
                return None;
            }
            let dark = context.dark.unwrap_or_else(|| {
                if top {
                    context.unresolved.set(true);
                }
                false
            });
            nested(both[usize::from(dark)])
        }
        "oklch" | "oklab" | "lab" | "lch" | "hwb" | "color" | "rgb" | "rgba" | "hsl" | "hsla" => {
            let mut parts = channel_words(body);
            let mut origin = None;
            if parts.first() == Some(&"from") {
                if parts.len() < 2 {
                    return None;
                }
                origin = Some(nested(parts[1])?);
                parts.drain(..2);
            } else if name.starts_with("rgb") || name.starts_with("hsl") {
                return None;
            }
            if name != "color" {
                return channels(&syntax(name)?, &parts, origin.as_ref());
            }
            if parts.is_empty() {
                return None;
            }
            let space_name = parts.remove(0);
            let space = Space::rgb_like(space_name)?;
            let names = if matches!(space, Space::XyzD65 | Space::XyzD50) {
                ["x", "y", "z"]
            } else {
                ["r", "g", "b"]
            };
            channels(
                &Syntax {
                    space,
                    names,
                    channels: [UNIT, UNIT, UNIT],
                },
                &parts,
                origin.as_ref(),
            )
        }
        _ => None,
    }
}

/// A gradient stop's colour as CSS interpolates it: unclipped, with its missing components. `None`
/// as `css_color` gives it.
pub(crate) fn stop_color(value: &str, context: &ColorContext) -> Option<Color> {
    context.unresolved.set(false);
    let color = color_of(&tokens(value.trim())?, context, true)?;
    (!context.unresolved.get()).then_some(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_in(text: &str, context: &ColorContext) -> String {
        css_color(text, context)
            .map(Rgba::to_hex8)
            .unwrap_or_default()
    }

    fn hex(text: &str) -> String {
        hex_in(text, &ColorContext::new(Some(false)))
    }

    #[test]
    fn colours_read_as_the_reconciler_reads_them() {
        assert_eq!(hex("red"), "#ff0000ff");
        assert_eq!(hex("transparent"), "#00000000");
        assert_eq!(hex("#abc"), "#aabbccff");
        assert_eq!(hex("rgba(0, 0, 0, 0.5)"), "#00000080");
        assert_eq!(hex("rgb(255 0 0 / 50%)"), "#ff000080");
        assert_eq!(hex("hsl(120, 100%, 50%)"), "#00ff00ff");
        assert_eq!(hex("oklch(62.8% 0.2577 29.23)"), "#ff0000ff");
        assert_eq!(hex("color-mix(in srgb, red, blue)"), "#800080ff");
        assert_eq!(hex("rgb(from red r g b / 50%)"), "#ff000080");
        assert_eq!(hex("light-dark(white, black)"), "#ffffffff");
        assert_eq!(hex("hwb(0 0% 0%)"), "#ff0000ff");
        assert_eq!(hex("lab(50% 0 0)"), "#777777ff");
        assert_eq!(hex("bogus"), "");
        assert_eq!(hex("var(--primary)"), "");
    }

    /// What headless Chrome 159 paints for these (canvas and element alike), each to within one
    /// 8-bit level.
    #[test]
    fn colours_read_as_chrome_paints_them() {
        for (text, chrome) in [
            ("rgb(none 2 3)", "#000203ff"),
            ("rgb(1 2 3 / none)", "#01020300"),
            ("rgb(calc(100 + 50), 0, 0)", "#960000ff"),
            ("rgb(calc(50%) 0 0)", "#800000ff"),
            ("rgb(calc(50%), 0%, 0%)", "#800000ff"),
            ("rgb(calc(1 + 2) calc(10%) 3)", "#031a03ff"),
            ("hsl(calc(120deg) 50% 50%)", "#40bf40ff"),
            ("hsl(120 calc(50) 50)", "#40bf40ff"),
            ("rgb(/*x*/1,2,3)", "#010203ff"),
            ("rgb(1,2,3)/**/", "#010203ff"),
            ("rgb(1/**/2/**/3)", "#010203ff"),
            ("rgb(1,2,3", "#010203ff"),
            ("rgb(1 2 3 / 0.5", "#01020380"),
            ("color-mix(in srgb, red, blue", "#800080ff"),
            ("hsl(none 50% 50%)", "#bf4040ff"),
            ("hsl(120 50 50)", "#40bf40ff"),
            ("hsla(120 50 50 / .5)", "#40bf4080"),
            ("rgb(10% 20 30%)", "#1a144dff"),
            ("rgb(+.5e+1,0,0)", "#050000ff"),
            ("rgb(1 ,2 ,3)", "#010203ff"),
            ("color-mix(red, blue)", "#8c53a2ff"),
            ("color-mix(red 30%, blue)", "#5d4bc8ff"),
            ("color-mix(in srgb, red 0%, blue 0%)", "#80008000"),
            ("color-mix(in srgb, red 20%, blue 20%)", "#80008066"),
            ("oklch(0.7 0.4 200)", "#00d4feff"),
            ("color(display-p3 1 0 0)", "#ff0000ff"),
            ("color(a98-rgb 1 0 0)", "#ff0000ff"),
            ("color(prophoto-rgb 1 0 0)", "#ff0000ff"),
            ("color(rec2020 1 0 0)", "#ff0000ff"),
            ("color(srgb 2 -1 0)", "#ff0000ff"),
            ("color-mix(in oklch, red, blue)", "#ba00c2ff"),
            ("oklch(from red l c calc(h + 90))", "#7b9900ff"),
            ("lab(50 100 -100)", "#c900ffff"),
            ("oklch(0.9 0.3 30)", "#ff7053ff"),
        ] {
            let ours = Rgba::from_hex(&hex(text)).unwrap_or_else(|| panic!("{text}: none"));
            let chrome = Rgba::from_hex(chrome).unwrap();
            let near = |a: u8, b: u8| a.abs_diff(b) <= 1;
            assert!(
                near(ours.r, chrome.r)
                    && near(ours.g, chrome.g)
                    && near(ours.b, chrome.b)
                    && ours.a == chrome.a,
                "{text}: {} against Chrome's {}",
                ours.to_hex8(),
                chrome.to_hex8()
            );
        }
    }

    /// What headless Chrome 159 takes for no colour.
    #[test]
    fn malformed_colours_are_none() {
        for text in [
            "rgb(1,2,3,)",
            "rgb(1,2,3,4,5)",
            "rgb(10%,20,30)",
            "rgb(1 2 3 0.5)",
            "rgb(1, 2 3)",
            "rgb(1 2, 3)",
            "rgb(1.,2,3)",
            "hsl(120,50,50)",
            "hsl(120, 50%, 50)",
            "rgb(none, 2, 3)",
            "rgb(1,2,3,none)",
            "rgb(1,2,3 / 0.5)",
            "rgb(1 2 3 /)",
            "rgb(1 2 3 / 0.5 / 1)",
            "rgb(1,2,3))",
            "rgb(1,,2,3)",
            "rgb(1e,0,0)",
            "rgb(1 2 3 / 50 %)",
            "rgb(calc(50%), 0, 0)",
            "rgb(calc(50% + 10) 0 0)",
            "rgb(calc(1+2),0,0)",
            "hsl(calc(120deg + 10) 50% 50%)",
            "color-mix(in srgb, red, blue, lime)",
            "color-mix(red)",
            "color-mix(in srgb red, blue)",
            "re/**/d",
            "rgb(1,2,3)x",
        ] {
            assert_eq!(hex(text), "", "{text}");
        }
    }

    #[test]
    fn colours_that_read_where_they_are_painted() {
        let unknown = ColorContext::new(None);
        for text in [
            "currentcolor",
            "CurrentColor",
            "ButtonBorder",
            "threeddarkshadow",
            "InactiveCaptionText",
            "color-mix(in srgb, currentcolor, red)",
            "rgb(from Canvas r g b)",
            "light-dark(red, blue)",
        ] {
            assert_eq!(hex_in(text, &unknown), "", "{text}");
            assert!(unknown.unresolved.get(), "{text}");
        }
        assert_eq!(hex_in("bogus", &unknown), "");
        assert!(!unknown.unresolved.get());
        // Chrome's canvas takes the light side of a `light-dark()` inside another colour.
        assert_eq!(
            hex_in("color-mix(in srgb, light-dark(red, blue), lime)", &unknown),
            "#808000ff"
        );
        let system = |which: System| {
            if which == System::Canvas {
                Rgba::rgb(0x12, 0x12, 0x12)
            } else {
                Rgba::WHITE
            }
        };
        let mut dark = ColorContext::new(Some(true));
        dark.current = Some(Rgba::rgb(10, 20, 30));
        dark.system = Some(&system);
        for (text, chrome) in [
            ("currentcolor", "#0a141eff"),
            ("color-mix(in srgb, currentcolor, red)", "#850a0fff"),
            ("rgb(from currentcolor r g b / 0.5)", "#0a141e80"),
            ("rgb(from Canvas r g b)", "#121212ff"),
            ("color-mix(in srgb, Canvas, red)", "#890909ff"),
            ("Window", "#121212ff"),
            ("light-dark(red, blue)", "#0000ffff"),
            (
                "color-mix(in srgb, light-dark(red, blue), lime)",
                "#008080ff",
            ),
        ] {
            assert_eq!(hex_in(text, &dark), chrome, "{text}");
        }
    }

    #[test]
    fn system_colour_names_are_sorted() {
        assert_eq!(SYSTEM_COLORS.len(), 42);
        assert!(SYSTEM_COLORS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
