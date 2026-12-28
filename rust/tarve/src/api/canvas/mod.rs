//! `<canvas>`'s 2D context for Rust apps (@tarve/core canvas.ts, canvas-path.ts and
//! canvas-engine.ts): HTML's `CanvasRenderingContext2D`, `Path2D`, `OffscreenCanvas`,
//! `ImageBitmap` and `create_image_bitmap`. A context records its calls as the typed ops native's
//! canvas draws (`host::CanvasOp`), and native rasterizes them onto the canvas's
//! `width`×`height` bitmap once, with the rasterizer a TypeScript app's canvas has: no list
//! encoding between them.
//!
//! A mounted canvas's context (`app.canvas(id).get_context(..)`, a ref's `canvas()`) sends the
//! calls of a frame together once the frame's callbacks ran, as one `Command::CanvasDraw`;
//! drawing outside a frame asks for the next one. Its bitmap is in its window, which runs on a
//! thread of its own: reading it (`read_image_data`, `to_data_url`, `create_image_bitmap` of it)
//! is a `Request` its window answers. A pattern of it, or an `OffscreenCanvas` drawing it, takes
//! its pixels as they are then, which its window copies in order with the drawings it is sent. An
//! `OffscreenCanvas` draws a native bitmap of its own on the app thread, by the end of the turn or
//! once its pixels are read; a drawing of it naming a mounted canvas or an http(s) image waits for
//! those pixels, and the drawings after it, as on a `<canvas>` (`OffscreenCanvas::loaded`).
//! Nothing here runs until an app makes a context.
//! Differs from TSX: a text filled or stroked with a gradient paints the gradient on its glyphs, as Chrome does, where canvas.ts paints the gradient's first stop.
//! Differs from TSX: a mounted canvas's pixels are read by `read_image_data` (and `CanvasController::get_image_data`), a `Request` its window answers, and its `get_image_data` refuses, where canvas.ts's `getImageData` answers at once through a synchronous bridge request that blocks the app thread.
mod load;
mod offscreen;
mod path;
mod style;
#[cfg(test)]
mod tests;

pub(crate) use load::{fetch_source, forget_held, is_remote};
pub use offscreen::{
    Blob, ColorSpaceConversion, ImageBitmap, ImageBitmapOptions, ImageBitmapSource,
    ImageOrientation, OffscreenCanvas, PremultiplyAlpha, ResizeQuality, create_image_bitmap,
};
pub use path::{Matrix2D, Path2D, RoundRectRadii, RoundRectRadius};
pub use style::{
    CanvasGradient, CanvasPattern, CanvasStyle, CompositeOperation, Direction, FillRule,
    FontKerning, FontStretch, FontVariantCaps, ImageSmoothingQuality, Keyword, LineCap, LineJoin,
    Repetition, TextAlign, TextBaseline, TextRendering,
};

use super::{AppHandle, CanvasController, Error, Request, invalid, unexpected, with_state, wrap};
use path::{
    Builder, IDENTITY, Matrix, Pen, append_placed, fill_contains, invert, path_bounds,
    path_methods, place, stored, stroke_contains,
};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use style::{
    DEFAULT_FONT, Filters, FontSpec, Length, Paint, filters, font_spec, length_px, rgba_of,
    with_alpha,
};
use tarve_native::host::kurbo::{BezPath, PathEl};
use tarve_native::host::{
    self, BitmapImage, CanvasDrawImage, CanvasDrawing, CanvasImageSource, CanvasOp, CanvasPaint,
    CanvasText, CanvasTextStyle, Command, Event, ImageSource,
};
use tarve_style::Rgba;

/// The largest bitmap side, as native allows.
const MAX_SIDE: u32 = 32_768;
/// How far a curve's flattening may stray for `is_point_in_stroke` and `scroll_path_into_view`,
/// in canvas pixels.
const HIT_TOLERANCE: f64 = 0.01;

/// What `get_context` takes (HTML's `CanvasRenderingContext2DSettings`) and
/// `get_context_attributes` reports: Tarve's canvases are 8-bit sRGB whatever is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextSettings {
    /// False: the canvas is opaque, its bitmap opaque black where nothing drew.
    pub alpha: bool,
    pub desynchronized: bool,
    pub color_space: ColorSpace,
    pub color_type: ColorType,
    pub will_read_frequently: bool,
}

impl Default for ContextSettings {
    fn default() -> Self {
        Self {
            alpha: true,
            desynchronized: false,
            color_space: ColorSpace::Srgb,
            color_type: ColorType::Unorm8,
            will_read_frequently: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSpace {
    #[default]
    Srgb,
    DisplayP3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorType {
    #[default]
    Unorm8,
    Float16,
}

/// RGBA pixels, straight alpha, rows top to bottom (`create_image_data`, `get_image_data`,
/// `put_image_data`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageData {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl ImageData {
    /// Transparent black pixels.
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        let Some(bytes) = rgba_len(width, height) else {
            return invalid(format!("ImageData {width}×{height} is too large"));
        };
        Self::with_data(width, height, vec![0; bytes])
    }

    /// `data`: `width`×`height` RGBA pixels.
    pub fn with_data(width: u32, height: u32, data: Vec<u8>) -> Result<Self, Error> {
        if width == 0 || height == 0 {
            return invalid("ImageData needs a positive integer width and height");
        }
        if rgba_len(width, height) != Some(data.len()) {
            return invalid(format!(
                "ImageData: {} bytes for {width}×{height}",
                data.len()
            ));
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }
}

fn rgba_len(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)
}

/// What `measure_text` reports, in CSS px from the text's alignment point and baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f64,
    pub actual_bounding_box_left: f64,
    pub actual_bounding_box_right: f64,
    pub actual_bounding_box_ascent: f64,
    pub actual_bounding_box_descent: f64,
    pub font_bounding_box_ascent: f64,
    pub font_bounding_box_descent: f64,
    pub em_height_ascent: f64,
    pub em_height_descent: f64,
}

/// What `parse_canvas_font` reads of a `font` value.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasFont {
    pub italic: bool,
    /// `None` when the value names none.
    pub weight: Option<f64>,
    pub size: f64,
    /// The first family, unquoted.
    pub family: String,
}

/// The free functions of this module (`surface::describe`).
#[cfg(feature = "testing")]
pub(crate) const FUNCTIONS: &[&str] = &["create_image_bitmap", "parse_canvas_font"];

/// A CSS `font` value as a `Text` takes it: `10px sans-serif` when it is not a font.
pub fn parse_canvas_font(font: &str) -> CanvasFont {
    let Some((parts, weight)) = style::font_parts(font) else {
        return CanvasFont {
            italic: false,
            weight: None,
            size: 10.0,
            family: "sans-serif".into(),
        };
    };
    let unquoted = parts.family.replace(['"', '\''], "");
    let family = unquoted
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    CanvasFont {
        italic: parts.italic,
        weight,
        size: parts.size,
        family,
    }
}

/// An image `draw_image`, `create_pattern` and `create_image_bitmap` take: a path or an http(s)
/// URL as `<img src>` takes it, image bytes or pixels, a mounted canvas (its controller or its
/// context), an `OffscreenCanvas` (or its context) or an `ImageBitmap`. A canvas is drawn as its
/// bitmap is when the call is made.
#[derive(Clone, Copy, Debug)]
pub enum CanvasImage<'a> {
    Path(&'a str),
    Source(&'a ImageSource),
    Canvas(&'a CanvasController),
    Context(&'a CanvasRenderingContext2D),
    Offscreen(&'a OffscreenCanvas),
    Bitmap(&'a ImageBitmap),
}

impl<'a> From<&'a str> for CanvasImage<'a> {
    fn from(path: &'a str) -> Self {
        Self::Path(path)
    }
}

impl<'a> From<&'a String> for CanvasImage<'a> {
    fn from(path: &'a String) -> Self {
        Self::Path(path)
    }
}

impl<'a> From<&'a ImageSource> for CanvasImage<'a> {
    fn from(source: &'a ImageSource) -> Self {
        Self::Source(source)
    }
}

impl<'a> From<&'a CanvasController> for CanvasImage<'a> {
    fn from(canvas: &'a CanvasController) -> Self {
        Self::Canvas(canvas)
    }
}

impl<'a> From<&'a CanvasRenderingContext2D> for CanvasImage<'a> {
    fn from(context: &'a CanvasRenderingContext2D) -> Self {
        Self::Context(context)
    }
}

impl<'a> From<&'a OffscreenCanvas> for CanvasImage<'a> {
    fn from(canvas: &'a OffscreenCanvas) -> Self {
        Self::Offscreen(canvas)
    }
}

impl<'a> From<&'a ImageBitmap> for CanvasImage<'a> {
    fn from(bitmap: &'a ImageBitmap) -> Self {
        Self::Bitmap(bitmap)
    }
}

/// A mounted canvas: its window (`None`: the first) and id.
type CanvasKey = (Option<Arc<str>>, String);

/// What tells a drawing's images apart: each is named once per drawing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SourceKey {
    Path(String),
    Image(String),
    Canvas(String),
    Bitmap(u32),
}

/// A `draw_image` or `create_pattern` source as a drawing names it, its pixels taken when it was
/// made.
#[derive(Clone)]
pub(crate) struct Source {
    key: SourceKey,
    image: CanvasImageSource,
    /// An image decoded from a file, which Chromium draws through its decode cache (a canvas, an
    /// ImageBitmap or RGBA pixels are not).
    decoded: bool,
    /// A mounted canvas, drawn as its bitmap is when the drawing draws.
    canvas: Option<CanvasKey>,
    /// A mounted canvas's pixels as they were when taken, which its window fills: the image
    /// `image` names, held until no drawing sent names it.
    snapshot: Option<Rc<load::Snapshot>>,
}

impl Source {
    /// `image` as a context draws it (`snapshot`: a mounted canvas as its pixels are now, which an
    /// OffscreenCanvas draws and a pattern holds; else as its bitmap is when the drawing draws).
    fn of(image: CanvasImage<'_>, snapshot: bool) -> Result<Self, Error> {
        Ok(match image {
            CanvasImage::Path(path) => {
                if path.is_empty() {
                    return invalid("Image src must not be empty");
                }
                Self {
                    key: SourceKey::Path(path.to_string()),
                    image: CanvasImageSource::Path {
                        path: host::Src::new(path),
                    },
                    decoded: true,
                    canvas: None,
                    snapshot: None,
                }
            }
            CanvasImage::Source(source) => Self {
                key: SourceKey::Image(source.key().to_string()),
                image: CanvasImageSource::Image {
                    image: Box::new(source.clone()),
                },
                decoded: matches!(source, ImageSource::Encoded { .. }),
                canvas: None,
                snapshot: None,
            },
            CanvasImage::Canvas(canvas) => Self::mounted(
                (canvas.app().window.clone(), canvas.id().to_string()),
                snapshot,
            )?,
            CanvasImage::Context(context) => context.source(snapshot)?,
            CanvasImage::Offscreen(canvas) => Self::bitmap(canvas.snapshot()?),
            CanvasImage::Bitmap(bitmap) => Self::bitmap(bitmap.drawn()?),
        })
    }

    fn mounted(key: CanvasKey, snapshot: bool) -> Result<Self, Error> {
        if !snapshot {
            return Ok(Self {
                key: SourceKey::Canvas(key.1.clone()),
                image: CanvasImageSource::Canvas {
                    canvas: key.1.clone(),
                },
                decoded: false,
                canvas: Some(key),
                snapshot: None,
            });
        }
        let size = CANVASES.with_borrow(|canvases| {
            canvases
                .mounted
                .get(&key)
                .map(|mounted| (mounted.width, mounted.height))
        });
        match size {
            None => return invalid(format!("no <canvas> with id \"{}\" is mounted", key.1)),
            Some((0, _) | (_, 0)) => return invalid("The image is an empty canvas"),
            Some(_) => {}
        }
        let snapshot = load::Snapshot::take(&key)?;
        let mut source = Self::bitmap(snapshot.handle);
        source.snapshot = Some(Rc::new(snapshot));
        Ok(source)
    }

