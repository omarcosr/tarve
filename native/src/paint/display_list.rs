//! The display list: what one frame paints, as plain data, in paint order.
//!
//! `Tree::paint` drives a [`PaintTarget`](super::PaintTarget). The CPU recorder
//! (`cpu_display::CpuRecorder`) turns those calls into [`DisplayItem`]s, kept in
//! `cpu_display::DisplayList` with the bookkeeping retained rendering needs (a hash and
//! device bounds per item, reusable spans, scroll groups). Damage, scroll blits, glyph
//! blending and [`replay`](crate::cpu_display::DisplayList::replay) all read the items, so
//! the CPU backend rasterizes only from this list.
//!
//! [`DisplayList::snapshot`](crate::cpu_display::DisplayList::snapshot) prints a frame's
//! items as stable text (rounded numbers, no pointers or cache ids): tests assert what a
//! tree paints without rasterizing (see `paint/tests.rs`), and `TARVE_DUMP_DISPLAY_LIST=1`
//! dumps every CPU frame to stderr ([`dump_requested`]).
//!
//! What maps where:
//! - rects, rounded rects, borders (`fill_ring` paths), backgrounds: [`DisplayItem::Fill`]
//!   with an [`ItemShape`] and a solid or gradient [`ItemPaint`]; outlines and dashed
//!   borders: [`DisplayItem::Stroke`].
//! - box shadows (outer ones are clipped by a `PushClip` around them): [`DisplayItem::Shadow`].
//! - glyph runs: [`DisplayItem::Glyphs`]; images: [`DisplayItem::Image`].
//! - clips, opacity groups and gradient masks: `PushClip` / `PushOpacity` / `PushMask`,
//!   closed by [`DisplayItem::Pop`] (`close` counts the items up to it).
//! - CSS `filter`: the tree rasterizes a filtered subtree offscreen (`paint::rasterize_filtered`)
//!   and paints the result with `draw_image`, so a filter shows up as an `Image` item.
//! - liquid glass: [`DisplayItem::Glass`], composited by `glass::cpu` over the items before it.
//!
//! GPU items ([`ItemWriter`]) keep what the painter asked for instead of the CPU lowering, so
//! [`encode`] can drive any [`PaintTarget`] item by item and the target paints exactly what it
//! would have painted from the tree:
//! - shapes stay what they were ([`ItemShape::exact`]: rects, rounded rects, circles, lines),
//!   so D3D11 still finds its analytic clips and one-quad circles;
//! - gradients stay CSS gradients ([`ItemPaint::Css`]; D3D11 tessellates their stops, Vello
//!   builds the brush when it encodes);
//! - [`DisplayItem::Ring`], [`DisplayItem::SharpInset`], [`DisplayItem::OuterShadow`] and
//!   [`DisplayItem::PushGradientMask`] stay one item (D3D11 draws each in the shader);
//! - images, videos and surfaces keep their key or handle ([`DisplayItem::DrawImage`],
//!   [`DisplayItem::Video`], [`DisplayItem::Surface`]); glass keeps its parameters
//!   ([`DisplayItem::GlassBox`]);
//! - retained painting is part of a list ([`DisplayItem::CacheBegin`] / `CacheEnd` /
//!   `CacheTaint`): a target that keeps last frame's geometry is asked for it as the painter
//!   would have asked, and [`replay`] skips the items when it has them.
//!
//! Both GPU backends paint from display items; the painter no longer drives them, and their
//! `PaintTarget` impls are the per-item encoders ([`encode`]):
//! - D3D11 (`D3d11Graphics::prepare`) encodes each item as it is made ([`stream`]). It keeps
//!   last frame's geometry itself, so it answers `cache_begin` and the painter skips what it
//!   holds; storing the items as well only adds copies (a stored list measured ~10% more paint
//!   time per frame).
//! - Vello (`glass::paint_scene`) streams the same way into its scene while the frame has no
//!   glass. With glass it records the frame once ([`ItemList`]), finds the glass boxes in the
//!   list and [`replay`]s it into the scene, where it used to paint the tree twice.
//!
//! Remaining:
//! 1. CPU lists still lower rings, sharp inset and outer shadows and masks while recording, and
//!    hold pixmaps and precomputed glass: recording one item form for every backend means
//!    moving that lowering into `cpu_display::replay` (with damage bounds for the new items).
//! 2. Then parity tests can compare one recorded list per tree across backends, and the
//!    encoders can become `match item` functions instead of `PaintTarget` impls.
use std::{borrow::Cow, fmt, sync::Arc};

use vello::{
    kurbo::{Affine, BezPath, Circle, Line, PathEl, Point, Rect, RoundedRect, Shape, Stroke},
    peniko::{Color, Fill, FontData, Gradient, GradientKind, ImageData, color::Srgb},
};
use vello_cpu::Pixmap;

use super::{
    FauxBold, GlassParams, GradientGeometry, PaintGlyph, PaintGradient, PaintTarget,
    draw_bold_passes,
};
use crate::glass::GlassCall;
use crate::video::VideoFrame;

/// How a fill is coloured.
pub(crate) enum ItemPaint<'a> {
    Solid(Color),
    /// A gradient brush and its brush transform (CPU lists: what vello_cpu paints).
    Gradient(Gradient, Affine),
    /// The CSS gradient itself (GPU items).
    Css(Cow<'a, PaintGradient>),
}

/// What a fill covers: boxes (nearly every fill) kept as they are, other shapes as paths.
/// A rounded box's path is ~400 bytes and costs a flattening to build: kept as a box, the
/// list is smaller and records faster.
pub(crate) enum ItemShape {
    Rect(Rect),
    RoundedRect(RoundedRect),
    /// GPU lists only ([`ItemShape::exact`]).
    Circle(Circle),
    /// GPU lists only ([`ItemShape::exact`]).
    Line(Line),
    Path(BezPath),
}

impl ItemShape {
    pub(crate) fn of<S: Shape>(shape: &S) -> Self {
        if let Some(rect) = shape.as_rect() {
            ItemShape::Rect(rect)
        } else if let Some(rounded) = shape.as_rounded_rect() {
            ItemShape::RoundedRect(rounded)
        } else {
            ItemShape::Path(shape.to_path(0.1))
        }
    }

