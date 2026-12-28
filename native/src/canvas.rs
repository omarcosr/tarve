//! `<canvas>`: as in HTML, a canvas is a bitmap of `width`×`height` pixels (`Bitmap`) that each
//! 2D context call draws on once. `packages/core/src/canvas.ts` records the calls as a list,
//! checked once when it arrives (`CanvasList::new`) and rasterized onto the bitmap
//! (`Bitmap::draw`) by vello_cpu whatever renderer shows the window, so a canvas holds the same
//! pixels on each, and in the browser build. The window shows the bitmap scaled to the canvas's
//! box (`Bitmap::frame`).
//!
//! The list is little-endian 32-bit words: a header (magic `TVCL`, `VERSION`, the bitmap's width
//! and height in pixels, flags: `CLEARS` when the list starts by clearing the bitmap, `OPAQUE`
//! when the canvas is opaque), then ops
//! to the end. An op is a word whose low byte is its code (`op`) and whose other bytes hold
//! small fields, then its payload:
//!
//! | op          | header bytes 1, 2, 3       | payload                                              |
//! |-------------|----------------------------|------------------------------------------------------|
//! | `FILL`      | rule (0 nonzero, 1 evenodd)| paint, path                                          |
//! | `STROKE`    | cap, join                  | paint, width, miter limit, dash offset, dash count, dashes, path |
//! | `TEXT`      | align, baseline, flags     | RGBA, x, y, size, weight, max width, line width, family, text |
//! | `IMAGE`     | flags, sampling (`sampling`)| image index, alpha, dx, dy, dw, dh, sx, sy, sw, sh  |
//! | `PIXELS`    |                            | x, y (i32), width, height, RGBA bytes                |
//! | `CLEAR`     |                            | four corners                                         |
//! | `TRANSFORM` |                            | a, b, c, d, e, f                                     |
//! | `COMPOSITE` | mode (`composite`)         |                                                      |
//! | `SHADOW`    |                            | RGBA, blur, x and y offsets (`effects`)              |
//! | `FILTER`    |                            | function count, functions (`effects`)                |
//! | `TEXT_PAINT`|                            | paint the next `TEXT`'s glyphs fill or stroke with   |
//! | `CLIP`      | rule (0 nonzero, 1 evenodd)| path                                                 |
//! | `UNCLIP`    |                            | how many clips to drop (u32)                         |
//! | `TEXT_STYLE`| flags, caps                | letter spacing, word spacing (px), stretch (`TextStyle`) |
//! | `REVEAL`    |                            | x0, y0, x1, y1: a box to scroll into view            |
//!
//! `CLIP` narrows the clip region to where its path (in bitmap pixels) holds as well, and
//! `UNCLIP` drops the clips pushed last: the ops after them, `CLEAR` included, paint inside every
//! clip held, but `PIXELS` replace pixels whatever the clip, as putImageData does. Each list
//! starts unclipped. `TEXT_STYLE` sets the text state the later `TEXT` ops shape with
//! (`TextStyle`); each list starts with the default one. `REVEAL` (`scrollPathIntoView`) draws
//! nothing: the canvas's scroll areas scroll to show its box, in bitmap pixels (`reveal`).
//!
//! Numbers are f32 unless said. Paths are in bitmap pixels (each point went through the
//! transform of when it was added, as in Canvas 2D): a word count, then verbs (`M` 0, `L` 1,
//! `Q` 2, `C` 3, `Z` 4) each followed by its points. `TRANSFORM` sets the matrix the later ops
//! read (a stroke's pen, a gradient, text, images); each list starts with the identity. A paint
//! is a kind word: 0 solid and an RGBA word (straight alpha, the global alpha applied), or a
//! gradient in user space, 1 linear (x0, y0, x1, y1), 2 radial (x0, y0, r0, x1, y1, r1) or 4
//! conic (start angle, x, y), then the global alpha, a stop count and the stops (offset, RGBA),
//! or 3 a pattern (`pattern`). An
//! RGBA word is R in its low byte. `SHADOW` and `FILTER` set the shadow and filter the later
//! fills, strokes, texts and images draw with (`effects`); each list starts without either.
//! A string is its UTF-8 length and bytes, padded to a word. A `CLEAR` clears the pixels
//! under its quad to transparent black; `PIXELS` (putImageData) replace those of their rect with
//! straight-alpha RGBA, unblended. `COMPOSITE` sets the `globalCompositeOperation` the later
//! fills, strokes, texts and images draw with; each list starts with source-over.
use std::collections::{HashMap as StdHashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parley::{FontContext, FontStyle, FontWeight, Layout, LayoutContext, StyleProperty};
use swash::{FontRef, scale::ScaleContext};
use vello::kurbo::{Affine, BezPath, Cap, Join, PathEl, Point, Rect, Shape, Stroke};
use vello::peniko::{
    Blob, Color, ColorStop, Fill, Gradient, ImageAlphaType, ImageData, ImageFormat,
    color::{AlphaColor, DynamicColor},
};
use vello_common::pixmap::PixelMetadata;
use vello_cpu::peniko::{BlendMode, Compose, ImageQuality, ImageSampler, Mix};
use vello_cpu::{
    Image as CpuImage, ImageSource as CpuImageSource, Pixmap, RasterizerSettings, RenderContext,
    RenderMode, Resources, TargetInit,
};

use crate::paint::{CpuCachedImage, CpuPaintTarget, PaintTarget, TransformTarget};
use crate::text::TextBrush;

#[cfg(feature = "fxhash")]
use rustc_hash::FxHashMap as HashMap;
#[cfg(not(feature = "fxhash"))]
use std::collections::HashMap;

const MAGIC: u32 = u32::from_le_bytes(*b"TVCL");
const VERSION: u32 = 3;
/// The header's words: magic, version, width, height, flags.
const HEADER_BYTES: usize = 20;
/// Header flag: the list starts by clearing the bitmap.
const CLEARS: u32 = 1;
/// Header flag: the canvas is opaque (a context made with `alpha: false`).
const OPAQUE: u32 = 2;
/// The largest bitmap side, and the largest `PIXELS` side.
pub(crate) const MAX_SIDE: u32 = 32_768;

mod op {
    pub const FILL: u8 = 1;
    pub const STROKE: u8 = 2;
    pub const TEXT: u8 = 3;
    pub const IMAGE: u8 = 4;
    pub const PIXELS: u8 = 5;
    pub const CLEAR: u8 = 6;
    pub const TRANSFORM: u8 = 7;
    pub const CLIP: u8 = 16;
    pub const UNCLIP: u8 = 17;
    pub const TEXT_STYLE: u8 = 18;
    pub const REVEAL: u8 = 19;
    pub const COMPOSITE: u8 = 48;
    pub const SHADOW: u8 = 32;
    pub const FILTER: u8 = 33;
    pub const TEXT_PAINT: u8 = 34;
}

/// `TEXT` flags.
const TEXT_STROKE: u8 = 1;
const TEXT_MAX_WIDTH: u8 = 2;
const TEXT_ITALIC: u8 = 4;
/// `IMAGE` flags: a source rect follows, a destination size follows.
const IMAGE_SOURCE: u8 = 1;
const IMAGE_SIZE: u8 = 2;

/// vello_cpu's helper threads for a list: two took canvas-live's 2,000-arc frame (950×375 px)
/// from 6.2 to 3.9 ms and its chart (950×350) from 1.6 to 0.9 ms in a debug build (four: 4.1 and
/// 0.6 ms). The browser build has none.
#[cfg(not(target_arch = "wasm32"))]
const THREADS: u16 = 2;
#[cfg(target_arch = "wasm32")]
const THREADS: u16 = 0;

/// What tells a bitmap's pictures apart: a new number for each change of any bitmap.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn truncated() -> String {
    "Canvas list is truncated".into()
}

/// A list `CanvasList::new` checked (or a drawing `CanvasList::typed` did): drawing it reads it
/// without failing.
pub(crate) struct CanvasList {
    ops: ListOps,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// It starts by clearing the bitmap.
    pub(crate) clears: bool,
    /// The canvas is opaque, as a 2D context made with `alpha: false`: its bitmap starts opaque
    /// black, clears to opaque black, and keeps every pixel opaque (what an op leaves is
    /// composited over black after it).
    opaque: bool,
    /// It holds an op that replaces pixels (`CLEAR`, `PIXELS`) or reads them (a `COMPOSITE`
    /// other than source-over).
    replaces: bool,
    /// One past the highest image index an `IMAGE` op or a pattern names.
    pub(crate) image_count: usize,
    /// The box its last `REVEAL` op shows, in bitmap pixels.
    pub(crate) reveal: Option<Rect>,
}

/// A list's ops: its words after the header, or a Rust app's ops as values (`typed`).
enum ListOps {
    Words(Arc<[u8]>),
    #[cfg(feature = "rust-host")]
    Typed(Vec<typed::CanvasOp>),
}

impl CanvasList {
    pub(crate) fn new(bytes: Arc<[u8]>) -> Result<Self, String> {
        let mut reader = Reader::checking(&bytes, 0);
        if reader.word()? != MAGIC {
            return Err("Not a canvas list".into());
        }
        let version = reader.word()?;
        if version != VERSION {
            return Err(format!(
                "Canvas list version mismatch: expected {VERSION}, got {version}"
            ));
        }
        let (width, height, flags) = (reader.word()?, reader.word()?, reader.word()?);
        if flags & !(CLEARS | OPAQUE) != 0 {
            return Err(format!("Unknown canvas list flags {flags:#x}"));
        }
        Self::scanned(
            ListOps::Words(bytes),
            width,
            height,
            flags & CLEARS != 0,
            flags & OPAQUE != 0,
        )
    }