    /// The pixels the image `handle` holds now.
    fn bitmap(handle: u32) -> Self {
        Self {
            key: SourceKey::Bitmap(handle),
            image: CanvasImageSource::Bitmap {
                bitmap: BitmapImage::new(handle),
            },
            decoded: false,
            canvas: None,
            snapshot: None,
        }
    }
}

/// A `clip()` path in canvas space and its fill rule. Shared, never changed: a saved state and
/// the drawing tell their clips apart by identity.
struct Clip {
    path: BezPath,
    rule: FillRule,
}

#[derive(Clone)]
struct State {
    fill_style: CanvasStyle,
    fill_paint: Paint,
    stroke_style: CanvasStyle,
    stroke_paint: Paint,
    shadow_color: String,
    shadow_rgba: u32,
    shadow_blur: f64,
    shadow_offset_x: f64,
    shadow_offset_y: f64,
    filter: String,
    filters: Filters,
    line_width: f64,
    line_cap: LineCap,
    line_join: LineJoin,
    miter_limit: f64,
    global_alpha: f64,
    font: String,
    font_spec: FontSpec,
    text_align: TextAlign,
    text_baseline: TextBaseline,
    direction: Direction,
    letter_spacing: String,
    letter_spacing_length: Length,
    word_spacing: String,
    word_spacing_length: Length,
    font_kerning: FontKerning,
    font_stretch: FontStretch,
    font_variant_caps: FontVariantCaps,
    text_rendering: TextRendering,
    transform: Matrix,
    line_dash: Vec<f64>,
    line_dash_offset: f64,
    global_composite_operation: CompositeOperation,
    image_smoothing_enabled: bool,
    image_smoothing_quality: ImageSmoothingQuality,
    clip: Vec<Rc<Clip>>,
}

impl Default for State {
    fn default() -> Self {
        let black = "#000000";
        Self {
            fill_style: black.into(),
            fill_paint: Paint::Solid(0xff00_0000),
            stroke_style: black.into(),
            stroke_paint: Paint::Solid(0xff00_0000),
            shadow_color: "rgba(0, 0, 0, 0)".into(),
            shadow_rgba: 0,
            shadow_blur: 0.0,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            filter: "none".into(),
            filters: None,
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            global_alpha: 1.0,
            font: DEFAULT_FONT.into(),
            font_spec: font_spec(DEFAULT_FONT).expect("the default font is a font"),
            text_align: TextAlign::Start,
            text_baseline: TextBaseline::Alphabetic,
            direction: Direction::Inherit,
            letter_spacing: "0px".into(),
            letter_spacing_length: Length::zero(),
            word_spacing: "0px".into(),
            word_spacing_length: Length::zero(),
            font_kerning: FontKerning::Auto,
            font_stretch: FontStretch::Normal,
            font_variant_caps: FontVariantCaps::Normal,
            text_rendering: TextRendering::Auto,
            transform: IDENTITY,
            line_dash: Vec::new(),
            line_dash_offset: 0.0,
            global_composite_operation: CompositeOperation::SourceOver,
            image_smoothing_enabled: true,
            image_smoothing_quality: ImageSmoothingQuality::Low,
            clip: Vec::new(),
        }
    }
}

/// An OffscreenCanvas's bitmap, its pixels as `draw_image` took them last while it has not
/// changed since, and the OffscreenCanvas (`canvas()`).
struct Own {
    handle: u32,
    snapshot: Option<u32>,
    canvas: Weak<RefCell<offscreen::Canvas>>,
}

impl Own {
    fn release_snapshot(&mut self) {
        if let Some(snapshot) = self.snapshot.take() {
            host::canvas_release(snapshot);
        }
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        self.release_snapshot();
        host::canvas_release(self.handle);
    }
}

/// What a context draws.
enum Target {
    /// A drawing apart from any canvas (an `<canvas onDraw>` element's): nothing to read.
    Detached,
    Mounted(CanvasKey),
    Offscreen(Own),
}

struct Inner {
    this: Weak<RefCell<Inner>>,
    state: State,
    stack: Vec<State>,
    /// The current path, in canvas space: points go through the transform as they are added.
    path: Builder,
    width: u32,
    height: u32,
    attributes: ContextSettings,
    target: Target,
    /// The calls since the drawing was last taken: what native draws on the bitmap next.
    ops: Vec<CanvasOp>,
    /// The drawing starts by clearing the bitmap.
    clears: bool,
    /// The transform, clip, compositing, text state, shadow (RGBA, blur, x and y offsets; zeros
    /// for none) and filter the drawing's ops set last.
    list_transform: Matrix,
    list_clip: Vec<Rc<Clip>>,
    list_composite: CompositeOperation,
    list_text_style: CanvasTextStyle,
    list_shadow: (u32, f64, f64, f64),
    list_filter: Filters,
    /// The images the drawing names.
    images: Vec<CanvasImageSource>,
    image_index: FxHashMap<SourceKey, u32>,
    /// The mounted canvases' pixels the drawing names, held until it is sent or drawn.
    holds: Vec<Rc<load::Snapshot>>,
    /// What an OffscreenCanvas's drawing waits for, by image index.
    loads: Vec<(u32, Rc<load::Load>)>,
    /// An OffscreenCanvas's drawings waiting for what they name, oldest first.
    waiting: VecDeque<Waiting>,
    /// What `loaded` answers once no drawing waits.
    loaded: Vec<super::request::Resolver<()>>,
    /// The drawing changed since it was last taken.
    changed: bool,
    /// The last clearing drawing taken: the same again draws the same pixels.
    committed: Option<(Vec<CanvasOp>, Vec<CanvasImageSource>)>,
    /// The `<canvas>` element whose own drawing this is (`element_drawing`): its colour is
    /// `currentcolor`'s.
    element: Option<String>,
}

/// An OffscreenCanvas's drawing that waits for mounted canvases' pixels or remote images
/// (`loads`, by image index), with the pixels it holds.
struct Waiting {
    drawing: CanvasDrawing,
    loads: Vec<(u32, Rc<load::Load>)>,
    holds: Vec<Rc<load::Snapshot>>,
}

/// HTML's `CanvasRenderingContext2D`. Its current path is in canvas space: points go through the
/// transform as they are added. Clones are the same context. App thread only.
#[derive(Clone)]
pub struct CanvasRenderingContext2D(Rc<RefCell<Inner>>);

impl PartialEq for CanvasRenderingContext2D {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for CanvasRenderingContext2D {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.0.borrow();
        f.debug_struct("CanvasRenderingContext2D")
            .field("width", &inner.width)
            .field("height", &inner.height)
            .finish()
    }
}

/// What the canvas a context draws is (`canvas()`).
#[derive(Clone, Debug)]
pub enum ContextCanvas {
    Mounted(CanvasController),
    Offscreen(OffscreenCanvas),
}