    /// Every shape the painter passes kept as it is: a target that asks a shape what it is
    /// (D3D11's analytic clips, one-quad circles and dots) gets the answers it would get
    /// from the shape itself, and its path elements are the same.
    pub(crate) fn exact<S: Shape>(shape: &S) -> Self {
        if let Some(rect) = shape.as_rect() {
            ItemShape::Rect(rect)
        } else if let Some(rounded) = shape.as_rounded_rect() {
            ItemShape::RoundedRect(rounded)
        } else if let Some(circle) = shape.as_circle() {
            ItemShape::Circle(circle)
        } else if let Some(line) = shape.as_line() {
            ItemShape::Line(line)
        } else {
            ItemShape::Path(shape.to_path(0.1))
        }
    }

    /// The shape as a path: borrowed for paths (all CPU lists hold for clips and strokes),
    /// built for the rest.
    pub(crate) fn bez(&self) -> Cow<'_, BezPath> {
        match self {
            ItemShape::Path(path) => Cow::Borrowed(path),
            other => Cow::Owned(other.to_path(0.1)),
        }
    }
}

/// Path elements of an [`ItemShape`]: those of the shape it holds. Lives on the stack for one
/// walk over a shape; boxing the rounded rect's iterator would allocate on every walk.
#[allow(clippy::large_enum_variant)]
pub(crate) enum ItemShapeElements<'a> {
    Rect(<Rect as Shape>::PathElementsIter<'a>),
    RoundedRect(<RoundedRect as Shape>::PathElementsIter<'a>),
    Circle(<Circle as Shape>::PathElementsIter<'a>),
    Line(<Line as Shape>::PathElementsIter<'a>),
    Path(<BezPath as Shape>::PathElementsIter<'a>),
}

impl Iterator for ItemShapeElements<'_> {
    type Item = PathEl;
    fn next(&mut self) -> Option<PathEl> {
        match self {
            ItemShapeElements::Rect(it) => it.next(),
            ItemShapeElements::RoundedRect(it) => it.next(),
            ItemShapeElements::Circle(it) => it.next(),
            ItemShapeElements::Line(it) => it.next(),
            ItemShapeElements::Path(it) => it.next(),
        }
    }
}

/// Runs `$body` on the shape inside, whatever its type.
macro_rules! each_shape {
    ($value:expr, $shape:ident => $body:expr) => {
        match $value {
            ItemShape::Rect($shape) => $body,
            ItemShape::RoundedRect($shape) => $body,
            ItemShape::Circle($shape) => $body,
            ItemShape::Line($shape) => $body,
            ItemShape::Path($shape) => $body,
        }
    };
}

/// An item's shape answers as the shape it holds.
impl Shape for ItemShape {
    type PathElementsIter<'iter> = ItemShapeElements<'iter>;

    fn path_elements(&self, tolerance: f64) -> ItemShapeElements<'_> {
        match self {
            ItemShape::Rect(shape) => ItemShapeElements::Rect(shape.path_elements(tolerance)),
            ItemShape::RoundedRect(shape) => {
                ItemShapeElements::RoundedRect(shape.path_elements(tolerance))
            }
            ItemShape::Circle(shape) => ItemShapeElements::Circle(shape.path_elements(tolerance)),
            ItemShape::Line(shape) => ItemShapeElements::Line(shape.path_elements(tolerance)),
            ItemShape::Path(shape) => ItemShapeElements::Path(shape.path_elements(tolerance)),
        }
    }
    fn to_path(&self, tolerance: f64) -> BezPath {
        each_shape!(self, shape => shape.to_path(tolerance))
    }
    fn area(&self) -> f64 {
        each_shape!(self, shape => shape.area())
    }
    fn perimeter(&self, accuracy: f64) -> f64 {
        each_shape!(self, shape => shape.perimeter(accuracy))
    }
    fn winding(&self, pt: Point) -> i32 {
        each_shape!(self, shape => shape.winding(pt))
    }
    fn contains(&self, pt: Point) -> bool {
        each_shape!(self, shape => shape.contains(pt))
    }
    fn bounding_box(&self) -> Rect {
        each_shape!(self, shape => shape.bounding_box())
    }
    fn as_line(&self) -> Option<Line> {
        each_shape!(self, shape => shape.as_line())
    }
    fn as_rect(&self) -> Option<Rect> {
        each_shape!(self, shape => shape.as_rect())
    }
    fn as_rounded_rect(&self) -> Option<RoundedRect> {
        each_shape!(self, shape => shape.as_rounded_rect())
    }
    fn as_circle(&self) -> Option<Circle> {
        each_shape!(self, shape => shape.as_circle())
    }
    fn as_path_slice(&self) -> Option<&[PathEl]> {
        each_shape!(self, shape => shape.as_path_slice())
    }
}

/// One paint command of a frame. Transforms map local coordinates to device pixels. Items
/// streamed to a backend borrow what the painter passed (`'a`); a kept list owns its data
/// (`DisplayItem<'static>`, see [`DisplayItem::into_owned`]).
pub(crate) enum DisplayItem<'a> {
    Fill {
        rule: Fill,
        transform: Affine,
        paint: ItemPaint<'a>,
        path: ItemShape,
    },
    Stroke {
        stroke: Stroke,
        transform: Affine,
        color: Color,
        path: ItemShape,
    },
    /// A border whose sides differ (`PaintTarget::fill_ring`) as one item (GPU lists; CPU
    /// lists hold its even-odd fill).
    Ring {
        transform: Affine,
        outer: RoundedRect,
        widths: [f64; 4],
        color: Color,
    },
    /// A blurred rounded `rect` limited to `area`; `invert` paints `1 - coverage` (inset).
    Shadow {
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        invert: bool,
    },
    /// An inset shadow without blur (`PaintTarget::sharp_inset_shadow`, GPU lists; CPU lists
    /// hold its even-odd fill).
    SharpInset {
        transform: Affine,
        area: Rect,
        hole: Rect,
        color: Color,
        radius: f64,
    },
    /// An outer shadow that never shows through `shape`, the box casting it
    /// (`PaintTarget::outer_box_shadow`, GPU lists; CPU lists hold a `Shadow` in an even-odd
    /// `PushClip`).
    OuterShadow {
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        shape: RoundedRect,
    },
    /// `close`: how many items after this one its `Pop` is (relative, so a recorded span
    /// can be reused at another position of the next frame).
    PushClip {
        rule: Fill,
        transform: Affine,
        path: ItemShape,
        close: usize,
    },
    PushOpacity {
        alpha: f32,
        transform: Affine,
        path: ItemShape,
        close: usize,
    },
    /// A layer composited with DestIn: what it draws masks the group under it (CPU lists).
    PushMask {
        transform: Affine,
        path: BezPath,
        close: usize,
    },
    /// CSS `mask-image` (`PaintTarget::push_mask`, GPU lists): what it holds until its
    /// `Pop` keeps `mask`'s alpha over `rect`.
    PushGradientMask {
        transform: Affine,
        rect: Rect,
        mask: Cow<'a, PaintGradient>,
        close: usize,
    },
    Pop,
    /// Pixels ready for vello_cpu (CPU lists).
    Image {
        transform: Affine,
        pixmap: Arc<Pixmap>,
        width: u32,
        height: u32,
    },
    /// An image under its cache key (GPU lists): the target finds or uploads its texture.
    DrawImage {
        key: Cow<'a, str>,
        image: Cow<'a, ImageData>,
        transform: Affine,
    },
    /// A `<video>` picture (GPU lists): D3D11 samples the decoder's texture.
    Video {
        id: Cow<'a, str>,
        frame: Cow<'a, VideoFrame>,
        transform: Affine,
    },
    /// A `<surface>` of `size` (GPU lists): D3D11 cuts a hole for the producer's swap chain.
    Surface {
        id: Cow<'a, str>,
        transform: Affine,
        size: (f64, f64),
    },
    /// A `windowBackdrop` box (GPU lists): D3D11 places the system's blur under it.
    WindowBackdrop {
        transform: Affine,
        rect: Rect,
        radius: f64,
    },
    /// A glass box of the frame, composited (CPU lists).
    Glass {
        call: GlassCall,
    },
    /// A glass box as painted (GPU lists): each backend derives its own glass from it.
    GlassBox {
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        params: GlassParams,
    },
    Glyphs {
        font: Cow<'a, FontData>,
        size: f32,
        coords: Cow<'a, [i16]>,
        transform: Affine,
        color: Color,
        glyphs: Cow<'a, [PaintGlyph]>,
    },
    /// Retained painting (GPU lists): a subtree painted under `key`, up to its `CacheEnd`
    /// `close` items on. `reuse`: the painter's answer whether it looks as it did last frame.
    CacheBegin {
        key: u64,
        reuse: bool,
        close: usize,
    },
    CacheEnd,
    /// What was just painted cannot be reused in another frame (`PaintTarget::cache_taint`).
    CacheTaint,
}

impl DisplayItem<'_> {
    /// The item owning all it holds, to be kept past the paint call that made it.
    pub(crate) fn into_owned(self) -> DisplayItem<'static> {
        fn own<T: ToOwned + ?Sized>(value: Cow<'_, T>) -> Cow<'static, T> {
            Cow::Owned(value.into_owned())
        }
        match self {
            DisplayItem::Fill {
                rule,
                transform,
                paint,
                path,
            } => DisplayItem::Fill {
                rule,
                transform,
                paint: match paint {
                    ItemPaint::Solid(color) => ItemPaint::Solid(color),
                    ItemPaint::Gradient(gradient, brush) => ItemPaint::Gradient(gradient, brush),
                    ItemPaint::Css(gradient) => ItemPaint::Css(own(gradient)),
                },
                path,
            },
            DisplayItem::Stroke {
                stroke,
                transform,
                color,
                path,
            } => DisplayItem::Stroke {
                stroke,
                transform,
                color,
                path,
            },
            DisplayItem::Ring {
                transform,
                outer,
                widths,
                color,
            } => DisplayItem::Ring {
                transform,
                outer,
                widths,
                color,
            },
            DisplayItem::Shadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                invert,
            } => DisplayItem::Shadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                invert,
            },
            DisplayItem::SharpInset {
                transform,
                area,
                hole,
                color,
                radius,
            } => DisplayItem::SharpInset {
                transform,
                area,
                hole,
                color,
                radius,
            },
            DisplayItem::OuterShadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                shape,
            } => DisplayItem::OuterShadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                shape,
            },
            DisplayItem::PushClip {
                rule,
                transform,
                path,
                close,
            } => DisplayItem::PushClip {
                rule,
                transform,
                path,
                close,
            },
            DisplayItem::PushOpacity {
                alpha,
                transform,
                path,
                close,
            } => DisplayItem::PushOpacity {
                alpha,
                transform,
                path,
                close,
            },
            DisplayItem::PushMask {
                transform,
                path,
                close,
            } => DisplayItem::PushMask {
                transform,
                path,
                close,
            },
            DisplayItem::PushGradientMask {
                transform,
                rect,
                mask,
                close,
            } => DisplayItem::PushGradientMask {
                transform,
                rect,
                mask: own(mask),
                close,
            },
            DisplayItem::Pop => DisplayItem::Pop,
            DisplayItem::Image {
                transform,
                pixmap,
                width,
                height,
            } => DisplayItem::Image {
                transform,
                pixmap,
                width,
                height,
            },
            DisplayItem::DrawImage {
                key,
                image,
                transform,
            } => DisplayItem::DrawImage {
                key: own(key),
                image: own(image),
                transform,
            },
            DisplayItem::Video {
                id,
                frame,
                transform,
            } => DisplayItem::Video {
                id: own(id),
                frame: own(frame),
                transform,
            },
            DisplayItem::Surface {
                id,
                transform,
                size,
            } => DisplayItem::Surface {
                id: own(id),
                transform,
                size,
            },
            DisplayItem::WindowBackdrop {
                transform,
                rect,
                radius,
            } => DisplayItem::WindowBackdrop {
                transform,
                rect,
                radius,
            },
            DisplayItem::Glass { call } => DisplayItem::Glass { call },
            DisplayItem::GlassBox {
                transform,
                rect,
                radius,
                tint,
                params,
            } => DisplayItem::GlassBox {
                transform,
                rect,
                radius,
                tint,
                params,
            },
            DisplayItem::Glyphs {
                font,
                size,
                coords,
                transform,
                color,
                glyphs,
            } => DisplayItem::Glyphs {
                font: own(font),
                size,
                coords: own(coords),
                transform,
                color,
                glyphs: own(glyphs),
            },
            DisplayItem::CacheBegin { key, reuse, close } => {
                DisplayItem::CacheBegin { key, reuse, close }
            }
            DisplayItem::CacheEnd => DisplayItem::CacheEnd,
            DisplayItem::CacheTaint => DisplayItem::CacheTaint,
        }
    }

    /// True for the items that open a layer (closed by a later `Pop`).
    pub(crate) fn opens_layer(&self) -> bool {
        matches!(
            self,
            DisplayItem::PushClip { .. }
                | DisplayItem::PushOpacity { .. }
                | DisplayItem::PushMask { .. }
                | DisplayItem::PushGradientMask { .. }
        )
    }
}

