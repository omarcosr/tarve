//! The values a 2D context's state takes (@tarve/core canvas.ts): colours, gradients, patterns,
//! filters, fonts and spacing lengths, read as Chromium's canvas reads them.
//! Differs from TSX: a font's `lighter` is weight 100 (CSS Fonts, of the canvas's inherited 400), as Chrome draws it, where canvas.ts makes it 300.
use super::super::Error;
use super::path::{IDENTITY, Matrix, Matrix2D};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use tarve_native::host::{CanvasCaps, CanvasFilter, CanvasGradientKind};
use tarve_style::Rgba;
use tarve_style::css::{ColorScope, parse_color, parse_color_in};
use tarve_style::theme::{SystemAppearance, SystemColors};

pub use tarve_native::host::{
    CanvasComposite as CompositeOperation, CanvasFillRule as FillRule, CanvasLineCap as LineCap,
    CanvasLineJoin as LineJoin, CanvasTextAlign as TextAlign, CanvasTextBaseline as TextBaseline,
};

/// `direction`: the text's paragraph direction, which `TextAlign::Start` and `End` follow.
/// `Inherit` is `Ltr`: a canvas has no element direction to inherit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    Ltr,
    Rtl,
    #[default]
    Inherit,
}

/// `fontKerning`: `None` turns the font's kerning off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontKerning {
    #[default]
    Auto,
    Normal,
    None,
}

/// `fontStretch`: a family's narrower or wider face, or a variable font's `wdth`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontStretch {
    UltraCondensed,
    ExtraCondensed,
    Condensed,
    SemiCondensed,
    #[default]
    Normal,
    SemiExpanded,
    Expanded,
    ExtraExpanded,
    UltraExpanded,
}

impl FontStretch {
    /// The share of the normal width (CSS font-width keywords).
    pub(crate) fn share(self) -> f32 {
        match self {
            Self::UltraCondensed => 0.5,
            Self::ExtraCondensed => 0.625,
            Self::Condensed => 0.75,
            Self::SemiCondensed => 0.875,
            Self::Normal => 1.0,
            Self::SemiExpanded => 1.125,
            Self::Expanded => 1.25,
            Self::ExtraExpanded => 1.5,
            Self::UltraExpanded => 2.0,
        }
    }

    fn keyword(word: &str) -> Option<Self> {
        Some(match word {
            "ultra-condensed" => Self::UltraCondensed,
            "extra-condensed" => Self::ExtraCondensed,
            "condensed" => Self::Condensed,
            "semi-condensed" => Self::SemiCondensed,
            "normal" => Self::Normal,
            "semi-expanded" => Self::SemiExpanded,
            "expanded" => Self::Expanded,
            "extra-expanded" => Self::ExtraExpanded,
            "ultra-expanded" => Self::UltraExpanded,
            _ => return None,
        })
    }
}

/// `fontVariantCaps`: the font's caps features, or caps synthesized from uppercase glyphs at 70%
/// of the size where it has none (titling caps are not synthesized).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontVariantCaps {
    #[default]
    Normal,
    SmallCaps,
    AllSmallCaps,
    PetiteCaps,
    AllPetiteCaps,
    Unicase,
    TitlingCaps,
}

impl FontVariantCaps {
    pub(crate) fn caps(self) -> CanvasCaps {
        match self {
            Self::Normal => CanvasCaps::Normal,
            Self::SmallCaps => CanvasCaps::Small,
            Self::AllSmallCaps => CanvasCaps::AllSmall,
            Self::PetiteCaps => CanvasCaps::Petite,
            Self::AllPetiteCaps => CanvasCaps::AllPetite,
            Self::Unicase => CanvasCaps::Unicase,
            Self::TitlingCaps => CanvasCaps::Titling,
        }
    }
}

/// `textRendering`: `OptimizeSpeed` turns common and contextual ligatures off; the others shape
/// alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextRendering {
    #[default]
    Auto,
    OptimizeSpeed,
    OptimizeLegibility,
    GeometricPrecision,
}

/// `imageSmoothingQuality`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageSmoothingQuality {
    #[default]
    Low,
    Medium,
    High,
}

impl ImageSmoothingQuality {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Low => 0,
            Self::Medium => 1,
            Self::High => 2,
        }
    }
}

/// `createPattern`'s repetition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repetition {
    #[default]
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