macro_rules! accessors {
    ($($(#[$meta:meta])* $get:ident, $set:ident: $ty:ty, |$state:ident, $value:ident| $apply:expr;)*) => {
        $(
            $(#[$meta])*
            pub fn $get(&self) -> $ty {
                self.0.borrow().state.$get
            }

            pub fn $set(&self, $value: $ty) {
                let mut inner = self.0.borrow_mut();
                let $state = &mut inner.state;
                $apply
            }
        )*
    };
}

/// The keyword settings: each takes its enum or the name HTML writes (`set_line_cap("round")`),
/// and ignores a name that is none of its values, as Chrome does.
macro_rules! keyword_accessors {
    ($($(#[$meta:meta])* $get:ident, $set:ident: $ty:ty;)*) => {
        $(
            $(#[$meta])*
            pub fn $get(&self) -> $ty {
                self.0.borrow().state.$get
            }

            pub fn $set(&self, value: impl Into<Keyword<$ty>>) {
                if let Some(value) = value.into().value() {
                    self.0.borrow_mut().state.$get = value;
                }
            }
        )*
    };
}

/// A fill rule argument: a name that is none fails, as TypeScript throws.
fn fill_rule(rule: impl Into<Keyword<FillRule>>) -> FillRule {
    rule.into()
        .named()
        .unwrap_or_else(|name| panic!("{name:?} is not a fill rule: \"nonzero\" or \"evenodd\""))
}

impl CanvasRenderingContext2D {
    /// A context apart from any canvas (`new CanvasRenderingContext2D(width, height)`): `width`
    /// and `height` at most 32768.
    pub fn new(width: u32, height: u32, settings: ContextSettings) -> Result<Self, Error> {
        Self::make(width, height, settings, Target::Detached)
    }

    fn make(
        width: u32,
        height: u32,
        settings: ContextSettings,
        target: Target,
    ) -> Result<Self, Error> {
        let context = Self(Rc::new_cyclic(|this| {
            RefCell::new(Inner {
                this: this.clone(),
                state: State::default(),
                stack: Vec::new(),
                path: Builder::default(),
                width: 0,
                height: 0,
                attributes: settings,
                target,
                ops: Vec::new(),
                clears: false,
                list_transform: IDENTITY,
                list_clip: Vec::new(),
                list_composite: CompositeOperation::SourceOver,
                list_text_style: CanvasTextStyle::default(),
                list_shadow: (0, 0.0, 0.0, 0.0),
                list_filter: None,
                images: Vec::new(),
                image_index: FxHashMap::default(),
                holds: Vec::new(),
                loads: Vec::new(),
                waiting: VecDeque::new(),
                loaded: Vec::new(),
                changed: false,
                committed: None,
                element: None,
            })
        }));
        context.0.borrow_mut().resize(width, height)?;
        Ok(context)
    }

    fn offscreen(
        width: u32,
        height: u32,
        settings: ContextSettings,
        canvas: Weak<RefCell<offscreen::Canvas>>,
    ) -> Result<Self, Error> {
        let handle = host::canvas_bitmap_new(width, height).map_err(Error::Native)?;
        Self::make(
            width,
            height,
            settings,
            Target::Offscreen(Own {
                handle,
                snapshot: None,
                canvas,
            }),
        )
    }

    pub fn width(&self) -> u32 {
        self.0.borrow().width
    }

    pub fn height(&self) -> u32 {
        self.0.borrow().height
    }

    /// The mounted canvas it draws, or its OffscreenCanvas (HTML's `ctx.canvas`, a `draw_image`
    /// source); `None` apart from any canvas, or once its OffscreenCanvas is gone.
    pub fn canvas(&self) -> Option<ContextCanvas> {
        match &self.0.borrow().target {
            Target::Detached => None,
            Target::Mounted((window, id)) => {
                let app = with_state(|state| state.handle(window.clone()))?;
                Some(ContextCanvas::Mounted(app.canvas(id)))
            }
            Target::Offscreen(own) => own
                .canvas
                .upgrade()
                .map(|canvas| ContextCanvas::Offscreen(OffscreenCanvas(canvas))),
        }
    }

    /// HTML's `reset()`: the bitmap clears (to opaque black on an opaque canvas), and the state,
    /// saved states and path start over.
    pub fn reset(&self) {
        let mut inner = self.0.borrow_mut();
        inner.state = State::default();
        inner.stack.clear();
        inner.path.clear();
        inner.restart(true);
        inner.mark_changed();
    }

    /// The settings it was made with.
    pub fn get_context_attributes(&self) -> ContextSettings {
        ContextSettings {
            color_space: ColorSpace::Srgb,
            color_type: ColorType::Unorm8,
            ..self.0.borrow().attributes
        }
    }

    /// Always false: a Tarve canvas's bitmap lives in memory, apart from the GPU, and is never
    /// lost.
    pub fn is_context_lost(&self) -> bool {
        false
    }

    /// HTML's `scrollPathIntoView`: the scroll areas around the canvas scroll to show the box
    /// around the path (the current one, or `path` under the transform), its top at the top of
    /// each and moved sideways only as far as it takes, once native draws the calls before it. An
    /// OffscreenCanvas, which no element shows, has nothing to scroll.
    pub fn scroll_path_into_view(&self, path: Option<&Path2D>) {
        let mut inner = self.0.borrow_mut();
        if matches!(inner.target, Target::Offscreen(_)) {
            return;
        }
        let bounds = match path {
            Some(path) => path_bounds(&inner.placed(path), HIT_TOLERANCE),
            None => path_bounds(&inner.path.path, HIT_TOLERANCE),
        };
        let Some(bounds) = bounds.filter(|bounds| bounds.iter().all(|value| value.is_finite()))
        else {
            return;
        };
        inner.push(CanvasOp::Reveal(bounds.map(|value| value as f32)));
    }

    /// `fillStyle`: a colour that is not one is ignored.
    pub fn fill_style(&self) -> CanvasStyle {
        self.0.borrow().state.fill_style.clone()
    }

    /// What `currentcolor` reads in its colours (`fill_style`, `stroke_style`, `shadow_color`,
    /// `filter`), as Chrome's canvas: its canvas element's colour (a mounted one's, or the one
    /// whose own drawing it is); black for a context of no element (an OffscreenCanvas's, a
    /// detached one's) or one not laid out.
    fn current_color(&self) -> Rgba {
        let inner = self.0.borrow();
        crate::dom::with(|dom| {
            let key = match (&inner.target, &inner.element) {
                (Target::Mounted((window, id)), _) => dom.key_in(window.as_deref(), id),
                // An element's own drawing runs in its effect, so in its window.
                (_, Some(id)) => dom.key_of(id),
                _ => None,
            };
            element_color(dom, key?)
        })
        .unwrap_or(Rgba::BLACK)
    }

    pub fn set_fill_style(&self, style: impl Into<CanvasStyle>) {
        let style = style.into();
        if let Some(paint) = Paint::of(&style, || self.current_color()) {
            let mut inner = self.0.borrow_mut();
            let state = &mut inner.state;
            state.fill_style = style;
            state.fill_paint = paint;
        }
    }

    pub fn stroke_style(&self) -> CanvasStyle {
        self.0.borrow().state.stroke_style.clone()
    }

    pub fn set_stroke_style(&self, style: impl Into<CanvasStyle>) {
        let style = style.into();
        if let Some(paint) = Paint::of(&style, || self.current_color()) {
            let mut inner = self.0.borrow_mut();
            let state = &mut inner.state;
            state.stroke_style = style;
            state.stroke_paint = paint;
        }
    }

    accessors! {
        line_width, set_line_width: f64, |state, value| if value > 0.0 && value.is_finite() { state.line_width = value };
        miter_limit, set_miter_limit: f64, |state, value| if value > 0.0 && value.is_finite() { state.miter_limit = value };
        global_alpha, set_global_alpha: f64, |state, value| if (0.0..=1.0).contains(&value) { state.global_alpha = value };
        line_dash_offset, set_line_dash_offset: f64, |state, value| if value.is_finite() { state.line_dash_offset = value };
        /// The shadow's blur (a Gaussian of deviation `shadow_blur` / 2, at most 128 as in
        /// Chromium), in canvas pixels whatever the transform.
        shadow_blur, set_shadow_blur: f64, |state, value| if value >= 0.0 && value.is_finite() { state.shadow_blur = value };
        shadow_offset_x, set_shadow_offset_x: f64, |state, value| if value.is_finite() { state.shadow_offset_x = value };
        shadow_offset_y, set_shadow_offset_y: f64, |state, value| if value.is_finite() { state.shadow_offset_y = value };
        /// Whether `draw_image` and patterns smooth their images (as Chromium's CPU canvas);
        /// false: each takes the nearest pixel.
        image_smoothing_enabled, set_image_smoothing_enabled: bool, |state, value| state.image_smoothing_enabled = value;
    }

    keyword_accessors! {
        line_cap, set_line_cap: LineCap;
        line_join, set_line_join: LineJoin;
        text_align, set_text_align: TextAlign;
        text_baseline, set_text_baseline: TextBaseline;
        /// The text's paragraph direction, which `TextAlign::Start` and `End` follow.
        direction, set_direction: Direction;
        /// `None` turns the font's kerning off; `Auto` and `Normal` keep it.
        font_kerning, set_font_kerning: FontKerning;
        /// The font's width: a family's narrower or wider face, or a variable font's `wdth`.
        font_stretch, set_font_stretch: FontStretch;
        /// The font's caps features, or caps synthesized from uppercase glyphs at 70% of the size
        /// where it has none (titling caps are not synthesized).
        font_variant_caps, set_font_variant_caps: FontVariantCaps;
        /// `OptimizeSpeed` turns common and contextual ligatures off; the others shape alike.
        text_rendering, set_text_rendering: TextRendering;
        /// How fills, strokes, texts and images combine with the bitmap; `put_image_data` and
        /// `clear_rect` ignore it.
        global_composite_operation, set_global_composite_operation: CompositeOperation;
        image_smoothing_quality, set_image_smoothing_quality: ImageSmoothingQuality;
    }

    pub fn font(&self) -> String {
        self.0.borrow().state.font.clone()
    }

    /// The CSS `font` shorthand; a value that is not a font is ignored. As in Chromium, it sets
    /// `font_variant_caps` and `font_stretch` too, from its `small-caps` and width keywords.
    pub fn set_font(&self, font: &str) {
        let Some(spec) = font_spec(font) else {
            return;
        };
        let mut inner = self.0.borrow_mut();
        let state = &mut inner.state;
        state.font = font.to_string();
        state.font_variant_caps = if spec.small_caps {
            FontVariantCaps::SmallCaps
        } else {
            FontVariantCaps::Normal
        };
        state.font_stretch = spec.stretch;
        state.font_spec = spec;
    }

    /// Space after each character: a CSS length (one dimension token, as Chromium takes it).
    /// Font-relative units follow the font as it is when the text draws; line-height, viewport
    /// and container units are 0, as in Chromium. A value that is not a length is ignored.
    pub fn letter_spacing(&self) -> String {
        self.0.borrow().state.letter_spacing.clone()
    }

    pub fn set_letter_spacing(&self, value: &str) {
        if let Some(length) = Length::parse(value) {
            let mut inner = self.0.borrow_mut();
            let state = &mut inner.state;
            state.letter_spacing = length.serialize();
            state.letter_spacing_length = length;
        }
    }

    /// Space after each space, as `letter_spacing` takes it.
    pub fn word_spacing(&self) -> String {
        self.0.borrow().state.word_spacing.clone()
    }

    pub fn set_word_spacing(&self, value: &str) {
        if let Some(length) = Length::parse(value) {
            let mut inner = self.0.borrow_mut();
            let state = &mut inner.state;
            state.word_spacing = length.serialize();
            state.word_spacing_length = length;
        }
    }

    /// The shadow fills, strokes, texts and images cast: their alpha in `shadow_color`, offset
    /// and blurred in canvas pixels whatever the transform. It shows when the colour is not
    /// transparent and it is blurred or offset. A value that is not a colour is ignored.
    pub fn shadow_color(&self) -> String {
        self.0.borrow().state.shadow_color.clone()
    }

    pub fn set_shadow_color(&self, color: &str) {
        if let Some(rgba) = rgba_of(color, || self.current_color()) {
            let mut inner = self.0.borrow_mut();
            let state = &mut inner.state;
            state.shadow_color = color.to_string();
            state.shadow_rgba = rgba;
        }
    }

    /// CSS filter functions fills, strokes, texts and images draw through, each on its own, in
    /// order: `blur`, `brightness`, `contrast`, `drop-shadow`, `grayscale`, `hue-rotate`, `invert`,
    /// `opacity`, `saturate`, `sepia`, or `none`. Lengths are canvas pixels (absolute units);
    /// `url()` filters nothing. A value that is not a filter is ignored, as in HTML.
    pub fn filter(&self) -> String {
        self.0.borrow().state.filter.clone()
    }

    pub fn set_filter(&self, value: &str) {
        if let Some(parsed) = filters(value, || self.current_color()) {
            let mut inner = self.0.borrow_mut();
            let state = &mut inner.state;
            state.filter = value.to_string();
            state.filters = parsed;
        }
    }

    /// Dashes and gaps along strokes; a list of an odd length repeats once. One that is not
    /// finite or below 0 is ignored.
    pub fn set_line_dash(&self, segments: &[f64]) {
        if segments
            .iter()
            .any(|value| !(*value >= 0.0 && value.is_finite()))
        {
            return;
        }
        let mut dash = segments.to_vec();
        if segments.len() % 2 == 1 {
            dash.extend_from_slice(segments);
        }
        self.0.borrow_mut().state.line_dash = dash;
    }

    pub fn get_line_dash(&self) -> Vec<f64> {
        self.0.borrow().state.line_dash.clone()
    }

    pub fn save(&self) {
        let mut inner = self.0.borrow_mut();
        let state = inner.state.clone();
        inner.stack.push(state);
    }

    pub fn restore(&self) {
        let mut inner = self.0.borrow_mut();
        if let Some(state) = inner.stack.pop() {
            inner.state = state;
        }
    }

    pub fn set_transform(&self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        let matrix = [a, b, c, d, e, f];
        if matrix.iter().all(|value| value.is_finite()) {
            self.0.borrow_mut().state.transform = matrix;
        }
    }

    pub fn reset_transform(&self) {
        self.0.borrow_mut().state.transform = IDENTITY;
    }

    pub fn transform(&self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        if ![a, b, c, d, e, f].iter().all(|value| value.is_finite()) {
            return;
        }
        let mut inner = self.0.borrow_mut();
        let state = &mut inner.state;
        let [ta, tb, tc, td, te, tf] = state.transform;
        state.transform = [
            ta * a + tc * b,
            tb * a + td * b,
            ta * c + tc * d,
            tb * c + td * d,
            ta * e + tc * f + te,
            tb * e + td * f + tf,
        ];
    }

    pub fn translate(&self, x: f64, y: f64) {
        self.transform(1.0, 0.0, 0.0, 1.0, x, y);
    }

    pub fn scale(&self, x: f64, y: f64) {
        self.transform(x, 0.0, 0.0, y, 0.0, 0.0);
    }

    pub fn rotate(&self, angle: f64) {
        let (sin, cos) = (angle.sin(), angle.cos());
        self.transform(cos, sin, -sin, cos, 0.0, 0.0);
    }

    pub fn get_transform(&self) -> Matrix2D {
        let [a, b, c, d, e, f] = self.0.borrow().state.transform;
        Matrix2D { a, b, c, d, e, f }
    }

    fn with<T>(&self, work: impl FnOnce(&mut Builder, &Matrix) -> T) -> T {
        let mut inner = self.0.borrow_mut();
        let inner = &mut *inner;
        work(&mut inner.path, &inner.state.transform)
    }

    path_methods!(with);

    pub fn begin_path(&self) {
        self.0.borrow_mut().path.clear();
    }

    /// A gradient from (x0, y0) to (x1, y1). Numbers that are not finite are an error, as HTML
    /// throws.
    pub fn create_linear_gradient(
        &self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
    ) -> Result<CanvasGradient, Error> {
        if ![x0, y0, x1, y1].iter().all(|value| value.is_finite()) {
            return invalid("createLinearGradient takes finite numbers");
        }
        Ok(CanvasGradient::new(
            host::CanvasGradientKind::Linear,
            &[x0, y0, x1, y1],
        ))
    }

    /// A gradient between two circles. Numbers that are not finite and radii below 0 are an error,
    /// as HTML throws.
    pub fn create_radial_gradient(
        &self,
        x0: f64,
        y0: f64,
        r0: f64,
        x1: f64,
        y1: f64,
        r1: f64,
    ) -> Result<CanvasGradient, Error> {
        if ![x0, y0, r0, x1, y1, r1]
            .iter()
            .all(|value| value.is_finite())
        {
            return invalid("createRadialGradient takes finite numbers");
        }
        if r0 < 0.0 || r1 < 0.0 {
            return invalid("createRadialGradient radii must be non-negative");
        }
        Ok(CanvasGradient::new(
            host::CanvasGradientKind::Radial,
            &[x0, y0, r0, x1, y1, r1],
        ))
    }

    /// A gradient whose stops sweep clockwise around (x, y) from `start_angle` (radians from the
    /// x axis). Numbers that are not finite are an error, as HTML throws.
    pub fn create_conic_gradient(
        &self,
        start_angle: f64,
        x: f64,
        y: f64,
    ) -> Result<CanvasGradient, Error> {
        if ![start_angle, x, y].iter().all(|value| value.is_finite()) {
            return invalid("createConicGradient takes finite numbers");
        }
        Ok(CanvasGradient::new(
            host::CanvasGradientKind::Conic,
            &[start_angle, x, y],
        ))
    }

    /// A paint that tiles `image` as `repetition` says. As in HTML it holds the image as it is
    /// now: a mounted canvas's pixels too, which its window copies after the calls drawn on it so
    /// far (an `<canvas onDraw>` context's pattern, which takes none, paints a mounted canvas as its
    /// bitmap is when the drawing draws). A repetition that is none is an error, as HTML throws.
    pub fn create_pattern<'a>(
        &self,
        image: impl Into<CanvasImage<'a>>,
        repetition: impl Into<Keyword<Repetition>>,
    ) -> Result<CanvasPattern, Error> {
        let repetition = match repetition.into().named() {
            Ok(repetition) => repetition,
            Err(name) => return invalid(format!("createPattern: invalid repetition {name:?}")),
        };
        let detached = matches!(self.0.borrow().target, Target::Detached);
        let source = Source::of(image.into(), !detached)?;
        Ok(CanvasPattern(Rc::new(RefCell::new(style::Pattern {
            source,
            repetition,
            matrix: IDENTITY,
        }))))
    }

    /// Fills the current path (nonzero).
    pub fn fill(&self) {
        self.fill_with(FillRule::NonZero);
    }

    /// Fills the current path under `rule` (`FillRule::EvenOdd` or `"evenodd"`).
    pub fn fill_with(&self, rule: impl Into<Keyword<FillRule>>) {
        let rule = fill_rule(rule);
        let mut inner = self.0.borrow_mut();
        let path = inner.path.path.clone();
        inner.fill_shape(path, rule);
    }

    /// Fills `path` through the transform under `rule`.
    pub fn fill_path(&self, path: &Path2D, rule: impl Into<Keyword<FillRule>>) {
        let rule = fill_rule(rule);
        let mut inner = self.0.borrow_mut();
        let placed = inner.placed(path);
        inner.fill_shape(placed, rule);
    }

    /// Strokes the current path.
    pub fn stroke(&self) {
        let mut inner = self.0.borrow_mut();
        let path = inner.path.path.clone();
        inner.stroke_shape(path);
    }

    /// Strokes `path` through the transform.
    pub fn stroke_path(&self, path: &Path2D) {
        let mut inner = self.0.borrow_mut();
        let placed = inner.placed(path);
        inner.stroke_shape(placed);
    }

    /// Narrows the clip region to where the current path (under `rule`) and the clip so far both
    /// hold. Every drawing after it, `clear_rect` included, paints inside it alone;
    /// `put_image_data` is not clipped. `save` and `restore` keep and give it back.
    pub fn clip(&self) {
        self.clip_with(FillRule::NonZero);
    }

    /// `clip` under `rule` (`FillRule::EvenOdd` or `"evenodd"`).
    pub fn clip_with(&self, rule: impl Into<Keyword<FillRule>>) {
        let rule = fill_rule(rule);
        let mut inner = self.0.borrow_mut();
        let path = inner.path.path.clone();
        inner.clip_to(path, rule);
    }

    /// `clip` to `path` through the transform.
    pub fn clip_path(&self, path: &Path2D, rule: impl Into<Keyword<FillRule>>) {
        let rule = fill_rule(rule);
        let mut inner = self.0.borrow_mut();
        let placed = inner.placed(path);
        inner.clip_to(placed, rule);
    }

    /// Whether the point (canvas space, whatever the transform) is in the area the current path
    /// encloses under `rule`; open subpaths count as closed and a point on the path is in it.
    pub fn is_point_in_path(&self, x: f64, y: f64, rule: impl Into<Keyword<FillRule>>) -> bool {
        let rule = fill_rule(rule);
        let inner = self.0.borrow();
        if inner.user_point(x, y).is_none() {
            return false;
        }
        fill_contains(
            &inner.path.path,
            None,
            f64::from(x as f32),
            f64::from(y as f32),
            rule == FillRule::EvenOdd,
        )
    }

    /// `is_point_in_path` of `path`, in user space, which the point goes to as Chromium tests it.
    pub fn is_point_in_path2d(
        &self,
        path: &Path2D,
        x: f64,
        y: f64,
        rule: impl Into<Keyword<FillRule>>,
    ) -> bool {
        let rule = fill_rule(rule);
        let inner = self.0.borrow();
        let Some((x, y)) = inner.user_point(x, y) else {
            return false;
        };
        fill_contains(&path.path(), None, x, y, rule == FillRule::EvenOdd)
    }

    /// Whether the point (canvas space) is in what `stroke` would paint of the current path with
    /// the line style now: width, caps, joins, miter limit and dashes, in user space.
    pub fn is_point_in_stroke(&self, x: f64, y: f64) -> bool {
        self.0.borrow().stroke_hit(None, x, y)
    }

    /// `is_point_in_stroke` of `path`.
    pub fn is_point_in_stroke_path(&self, path: &Path2D, x: f64, y: f64) -> bool {
        self.0.borrow().stroke_hit(Some(path), x, y)
    }

    pub fn fill_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        if width == 0.0 || height == 0.0 {
            return;
        }
        let mut inner = self.0.borrow_mut();
        if let Some(rect) = inner.rect(x, y, width, height) {
            inner.fill_shape(rect, FillRule::NonZero);
        }
    }

    pub fn stroke_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        let mut inner = self.0.borrow_mut();
        if let Some(rect) = inner.rect(x, y, width, height) {
            inner.stroke_shape(rect);
        }
    }

    /// Clears the bitmap's pixels in the rectangle (in any transform) to transparent black.
    pub fn clear_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        self.0.borrow_mut().clear_rect(x, y, width, height);
    }

    /// Fills `text` at (x, y) in the current font and text state; `max_width` (`40.0`, or `None`)
    /// squeezes it to fit.
    pub fn fill_text(&self, text: &str, x: f64, y: f64, max_width: impl Into<Option<f64>>) {
        self.0
            .borrow_mut()
            .text(text, x, y, max_width.into(), false);
    }

    pub fn stroke_text(&self, text: &str, x: f64, y: f64, max_width: impl Into<Option<f64>>) {
        self.0.borrow_mut().text(text, x, y, max_width.into(), true);
    }

    /// The text's advance and ink box in the current font, text state, `text_align` and
    /// `text_baseline` (native shaping).
    pub fn measure_text(&self, text: &str) -> Result<TextMetrics, Error> {
        let inner = self.0.borrow();
        let s = &inner.state;
        let [width, left, right, ink_ascent, ink_descent, ascent, descent] =
            measure(&s.font_spec, &text_content(text), inner.text_style())
                .map_err(Error::Native)?
                .map(f64::from);
        // `Start` and `End` follow the direction.
        let rtl = s.direction == Direction::Rtl;
        let align_x = match s.text_align {
            TextAlign::Right => -width,
            TextAlign::End if !rtl => -width,
            TextAlign::Start if rtl => -width,
            TextAlign::Center => -width / 2.0,
            _ => 0.0,
        };
        let size = s.font_spec.size;
        let shift = baseline_shift(s.text_baseline, ascent, descent, size);
        let (em_ascent, em_descent) = em_box(ascent, descent, size);
        Ok(TextMetrics {
            width,
            actual_bounding_box_left: -(align_x + left),
            actual_bounding_box_right: align_x + right,
            actual_bounding_box_ascent: ink_ascent + shift,
            actual_bounding_box_descent: ink_descent - shift,
            font_bounding_box_ascent: ascent + shift,
            font_bounding_box_descent: descent - shift,
            em_height_ascent: em_ascent + shift,
            em_height_descent: em_descent - shift,
        })
    }

    /// `drawImage(image, dx, dy)`: the image at its own size.
    pub fn draw_image<'a>(
        &self,
        image: impl Into<CanvasImage<'a>>,
        dx: f64,
        dy: f64,
    ) -> Result<(), Error> {
        self.draw(image.into(), &[dx, dy])
    }

    /// `drawImage(image, dx, dy, dw, dh)`.
    pub fn draw_image_scaled<'a>(
        &self,
        image: impl Into<CanvasImage<'a>>,
        dx: f64,
        dy: f64,
        dw: f64,
        dh: f64,
    ) -> Result<(), Error> {
        self.draw(image.into(), &[dx, dy, dw, dh])
    }

    /// `drawImage(image, sx, sy, sw, sh, dx, dy, dw, dh)`: the image's source rect alone.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_image_rect<'a>(
        &self,
        image: impl Into<CanvasImage<'a>>,
        sx: f64,
        sy: f64,
        sw: f64,
        sh: f64,
        dx: f64,
        dy: f64,
        dw: f64,
        dh: f64,
    ) -> Result<(), Error> {
        self.draw(image.into(), &[sx, sy, sw, sh, dx, dy, dw, dh])
    }

    fn draw(&self, image: CanvasImage<'_>, args: &[f64]) -> Result<(), Error> {
        if !args.iter().all(|value| value.is_finite()) {
            return Ok(());
        }
        // An OffscreenCanvas draws a mounted canvas's pixels as they are now (its window copies
        // them); the others draw it as its bitmap is when they draw.
        let source = Source::of(image, self.is_offscreen())?;
        // A canvas is drawn as its bitmap is now: its calls so far go first, and so do this
        // drawing's up to this one (it may be the source).
        if let Some(canvas) = &source.canvas {
            commit(canvas);
        }
        let mounted = {
            let mut inner = self.0.borrow_mut();
            inner.draw_image(&source, args);
            match &inner.target {
                Target::Mounted(key) => Some(key.clone()),
                _ => None,
            }
        };
        // Drawn before the source draws again.
        if let (Some(_), Some(key)) = (&source.canvas, mounted) {
            commit(&key);
        }
        Ok(())
    }

    /// Transparent black pixels to `put_image_data`.
    pub fn create_image_data(&self, width: u32, height: u32) -> Result<ImageData, Error> {
        ImageData::new(width, height)
    }

    /// Transparent black pixels the size of `data`.
    pub fn create_image_data_like(&self, data: &ImageData) -> ImageData {
        ImageData {
            width: data.width,
            height: data.height,
            data: vec![0; data.data.len()],
        }
    }

    /// Replaces the pixels under `data` at (dx, dy), untransformed and unblended.
    pub fn put_image_data(&self, data: &ImageData, dx: f64, dy: f64) {
        self.put_image_data_dirty(
            data,
            dx,
            dy,
            0.0,
            0.0,
            f64::from(data.width),
            f64::from(data.height),
        );
    }

    /// `put_image_data` of the dirty rect of `data` alone.
    #[allow(clippy::too_many_arguments)]
    pub fn put_image_data_dirty(
        &self,
        data: &ImageData,
        dx: f64,
        dy: f64,
        dirty_x: f64,
        dirty_y: f64,
        dirty_width: f64,
        dirty_height: f64,
    ) {
        self.0
            .borrow_mut()
            .put_image_data(data, [dx, dy, dirty_x, dirty_y, dirty_width, dirty_height]);
    }

    /// An OffscreenCanvas's pixels in the rect (a negative width or height reaches left or up),
    /// straight alpha, transparent black outside the bitmap; its calls so far are drawn first (not
    /// those waiting for images: `OffscreenCanvas::loaded`). A mounted canvas's bitmap is in its
    /// window, which runs on a thread of its own: `read_image_data` reads it.
    pub fn get_image_data(&self, sx: f64, sy: f64, sw: f64, sh: f64) -> Result<ImageData, Error> {
        let (x, y, width, height) = image_rect(sx, sy, sw, sh)?;
        let mut inner = self.0.borrow_mut();
        match inner.target {
            Target::Offscreen(_) => inner.read(x, y, width, height),
            Target::Mounted(_) => Err(Error::Unsupported("get_image_data of a mounted canvas: its pixels are in its window, read_image_data reads them".into())),
            Target::Detached => invalid("get_image_data reads a mounted canvas or an OffscreenCanvas"),
        }
    }

    /// `get_image_data` of a mounted canvas too, once its window answers: its calls so far go
    /// first. It is a `Request` because the window draws the bitmap on a thread of its own, which
    /// the app does not block on.
    pub fn read_image_data(&self, sx: f64, sy: f64, sw: f64, sh: f64) -> Request<ImageData> {
        let (x, y, width, height) = match image_rect(sx, sy, sw, sh) {
            Ok(rect) => rect,
            Err(error) => return Request::done(Err(error)),
        };
        let mounted = match &self.0.borrow().target {
            Target::Mounted(key) => Some(key.clone()),
            Target::Offscreen(_) => None,
            Target::Detached => {
                return Request::done(invalid(
                    "read_image_data reads a mounted canvas or an OffscreenCanvas",
                ));
            }
        };
        match mounted {
            Some(key) => read_mounted(&key, x, y, width, height),
            None => Request::done(self.0.borrow_mut().read(x, y, width, height)),
        }
    }

    /// The calls so far as a drawing (a copy): what an `<canvas onDraw>` element draws.
    pub(crate) fn drawing(&self) -> CanvasDrawing {
        let inner = self.0.borrow();
        inner.drawing_of(inner.ops.clone(), inner.images.clone())
    }

    fn is_offscreen(&self) -> bool {
        matches!(self.0.borrow().target, Target::Offscreen(_))
    }

    /// This context's canvas as an image source (`snapshot`: a mounted one's pixels now).
    fn source(&self, snapshot: bool) -> Result<Source, Error> {
        let key = match &self.0.borrow().target {
            Target::Mounted(key) => Some(key.clone()),
            Target::Offscreen(_) => None,
            Target::Detached => {
                return invalid(
                    "draw_image draws a mounted canvas: its app.canvas(id) or that context",
                );
            }
        };
        match key {
            Some(key) => Source::mounted(key, snapshot),
            None => Ok(Source::bitmap(self.snapshot()?)),
        }
    }

    /// An OffscreenCanvas's pixels now, as `draw_image` and `create_pattern` take them: its calls
    /// so far go first.
    pub(crate) fn snapshot(&self) -> Result<u32, Error> {
        let mut inner = self.0.borrow_mut();
        if inner.width == 0 || inner.height == 0 {
            return invalid("The image is an empty canvas");
        }
        inner.flush()?;
        let Target::Offscreen(own) = &mut inner.target else {
            return invalid("the context draws no OffscreenCanvas");
        };
        if let Some(snapshot) = own.snapshot {
            return Ok(snapshot);
        }
        let snapshot = host::canvas_bitmap_snapshot(own.handle).map_err(Error::Native)?;
        own.snapshot = Some(snapshot);
        Ok(snapshot)
    }

    /// An OffscreenCanvas's calls so far drawn, once the drawings waiting for what they name
    /// (mounted canvases' pixels, remote images) are drawn.
    pub(crate) fn loaded(&self) -> Request<()> {
        let mut inner = self.0.borrow_mut();
        if let Err(error) = inner.flush() {
            return Request::done(Err(error));
        }
        if inner.waiting.is_empty() {
            return Request::done(Ok(()));
        }
        let (request, resolver) = Request::new();
        inner.loaded.push(resolver);
        request
    }

    /// `transfer_to_image_bitmap`: the pixels, its calls so far drawn first; the bitmap starts
    /// over transparent, the state stays.
    pub(crate) fn transfer(&self) -> Result<ImageBitmap, Error> {
        let mut inner = self.0.borrow_mut();
        inner.flush()?;
        let (width, height) = (inner.width, inner.height);
        let Target::Offscreen(own) = &mut inner.target else {
            return invalid("the context draws no OffscreenCanvas");
        };
        own.release_snapshot();
        let handle = host::canvas_bitmap_transfer(own.handle).map_err(Error::Native)?;
        Ok(ImageBitmap::new(handle, width, height))
    }

    /// A new size: the bitmap starts empty, the state starts over.
    pub(crate) fn resize(&self, width: u32, height: u32) -> Result<(), Error> {
        self.0.borrow_mut().resize(width, height)
    }

    /// An OffscreenCanvas resized: its bitmap starts over transparent.
    pub(crate) fn clear_bitmap(&self) {
        let mut inner = self.0.borrow_mut();
        inner.restart(true);
        inner.mark_changed();
    }
}