/// Paints `items` into `target` call by call. A GPU list holds what the painter asked for, so
/// the target paints what it would have painted from the tree. Items only CPU lists hold
/// (brushes, `PushMask` layers with what they mask, pixmaps, composited glass) have no
/// `PaintTarget` call and are left out.
pub(crate) fn replay<'a, 'b: 'a, P: PaintTarget>(
    items: impl IntoIterator<Item = &'a DisplayItem<'b>>,
    target: &mut P,
) {
    let mut state = EncodeState::default();
    let mut skip = 0_usize;
    for item in items {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        match item {
            // A target that holds the subtree from its last frame skips its items.
            DisplayItem::CacheBegin { key, reuse, close } => {
                if target.cache_begin(*key, *reuse) {
                    skip = *close;
                }
            }
            DisplayItem::CacheEnd => target.cache_end(),
            DisplayItem::PushMask { close, .. } => skip = *close,
            item => encode(item, target, &mut state),
        }
    }
}

/// What [`encode`] keeps from item to item: the open layers (a mask pops with the arguments
/// it was pushed with).
#[derive(Default)]
pub(crate) struct EncodeState {
    layers: Vec<Option<(Affine, Rect, PaintGradient)>>,
}

/// Makes the paint call `item` stands for on `target`. Retained painting (`CacheBegin`,
/// `CacheEnd`) and CPU-only items are the caller's: [`replay`] skips what the target already
/// holds, [`Encoder`] lets the painter skip it.
///
/// Always inlined: streamed, the item was built a line before, so only its own arm is left
/// and painting through items costs what painting the target directly does. Shapes reach the
/// target as the types the painter passed (a rect as a `Rect`, ...), so it runs the same code.
#[inline(always)]
pub(crate) fn encode<P: PaintTarget>(
    item: &DisplayItem<'_>,
    target: &mut P,
    state: &mut EncodeState,
) {
    match item {
        DisplayItem::Fill {
            rule,
            transform,
            paint,
            path,
        } => match paint {
            ItemPaint::Solid(color) => {
                each_shape!(path, shape => target.fill(*rule, *transform, *color, shape));
            }
            ItemPaint::Css(gradient) => {
                each_shape!(path, shape => target.fill_gradient(*transform, gradient, shape));
            }
            ItemPaint::Gradient(..) => {}
        },
        DisplayItem::Stroke {
            stroke,
            transform,
            color,
            path,
        } => each_shape!(path, shape => target.stroke(stroke, *transform, *color, shape)),
        DisplayItem::Ring {
            transform,
            outer,
            widths,
            color,
        } => target.fill_ring(*transform, outer, *widths, *color),
        DisplayItem::Shadow {
            transform,
            area,
            rect,
            color,
            radius,
            std_dev,
            invert,
        } => target.box_shadow(*transform, *area, *rect, *color, *radius, *std_dev, *invert),
        DisplayItem::SharpInset {
            transform,
            area,
            hole,
            color,
            radius,
        } => target.sharp_inset_shadow(*transform, *area, *hole, *color, *radius),
        DisplayItem::OuterShadow {
            transform,
            area,
            rect,
            color,
            radius,
            std_dev,
            shape,
        } => target.outer_box_shadow(*transform, *area, *rect, *color, *radius, *std_dev, shape),
        DisplayItem::PushClip {
            rule,
            transform,
            path,
            ..
        } => {
            state.layers.push(None);
            each_shape!(path, shape => target.push_clip(*rule, *transform, shape));
        }
        DisplayItem::PushOpacity {
            alpha,
            transform,
            path,
            ..
        } => {
            state.layers.push(None);
            each_shape!(path, shape => target.push_opacity(*alpha, *transform, shape));
        }
        DisplayItem::PushGradientMask {
            transform,
            rect,
            mask,
            ..
        } => {
            state
                .layers
                .push(Some((*transform, *rect, mask.as_ref().clone())));
            target.push_mask(*transform, *rect, mask);
        }
        DisplayItem::Pop => match state.layers.pop() {
            Some(Some((transform, rect, mask))) => target.pop_mask(transform, rect, &mask),
            _ => target.pop_layer(),
        },
        DisplayItem::DrawImage {
            key,
            image,
            transform,
        } => target.draw_image(key, image, *transform),
        DisplayItem::Video {
            id,
            frame,
            transform,
        } => target.draw_video(id, frame, *transform),
        DisplayItem::Surface {
            id,
            transform,
            size,
        } => target.draw_surface(id, *transform, *size),
        DisplayItem::WindowBackdrop {
            transform,
            rect,
            radius,
        } => target.window_backdrop(*transform, *rect, *radius),
        DisplayItem::GlassBox {
            transform,
            rect,
            radius,
            tint,
            params,
        } => target.glass(*transform, *rect, *radius, *tint, params),
        DisplayItem::Glyphs {
            font,
            size,
            coords,
            transform,
            color,
            glyphs,
        } => target.draw_glyphs(font, *size, coords, *transform, *color, glyphs),
        DisplayItem::CacheTaint => target.cache_taint(),
        DisplayItem::CacheBegin { .. }
        | DisplayItem::CacheEnd
        | DisplayItem::PushMask { .. }
        | DisplayItem::Image { .. }
        | DisplayItem::Glass { .. } => {}
    }
}