/// A keyword a context takes: `T` itself, or its name as HTML writes it (`"round"`,
/// `"source-over"`). A name that is none of `T`'s is kept as given: a setter ignores it, as Chrome
/// does, and an argument fails as TypeScript throws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keyword<T>(Result<T, Box<str>>);

impl<T> Keyword<T> {
    /// Its value; `None` for a name that is none of `T`'s.
    pub(crate) fn value(self) -> Option<T> {
        self.0.ok()
    }

    /// Its value, or the name given when it is none.
    pub(crate) fn named(self) -> Result<T, Box<str>> {
        self.0
    }
}

macro_rules! keywords {
    ($($ty:ty { $($name:literal => $value:expr),* $(,)? })*) => {
        $(
            impl From<$ty> for Keyword<$ty> {
                fn from(value: $ty) -> Self {
                    Self(Ok(value))
                }
            }

            impl From<&str> for Keyword<$ty> {
                fn from(name: &str) -> Self {
                    Self(match name {
                        $($name => Ok($value),)*
                        _ => Err(name.into()),
                    })
                }
            }
        )*
    };
}

keywords! {
    LineCap { "butt" => LineCap::Butt, "round" => LineCap::Round, "square" => LineCap::Square }
    LineJoin { "miter" => LineJoin::Miter, "round" => LineJoin::Round, "bevel" => LineJoin::Bevel }
    FillRule { "nonzero" => FillRule::NonZero, "evenodd" => FillRule::EvenOdd }
    TextAlign { "start" => TextAlign::Start, "end" => TextAlign::End, "left" => TextAlign::Left, "right" => TextAlign::Right, "center" => TextAlign::Center }
    TextBaseline {
        "alphabetic" => TextBaseline::Alphabetic, "top" => TextBaseline::Top, "hanging" => TextBaseline::Hanging,
        "middle" => TextBaseline::Middle, "ideographic" => TextBaseline::Ideographic, "bottom" => TextBaseline::Bottom,
    }
    Direction { "ltr" => Direction::Ltr, "rtl" => Direction::Rtl, "inherit" => Direction::Inherit }
    FontKerning { "auto" => FontKerning::Auto, "normal" => FontKerning::Normal, "none" => FontKerning::None }
    FontVariantCaps {
        "normal" => FontVariantCaps::Normal, "small-caps" => FontVariantCaps::SmallCaps, "all-small-caps" => FontVariantCaps::AllSmallCaps,
        "petite-caps" => FontVariantCaps::PetiteCaps, "all-petite-caps" => FontVariantCaps::AllPetiteCaps,
        "unicase" => FontVariantCaps::Unicase, "titling-caps" => FontVariantCaps::TitlingCaps,
    }
    TextRendering {
        "auto" => TextRendering::Auto, "optimizeSpeed" => TextRendering::OptimizeSpeed,
        "optimizeLegibility" => TextRendering::OptimizeLegibility, "geometricPrecision" => TextRendering::GeometricPrecision,
    }
    ImageSmoothingQuality { "low" => ImageSmoothingQuality::Low, "medium" => ImageSmoothingQuality::Medium, "high" => ImageSmoothingQuality::High }
    Repetition { "repeat" => Repetition::Repeat, "" => Repetition::Repeat, "repeat-x" => Repetition::RepeatX, "repeat-y" => Repetition::RepeatY, "no-repeat" => Repetition::NoRepeat }
    // "normal" is the blend mode source-over composites with.
    CompositeOperation {
        "source-over" => CompositeOperation::SourceOver, "normal" => CompositeOperation::SourceOver,
        "source-in" => CompositeOperation::SourceIn, "source-out" => CompositeOperation::SourceOut,
        "source-atop" => CompositeOperation::SourceAtop, "destination-over" => CompositeOperation::DestinationOver,
        "destination-in" => CompositeOperation::DestinationIn, "destination-out" => CompositeOperation::DestinationOut,
        "destination-atop" => CompositeOperation::DestinationAtop, "lighter" => CompositeOperation::Lighter,
        "copy" => CompositeOperation::Copy, "xor" => CompositeOperation::Xor, "multiply" => CompositeOperation::Multiply,
        "screen" => CompositeOperation::Screen, "overlay" => CompositeOperation::Overlay, "darken" => CompositeOperation::Darken,
        "lighten" => CompositeOperation::Lighten, "color-dodge" => CompositeOperation::ColorDodge,
        "color-burn" => CompositeOperation::ColorBurn, "hard-light" => CompositeOperation::HardLight,
        "soft-light" => CompositeOperation::SoftLight, "difference" => CompositeOperation::Difference,
        "exclusion" => CompositeOperation::Exclusion, "hue" => CompositeOperation::Hue,
        "saturation" => CompositeOperation::Saturation, "color" => CompositeOperation::Color,
        "luminosity" => CompositeOperation::Luminosity, "clear" => CompositeOperation::Clear,
    }
}