    /// The list of `ops`, each checked once.
    fn scanned(
        ops: ListOps,
        width: u32,
        height: u32,
        clears: bool,
        opaque: bool,
    ) -> Result<Self, String> {
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(format!("Invalid canvas size {width}x{height}"));
        }
        let (replaces, image_count, reveal) = match &ops {
            ListOps::Words(bytes) => scan(Reader::checking(bytes, HEADER_BYTES))?,
            #[cfg(feature = "rust-host")]
            ListOps::Typed(values) => scan(Typed(values.iter(), false))?,
        };
        Ok(Self {
            ops,
            width,
            height,
            clears,
            opaque,
            replaces,
            image_count,
            reveal,
        })
    }

    /// Whether it holds ops (after its header).
    fn draws(&self) -> bool {
        match &self.ops {
            ListOps::Words(bytes) => bytes.len() > HEADER_BYTES,
            #[cfg(feature = "rust-host")]
            ListOps::Typed(ops) => !ops.is_empty(),
        }
    }

    /// Its words' reader, checked already.
    #[cfg(test)]
    #[cfg_attr(not(feature = "rust-host"), allow(irrefutable_let_patterns))]
    fn words(&self) -> Reader<'_> {
        let ListOps::Words(bytes) = &self.ops else {
            panic!("a list of values has no words");
        };
        Reader {
            bytes,
            at: HEADER_BYTES,
            checked: true,
        }
    }
}

/// What a list's ops are read from: its words (`Reader`) or its values (`Typed`). Drawing and
/// checking a list are generic over it, so that reading words chooses no source per op.
trait OpSource<'a> {
    fn next_op(&mut self) -> Option<Result<Op<'a>, String>>;
}

impl<'a> OpSource<'a> for Reader<'a> {
    fn next_op(&mut self) -> Option<Result<Op<'a>, String>> {
        (!self.done()).then(|| self.op())
    }
}

/// A Rust app's ops as values, whose paths were checked already when the flag says so.
#[cfg(feature = "rust-host")]
struct Typed<'a>(std::slice::Iter<'a, typed::CanvasOp>, bool);

#[cfg(feature = "rust-host")]
impl<'a> OpSource<'a> for Typed<'a> {
    fn next_op(&mut self) -> Option<Result<Op<'a>, String>> {
        let checked = self.1;
        self.0.next().map(|op| op.op(checked))
    }
}

/// What a list's ops say before it draws: whether it replaces the pixels under it (it clears, puts
/// pixels or composites otherwise than over), one past the highest image index it names, the box
/// its last `REVEAL` shows; or why one is malformed.
fn scan<'a>(mut ops: impl OpSource<'a>) -> Result<(bool, usize, Option<Rect>), String> {
    let (mut replaces, mut image_count, mut reveal) = (false, 0, None);
    while let Some(op) = ops.next_op() {
        match op? {
            Op::Reveal(rect) => reveal = Some(rect),
            Op::Clear(_) | Op::Pixels { .. } => replaces = true,
            Op::Composite(mode) if mode != BlendMode::default() => replaces = true,
            Op::Image(image) => image_count = image_count.max(image.index.saturating_add(1)),
            Op::Fill {
                paint: Paint::Pattern(pattern),
                ..
            }
            | Op::Stroke {
                paint: Paint::Pattern(pattern),
                ..
            }
            | Op::TextPaint(Paint::Pattern(pattern)) => {
                image_count = image_count.max(pattern.index.saturating_add(1));
            }
            _ => {}
        }
    }
    Ok((replaces, image_count, reveal))
}

/// A path an op draws: a list's words (a count, then verbs and points), or a drawing's path.
#[derive(Clone, Copy)]
enum PathRef<'a> {
    Words(&'a [u8]),
    #[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
    Built(&'a BezPath),
}

/// A gradient's stops: a list's words (offset, RGBA), or a drawing's.
#[derive(Clone, Copy)]
enum Stops<'a> {
    Words(&'a [u8]),
    #[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
    Typed(&'a [(f32, u32)]),
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    /// The bytes were read through once already: paths skip checking their points.
    checked: bool,
}

enum Paint<'a> {
    Solid(Color),
    Gradient {
        kind: GradientKind,
        coords: [f64; 6],
        alpha: f32,
        stops: Stops<'a>,
    },
    Pattern(pattern::Pattern),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GradientKind {
    Linear,
    Radial,
    /// `createConicGradient`: colours sweep clockwise from the start angle around the centre.
    Conic,
}

struct TextOp<'a> {
    align: u8,
    baseline: u8,
    flags: u8,
    color: Color,
    x: f64,
    y: f64,
    font: CanvasFont<'a>,
    max_width: f64,
    line_width: f64,
    text: &'a str,
}

struct ImageOp {
    flags: u8,
    sampling: sampling::Sampling,
    index: usize,
    alpha: f32,
    dest: [f64; 4],
    source: [f64; 4],
}

enum Op<'a> {
    Fill {
        rule: Fill,
        paint: Paint<'a>,
        path: PathRef<'a>,
    },
    Stroke {
        paint: Paint<'a>,
        style: Stroke,
        path: PathRef<'a>,
    },
    Text(TextOp<'a>),
    Image(ImageOp),
    Pixels {
        x: f64,
        y: f64,
        width: u32,
        height: u32,
        rgba: &'a [u8],
    },
    Clear([Point; 4]),
    Transform(Affine),
    Clip {
        rule: Fill,
        path: PathRef<'a>,
    },
    /// How many of the last clips to drop.
    Unclip(usize),
    Composite(BlendMode),
    Shadow(Option<effects::Shadow>),
    Filter(Vec<effects::Filter>),
    TextPaint(Paint<'a>),
    TextStyle(TextStyle),
    Reveal(Rect),
}

/// A font as the canvas `font` shorthand gives it, and the text state it shapes with.
#[derive(Clone, Copy)]
pub(crate) struct CanvasFont<'a> {
    pub family: &'a str,
    pub size: f32,
    pub weight: f32,
    pub italic: bool,
    pub style: TextStyle,
}

/// The text state a context sets apart from its `font` (`TEXT_STYLE`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// `direction` is `rtl`: the text is a right-to-left paragraph.
    pub rtl: bool,
    /// `fontKerning` is not `none`.
    pub kerning: bool,
    /// `textRendering` is `optimizeSpeed`: common and contextual ligatures are off, as in Blink.
    pub speed: bool,
    /// `fontVariantCaps` (`Caps`).
    pub caps: Caps,
    /// `letterSpacing` and `wordSpacing` in CSS px.
    pub letter_spacing: f32,
    pub word_spacing: f32,
    /// `fontStretch` as a share of the normal width.
    pub stretch: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            rtl: false,
            kerning: true,
            speed: false,
            caps: Caps::Normal,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            stretch: 1.0,
        }
    }
}

impl TextStyle {
    /// `TEXT_STYLE` flags.
    const RTL: u8 = 1;
    const NO_KERNING: u8 = 2;
    const SPEED: u8 = 4;

    fn new(flags: u8, caps: u8, spacing: [f64; 3]) -> Result<Self, String> {
        let [letter_spacing, word_spacing, stretch] = spacing.map(|value| value as f32);
        if flags & !(Self::RTL | Self::NO_KERNING | Self::SPEED) != 0 {
            return Err("Invalid canvas text style".into());
        }
        let style = Self {
            rtl: flags & Self::RTL != 0,
            kerning: flags & Self::NO_KERNING == 0,
            speed: flags & Self::SPEED != 0,
            caps: Caps::Normal,
            letter_spacing,
            word_spacing,
            stretch,
        }
        .checked()?;
        Ok(Self {
            caps: Caps::from_code(caps).ok_or("Invalid canvas fontVariantCaps")?,
            ..style
        })
    }

    /// Itself, when its spacing is finite and its stretch one `fontStretch` gives.
    fn checked(self) -> Result<Self, String> {
        if !self.letter_spacing.is_finite()
            || !self.word_spacing.is_finite()
            || !(0.5..=2.0).contains(&self.stretch)
        {
            return Err("Invalid canvas text style".into());
        }
        Ok(self)
    }

    fn hash_into(&self, hasher: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        (
            self.rtl,
            self.kerning,
            self.speed,
            self.caps as u8,
            self.letter_spacing.to_bits(),
            self.word_spacing.to_bits(),
            self.stretch.to_bits(),
        )
            .hash(hasher);
    }
}

/// `fontVariantCaps`, by the code `TEXT_STYLE` gives it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Caps {
    Normal,
    Small,
    AllSmall,
    Petite,
    AllPetite,
    Unicase,
    Titling,
}

impl Caps {
    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Normal,
            1 => Self::Small,
            2 => Self::AllSmall,
            3 => Self::Petite,
            4 => Self::AllPetite,
            5 => Self::Unicase,
            6 => Self::Titling,
            _ => return None,
        })
    }
}

impl<'a> Reader<'a> {
    fn checking(bytes: &'a [u8], at: usize) -> Self {
        Self {
            bytes,
            at,
            checked: false,
        }
    }

    fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        let padded = len.checked_add(3).ok_or_else(truncated)? & !3;
        let end = self.at.checked_add(padded).ok_or_else(truncated)?;
        if end > self.bytes.len() {
            return Err(truncated());
        }
        let slice = &self.bytes[self.at..self.at + len];
        self.at = end;
        Ok(slice)
    }

    fn word(&mut self) -> Result<u32, String> {
        let slice = self.take(4)?;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn f32(&mut self) -> Result<f32, String> {
        self.word().map(f32::from_bits)
    }

    /// A finite number: what kurbo and vello_cpu take.
    fn number(&mut self) -> Result<f64, String> {
        let value = self.f32()?;
        if value.is_finite() {
            Ok(f64::from(value))
        } else {
            Err("Canvas list holds a number that is not finite".into())
        }
    }

    fn point(&mut self) -> Result<Point, String> {
        Ok(Point::new(self.number()?, self.number()?))
    }

    fn string(&mut self) -> Result<&'a str, String> {
        let len = self.word()? as usize;
        std::str::from_utf8(self.take(len)?).map_err(|_| "Canvas string is not UTF-8".into())
    }

    fn color(&mut self) -> Result<Color, String> {
        self.word().map(color)
    }

    fn paint(&mut self) -> Result<Paint<'a>, String> {
        let kind = self.word()?;
        if kind == 0 {
            return self.color().map(Paint::Solid);
        }
        if kind == 3 {
            return self.pattern().map(Paint::Pattern);
        }
        let (kind, count) = match kind {
            1 => (GradientKind::Linear, 4),
            2 => (GradientKind::Radial, 6),
            4 => (GradientKind::Conic, 3),
            _ => return Err(format!("Unknown canvas paint {kind}")),
        };
        let mut coords = [0.0; 6];
        for value in &mut coords[..count] {
            *value = self.number()?;
        }
        let alpha = self.number()? as f32;
        let count = self.word()? as usize;
        let stops = self.take(count.checked_mul(8).ok_or_else(truncated)?)?;
        if stops
            .as_chunks::<8>()
            .0
            .iter()
            .any(|stop| !f32::from_le_bytes([stop[0], stop[1], stop[2], stop[3]]).is_finite())
        {
            return Err("Canvas gradient stop offset is not finite".into());
        }
        Ok(Paint::Gradient {
            kind,
            coords,
            alpha,
            stops: Stops::Words(stops),
        })
    }

    /// A path's words: verbs it knows, each with its points, all finite (unless `checked`).
    fn path(&mut self) -> Result<PathRef<'a>, String> {
        let count = self.word()? as usize;
        let words = self.take(count.checked_mul(4).ok_or_else(truncated)?)?;
        if !self.checked {
            let mut inner = Reader::checking(words, 0);
            while !inner.done() {
                let points = verb_points(inner.word()?)?;
                for _ in 0..points {
                    inner.point()?;
                }
            }
        }
        Ok(PathRef::Words(words))
    }

    fn op(&mut self) -> Result<Op<'a>, String> {
        let [code, a, b, c] = self.word()?.to_le_bytes();
        Ok(match code {
            op::FILL => Op::Fill {
                rule: if a == 1 { Fill::EvenOdd } else { Fill::NonZero },
                paint: self.paint()?,
                path: self.path()?,
            },
            op::STROKE => {
                let paint = self.paint()?;
                let numbers = [self.number()?, self.number()?, self.number()?];
                let count = self.word()? as usize;
                let mut dashes =
                    Reader::checking(self.take(count.checked_mul(4).ok_or_else(truncated)?)?, 0);
                let style = pen(a, b, numbers, (0..count).map(|_| dashes.number()))?;
                Op::Stroke {
                    paint,
                    style,
                    path: self.path()?,
                }
            }
            op::TEXT => {
                let color = self.color()?;
                let x = self.number()?;
                let y = self.number()?;
                let size = self.number()? as f32;
                let weight = self.number()? as f32;
                font_size(size, weight)?;
                let max_width = self.number()?;
                let line_width = self.number()?;
                let family = self.string()?;
                let text = self.string()?;
                Op::Text(TextOp {
                    align: a,
                    baseline: b,
                    flags: c,
                    color,
                    x,
                    y,
                    font: CanvasFont {
                        family,
                        size,
                        weight,
                        italic: c & TEXT_ITALIC != 0,
                        // The list's `TEXT_STYLE` as it is when the text draws (`Drawing::ops`).
                        style: TextStyle::default(),
                    },
                    max_width,
                    line_width,
                    text,
                })
            }
            op::IMAGE => {
                let index = self.word()? as usize;
                let alpha = self.number()? as f32;
                let mut dest = [0.0; 4];
                let mut source = [0.0; 4];
                for value in dest.iter_mut().chain(source.iter_mut()) {
                    *value = self.number()?;
                }
                Op::Image(ImageOp {
                    flags: a,
                    sampling: sampling::Sampling::new(b)?,
                    index,
                    alpha,
                    dest,
                    source,
                })
            }
            op::PIXELS => {
                let x = f64::from(self.word()? as i32);
                let y = f64::from(self.word()? as i32);
                let (width, height) = (self.word()?, self.word()?);
                pixels_size(width, height)?;
                let rgba = self.take(
                    (width as usize)
                        .checked_mul(height as usize)
                        .and_then(|pixels| pixels.checked_mul(4))
                        .ok_or_else(truncated)?,
                )?;
                Op::Pixels {
                    x,
                    y,
                    width,
                    height,
                    rgba,
                }
            }
            op::CLEAR => Op::Clear([self.point()?, self.point()?, self.point()?, self.point()?]),
            op::TRANSFORM => {
                let mut coeffs = [0.0; 6];
                for value in &mut coeffs {
                    *value = self.number()?;
                }
                Op::Transform(Affine::new(coeffs))
            }
            op::CLIP => Op::Clip {
                rule: if a == 1 { Fill::EvenOdd } else { Fill::NonZero },
                path: self.path()?,
            },
            op::UNCLIP => Op::Unclip(self.word()? as usize),
            op::TEXT_STYLE => Op::TextStyle(TextStyle::new(
                a,
                b,
                [self.number()?, self.number()?, self.number()?],
            )?),
            op::REVEAL => {
                let (from, to) = (self.point()?, self.point()?);
                Op::Reveal(Rect::from_points(from, to))
            }
            op::COMPOSITE => Op::Composite(composite(a)?),
            op::SHADOW => Op::Shadow(self.shadow()?),
            op::FILTER => Op::Filter(self.filters()?),
            op::TEXT_PAINT => Op::TextPaint(self.paint()?),
            other => return Err(format!("Unknown canvas op {other}")),
        })
    }
}

/// How many points follow a path verb.
fn verb_points(verb: u32) -> Result<usize, String> {
    match verb {
        0 | 1 => Ok(1),
        2 => Ok(2),
        3 => Ok(3),
        4 => Ok(0),
        other => Err(format!("Unknown canvas path verb {other}")),
    }
}

/// A straight-alpha color whose premultiplied channels are whole bytes, rounded as browsers
/// premultiply a canvas color, so that blending rounds as theirs does: `rgba`'s R in its low
/// byte.
fn color(rgba: u32) -> Color {
    let [r, g, b, a] = rgba.to_le_bytes();
    if a == 0 || a == u8::MAX {
        return Color::from_rgba8(r, g, b, a);
    }
    let alpha = f32::from(a);
    let straight = |channel: u8| f32::from(premultiply(channel, a)) / alpha;
    Color::new([straight(r), straight(g), straight(b), alpha / 255.0])
}

/// A `STROKE` op's pen: its cap and join codes, its width, miter limit and dash offset, and its
/// dashes.
fn pen(
    cap: u8,
    join: u8,
    [width, miter, dash_offset]: [f64; 3],
    dashes: impl Iterator<Item = Result<f64, String>>,
) -> Result<Stroke, String> {
    let style = Stroke::new(width)
        .with_caps(match cap {
            1 => Cap::Round,
            2 => Cap::Square,
            _ => Cap::Butt,
        })
        .with_join(match join {
            1 => Join::Round,
            2 => Join::Bevel,
            _ => Join::Miter,
        })
        .with_miter_limit(miter);
    let mut values = Vec::new();
    for dash in dashes {
        let dash = dash?;
        // Kurbo's dashing loops forever on a negative length.
        if dash < 0.0 {
            return Err("Canvas line dash is negative".into());
        }
        values.push(dash);
    }
    Ok(if values.is_empty() {
        style
    } else {
        style.with_dashes(dash_offset, values)
    })
}

/// Whether a `TEXT` op's font is one a context sets.
fn font_size(size: f32, weight: f32) -> Result<(), String> {
    if !(size > 0.0 && size <= 10_000.0) || !(1.0..=1000.0).contains(&weight) {
        return Err(format!("Invalid canvas font: {size}px, weight {weight}"));
    }
    Ok(())
}

/// Whether `PIXELS` of `width`×`height` fit a bitmap.
fn pixels_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!("Invalid canvas pixels {width}x{height}"));
    }
    Ok(())
}

/// A checked path as kurbo elements.
fn build_path(path: PathRef<'_>, out: &mut BezPath) {
    out.truncate(0);
    let words = match path {
        PathRef::Words(words) => words,
        PathRef::Built(path) => {
            out.extend(path.elements().iter().copied());
            return;
        }
    };
    let mut reader = Reader::checking(words, 0);
    while let Ok(verb) = reader.word() {
        let mut points = [Point::ZERO; 3];
        for point in &mut points[..verb_points(verb).unwrap_or(0)] {
            *point = reader.point().unwrap_or(Point::ZERO);
        }
        let [a, b, c] = points;
        match verb {
            0 => out.move_to(a),
            1 => out.line_to(a),
            2 => out.quad_to(a, b),
            3 => out.curve_to(a, b, c),
            _ => out.close_path(),
        }
    }
}

/// An image an `IMAGE` op draws: from the tree's image cache, or another canvas's bitmap.
pub(crate) struct CanvasImage {
    pub key: String,
    pub image: ImageData,
    /// The source's size in pixels (what it decoded at may be smaller).
    pub natural: (f64, f64),
}

/// A bitmap's pixels as a picture's bytes, shared with it.
struct Shared(Arc<Pixmap>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        self.0.data_as_u8_slice()
    }
}

/// A canvas's pixels: `width`×`height`, premultiplied RGBA rows, transparent black until drawn
/// on.
pub(crate) struct Bitmap {
    width: u32,
    height: u32,
    /// `None`: all transparent (nothing drawn yet, or cleared).
    pixels: Option<Arc<Pixmap>>,
    /// Bumped by each change (`NEXT_GENERATION`): what shows the bitmap takes its pixels again.
    generation: u64,
    /// The pixels as a picture, made once per generation (`Bitmap::frame`).
    picture: Option<ImageData>,
    /// What the last list drew, kept for the next: its texts shaped, its images converted.
    text: TextCache,
    images: StdHashMap<String, CpuCachedImage>,
}