/// Where [`ItemWriter`] puts the items of a frame: a list ([`ItemList`]) or a backend painting
/// each as it comes ([`Encoder`]).
pub(crate) trait ItemOut {
    fn item(&mut self, item: DisplayItem<'_>);
    /// Retained painting (`PaintTarget::cache_begin`): true when the painter can skip the
    /// subtree, which then records nothing.
    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool;
    /// `PaintTarget::cache_begin_at`.
    fn cache_begin_at(&mut self, key: u64, reuse: bool, _origin: Point, _movable: bool) -> bool {
        self.cache_begin(key, reuse)
    }
    fn moves_spans(&self) -> bool {
        false
    }
    fn cache_end(&mut self);
    fn cache_pin(&mut self) {}
    /// `PaintTarget::composes_spin` and `spin_layer`: only a backend painting as items come
    /// can place a layer where the items so far left off.
    fn composes_spin(&self) -> bool {
        false
    }
    fn spin_layer(&mut self, _id: &str, _layer: &crate::paint::SpinLayer<'_>) -> bool {
        false
    }
    /// `PaintTarget::begin_beyond_root` and `end_beyond_root`: only a backend painting as
    /// items come draws a layer past the window.
    fn begin_beyond_root(&mut self, _id: &str, _region: &[Rect]) {}
    fn end_beyond_root(&mut self) {}
    /// `PaintTarget::draw_bold_glyphs`: a backend painting as items come draws the run itself
    /// (true); a list records its two passes as `Glyphs` items.
    #[allow(clippy::too_many_arguments)]
    fn bold_glyphs(
        &mut self,
        _font: &FontData,
        _font_size: f32,
        _normalized_coords: &[i16],
        _transform: Affine,
        _color: Color,
        _glyphs: &[PaintGlyph],
        _bold: &FauxBold,
    ) -> bool {
        false
    }
}

/// Turns the painter's calls into display items, each kept as the call was made (see the
/// module docs), for its [`ItemOut`].
pub(crate) struct ItemWriter<O>(pub(crate) O);

impl<O: ItemOut> PaintTarget for ItemWriter<O> {
    fn composes_spin(&self) -> bool {
        self.0.composes_spin()
    }