impl From<FontStretch> for Keyword<FontStretch> {
    fn from(value: FontStretch) -> Self {
        Self(Ok(value))
    }
}

impl From<&str> for Keyword<FontStretch> {
    fn from(name: &str) -> Self {
        Self(FontStretch::keyword(name).ok_or_else(|| name.into()))
    }
}

thread_local! {
    static COLOURS: RefCell<FxHashMap<String, u32>> = RefCell::new(FxHashMap::default());
}

fn word(colour: Rgba) -> u32 {
    u32::from_le_bytes([colour.r, colour.g, colour.b, colour.a])
}

/// The system's accent and forced palette, as the system colours of a canvas's colours read them.
pub(crate) fn system_colors() -> SystemAppearance {
    let appearance = crate::api::system_appearance();
    let forced = appearance.forced_colors.and_then(|forced| {
        Some(SystemColors {
            canvas: parse_color(&forced.canvas)?,
            canvas_text: parse_color(&forced.canvas_text)?,
            highlight: parse_color(&forced.highlight)?,
            highlight_text: parse_color(&forced.highlight_text)?,
            button_face: parse_color(&forced.button_face)?,
            button_text: parse_color(&forced.button_text)?,
            gray_text: parse_color(&forced.gray_text)?,
            link_text: parse_color(&forced.link_text)?,
        })
    });
    SystemAppearance {
        accent: appearance.accent_color.as_deref().and_then(parse_color),
        forced,
    }
}

/// `colour` as an RGBA word (R in the low byte, straight alpha), and whether it reads nothing of
/// where it is painted (then it can be kept); `None` when it is no colour. As Chrome's canvas
/// reads it (`parse_color_in`): `currentcolor` is `current` (the canvas element's colour, black
/// without one), the system colours are the system's, and no scheme picks a `light-dark()` side.
fn colour_in(colour: &str, current: impl FnOnce() -> Rgba) -> Option<(u32, bool)> {
    if let Some(fixed) = parse_color(colour) {
        return Some((word(fixed), true));
    }
    let system = system_colors();
    let scope = ColorScope {
        current: Some(current()),
        dark: None,
        system: Some(&system),
    };
    parse_color_in(colour, &scope).map(|read| (word(read), false))
}

/// A CSS colour as an RGBA word (R in the low byte, straight alpha); `None` when it is none.
/// `currentcolor` reads `current` (see `colour_in`).
pub(crate) fn rgba_of(colour: &str, current: impl FnOnce() -> Rgba) -> Option<u32> {
    if let Some(rgba) = COLOURS.with_borrow(|colours| colours.get(colour).copied()) {
        return Some(rgba);
    }
    let (rgba, fixed) = colour_in(colour, current)?;
    if fixed {
        COLOURS.with_borrow_mut(|colours| {
            if colours.len() >= 4096 {
                colours.clear();
            }
            colours.insert(colour.to_string(), rgba);
        });
    }
    Some(rgba)
}

/// `rgba` with its alpha times `alpha`.
pub(crate) fn with_alpha(rgba: u32, alpha: f64) -> u32 {
    if alpha == 1.0 {
        return rgba;
    }
    (rgba & 0x00ff_ffff) | ((((rgba >> 24) as f64 * alpha).round() as u32) << 24)
}

struct Gradient {
    kind: CanvasGradientKind,
    coords: [f64; 6],
    /// The stops as `add_color_stop` gave them.
    given: Vec<(f64, String)>,
    /// Offsets and RGBA, sorted by offset (equal offsets keep their order), as a paint holds them.
    stops: Vec<(f64, u32)>,
    held: Option<Arc<[(f32, u32)]>>,
}

/// A gradient paint: its stops can be added after it paints, as in HTML (each fill reads them
/// as they are then). Clones are the same gradient.
#[derive(Clone)]
pub struct CanvasGradient(Rc<RefCell<Gradient>>);