impl Inner {
    fn mark_changed(&mut self) {
        if self.changed {
            return;
        }
        self.changed = true;
        match &self.target {
            Target::Detached => {}
            Target::Mounted(key) => changed(key.clone()),
            Target::Offscreen(_) => dirty(self.this.clone()),
        }
    }

    fn push(&mut self, op: CanvasOp) {
        self.mark_changed();
        self.ops.push(op);
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), Error> {
        if width > MAX_SIDE || height > MAX_SIDE {
            return invalid(format!("Invalid canvas size {width}×{height}"));
        }
        self.width = width;
        self.height = height;
        self.state = State::default();
        self.stack.clear();
        self.path.clear();
        // An opaque canvas's bitmap starts over opaque black.
        self.restart(!self.attributes.alpha);
        if !self.attributes.alpha && !matches!(self.target, Target::Detached) {
            self.mark_changed();
        }
        Ok(())
    }

    /// The drawing holds no call: its header (`clears`: it starts by clearing the bitmap), the
    /// identity transform, no images.
    fn restart(&mut self, clears: bool) {
        self.ops.clear();
        self.clears = clears;
        self.list_transform = IDENTITY;
        self.list_clip.clear();
        self.list_text_style = CanvasTextStyle::default();
        self.list_composite = CompositeOperation::SourceOver;
        self.list_shadow = (0, 0.0, 0.0, 0.0);
        self.list_filter = None;
        self.images.clear();
        self.image_index.clear();
        self.holds.clear();
        self.loads.clear();
    }

