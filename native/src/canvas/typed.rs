//! A Rust app's canvas drawings (rust/tarve's 2D context makes them): the ops a list's words
//! hold (see `super`), as values, drawn by the same code with no list between them. A drawing
//! is checked once, when it arrives (`CanvasList::typed`), as a list is. Numbers are the f32s a
//! list holds; paths are in bitmap pixels, as a list's.
use super::*;
use crate::protocol::CanvasImageSource;

pub use super::{Caps as CanvasCaps, TextStyle as CanvasTextStyle};

/// What a `<canvas>` or an offscreen bitmap draws: a list's header, its ops and the images
/// they name by index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CanvasDrawing {
    pub width: u32,
    pub height: u32,
    /// It starts by clearing the bitmap.
    pub clears: bool,
    /// The canvas is opaque (a context made with `alpha: false`).
    pub opaque: bool,
    pub ops: Vec<CanvasOp>,
    pub images: Vec<CanvasImageSource>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasFillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasLineCap {
    #[default]
    Butt = 0,
    Round = 1,
    Square = 2,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasLineJoin {
    #[default]
    Miter = 0,
    Round = 1,
    Bevel = 2,
}

/// `globalCompositeOperation`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasComposite {
    #[default]
    SourceOver = 0,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasGradientKind {
    /// Coordinates x0, y0, x1, y1.
    Linear,
    /// Coordinates x0, y0, r0, x1, y1, r1.
    Radial,
    /// Coordinates start angle, x, y.
    Conic,
}

/// What a fill, a stroke or a pattern-painted text paints with.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasPaint {
    /// RGBA, R in the low byte, straight alpha, the global alpha applied.
    Solid(u32),
    /// In user space; `coords` past the kind's count are unused. Stops: offset and RGBA, sorted.
    Gradient {
        kind: CanvasGradientKind,
        coords: [f32; 6],
        alpha: f32,
        stops: Arc<[(f32, u32)]>,
    },
    /// The image `image` tiled: `sampling` as an `IMAGE` op's, `matrix` pattern space to user
    /// space.
    Pattern {
        image: u32,
        repeat_x: bool,
        repeat_y: bool,
        sampling: u8,
        matrix: [f32; 6],
        alpha: f32,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasTextAlign {
    #[default]
    Start = 0,
    End = 1,
    Left = 2,
    Right = 3,
    Center = 4,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanvasTextBaseline {
    #[default]
    Alphabetic = 0,
    Top = 1,
    Hanging = 2,
    Middle = 3,
    Ideographic = 4,
    Bottom = 5,
}

/// `fillText` and `strokeText`.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasText {
    pub align: CanvasTextAlign,
    pub baseline: CanvasTextBaseline,
    pub stroke: bool,
    pub italic: bool,
    pub max_width: Option<f32>,
    /// RGBA as a solid paint's.
    pub rgba: u32,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub weight: f32,
    pub line_width: f32,
    pub family: String,
    pub text: String,
}

/// `drawImage`: the image `image` at `x`, `y`, `size` wide and high (its own by default), its
/// `source` rect (x, y, width, height) alone when given. `sampling`: bits 0 and 1 the quality
/// (0 low, 1 medium, 2 high, 3 unsmoothed), bit 2 an image decoded from a file.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasDrawImage {
    pub image: u32,
    pub sampling: u8,
    pub alpha: f32,
    pub x: f32,
    pub y: f32,
    pub size: Option<[f32; 2]>,
    pub source: Option<[f32; 4]>,
}

/// A `filter` function. Lengths are bitmap pixels; amounts are shares (1 = 100%).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CanvasFilter {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    /// Degrees.
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    Saturate(f32),
    Sepia(f32),
    /// `sigma`: the deviation itself.
    DropShadow {
        x: f32,
        y: f32,
        sigma: f32,
        rgba: u32,
    },
}