impl std::fmt::Debug for CanvasGradient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gradient = self.0.borrow();
        f.debug_struct("CanvasGradient")
            .field("kind", &gradient.kind)
            .field("stops", &gradient.given)
            .finish()
    }
}

impl PartialEq for CanvasGradient {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl CanvasGradient {
    pub(crate) fn new(kind: CanvasGradientKind, coords: &[f64]) -> Self {
        let mut all = [0.0; 6];
        all[..coords.len()].copy_from_slice(coords);
        Self(Rc::new(RefCell::new(Gradient {
            kind,
            coords: all,
            given: Vec::new(),
            stops: Vec::new(),
            held: None,
        })))
    }

    /// A stop at `offset` (0 to 1) of the CSS colour `color`. A gradient is no element's:
    /// `currentcolor` is black, as in HTML.
    pub fn add_color_stop(&self, offset: f64, color: &str) -> Result<(), Error> {
        if !(0.0..=1.0).contains(&offset) {
            return super::super::invalid("add_color_stop offset must be between 0 and 1");
        }
        let Some(rgba) = rgba_of(color, || Rgba::BLACK) else {
            return super::super::invalid(format!("add_color_stop: invalid colour {color:?}"));
        };
        let mut gradient = self.0.borrow_mut();
        gradient.given.push((offset, color.to_string()));
        let at = gradient
            .stops
            .iter()
            .rposition(|(held, _)| *held <= offset)
            .map_or(0, |at| at + 1);
        gradient.stops.insert(at, (offset, rgba));
        gradient.held = None;
        Ok(())
    }

    /// The stops as given: offset and colour.
    pub fn stops(&self) -> Vec<(f64, String)> {
        self.0.borrow().given.clone()
    }

    pub(crate) fn kind(&self) -> CanvasGradientKind {
        self.0.borrow().kind
    }

    pub(crate) fn coords(&self) -> [f32; 6] {
        self.0.borrow().coords.map(|value| value as f32)
    }

    /// The first stop's colour: what a text painted with it shows.
    pub(crate) fn first(&self) -> Option<u32> {
        self.0.borrow().stops.first().map(|(_, rgba)| *rgba)
    }

    pub(crate) fn held_stops(&self) -> Arc<[(f32, u32)]> {
        let mut gradient = self.0.borrow_mut();
        if let Some(held) = &gradient.held {
            return held.clone();
        }
        let held: Arc<[(f32, u32)]> = gradient
            .stops
            .iter()
            .map(|&(offset, rgba)| (offset as f32, rgba))
            .collect();
        gradient.held = Some(held.clone());
        held
    }
}

pub(crate) struct Pattern {
    pub source: super::Source,
    pub repetition: Repetition,
    /// Pattern space to user space.
    pub matrix: Matrix,
}

/// `createPattern`'s paint: its image tiled in the user space of the fill or stroke that paints
/// with it, through the matrix `set_transform` gives. Clones are the same pattern.
#[derive(Clone)]
pub struct CanvasPattern(pub(crate) Rc<RefCell<Pattern>>);

impl std::fmt::Debug for CanvasPattern {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanvasPattern")
            .field("repetition", &self.0.borrow().repetition)
            .finish()
    }
}

impl PartialEq for CanvasPattern {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl CanvasPattern {
    /// The matrix from the pattern's space to the user space it paints in; the identity when
    /// `None`. One that is not finite is ignored.
    pub fn set_transform(&self, transform: Option<Matrix2D>) {
        let matrix = transform.map_or(IDENTITY, Matrix2D::coeffs);
        if matrix.iter().all(|value| value.is_finite()) {
            self.0.borrow_mut().matrix = matrix;
        }
    }
}

/// `fillStyle` and `strokeStyle`: a CSS colour, a gradient or a pattern.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasStyle {
    Color(String),
    Gradient(CanvasGradient),
    Pattern(CanvasPattern),
}

impl From<&str> for CanvasStyle {
    fn from(color: &str) -> Self {
        Self::Color(color.to_string())
    }
}

impl From<String> for CanvasStyle {
    fn from(color: String) -> Self {
        Self::Color(color)
    }
}

impl From<CanvasGradient> for CanvasStyle {
    fn from(gradient: CanvasGradient) -> Self {
        Self::Gradient(gradient)
    }
}