    fn drawing_of(&self, ops: Vec<CanvasOp>, images: Vec<CanvasImageSource>) -> CanvasDrawing {
        CanvasDrawing {
            width: self.width,
            height: self.height,
            clears: self.clears,
            opaque: !self.attributes.alpha,
            ops,
            images,
        }
    }

    /// A mounted canvas at a frame: the calls since the last take, or `None` when there are none,
    /// or when they clear the bitmap and draw what the last drawing taken did (a static canvas
    /// redrawn each frame sends nothing).
    fn take_change(&mut self) -> Option<CanvasDrawing> {
        if !self.changed {
            return None;
        }
        self.changed = false;
        let ops = std::mem::take(&mut self.ops);
        let images = std::mem::take(&mut self.images);
        // A canvas drawn from may have changed since.
        let live = images
            .iter()
            .any(|image| matches!(image, CanvasImageSource::Canvas { .. }));
        let same = self.clears
            && !live
            && self
                .committed
                .as_ref()
                .is_some_and(|(last_ops, last_images)| *last_ops == ops && *last_images == images);
        let sent = (!same).then(|| {
            // Only a drawing that clears the bitmap draws the same pixels again from the same calls.
            self.committed = (self.clears && !live).then(|| (ops.clone(), images.clone()));
            self.drawing_of(ops, images)
        });
        self.restart(false);
        sent
    }

    /// An OffscreenCanvas's calls so far, rasterized onto its bitmap: whether there were any. A
    /// drawing naming what has not come in yet (`load`) waits, and the drawings after it: they
    /// are drawn in order once it is in (or failed); reads meanwhile see the bitmap without them.
    fn flush(&mut self) -> Result<bool, Error> {
        if !matches!(self.target, Target::Offscreen(_)) || !self.changed {
            return Ok(false);
        }
        self.changed = false;
        let (ops, images) = (
            std::mem::take(&mut self.ops),
            std::mem::take(&mut self.images),
        );
        let drawing = self.drawing_of(ops, images);
        let (loads, holds) = (
            std::mem::take(&mut self.loads),
            std::mem::take(&mut self.holds),
        );
        self.restart(false);
        // A drawing that clears the bitmap (a new size does) leaves nothing of what those waiting
        // before it would draw.
        if drawing.clears {
            self.waiting.clear();
        }
        if !self.waiting.is_empty() || loads.iter().any(|(_, load)| !load.done()) {
            self.waiting.push_back(Waiting {
                drawing,
                loads,
                holds,
            });
            wait(self.this.clone());
            return Ok(true);
        }
        let drawn = self.draw_list(drawing, &loads);
        drop(holds);
        for resolver in std::mem::take(&mut self.loaded) {
            resolver.resolve(Ok(()));
        }
        drawn.map(|()| true)
    }

    /// Draws `drawing` on an OffscreenCanvas's bitmap, with the images `loads` brought in.
    fn draw_list(
        &mut self,
        mut drawing: CanvasDrawing,
        loads: &[(u32, Rc<load::Load>)],
    ) -> Result<(), Error> {
        let Target::Offscreen(Own { handle, .. }) = self.target else {
            return Ok(());
        };
        for (index, load) in loads {
            if let Some(image) = load.image() {
                drawing.images[*index as usize] = image;
            }
        }
        let drawn = host::canvas_bitmap_draw(handle, drawing);
        if let Target::Offscreen(own) = &mut self.target {
            own.release_snapshot();
        }
        let warnings = drawn.map_err(Error::Native)?;
        if !warnings.is_empty() {
            eprintln!("tarve: OffscreenCanvas: {warnings}");
        }
        Ok(())
    }

    /// Draws the waiting drawings whose images came in, in order: whether some still wait.
    fn draw_waiting(&mut self) -> bool {
        while self
            .waiting
            .front()
            .is_some_and(|list| list.loads.iter().all(|(_, load)| load.done()))
        {
            let Some(Waiting {
                drawing,
                loads,
                holds,
            }) = self.waiting.pop_front()
            else {
                break;
            };
            if let Err(error) = self.draw_list(drawing, &loads) {
                super::report(format!("OffscreenCanvas: {error}"));
            }
            drop(holds);
        }
        if !self.waiting.is_empty() {
            return true;
        }
        for resolver in std::mem::take(&mut self.loaded) {
            resolver.resolve(Ok(()));
        }
        false
    }