    fn spin_layer(&mut self, id: &str, layer: &crate::paint::SpinLayer<'_>) -> bool {
        self.0.spin_layer(id, layer)
    }

    fn begin_beyond_root(&mut self, id: &str, region: &[Rect]) {
        self.0.begin_beyond_root(id, region);
    }

    fn end_beyond_root(&mut self) {
        self.0.end_beyond_root();
    }

    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        self.0.item(DisplayItem::Fill {
            rule: fill,
            transform,
            paint: ItemPaint::Solid(color),
            path: ItemShape::exact(shape),
        });
    }

    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        self.0.item(DisplayItem::Fill {
            rule: Fill::NonZero,
            transform,
            paint: ItemPaint::Css(Cow::Borrowed(gradient)),
            path: ItemShape::exact(shape),
        });
    }

    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        self.0.item(DisplayItem::Stroke {
            stroke: stroke.clone(),
            transform,
            color,
            path: ItemShape::exact(shape),
        });
    }

    fn fill_ring(
        &mut self,
        transform: Affine,
        outer: &RoundedRect,
        widths: [f64; 4],
        color: Color,
    ) {
        self.0.item(DisplayItem::Ring {
            transform,
            outer: *outer,
            widths,
            color,
        });
    }

    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        self.0.item(DisplayItem::PushClip {
            rule: fill,
            transform,
            path: ItemShape::exact(shape),
            close: 0,
        });
    }

    fn push_opacity<S: Shape>(&mut self, alpha: f32, transform: Affine, shape: &S) {
        self.0.item(DisplayItem::PushOpacity {
            alpha,
            transform,
            path: ItemShape::exact(shape),
            close: 0,
        });
    }

    fn pop_layer(&mut self) {
        self.0.item(DisplayItem::Pop);
    }

    fn push_mask(&mut self, transform: Affine, rect: Rect, mask: &PaintGradient) {
        self.0.item(DisplayItem::PushGradientMask {
            transform,
            rect,
            mask: Cow::Borrowed(mask),
            close: 0,
        });
    }

    /// A `Pop`: it pops with the arguments of its `push_mask` (the painter passes the same).
    fn pop_mask(&mut self, _transform: Affine, _rect: Rect, _mask: &PaintGradient) {
        self.0.item(DisplayItem::Pop);
    }

    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        self.0.cache_begin(key, reuse)
    }

    fn cache_begin_at(&mut self, key: u64, reuse: bool, origin: Point, movable: bool) -> bool {
        self.0.cache_begin_at(key, reuse, origin, movable)
    }

    fn moves_spans(&self) -> bool {
        self.0.moves_spans()
    }

    fn cache_end(&mut self) {
        self.0.cache_end();
    }

    fn cache_taint(&mut self) {
        self.0.item(DisplayItem::CacheTaint);
    }

    fn cache_pin(&mut self) {
        self.0.cache_pin();
    }

    fn sharp_inset_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        hole: Rect,
        color: Color,
        radius: f64,
    ) {
        self.0.item(DisplayItem::SharpInset {
            transform,
            area,
            hole,
            color,
            radius,
        });
    }

    fn box_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        invert: bool,
    ) {
        self.0.item(DisplayItem::Shadow {
            transform,
            area,
            rect,
            color,
            radius,
            std_dev,
            invert,
        });
    }

    fn outer_box_shadow(
        &mut self,
        transform: Affine,
        area: Rect,
        rect: Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        shape: &RoundedRect,
    ) {
        self.0.item(DisplayItem::OuterShadow {
            transform,
            area,
            rect,
            color,
            radius,
            std_dev,
            shape: *shape,
        });
    }

    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        self.0.item(DisplayItem::DrawImage {
            key: Cow::Borrowed(key),
            image: Cow::Borrowed(image),
            transform,
        });
    }

    fn draw_video(&mut self, id: &str, frame: &VideoFrame, transform: Affine) {
        self.0.item(DisplayItem::Video {
            id: Cow::Borrowed(id),
            frame: Cow::Borrowed(frame),
            transform,
        });
    }

    fn draw_surface(&mut self, id: &str, transform: Affine, size: (f64, f64)) {
        self.0.item(DisplayItem::Surface {
            id: Cow::Borrowed(id),
            transform,
            size,
        });
    }

    fn window_backdrop(&mut self, transform: Affine, rect: Rect, radius: f64) {
        self.0.item(DisplayItem::WindowBackdrop {
            transform,
            rect,
            radius,
        });
    }

    fn glass(
        &mut self,
        transform: Affine,
        rect: Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        self.0.item(DisplayItem::GlassBox {
            transform,
            rect,
            radius,
            tint,
            params: glass.clone(),
        });
    }

    fn draw_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
    ) {
        self.0.item(DisplayItem::Glyphs {
            font: Cow::Borrowed(font),
            size: font_size,
            coords: Cow::Borrowed(normalized_coords),
            transform,
            color,
            glyphs: Cow::Borrowed(glyphs),
        });
    }

    fn draw_bold_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
        bold: &FauxBold,
    ) {
        if !self.0.bold_glyphs(
            font,
            font_size,
            normalized_coords,
            transform,
            color,
            glyphs,
            bold,
        ) {
            draw_bold_passes(
                self,
                font,
                font_size,
                normalized_coords,
                transform,
                color,
                glyphs,
                bold,
            );
        }
    }
}