impl From<CanvasPattern> for CanvasStyle {
    fn from(pattern: CanvasPattern) -> Self {
        Self::Pattern(pattern)
    }
}

/// What a style paints with: an RGBA word, a gradient or a pattern.
#[derive(Clone, PartialEq)]
pub(crate) enum Paint {
    Solid(u32),
    Gradient(CanvasGradient),
    Pattern(CanvasPattern),
}

impl Paint {
    /// What `style` paints with; `None` for a colour that is none. `currentcolor` reads `current`.
    pub(crate) fn of(style: &CanvasStyle, current: impl FnOnce() -> Rgba) -> Option<Self> {
        Some(match style {
            CanvasStyle::Color(color) => Self::Solid(rgba_of(color, current)?),
            CanvasStyle::Gradient(gradient) => Self::Gradient(gradient.clone()),
            CanvasStyle::Pattern(pattern) => Self::Pattern(pattern.clone()),
        })
    }
}

/// CSS px per unit of the absolute lengths (`filter`).
fn filter_length(unit: &str) -> Option<f64> {
    Some(match unit {
        "px" => 1.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        _ => return None,
    })
}

fn angle(unit: &str) -> Option<f64> {
    Some(match unit {
        "deg" => 1.0,
        "rad" => 180.0 / std::f64::consts::PI,
        "grad" => 0.9,
        "turn" => 360.0,
        _ => return None,
    })
}

/// A token as `[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?` then `[a-z%]*` (case-insensitive): its number
/// text and unit.
fn number_unit(token: &str) -> Option<(f64, &str)> {
    let bytes = token.as_bytes();
    let mut at = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = |at: &mut usize| {
        let from = *at;
        while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
        }
        *at - from
    };
    if digits(&mut at) > 0 {
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            digits(&mut at);
        }
    } else if bytes.get(at) == Some(&b'.') {
        at += 1;
        if digits(&mut at) == 0 {
            return None;
        }
    } else {
        return None;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        let mut exponent = at + 1;
        if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        if digits(&mut exponent) > 0 {
            at = exponent;
        }
    }
    let unit = &token[at..];
    if !unit
        .bytes()
        .all(|byte| byte.is_ascii_alphabetic() || byte == b'%')
    {
        return None;
    }
    let text = token[..at].trim_end_matches('.');
    let value = if text.is_empty() {
        None
    } else {
        token[..at].trim_end_matches('.').parse::<f64>().ok()
    }?;
    Some((value, unit))
}

/// A number with a unit `units` takes, a unitless 0, or `None`.
fn dimension(token: &str, units: fn(&str) -> Option<f64>) -> Option<f64> {
    let (value, unit) = number_unit(token)?;
    if unit.is_empty() {
        return (value == 0.0).then_some(0.0);
    }
    units(&unit.to_ascii_lowercase()).map(|factor| value * factor)
}

/// `s` split at the whitespace outside parentheses.
fn tokens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, None);
    for (at, c) in s.char_indices() {
        if depth == 0 && c.is_whitespace() {
            if let Some(from) = start.take() {
                out.push(&s[from..at]);
            }
            continue;
        }
        start.get_or_insert(at);
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth -= 1;
        }
    }
    if let Some(from) = start {
        out.push(&s[from..]);
    }
    out
}

/// What a `filter` value filters through.
pub(crate) type Filters = Option<Arc<[CanvasFilter]>>;

thread_local! {
    static FILTERS: RefCell<FxHashMap<String, Option<Filters>>> = RefCell::new(FxHashMap::default());
}

/// A `filter` value's functions: `Some(None)` when it filters nothing (`none`), `None` when it is
/// not a filter. `url()` filters are not drawn: they filter nothing here. A `drop-shadow()`
/// colour's `currentcolor` reads `current` (see `colour_in`).
pub(crate) fn filters(value: &str, current: impl Fn() -> Rgba) -> Option<Filters> {
    if let Some(known) = FILTERS.with_borrow(|filters| filters.get(value).cloned()) {
        return known;
    }
    let mut fixed = true;
    let parsed = parse_filters(value, &mut |colour| {
        let (rgba, own) = colour_in(colour, &current)?;
        fixed &= own;
        Some(rgba)
    });
    if fixed {
        FILTERS.with_borrow_mut(|filters| {
            if filters.len() >= 1024 {
                filters.clear();
            }
            filters.insert(value.to_string(), parsed.clone());
        });
    }
    parsed
}