    /// An OffscreenCanvas's pixels in the rect, its calls so far drawn first.
    fn read(&mut self, x: i64, y: i64, width: u32, height: u32) -> Result<ImageData, Error> {
        self.flush()?;
        let Target::Offscreen(own) = &self.target else {
            return invalid("the context draws no OffscreenCanvas");
        };
        let rgba =
            host::canvas_bitmap_read(own.handle, x, y, width, height).map_err(Error::Native)?;
        ImageData::with_data(width, height, rgba)
    }

    /// `path` in canvas space, as the transform places it.
    fn placed(&self, path: &Path2D) -> BezPath {
        let mut placed = BezPath::new();
        append_placed(&path.path(), &self.state.transform, &mut placed);
        placed
    }

    /// The canvas point (as f32, as Chromium takes it) in user space; `None` when it is not
    /// finite or the transform flattens the plane.
    fn user_point(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let inverse = invert(&self.state.transform)?;
        Some(place(&inverse, f64::from(x as f32), f64::from(y as f32)))
    }

    fn stroke_hit(&self, path: Option<&Path2D>, x: f64, y: f64) -> bool {
        let Some((x, y)) = self.user_point(x, y) else {
            return false;
        };
        let s = &self.state;
        let [a, b, c, d, ..] = s.transform;
        let pen = Pen {
            width: s.line_width,
            cap: s.line_cap,
            join: s.line_join,
            miter_limit: s.miter_limit,
            dash: &s.line_dash,
            dash_offset: s.line_dash_offset,
        };
        let tolerance = HIT_TOLERANCE / a.hypot(b).max(c.hypot(d));
        // The pen is in user space: the current path goes back there.
        match path {
            Some(path) => stroke_contains(&path.path(), None, x, y, &pen, tolerance),
            None => stroke_contains(
                &self.path.path,
                invert(&s.transform).as_ref(),
                x,
                y,
                &pen,
                tolerance,
            ),
        }
    }

    fn sync_transform(&mut self) {
        let now = self.state.transform;
        if now == self.list_transform {
            return;
        }
        self.list_transform = now;
        self.push(CanvasOp::Transform(now.map(|value| value as f32)));
    }

    fn sync_composite(&mut self) {
        let mode = self.state.global_composite_operation;
        if mode == self.list_composite {
            return;
        }
        self.list_composite = mode;
        self.push(CanvasOp::Composite(mode));
    }

    fn sync_effects(&mut self) {
        let s = &self.state;
        let shows = s.shadow_rgba >> 24 != 0
            && (s.shadow_blur > 0.0 || s.shadow_offset_x != 0.0 || s.shadow_offset_y != 0.0);
        let shadow = if shows {
            (
                s.shadow_rgba,
                s.shadow_blur,
                s.shadow_offset_x,
                s.shadow_offset_y,
            )
        } else {
            (0, 0.0, 0.0, 0.0)
        };
        let filter = s.filters.clone();
        if shadow != self.list_shadow {
            self.list_shadow = shadow;
            let (rgba, blur, x, y) = shadow;
            self.push(CanvasOp::Shadow {
                rgba,
                blur: blur as f32,
                x: x as f32,
                y: y as f32,
            });
        }
        let same = match (&filter, &self.list_filter) {
            (Some(now), Some(held)) => Arc::ptr_eq(now, held),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.push(CanvasOp::Filter(
                filter.as_deref().map_or_else(Vec::new, <[_]>::to_vec),
            ));
            self.list_filter = filter;
        }
    }

    /// `CLIP` and `UNCLIP` ops when the clip differs from the one the drawing holds: the clips
    /// they share stay.
    fn sync_clip(&mut self) {
        let now = self.state.clip.clone();
        let kept = now
            .iter()
            .zip(&self.list_clip)
            .take_while(|(now, held)| Rc::ptr_eq(now, held))
            .count();
        if kept == now.len() && kept == self.list_clip.len() {
            return;
        }
        if self.list_clip.len() > kept {
            self.push(CanvasOp::Unclip((self.list_clip.len() - kept) as u32));
        }
        for clip in &now[kept..] {
            self.push(CanvasOp::Clip {
                rule: clip.rule,
                path: clip.path.clone(),
            });
        }
        self.list_clip = now;
    }

    /// How `source` samples now (native/src/canvas/sampling.rs).
    fn sampling(&self, source: &Source) -> u8 {
        let s = &self.state;
        let quality = if s.image_smoothing_enabled {
            s.image_smoothing_quality.code()
        } else {
            3
        };
        quality | if source.decoded { 4 } else { 0 }
    }

    /// The index of `source` in the drawing's images: each source is named once per drawing. A
    /// mounted canvas's pixels are held until the drawing is sent or drawn; an OffscreenCanvas's
    /// drawing waits for them, and loads the remote images it names (canvas.ts `loadRemote`).
    fn image_index_of(&mut self, source: &Source) -> u32 {
        if let Some(index) = self.image_index.get(&source.key) {
            return *index;
        }
        let index = self.images.len() as u32;
        let offscreen = matches!(self.target, Target::Offscreen(_));
        let mut image = source.image.clone();
        if let Some(snapshot) = &source.snapshot {
            if matches!(self.target, Target::Detached) {
                image = CanvasImageSource::Canvas {
                    canvas: snapshot.id.clone(),
                };
            } else {
                self.holds.push(snapshot.clone());
                if offscreen && !snapshot.load.done() {
                    self.loads.push((index, snapshot.load.clone()));
                }
            }
        }
        if offscreen
            && let SourceKey::Path(url) = &source.key
            && load::is_remote(url)
        {
            match load::remote(url) {
                load::Remote::Held(held) => image = held,
                load::Remote::Failed => {}
                load::Remote::Loading(load) => self.loads.push((index, load)),
            }
        }
        self.images.push(image);
        self.image_index.insert(source.key.clone(), index);
        index
    }

    fn paint(&mut self, paint: &Paint) -> CanvasPaint {
        let alpha = self.state.global_alpha;
        match paint {
            Paint::Solid(rgba) => CanvasPaint::Solid(with_alpha(*rgba, alpha)),
            Paint::Gradient(gradient) => CanvasPaint::Gradient {
                kind: gradient.kind(),
                coords: gradient.coords(),
                alpha: alpha as f32,
                stops: gradient.held_stops(),
            },
            Paint::Pattern(pattern) => {
                let pattern = pattern.0.borrow();
                let image = self.image_index_of(&pattern.source);
                CanvasPaint::Pattern {
                    image,
                    repeat_x: matches!(
                        pattern.repetition,
                        Repetition::Repeat | Repetition::RepeatX
                    ),
                    repeat_y: matches!(
                        pattern.repetition,
                        Repetition::Repeat | Repetition::RepeatY
                    ),
                    sampling: self.sampling(&pattern.source),
                    matrix: pattern.matrix.map(|value| value as f32),
                    alpha: alpha as f32,
                }
            }
        }
    }

    fn fill_shape(&mut self, path: BezPath, rule: FillRule) {
        if path.elements().is_empty() {
            return;
        }
        let paint = self.state.fill_paint.clone();
        // An opaque fill over the whole canvas hides every pixel under it (and its shadow): the
        // drawing starts over from a cleared bitmap, as for a full clear_rect. A filter may show
        // them.
        if self.state.global_composite_operation == CompositeOperation::SourceOver
            && self.state.clip.is_empty()
            && self.state.filters.is_none()
            && !self.ops.is_empty()
            && let Paint::Solid(rgba) = paint
            && with_alpha(rgba, self.state.global_alpha) >> 24 == 255
            && let Some(quad) = convex_quad(&path)
            && self.holds_canvas(&quad)
        {
            self.restart(true);
        }
        if !matches!(paint, Paint::Solid(_)) {
            self.sync_transform();
        }
        self.sync_composite();
        self.sync_clip();
        self.sync_effects();
        let paint = self.paint(&paint);
        self.push(CanvasOp::Fill { rule, paint, path });
    }

    fn stroke_shape(&mut self, path: BezPath) {
        if path.elements().is_empty() {
            return;
        }
        self.sync_transform();
        self.sync_composite();
        self.sync_clip();
        self.sync_effects();
        let stroke = self.state.stroke_paint.clone();
        let paint = self.paint(&stroke);
        let s = &self.state;
        let op = CanvasOp::Stroke {
            paint,
            cap: s.line_cap,
            join: s.line_join,
            width: s.line_width as f32,
            miter_limit: s.miter_limit as f32,
            dash_offset: s.line_dash_offset as f32,
            dashes: s.line_dash.iter().map(|dash| *dash as f32).collect(),
            path,
        };
        self.push(op);
    }

    fn clip_to(&mut self, path: BezPath, rule: FillRule) {
        if invert(&self.state.transform).is_none() {
            return;
        }
        self.state.clip.push(Rc::new(Clip { path, rule }));
    }

    /// A closed rectangle in canvas space, apart from the current path.
    fn rect(&self, x: f64, y: f64, width: f64, height: f64) -> Option<BezPath> {
        if ![x, y, width, height].iter().all(|value| value.is_finite()) {
            return None;
        }
        let m = &self.state.transform;
        let corner = |x: f64, y: f64| stored(place(m, x, y));
        let (x1, y1) = (x + width, y + height);
        Some(BezPath::from_vec(vec![
            PathEl::MoveTo(corner(x, y)),
            PathEl::LineTo(corner(x1, y)),
            PathEl::LineTo(corner(x1, y1)),
            PathEl::LineTo(corner(x, y1)),
            PathEl::ClosePath,
        ]))
    }

    fn clear_rect(&mut self, x: f64, y: f64, width: f64, height: f64) {
        if ![x, y, width, height].iter().all(|value| value.is_finite())
            || width == 0.0
            || height == 0.0
        {
            return;
        }
        let [a, b, c, d, e, f] = self.state.transform;
        let mut quad = [x, y, x + width, y, x + width, y + height, x, y + height];
        for corner in quad.as_chunks_mut::<2>().0 {
            let [px, py] = *corner;
            *corner = [a * px + c * py + e, b * px + d * py + f];
        }
        // A transform that flattens the plane (or is not finite) clears nothing.
        let area = ((quad[2] - quad[0]) * (quad[7] - quad[1])
            - (quad[3] - quad[1]) * (quad[6] - quad[0]))
            .abs();
        if area.partial_cmp(&1e-12) != Some(std::cmp::Ordering::Greater) {
            return;
        }
        // All of it: what the drawing held is cleared too, so it starts over from a cleared bitmap.
        if self.state.clip.is_empty() && self.holds_canvas(&quad) {
            self.restart(true);
            self.mark_changed();
            return;
        }
        self.sync_clip();
        self.push(CanvasOp::Clear(quad.map(|value| value as f32)));
    }

    /// Whether the convex quad (canvas-space corners) holds the canvas: it holds its corners
    /// (just inside).
    fn holds_canvas(&self, quad: &[f64; 8]) -> bool {
        let eps = 1e-6;
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        [
            (eps, eps),
            (width - eps, eps),
            (width - eps, height - eps),
            (eps, height - eps),
        ]
        .iter()
        .all(|&(x, y)| quad_holds(quad, x, y))
    }