impl Bitmap {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: None,
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            picture: None,
            text: TextCache::default(),
            images: StdHashMap::new(),
        }
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn changed(&mut self) {
        self.generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        self.picture = None;
    }

    /// The pixels as a picture (premultiplied), `None` while all transparent.
    pub(crate) fn picture(&mut self) -> Option<&ImageData> {
        let pixels = self.pixels.as_ref()?;
        Some(self.picture.get_or_insert_with(|| ImageData {
            data: Blob::new(Arc::new(Shared(pixels.clone()))),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
            width: u32::from(pixels.width()),
            height: u32::from(pixels.height()),
        }))
    }

    /// The pixels, which the CPU renderers draw as they are (`PaintTarget::draw_bitmap`); `None`
    /// while all transparent.
    pub(crate) fn pixmap(&self) -> Option<&Arc<Pixmap>> {
        self.pixels.as_ref()
    }

    /// Transparent all over again (`transferToImageBitmap`); what its lists drew stays cached.
    pub(crate) fn clear(&mut self) {
        if self.pixels.take().is_some() {
            self.changed();
        }
    }

    /// The bitmap as the window paints it: a picture that each change replaces as a whole, as a
    /// video's frame (`None` while all transparent).
    pub(crate) fn frame(&mut self) -> Option<crate::video::VideoFrame> {
        let (width, height, generation) = (self.width, self.height, self.generation);
        let pixels = self.picture()?.clone();
        Some(crate::video::VideoFrame {
            width,
            height,
            generation,
            pixels: Some(pixels),
        })
    }

    /// `getImageData`: the pixels of the `width`×`height` rect at `x`, `y` as straight-alpha
    /// RGBA rows, transparent black outside the bitmap.
    pub(crate) fn read(&self, x: i64, y: i64, width: u32, height: u32) -> Result<Vec<u8>, String> {
        let too_large = || format!("{width}x{height} pixels do not fit in memory");
        let len = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .and_then(|bytes| usize::try_from(bytes).ok())
            .ok_or_else(too_large)?;
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_| too_large())?;
        out.resize(len, 0);
        let Some(pixels) = &self.pixels else {
            return Ok(out);
        };
        let (own_width, own_height) = (i64::from(self.width), i64::from(self.height));
        let (x0, x1) = (
            x.clamp(0, own_width),
            x.saturating_add(i64::from(width)).clamp(0, own_width),
        );
        let (y0, y1) = (
            y.clamp(0, own_height),
            y.saturating_add(i64::from(height)).clamp(0, own_height),
        );
        if x0 < x1 {
            let data = pixels.data_as_u8_slice();
            let row_bytes = (x1 - x0) as usize * 4;
            for row in y0..y1 {
                let from = ((row * own_width + x0) * 4) as usize;
                let to = (((row - y) * i64::from(width) + (x0 - x)) * 4) as usize;
                out[to..to + row_bytes].copy_from_slice(&data[from..from + row_bytes]);
            }
        }
        unpremultiply(&mut out);
        Ok(out)
    }

    /// Rasterizes `list`'s ops onto the pixels, once: `images` are its images by index (`None`:
    /// not loaded, drawn as nothing).
    pub(crate) fn draw(
        &mut self,
        list: &CanvasList,
        images: &[Option<CanvasImage>],
        raster: &mut Rasterizer,
        shaper: &mut Shaper<'_>,
    ) -> Result<(), String> {
        let (Ok(width), Ok(height)) = (u16::try_from(self.width), u16::try_from(self.height))
        else {
            return Ok(());
        };
        if width == 0 || height == 0 {
            return Ok(());
        }
        // An opaque canvas is opaque black where nothing drew.
        let background = if list.opaque {
            AlphaColor::BLACK
        } else {
            AlphaColor::TRANSPARENT
        };
        if !list.draws() && !(list.opaque && (list.clears || self.pixels.is_none())) {
            if list.clears && self.pixels.take().is_some() {
                self.changed();
            }
            return Ok(());
        }
        self.picture = None;
        // What the ops draw over: the pixels as they are (rendered over in place); a copy of
        // them drawn first, when an op replaces pixels, as vello_cpu blends a destructive op
        // apart from the pixels it renders over; or, after a clear, nothing.
        let old = self.pixels.take();
        let (mut target, init, under) = match old {
            Some(old) if !list.clears && !list.replaces => {
                (Arc::unwrap_or_clone(old), TargetInit::SrcOver, None)
            }
            Some(old) if !list.clears => match blank(width, height) {
                Ok(blank) => (blank, TargetInit::Clear(AlphaColor::TRANSPARENT), Some(old)),
                Err(error) => {
                    self.pixels = Some(old);
                    return Err(error);
                }
            },
            old => {
                let reused = old.and_then(|old| Arc::try_unwrap(old).ok());
                let target = match reused {
                    Some(pixmap) => pixmap,
                    None => blank(width, height).inspect_err(|_| self.changed())?,
                };
                (target, TargetInit::Clear(background), None)
            }
        };
        let Rasterizer {
            context,
            resources,
            used,
            alone,
        } = raster;
        let (pictures, cache) = (&mut self.images, &mut self.text);
        let context = match context {
            Some(context) => {
                context.reset_and_resize(width, height);
                context
            }
            None => context.insert(RenderContext::new_with(
                width,
                height,
                vello_cpu::RenderSettings {
                    num_threads: THREADS,
                    ..Default::default()
                },
            )),
        };
        if let Some(under) = under {
            context.set_transform(Affine::IDENTITY);
            context.set_paint(picture(under));
            context.fill_rect(&Rect::new(0.0, 0.0, f64::from(width), f64::from(height)));
        }
        let mut drawing = Drawing {
            context,
            resources,
            pictures,
            used,
            shaper,
            cache,
            images,
            effects: effects::Effects::default(),
            alone,
        };
        drawing.ops(list);
        let Drawing {
            context,
            resources,
            pictures,
            used,
            cache,
            ..
        } = drawing;
        context.flush();
        context.render_with(
            &mut target,
            resources,
            RasterizerSettings {
                render_mode: RenderMode::OptimizeQuality,
                target_init: init,
                ..Default::default()
            },
        );
        // What the list drew stays for the next: the pictures and the shaped texts.
        pictures.retain(|key, _| used.contains(key));
        used.clear();
        cache.sweep();
        self.pixels = Some(Arc::new(target));
        self.changed();
        Ok(())
    }
}

/// A straight-alpha channel premultiplied, rounded to nearest as browsers' canvases do.
fn premultiply(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

/// `putImageData`'s straight-alpha pixels premultiplied.
pub(crate) fn premultiplied(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for pixel in out.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        for channel in &mut pixel[..3] {
            *channel = premultiply(*channel, alpha);
        }
    }
    out
}

/// Premultiplied pixels as straight alpha, rounded as Chromium's `getImageData` (Skia's float
/// pipeline) rounds them, so that what `putImageData` put reads back as it does there.
pub(crate) fn unpremultiply(rgba: &mut [u8]) {
    const UNIT: f32 = 1.0 / 255.0;
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = pixel[3];
        if alpha == 0 || alpha == u8::MAX {
            continue;
        }
        let scale = 1.0 / (f32::from(alpha) * UNIT);
        for channel in &mut pixel[..3] {
            *channel = (f32::from(*channel) * UNIT * scale * 255.0 + 0.5) as u8;
        }
    }
}

/// `width`×`height` transparent pixels, or why they do not fit in memory.
fn blank(width: u16, height: u16) -> Result<Pixmap, String> {
    let too_large = || format!("A {width}x{height} canvas bitmap does not fit in memory");
    let len = usize::from(width)
        .checked_mul(usize::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(too_large)?;
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| too_large())?;
    data.resize(len, 0);
    Ok(Pixmap::from_parts(
        data,
        width,
        height,
        PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, true),
    ))
}

/// `pixmap` drawn pixel for pixel (where it lies on whole pixels).
fn picture(pixmap: Arc<Pixmap>) -> CpuImage {
    CpuImage {
        image: CpuImageSource::Pixmap(pixmap),
        sampler: ImageSampler::default().with_quality(ImageQuality::Low),
    }
}

/// What drawing lists on bitmaps keeps from one list to the next: vello_cpu's context (made at
/// the first, sized to each bitmap) and glyph caches.
#[derive(Default)]
pub(crate) struct Rasterizer {
    context: Option<RenderContext>,
    resources: Resources,
    /// The images the list being drawn drew.
    used: HashSet<String>,
    alone: effects::Alone,
}

/// A list being drawn: where, and with what.
struct Drawing<'a, 'b> {
    context: &'a mut RenderContext,
    resources: &'a mut Resources,
    pictures: &'a mut StdHashMap<String, CpuCachedImage>,
    used: &'a mut HashSet<String>,
    shaper: &'a mut Shaper<'b>,
    cache: &'a mut TextCache,
    /// The list's images by index (`None`: not loaded, drawn as nothing).
    images: &'a [Option<CanvasImage>],
    effects: effects::Effects,
    alone: &'a mut effects::Alone,
}

impl Drawing<'_, '_> {
    fn ops(&mut self, list: &CanvasList) {
        match &list.ops {
            ListOps::Words(bytes) => self.replay(
                list,
                Reader {
                    bytes,
                    at: HEADER_BYTES,
                    checked: true,
                },
            ),
            #[cfg(feature = "rust-host")]
            ListOps::Typed(values) => self.replay(list, Typed(values.iter(), true)),
        }
    }