fn parse_filters(value: &str, colour: &mut dyn FnMut(&str) -> Option<u32>) -> Option<Filters> {
    let mut rest = value.trim();
    if rest.is_empty() {
        return None;
    }
    if rest.eq_ignore_ascii_case("none") {
        rest = "";
    }
    let mut functions = Vec::new();
    while !rest.is_empty() {
        let name_end = rest
            .find(|c: char| !(c.is_ascii_alphabetic() || c == '-'))
            .unwrap_or(rest.len());
        if name_end == 0 || rest.as_bytes().get(name_end) != Some(&b'(') {
            return None;
        }
        let mut depth = 1;
        let mut end = None;
        for (at, c) in rest[name_end + 1..].char_indices() {
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    end = Some(name_end + 1 + at);
                    break;
                }
            }
        }
        let end = end?;
        let name = rest[..name_end].to_ascii_lowercase();
        let args = tokens(&rest[name_end + 1..end]);
        rest = rest[end + 1..].trim_start();
        if name == "url" {
            continue;
        }
        let amount = || -> Option<f64> {
            let (value, unit) = match args.as_slice() {
                [] => return Some(1.0),
                [arg] => number_unit(arg)?,
                _ => return None,
            };
            let amount = match unit {
                "" => value,
                "%" => value / 100.0,
                _ => return None,
            };
            (amount >= 0.0).then_some(amount)
        };
        functions.push(match name.as_str() {
            "blur" | "hue-rotate" => {
                let blur = name == "blur";
                let value = match args.as_slice() {
                    [] => 0.0,
                    [arg] => dimension(arg, if blur { filter_length } else { angle })?,
                    _ => return None,
                };
                if blur && value < 0.0 {
                    return None;
                }
                if blur {
                    CanvasFilter::Blur(value as f32)
                } else {
                    CanvasFilter::HueRotate(value as f32)
                }
            }
            "brightness" => CanvasFilter::Brightness(amount()? as f32),
            "contrast" => CanvasFilter::Contrast(amount()? as f32),
            "grayscale" => CanvasFilter::Grayscale(amount()? as f32),
            "invert" => CanvasFilter::Invert(amount()? as f32),
            "opacity" => CanvasFilter::Opacity(amount()? as f32),
            "saturate" => CanvasFilter::Saturate(amount()? as f32),
            "sepia" => CanvasFilter::Sepia(amount()? as f32),
            "drop-shadow" => {
                // `<color>? && <length>{2,3}`: the colour before or after the lengths; black without one.
                let mut lengths: Vec<Option<f64>> = args
                    .iter()
                    .map(|token| dimension(token, filter_length))
                    .collect();
                let colours: Vec<usize> = lengths
                    .iter()
                    .enumerate()
                    .filter(|(_, length)| length.is_none())
                    .map(|(at, _)| at)
                    .collect();
                let at = colours.first().copied();
                let rgba = match at {
                    None => Some(0xff00_0000),
                    Some(at) => colour(args[at]),
                };
                if let Some(at) = at {
                    lengths.remove(at);
                }
                let lengths: Vec<f64> = lengths.into_iter().flatten().collect();
                if colours.len() > 1
                    || at.is_some_and(|at| at != 0 && at != args.len() - 1)
                    || !(2..=3).contains(&lengths.len())
                    || lengths.get(2).copied().unwrap_or(0.0) < 0.0
                {
                    return None;
                }
                let rgba = rgba?;
                // The deviation itself (Filter Effects), not a blur radius as a shadow's is.
                CanvasFilter::DropShadow {
                    x: lengths[0] as f32,
                    y: lengths[1] as f32,
                    sigma: lengths.get(2).copied().unwrap_or(0.0) as f32,
                    rgba,
                }
            }
            _ => return None,
        });
    }
    Some((!functions.is_empty()).then(|| functions.into()))
}

/// A font as the `font` shorthand sets it, its whole family list kept.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FontSpec {
    pub size: f64,
    pub weight: f64,
    pub italic: bool,
    pub family: String,
    pub small_caps: bool,
    pub stretch: FontStretch,
}