/// Paints each item on `target` as it is made: a backend that keeps its own retained frame
/// (D3D11) answers the painter's `cache_begin` itself, so nothing needs to be stored.
pub(crate) struct Encoder<'t, P> {
    target: &'t mut P,
    state: EncodeState,
}

impl<P: PaintTarget> ItemOut for Encoder<'_, P> {
    #[inline(always)]
    fn item(&mut self, item: DisplayItem<'_>) {
        encode(&item, self.target, &mut self.state);
    }
    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        self.target.cache_begin(key, reuse)
    }
    fn cache_begin_at(&mut self, key: u64, reuse: bool, origin: Point, movable: bool) -> bool {
        self.target.cache_begin_at(key, reuse, origin, movable)
    }
    fn moves_spans(&self) -> bool {
        self.target.moves_spans()
    }
    fn cache_end(&mut self) {
        self.target.cache_end();
    }
    fn cache_pin(&mut self) {
        self.target.cache_pin();
    }
    fn composes_spin(&self) -> bool {
        self.target.composes_spin()
    }
    fn spin_layer(&mut self, id: &str, layer: &crate::paint::SpinLayer<'_>) -> bool {
        self.target.spin_layer(id, layer)
    }
    fn begin_beyond_root(&mut self, id: &str, region: &[Rect]) {
        self.target.begin_beyond_root(id, region);
    }
    fn end_beyond_root(&mut self) {
        self.target.end_beyond_root();
    }
    fn bold_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
        bold: &FauxBold,
    ) -> bool {
        self.target.draw_bold_glyphs(
            font,
            font_size,
            normalized_coords,
            transform,
            color,
            glyphs,
            bold,
        );
        true
    }
}

/// A painter's target that turns every call into a display item and paints it on `target`.
pub(crate) fn stream<P: PaintTarget>(target: &mut P) -> ItemWriter<Encoder<'_, P>> {
    ItemWriter(Encoder {
        target,
        state: EncodeState::default(),
    })
}

/// A frame's GPU items in paint order (CPU lists, with their damage bookkeeping, are
/// `cpu_display::DisplayList`).
#[derive(Default)]
pub(crate) struct ItemList {
    items: Vec<DisplayItem<'static>>,
    /// Open layers and subtrees: the index of the item that opened each.
    open: Vec<usize>,
    caches: Vec<usize>,
}

impl ItemList {
    /// A painter's target that records a list.
    pub(crate) fn recorder() -> ItemWriter<ItemList> {
        ItemWriter(ItemList::default())
    }

    /// Makes the list's paint calls on `target` (see [`replay`]).
    pub(crate) fn replay_into<P: PaintTarget>(&self, target: &mut P) {
        replay(&self.items, target);
    }

    /// Makes the paint calls from the list's first glass box to its last one on `target`, the
    /// layers open at the first pushed before.
    pub(crate) fn replay_between_glass<P: PaintTarget>(&self, target: &mut P) {
        let glass = |item: &DisplayItem<'_>| matches!(item, DisplayItem::GlassBox { .. });
        let (Some(first), Some(last)) = (
            self.items.iter().position(glass),
            self.items.iter().rposition(glass),
        ) else {
            return;
        };
        let mut open = Vec::new();
        let mut index = 0;
        while index < first {
            let item = &self.items[index];
            if let DisplayItem::PushClip { close, .. }
            | DisplayItem::PushOpacity { close, .. }
            | DisplayItem::PushGradientMask { close, .. }
            | DisplayItem::CacheBegin { close, .. } = item
            {
                if index + close < first {
                    index += close + 1;
                    continue;
                }
                if item.opens_layer() {
                    open.push(item);
                }
            }
            index += 1;
        }
        replay(open.into_iter().chain(&self.items[first..last]), target);
    }

    /// The items as stable text, one per line (see [`snapshot`]).
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> String {
        snapshot(&self.items)
    }
}

impl ItemWriter<ItemList> {
    pub(crate) fn finish(self) -> ItemList {
        let mut list = self.0;
        // A layer or subtree left open by the painter still closes at the end of the frame.
        while !list.open.is_empty() {
            list.item(DisplayItem::Pop);
        }
        while !list.caches.is_empty() {
            list.cache_end();
        }
        list
    }
}

impl ItemOut for ItemList {
    fn item(&mut self, item: DisplayItem<'_>) {
        if matches!(item, DisplayItem::Pop) {
            // A pop without a layer paints nothing.
            let Some(start) = self.open.pop() else { return };
            let count = self.items.len() - start;
            if let DisplayItem::PushClip { close, .. }
            | DisplayItem::PushOpacity { close, .. }
            | DisplayItem::PushGradientMask { close, .. } = &mut self.items[start]
            {
                *close = count;
            }
        } else if item.opens_layer() {
            self.open.push(self.items.len());
        }
        self.items.push(item.into_owned());
    }

    /// Nothing is kept from frame to frame: the painter paints every subtree.
    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        self.caches.push(self.items.len());
        self.items.push(DisplayItem::CacheBegin {
            key,
            reuse,
            close: 0,
        });
        false
    }

    fn cache_end(&mut self) {
        let Some(begin) = self.caches.pop() else {
            return;
        };
        let count = self.items.len() - begin;
        if let DisplayItem::CacheBegin { close, .. } = &mut self.items[begin] {
            *close = count;
        }
        self.items.push(DisplayItem::CacheEnd);
    }
}