    /// Draws `list`'s ops, checked already, as `ops` reads them.
    fn replay<'a>(&mut self, list: &CanvasList, mut ops: impl OpSource<'a>) {
        let images = self.images;
        let mut ctm = Affine::IDENTITY;
        // What the next text's glyphs paint with (`TEXT_PAINT`), instead of its colour.
        let mut text_paint = None;
        let mut text_style = TextStyle::default();
        let mut path = BezPath::new();
        // The clip region: where each of these holds (`CLIP`, `UNCLIP`), pushed on the context.
        let mut clips: Vec<(Fill, BezPath)> = Vec::new();
        while let Some(Ok(op)) = ops.next_op() {
            let composite = self.effects.composite;
            let composited = composite != BlendMode::default()
                && match &op {
                    Op::Fill { .. } | Op::Stroke { .. } | Op::Text(_) => true,
                    Op::Image(image) => matches!(images.get(image.index), Some(Some(_))),
                    _ => false,
                };
            if composited {
                let bitmap = Rect::new(0.0, 0.0, f64::from(list.width), f64::from(list.height));
                begin_composite(self.context, composite, bitmap);
            }
            match op {
                Op::Transform(matrix) => ctm = matrix,
                Op::Composite(mode) => self.effects.composite = mode,
                Op::Shadow(shadow) => self.effects.shadow = shadow,
                Op::Filter(filters) => self.effects.filters = filters,
                Op::TextPaint(paint) => text_paint = Some(paint),
                Op::TextStyle(style) => text_style = style,
                Op::Reveal(_) => {}
                Op::Clip { rule, path: words } => {
                    let mut clip = BezPath::new();
                    build_path(words, &mut clip);
                    push_clip(self.context, rule, &clip);
                    clips.push((rule, clip));
                }
                Op::Unclip(count) => {
                    for _ in 0..count.min(clips.len()) {
                        clips.pop();
                        self.context.pop_clip();
                    }
                }
                Op::Fill {
                    rule,
                    paint,
                    path: words,
                } => {
                    build_path(words, &mut path);
                    self.with_effects(
                        |_| path.bounding_box(),
                        |drawing, base| {
                            drawing.fill(base * ctm, rule, &paint, &effects::moved(&path, base));
                        },
                    );
                }
                Op::Stroke {
                    paint,
                    style,
                    path: words,
                } => {
                    build_path(words, &mut path);
                    self.with_effects(
                        |_| effects::stroke_bounds(&path, &style, ctm),
                        |drawing, base| {
                            let path = effects::moved(&path, base);
                            drawing.stroke(base * ctm, &paint, &style, &path);
                        },
                    );
                }
                Op::Text(mut text) => {
                    text.font.style = text_style;
                    let paint = text_paint.take();
                    self.with_effects(
                        |drawing| drawing.text_bounds(ctm, &text),
                        |drawing, base| {
                            if let Some(paint) = &paint {
                                drawing.paint_text(base * ctm, &text, paint);
                            } else {
                                let mut cpu = CpuPaintTarget::new(
                                    drawing.context,
                                    drawing.resources,
                                    drawing.pictures,
                                );
                                draw_text(
                                    &mut TransformTarget::new(&mut cpu),
                                    base * ctm,
                                    drawing.shaper,
                                    drawing.cache,
                                    &text,
                                );
                            }
                        },
                    );
                }
                Op::Image(image) => {
                    if let Some(Some(source)) = images.get(image.index) {
                        self.with_effects(
                            |_| {
                                let (_, [dx, dy, dw, dh]) = image_rects(&image, source);
                                ctm.transform_rect_bbox(Rect::from_points(
                                    (dx, dy),
                                    (dx + dw, dy + dh),
                                ))
                            },
                            |drawing, base| drawing.image(base * ctm, &image, source),
                        );
                    }
                }
                Op::Pixels {
                    x,
                    y,
                    width,
                    height,
                    rgba,
                } => {
                    let (Ok(width), Ok(height)) = (u16::try_from(width), u16::try_from(height))
                    else {
                        continue;
                    };
                    // The rect's pixels go, then these take their place, whatever the clip.
                    for _ in &clips {
                        self.context.pop_clip();
                    }
                    let rect = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
                    self.context.set_transform(Affine::translate((x, y)));
                    self.erase(|context| context.fill_rect(&rect));
                    let rgba = if list.opaque {
                        // An opaque canvas ignores the alpha it is given.
                        let mut opaque = rgba.to_vec();
                        for pixel in opaque.as_chunks_mut::<4>().0 {
                            pixel[3] = u8::MAX;
                        }
                        opaque
                    } else {
                        premultiplied(rgba)
                    };
                    let pixels = Pixmap::from_parts(
                        rgba,
                        width,
                        height,
                        PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, true),
                    );
                    self.context.set_paint(picture(Arc::new(pixels)));
                    self.context.fill_rect(&rect);
                    for (rule, clip) in &clips {
                        push_clip(self.context, *rule, clip);
                    }
                }
                Op::Clear(quad) => {
                    self.context.set_transform(Affine::IDENTITY);
                    // An opaque canvas clears to opaque black.
                    let erase = |drawing: &mut Self, fill: &dyn Fn(&mut RenderContext)| {
                        if list.opaque {
                            drawing.context.set_fill_rule(Fill::NonZero);
                            drawing.context.set_paint(Color::BLACK);
                            fill(drawing.context);
                        } else {
                            drawing.erase(fill);
                        }
                    };
                    match quad_rect(&quad) {
                        Some(rect) => erase(self, &|context| context.fill_rect(&rect)),
                        None => {
                            path.truncate(0);
                            path.move_to(quad[0]);
                            for corner in &quad[1..] {
                                path.line_to(*corner);
                            }
                            path.close_path();
                            erase(self, &|context| context.fill_path(&path));
                        }
                    }
                }
            }
            if composited {
                end_composite(self.context, composite);
                if list.opaque {
                    self.make_opaque(list);
                }
            }
        }
        for _ in &clips {
            self.context.pop_clip();
        }
    }

    /// An opaque canvas's pixels that an op left translucent, composited over black.
    fn make_opaque(&mut self, list: &CanvasList) {
        let context = &mut *self.context;
        context.set_transform(Affine::IDENTITY);
        context.set_blend_mode(BlendMode::new(Mix::Normal, Compose::DestOver));
        context.set_fill_rule(Fill::NonZero);
        context.set_paint(Color::BLACK);
        context.fill_rect(&Rect::new(
            0.0,
            0.0,
            f64::from(list.width),
            f64::from(list.height),
        ));
        context.set_blend_mode(BlendMode::default());
    }

    /// What `fill` covers (at the current transform) goes back to transparent black.
    fn erase(&mut self, fill: impl FnOnce(&mut RenderContext)) {
        let context = &mut *self.context;
        context.set_blend_mode(BlendMode::new(Mix::Normal, Compose::DestOut));
        context.set_fill_rule(Fill::NonZero);
        context.set_paint(Color::BLACK);
        fill(context);
        context.set_blend_mode(BlendMode::default());
    }

    fn fill(&mut self, ctm: Affine, rule: Fill, paint: &Paint<'_>, path: &BezPath) {
        let context = &mut *self.context;
        context.set_fill_rule(rule);
        context.set_transform(Affine::IDENTITY);
        match *paint {
            Paint::Solid(color) => {
                if color.components[3] <= 0.0 {
                    return;
                }
                context.set_paint(color);
                match axis_rect(path) {
                    Some(rect) => context.fill_rect(&rect),
                    None => context.fill_path(path),
                }
            }
            Paint::Gradient {
                kind,
                coords,
                alpha,
                stops,
            } => {
                // The gradient lies in user space, the path in bitmap pixels: Canvas 2D reads
                // a gradient through the transform of the fill.
                let Some((gradient, placed)) = gradient(kind, coords, alpha, stops) else {
                    return;
                };
                if invert(ctm).is_none() {
                    return;
                }
                context.set_paint(gradient);
                context.set_paint_transform(ctm * placed);
                context.fill_path(path);
                context.reset_paint_transform();
            }
            Paint::Pattern(pattern) => {
                // As a gradient, the tiles lie in user space.
                let Some(tiles) = pattern.tiles(ctm, self.images, self.pictures, self.used) else {
                    return;
                };
                let device = ctm * tiles.transform;
                if invert(device).is_none() {
                    return;
                }
                let bitmap = Rect::new(
                    0.0,
                    0.0,
                    f64::from(context.width()),
                    f64::from(context.height()),
                );
                let area = path.bounding_box().intersect(bitmap);
                let Some((image, to_user)) = tiles.paint(ctm, area) else {
                    return;
                };
                let clipped = tiles.clip(context, device);
                context.set_paint(image);
                context.set_paint_transform(ctm * to_user);
                context.fill_path(path);
                context.reset_paint_transform();
                if clipped {
                    context.pop_clip();
                }
            }
        }
    }

    fn stroke(&mut self, ctm: Affine, paint: &Paint<'_>, style: &Stroke, path: &BezPath) {
        // The pen is in user space: the path goes back there and is stroked under the
        // transform, which the paint reads too.
        let user_path;
        let (transform, shape) = if ctm == Affine::IDENTITY {
            (ctm, path)
        } else {
            let Some(inverse) = invert(ctm) else { return };
            let mut user = path.clone();
            user.apply_affine(inverse);
            user_path = user;
            (ctm, &user_path)
        };
        let (dashed, undashed);
        let (style, shape) = if style.dash_pattern.is_empty() {
            (style, shape)
        } else {
            let (width, height) = (self.context.width(), self.context.height());
            undashed = style.clone().with_dashes(0.0, std::iter::empty::<f64>());
            match dashes::dashing(style, shape, transform, width.into(), height.into()) {
                dashes::Dashing::Dashes(dashes) => {
                    dashed = dashes;
                    (&undashed, &dashed)
                }
                dashes::Dashing::Whole => (&undashed, shape),
                dashes::Dashing::Nothing => return,
            }
        };
        let context = &mut *self.context;
        let mut clipped = false;
        match *paint {
            Paint::Solid(color) => {
                if color.components[3] <= 0.0 {
                    return;
                }
                context.set_paint(color);
            }
            Paint::Gradient {
                kind,
                coords,
                alpha,
                stops,
            } => {
                let Some((gradient, placed)) = gradient(kind, coords, alpha, stops) else {
                    return;
                };
                context.set_paint(gradient);
                context.set_paint_transform(placed);
            }
            Paint::Pattern(pattern) => {
                let Some(tiles) = pattern.tiles(transform, self.images, self.pictures, self.used)
                else {
                    return;
                };
                if invert(transform * tiles.transform).is_none() {
                    return;
                }
                let bitmap = Rect::new(
                    0.0,
                    0.0,
                    f64::from(context.width()),
                    f64::from(context.height()),
                );
                let area = effects::stroke_bounds(path, style, transform).intersect(bitmap);
                let Some((image, to_user)) = tiles.paint(transform, area) else {
                    return;
                };
                clipped = tiles.clip(context, transform * tiles.transform);
                context.set_paint(image);
                context.set_paint_transform(to_user);
            }
        }
        context.set_transform(transform);
        context.set_stroke(style.clone());
        context.stroke_path(shape);
        context.reset_paint_transform();
        if clipped {
            context.pop_clip();
        }
    }

    fn image(&mut self, ctm: Affine, op: &ImageOp, source: &CanvasImage) {
        let (natural_width, natural_height) = source.natural;
        let ([sx, sy, sw, sh], [dx, dy, dw, dh]) = image_rects(op, source);
        if sw == 0.0
            || sh == 0.0
            || dw == 0.0
            || dh == 0.0
            || source.image.width == 0
            || source.image.height == 0
            || op.alpha <= 0.0
        {
            return;
        }
        // Source pixels to the destination; pixels decoded smaller than the source stretch.
        let (width, height) = (
            f64::from(source.image.width),
            f64::from(source.image.height),
        );
        let decoded = Affine::scale_non_uniform(width / natural_width, height / natural_height);
        let pixels = Affine::translate((dx, dy))
            * Affine::scale_non_uniform(dw / sw, dh / sh)
            * Affine::translate((-sx, -sy))
            * decoded.inverse();
        let src = decoded.transform_rect_bbox(Rect::from_points((sx, sy), (sx + sw, sy + sh)));
        let to_device = ctm * pixels;
        let Some(sampled) =
            op.sampling
                .sampled(source, self.pictures, self.used, src, to_device, to_device)
        else {
            return;
        };
        let dest = Rect::from_points((dx, dy), (dx + dw, dy + dh));
        let bitmap = Rect::new(
            0.0,
            0.0,
            f64::from(self.context.width()),
            f64::from(self.context.height()),
        );
        let area = ctm.transform_rect_bbox(dest).intersect(bitmap);
        let sampler = ImageSampler {
            alpha: op.alpha.min(1.0),
            ..ImageSampler::default()
        };
        let Some((paint, to_user)) = sampled.paint(ctm, pixels, area, sampler) else {
            return;
        };
        let context = &mut *self.context;
        context.set_paint(paint);
        match aliased_image_rect(ctm, dest) {
            Some(pixels) => {
                context.set_transform(Affine::IDENTITY);
                context.set_paint_transform(ctm * to_user);
                context.fill_rect(&pixels);
            }
            None => {
                context.set_transform(ctm);
                context.set_paint_transform(to_user);
                context.fill_rect(&dest);
            }
        }
        context.reset_paint_transform();
    }
}