/// A `font` value's parts (`weight` `None` when it names none); `None` when it is not a font.
pub(crate) fn font_parts(font: &str) -> Option<(FontSpec, Option<f64>)> {
    // The lazy `^\s*((?:[a-z0-9-]+\s+)*?)([\d.]+)px(?:/[\d.]+\w*)?\s+(.+?)\s*$`: the first word
    // that is a size with a family after it is the size.
    let mut words: Vec<&str> = Vec::new();
    let mut rest = font.trim_start();
    loop {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        let family = after.trim();
        if word.is_empty() || family.is_empty() {
            return None;
        }
        if let Some(size) = size_of(word) {
            return font_words(&words, size, family);
        }
        if !word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
        words.push(word);
        rest = after.trim_start();
    }
}

/// The style, variant, weight and width keywords before a font's size, each kind once.
fn font_words(words: &[&str], size: f64, family: &str) -> Option<(FontSpec, Option<f64>)> {
    let mut parts = FontSpec {
        size,
        weight: 400.0,
        italic: false,
        family: family.to_string(),
        small_caps: false,
        stretch: FontStretch::Normal,
    };
    let mut weight = None;
    let mut seen: Vec<&str> = Vec::new();
    if words.len() > 4 {
        return None;
    }
    for word in words {
        let word = word.to_ascii_lowercase();
        let kind = match word.as_str() {
            "normal" => continue,
            "italic" | "oblique" => {
                parts.italic = true;
                "style"
            }
            "small-caps" => {
                parts.small_caps = true;
                "variant"
            }
            "bold" | "bolder" => {
                weight = Some(700.0);
                "weight"
            }
            // Relative to the inherited weight, which is 400 for a canvas font: CSS Fonts' table
            // makes `lighter` of 400 100.
            "lighter" => {
                weight = Some(100.0);
                "weight"
            }
            other
                if other.len() == 3
                    && other.ends_with("00")
                    && (b'1'..=b'9').contains(&other.as_bytes()[0]) =>
            {
                weight = other.parse().ok();
                "weight"
            }
            other => {
                parts.stretch = FontStretch::keyword(other)?;
                "stretch"
            }
        };
        if seen.contains(&kind) {
            return None;
        }
        seen.push(kind);
    }
    Some((parts, weight))
}

/// A size word `[\d.]+px(/[\d.]+\w*)?` (case-insensitive): its px.
fn size_of(word: &str) -> Option<f64> {
    let digits = word
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(word.len());
    if digits == 0
        || !word[digits..]
            .get(..2)
            .is_some_and(|px| px.eq_ignore_ascii_case("px"))
    {
        return None;
    }
    let after = &word[digits + 2..];
    if let Some(line) = after.strip_prefix('/') {
        let height = line
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(line.len());
        if height == 0
            || !line[height..]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return None;
        }
    } else if !after.is_empty() {
        return None;
    }
    Some(js_number(&word[..digits]))
}

/// `Number(text)` of digits and dots: NaN unless it is one number.
fn js_number(text: &str) -> f64 {
    if text == "." || text.matches('.').count() > 1 {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
}

thread_local! {
    static FONTS: RefCell<FxHashMap<String, Option<FontSpec>>> = RefCell::new(FxHashMap::default());
}

/// The font a `font` value sets; `None` when it is not a font.
pub(crate) fn font_spec(font: &str) -> Option<FontSpec> {
    if let Some(known) = FONTS.with_borrow(|fonts| fonts.get(font).cloned()) {
        return known;
    }
    let spec = font_parts(font)
        .filter(|(parts, _)| parts.size > 0.0 && parts.size <= 10_000.0)
        .map(|(parts, weight)| FontSpec {
            weight: weight.unwrap_or(400.0),
            ..parts
        });
    FONTS.with_borrow_mut(|fonts| {
        if fonts.len() >= 1024 {
            fonts.clear();
        }
        fonts.insert(font.to_string(), spec.clone());
    });
    spec
}

pub(crate) const DEFAULT_FONT: &str = "10px sans-serif";

/// A `letterSpacing` or `wordSpacing` length: its number (an f32, as in Chromium) and lowercase
/// unit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Length {
    pub value: f32,
    pub unit: String,
}

impl Length {
    pub(crate) fn zero() -> Self {
        Self {
            value: 0.0,
            unit: "px".into(),
        }
    }