/// An op, as a list's word ops (`super`) are.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasOp {
    Fill {
        rule: CanvasFillRule,
        paint: CanvasPaint,
        path: BezPath,
    },
    Stroke {
        paint: CanvasPaint,
        cap: CanvasLineCap,
        join: CanvasLineJoin,
        width: f32,
        miter_limit: f32,
        dash_offset: f32,
        dashes: Vec<f32>,
        path: BezPath,
    },
    Text(Box<CanvasText>),
    Image(CanvasDrawImage),
    /// `putImageData`: straight-alpha RGBA rows replacing the rect's pixels.
    Pixels {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// Four corners (x, y pairs).
    Clear([f32; 8]),
    /// a, b, c, d, e, f.
    Transform([f32; 6]),
    Clip {
        rule: CanvasFillRule,
        path: BezPath,
    },
    /// How many of the last clips to drop.
    Unclip(u32),
    Composite(CanvasComposite),
    Shadow {
        rgba: u32,
        blur: f32,
        x: f32,
        y: f32,
    },
    Filter(Vec<CanvasFilter>),
    TextPaint(CanvasPaint),
    TextStyle(CanvasTextStyle),
    /// x0, y0, x1, y1.
    Reveal([f32; 4]),
}

/// A finite number: what kurbo and vello_cpu take.
#[cfg(feature = "rust-host")]
fn number(value: f32) -> Result<f64, String> {
    if value.is_finite() {
        Ok(f64::from(value))
    } else {
        Err("Canvas drawing holds a number that is not finite".into())
    }
}

#[cfg(feature = "rust-host")]
fn numbers<const N: usize>(values: &[f32; N]) -> Result<[f64; N], String> {
    let mut out = [0.0; N];
    for (out, value) in out.iter_mut().zip(values) {
        *out = number(*value)?;
    }
    Ok(out)
}

#[cfg(feature = "rust-host")]
fn rule(rule: CanvasFillRule) -> Fill {
    match rule {
        CanvasFillRule::NonZero => Fill::NonZero,
        CanvasFillRule::EvenOdd => Fill::EvenOdd,
    }
}

/// A path whose points are all finite.
#[cfg(feature = "rust-host")]
fn path(path: &BezPath, checked: bool) -> Result<PathRef<'_>, String> {
    if !checked
        && path.elements().iter().any(|element| {
            let points: &[Point] = match element {
                PathEl::MoveTo(a) | PathEl::LineTo(a) => &[*a],
                PathEl::QuadTo(a, b) => &[*a, *b],
                PathEl::CurveTo(a, b, c) => &[*a, *b, *c],
                PathEl::ClosePath => &[],
            };
            points.iter().any(|point| !point.is_finite())
        })
    {
        return Err("Canvas drawing holds a number that is not finite".into());
    }
    Ok(PathRef::Built(path))
}

#[cfg(feature = "rust-host")]
fn paint(paint: &CanvasPaint) -> Result<Paint<'_>, String> {
    Ok(match paint {
        CanvasPaint::Solid(rgba) => Paint::Solid(color(*rgba)),
        CanvasPaint::Gradient {
            kind,
            coords,
            alpha,
            stops,
        } => {
            let (kind, count) = match kind {
                CanvasGradientKind::Linear => (GradientKind::Linear, 4),
                CanvasGradientKind::Radial => (GradientKind::Radial, 6),
                CanvasGradientKind::Conic => (GradientKind::Conic, 3),
            };
            let mut placed = [0.0; 6];
            for (placed, value) in placed[..count].iter_mut().zip(coords) {
                *placed = number(*value)?;
            }
            if stops.iter().any(|(offset, _)| !offset.is_finite()) {
                return Err("Canvas gradient stop offset is not finite".into());
            }
            Paint::Gradient {
                kind,
                coords: placed,
                alpha: number(*alpha)? as f32,
                stops: Stops::Typed(stops),
            }
        }
        CanvasPaint::Pattern {
            image,
            repeat_x,
            repeat_y,
            sampling,
            matrix,
            alpha,
        } => Paint::Pattern(pattern::Pattern::new(
            *image as usize,
            (*repeat_x, *repeat_y),
            sampling::Sampling::new(*sampling)?,
            Affine::new(numbers(matrix)?),
            number(*alpha)? as f32,
        )),
    })
}