/// The whole bitmap pixels Chromium draws an image on when `ctm` keeps its destination `dest` a
/// rect a pixel or more wide and high: it draws it without anti-aliasing
/// (`ShouldDrawImageAntialiased`), on the pixels whose centres the rect holds, its edges rounded
/// as Skia fills an aliased rect (`SkScan::FillRect`). `None` where it anti-aliases.
fn aliased_image_rect(ctm: Affine, dest: Rect) -> Option<Rect> {
    let [a, b, c, d, _, _] = ctm.as_coeffs();
    let stays_rect = (b == 0.0 && c == 0.0 && a != 0.0 && d != 0.0)
        || (a == 0.0 && d == 0.0 && b != 0.0 && c != 0.0);
    let device = ctm.transform_rect_bbox(dest);
    if !stays_rect || device.width() < 1.0 || device.height() < 1.0 {
        return None;
    }
    let round = |edge: f64| ((edge as f32) + 0.5).floor() as f64;
    Some(Rect::new(
        round(device.x0),
        round(device.y0),
        round(device.x1),
        round(device.y1),
    ))
}

/// An `IMAGE` op's source rect (x, y, width, height in the image's natural pixels) and
/// destination (in user space).
fn image_rects(op: &ImageOp, source: &CanvasImage) -> ([f64; 4], [f64; 4]) {
    let [sx, sy, sw, sh] = if op.flags & IMAGE_SOURCE != 0 {
        op.source
    } else {
        [0.0, 0.0, source.natural.0, source.natural.1]
    };
    let [dx, dy, mut dw, mut dh] = op.dest;
    if op.flags & IMAGE_SIZE == 0 {
        (dw, dh) = (sw, sh);
    }
    ([sx, sy, sw, sh], [dx, dy, dw, dh])
}

/// Narrows what `context` draws next to where `path` (bitmap pixels) holds under `rule`. The
/// fill rule stays as it was: vello_cpu fills glyphs with it.
fn push_clip(context: &mut RenderContext, rule: Fill, path: &BezPath) {
    let fill = *context.fill_rule();
    context.set_transform(Affine::IDENTITY);
    context.set_fill_rule(rule);
    context.push_clip_path(path);
    context.set_fill_rule(fill);
}

/// The rect a quad traces with axis-aligned sides, if it does (clears without rotation).
fn quad_rect(quad: &[Point; 4]) -> Option<Rect> {
    let [a, b, c, d] = quad;
    let across = a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x;
    let down = a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y;
    (across || down).then(|| Rect::from_points(*a, *c))
}

/// The axis-aligned rectangle a path traces, if it is one (`fillRect`, `rect`): vello_cpu fills
/// a `Rect` without flattening it.
fn axis_rect(path: &BezPath) -> Option<Rect> {
    let elements = path.elements();
    let mut corners = [Point::ZERO; 5];
    let mut count = 0;
    for (index, element) in elements.iter().enumerate() {
        match *element {
            PathEl::MoveTo(point) if index == 0 => {
                corners[0] = point;
                count = 1;
            }
            PathEl::LineTo(point) if count < 5 => {
                corners[count] = point;
                count += 1;
            }
            PathEl::ClosePath if count >= 4 => {}
            // `rect` starts a subpath at its corner after closing.
            PathEl::MoveTo(point) if index == elements.len() - 1 && point == corners[0] => {}
            _ => return None,
        }
    }
    if count == 5 && corners[4] != corners[0] {
        return None;
    }
    if count < 4 {
        return None;
    }
    let [a, b, c, d, _] = corners;
    let horizontal_first = a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x;
    let vertical_first = a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y;
    (horizontal_first || vertical_first).then(|| Rect::from_points(a, c))
}

/// A paint's gradient and the transform that places it in user space, `None` when it paints
/// nothing (no stops, a zero-length line, two equal circles), as Canvas 2D says.
fn gradient(
    kind: GradientKind,
    coords: [f64; 6],
    alpha: f32,
    stops: Stops<'_>,
) -> Option<(Gradient, Affine)> {
    let stop = |offset: f32, [r, g, b, a]: [u8; 4]| ColorStop {
        offset: offset.clamp(0.0, 1.0),
        color: DynamicColor::from_alpha_color(Color::from_rgba8(r, g, b, a).multiply_alpha(alpha)),
    };
    let stops: Vec<ColorStop> = match stops {
        Stops::Words(words) => words
            .as_chunks::<8>()
            .0
            .iter()
            .map(|word| {
                let offset = f32::from_le_bytes([word[0], word[1], word[2], word[3]]);
                stop(offset, [word[4], word[5], word[6], word[7]])
            })
            .collect(),
        Stops::Typed(stops) => stops
            .iter()
            .map(|(offset, rgba)| stop(*offset, rgba.to_le_bytes()))
            .collect(),
    };
    if stops.is_empty() {
        return None;
    }
    let (gradient, placed) = match kind {
        GradientKind::Radial => {
            let [x0, y0, r0, x1, y1, r1] = coords;
            if x0 == x1 && y0 == y1 && r0 == r1 {
                return None;
            }
            let radial = Gradient::new_two_point_radial((x0, y0), r0 as f32, (x1, y1), r1 as f32);
            (radial, Affine::IDENTITY)
        }
        GradientKind::Linear => {
            let [x0, y0, x1, y1, ..] = coords;
            if x0 == x1 && y0 == y1 {
                return None;
            }
            (Gradient::new_linear((x0, y0), (x1, y1)), Affine::IDENTITY)
        }
        GradientKind::Conic => {
            // A sweep starts at the x axis: turned about its centre to start at the angle.
            let [angle, x, y, ..] = coords;
            let sweep = Gradient::new_sweep((x, y), 0.0, std::f32::consts::TAU);
            (sweep, Affine::rotate_about(angle, Point::new(x, y)))
        }
    };
    // Canvas 2D interpolates the stops "without premultiplying the alpha value".
    let unpremultiplied = vello::peniko::InterpolationAlphaSpace::Unpremultiplied;
    Some((
        gradient
            .with_stops(stops.as_slice())
            .with_interpolation_alpha_space(unpremultiplied),
        placed,
    ))
}

/// The transform's inverse, `None` when it flattens the plane (Canvas 2D then paints nothing
/// that depends on it).
fn invert(ctm: Affine) -> Option<Affine> {
    let det = ctm.determinant();
    (det.is_finite() && det.abs() > 1e-12).then(|| ctm.inverse())
}

/// A `COMPOSITE` op's mode: `globalCompositeOperation` by its index in `COMPOSITES` in
/// packages/core/src/canvas.ts.
fn composite(mode: u8) -> Result<BlendMode, String> {
    let compose = |compose| BlendMode::new(Mix::Normal, compose);
    let mix = |mix| BlendMode::new(mix, Compose::SrcOver);
    Ok(match mode {
        0 => BlendMode::default(),
        1 => compose(Compose::SrcIn),
        2 => compose(Compose::SrcOut),
        3 => compose(Compose::SrcAtop),
        4 => compose(Compose::DestOver),
        5 => compose(Compose::DestIn),
        6 => compose(Compose::DestOut),
        7 => compose(Compose::DestAtop),
        8 => compose(Compose::Plus),
        9 => compose(Compose::Copy),
        10 => compose(Compose::Xor),
        11 => mix(Mix::Multiply),
        12 => mix(Mix::Screen),
        13 => mix(Mix::Overlay),
        14 => mix(Mix::Darken),
        15 => mix(Mix::Lighten),
        16 => mix(Mix::ColorDodge),
        17 => mix(Mix::ColorBurn),
        18 => mix(Mix::HardLight),
        19 => mix(Mix::SoftLight),
        20 => mix(Mix::Difference),
        21 => mix(Mix::Exclusion),
        22 => mix(Mix::Hue),
        23 => mix(Mix::Saturation),
        24 => mix(Mix::Color),
        25 => mix(Mix::Luminosity),
        26 => compose(Compose::Clear),
        other => return Err(format!("Unknown canvas composite operation {other}")),
    })
}

/// Starts an op drawn with `mode` (not source-over): it draws in a layer that composites whole
/// with `mode`, as Chromium composites what an op draws (its shadow and filter too, which draw in
/// layers of their own). Where the op draws nothing the layer is transparent, which clears the
/// bitmap there for `copy`, `source-in`, `source-out`, `destination-in` and `destination-atop`,
/// as the spec's compositing does, within the clip. `clear` clears only where the op draws, as
/// Chromium's does.
fn begin_composite(context: &mut RenderContext, mode: BlendMode, bitmap: Rect) {
    if mode.compose == Compose::Clear {
        context.set_blend_mode(mode);
    } else {
        // The layer's clip is the bitmap within the clip pushed on the context: what lies outside
        // the clip stays.
        context.set_transform(Affine::IDENTITY);
        context.set_fill_rule(Fill::NonZero);
        context.push_layer(Some(&bitmap.to_path(0.1)), Some(mode), None, None, None);
    }
}

fn end_composite(context: &mut RenderContext, mode: BlendMode) {
    if mode.compose == Compose::Clear {
        context.set_blend_mode(BlendMode::default());
    } else {
        context.pop_layer();
    }
}