    fn text(&mut self, text: &str, x: f64, y: f64, max_width: Option<f64>, stroke: bool) {
        if !x.is_finite()
            || !y.is_finite()
            || max_width.is_some_and(|width| !(width > 0.0 && width.is_finite()))
        {
            return;
        }
        let style = if stroke {
            self.state.stroke_paint.clone()
        } else {
            self.state.fill_paint.clone()
        };
        // A gradient or a pattern paints the glyphs (`TextPaint`); the colour is the solid one's.
        let colour = match &style {
            Paint::Solid(rgba) => *rgba,
            Paint::Gradient(gradient) => gradient.first().unwrap_or(0),
            Paint::Pattern(_) => 0xff00_0000,
        };
        let content = text_content(text);
        if content.is_empty() {
            return;
        }
        self.sync_transform();
        self.sync_composite();
        self.sync_clip();
        self.sync_effects();
        if !matches!(style, Paint::Solid(_)) {
            let paint = self.paint(&style);
            self.push(CanvasOp::TextPaint(paint));
        }
        self.sync_text_style();
        let s = &self.state;
        let font = &s.font_spec;
        let op = CanvasOp::Text(Box::new(CanvasText {
            align: s.text_align,
            baseline: s.text_baseline,
            stroke,
            italic: font.italic,
            max_width: max_width.map(|width| width as f32),
            rgba: with_alpha(colour, s.global_alpha),
            x: x as f32,
            y: y as f32,
            size: font.size as f32,
            weight: font.weight as f32,
            line_width: s.line_width as f32,
            family: font.family.clone(),
            text: content,
        }));
        self.push(op);
    }

    /// The text state as a `TextStyle` op sets it, spacing resolved in the current font.
    fn text_style(&self) -> CanvasTextStyle {
        let s = &self.state;
        let font = &s.font_spec;
        let metrics =
            |text: &str| measure(font, text, CanvasTextStyle::default()).unwrap_or_default();
        CanvasTextStyle {
            rtl: s.direction == Direction::Rtl,
            kerning: s.font_kerning != FontKerning::None,
            speed: s.text_rendering == TextRendering::OptimizeSpeed,
            caps: s.font_variant_caps.caps(),
            letter_spacing: length_px(&s.letter_spacing_length, font, metrics),
            word_spacing: length_px(&s.word_spacing_length, font, metrics),
            stretch: s.font_stretch.share(),
        }
    }

    fn sync_text_style(&mut self) {
        let style = self.text_style();
        if style == self.list_text_style {
            return;
        }
        self.list_text_style = style;
        self.push(CanvasOp::TextStyle(style));
    }

    fn draw_image(&mut self, source: &Source, args: &[f64]) {
        let index = self.image_index_of(source);
        self.sync_transform();
        self.sync_composite();
        self.sync_clip();
        self.sync_effects();
        let (dest, size, rect) = match *args {
            [sx, sy, sw, sh, dx, dy, dw, dh] => ([dx, dy], Some([dw, dh]), Some([sx, sy, sw, sh])),
            [dx, dy, dw, dh] => ([dx, dy], Some([dw, dh]), None),
            [dx, dy, ..] => ([dx, dy], None, None),
            _ => return,
        };
        let op = CanvasOp::Image(CanvasDrawImage {
            image: index,
            sampling: self.sampling(source),
            alpha: self.state.global_alpha as f32,
            x: dest[0] as f32,
            y: dest[1] as f32,
            size: size.map(|size| size.map(|value| value as f32)),
            source: rect.map(|rect| rect.map(|value| value as f32)),
        });
        self.push(op);
    }

    fn put_image_data(
        &mut self,
        data: &ImageData,
        [dx, dy, dirty_x, dirty_y, dirty_width, dirty_height]: [f64; 6],
    ) {
        if ![dx, dy, dirty_x, dirty_y, dirty_width, dirty_height]
            .iter()
            .all(|value| value.is_finite())
        {
            return;
        }
        let (dx, dy) = (dx.trunc(), dy.trunc());
        let (mut x0, mut y0) = (dirty_x.trunc(), dirty_y.trunc());
        let (mut x1, mut y1) = (x0 + dirty_width.trunc(), y0 + dirty_height.trunc());
        if x1 < x0 {
            (x0, x1) = (x1, x0);
        }
        if y1 < y0 {
            (y0, y1) = (y1, y0);
        }
        let x0 = x0.max(0.0).max(-dx);
        let y0 = y0.max(0.0).max(-dy);
        let x1 = x1
            .min(f64::from(data.width))
            .min(f64::from(self.width) - dx);
        let y1 = y1
            .min(f64::from(data.height))
            .min(f64::from(self.height) - dy);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // Within the data and the bitmap: whole numbers that fit.
        let (width, height) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let (left, top) = ((dx + x0) as i32, (dy + y0) as i32);
        let (x0, y0) = (x0 as usize, y0 as usize);
        let row_bytes = width as usize * 4;
        let mut rgba = Vec::with_capacity(row_bytes * height as usize);
        for row in 0..height as usize {
            let from = ((y0 + row) * data.width as usize + x0) * 4;
            rgba.extend_from_slice(&data.data[from..from + row_bytes]);
        }
        self.push(CanvasOp::Pixels {
            x: left,
            y: top,
            width,
            height,
            rgba,
        });
    }
}

/// `get_image_data`'s rect: x, y, width and height, a negative width or height reaching left or
/// up.
fn image_rect(sx: f64, sy: f64, sw: f64, sh: f64) -> Result<(i64, i64, u32, u32), Error> {
    if ![sx, sy, sw, sh].iter().all(|value| value.is_finite()) {
        return invalid("get_image_data takes finite numbers");
    }
    let (mut x, mut y, mut width, mut height) = (sx.trunc(), sy.trunc(), sw.trunc(), sh.trunc());
    if width == 0.0 || height == 0.0 {
        return invalid("get_image_data: the width and height must not be zero");
    }
    if width < 0.0 {
        x += width;
        width = -width;
    }
    if height < 0.0 {
        y += height;
        height = -height;
    }
    if width > f64::from(MAX_SIDE) || height > f64::from(MAX_SIDE) {
        return invalid(format!("get_image_data: {width}×{height} is too large"));
    }
    Ok((x as i64, y as i64, width as u32, height as u32))
}

/// The mounted canvas `key`'s pixels in the rect, once its window answers: its calls so far go
/// first.
fn read_mounted(key: &CanvasKey, x: i64, y: i64, width: u32, height: u32) -> Request<ImageData> {
    commit(key);
    let id = key.1.clone();
    with_state(|state| {
        state.request(
            &key.0,
            move |request_id| Command::CanvasRead {
                request_id,
                id,
                x,
                y,
                width,
                height,
            },
            move |event| match event {
                Event::CanvasPixels(answer) => match (answer.rgba, answer.error) {
                    (_, Some(error)) => Err(Error::Native(error)),
                    (Some(rgba), None) => ImageData::with_data(width, height, rgba.to_vec()),
                    (None, None) => Err(Error::Native("no pixels".into())),
                },
                _ => unexpected("canvas read"),
            },
        )
    })
    .unwrap_or_else(|| Request::done(Err(Error::Closed)))
}

/// A text as a canvas draws it: tabs and line breaks are spaces.
fn text_content(text: &str) -> String {
    text.replace(['\t', '\n', '\x0c', '\r'], " ")
}

#[derive(Hash, PartialEq, Eq)]
struct MeasureKey {
    size: u64,
    weight: u64,
    italic: bool,
    style: (bool, bool, bool, u8, u32, u32, u32),
    family: String,
    text: String,
}

thread_local! {
    static MEASURED: RefCell<FxHashMap<MeasureKey, [f32; 7]>> = RefCell::new(FxHashMap::default());
}

/// Native metrics: advance, ink left and right, ink ascent and descent, font ascent and descent.
fn measure(font: &FontSpec, text: &str, style: CanvasTextStyle) -> Result<[f32; 7], String> {
    let key = MeasureKey {
        size: font.size.to_bits(),
        weight: font.weight.to_bits(),
        italic: font.italic,
        style: (
            style.rtl,
            style.kerning,
            style.speed,
            style.caps as u8,
            style.letter_spacing.to_bits(),
            style.word_spacing.to_bits(),
            style.stretch.to_bits(),
        ),
        family: font.family.clone(),
        text: text.to_string(),
    };
    if let Some(known) = MEASURED.with_borrow(|measured| measured.get(&key).copied()) {
        return Ok(known);
    }
    let metrics = host::canvas_measure(
        &font.family,
        font.size as f32,
        font.weight as f32,
        font.italic,
        style,
        text,
    )?;
    let metrics = [
        metrics.width,
        metrics.ink_left,
        metrics.ink_right,
        metrics.ink_ascent,
        metrics.ink_descent,
        metrics.font_ascent,
        metrics.font_descent,
    ];
    MEASURED.with_borrow_mut(|measured| {
        if measured.len() >= 4096 {
            measured.clear();
        }
        measured.insert(key, metrics);
    });
    Ok(metrics)
}

/// The font's ascent and descent scaled to sum to its size: the em box `Top`, `Middle` and
/// `Bottom` sit on.
fn em_box(ascent: f64, descent: f64, size: f64) -> (f64, f64) {
    let extent = ascent + descent;
    if extent > 0.0 {
        (size * ascent / extent, size * descent / extent)
    } else {
        (size, 0.0)
    }
}

/// How far below the alphabetic baseline the `text_baseline` line is.
fn baseline_shift(baseline: TextBaseline, ascent: f64, descent: f64, size: f64) -> f64 {
    let (em_ascent, em_descent) = em_box(ascent, descent, size);
    match baseline {
        TextBaseline::Top => -em_ascent,
        TextBaseline::Hanging => -ascent * 0.8,
        TextBaseline::Middle => -(em_ascent - em_descent) / 2.0,
        TextBaseline::Ideographic => descent,
        TextBaseline::Bottom => em_descent,
        TextBaseline::Alphabetic => 0.0,
    }
}

/// `-1`, `0` or `1` as `Math.sign` gives them (`NaN` for `NaN`).
fn js_sign(value: f64) -> f64 {
    if value > 0.0 {
        1.0
    } else if value < 0.0 {
        -1.0
    } else {
        value
    }
}

/// Whether the convex quad (corners as x, y pairs) holds the point.
fn quad_holds(quad: &[f64; 8], px: f64, py: f64) -> bool {
    let mut sign = 0.0;
    for i in (0..8).step_by(2) {
        let (ax, ay, bx, by) = (quad[i], quad[i + 1], quad[(i + 2) % 8], quad[(i + 3) % 8]);
        let length = (bx - ax).hypot(by - ay);
        if length == 0.0 {
            continue;
        }
        let side = ((bx - ax) * (py - ay) - (by - ay) * (px - ax)) / length;
        if side.abs() <= 0.0 {
            continue;
        }
        if sign == 0.0 {
            sign = js_sign(side);
        } else if js_sign(side) != sign {
            return false;
        }
    }
    true
}

/// The corners of a path that is one convex quad (a move, three lines, a close).
fn convex_quad(path: &BezPath) -> Option<[f64; 8]> {
    let [
        PathEl::MoveTo(a),
        PathEl::LineTo(b),
        PathEl::LineTo(c),
        PathEl::LineTo(d),
        PathEl::ClosePath,
    ] = path.elements()
    else {
        return None;
    };
    let quad = [a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y];
    let mut sign = 0.0;
    for i in (0..8).step_by(2) {
        let (ax, ay) = (quad[(i + 2) % 8] - quad[i], quad[(i + 3) % 8] - quad[i + 1]);
        let (bx, by) = (
            quad[(i + 4) % 8] - quad[(i + 2) % 8],
            quad[(i + 5) % 8] - quad[(i + 3) % 8],
        );
        let turn = js_sign(ax * by - ay * bx);
        if turn == 0.0 || (sign != 0.0 && turn != sign) {
            return None;
        }
        sign = turn;
    }
    Some(quad)
}