#[cfg(test)]
mod tests;

/// Whether `TARVE_DUMP_DISPLAY_LIST` asks for every CPU frame's list on stderr (read once).
pub(crate) fn dump_requested() -> bool {
    static DUMP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DUMP.get_or_init(|| {
        std::env::var_os("TARVE_DUMP_DISPLAY_LIST")
            .is_some_and(|value| value != "0" && !value.is_empty())
    })
}

/// Items as snapshot text: one line each, layers indented until their `Pop`.
pub(crate) fn snapshot<'a, 'b: 'a>(items: impl IntoIterator<Item = &'a DisplayItem<'b>>) -> String {
    let mut out = String::new();
    let mut depth = 0_usize;
    for item in items {
        if matches!(item, DisplayItem::Pop) {
            depth = depth.saturating_sub(1);
        }
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str(&format!("{item:?}\n"));
        if item.opens_layer() {
            depth += 1;
        }
    }
    out
}

/// A number rounded to 1/100: stable across platforms' float noise, and `-0` prints as `0`.
struct N(f64);

impl fmt::Display for N {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = (self.0 * 100.0).round() / 100.0;
        if !value.is_finite() {
            return write!(f, "{}", self.0);
        }
        write!(f, "{}", if value == 0.0 { 0.0 } else { value })
    }
}

struct Hex(Color);

impl fmt::Display for Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = self.0.to_rgba8();
        write!(f, "#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
    }
}

struct R(Rect);

impl fmt::Display for R {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = self.0;
        write!(
            f,
            "{},{} {}x{}",
            N(r.x0),
            N(r.y0),
            N(r.width()),
            N(r.height())
        )
    }
}

/// ` @ …` after an item, or nothing for the identity.
struct At(Affine);

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0.as_coeffs();
        if [a, b, c, d] == [1.0, 0.0, 0.0, 1.0] {
            if e == 0.0 && g == 0.0 {
                return Ok(());
            }
            return write!(f, " @ translate({},{})", N(e), N(g));
        }
        if b == 0.0 && c == 0.0 && a == d {
            write!(f, " @ scale({})", N(a))?;
            if e != 0.0 || g != 0.0 {
                write!(f, " translate({},{})", N(e), N(g))?;
            }
            return Ok(());
        }
        write!(
            f,
            " @ matrix({},{},{},{},{},{})",
            N(a),
            N(b),
            N(c),
            N(d),
            N(e),
            N(g)
        )
    }
}

struct P<'a>(&'a BezPath);

impl fmt::Display for P<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let elements = self.0.elements();
        // A path of one closed axis-aligned box (a rect's `to_path`) prints as the rect.
        let boxy = elements.len() == 5
            && elements.iter().all(|element| {
                matches!(
                    element,
                    PathEl::MoveTo(_) | PathEl::LineTo(_) | PathEl::ClosePath
                )
            });
        if boxy && self.0.as_rect_like() {
            return write!(f, "rect({})", R(self.0.bounding_box()));
        }
        let subpaths = elements
            .iter()
            .filter(|element| matches!(element, PathEl::MoveTo(_)))
            .count();
        write!(f, "path(")?;
        if subpaths > 1 {
            write!(f, "{subpaths} subpaths ")?;
        }
        write!(
            f,
            "bbox {} els {})",
            R(self.0.bounding_box()),
            elements.len()
        )
    }
}

trait RectLike {
    fn as_rect_like(&self) -> bool;
}

impl RectLike for BezPath {
    /// Every vertex on a corner of the bounding box.
    fn as_rect_like(&self) -> bool {
        let bounds = self.bounding_box();
        self.elements().iter().all(|element| match element {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                (p.x == bounds.x0 || p.x == bounds.x1) && (p.y == bounds.y0 || p.y == bounds.y1)
            }
            _ => true,
        })
    }
}

fn fill_rule(rule: Fill) -> &'static str {
    match rule {
        Fill::NonZero => "nonzero",
        Fill::EvenOdd => "evenodd",
    }
}

impl fmt::Display for ItemShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ItemShape::Rect(rect) => write!(f, "rect({})", R(*rect)),
            ItemShape::RoundedRect(rounded) => {
                let r = rounded.radii();
                if let Some(all) = r.as_single_radius() {
                    write!(f, "rrect({} r {})", R(rounded.rect()), N(all))
                } else {
                    write!(
                        f,
                        "rrect({} r {},{},{},{})",
                        R(rounded.rect()),
                        N(r.top_left),
                        N(r.top_right),
                        N(r.bottom_right),
                        N(r.bottom_left)
                    )
                }
            }
            ItemShape::Circle(circle) => write!(
                f,
                "circle({},{} r {})",
                N(circle.center.x),
                N(circle.center.y),
                N(circle.radius)
            ),
            ItemShape::Line(line) => write!(
                f,
                "line({},{} {},{})",
                N(line.p0.x),
                N(line.p0.y),
                N(line.p1.x),
                N(line.p1.y)
            ),
            ItemShape::Path(path) => write!(f, "{}", P(path)),
        }
    }
}

impl fmt::Display for ItemPaint<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ItemPaint::Solid(color) => write!(f, "{}", Hex(*color)),
            ItemPaint::Gradient(gradient, _) => {
                let kind = match gradient.kind {
                    GradientKind::Linear(_) => "linear",
                    GradientKind::Radial(_) => "radial",
                    GradientKind::Sweep(_) => "sweep",
                };
                write!(f, "{kind}-gradient(")?;
                for (index, stop) in gradient.stops.iter().enumerate() {
                    let color = stop.color.to_alpha_color::<Srgb>();
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} {}", Hex(color), N(f64::from(stop.offset)))?;
                }
                write!(f, ")")
            }
            ItemPaint::Css(gradient) => {
                let kind = match gradient.geometry {
                    GradientGeometry::Linear { .. } => "linear",
                    GradientGeometry::Radial { .. } => "radial",
                    GradientGeometry::Conic { .. } => "conic",
                };
                let repeat = if gradient.repeat { "repeating-" } else { "" };
                write!(f, "css-{repeat}{kind}-gradient(")?;
                for (index, (offset, color)) in gradient.stops.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} {}", Hex(*color), N(f64::from(*offset)))?;
                }
                write!(f, ")")
            }
        }
    }
}