/// Shaped texts a canvas drew last, kept for the next list that draws the same texts.
#[derive(Default)]
pub(crate) struct TextCache {
    layouts: HashMap<u64, CachedText>,
}

struct CachedText {
    family: Box<str>,
    text: Box<str>,
    size: f32,
    weight: f32,
    italic: bool,
    style: TextStyle,
    layout: Arc<Layout<TextBrush>>,
    used: bool,
}

impl TextCache {
    fn layout(
        &mut self,
        shaper: &mut Shaper<'_>,
        font: CanvasFont<'_>,
        text: &str,
    ) -> Arc<Layout<TextBrush>> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        (
            font.family,
            font.size.to_bits(),
            font.weight.to_bits(),
            font.italic,
            text,
        )
            .hash(&mut hasher);
        font.style.hash_into(&mut hasher);
        let key = hasher.finish();
        let known = self.layouts.get(&key).is_some_and(|cached| {
            &*cached.family == font.family
                && &*cached.text == text
                && cached.size == font.size
                && cached.weight == font.weight
                && cached.italic == font.italic
                && cached.style == font.style
        });
        if !known {
            self.layouts.insert(
                key,
                CachedText {
                    family: font.family.into(),
                    text: text.into(),
                    size: font.size,
                    weight: font.weight,
                    italic: font.italic,
                    style: font.style,
                    layout: Arc::new(shape(shaper.fonts, shaper.layouts, font, text)),
                    used: true,
                },
            );
        }
        let cached = self.layouts.get_mut(&key).expect("inserted above");
        cached.used = true;
        cached.layout.clone()
    }

    /// After a list: only what it drew stays.
    fn sweep(&mut self) {
        self.layouts
            .retain(|_, cached| std::mem::take(&mut cached.used));
    }
}

/// The text engine's font and layout contexts, and outlines for stroked text.
pub(crate) struct Shaper<'a> {
    pub fonts: &'a mut FontContext,
    pub layouts: &'a mut LayoutContext<TextBrush>,
    pub outlines: &'a mut ScaleContext,
}

/// One line of `text` in `font` and its text state, unwrapped.
pub(crate) fn shape(
    fonts: &mut FontContext,
    layouts: &mut LayoutContext<TextBrush>,
    font: CanvasFont<'_>,
    text: &str,
) -> Layout<TextBrush> {
    if font.style.caps == Caps::Normal {
        return build_layout(fonts, layouts, font, text, &[], &[]);
    }
    // Blink picks how to draw the caps by the features of the font the text is in.
    let plain = CanvasFont {
        style: TextStyle {
            caps: Caps::Normal,
            ..font.style
        },
        ..font
    };
    let features = primary_features(&build_layout(fonts, layouts, plain, text, &[], &[]));
    let caps = caps_shaping(font.style.caps, |tag| {
        features.contains(&swash::tag_from_bytes(tag))
    });
    match caps.runs {
        None => build_layout(fonts, layouts, font, text, &[], caps.features),
        Some(runs) => {
            let (text, runs) = caps_text(text, runs);
            build_layout(fonts, layouts, font, &text, &runs, caps.features)
        }
    }
}

/// `shape` once `fontVariantCaps` is settled: `caps` features over all the text, and the
/// `runs` it synthesizes.
fn build_layout(
    fonts: &mut FontContext,
    layouts: &mut LayoutContext<TextBrush>,
    font: CanvasFont<'_>,
    text: &str,
    runs: &[CapsRange],
    caps: &[&str],
) -> Layout<TextBrush> {
    let style = font.style;
    let mut builder = layouts.ranged_builder(fonts, text, 1.0, true);
    builder.set_base_direction(if style.rtl {
        parley::BaseDirection::Rtl
    } else {
        parley::BaseDirection::Ltr
    });
    builder.push_default(StyleProperty::FontSize(font.size));
    // `font-optical-sizing: auto`, as browsers draw canvas text.
    builder.push_default(crate::text::optical_size(font.size));
    builder.push_default(StyleProperty::FontFamily(
        crate::text::font_family_from_name(font.family),
    ));
    builder.push_default(StyleProperty::FontWeight(FontWeight::new(font.weight)));
    if font.italic {
        builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }
    if style.stretch != 1.0 {
        builder.push_default(StyleProperty::FontWidth(parley::FontWidth::from_ratio(
            style.stretch,
        )));
    }
    if style.letter_spacing != 0.0 {
        builder.push_default(StyleProperty::LetterSpacing(style.letter_spacing));
    }
    if style.word_spacing != 0.0 {
        builder.push_default(StyleProperty::WordSpacing(style.word_spacing));
    }
    let features = feature_settings(&style, caps);
    if !features.is_empty() {
        builder.push_default(StyleProperty::FontFeatures(parley::FontFeatures::Source(
            features.into(),
        )));
    }
    // Blink's synthetic small caps are the font at 70% of its size, rounded to a whole pixel
    // (`SimpleFontData::SmallCapsFontData`), at the same variation coordinates.
    let small = (font.size * 0.7).round();
    for (range, run, keeps_case) in runs {
        if run.small {
            builder.push(StyleProperty::FontSize(small), range.clone());
        }
        // Blink shapes each run apart, so nothing kerns or ligates across a change of case. An
        // `smcp` setting on the characters that keep their case (off, where the run does not
        // take the font's) keeps parley's runs apart there too.
        if run.smcp || *keeps_case {
            let mut features = feature_settings(&style, if run.smcp { &["smcp"] } else { &[] });
            if !run.smcp {
                features = [features.as_str(), "\"smcp\" 0"]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
            }
            builder.push(
                StyleProperty::FontFeatures(parley::FontFeatures::Source(features.into())),
                range.clone(),
            );
        }
    }
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    layout
}

/// The OpenType features the text state turns on or off (Blink's `FontFeatureRange`), and the
/// `caps` ones it turns on.
fn feature_settings(style: &TextStyle, caps: &[&str]) -> String {
    let mut settings = Vec::new();
    if !style.kerning {
        settings.push("\"kern\" 0".to_owned());
    }
    if style.speed {
        settings.extend(["liga", "clig", "calt"].map(|tag| format!("\"{tag}\" 0")));
    }
    settings.extend(caps.iter().map(|tag| format!("\"{tag}\" 1")));
    settings.join(", ")
}

/// The feature tags of the font `layout` begins in.
fn primary_features(layout: &Layout<TextBrush>) -> Vec<swash::Tag> {
    for line in layout.lines() {
        for item in line.items() {
            if let parley::PositionedLayoutItem::GlyphRun(glyph_run) = item {
                let font = glyph_run.run().font();
                return FontRef::from_index(font.data.data(), font.index as usize)
                    .map(|font| font.features().map(|feature| feature.tag()).collect())
                    .unwrap_or_default();
            }
        }
    }
    Vec::new()
}

/// How `fontVariantCaps` draws in a font that `has` some features, as Blink's
/// `OpenTypeCapsSupport` does: with the font's own caps features, else synthesized in runs.
struct CapsShaping {
    features: &'static [&'static str],
    /// How the characters that change when uppercased (`[0]`) and the others (`[1]`) draw.
    runs: Option<[CapsRun; 2]>,
}