/// What the app's mounted canvases and OffscreenCanvases wait for, on the app thread.
#[derive(Default)]
struct Canvases {
    mounted: FxHashMap<CanvasKey, Mounted>,
    /// Mounted canvases that drew since they were last sent.
    changed: Vec<CanvasKey>,
    /// The windows a frame was asked of by drawing outside one: what was drawn goes after its
    /// callbacks.
    frame: Vec<Option<Arc<str>>>,
    /// Frame callbacks run: what they draw goes once they ran.
    in_frame: bool,
    /// OffscreenCanvases that drew since they were last rasterized.
    dirty: Vec<Weak<RefCell<Inner>>>,
    /// OffscreenCanvases with drawings waiting for what they name (`load`).
    waiting: Vec<Weak<RefCell<Inner>>>,
}

/// A `<canvas>` on screen: its bitmap's size and the context `get_context` gave.
struct Mounted {
    width: u32,
    height: u32,
    context: Option<CanvasRenderingContext2D>,
}

thread_local! {
    static CANVASES: RefCell<Canvases> = RefCell::new(Canvases::default());
}

/// A mounted canvas drew: it is sent once the frame's callbacks ran (after its window's next
/// frame's when drawn outside one).
fn changed(key: CanvasKey) {
    let window = key.0.clone();
    let ask = CANVASES.with_borrow_mut(|canvases| {
        // An unmounted canvas sends nothing (`commit`): no frame waits for it.
        if !canvases.mounted.contains_key(&key) {
            return false;
        }
        if !canvases.changed.contains(&key) {
            canvases.changed.push(key);
        }
        let ask = !canvases.in_frame && !canvases.frame.contains(&window);
        if ask {
            canvases.frame.push(window.clone());
        }
        ask
    });
    // Owned by nothing: the frame outlives the component that drew.
    if ask {
        let asked = window.clone();
        crate::reactive::unowned(|| {
            crate::timers::request_frame_in(window, move |_| {
                CANVASES
                    .with_borrow_mut(|canvases| canvases.frame.retain(|window| *window != asked))
            })
        });
    }
}

/// `window` closed: its canvases are gone, and the frame they asked of it with them.
pub(crate) fn window_closed(window: &Arc<str>) {
    let gone = CANVASES.with_borrow_mut(|canvases| {
        canvases
            .frame
            .retain(|asked| asked.as_ref() != Some(window));
        canvases
            .changed
            .retain(|(at, _)| at.as_ref() != Some(window));
        let keys: Vec<CanvasKey> = canvases
            .mounted
            .keys()
            .filter(|(at, _)| at.as_ref() == Some(window))
            .cloned()
            .collect();
        keys.iter()
            .filter_map(|key| canvases.mounted.remove(key))
            .collect::<Vec<_>>()
    });
    drop(gone);
}

/// An OffscreenCanvas drew: it is rasterized by the end of the app's turn. Without an app its
/// calls are rasterized as its pixels are read.
fn dirty(context: Weak<RefCell<Inner>>) {
    if super::on_app_thread() {
        CANVASES.with_borrow_mut(|canvases| canvases.dirty.push(context));
    }
}

/// An OffscreenCanvas's drawings wait: they are drawn as what they name comes in (`drain`).
fn wait(context: Weak<RefCell<Inner>>) {
    CANVASES.with_borrow_mut(|canvases| {
        if !canvases
            .waiting
            .iter()
            .any(|waiting| waiting.ptr_eq(&context))
        {
            canvases.waiting.push(context);
        }
    });
}

/// Something waited for came in: the OffscreenCanvases draw the waiting drawings it lets go.
fn drain() {
    let waiting = CANVASES.with_borrow_mut(|canvases| std::mem::take(&mut canvases.waiting));
    for weak in waiting {
        let Some(context) = weak.upgrade() else {
            continue;
        };
        // Busy naming the image (without an app a remote image loads then): its flush draws it.
        let still = context
            .try_borrow_mut()
            .map_or(true, |mut inner| inner.draw_waiting());
        if still {
            wait(weak);
        }
    }
}

/// Sends the mounted canvas `key`'s calls so far, if any, and then lets go of the pixels they
/// held, after them.
fn commit(key: &CanvasKey) {
    let context = CANVASES.with_borrow_mut(|canvases| {
        canvases.changed.retain(|changed| changed != key);
        canvases
            .mounted
            .get(key)
            .and_then(|mounted| mounted.context.clone())
    });
    let Some(context) = context else {
        return;
    };
    let (drawing, holds) = {
        let mut inner = context.0.borrow_mut();
        let holds = std::mem::take(&mut inner.holds);
        (inner.take_change(), holds)
    };
    if let Some(drawing) = drawing {
        crate::app::queue(wrap(
            &key.0,
            Command::CanvasDraw {
                id: key.1.clone(),
                drawing: Box::new(drawing),
            },
        ));
    }
    drop(holds);
}

/// The frame callbacks start running.
pub(crate) fn frame_start() {
    CANVASES.with_borrow_mut(|canvases| canvases.in_frame = true);
}

/// The frame callbacks ran: each mounted canvas that drew sends its calls, one command per canvas
/// per frame.
pub(crate) fn frame_end() {
    let changed = CANVASES.with_borrow_mut(|canvases| {
        canvases.in_frame = false;
        std::mem::take(&mut canvases.changed)
    });
    for key in &changed {
        commit(key);
    }
}

/// The turn ends: the OffscreenCanvases that drew rasterize their calls.
pub(crate) fn turn_end() {
    let dirty = CANVASES.with_borrow_mut(|canvases| std::mem::take(&mut canvases.dirty));
    for context in dirty.iter().filter_map(Weak::upgrade) {
        let flushed = context.borrow_mut().flush();
        if let Err(error) = flushed {
            super::report(format!("OffscreenCanvas: {error}"));
        }
    }
}

/// A new app on this thread: no canvas is mounted, nothing loads.
pub(crate) fn reset() {
    let old = CANVASES.with_borrow_mut(std::mem::take);
    drop(old);
    load::reset();
}

/// The context of the mounted canvas `id` in `app`'s window: the same one each time, made with
/// the first call's `settings`, sized as the canvas is.
pub(super) fn mounted_context(
    app: &AppHandle,
    id: &str,
    settings: ContextSettings,
) -> Result<CanvasRenderingContext2D, Error> {
    let key = (app.window.clone(), id.to_string());
    let found = CANVASES.with_borrow(|canvases| {
        canvases
            .mounted
            .get(&key)
            .map(|mounted| (mounted.width, mounted.height, mounted.context.clone()))
    });
    let Some((width, height, context)) = found else {
        return invalid(format!(
            "app.canvas: no <canvas> with id \"{id}\" is mounted"
        ));
    };
    if let Some(context) = context {
        if (context.width(), context.height()) != (width, height) {
            context.resize(width, height)?;
        }
        return Ok(context);
    }
    let context =
        CanvasRenderingContext2D::make(width, height, settings, Target::Mounted(key.clone()))?;
    CANVASES.with_borrow_mut(|canvases| {
        if let Some(mounted) = canvases.mounted.get_mut(&key) {
            mounted.context = Some(context.clone());
        }
    });
    Ok(context)
}

/// The mounted `canvas`'s bitmap, its calls so far drawn first, as the file `mime` and `quality`
/// ask for (`None` for a bitmap of no pixels), as `finish` makes it, once its window answers.
pub(super) fn canvas_file<T: 'static>(
    canvas: &CanvasController,
    mime: Option<&str>,
    quality: Option<f64>,
    finish: impl FnOnce(Option<Result<Blob, String>>) -> Result<T, Error> + 'static,
) -> Request<T> {
    let context = match canvas.get_context(ContextSettings::default()) {
        Ok(context) => context,
        Err(error) => return Request::done(Err(error)),
    };
    let (width, height) = (context.width(), context.height());
    if width == 0 || height == 0 {
        return Request::done(finish(None));
    }
    let mime = mime.map(str::to_string);
    let pixels = context.read_image_data(0.0, 0.0, f64::from(width), f64::from(height));
    let (request, resolver) = Request::new();
    pixels.then(move |data| {
        resolver.resolve(data.and_then(|data| {
            finish(Some(offscreen::encode(
                data.data(),
                width,
                height,
                mime.as_deref(),
                quality,
            )))
        }))
    });
    request
}

/// The colour of element `key`, as text in it paints (its inherited `color`, else the theme's):
/// what `currentcolor` reads on its canvas. `None` before it is laid out.
fn element_color(dom: &crate::dom::Dom, key: crate::dom::Key) -> Option<Rgba> {
    use crate::style::{StyleKey, StyleValue};
    use tarve_style::theme::{resolve_color, token_text};
    let compiled = dom.get(key)?.compiled.as_ref()?;
    let written = match compiled.font().get(StyleKey::Foreground) {
        Some(StyleValue::Color(color)) => return Some(*color),
        Some(StyleValue::Token(token)) => token_text(*token),
        Some(value) => value.as_str()?.to_string(),
        None => dom.theme.colors.foreground.to_string(),
    };
    resolve_color(&written, dom.theme, &style::system_colors())
}

/// The `<canvas>` element's hook: canvas `id` in `window` (`None`: the first) rendered with a
/// `width`×`height` bitmap, which its context then draws (from empty, its state reset, when the
/// size changed). `own_drawing`: the render sent the canvas's own drawing (`element_drawing`, or
/// the whole tree), so the context's next drawing goes even if it is the one it sent last.
#[allow(dead_code, reason = "the <canvas> element calls it")]
pub(crate) fn canvas_rendered(
    window: Option<&str>,
    id: &str,
    width: u32,
    height: u32,
    own_drawing: bool,
) {
    let key = (window.map(Arc::from), id.to_string());
    let context = CANVASES.with_borrow_mut(|canvases| {
        let mounted = canvases.mounted.entry(key).or_insert(Mounted {
            width,
            height,
            context: None,
        });
        (mounted.width, mounted.height) = (width, height);
        mounted.context.clone()
    });
    let Some(context) = context else {
        return;
    };
    if own_drawing {
        context.0.borrow_mut().committed = None;
    }
    if (context.width(), context.height()) != (width, height)
        && let Err(error) = context.resize(width, height)
    {
        super::report(format!("canvas '{id}': {error}"));
    }
}

/// The `<canvas>` element's hook: canvas `id` in `window` went. Mounted again, it gets a new
/// context.
#[allow(dead_code, reason = "the <canvas> element calls it")]
pub(crate) fn canvas_unmounted(window: Option<&str>, id: &str) {
    let key = (window.map(Arc::from), id.to_string());
    let gone = CANVASES.with_borrow_mut(|canvases| {
        canvases.changed.retain(|changed| *changed != key);
        canvases.mounted.remove(&key)
    });
    drop(gone);
}

/// The `<canvas onDraw>` element's own drawing: its whole `width`×`height` bitmap, as `on_draw`
/// draws it on a context of its own, `currentcolor` the colour of the element whose node is `id`.
/// It goes to native as `Command::CanvasDraw` for the canvas.
pub(crate) fn element_drawing(
    id: &str,
    width: u32,
    height: u32,
    on_draw: impl FnOnce(&CanvasRenderingContext2D),
) -> Result<CanvasDrawing, Error> {
    let context = CanvasRenderingContext2D::new(width, height, ContextSettings::default())?;
    context.0.borrow_mut().element = Some(id.to_string());
    // The element's drawing is the whole bitmap: a render with another one replaces it.
    context.clear_rect(0.0, 0.0, f64::from(width), f64::from(height));
    on_draw(&context);
    Ok(context.drawing())
}