#[cfg(feature = "rust-host")]
impl CanvasOp {
    /// The op as a list's would be read; `checked`: its paths were checked already.
    pub(super) fn op(&self, checked: bool) -> Result<Op<'_>, String> {
        Ok(match self {
            Self::Fill {
                rule: fill,
                paint: with,
                path: shape,
            } => Op::Fill {
                rule: rule(*fill),
                paint: paint(with)?,
                path: path(shape, checked)?,
            },
            Self::Stroke {
                paint: with,
                cap,
                join,
                width,
                miter_limit,
                dash_offset,
                dashes,
                path: shape,
            } => Op::Stroke {
                paint: paint(with)?,
                style: pen(
                    *cap as u8,
                    *join as u8,
                    [
                        number(*width)?,
                        number(*miter_limit)?,
                        number(*dash_offset)?,
                    ],
                    dashes.iter().map(|dash| number(*dash)),
                )?,
                path: path(shape, checked)?,
            },
            Self::Text(text) => {
                let (size, weight) = (number(text.size)? as f32, number(text.weight)? as f32);
                font_size(size, weight)?;
                let flags = if text.stroke { TEXT_STROKE } else { 0 }
                    | if text.max_width.is_some() {
                        TEXT_MAX_WIDTH
                    } else {
                        0
                    }
                    | if text.italic { TEXT_ITALIC } else { 0 };
                Op::Text(TextOp {
                    align: text.align as u8,
                    baseline: text.baseline as u8,
                    flags,
                    color: color(text.rgba),
                    x: number(text.x)?,
                    y: number(text.y)?,
                    font: CanvasFont {
                        family: &text.family,
                        size,
                        weight,
                        italic: text.italic,
                        style: TextStyle::default(),
                    },
                    max_width: number(text.max_width.unwrap_or(0.0))?,
                    line_width: number(text.line_width)?,
                    text: &text.text,
                })
            }
            Self::Image(image) => {
                let flags = if image.source.is_some() {
                    IMAGE_SOURCE
                } else {
                    0
                } | if image.size.is_some() { IMAGE_SIZE } else { 0 };
                let [width, height] = numbers(&image.size.unwrap_or_default())?;
                Op::Image(ImageOp {
                    flags,
                    sampling: sampling::Sampling::new(image.sampling)?,
                    index: image.image as usize,
                    alpha: number(image.alpha)? as f32,
                    dest: [number(image.x)?, number(image.y)?, width, height],
                    source: numbers(&image.source.unwrap_or_default())?,
                })
            }
            Self::Pixels {
                x,
                y,
                width,
                height,
                rgba,
            } => {
                pixels_size(*width, *height)?;
                if (*width as usize)
                    .checked_mul(*height as usize)
                    .and_then(|pixels| pixels.checked_mul(4))
                    != Some(rgba.len())
                {
                    return Err(format!(
                        "Canvas pixels are not RGBA rows of {width}x{height}"
                    ));
                }
                Op::Pixels {
                    x: f64::from(*x),
                    y: f64::from(*y),
                    width: *width,
                    height: *height,
                    rgba,
                }
            }
            Self::Clear(corners) => {
                let [a, b, c, d, e, f, g, h] = numbers(corners)?;
                Op::Clear([
                    Point::new(a, b),
                    Point::new(c, d),
                    Point::new(e, f),
                    Point::new(g, h),
                ])
            }
            Self::Transform(coeffs) => Op::Transform(Affine::new(numbers(coeffs)?)),
            Self::Clip {
                rule: fill,
                path: shape,
            } => Op::Clip {
                rule: rule(*fill),
                path: path(shape, checked)?,
            },
            Self::Unclip(count) => Op::Unclip(*count as usize),
            Self::Composite(mode) => Op::Composite(composite(*mode as u8)?),
            Self::Shadow { rgba, blur, x, y } => Op::Shadow(effects::Shadow::new(
                color(*rgba),
                number(*blur)?,
                vello::kurbo::Vec2::new(number(*x)?, number(*y)?),
            )?),
            Self::Filter(filters) => Op::Filter(
                filters
                    .iter()
                    .map(effects::typed_filter)
                    .collect::<Result<_, _>>()?,
            ),
            Self::TextPaint(with) => Op::TextPaint(paint(with)?),
            Self::TextStyle(style) => Op::TextStyle(style.checked()?),
            Self::Reveal(corners) => {
                let [x0, y0, x1, y1] = numbers(corners)?;
                Op::Reveal(Rect::from_points((x0, y0), (x1, y1)))
            }
        })
    }
}

#[cfg(feature = "rust-host")]
impl CanvasList {
    /// A drawing checked, as `new` checks a list, and the images its ops name.
    pub(crate) fn typed(drawing: CanvasDrawing) -> Result<(Self, Vec<CanvasImageSource>), String> {
        let CanvasDrawing {
            width,
            height,
            clears,
            opaque,
            ops,
            images,
        } = drawing;
        let list = Self::scanned(ListOps::Typed(ops), width, height, clears, opaque)?;
        Ok((list, images))
    }
}