#[derive(Clone, Copy, PartialEq)]
struct CapsRun {
    case: CaseMap,
    /// In the synthetic small-caps size.
    small: bool,
    /// With the font's `smcp`.
    smcp: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum CaseMap {
    Keep,
    Upper,
    Lower,
}

fn caps_shaping(caps: Caps, has: impl Fn(&[u8; 4]) -> bool) -> CapsShaping {
    const KEEP: CapsRun = CapsRun {
        case: CaseMap::Keep,
        small: false,
        smcp: false,
    };
    const UPPER_SMALL: CapsRun = CapsRun {
        case: CaseMap::Upper,
        small: true,
        smcp: false,
    };
    const SMALL: CapsRun = CapsRun {
        case: CaseMap::Keep,
        small: true,
        smcp: false,
    };
    let features = |features| CapsShaping {
        features,
        runs: None,
    };
    let runs = |lower, same| CapsShaping {
        features: &[],
        runs: Some([lower, same]),
    };
    match caps {
        Caps::Normal => features(&[]),
        // Titling caps are not synthesized.
        Caps::Titling => features(if has(b"titl") { &["titl"] } else { &[] }),
        Caps::Small if has(b"smcp") => features(&["smcp"]),
        Caps::AllSmall if has(b"smcp") && has(b"c2sc") => features(&["smcp", "c2sc"]),
        Caps::Petite if has(b"pcap") => features(&["pcap"]),
        Caps::Petite if has(b"smcp") => features(&["smcp"]),
        Caps::AllPetite if has(b"pcap") && has(b"c2pc") => features(&["pcap", "c2pc"]),
        Caps::AllPetite if has(b"smcp") && has(b"c2sc") => features(&["smcp", "c2sc"]),
        Caps::Unicase if has(b"unic") => features(&["unic"]),
        Caps::Unicase if has(b"smcp") => runs(
            KEEP,
            CapsRun {
                case: CaseMap::Lower,
                small: false,
                smcp: true,
            },
        ),
        Caps::Small | Caps::Petite => runs(UPPER_SMALL, KEEP),
        Caps::AllSmall | Caps::AllPetite => runs(UPPER_SMALL, SMALL),
        Caps::Unicase => runs(KEEP, SMALL),
    }
}

/// A run of `caps_text`: where it lies, how it draws, and whether its characters are those that
/// keep their case when uppercased.
type CapsRange = (std::ops::Range<usize>, CapsRun, bool);

/// `text` with its runs case-mapped as `runs` say, and where each run lies in it. Like Blink's
/// `SmallCapsIterator`, a combining mark goes with the character before it: graphemes go by
/// their first character.
fn caps_text(text: &str, runs: [CapsRun; 2]) -> (String, Vec<CapsRange>) {
    use unicode_segmentation::UnicodeSegmentation;
    let mut out = String::with_capacity(text.len());
    let mut ranges: Vec<CapsRange> = Vec::new();
    for grapheme in text.graphemes(true) {
        let first = grapheme.chars().next().unwrap_or(' ');
        let keeps_case = first.to_uppercase().eq(std::iter::once(first));
        let run = runs[usize::from(keeps_case)];
        let start = out.len();
        match run.case {
            CaseMap::Keep => out.push_str(grapheme),
            CaseMap::Upper => out.push_str(&grapheme.to_uppercase()),
            CaseMap::Lower => out.push_str(&grapheme.to_lowercase()),
        }
        match ranges.last_mut() {
            Some((range, _, kept)) if *kept == keeps_case => range.end = out.len(),
            _ => ranges.push((start..out.len(), run, keeps_case)),
        }
    }
    (out, ranges)
}

/// What `measureText` reports, before the align and baseline offsets: the advance, the ink's
/// left and right (from the start), its ascent and descent (from the alphabetic baseline), and
/// the font's ascent and descent.
pub(crate) fn metrics(layout: &Layout<TextBrush>, outlines: &mut ScaleContext) -> [f32; 7] {
    let (ascent, descent) = font_extent(layout);
    let baseline = first_baseline(layout);
    let ink = glyph_outlines(layout, outlines, false);
    let [left, right, top, bottom] = if ink.elements().is_empty() {
        [0.0; 4]
    } else {
        let bounds = ink.bounding_box();
        [
            bounds.x0,
            bounds.x1,
            baseline - bounds.y0,
            bounds.y1 - baseline,
        ]
    };
    [
        layout.width(),
        left as f32,
        right as f32,
        top as f32,
        bottom as f32,
        ascent as f32,
        descent as f32,
    ]
}

fn font_extent(layout: &Layout<TextBrush>) -> (f64, f64) {
    layout.root_span_metrics().map_or((0.0, 0.0), |metrics| {
        (f64::from(metrics.ascent), f64::from(metrics.descent.abs()))
    })
}

fn first_baseline(layout: &Layout<TextBrush>) -> f64 {
    layout
        .lines()
        .next()
        .map_or(0.0, |line| f64::from(line.metrics().baseline))
}

/// The glyphs of `layout` as one path, in layout space (y down), with the slant and faux bold
/// `crate::text::draw_layout` gives a face the family lacks. `stroked`: as `strokeText` traces
/// them, a faux bold glyph widened to where the fill's second pass reaches instead.
fn glyph_outlines(
    layout: &Layout<TextBrush>,
    outlines: &mut ScaleContext,
    stroked: bool,
) -> BezPath {
    let mut path = BezPath::new();
    for line in layout.lines() {
        for item in line.items() {
            let parley::PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            let slant = crate::text::synthetic_glyph_transform(
                Affine::IDENTITY,
                run.synthesis(),
                glyph_run.baseline(),
            );
            let Some(mut glyphs) = crate::text::GlyphOutlines::new(run, outlines, stroked) else {
                continue;
            };
            for glyph in glyph_run.positioned_glyphs() {
                let origin = Affine::translate((f64::from(glyph.x), f64::from(glyph.y)));
                glyphs.append(glyph.id, slant * origin, &mut path);
            }
        }
    }
    path
}

/// How far below the alphabetic baseline the `textBaseline` line is, as Chromium places it:
/// `top`, `middle` and `bottom` on the em box (the font's ascent and descent scaled to sum to
/// its size), `hanging` and `ideographic` from the ascent and descent themselves.
fn baseline_shift(baseline: u8, ascent: f64, descent: f64, size: f64) -> f64 {
    let extent = ascent + descent;
    let (em_ascent, em_descent) = if extent > 0.0 {
        (size * ascent / extent, size * descent / extent)
    } else {
        (size, 0.0)
    };
    match baseline {
        1 => -em_ascent,
        2 => -ascent * 0.8,
        3 => -(em_ascent - em_descent) / 2.0,
        4 => descent,
        5 => em_descent,
        _ => 0.0,
    }
}

fn draw_text<P: PaintTarget>(
    target: &mut P,
    ctm: Affine,
    shaper: &mut Shaper<'_>,
    cache: &mut TextCache,
    text: &TextOp<'_>,
) {
    if text.color.components[3] <= 0.0 || text.text.is_empty() {
        return;
    }
    let layout = cache.layout(shaper, text.font, text.text);
    let place = text_place(&layout, ctm, text);
    if text.flags & TEXT_STROKE != 0 {
        let outline = glyph_outlines(&layout, shaper.outlines, true);
        target.stroke(&Stroke::new(text.line_width), place, text.color, &outline);
        return;
    }
    target.push_transform(place);
    crate::text::draw_layout(target, &layout, (0.0, 0.0), text.color, 1.0);
    target.pop_transform();
}

/// Layout space to bitmap pixels for a `TEXT` op: its alignment, baseline, `maxWidth` squeeze
/// and transform.
fn text_place(layout: &Layout<TextBrush>, ctm: Affine, text: &TextOp<'_>) -> Affine {
    let width = f64::from(layout.width());
    let (ascent, descent) = font_extent(layout);
    let squeeze = if text.flags & TEXT_MAX_WIDTH != 0 && width > text.max_width && width > 0.0 {
        text.max_width / width
    } else {
        1.0
    };
    // `start` and `end` follow the direction.
    let rtl = text.font.style.rtl;
    let align = match text.align {
        0 if rtl => -width,
        1 if !rtl => -width,
        3 => -width,
        4 => -width / 2.0,
        _ => 0.0,
    };
    let shift = baseline_shift(text.baseline, ascent, descent, f64::from(text.font.size));
    let rise = shift + first_baseline(layout);
    ctm * Affine::translate((text.x, text.y))
        * Affine::scale_non_uniform(squeeze, 1.0)
        * Affine::translate((align, -rise))
}

#[cfg(not(target_arch = "wasm32"))]
mod measure {
    use super::*;
    use std::cell::RefCell;

    /// Contexts `measureText` shapes with on the JS thread, from the fonts the window's text
    /// engine has: rebuilt when the app registers more.
    struct Measurer {
        fonts: FontContext,
        layouts: LayoutContext<TextBrush>,
        outlines: ScaleContext,
        app_fonts: usize,
    }

    thread_local! {
        static MEASURER: RefCell<Option<Measurer>> = const { RefCell::new(None) };
    }

    /// `input`: size, weight, italic (0/1), the text state as a `TEXT_STYLE` op holds it (its
    /// flags and caps in the low two bytes of a word, then letter spacing, word spacing and
    /// stretch), the family's UTF-8 length (words), the family, then the text to the end.
    /// Writes `metrics` (7 f32) to `out`. 0, or -1 on bad input.
    pub(super) fn measure(input: &[u8], out: &mut [f32; 7]) -> Result<(), String> {
        let mut reader = Reader::checking(input, 0);
        let size = reader.number()? as f32;
        let weight = reader.number()? as f32;
        let italic = reader.word()? != 0;
        let [flags, caps, ..] = reader.word()?.to_le_bytes();
        let style = TextStyle::new(
            flags,
            caps,
            [reader.number()?, reader.number()?, reader.number()?],
        )?;
        let family = reader.string()?;
        let text = std::str::from_utf8(&input[reader.at.min(input.len())..])
            .map_err(|_| "measureText text is not UTF-8".to_string())?;
        font_size(size, weight)?;
        measure_font(
            CanvasFont {
                family,
                size,
                weight,
                italic,
                style,
            },
            text,
            out,
        );
        Ok(())
    }

    /// The metrics of `text` in `font`, a font `font_size` takes.
    pub(super) fn measure_font(font: CanvasFont<'_>, text: &str, out: &mut [f32; 7]) {
        MEASURER.with_borrow_mut(|slot| {
            let registered = crate::text::app_fonts::len();
            if slot
                .as_ref()
                .is_none_or(|measurer| measurer.app_fonts != registered)
            {
                let mut fonts = crate::text::app_fonts::context();
                crate::text::prefer_han_fallback(&mut fonts, crate::text::ui_locale());
                *slot = Some(Measurer {
                    fonts,
                    layouts: LayoutContext::new(),
                    outlines: ScaleContext::new(),
                    app_fonts: registered,
                });
            }
            let Some(measurer) = slot.as_mut() else {
                return;
            };
            let layout = shape(&mut measurer.fonts, &mut measurer.layouts, font, text);
            *out = metrics(&layout, &mut measurer.outlines);
        });
    }
}

/// `CanvasRenderingContext2D.measureText` on the calling thread with the window's fonts: `input`
/// as `measure::measure` reads it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn measure_text(input: &[u8]) -> Result<[f32; 7], String> {
    let mut metrics = [0.0f32; 7];
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        measure::measure(input, &mut metrics)
    }))
    .map_err(|_| "measureText panicked".to_string())??;
    Ok(metrics)
}

/// `measureText` of a Rust app's 2D context, as `measure_text` measures: advance, ink left and
/// right, ink ascent and descent, font ascent and descent, in CSS px.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub fn measure_canvas_text(
    family: &str,
    size: f32,
    weight: f32,
    italic: bool,
    style: TextStyle,
    text: &str,
) -> Result<[f32; 7], String> {
    font_size(size, weight)?;
    let font = CanvasFont {
        family,
        size,
        weight,
        italic,
        style: style.checked()?,
    };
    let mut metrics = [0.0f32; 7];
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        measure::measure_font(font, text, &mut metrics)
    }))
    .map_err(|_| "measureText panicked".to_string())?;
    Ok(metrics)
}

/// `CanvasRenderingContext2D.measureText`: measures on the calling thread with the window's
/// fonts. `input` as `measure::measure` reads it; 28 bytes of metrics go to `out`. 0, or -1.
///
/// # Safety
/// `input` points to `len` readable bytes and `out` to 28 writable ones.
#[cfg(not(target_arch = "wasm32"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tarve_canvas_measure_text(
    input: *const u8,
    len: u32,
    out: *mut u8,
) -> i32 {
    if input.is_null() || out.is_null() {
        return -1;
    }
    let input = unsafe { std::slice::from_raw_parts(input, len as usize) };
    match measure_text(input) {
        Ok(metrics) => {
            for (index, value) in metrics.iter().enumerate() {
                let bytes = value.to_le_bytes();
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out.add(index * 4), 4) };
            }
            0
        }
        _ => -1,
    }
}

mod dashes;
mod effects;
pub(crate) use effects::filtered;
mod pattern;
mod sampling;
#[cfg(test)]
mod tests;
#[cfg_attr(not(feature = "rust-host"), allow(dead_code))]
pub(crate) mod typed;