    /// As Chromium takes it: one CSS dimension token with a length unit.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (value, unit) = number_unit(text)?;
        // `[+-]?(\d+(\.\d+)?|\.\d+)(e[+-]?\d+)?` then letters: a point has digits after it.
        let number = &text[..text.len() - unit.len()];
        if number
            .find('.')
            .is_some_and(|point| !number[point + 1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            return None;
        }
        let unit = unit.to_ascii_lowercase();
        if unit.is_empty() || unit.contains('%') || !(absolute(&unit).is_some() || relative(&unit))
        {
            return None;
        }
        let value = value as f32;
        value.is_finite().then_some(Self { value, unit })
    }

    /// As Chromium serializes it: six significant digits, trailing zeros dropped.
    pub(crate) fn serialize(&self) -> String {
        if self.value == 0.0 {
            return format!("0{}", self.unit);
        }
        format!("{}{}", precision6(f64::from(self.value)), self.unit)
    }
}

/// JavaScript's `toPrecision(6)` of an f32's value, trailing zeros of a fixed form dropped: the
/// value exactly, rounded to six significant digits with a tie going up, as the spec picks the
/// larger of two nearest (Rust's own rounding sends a tie to even).
fn precision6(value: f64) -> String {
    // Every digit of an f32's value: it has at most 112 significant ones.
    let exact = format!("{:.120e}", value.abs());
    let (digits, power) = exact.split_once('e').unwrap_or((&exact, "0"));
    let mut power: i32 = power.parse().unwrap_or(0);
    let digits: Vec<u8> = digits
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| digit - b'0')
        .collect();
    let mut kept = digits[..6].to_vec();
    if digits[6] >= 5 {
        match kept.iter().rposition(|&digit| digit != 9) {
            Some(at) => {
                kept[at] += 1;
                kept[at + 1..].fill(0);
            }
            None => {
                kept = vec![1, 0, 0, 0, 0, 0];
                power += 1;
            }
        }
    }
    let n: String = kept.iter().map(|&digit| char::from(b'0' + digit)).collect();
    let sign = if value < 0.0 { "-" } else { "" };
    if !(-6..6).contains(&power) {
        return format!(
            "{sign}{}.{}e{}{}",
            &n[..1],
            &n[1..],
            if power < 0 { '-' } else { '+' },
            power.abs()
        );
    }
    let fixed = match power {
        5 => n,
        0.. => format!("{}.{}", &n[..=power as usize], &n[power as usize + 1..]),
        _ => format!("0.{}{n}", "0".repeat((-power - 1) as usize)),
    };
    let fixed = if fixed.contains('.') {
        fixed.trim_end_matches('0').trim_end_matches('.')
    } else {
        &fixed
    };
    format!("{sign}{fixed}")
}

/// CSS px per unit of an absolute length.
fn absolute(unit: &str) -> Option<f64> {
    Some(match unit {
        "px" => 1.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    })
}

/// The CSS length units beyond the absolute ones: Chromium's canvas resolves the font-relative
/// ones against its font and, with no element, the line-height, viewport and container ones to 0.
fn relative(unit: &str) -> bool {
    const FONT: [&str; 12] = [
        "em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh",
    ];
    const VIEW: [&str; 6] = ["vw", "vh", "vi", "vb", "vmin", "vmax"];
    const CONTAINER: [&str; 6] = ["cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax"];
    FONT.contains(&unit)
        || CONTAINER.contains(&unit)
        || ["", "s", "l", "d"].iter().any(|prefix| {
            unit.strip_prefix(prefix)
                .is_some_and(|rest| VIEW.contains(&rest))
        })
}

/// `length` in CSS px in `font` (`measure`: a text's metrics in it), as the text it spaces draws.
pub(crate) fn length_px(
    length: &Length,
    font: &FontSpec,
    measure: impl Fn(&str) -> [f32; 7],
) -> f32 {
    if length.value == 0.0 {
        return 0.0;
    }
    let value = f64::from(length.value);
    let px = match length.unit.as_str() {
        unit if absolute(unit).is_some() => value * absolute(unit).unwrap_or(1.0),
        "em" | "rem" | "ic" | "ric" => value * font.size,
        // The x-height, the advance of "0" and the cap height, from the glyphs that show them.
        "ex" | "rex" => value * f64::from(measure("x")[3]),
        "ch" | "rch" => value * f64::from(measure("0")[0]),
        "cap" | "rcap" => value * f64::from(measure("H")[3]),
        _ => 0.0,
    } as f32;
    if px.is_finite() { px } else { 0.0 }
}