/// A clip, fade or stroke shape: paths print as before (`P`), kept shapes as themselves.
struct S<'a>(&'a ItemShape);

impl fmt::Display for S<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            ItemShape::Path(path) => write!(f, "{}", P(path)),
            shape => write!(f, "{shape}"),
        }
    }
}

impl fmt::Debug for DisplayItem<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DisplayItem::Fill {
                rule,
                transform,
                paint,
                path,
            } => {
                write!(f, "fill {path} {paint}")?;
                if *rule == Fill::EvenOdd {
                    write!(f, " evenodd")?;
                }
                write!(f, "{}", At(*transform))
            }
            DisplayItem::Stroke {
                stroke,
                transform,
                color,
                path,
            } => {
                write!(
                    f,
                    "stroke {} {} w {}",
                    S(path),
                    Hex(*color),
                    N(stroke.width)
                )?;
                if !stroke.dash_pattern.is_empty() {
                    write!(f, " dashed")?;
                }
                write!(f, "{}", At(*transform))
            }
            DisplayItem::Shadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                invert,
            } => write!(
                f,
                "shadow{} rect({}) r {} sigma {} {} area({}){}",
                if *invert { " inset" } else { "" },
                R(*rect),
                N(*radius),
                N(*std_dev),
                Hex(*color),
                R(*area),
                At(*transform)
            ),
            DisplayItem::PushClip {
                rule,
                transform,
                path,
                close,
            } => write!(
                f,
                "clip {} {}{} [{close}]",
                fill_rule(*rule),
                S(path),
                At(*transform)
            ),
            DisplayItem::PushOpacity {
                alpha,
                transform,
                path,
                close,
            } => write!(
                f,
                "opacity {} {}{} [{close}]",
                N(f64::from(*alpha)),
                S(path),
                At(*transform)
            ),
            DisplayItem::PushMask {
                transform,
                path,
                close,
            } => write!(f, "mask {}{} [{close}]", P(path), At(*transform)),
            DisplayItem::PushGradientMask {
                transform,
                rect,
                mask,
                close,
            } => write!(
                f,
                "gradient-mask rect({}) {}{} [{close}]",
                R(*rect),
                ItemPaint::Css(Cow::Borrowed(mask)),
                At(*transform)
            ),
            DisplayItem::Pop => write!(f, "pop"),
            DisplayItem::Ring {
                transform,
                outer,
                widths,
                color,
            } => write!(
                f,
                "ring {} widths {},{},{},{} {}{}",
                ItemShape::RoundedRect(*outer),
                N(widths[0]),
                N(widths[1]),
                N(widths[2]),
                N(widths[3]),
                Hex(*color),
                At(*transform)
            ),
            DisplayItem::SharpInset {
                transform,
                area,
                hole,
                color,
                radius,
            } => write!(
                f,
                "shadow inset sharp hole({}) r {} {} area({}){}",
                R(*hole),
                N(*radius),
                Hex(*color),
                R(*area),
                At(*transform)
            ),
            DisplayItem::OuterShadow {
                transform,
                area,
                rect,
                color,
                radius,
                std_dev,
                shape,
            } => write!(
                f,
                "shadow outer rect({}) r {} sigma {} {} area({}) outside {}{}",
                R(*rect),
                N(*radius),
                N(*std_dev),
                Hex(*color),
                R(*area),
                ItemShape::RoundedRect(*shape),
                At(*transform)
            ),
            DisplayItem::DrawImage {
                key,
                image,
                transform,
            } => write!(
                f,
                "image {key:?} {}x{}{}",
                image.width,
                image.height,
                At(*transform)
            ),
            DisplayItem::Video {
                id,
                frame,
                transform,
            } => write!(
                f,
                "video {id:?} {}x{}{}",
                frame.width,
                frame.height,
                At(*transform)
            ),
            DisplayItem::Surface {
                id,
                transform,
                size,
            } => write!(
                f,
                "surface {id:?} {}x{}{}",
                N(size.0),
                N(size.1),
                At(*transform)
            ),
            DisplayItem::WindowBackdrop {
                transform,
                rect,
                radius,
            } => write!(
                f,
                "window backdrop rect({}) r {}{}",
                R(*rect),
                N(*radius),
                At(*transform)
            ),
            DisplayItem::GlassBox {
                transform,
                rect,
                radius,
                tint,
                params,
            } => write!(
                f,
                "glass rect({}) r {} tint {} blur {} merge {}{}",
                R(*rect),
                N(*radius),
                Hex(*tint),
                N(f64::from(params.blur)),
                params.merge,
                At(*transform)
            ),
            DisplayItem::CacheBegin { reuse, close, .. } => {
                write!(f, "cache{} [{close}]", if *reuse { " reuse" } else { "" })
            }
            DisplayItem::CacheEnd => write!(f, "cache end"),
            DisplayItem::CacheTaint => write!(f, "cache taint"),
            DisplayItem::Image {
                transform,
                width,
                height,
                ..
            } => write!(f, "image {width}x{height}{}", At(*transform)),
            DisplayItem::Glass { call } => write!(
                f,
                "glass center {},{} half {},{} r {} tint {} opacity {} merge {}",
                N(f64::from(call.center[0])),
                N(f64::from(call.center[1])),
                N(f64::from(call.half[0])),
                N(f64::from(call.half[1])),
                N(f64::from(call.radius)),
                Hex(Color::new(call.tint)),
                N(f64::from(call.opacity)),
                call.merge
            ),
            DisplayItem::Glyphs {
                size,
                transform,
                color,
                glyphs,
                ..
            } => {
                write!(
                    f,
                    "glyphs {} size {} x {}",
                    glyphs.len(),
                    N(f64::from(*size)),
                    Hex(*color)
                )?;
                if let Some(first) = glyphs.first() {
                    write!(
                        f,
                        " from {},{}",
                        N(f64::from(first.x)),
                        N(f64::from(first.y))
                    )?;
                }
                write!(f, "{}", At(*transform))
            }
        }
    }
}
